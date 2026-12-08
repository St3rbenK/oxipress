//! `wp-includes/ms-site.php`: the site CRUD API (`wp_insert_site()`,
//! `wp_update_site()`, `wp_delete_site()`), site initialization, site meta
//! and the hooks `ms-default-filters.php` attaches to site changes.

use super::{
    Ctx, current_blog_id, current_network_id, error_value, k, lossy, ms_state, option, s,
    site_from_value, site_int, site_prop, site_value, sql_quote, wp_error,
};
use oxipress_hooks::class_wp_error::WpErrorObj;
use oxipress_hooks::{apply_filters, do_action};
use oxipress_php::{Key, PhpArray, Value};
use oxipress_query::QueryContext as _;
use oxipress_query::ms_site::clean_blog_cache;
use oxipress_query::wp_site::WpSite;

/// The `wp_blogs` columns `wp_prepare_site_data()` keeps, in its order.
const ALLOWED_DATA_FIELDS: [&str; 11] = [
    "domain",
    "path",
    "network_id",
    "registered",
    "last_updated",
    "public",
    "archived",
    "mature",
    "spam",
    "deleted",
    "lang_id",
];

const STATUS_FIELDS: [&str; 5] = ["public", "archived", "mature", "spam", "deleted"];

fn get<'a>(data: &'a PhpArray, name: &str) -> Option<&'a Value> {
    data.get(&k(name))
}

fn is_empty(value: Option<&Value>) -> bool {
    value.is_none_or(|v| !v.to_bool())
}

/// `wp_parse_args( $data, $defaults )`: defaults first, then the new keys.
fn parse_args(data: &PhpArray, defaults: &PhpArray) -> PhpArray {
    let mut out = defaults.clone();
    for (key, value) in data.iter() {
        out.insert(key.clone(), value.clone());
    }
    out
}

/// `get_site( $site )`: the site with the given ID (the current site for 0),
/// filtered through `get_site`.
pub fn get_site(ctx: &mut Ctx, site_id: i64) -> Option<WpSite> {
    let site_id = if site_id == 0 {
        current_blog_id(ctx)
    } else {
        site_id
    };
    let site = WpSite::get_instance(ctx, site_id).ok()??;
    let filtered = apply_filters(ctx, "get_site", site_value(&site), &[]);
    site_from_value(&filtered)
}

/// `wp_insert_site( $data )`: inserts a `wp_blogs` row, then fires
/// `wp_insert_site` and `wp_initialize_site` (which creates the site's tables
/// and content). Returns the new site ID.
pub fn wp_insert_site(ctx: &mut Ctx, data: &PhpArray) -> Result<i64, WpErrorObj> {
    let now = super::current_time_mysql(ctx, true);
    let mut defaults = PhpArray::new();
    defaults.insert(k("domain"), s(""));
    defaults.insert(k("path"), s("/"));
    defaults.insert(k("network_id"), Value::Int(current_network_id(ctx)));
    defaults.insert(k("registered"), s(&now));
    defaults.insert(k("last_updated"), s(&now));
    defaults.insert(k("public"), Value::Int(1));
    defaults.insert(k("archived"), Value::Int(0));
    defaults.insert(k("mature"), Value::Int(0));
    defaults.insert(k("spam"), Value::Int(0));
    defaults.insert(k("deleted"), Value::Int(0));
    defaults.insert(k("lang_id"), Value::Int(0));

    let prepared = wp_prepare_site_data(ctx, data.clone(), &defaults, None)?;
    let fields: Vec<(String, oxipress_db::Field)> = prepared
        .iter()
        .map(|(key, value)| {
            let field = match value {
                Value::Int(i) => oxipress_db::Field::Int(*i),
                Value::Bool(b) => oxipress_db::Field::Int(i64::from(*b)),
                other => oxipress_db::Field::Text(other.to_string_bytes()),
            };
            (super::key_string(key), field)
        })
        .collect();
    let borrowed: Vec<(&str, oxipress_db::Field)> = fields
        .iter()
        .map(|(name, field)| (name.as_str(), field.clone()))
        .collect();
    let Ok(site_id) = ctx.query_insert_row("blogs", &borrowed) else {
        return Err(wp_error(
            ctx,
            "db_insert_error",
            "Could not insert site into the database.",
        ));
    };
    let site_id = site_id as i64;
    let _ = clean_blog_cache(ctx, site_id);
    let Some(new_site) = get_site(ctx, site_id) else {
        return Err(wp_error(ctx, "get_site_error", "Could not retrieve site data."));
    };
    do_action(ctx, "wp_insert_site", &[site_value(&new_site)]);

    // Extract the passed arguments that may be relevant for site initialization.
    let mut args = PhpArray::new();
    for (key, value) in data.iter() {
        if defaults.get(key).is_none() && *key != k("site_id") {
            args.insert(key.clone(), value.clone());
        }
    }
    do_action(
        ctx,
        "wp_initialize_site",
        &[site_value(&new_site), Value::Array(args.clone())],
    );

    // Only compute extra hook parameters if the deprecated hook is actually in use.
    if ctx.hooks.has("wpmu_new_blog", None, None).to_bool() {
        let user_id = get(&args, "user_id")
            .filter(|v| v.to_bool())
            .cloned()
            .unwrap_or(Value::Int(0));
        let mut meta = match get(&args, "options") {
            Some(Value::Array(options)) if !options.is_empty() => options.clone(),
            _ => PhpArray::new(),
        };
        if meta.get(&k("WPLANG")).is_none() {
            let network_id = site_int(&new_site, "network_id");
            let wplang = oxipress_options::site::get_network(
                ctx,
                &Value::Int(network_id),
                "WPLANG",
                Value::Bool(false),
            )
            .unwrap_or(Value::Bool(false));
            meta.insert(k("WPLANG"), wplang);
        }
        let mut merged = PhpArray::new();
        for field in ["public", "archived", "mature", "spam", "deleted", "lang_id"] {
            if let Some(value) = get(data, field) {
                merged.insert(k(field), value.clone());
            }
        }
        for (key, value) in meta.iter() {
            merged.insert(key.clone(), value.clone());
        }
        oxipress_hooks::deprecated_hook(
            ctx,
            b"wpmu_new_blog",
            b"5.1.0",
            b"wp_initialize_site",
            b"",
            false,
        );
        do_action(
            ctx,
            "wpmu_new_blog",
            &[
                Value::Int(site_int(&new_site, "id")),
                user_id,
                s(&site_prop(&new_site, "domain")),
                s(&site_prop(&new_site, "path")),
                Value::Int(site_int(&new_site, "network_id")),
                Value::Array(merged),
            ],
        );
    }
    Ok(site_int(&new_site, "id"))
}

/// `wp_update_site( $site_id, $data )`: updates the `wp_blogs` row and fires
/// `wp_update_site` with the new and the old site.
pub fn wp_update_site(ctx: &mut Ctx, site_id: i64, data: &PhpArray) -> Result<i64, WpErrorObj> {
    if site_id == 0 {
        return Err(wp_error(ctx, "site_empty_id", "Site ID must not be empty."));
    }
    let Some(old_site) = get_site(ctx, site_id) else {
        return Err(wp_error(ctx, "site_not_exist", "Site does not exist."));
    };
    let mut defaults = old_site.to_array();
    let network_id = site_int(&old_site, "network_id");
    defaults.insert(k("network_id"), Value::Int(network_id));
    defaults.insert(k("last_updated"), s(&super::current_time_mysql(ctx, true)));
    defaults.remove(&k("blog_id"));
    defaults.remove(&k("site_id"));

    let data = wp_prepare_site_data(ctx, data.clone(), &defaults, Some(&old_site))?;
    let old_id = site_int(&old_site, "id");
    let mut sets = Vec::new();
    for (key, value) in data.iter() {
        let column = super::key_string(key);
        let sql_value = match value {
            Value::Int(i) => i.to_string(),
            Value::Bool(b) => i64::from(*b).to_string(),
            Value::Null => "NULL".to_string(),
            other => sql_quote(&lossy(other)),
        };
        sets.push(format!("`{column}` = {sql_value}"));
    }
    let blogs = format!("{}blogs", ctx.base_prefix());
    if ctx
        .query_execute(&format!(
            "UPDATE `{blogs}` SET {} WHERE blog_id = {old_id}",
            sets.join(", ")
        ))
        .is_err()
    {
        return Err(wp_error(
            ctx,
            "db_update_error",
            "Could not update site in the database.",
        ));
    }
    let _ = clean_blog_cache(ctx, old_id);
    let new_site = get_site(ctx, old_id).unwrap_or_else(|| old_site.clone());
    do_action(
        ctx,
        "wp_update_site",
        &[site_value(&new_site), site_value(&old_site)],
    );
    Ok(site_int(&new_site, "id"))
}

/// `wp_delete_site( $site_id )`: validates the deletion, uninitializes the
/// site (`wp_uninitialize_site`), deletes its meta and `wp_blogs` row, and
/// returns the deleted site.
pub fn wp_delete_site(ctx: &mut Ctx, site_id: i64) -> Result<WpSite, WpErrorObj> {
    if site_id == 0 {
        return Err(wp_error(ctx, "site_empty_id", "Site ID must not be empty."));
    }
    let Some(old_site) = get_site(ctx, site_id) else {
        return Err(wp_error(ctx, "site_not_exist", "Site does not exist."));
    };
    let errors = with_pending_errors(ctx, |ctx, errors| {
        do_action(
            ctx,
            "wp_validate_site_deletion",
            &[error_value(errors), site_value(&old_site)],
        );
    });
    if errors.has_errors() {
        return Err(errors);
    }
    let old_id = site_int(&old_site, "id");
    if ctx.hooks.has("delete_blog", None, None).to_bool() {
        oxipress_hooks::deprecated_hook(ctx, b"delete_blog", b"5.1.0", b"", b"", false);
        do_action(ctx, "delete_blog", &[Value::Int(old_id), Value::Bool(true)]);
    }
    do_action(ctx, "wp_uninitialize_site", &[site_value(&old_site)]);

    if is_site_meta_supported(ctx) {
        let blogmeta = format!("{}blogmeta", ctx.base_prefix());
        let mids = ctx
            .query_column(&format!(
                "SELECT meta_id FROM `{blogmeta}` WHERE blog_id = {old_id} "
            ))
            .unwrap_or_default();
        for mid in mids {
            let mid = Value::String(mid).to_int();
            let _ = oxipress_model::meta::delete_by_mid(ctx, oxipress_model::meta::MetaType::Blog, mid);
        }
    }

    let blogs = format!("{}blogs", ctx.base_prefix());
    if ctx
        .query_execute(&format!("DELETE FROM `{blogs}` WHERE blog_id = {old_id}"))
        .is_err()
    {
        return Err(wp_error(
            ctx,
            "db_delete_error",
            "Could not delete site from the database.",
        ));
    }
    let _ = clean_blog_cache(ctx, old_id);
    do_action(ctx, "wp_delete_site", &[site_value(&old_site)]);
    if ctx.hooks.has("deleted_blog", None, None).to_bool() {
        oxipress_hooks::deprecated_hook(ctx, b"deleted_blog", b"5.1.0", b"", b"", false);
        do_action(ctx, "deleted_blog", &[Value::Int(old_id), Value::Bool(true)]);
    }
    Ok(old_site)
}

/// Runs a by-reference `WP_Error` action: the core callbacks registered by
/// `ms-default-filters.php` add their errors to the pending error while it
/// runs; the result is the error after the action.
fn with_pending_errors(
    ctx: &mut Ctx,
    run: impl FnOnce(&mut Ctx, &WpErrorObj),
) -> WpErrorObj {
    let errors = WpErrorObj::default();
    ms_state(ctx).pending_errors.push(errors.clone());
    run(ctx, &errors);
    ms_state(ctx).pending_errors.pop().unwrap_or_default()
}

/// `wp_prepare_site_data( $data, $defaults, $old_site )`: normalizes the data
/// (`wp_normalize_site_data` filter), fills in the defaults, keeps the
/// `wp_blogs` columns and validates them (`wp_validate_site_data` action).
/// The result uses `site_id` for the network ID, like the table.
pub fn wp_prepare_site_data(
    ctx: &mut Ctx,
    mut data: PhpArray,
    defaults: &PhpArray,
    old_site: Option<&WpSite>,
) -> Result<PhpArray, WpErrorObj> {
    // Maintain backward-compatibility with `$site_id` as network ID.
    if let Some(site_id) = data.remove(&k("site_id")) {
        if site_id.to_bool() && is_empty(get(&data, "network_id")) {
            data.insert(k("network_id"), site_id);
        }
    }
    let filtered = apply_filters(ctx, "wp_normalize_site_data", Value::Array(data.clone()), &[]);
    if let Value::Array(filtered) = filtered {
        data = filtered;
    }
    let parsed = parse_args(&data, defaults);
    let mut data = PhpArray::new();
    for (key, value) in parsed.iter() {
        if ALLOWED_DATA_FIELDS
            .iter()
            .any(|field| *key == k(field))
        {
            data.insert(key.clone(), value.clone());
        }
    }
    let old = old_site.map(site_value).unwrap_or(Value::Null);
    let errors = with_pending_errors(ctx, |ctx, errors| {
        do_action(
            ctx,
            "wp_validate_site_data",
            &[error_value(errors), Value::Array(data.clone()), old.clone()],
        );
    });
    if errors.has_errors() {
        return Err(errors);
    }
    // Prepare for database.
    let network_id = data.remove(&k("network_id")).unwrap_or(Value::Int(0));
    data.insert(k("site_id"), network_id);
    Ok(data)
}

/// `wp_normalize_site_data( $data )`: strips invalid domain characters,
/// slashes the path, casts the network ID and status flags to integers and
/// drops empty dates.
pub fn wp_normalize_site_data(mut data: PhpArray) -> PhpArray {
    if let Some(domain) = get(&data, "domain") {
        let clean: Vec<u8> = domain
            .to_string_bytes()
            .into_iter()
            .filter(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b':'))
            .collect();
        data.insert(k("domain"), Value::String(clean));
    }
    if let Some(path) = get(&data, "path") {
        let path = lossy(path);
        let trimmed = path.trim_matches('/');
        let slashed = format!("/{trimmed}");
        let slashed = format!("{}/", slashed.trim_end_matches(['/', '\\']));
        data.insert(k("path"), s(&slashed));
    }
    if let Some(network_id) = get(&data, "network_id") {
        let id = network_id.to_int();
        data.insert(k("network_id"), Value::Int(id));
    }
    for field in STATUS_FIELDS {
        if let Some(value) = get(&data, field) {
            let flag = value.to_int();
            data.insert(k(field), Value::Int(flag));
        }
    }
    for field in ["registered", "last_updated"] {
        let Some(value) = get(&data, field) else {
            continue;
        };
        if !value.to_bool() || lossy(value) == "0000-00-00 00:00:00" {
            data.remove(&k(field));
        }
    }
    data
}

/// `wp_validate_site_data( $errors, $data, $old_site )`: domain, path,
/// network and dates must be present and valid, and a new or moved site must
/// not already exist.
pub fn wp_validate_site_data(
    ctx: &mut Ctx,
    errors: &mut WpErrorObj,
    data: &PhpArray,
    old_site: Option<&WpSite>,
) {
    if is_empty(get(data, "domain")) {
        errors.add(ctx, "site_empty_domain", "Site domain must not be empty.", Value::Null);
    }
    if is_empty(get(data, "path")) {
        errors.add(ctx, "site_empty_path", "Site path must not be empty.", Value::Null);
    }
    if is_empty(get(data, "network_id")) {
        errors.add(
            ctx,
            "site_empty_network_id",
            "Site network ID must be provided.",
            Value::Null,
        );
    }
    for field in ["registered", "last_updated"] {
        let value = get(data, field);
        if is_empty(value) {
            errors.add(
                ctx,
                &format!("site_empty_{field}"),
                "Both registration and last updated dates must be provided.",
                Value::Null,
            );
            break;
        }
        let date = value.map(lossy).unwrap_or_default();
        if date != "0000-00-00 00:00:00" {
            let part = |from: usize, len: usize| s(date.get(from..from + len).unwrap_or(""));
            let valid =
                oxipress_php::functions_php::wp_checkdate(&part(5, 2), &part(8, 2), &part(0, 4));
            if !valid {
                errors.add(
                    ctx,
                    &format!("site_invalid_{field}"),
                    "Both registration and last updated dates must be valid dates.",
                    Value::Null,
                );
                break;
            }
        }
    }
    if errors.has_errors() {
        return;
    }
    let domain = get(data, "domain").map(lossy).unwrap_or_default();
    let path = get(data, "path").map(lossy).unwrap_or_default();
    let network_id = get(data, "network_id").map_or(0, Value::to_int);
    let changed = match old_site {
        None => true,
        Some(old) => {
            domain != site_prop(old, "domain")
                || path != site_prop(old, "path")
                || network_id != site_int(old, "network_id")
        }
    };
    if changed && super::functions::domain_exists(ctx, &domain, &path, network_id).to_bool() {
        errors.add(ctx, "site_taken", "Sorry, that site already exists!", Value::Null);
    }
}

/// The `wp_validate_site_data` action callback: validates into the pending
/// by-reference error.
pub(crate) fn wp_validate_site_data_action(ctx: &mut Ctx, args: &[Value]) {
    let data = match args.get(1) {
        Some(Value::Array(data)) => data.clone(),
        _ => PhpArray::new(),
    };
    let old_site = args.get(2).and_then(site_from_value);
    let mut errors = ms_state(ctx).pending_errors.pop().unwrap_or_default();
    wp_validate_site_data(ctx, &mut errors, &data, old_site.as_ref());
    ms_state(ctx).pending_errors.push(errors);
}

/// `wp_initialize_site( $site_id, $args )`: creates the site's tables and
/// fills them like a fresh install (options, roles, site meta, default
/// content), then makes `$args['user_id']` its administrator.
pub fn wp_initialize_site(
    ctx: &mut Ctx,
    site_id: i64,
    args: &PhpArray,
) -> Result<bool, WpErrorObj> {
    if site_id == 0 {
        return Err(wp_error(ctx, "site_empty_id", "Site ID must not be empty."));
    }
    let Some(site) = get_site(ctx, site_id) else {
        return Err(wp_error(ctx, "site_invalid_id", "Site with the ID does not exist."));
    };
    if wp_is_site_initialized(ctx, site_id) {
        return Err(wp_error(
            ctx,
            "site_already_initialized",
            "The site appears to be already initialized.",
        ));
    }
    let network_id = site_int(&site, "network_id");
    let mut network = match oxipress_query::wp_network::WpNetwork::get_instance(ctx, network_id) {
        Ok(Some(network)) => network,
        _ => super::current_network(ctx),
    };
    let main_site_id = network.get_main_site_id(ctx).unwrap_or(1);
    let id = site_int(&site, "id");

    let mut defaults = PhpArray::new();
    defaults.insert(k("user_id"), Value::Int(0));
    defaults.insert(k("title"), s(&format!("Site {id}")));
    defaults.insert(k("options"), Value::Array(PhpArray::new()));
    defaults.insert(k("meta"), Value::Array(PhpArray::new()));
    let args = parse_args(args, &defaults);
    let args = match apply_filters(
        ctx,
        "wp_initialize_site_args",
        Value::Array(args.clone()),
        &[
            site_value(&site),
            Value::Object {
                class: "WP_Network".into(),
                properties: network.to_summary(),
            },
        ],
    ) {
        Value::Array(filtered) => filtered,
        _ => args,
    };

    let orig_installing = ctx.installing;
    ctx.installing = true;
    let switch = current_blog_id(ctx) != id;
    if switch {
        ctx.switch_to_blog(id);
    }
    let result = initialize_switched_site(ctx, &site, &network, main_site_id, &args);
    if switch {
        ctx.restore_current_blog();
    }
    ctx.installing = orig_installing;
    result.map_err(|message| wp_error(ctx, "site_initialization_failed", &message))?;
    Ok(true)
}

/// The part of `wp_initialize_site()` that runs switched to the new site.
fn initialize_switched_site(
    ctx: &mut Ctx,
    site: &WpSite,
    network: &oxipress_query::wp_network::WpNetwork,
    main_site_id: i64,
    args: &PhpArray,
) -> Result<(), String> {
    let id = site_int(site, "id");
    // make_db_current_silent( 'blog' ).
    ctx.database
        .create_blog_tables(&mut ctx.connection, id)
        .map_err(|e| e.to_string())?;

    let network_value = Value::Int(network.id());
    let mut home_scheme = "http";
    let mut siteurl_scheme = "http";
    if !crate::ms::load::is_subdomain_install(ctx) {
        let main_home = super::blogs::get_blog_option(ctx, main_site_id, "home", Value::Bool(false));
        if lossy(&main_home).starts_with("https:") {
            home_scheme = "https";
        }
        let network_siteurl = oxipress_options::site::get_network(
            ctx,
            &network_value,
            "siteurl",
            Value::Bool(false),
        )
        .unwrap_or(Value::Bool(false));
        if lossy(&network_siteurl).starts_with("https:") {
            siteurl_scheme = "https";
        }
    }
    let domain = site_prop(site, "domain");
    let path = site_prop(site, "path");
    let home = format!("{home_scheme}://{domain}{path}");
    let home = home.trim_end_matches(['/', '\\']).to_string();
    let siteurl = format!("{siteurl_scheme}://{domain}{path}");
    let siteurl = siteurl.trim_end_matches(['/', '\\']).to_string();
    let ms_files_rewriting = oxipress_options::site::get_network(
        ctx,
        &network_value,
        "ms_files_rewriting",
        Value::Bool(false),
    )
    .unwrap_or(Value::Bool(false));
    let upload_path = if ms_files_rewriting.to_bool() {
        s(&format!("wp-content/blogs.dir/{id}/files"))
    } else {
        super::blogs::get_blog_option(ctx, main_site_id, "upload_path", Value::Bool(false))
    };
    let wplang = oxipress_options::site::get_network(ctx, &network_value, "WPLANG", Value::Bool(false))
        .unwrap_or(Value::Bool(false));
    let title = args.get(&k("title")).cloned().unwrap_or(s(""));
    let title = oxipress_formatting::deep::wp_unslash(title);

    let mut options = PhpArray::new();
    options.insert(k("home"), s(&home));
    options.insert(k("siteurl"), s(&siteurl));
    options.insert(k("blogname"), title);
    options.insert(k("admin_email"), s(""));
    options.insert(k("upload_path"), upload_path);
    options.insert(k("blog_public"), Value::Int(site_int(site, "public")));
    options.insert(k("WPLANG"), wplang);
    if let Some(Value::Array(extra)) = args.get(&k("options")) {
        for (key, value) in extra.iter() {
            options.insert(key.clone(), value.clone());
        }
    }
    let theme = options
        .get(&k("stylesheet"))
        .map(lossy)
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| "twentytwentyfive".to_string());
    oxipress_admin::install::populate_options(
        ctx,
        &oxipress_admin::install::Defaults {
            url: &siteurl,
            theme: &theme,
        },
        &options,
    )
    .map_err(|e| e.to_string())?;
    oxipress_options::update(
        ctx,
        "oxipress_db_version",
        s(oxipress_db::OXIPRESS_DB_VERSION),
        &Value::Bool(false),
    )
    .map_err(|e| e.to_string())?;
    let _ = clean_blog_cache(ctx, id);
    oxipress_auth::roles::populate(ctx).map_err(|e| e.to_string())?;
    ctx.roles = Default::default();

    // populate_site_meta( $site->id, $args['meta'] ).
    if is_site_meta_supported(ctx)
        && let Some(Value::Array(meta)) = args.get(&k("meta"))
    {
        let meta = apply_filters(ctx, "populate_site_meta", Value::Array(meta.clone()), &[Value::Int(id)]);
        if let Value::Array(meta) = meta {
            for (key, value) in meta.iter() {
                add_site_meta(ctx, id, &super::key_string(key), value.clone(), false);
            }
        }
    }

    let table_prefix = ctx.table_prefix();
    let base = ctx.base_prefix();
    ctx.query_execute(&format!(
        "DELETE FROM `{base}usermeta` WHERE meta_key IN ({}, {})",
        sql_quote(&format!("{table_prefix}user_level")),
        sql_quote(&format!("{table_prefix}capabilities"))
    ))
    .map_err(|e| e.to_string())?;
    ctx.cache.flush_group(b"user_meta");

    let user_id = args.get(&k("user_id")).map_or(0, Value::to_int).max(0) as u64;
    let title = options.get(&k("blogname")).map(lossy).unwrap_or_default();
    crate::admin::multisite_ops::wp_install_defaults(ctx, user_id, &title, &siteurl)?;
    crate::admin::multisite_ops::add_user_to_blog(ctx, id, user_id, "administrator")?;
    let manages_network =
        oxipress_auth::capabilities::user_can(ctx, user_id as i64, b"manage_network", &[])
            .unwrap_or(false);
    if user_id > 0 && !manages_network {
        let primary = oxipress_query::cache::get_meta_single(
            ctx,
            oxipress_query::cache::MetaGroup::User,
            user_id as i64,
            b"primary_blog",
        )
        .map_err(|e| e.to_string())?;
        if primary.is_none_or(|v| v.is_empty() || v == b"0") {
            oxipress_model::meta::update(
                ctx,
                oxipress_model::meta::MetaType::User,
                user_id,
                b"primary_blog",
                Value::Int(id),
            )
            .map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// `wp_uninitialize_site( $site_id )`: removes the site's users, drops its
/// tables (`wpmu_drop_tables` filter) and deletes its uploads directory
/// contents (`wpmu_delete_blog_upload_dir` filter).
pub fn wp_uninitialize_site(ctx: &mut Ctx, site_id: i64) -> Result<bool, WpErrorObj> {
    if site_id == 0 {
        return Err(wp_error(ctx, "site_empty_id", "Site ID must not be empty."));
    }
    let Some(site) = get_site(ctx, site_id) else {
        return Err(wp_error(ctx, "site_invalid_id", "Site with the ID does not exist."));
    };
    if !wp_is_site_initialized(ctx, site_id) {
        return Err(wp_error(
            ctx,
            "site_already_uninitialized",
            "The site appears to be already uninitialized.",
        ));
    }
    let id = site_int(&site, "id");
    let blog_prefix = ctx.database.blog_prefix(id);
    let base = ctx.base_prefix();
    let users = ctx
        .query_column(&format!(
            "SELECT user_id FROM `{base}usermeta` WHERE meta_key = {}",
            sql_quote(&format!("{blog_prefix}capabilities"))
        ))
        .unwrap_or_default();
    for user in users {
        let user_id = Value::String(user).to_int().max(0) as u64;
        let _ = crate::admin::multisite_ops::remove_user_from_blog(ctx, id, user_id);
    }

    let switch = current_blog_id(ctx) != id;
    if switch {
        ctx.switch_to_blog(id);
    }
    // wp_get_upload_dir()['basedir'] of a site other than the main site:
    // `wp-content/uploads/sites/{id}` (multisite without ms-files rewriting).
    let basedir = if super::is_main_site(ctx, Some(id)) {
        String::new()
    } else {
        crate::login::INSTALL_ROOT
            .get()
            .map(|root| {
                root.join("wp-content")
                    .join("uploads")
                    .join("sites")
                    .join(id.to_string())
                    .to_string_lossy()
                    .into_owned()
            })
            .unwrap_or_default()
    };
    let mut tables = PhpArray::new();
    for table in oxipress_db::schema::BLOG_TABLES {
        tables.insert(k(table), s(&format!("{blog_prefix}{table}")));
    }
    let drop_tables = apply_filters(ctx, "wpmu_drop_tables", Value::Array(tables), &[Value::Int(id)]);
    if let Value::Array(drop_tables) = drop_tables {
        for (_, table) in drop_tables.iter() {
            let _ = ctx.query_execute(&format!("DROP TABLE IF EXISTS `{}`", lossy(table)));
        }
    }
    let dir = apply_filters(ctx, "wpmu_delete_blog_upload_dir", s(&basedir), &[Value::Int(id)]);
    let top_dir = lossy(&dir).trim_end_matches('/').to_string();
    if !top_dir.is_empty() {
        delete_directory_contents(std::path::Path::new(&top_dir));
    }
    if switch {
        ctx.restore_current_blog();
    }
    Ok(true)
}

/// The directory walk of `wp_uninitialize_site()`: unlinks every file below
/// `top`, then removes the emptied subdirectories (deepest first), keeping
/// `top` itself.
fn delete_directory_contents(top: &std::path::Path) {
    let mut stack = vec![top.to_path_buf()];
    let mut index = 0;
    while index < stack.len() {
        if let Ok(entries) = std::fs::read_dir(&stack[index]) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.is_file() {
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
        index += 1;
    }
    for dir in stack.iter().rev() {
        if dir != top {
            let _ = std::fs::remove_dir(dir);
        }
    }
}

/// `wp_is_site_initialized( $site_id )`: whether the site's `posts` table
/// exists (`pre_wp_is_site_initialized` can answer first).
pub fn wp_is_site_initialized(ctx: &mut Ctx, site_id: i64) -> bool {
    let pre = apply_filters(
        ctx,
        "pre_wp_is_site_initialized",
        Value::Null,
        &[Value::Int(site_id)],
    );
    if !matches!(pre, Value::Null) {
        return pre.to_bool();
    }
    let posts = format!("{}posts", ctx.database.blog_prefix(site_id));
    ctx.query_rows(&format!("SELECT 1 FROM `{posts}` LIMIT 1")).is_ok()
}

/// `is_site_meta_supported()`: whether the `blogmeta` table exists, cached in
/// the main network's `site_meta_supported` option.
pub fn is_site_meta_supported(ctx: &mut Ctx) -> bool {
    if !ctx.is_multisite {
        return false;
    }
    let network = Value::Int(1);
    let supported =
        oxipress_options::site::get_network(ctx, &network, "site_meta_supported", Value::Bool(false))
            .unwrap_or(Value::Bool(false));
    if !matches!(supported, Value::Bool(false)) {
        return supported.to_bool();
    }
    let blogmeta = format!("{}blogmeta", ctx.base_prefix());
    let exists = ctx
        .query_rows(&format!("SELECT 1 FROM `{blogmeta}` LIMIT 1"))
        .is_ok();
    let _ = oxipress_options::site::update_network(
        ctx,
        &network,
        "site_meta_supported",
        Value::Int(i64::from(exists)),
    );
    exists
}

/// `add_site_meta( $site_id, $meta_key, $meta_value, $unique )`.
pub fn add_site_meta(ctx: &mut Ctx, site_id: i64, meta_key: &str, meta_value: Value, unique: bool) -> Value {
    match oxipress_model::meta::add(
        ctx,
        oxipress_model::meta::MetaType::Blog,
        site_id.max(0) as u64,
        meta_key.as_bytes(),
        meta_value,
        unique,
    ) {
        Ok(Some(id)) => Value::Int(id as i64),
        _ => Value::Bool(false),
    }
}

/// `delete_site_meta( $site_id, $meta_key, $meta_value )`.
pub fn delete_site_meta(ctx: &mut Ctx, site_id: i64, meta_key: &str, meta_value: &Value) -> bool {
    oxipress_model::meta::delete_matching(
        ctx,
        oxipress_model::meta::MetaType::Blog,
        site_id.max(0) as u64,
        meta_key.as_bytes(),
        Some(meta_value),
    )
    .unwrap_or(false)
}

/// `get_site_meta( $site_id, $key, $single )`: one value (`$single`), every
/// value of the key, or all meta (empty key), read through the `blog_meta`
/// cache. The `get_blog_metadata` short-circuit is honored.
pub fn get_site_meta(ctx: &mut Ctx, site_id: i64, key: &str, single: bool) -> Value {
    if site_id <= 0 {
        return Value::Bool(false);
    }
    let check = apply_filters(
        ctx,
        "get_blog_metadata",
        Value::Null,
        &[Value::Int(site_id), s(key), Value::Bool(single), s("blog")],
    );
    if !matches!(check, Value::Null) {
        return match (single, &check) {
            (true, Value::Array(list)) => list.iter().next().map(|(_, v)| v.clone()).unwrap_or(Value::Null),
            _ => check,
        };
    }
    let cache = oxipress_query::ms_site::update_sitemeta_cache(ctx, &[site_id]).unwrap_or(Value::Bool(false));
    let metas = match cache {
        Value::Array(cache) => match cache.get(&Key::Int(site_id)) {
            Some(Value::Array(metas)) => metas.clone(),
            _ => PhpArray::new(),
        },
        _ => PhpArray::new(),
    };
    let decode = |v: &Value| oxipress_php::decode_stored(&v.to_string_bytes());
    if key.is_empty() {
        return Value::Array(metas);
    }
    match metas.get(&k(key)) {
        Some(Value::Array(values)) => {
            if single {
                values.iter().next().map(|(_, v)| decode(v)).unwrap_or(s(""))
            } else {
                let mut out = PhpArray::new();
                for (i, (_, v)) in values.iter().enumerate() {
                    out.insert(Key::Int(i as i64), decode(v));
                }
                Value::Array(out)
            }
        }
        _ if single => s(""),
        _ => Value::Array(PhpArray::new()),
    }
}

/// `update_site_meta( $site_id, $meta_key, $meta_value, $prev_value )`.
pub fn update_site_meta(ctx: &mut Ctx, site_id: i64, meta_key: &str, meta_value: Value) -> Value {
    oxipress_model::meta::update_value(
        ctx,
        oxipress_model::meta::MetaType::Blog,
        site_id.max(0) as u64,
        meta_key.as_bytes(),
        meta_value,
    )
    .unwrap_or(Value::Bool(false))
}

/// `delete_site_meta_by_key( $meta_key )` = `delete_metadata( 'blog', null,
/// $meta_key, '', true )`: removes the key from every site.
pub fn delete_site_meta_by_key(ctx: &mut Ctx, meta_key: &str) -> bool {
    if meta_key.is_empty() {
        return false;
    }
    let check = apply_filters(
        ctx,
        "delete_blog_metadata",
        Value::Null,
        &[Value::Null, s(meta_key), s(""), Value::Bool(true)],
    );
    if !matches!(check, Value::Null) {
        return check.to_bool();
    }
    let blogmeta = format!("{}blogmeta", ctx.base_prefix());
    let Ok(rows) = ctx.query_rows(&format!(
        "SELECT meta_id, blog_id FROM `{blogmeta}` WHERE meta_key = {}",
        sql_quote(meta_key)
    )) else {
        return false;
    };
    if rows.is_empty() {
        return false;
    }
    let col = |row: &oxipress_query::Row, name: &str| {
        row.iter()
            .find(|(c, _)| c == name)
            .and_then(|(_, v)| v.clone())
            .map(|v| Value::String(v).to_int())
            .unwrap_or(0)
    };
    let mut meta_ids = PhpArray::new();
    let mut object_ids = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        meta_ids.insert(Key::Int(i as i64), Value::Int(col(row, "meta_id")));
        object_ids.push(col(row, "blog_id"));
    }
    for &object_id in &object_ids {
        do_action(
            ctx,
            "delete_blog_meta",
            &[Value::Array(meta_ids.clone()), Value::Int(object_id), s(meta_key), s("")],
        );
    }
    let Ok(count) = ctx.query_execute(&format!(
        "DELETE FROM `{blogmeta}` WHERE meta_key = {}",
        sql_quote(meta_key)
    )) else {
        return false;
    };
    if count == 0 {
        return false;
    }
    for &object_id in &object_ids {
        let _ = ctx.cache.delete(&Value::Int(object_id), b"blog_meta");
    }
    for &object_id in &object_ids {
        do_action(
            ctx,
            "deleted_blog_meta",
            &[Value::Array(meta_ids.clone()), Value::Int(object_id), s(meta_key), s("")],
        );
    }
    true
}

/// `wp_maybe_update_network_site_counts_on_update( $new_site, $old_site )`:
/// a new, deleted or moved site updates the network site counts.
pub fn wp_maybe_update_network_site_counts_on_update(
    ctx: &mut Ctx,
    new_site: &WpSite,
    old_site: Option<&WpSite>,
) {
    let new_network = site_int(new_site, "network_id");
    let Some(old_site) = old_site else {
        super::functions::wp_maybe_update_network_site_counts(ctx, Some(new_network));
        return;
    };
    let old_network = site_int(old_site, "network_id");
    if new_network != old_network {
        super::functions::wp_maybe_update_network_site_counts(ctx, Some(new_network));
        super::functions::wp_maybe_update_network_site_counts(ctx, Some(old_network));
    }
}

/// `wp_maybe_transition_site_statuses_on_update( $new_site, $old_site )`:
/// fires the legacy status hooks (`make_spam_blog`, `archive_blog`,
/// `update_blog_public`, ...) for the flags that changed.
pub fn wp_maybe_transition_site_statuses_on_update(
    ctx: &mut Ctx,
    new_site: &WpSite,
    old_site: Option<&WpSite>,
) {
    let site_id = Value::Int(site_int(new_site, "id"));
    let empty = WpSite::new(&PhpArray::new());
    let old_site = old_site.unwrap_or(&empty);
    let pairs = [
        ("spam", "make_spam_blog", "make_ham_blog"),
        ("mature", "mature_blog", "unmature_blog"),
        ("archived", "archive_blog", "unarchive_blog"),
        ("deleted", "make_delete_blog", "make_undelete_blog"),
    ];
    for (field, on, off) in pairs {
        let new = site_prop(new_site, field);
        if new != site_prop(old_site, field) {
            let hook = if new == "1" { on } else { off };
            do_action(ctx, hook, std::slice::from_ref(&site_id));
        }
    }
    let public = site_prop(new_site, "public");
    if public != site_prop(old_site, "public") {
        do_action(ctx, "update_blog_public", &[site_id, s(&public)]);
    }
}

/// `wp_maybe_clean_new_site_cache_on_update( $new_site, $old_site )`: a
/// changed domain or path also cleans the new site's lookup caches.
pub fn wp_maybe_clean_new_site_cache_on_update(ctx: &mut Ctx, new_site: &WpSite, old_site: &WpSite) {
    if site_prop(old_site, "domain") != site_prop(new_site, "domain")
        || site_prop(old_site, "path") != site_prop(new_site, "path")
    {
        let _ = clean_blog_cache(ctx, site_int(new_site, "id"));
    }
}

/// `wp_update_blog_public_option_on_site_update( $site_id, $is_public )`:
/// keeps the site's `blog_public` option in step with `wp_blogs.public`.
pub fn wp_update_blog_public_option_on_site_update(ctx: &mut Ctx, site_id: i64, is_public: Value) {
    // Bail if the site's database tables do not exist (yet).
    if !wp_is_site_initialized(ctx, site_id) {
        return;
    }
    super::blogs::update_blog_option(ctx, site_id, "blog_public", is_public);
}

/// `wp_check_site_meta_support_prefilter( $check )`: short-circuits the site
/// meta functions with false while the `blogmeta` table is missing.
pub fn wp_check_site_meta_support_prefilter(ctx: &mut Ctx, check: Value) -> Value {
    if !is_site_meta_supported(ctx) {
        let blogmeta = format!("{}blogmeta", ctx.base_prefix());
        oxipress_hooks::doing_it_wrong(
            ctx,
            b"wp_check_site_meta_support_prefilter",
            format!(
                "The {blogmeta} table is not installed. Please run the network database upgrade."
            )
            .as_bytes(),
            b"5.1.0",
            false,
        );
        return Value::Bool(false);
    }
    check
}

/// `option( 'blogname' )` etc. for a site that may not be the current one.
pub(crate) fn site_option_of(ctx: &mut Ctx, site_id: i64, name: &str) -> Value {
    if site_id == current_blog_id(ctx) {
        return option(ctx, name);
    }
    super::blogs::get_blog_option(ctx, site_id, name, Value::Bool(false))
}

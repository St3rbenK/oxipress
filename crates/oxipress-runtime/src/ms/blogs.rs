//! `wp-includes/ms-blogs.php`: site details, per-site options, the site
//! status flags and the switched-site state.

use super::{Ctx, current_blog_id, current_network_id, k, lossy, s, site_int, site_prop};
use crate::ms::site::{get_site, wp_update_site};
use oxipress_hooks::{apply_filters, do_action};
use oxipress_php::{Key, PhpArray, Value};
use oxipress_query::QueryContext as _;
use oxipress_query::wp_site::WpSite;

/// `wpmu_update_blogs_date()`: stamps the current site's `last_updated`.
pub fn wpmu_update_blogs_date(ctx: &mut Ctx) {
    let site_id = current_blog_id(ctx);
    let mut details = PhpArray::new();
    details.insert(k("last_updated"), s(&super::current_time_mysql(ctx, true)));
    update_blog_details(ctx, site_id, &details);
    do_action(ctx, "wpmu_blog_updated", &[Value::Int(site_id)]);
}

/// `get_blogaddress_by_id( $blog_id )`: the site's full URL, with the scheme
/// of its home URL.
pub fn get_blogaddress_by_id(ctx: &mut Ctx, blog_id: i64) -> String {
    let Some(site) = get_site(ctx, blog_id) else {
        return String::new();
    };
    let home = lossy(&crate::ms::site::site_option_of(ctx, blog_id, "home"));
    let scheme = home
        .split_once("://")
        .map(|(scheme, _)| scheme)
        .filter(|scheme| !scheme.is_empty() && !scheme.contains('/'))
        .unwrap_or("http")
        .to_string();
    let url = format!(
        "{scheme}://{}{}",
        site_prop(&site, "domain"),
        site_prop(&site, "path")
    );
    esc_url(ctx, &url)
}

fn esc_url(ctx: &mut Ctx, url: &str) -> String {
    crate::login::esc_url(ctx, url.as_bytes())
        .map(|url| String::from_utf8_lossy(&url).into_owned())
        .unwrap_or_default()
}

/// `get_blogaddress_by_name( $blogname )`: the URL a site with that slug has
/// (`www` for `main` on subdomain installs).
pub fn get_blogaddress_by_name(ctx: &mut Ctx, blogname: &str) -> String {
    let url = if super::load::is_subdomain_install(ctx) {
        let blogname = if blogname == "main" { "www" } else { blogname };
        let home = crate::admin::multisite_ops::network_home_url(ctx, "");
        let mut url = home.trim_end_matches('/').to_string();
        if !blogname.is_empty()
            && let Some(at) = url.find("://")
            && !url[..at].contains('.')
        {
            url = format!("{}{blogname}.{}", &url[..at + 3], &url[at + 3..]);
        }
        url
    } else {
        crate::admin::multisite_ops::network_home_url(ctx, blogname)
    };
    esc_url(ctx, &format!("{url}/"))
}

/// `get_id_from_blogname( $slug )`: the ID of the site with that slug on the
/// current network.
pub fn get_id_from_blogname(ctx: &mut Ctx, slug: &str) -> Option<i64> {
    let network = super::current_network(ctx);
    let slug = slug.trim_matches('/');
    let (domain, path) = if super::load::is_subdomain_install(ctx) {
        let base = network.domain.strip_prefix("www.").unwrap_or(&network.domain);
        (format!("{slug}.{base}"), network.path.clone())
    } else {
        (network.domain.clone(), format!("{}{slug}/", network.path))
    };
    let mut args = PhpArray::new();
    args.insert(k("number"), Value::Int(1));
    args.insert(k("fields"), s("ids"));
    args.insert(k("domain"), s(&domain));
    args.insert(k("path"), s(&path));
    args.insert(k("update_site_meta_cache"), Value::Bool(false));
    super::functions::first_site_id(ctx, args)
}

/// `get_blog_details( $fields, $get_all )` for a site ID (0 = current site)
/// or slug: the site with its `blogname`, `siteurl`, `post_count` and `home`
/// when `$get_all`, cached in `blog-details`.
pub fn get_blog_details(ctx: &mut Ctx, fields: &Value, get_all: bool) -> Option<WpSite> {
    let blog_id = match fields {
        Value::Array(fields) => {
            if let Some(id) = fields.get(&k("blog_id")) {
                id.to_int()
            } else if let (Some(domain), Some(path)) =
                (fields.get(&k("domain")), fields.get(&k("path")))
            {
                let (domain, path) = (lossy(domain), lossy(path));
                lookup_blog_id(ctx, &domain, Some(&path))?
            } else if let Some(domain) = fields.get(&k("domain"))
                && super::load::is_subdomain_install(ctx)
            {
                lookup_blog_id(ctx, &lossy(domain), None)?
            } else {
                return None;
            }
        }
        _ if !fields.to_bool() => current_blog_id(ctx),
        Value::String(slug) if Value::String(slug.clone()).numeric_value().is_none() => {
            get_id_from_blogname(ctx, &String::from_utf8_lossy(slug))?
        }
        other => other.to_int(),
    };
    let all = if get_all { "" } else { "short" };
    let cache_key = s(&format!("{blog_id}{all}"));
    if let Ok(lookup) = ctx.cache.get(&cache_key, b"blog-details", false)
        && lookup.found
    {
        match lookup.value {
            Value::Int(-1) => return None,
            Value::Array(props) | Value::Object { properties: props, .. } => {
                return Some(WpSite::new(&props));
            }
            _ => {
                let _ = ctx.cache.delete(&cache_key, b"blog-details");
            }
        }
    }
    let mut details = None;
    // Try the other cache.
    let other_key = if get_all {
        s(&format!("{blog_id}short"))
    } else {
        Value::Int(blog_id)
    };
    if let Ok(lookup) = ctx.cache.get(&other_key, b"blog-details", false)
        && lookup.found
    {
        match lookup.value {
            Value::Int(-1) if !get_all => return None,
            Value::Array(props) | Value::Object { properties: props, .. } => {
                if !get_all {
                    return Some(WpSite::new(&props));
                }
                details = Some(WpSite::new(&props));
            }
            _ => {
                if !get_all {
                    let _ = ctx.cache.delete(&other_key, b"blog-details");
                }
            }
        }
    }
    let mut details = match details {
        Some(details) => details,
        None => match WpSite::get_instance(ctx, blog_id).ok().flatten() {
            Some(site) => site,
            None => {
                let _ = ctx
            .cache
                    .set(&Value::Int(blog_id), Value::Int(-1), b"blog-details", 0);
                return None;
            }
        },
    };
    if !get_all {
        let _ = ctx
            .cache
            .set(&cache_key, Value::Array(details.props.clone()), b"blog-details", 0);
        return Some(details);
    }
    let switched = current_blog_id(ctx) != blog_id;
    if switched {
        ctx.switch_to_blog(blog_id);
    }
    for name in ["blogname", "siteurl", "post_count", "home"] {
        let value = super::option(ctx, name);
        details.props.insert(k(name), value);
    }
    if switched {
        ctx.restore_current_blog();
    }
    if ctx.hooks.has("blog_details", None, None).to_bool() {
        oxipress_hooks::deprecated_hook(ctx, b"blog_details", b"4.7.0", b"site_details", b"", false);
        let filtered = apply_filters(ctx, "blog_details", super::site_value(&details), &[]);
        if let Some(site) = super::site_from_value(&filtered) {
            details = site;
        }
    }
    let _ = ctx
            .cache
        .set(&cache_key, Value::Array(details.props.clone()), b"blog-details", 0);
    let lookup = oxipress_php::functions::md5_hex(
        format!("{}{}", site_prop(&details, "domain"), site_prop(&details, "path")).as_bytes(),
    );
    let _ = ctx.cache.set(
        &s(&lookup),
        Value::Array(details.props.clone()),
        b"blog-lookup",
        0,
    );
    Some(details)
}

/// The `wp_blogs` lookup of `get_blog_details()` by domain (and path),
/// preferring the `www.`-less domain.
fn lookup_blog_id(ctx: &mut Ctx, domain: &str, path: Option<&str>) -> Option<i64> {
    let blogs = format!("{}blogs", ctx.base_prefix());
    let domains = match domain.strip_prefix("www.") {
        Some(nowww) => format!("{}, {}", super::sql_quote(nowww), super::sql_quote(domain)),
        None => super::sql_quote(domain),
    };
    let path_sql = path
        .map(|p| format!(" AND path = {}", super::sql_quote(p)))
        .unwrap_or_default();
    let rows = ctx
        .query_rows(&format!(
            "SELECT * FROM {blogs} WHERE domain IN ({domains}){path_sql} ORDER BY CHAR_LENGTH(domain) DESC LIMIT 1"
        ))
        .ok()?;
    let row = rows.first()?;
    let mut props = PhpArray::new();
    for (col, val) in row {
        props.insert(
            Key::from_bytes(col.as_bytes().to_vec()),
            val.clone().map_or(Value::Null, Value::String),
        );
    }
    let blog_id = props.get(&k("blog_id")).map_or(0, Value::to_int);
    let _ = ctx.cache.set(
        &s(&format!("{blog_id}short")),
        Value::Array(props),
        b"blog-details",
        0,
    );
    Some(blog_id)
}

/// `refresh_blog_details( $blog_id )`: cleans the site's caches (the current
/// site for 0).
pub fn refresh_blog_details(ctx: &mut Ctx, blog_id: i64) {
    let blog_id = if blog_id == 0 {
        current_blog_id(ctx)
    } else {
        blog_id
    };
    let _ = oxipress_query::ms_site::clean_blog_cache(ctx, blog_id);
}

/// `update_blog_details( $blog_id, $details )`: `wp_update_site()` with the
/// given `wp_blogs` columns.
pub fn update_blog_details(ctx: &mut Ctx, blog_id: i64, details: &PhpArray) -> bool {
    if details.is_empty() {
        return false;
    }
    wp_update_site(ctx, blog_id, details).is_ok()
}

/// `clean_site_details_cache( $site_id )`: drops the site's `site-details`
/// and `blog-details` entries (the current site for 0).
pub fn clean_site_details_cache(ctx: &mut Ctx, site_id: i64) {
    let site_id = if site_id == 0 {
        current_blog_id(ctx)
    } else {
        site_id
    };
    let _ = ctx.cache.delete(&Value::Int(site_id), b"site-details");
    let _ = ctx.cache.delete(&Value::Int(site_id), b"blog-details");
}

/// `get_blog_option( $id, $option, $default_value )`: an option of another
/// site, filtered through `blog_option_{$option}`.
pub fn get_blog_option(ctx: &mut Ctx, id: i64, option: &str, default: Value) -> Value {
    let id = if id == 0 { current_blog_id(ctx) } else { id };
    if current_blog_id(ctx) == id {
        return oxipress_options::get(ctx, option, Some(default)).unwrap_or(Value::Bool(false));
    }
    ctx.switch_to_blog(id);
    let value = oxipress_options::get(ctx, option, Some(default)).unwrap_or(Value::Bool(false));
    ctx.restore_current_blog();
    apply_filters(ctx, &format!("blog_option_{option}"), value, &[Value::Int(id)])
}

/// `add_blog_option( $id, $option, $value )`.
pub fn add_blog_option(ctx: &mut Ctx, id: i64, option: &str, value: Value) -> bool {
    let id = if id == 0 { current_blog_id(ctx) } else { id };
    if current_blog_id(ctx) == id {
        return oxipress_options::add(ctx, option, value, &Value::Null).unwrap_or(false);
    }
    ctx.switch_to_blog(id);
    let result = oxipress_options::add(ctx, option, value, &Value::Null).unwrap_or(false);
    ctx.restore_current_blog();
    result
}

/// `delete_blog_option( $id, $option )`.
pub fn delete_blog_option(ctx: &mut Ctx, id: i64, option: &str) -> bool {
    let id = if id == 0 { current_blog_id(ctx) } else { id };
    if current_blog_id(ctx) == id {
        return oxipress_options::delete(ctx, option).unwrap_or(false);
    }
    ctx.switch_to_blog(id);
    let result = oxipress_options::delete(ctx, option).unwrap_or(false);
    ctx.restore_current_blog();
    result
}

/// `update_blog_option( $id, $option, $value )`.
pub fn update_blog_option(ctx: &mut Ctx, id: i64, option: &str, value: Value) -> bool {
    if current_blog_id(ctx) == id {
        return oxipress_options::update(ctx, option, value, &Value::Null).unwrap_or(false);
    }
    ctx.switch_to_blog(id);
    let result = oxipress_options::update(ctx, option, value, &Value::Null).unwrap_or(false);
    ctx.restore_current_blog();
    result
}

/// `wp_switch_roles_and_user( $new_site_id, $old_site_id )` (on
/// `switch_blog`): the roles of the new site are reloaded. The runtime loads
/// roles lazily, so dropping them is `wp_roles()->for_site()`, and user
/// capabilities are read per site already (`WP_User::for_site()`); before
/// `init` nothing is loaded yet, so the reset is harmless there.
pub fn wp_switch_roles_and_user(ctx: &mut Ctx, new_site_id: i64, old_site_id: i64) {
    if new_site_id == old_site_id {
        return;
    }
    ctx.roles = Default::default();
}

/// `ms_is_switched()`.
pub fn ms_is_switched(ctx: &Ctx) -> bool {
    !ctx.switched_blogs.is_empty()
}

/// `is_archived( $id )`.
pub fn is_archived(ctx: &mut Ctx, id: i64) -> Value {
    get_blog_status(ctx, id, "archived")
}

/// `update_archived( $id, $archived )`.
pub fn update_archived(ctx: &mut Ctx, id: i64, archived: Value) -> Value {
    update_blog_status(ctx, id, "archived", archived.clone());
    archived
}

/// `update_blog_status( $blog_id, $pref, $value )`: sets one `wp_blogs`
/// column through `wp_update_site()`; false when that fails.
pub fn update_blog_status(ctx: &mut Ctx, blog_id: i64, pref: &str, value: Value) -> Value {
    const ALLOWED: [&str; 11] = [
        "site_id",
        "domain",
        "path",
        "registered",
        "last_updated",
        "public",
        "archived",
        "mature",
        "spam",
        "deleted",
        "lang_id",
    ];
    if !ALLOWED.contains(&pref) {
        return value;
    }
    let mut data = PhpArray::new();
    data.insert(k(pref), value.clone());
    match wp_update_site(ctx, blog_id, &data) {
        Ok(_) => value,
        Err(_) => Value::Bool(false),
    }
}

/// `get_blog_status( $id, $pref )`: one `wp_blogs` column of the site.
pub fn get_blog_status(ctx: &mut Ctx, id: i64, pref: &str) -> Value {
    if let Some(site) = get_site(ctx, id) {
        return match pref {
            "id" => Value::Int(site_int(&site, "id")),
            "network_id" => Value::Int(site_int(&site, "network_id")),
            _ => site.props.get(&k(pref)).cloned().unwrap_or(Value::Null),
        };
    }
    // The source selects the column name as a string literal (`SELECT %s`)
    // and so reads the name itself back when the row exists.
    let blogs = format!("{}blogs", ctx.base_prefix());
    let rows = ctx
        .query_rows(&format!(
            "SELECT {} AS pref FROM {blogs} WHERE blog_id = {id}",
            super::sql_quote(pref)
        ))
        .unwrap_or_default();
    rows.first()
        .and_then(|row| row.first())
        .and_then(|(_, v)| v.clone())
        .map_or(Value::Null, Value::String)
}

/// `get_last_updated( $deprecated, $start, $quantity )`: the network's
/// public sites, most recently updated first.
pub fn get_last_updated(ctx: &mut Ctx, deprecated: &str, start: i64, quantity: i64) -> Vec<PhpArray> {
    if !deprecated.is_empty() {
        oxipress_hooks::deprecated_argument(ctx, b"get_last_updated", b"MU", b"", false);
    }
    let blogs = format!("{}blogs", ctx.base_prefix());
    let network_id = current_network_id(ctx);
    let rows = ctx
        .query_rows(&format!(
            "SELECT blog_id, domain, path FROM {blogs} WHERE site_id = {network_id} AND public = '1' \
             AND archived = '0' AND mature = '0' AND spam = '0' AND deleted = '0' \
             AND last_updated != '0000-00-00 00:00:00' ORDER BY last_updated DESC limit {start}, {quantity}"
        ))
        .unwrap_or_default();
    rows.iter()
        .map(|row| {
            let mut out = PhpArray::new();
            for (col, val) in row {
                out.insert(
                    Key::from_bytes(col.as_bytes().to_vec()),
                    val.clone().map_or(Value::Null, Value::String),
                );
            }
            out
        })
        .collect()
}

fn post_type_is_public(post_type: &[u8]) -> bool {
    oxipress_model::post_api::get_post_type_object(&Value::String(post_type.to_vec()))
        .is_some_and(|object| object.public)
}

/// `_update_blog_date_on_post_publish( $new_status, $old_status, $post )`
/// (on `transition_post_status`): publishing, saving or unpublishing a public
/// post stamps the site's `last_updated`.
pub fn _update_blog_date_on_post_publish(
    ctx: &mut Ctx,
    new_status: &[u8],
    old_status: &[u8],
    post_type: &[u8],
) {
    if !post_type_is_public(post_type) {
        return;
    }
    if new_status != b"publish" && old_status != b"publish" {
        return;
    }
    // Post was freshly published, published post was saved, or published post was unpublished.
    wpmu_update_blogs_date(ctx);
}

/// `_update_blog_date_on_post_delete( $post_id )` (on `delete_post`):
/// deleting a published public post stamps the site's `last_updated`.
pub fn _update_blog_date_on_post_delete(ctx: &mut Ctx, post_id: i64) {
    let Ok(Some(post)) = oxipress_query::cache::get_post(ctx, post_id) else {
        return;
    };
    let post_type = oxipress_query::wp_query::post_field(&post, "post_type")
        .unwrap_or_default()
        .to_vec();
    if !post_type_is_public(&post_type) {
        return;
    }
    if oxipress_query::wp_query::post_field(&post, "post_status").unwrap_or_default() != b"publish" {
        return;
    }
    wpmu_update_blogs_date(ctx);
}

/// `_update_posts_count_on_delete( $post_id, $post )` (on
/// `after_delete_post`): deleting a published post recounts the posts.
pub fn _update_posts_count_on_delete(ctx: &mut Ctx, post_status: &[u8], post_type: &[u8]) {
    if post_status != b"publish" || post_type != b"post" {
        return;
    }
    super::functions::update_posts_count(ctx);
}

/// `_update_posts_count_on_transition_post_status( $new_status, $old_status,
/// $post )`: a post entering or leaving `publish` recounts the posts.
pub fn _update_posts_count_on_transition_post_status(
    ctx: &mut Ctx,
    new_status: &[u8],
    old_status: &[u8],
    post_type: &[u8],
) {
    if new_status == old_status {
        return;
    }
    if post_type != b"post" {
        return;
    }
    if new_status != b"publish" && old_status != b"publish" {
        return;
    }
    super::functions::update_posts_count(ctx);
}

/// `wp_count_sites( $network_id )`: the number of sites of the network, in
/// total and per status flag.
pub fn wp_count_sites(ctx: &mut Ctx, network_id: Option<i64>) -> PhpArray {
    let network_id = network_id
        .filter(|id| *id != 0)
        .unwrap_or_else(|| current_network_id(ctx));
    let mut args = PhpArray::new();
    args.insert(k("network_id"), Value::Int(network_id));
    args.insert(k("number"), Value::Int(1));
    args.insert(k("fields"), s("ids"));
    args.insert(k("no_found_rows"), Value::Bool(false));
    let mut counts = PhpArray::new();
    let found = |ctx: &mut Ctx, args: PhpArray| -> i64 {
        match oxipress_query::wp_site_query::SiteQuery::new(ctx, Some(&Value::Array(args))) {
            Ok(query) => query.found_sites,
            Err(_) => 0,
        }
    };
    let all = found(ctx, args.clone());
    counts.insert(k("all"), Value::Int(all));
    for status in ["public", "archived", "mature", "spam", "deleted"] {
        let mut status_args = args.clone();
        status_args.insert(k(status), Value::Int(1));
        let count = found(ctx, status_args);
        counts.insert(k(status), Value::Int(count));
    }
    counts
}

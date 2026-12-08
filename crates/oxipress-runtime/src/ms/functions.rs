//! `wp-includes/ms-functions.php`: signups and activation, site creation,
//! network counts, upload quotas and the multisite notification emails.

use super::{
    Ctx, current_blog_id, current_network, current_network_id, error_from_value, error_value, k,
    lossy, now, option, s, site_int, site_option, site_option_str, site_prop, sql_quote, wp_error,
};
use crate::ms::site::get_site;
use oxipress_hooks::class_wp_error::WpErrorObj;
use oxipress_hooks::{apply_filters, do_action};
use oxipress_php::{Key, PhpArray, Value};
use oxipress_query::QueryContext as _;
use oxipress_query::wp_network::WpNetwork;
use oxipress_query::wp_site::WpSite;

const KB_IN_BYTES: i64 = 1024;
const MB_IN_BYTES: i64 = 1024 * 1024;
const DAY_IN_SECONDS: i64 = 86_400;

fn get<'a>(arr: &'a PhpArray, name: &str) -> Option<&'a Value> {
    arr.get(&k(name))
}

fn list(items: &[&str]) -> Value {
    let mut out = PhpArray::new();
    for (i, item) in items.iter().enumerate() {
        out.insert(Key::Int(i as i64), s(item));
    }
    Value::Array(out)
}

fn values_of(value: &Value) -> Vec<String> {
    match value {
        Value::Array(arr) => arr.iter().map(|(_, v)| lossy(v)).collect(),
        _ => Vec::new(),
    }
}

fn row_get(row: &oxipress_query::Row, name: &str) -> String {
    row.iter()
        .find(|(c, _)| c.eq_ignore_ascii_case(name))
        .and_then(|(_, v)| v.as_deref())
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default()
}

fn row_array(row: &oxipress_query::Row) -> PhpArray {
    let mut out = PhpArray::new();
    for (col, val) in row {
        out.insert(
            Key::from_bytes(col.as_bytes().to_vec()),
            val.clone().map_or(Value::Null, Value::String),
        );
    }
    out
}

/// `mt_rand()`.
fn mt_rand() -> u32 {
    let mut bytes = [0u8; 4];
    let _ = getrandom::fill(&mut bytes);
    u32::from_le_bytes(bytes) & 0x7fff_ffff
}

/// `mysql2date( 'U', $mysql_gmt )` for a GMT `DATETIME`.
fn mysql_gmt_to_unix(date: &str) -> i64 {
    chrono::NaiveDateTime::parse_from_str(date, "%Y-%m-%d %H:%M:%S")
        .map(|t| t.and_utc().timestamp())
        .unwrap_or(0)
}

/// `$_SERVER['REMOTE_ADDR']`.
fn remote_addr(ctx: &Ctx) -> String {
    ctx.request_ip.clone().unwrap_or_default()
}

/// `wp_mail( $to, $subject, $message, $headers )`; a delivery failure is
/// reported as false, like PHPMailer's.
fn mail(ctx: &mut Ctx, to: &str, subject: &str, message: &str, headers: &str) -> bool {
    oxipress_mail::wp_mail(ctx, s(to), s(subject), s(message), s(headers), Value::Array(PhpArray::new()))
        .map(|sent| sent.to_bool())
        .unwrap_or(false)
}

fn specialchars_decode(text: &str) -> String {
    String::from_utf8_lossy(&oxipress_formatting::decode::wp_specialchars_decode(
        text.as_bytes(),
        oxipress_formatting::decode::Quotes::None,
    ))
    .into_owned()
}

fn esc_html(ctx: &mut Ctx, text: &str) -> String {
    crate::login::esc_html(ctx, text.as_bytes())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

fn esc_url(ctx: &mut Ctx, url: &str) -> String {
    crate::login::esc_url(ctx, url.as_bytes())
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

fn is_email(ctx: &mut Ctx, email: &str) -> bool {
    oxipress_formatting::email::is_email(ctx, email.as_bytes()).to_bool()
}

fn user_meta(ctx: &mut Ctx, user_id: i64, key: &str) -> Option<String> {
    oxipress_query::cache::get_meta_single(
        ctx,
        oxipress_query::cache::MetaGroup::User,
        user_id,
        key.as_bytes(),
    )
    .ok()
    .flatten()
    .map(|v| String::from_utf8_lossy(&v).into_owned())
}

fn update_user_meta(ctx: &mut Ctx, user_id: i64, key: &str, value: Value) {
    let _ = oxipress_model::meta::update(
        ctx,
        oxipress_model::meta::MetaType::User,
        user_id.max(0) as u64,
        key.as_bytes(),
        value,
    );
}

/// The user's login and email (`get_userdata()`).
fn user_login_email(ctx: &mut Ctx, user_id: i64) -> Option<(String, String)> {
    let base = ctx.base_prefix();
    let rows = ctx
        .query_rows(&format!(
            "SELECT user_login, user_email FROM `{base}users` WHERE ID = {user_id} LIMIT 1"
        ))
        .ok()?;
    let row = rows.first()?;
    Some((row_get(row, "user_login"), row_get(row, "user_email")))
}

/// The `From:` header of the signup and welcome emails: the network admin
/// email (or `support@` the network host) named after the network.
fn network_from_headers(ctx: &mut Ctx) -> (String, String) {
    let mut admin_email = site_option_str(ctx, "admin_email", "");
    if admin_email.is_empty() {
        let home = crate::admin::multisite_ops::network_home_url(ctx, "");
        let host = home
            .split_once("://")
            .map(|(_, rest)| rest.split(['/', ':']).next().unwrap_or(""))
            .unwrap_or("")
            .to_string();
        admin_email = format!("support@{host}");
    }
    let site_name = site_option_str(ctx, "site_name", "");
    let from_name = if site_name.is_empty() {
        "WordPress".to_string()
    } else {
        esc_html(ctx, &site_name)
    };
    let charset = lossy(&option(ctx, "blog_charset"));
    let headers = format!(
        "From: \"{from_name}\" <{admin_email}>\nContent-Type: text/plain; charset=\"{charset}\"\n"
    );
    (from_name, headers)
}

/// `get_sitestats()`: the network's site and user counts.
pub fn get_sitestats(ctx: &mut Ctx) -> PhpArray {
    let mut stats = PhpArray::new();
    stats.insert(k("blogs"), get_blog_count(ctx, None));
    stats.insert(k("users"), Value::Int(get_user_count(ctx, None)));
    stats
}

/// `get_user_count( $network_id )` on multisite: the `user_count` network option.
fn get_user_count(ctx: &mut Ctx, network_id: Option<i64>) -> i64 {
    let network = network_id.map_or(Value::Null, Value::Int);
    oxipress_options::site::get_network(ctx, &network, "user_count", Value::Int(-1))
        .map(|v| v.to_int())
        .unwrap_or(-1)
}

/// The sites a user belongs to (`get_blogs_of_user()`): every site of the
/// network where the user has capabilities, as `blog_id => wp_blogs row`.
/// Archived, spam and deleted sites are left out unless `all`.
pub(crate) fn user_blogs(ctx: &mut Ctx, user_id: i64, all: bool) -> Vec<(i64, PhpArray)> {
    if user_id <= 0 {
        return Vec::new();
    }
    let base = ctx.base_prefix();
    let keys = ctx
        .query_column(&format!(
            "SELECT meta_key FROM `{base}usermeta` WHERE user_id = {user_id} AND meta_key LIKE '%capabilities'"
        ))
        .unwrap_or_default();
    let rows = ctx
        .query_rows(&format!("SELECT * FROM `{base}blogs` ORDER BY blog_id ASC"))
        .unwrap_or_default();
    let mut out = Vec::new();
    for row in &rows {
        let blog_id = Value::String(row_get(row, "blog_id").into_bytes()).to_int();
        let key = format!("{}capabilities", ctx.database.blog_prefix(blog_id));
        if !keys.iter().any(|k| k.as_slice() == key.as_bytes()) {
            continue;
        }
        let arr = row_array(row);
        if !all
            && ["archived", "spam", "deleted"]
                .iter()
                .any(|f| row_get(row, f) == "1")
        {
            continue;
        }
        out.push((blog_id, arr));
    }
    out
}

/// `get_active_blog_for_user( $user_id )`: the user's primary site, or the
/// first of their sites that is not archived, spam or deleted (which then
/// becomes their primary site). None when they have no usable site.
pub fn get_active_blog_for_user(ctx: &mut Ctx, user_id: i64) -> Option<WpSite> {
    let blogs = user_blogs(ctx, user_id, false);
    let (first_id, first) = blogs.first().cloned()?;
    if !ctx.is_multisite {
        return blogs
            .iter()
            .find(|(id, _)| *id == current_blog_id(ctx))
            .map(|(_, row)| WpSite::new(row));
    }
    let primary_blog = user_meta(ctx, user_id, "primary_blog");
    let primary = match primary_blog {
        Some(primary_blog) => {
            let primary_id = Value::String(primary_blog.into_bytes()).to_int();
            if !blogs.iter().any(|(id, _)| *id == primary_id) {
                update_user_meta(ctx, user_id, "primary_blog", Value::Int(first_id));
                get_site(ctx, first_id)
            } else {
                get_site(ctx, primary_id)
            }
        }
        None => {
            // TODO: Review this call to add_user_to_blog too - to get here the user must have a role on this blog?
            if crate::admin::multisite_ops::add_user_to_blog(
                ctx,
                first_id,
                user_id.max(0) as u64,
                "subscriber",
            )
            .is_ok()
            {
                update_user_meta(ctx, user_id, "primary_blog", Value::Int(first_id));
                Some(WpSite::new(&first))
            } else {
                None
            }
        }
    };
    let shut_down = |site: &WpSite| {
        ["archived", "spam", "deleted"]
            .iter()
            .any(|f| site_prop(site, f) == "1")
    };
    match primary {
        Some(primary) if !shut_down(&primary) => Some(primary),
        _ => {
            // If a user's primary blog is shut down, check their other blogs.
            let blogs = user_blogs(ctx, user_id, true);
            if blogs.is_empty() {
                return None;
            }
            let network_id = current_network_id(ctx);
            for (blog_id, row) in blogs {
                if get(&row, "site_id").map_or(0, Value::to_int) != network_id {
                    continue;
                }
                let Some(details) = get_site(ctx, blog_id) else {
                    continue;
                };
                if site_prop(&details, "archived") == "0"
                    && site_prop(&details, "spam") == "0"
                    && site_prop(&details, "deleted") == "0"
                {
                    let primary = user_meta(ctx, user_id, "primary_blog")
                        .map_or(0, |v| Value::String(v.into_bytes()).to_int());
                    if primary != blog_id {
                        update_user_meta(ctx, user_id, "primary_blog", Value::Int(blog_id));
                    }
                    if user_meta(ctx, user_id, "source_domain")
                        .is_none_or(|v| v.is_empty() || v == "0")
                    {
                        let domain = site_prop(&details, "domain");
                        update_user_meta(ctx, user_id, "source_domain", s(&domain));
                    }
                    return Some(details);
                }
            }
            None
        }
    }
}

/// `get_blog_count( $network_id )`: the `blog_count` network option.
pub fn get_blog_count(ctx: &mut Ctx, network_id: Option<i64>) -> Value {
    let network = network_id.map_or(Value::Null, Value::Int);
    oxipress_options::site::get_network(ctx, &network, "blog_count", Value::Bool(false))
        .unwrap_or(Value::Bool(false))
}

/// `get_blog_post( $blog_id, $post_id )`: a post of another site, as its row.
pub fn get_blog_post(ctx: &mut Ctx, blog_id: i64, post_id: i64) -> Option<PhpArray> {
    ctx.switch_to_blog(blog_id);
    let post = oxipress_query::cache::get_post(ctx, post_id).ok().flatten();
    ctx.restore_current_blog();
    post.as_ref().map(row_array)
}

/// `get_blog_permalink( $blog_id, $post_id )`: a post's permalink on another site.
pub fn get_blog_permalink(ctx: &mut Ctx, blog_id: i64, post_id: i64) -> Value {
    ctx.switch_to_blog(blog_id);
    let link = match oxipress_query::cache::get_post(ctx, post_id) {
        Ok(Some(post)) => oxipress_feeds::permalinks::get_permalink(ctx, &post)
            .map(Value::String)
            .unwrap_or(Value::Bool(false)),
        _ => Value::Bool(false),
    };
    ctx.restore_current_blog();
    link
}

/// The first site ID `get_sites( $args )` returns.
pub(crate) fn first_site_id(ctx: &mut Ctx, args: PhpArray) -> Option<i64> {
    let mut query = oxipress_query::wp_site_query::SiteQuery::new(ctx, None).ok()?;
    let ids = query.query(ctx, &Value::Array(args)).ok()?;
    match ids {
        Value::Array(ids) => ids.iter().next().map(|(_, id)| id.to_int()),
        _ => None,
    }
}

/// `get_blog_id_from_url( $domain, $path )`: the ID of the site at that
/// address (0 when none), cached in `blog-id-cache`.
pub fn get_blog_id_from_url(ctx: &mut Ctx, domain: &str, path: &str) -> i64 {
    let domain = domain.to_lowercase();
    let path = path.to_lowercase();
    let key = s(&oxipress_php::functions::md5_hex(format!("{domain}{path}").as_bytes()));
    if let Ok(lookup) = ctx.cache.get(&key, b"blog-id-cache", false)
        && lookup.found
    {
        match lookup.value.to_int() {
            -1 => return 0,
            0 => {}
            id => return id,
        }
    }
    let mut args = PhpArray::new();
    args.insert(k("domain"), s(&domain));
    args.insert(k("path"), s(&path));
    args.insert(k("fields"), s("ids"));
    args.insert(k("number"), Value::Int(1));
    args.insert(k("update_site_meta_cache"), Value::Bool(false));
    match first_site_id(ctx, args).filter(|id| *id != 0) {
        Some(id) => {
            let _ = ctx.cache.set(&key, Value::Int(id), b"blog-id-cache", 0);
            id
        }
        None => {
            let _ = ctx.cache.set(&key, Value::Int(-1), b"blog-id-cache", 0);
            0
        }
    }
}

/// `is_email_address_unsafe( $user_email )`: whether the address belongs to
/// a domain (or subdomain) in the `banned_email_domains` network option.
pub fn is_email_address_unsafe(ctx: &mut Ctx, user_email: &str) -> bool {
    let banned = site_option(ctx, "banned_email_domains", Value::Bool(false));
    let banned_names: Vec<String> = match &banned {
        Value::Array(_) => values_of(&banned),
        other if other.to_bool() => lossy(other).split('\n').map(str::to_string).collect(),
        _ => Vec::new(),
    };
    let mut unsafe_address = false;
    if !banned_names.is_empty() && user_email.get(1..).is_some_and(|rest| rest.contains('@')) {
        let normalized = user_email.to_lowercase();
        let email_domain = normalized.split('@').nth(1).unwrap_or("").to_string();
        for banned_domain in banned_names.iter().map(|d| d.to_lowercase()) {
            if banned_domain.is_empty() {
                continue;
            }
            if email_domain == banned_domain
                || normalized.ends_with(&format!(".{banned_domain}"))
            {
                unsafe_address = true;
                break;
            }
        }
    }
    apply_filters(
        ctx,
        "is_email_address_unsafe",
        Value::Bool(unsafe_address),
        &[s(user_email)],
    )
    .to_bool()
}

/// The `illegal_names` network option, seeded with the defaults when unset.
fn illegal_names(ctx: &mut Ctx) -> Vec<String> {
    let names = site_option(ctx, "illegal_names", Value::Bool(false));
    if let Value::Array(_) = names {
        return values_of(&names);
    }
    let defaults = ["www", "web", "root", "admin", "main", "invite", "administrator"];
    let _ = oxipress_options::site::add_site_option(ctx, "illegal_names", list(&defaults));
    defaults.iter().map(|n| n.to_string()).collect()
}

/// A signup row whose reservation is older than two days is released.
fn signup_reserved(ctx: &mut Ctx, column_sql: &str) -> bool {
    let signups = format!("{}signups", ctx.base_prefix());
    let rows = ctx
        .query_rows(&format!("SELECT * FROM `{signups}` WHERE {column_sql}"))
        .unwrap_or_default();
    let Some(signup) = rows.first() else {
        return false;
    };
    let diff = now(ctx) - mysql_gmt_to_unix(&row_get(signup, "registered"));
    if diff > 2 * DAY_IN_SECONDS {
        let _ = ctx.query_execute(&format!("DELETE FROM `{signups}` WHERE {column_sql}"));
        false
    } else {
        true
    }
}

/// The validation result arrays, with their `errors` as `WP_Error`.
pub struct SignupValidation {
    pub result: PhpArray,
    pub errors: WpErrorObj,
}

fn split_validation(ctx: &mut Ctx, filtered: Value, fallback: PhpArray, errors: WpErrorObj) -> SignupValidation {
    let result = match filtered {
        Value::Array(result) => result,
        _ => fallback,
    };
    let errors = get(&result, "errors")
        .and_then(|e| error_from_value(ctx, e))
        .unwrap_or(errors);
    SignupValidation { result, errors }
}

/// `wpmu_validate_user_signup( $user_name, $user_email )`: checks a new
/// username and email for a network signup, filtered through
/// `wpmu_validate_user_signup` (where `signup_nonce_check` hooks in).
pub fn wpmu_validate_user_signup(ctx: &mut Ctx, user_name: &str, user_email: &str) -> SignupValidation {
    let mut errors = WpErrorObj::default();
    let orig_username = user_name.to_string();
    let sanitized = oxipress_formatting::slug::sanitize_user::<Ctx, String>(ctx, user_name.as_bytes(), true)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let mut user_name: String = sanitized.chars().filter(|c| !c.is_whitespace()).collect();
    if user_name != orig_username
        || user_name
            .bytes()
            .any(|b| !(b.is_ascii_lowercase() || b.is_ascii_digit()))
    {
        errors.add(
            ctx,
            "user_name",
            "Usernames can only contain lowercase letters (a-z) and numbers.",
            Value::Null,
        );
        user_name = orig_username.clone();
    }
    let user_email = lossy(&oxipress_formatting::email::sanitize_email(ctx, user_email.as_bytes()));
    if user_name.is_empty() {
        errors.add(ctx, "user_name", "Please enter a username.", Value::Null);
    }
    if illegal_names(ctx).contains(&user_name) {
        errors.add(ctx, "user_name", "Sorry, that username is not allowed.", Value::Null);
    }
    let illegal_logins = apply_filters(ctx, "illegal_user_logins", Value::Array(PhpArray::new()), &[]);
    if values_of(&illegal_logins)
        .iter()
        .any(|l| l.to_lowercase() == user_name.to_lowercase())
    {
        errors.add(ctx, "user_name", "Sorry, that username is not allowed.", Value::Null);
    }
    if !is_email(ctx, &user_email) {
        errors.add(ctx, "user_email", "Please enter a valid email address.", Value::Null);
    } else if is_email_address_unsafe(ctx, &user_email) {
        errors.add(
            ctx,
            "user_email",
            "You cannot use that email address to signup. There are problems with them blocking some emails from WordPress. Please use another email provider.",
            Value::Null,
        );
    }
    if user_name.len() < 4 {
        errors.add(ctx, "user_name", "Username must be at least 4 characters.", Value::Null);
    }
    if user_name.len() > 60 {
        errors.add(ctx, "user_name", "Username may not be longer than 60 characters.", Value::Null);
    }
    // All numeric?
    if user_name.bytes().all(|b| b.is_ascii_digit()) {
        errors.add(ctx, "user_name", "Sorry, usernames must have letters too!", Value::Null);
    }
    let limited = site_option(ctx, "limited_email_domains", Value::Bool(false));
    if let Value::Array(domains) = &limited
        && !domains.is_empty()
    {
        let domains: Vec<String> = values_of(&limited).iter().map(|d| d.to_lowercase()).collect();
        let email_domain = user_email
            .split_once('@')
            .map(|(_, d)| d.to_lowercase())
            .unwrap_or_default();
        if !domains.contains(&email_domain) {
            errors.add(ctx, "user_email", "Sorry, that email address is not allowed!", Value::Null);
        }
    }
    // Check if the username has been used already.
    if oxipress_model::user::username_exists(ctx, user_name.as_bytes())
        .ok()
        .flatten()
        .is_some()
    {
        errors.add(ctx, "user_name", "Sorry, that username already exists!", Value::Null);
    }
    // Check if the email address has been used already.
    if oxipress_model::user::email_exists(ctx, user_email.as_bytes())
        .ok()
        .flatten()
        .is_some()
    {
        let login_url = crate::login::wp_login_url(ctx)
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
        errors.add(
            ctx,
            "user_email",
            &format!(
                "<strong>Error:</strong> This email address is already registered. <a href=\"{login_url}\">Log in</a> with this address or choose another one."
            ),
            Value::Null,
        );
    }
    // Has someone already signed up for this username?
    if signup_reserved(ctx, &format!("user_login = {}", sql_quote(&user_name))) {
        errors.add(
            ctx,
            "user_name",
            "That username is currently reserved but may be available in a couple of days.",
            Value::Null,
        );
    }
    if signup_reserved(ctx, &format!("user_email = {}", sql_quote(&user_email))) {
        errors.add(
            ctx,
            "user_email",
            "That email address is pending activation and is not available for new registration. If you made a previous attempt with this email address, please check your inbox for an activation email. If left unconfirmed, it will become available in a couple of days.",
            Value::Null,
        );
    }
    let mut result = PhpArray::new();
    result.insert(k("user_name"), s(&user_name));
    result.insert(k("orig_username"), s(&orig_username));
    result.insert(k("user_email"), s(&user_email));
    result.insert(k("errors"), error_value(&errors));
    let filtered = apply_filters(ctx, "wpmu_validate_user_signup", Value::Array(result.clone()), &[]);
    split_validation(ctx, filtered, result, errors)
}

/// `wpmu_validate_blog_signup( $blogname, $blog_title, $user )`: checks a new
/// site name and title, filtered through `wpmu_validate_blog_signup`.
pub fn wpmu_validate_blog_signup(
    ctx: &mut Ctx,
    blogname: &str,
    blog_title: &str,
    user_login: Option<&str>,
) -> SignupValidation {
    let network = current_network(ctx);
    let base = network.path.clone();
    let blog_title = String::from_utf8_lossy(&oxipress_php::tags::strip_tags(blog_title.as_bytes())).into_owned();
    let mut errors = WpErrorObj::default();
    let mut illegal = illegal_names(ctx);
    // On sub dir installations, some names are so illegal, only a filter can spring them from jail.
    let subdomain = super::load::is_subdomain_install(ctx);
    if !subdomain {
        illegal.extend(get_subdirectory_reserved_names(ctx));
    }
    if blogname.is_empty() {
        errors.add(ctx, "blogname", "Please enter a site name.", Value::Null);
    }
    if blogname
        .bytes()
        .any(|b| !(b.is_ascii_lowercase() || b.is_ascii_digit()))
    {
        errors.add(
            ctx,
            "blogname",
            "Site names can only contain lowercase letters (a-z) and numbers.",
            Value::Null,
        );
    }
    if illegal.iter().any(|n| n == blogname) {
        errors.add(ctx, "blogname", "That name is not allowed.", Value::Null);
    }
    let minimum = apply_filters(ctx, "minimum_site_name_length", Value::Int(4), &[]).to_int();
    if (blogname.len() as i64) < minimum {
        let message = if minimum == 1 {
            format!("Site name must be at least {minimum} character.")
        } else {
            format!("Site name must be at least {minimum} characters.")
        };
        errors.add(ctx, "blogname", &message, Value::Null);
    }
    // Do not allow users to create a site that conflicts with a page on the main site.
    if !subdomain {
        let mut net = network.clone();
        let main_id = net.get_main_site_id(ctx).unwrap_or(1);
        let posts = format!("{}posts", ctx.database.blog_prefix(main_id));
        let taken = ctx
            .query_column(&format!(
                "SELECT post_name FROM {posts} WHERE post_type = 'page' AND post_name = {}",
                sql_quote(blogname)
            ))
            .unwrap_or_default();
        if taken.first().is_some_and(|v| !v.is_empty() && v != b"0") {
            errors.add(ctx, "blogname", "Sorry, you may not use that site name.", Value::Null);
        }
    }
    // All numeric?
    if blogname.bytes().all(|b| b.is_ascii_digit()) {
        errors.add(ctx, "blogname", "Sorry, site names must have letters too!", Value::Null);
    }
    let blogname = lossy(&apply_filters(ctx, "newblogname", s(blogname), &[]));
    let blog_title = lossy(&oxipress_formatting::deep::wp_unslash(s(&blog_title)));
    if blog_title.is_empty() {
        errors.add(ctx, "blog_title", "Please enter a site title.", Value::Null);
    }
    // Check if the domain/path has been used already.
    let domain = ctx.current_site_domain.clone();
    let (mydomain, path) = if subdomain {
        let bare = domain.strip_prefix("www.").unwrap_or(&domain);
        (format!("{blogname}.{bare}"), base.clone())
    } else {
        (domain, format!("{base}{blogname}/"))
    };
    if domain_exists(ctx, &mydomain, &path, network.id()).to_bool() {
        errors.add(ctx, "blogname", "Sorry, that site already exists!", Value::Null);
    }
    // Do not allow users to create a site that matches an existing user's login name, unless it's the user's own username.
    if oxipress_model::user::username_exists(ctx, blogname.as_bytes())
        .ok()
        .flatten()
        .is_some()
        && user_login != Some(blogname.as_str())
    {
        errors.add(ctx, "blogname", "Sorry, that site is reserved!", Value::Null);
    }
    // Has someone already signed up for this domain?
    if signup_reserved(
        ctx,
        &format!("domain = {} AND path = {}", sql_quote(&mydomain), sql_quote(&path)),
    ) {
        errors.add(
            ctx,
            "blogname",
            "That site is currently reserved but may be available in a couple days.",
            Value::Null,
        );
    }
    let mut result = PhpArray::new();
    result.insert(k("domain"), s(&mydomain));
    result.insert(k("path"), s(&path));
    result.insert(k("blogname"), s(&blogname));
    result.insert(k("blog_title"), s(&blog_title));
    result.insert(k("user"), user_login.map_or(s(""), s));
    result.insert(k("errors"), error_value(&errors));
    let filtered = apply_filters(ctx, "wpmu_validate_blog_signup", Value::Array(result.clone()), &[]);
    split_validation(ctx, filtered, result, errors)
}

/// `substr( md5( time() . wp_rand() . $seed ), 0, 16 )`.
fn activation_key(ctx: &mut Ctx, seed: &str) -> String {
    let hash = oxipress_php::functions::md5_hex(format!("{}{}{seed}", now(ctx), mt_rand()).as_bytes());
    hash[..16].to_string()
}

fn insert_signup(ctx: &mut Ctx, fields: [(&str, String); 7], meta: &Value) {
    let mut row: Vec<(&str, oxipress_db::Field)> = fields
        .iter()
        .map(|(name, value)| (*name, oxipress_db::Field::text(value)))
        .collect();
    let meta = oxipress_php::encode_stored(meta).unwrap_or_default();
    row.push(("meta", oxipress_db::Field::Text(meta)));
    let _ = ctx.query_insert_row("signups", &row);
}

/// `wpmu_signup_blog( $domain, $path, $title, $user, $user_email, $meta )`:
/// records a pending site signup and fires `after_signup_site` (which sends
/// the activation email). Returns the activation key.
pub fn wpmu_signup_blog(
    ctx: &mut Ctx,
    domain: &str,
    path: &str,
    title: &str,
    user: &str,
    user_email: &str,
    meta: Value,
) -> String {
    let key = activation_key(ctx, domain);
    let meta = apply_filters(
        ctx,
        "signup_site_meta",
        meta,
        &[s(domain), s(path), s(title), s(user), s(user_email), s(&key)],
    );
    let registered = super::current_time_mysql(ctx, true);
    insert_signup(
        ctx,
        [
            ("domain", domain.into()),
            ("path", path.into()),
            ("title", title.into()),
            ("user_login", user.into()),
            ("user_email", user_email.into()),
            ("registered", registered),
            ("activation_key", key.clone()),
        ],
        &meta,
    );
    do_action(
        ctx,
        "after_signup_site",
        &[s(domain), s(path), s(title), s(user), s(user_email), s(&key), meta],
    );
    key
}

/// `wpmu_signup_user( $user, $user_email, $meta )`: records a pending user
/// signup and fires `after_signup_user`. Returns the activation key.
pub fn wpmu_signup_user(ctx: &mut Ctx, user: &str, user_email: &str, meta: Value) -> String {
    let user = oxipress_formatting::slug::sanitize_user::<Ctx, String>(ctx, user.as_bytes(), true)
        .map(|b| String::from_utf8_lossy(&b).chars().filter(|c| !c.is_whitespace()).collect::<String>())
        .unwrap_or_default();
    let user_email = lossy(&oxipress_formatting::email::sanitize_email(ctx, user_email.as_bytes()));
    let key = activation_key(ctx, &user_email);
    let meta = apply_filters(ctx, "signup_user_meta", meta, &[s(&user), s(&user_email), s(&key)]);
    let registered = super::current_time_mysql(ctx, true);
    insert_signup(
        ctx,
        [
            ("domain", String::new()),
            ("path", String::new()),
            ("title", String::new()),
            ("user_login", user.clone()),
            ("user_email", user_email.clone()),
            ("registered", registered),
            ("activation_key", key.clone()),
        ],
        &meta,
    );
    do_action(ctx, "after_signup_user", &[s(&user), s(&user_email), s(&key), meta]);
    key
}

/// PHP `sprintf()` of the email templates.
fn sprintf(format: &str, args: &[&str]) -> String {
    let args: Vec<Value> = args.iter().map(|a| s(a)).collect();
    oxipress_php::sprintf::vsprintf(format.as_bytes(), &args)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

/// `wpmu_signup_blog_notification( ... )` (on `after_signup_site`): emails
/// the activation link of a new site.
#[allow(clippy::too_many_arguments)]
pub fn wpmu_signup_blog_notification(
    ctx: &mut Ctx,
    domain: &str,
    path: &str,
    title: &str,
    user_login: &str,
    user_email: &str,
    key: &str,
    meta: Value,
) -> bool {
    let hook_args = [s(path), s(title), s(user_login), s(user_email), s(key), meta.clone()];
    if !apply_filters(ctx, "wpmu_signup_blog_notification", s(domain), &hook_args).to_bool() {
        return false;
    }
    // Send email with activation link.
    let activate_url = if !super::load::is_subdomain_install(ctx) || current_network_id(ctx) != 1 {
        crate::admin::multisite_ops::network_site_url(ctx, &format!("wp-activate.php?key={key}"))
    } else {
        format!("http://{domain}{path}wp-activate.php?key={key}")
    };
    let activate_url = esc_url(ctx, &activate_url);
    let (from_name, headers) = network_from_headers(ctx);
    let all_args = [s(domain), s(path), s(title), s(user_login), s(user_email), s(key), meta];
    let template = apply_filters(
        ctx,
        "wpmu_signup_blog_notification_email",
        s("To activate your site, please click the following link:\n\n%1$s\n\nAfter you activate, you will receive *another email* with your login.\n\nAfter you activate, you can visit your site here:\n\n%2$s"),
        &all_args,
    );
    let site_url = esc_url(ctx, &format!("http://{domain}{path}"));
    let message = sprintf(&lossy(&template), &[&activate_url, &site_url, key]);
    let subject_template = apply_filters(
        ctx,
        "wpmu_signup_blog_notification_subject",
        s("[%1$s] Activate %2$s"),
        &all_args,
    );
    let subject = sprintf(&lossy(&subject_template), &[&from_name, &site_url]);
    mail(ctx, user_email, &specialchars_decode(&subject), &message, &headers);
    true
}

/// `wpmu_signup_user_notification( $user_login, $user_email, $key, $meta )`
/// (on `after_signup_user`): emails the activation link of a new user.
pub fn wpmu_signup_user_notification(
    ctx: &mut Ctx,
    user_login: &str,
    user_email: &str,
    key: &str,
    meta: Value,
) -> bool {
    let rest = [s(user_email), s(key), meta.clone()];
    if !apply_filters(ctx, "wpmu_signup_user_notification", s(user_login), &rest).to_bool() {
        return false;
    }
    let (from_name, headers) = network_from_headers(ctx);
    let all_args = [s(user_login), s(user_email), s(key), meta];
    let template = apply_filters(
        ctx,
        "wpmu_signup_user_notification_email",
        s("To activate your user, please click the following link:\n\n%s\n\nAfter you activate, you will receive *another email* with your login."),
        &all_args,
    );
    let activate_url = crate::login::site_url(ctx, &format!("wp-activate.php?key={key}"), None)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let message = sprintf(&lossy(&template), &[&activate_url]);
    let subject_template = apply_filters(
        ctx,
        "wpmu_signup_user_notification_subject",
        s("[%1$s] Activate %2$s"),
        &all_args,
    );
    let subject = sprintf(&lossy(&subject_template), &[&from_name, user_login]);
    mail(ctx, user_email, &specialchars_decode(&subject), &message, &headers);
    true
}

/// What a successful `wpmu_activate_signup()` returns.
pub struct Activation {
    pub blog_id: Option<i64>,
    pub user_id: i64,
    pub password: String,
    pub title: String,
    pub meta: Value,
}

/// `wpmu_activate_signup( $key )`: creates the user (and site) of a pending
/// signup, marks it active and fires `wpmu_activate_user` /
/// `wpmu_activate_blog`. Errors carry the signup row as data.
pub fn wpmu_activate_signup(ctx: &mut Ctx, key: &str) -> Result<Activation, WpErrorObj> {
    let signups = format!("{}signups", ctx.base_prefix());
    let rows = ctx
        .query_rows(&format!(
            "SELECT * FROM `{signups}` WHERE activation_key = {}",
            sql_quote(key)
        ))
        .unwrap_or_default();
    let Some(signup) = rows.first() else {
        return Err(wp_error(ctx, "invalid_key", "Invalid activation key."));
    };
    let signup_value = Value::Object {
        class: "stdClass".into(),
        properties: row_array(signup),
    };
    let domain = row_get(signup, "domain");
    let path = row_get(signup, "path");
    let title = row_get(signup, "title");
    let user_login = row_get(signup, "user_login");
    let user_email = row_get(signup, "user_email");
    if Value::String(row_get(signup, "active").into_bytes()).to_bool() {
        let message = if domain.is_empty() {
            "The user is already active."
        } else {
            "The site is already active."
        };
        return Err(WpErrorObj::new(ctx, "already_active", message, signup_value));
    }
    let meta = oxipress_php::decode_stored(row_get(signup, "meta").as_bytes());
    let password = oxipress_auth::pluggable::generate_password(12).unwrap_or_default();
    let existing = oxipress_model::user::username_exists(ctx, user_login.as_bytes())
        .ok()
        .flatten();
    let user_already_exists = existing.is_some();
    let user_id = match existing {
        Some(id) => id as i64,
        None => wpmu_create_user(ctx, &user_login, &password, &user_email).unwrap_or(0),
    };
    if user_id == 0 {
        return Err(WpErrorObj::new(ctx, "create_user", "Could not create user", signup_value));
    }
    let now_gmt = super::current_time_mysql(ctx, true);
    let mark_active = |ctx: &mut Ctx| {
        let _ = ctx.query_execute(&format!(
            "UPDATE `{signups}` SET active = 1, activated = {} WHERE activation_key = {}",
            sql_quote(&now_gmt),
            sql_quote(key)
        ));
    };
    if domain.is_empty() {
        mark_active(ctx);
        if user_already_exists {
            return Err(WpErrorObj::new(
                ctx,
                "user_already_exists",
                "That username is already activated.",
                signup_value,
            ));
        }
        do_action(
            ctx,
            "wpmu_activate_user",
            &[Value::Int(user_id), s(&password), meta.clone()],
        );
        return Ok(Activation {
            blog_id: None,
            user_id,
            password,
            title: String::new(),
            meta,
        });
    }
    let options = match &meta {
        Value::Array(options) => options.clone(),
        _ => PhpArray::new(),
    };
    let network_id = current_network_id(ctx);
    let blog_id = match wpmu_create_blog(ctx, &domain, &path, &title, user_id, &options, network_id) {
        Ok(id) => id,
        Err(mut error) => {
            // If blog is taken, that means a previous attempt to activate this blog
            // failed in between creating the blog and setting the activation flag.
            if error.get_error_code() == "blog_taken" {
                error.add_data(signup_value, "");
                mark_active(ctx);
            }
            return Err(error);
        }
    };
    mark_active(ctx);
    do_action(
        ctx,
        "wpmu_activate_blog",
        &[Value::Int(blog_id), Value::Int(user_id), s(&password), s(&title), meta.clone()],
    );
    Ok(Activation {
        blog_id: Some(blog_id),
        user_id,
        password,
        title,
        meta,
    })
}

/// `wp_delete_signup_on_user_delete( $id, $reassign, $user )` (on
/// `deleted_user`): removes the deleted user's signup rows.
pub fn wp_delete_signup_on_user_delete(ctx: &mut Ctx, user_login: &str) {
    let signups = format!("{}signups", ctx.base_prefix());
    let _ = ctx.query_execute(&format!(
        "DELETE FROM `{signups}` WHERE user_login = {}",
        sql_quote(user_login)
    ));
}

/// `wpmu_create_user( $user_name, $password, $email )`: creates a user with
/// no role on any site and fires `wpmu_new_user`. None on failure.
pub fn wpmu_create_user(ctx: &mut Ctx, user_name: &str, password: &str, email: &str) -> Option<i64> {
    let user_name = oxipress_formatting::slug::sanitize_user::<Ctx, String>(ctx, user_name.as_bytes(), true)
        .ok()?;
    let user_name: Vec<u8> = user_name
        .into_iter()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    let user_id =
        oxipress_model::user::create_user(ctx, &user_name, password.as_bytes(), email.as_bytes()).ok()?
            as i64;
    // Newly created users have no roles or caps until they are added to a blog.
    let prefix = ctx.table_prefix();
    for name in ["capabilities", "user_level"] {
        let _ = oxipress_model::meta::delete(
            ctx,
            oxipress_model::meta::MetaType::User,
            user_id as u64,
            format!("{prefix}{name}").as_bytes(),
        );
    }
    do_action(ctx, "wpmu_new_user", &[Value::Int(user_id)]);
    Some(user_id)
}

/// `wpmu_create_blog( $domain, $path, $title, $user_id, $options,
/// $network_id )`: creates a site through `wp_insert_site()`; `$options`
/// holds the status flags and the initial options.
pub fn wpmu_create_blog(
    ctx: &mut Ctx,
    domain: &str,
    path: &str,
    title: &str,
    user_id: i64,
    options: &PhpArray,
    network_id: i64,
) -> Result<i64, WpErrorObj> {
    let mut parsed = PhpArray::new();
    parsed.insert(k("public"), Value::Int(0));
    for (key, value) in options.iter() {
        parsed.insert(key.clone(), value.clone());
    }
    let title = String::from_utf8_lossy(&oxipress_php::tags::strip_tags(title.as_bytes())).into_owned();
    if domain_exists(ctx, domain, path, network_id).to_bool() {
        return Err(wp_error(ctx, "blog_taken", "Sorry, that site already exists!"));
    }
    let installing = ctx.installing;
    ctx.installing = true;
    const ALLOWED: [&str; 6] = ["public", "archived", "mature", "spam", "deleted", "lang_id"];
    let mut data = PhpArray::new();
    data.insert(k("domain"), s(domain));
    data.insert(k("path"), s(path));
    data.insert(k("network_id"), Value::Int(network_id));
    let mut site_options = PhpArray::new();
    for (key, value) in parsed.iter() {
        if ALLOWED.iter().any(|f| k(f) == *key) {
            data.insert(key.clone(), value.clone());
        } else {
            site_options.insert(key.clone(), value.clone());
        }
    }
    data.insert(k("title"), s(&title));
    data.insert(k("user_id"), Value::Int(user_id));
    data.insert(k("options"), Value::Array(site_options));
    let result = crate::ms::site::wp_insert_site(ctx, &data);
    ctx.installing = installing;
    let blog_id = result?;
    oxipress_query::ms_site::wp_cache_set_sites_last_changed(ctx);
    Ok(blog_id)
}

/// `newblog_notify_siteadmin( $blog_id )` (on `wp_initialize_site`): tells
/// the network admin about a new site when `registrationnotification` is on.
pub fn newblog_notify_siteadmin(ctx: &mut Ctx, blog_id: i64) -> bool {
    if site_option_str(ctx, "registrationnotification", "") != "yes" {
        return false;
    }
    let email = site_option_str(ctx, "admin_email", "");
    if !is_email(ctx, &email) {
        return false;
    }
    let settings_url = crate::admin::multisite_ops::network_admin_url(ctx, "settings.php");
    let options_site_url = esc_url(ctx, &settings_url);
    ctx.switch_to_blog(blog_id);
    let blogname = lossy(&option(ctx, "blogname"));
    let siteurl = crate::login::site_url(ctx, "", None)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    ctx.restore_current_blog();
    let msg = format!(
        "New Site: {blogname}\nURL: {siteurl}\nRemote IP address: {}\n\nDisable these notifications: {options_site_url}",
        remote_addr(ctx)
    );
    let msg = lossy(&apply_filters(ctx, "newblog_notify_siteadmin", s(&msg), &[Value::Int(blog_id)]));
    mail(ctx, &email, &format!("New Site Registration: {siteurl}"), &msg, "");
    true
}

/// `newuser_notify_siteadmin( $user_id )` (on `wpmu_new_user`): tells the
/// network admin about a new user when `registrationnotification` is on.
pub fn newuser_notify_siteadmin(ctx: &mut Ctx, user_id: i64) -> bool {
    if site_option_str(ctx, "registrationnotification", "") != "yes" {
        return false;
    }
    let email = site_option_str(ctx, "admin_email", "");
    if !is_email(ctx, &email) {
        return false;
    }
    let (login, _) = user_login_email(ctx, user_id).unwrap_or_default();
    let settings_url = crate::admin::multisite_ops::network_admin_url(ctx, "settings.php");
    let options_site_url = esc_url(ctx, &settings_url);
    let msg = format!(
        "New User: {login}\nRemote IP address: {}\n\nDisable these notifications: {options_site_url}",
        remote_addr(ctx)
    );
    let msg = lossy(&apply_filters(ctx, "newuser_notify_siteadmin", s(&msg), &[Value::Int(user_id)]));
    mail(ctx, &email, &format!("New User Registration: {login}"), &msg, "");
    true
}

/// `domain_exists( $domain, $path, $network_id )`: the ID of the site at that
/// address on the network (null when none), filtered through `domain_exists`.
pub fn domain_exists(ctx: &mut Ctx, domain: &str, path: &str, network_id: i64) -> Value {
    let path = format!("{}/", path.trim_end_matches(['/', '\\']));
    let mut args = PhpArray::new();
    args.insert(k("network_id"), Value::Int(network_id));
    args.insert(k("domain"), s(domain));
    args.insert(k("path"), s(&path));
    args.insert(k("fields"), s("ids"));
    args.insert(k("number"), Value::Int(1));
    args.insert(k("update_site_meta_cache"), Value::Bool(false));
    let result = first_site_id(ctx, args).map_or(Value::Null, Value::Int);
    apply_filters(
        ctx,
        "domain_exists",
        result,
        &[s(domain), s(&path), Value::Int(network_id)],
    )
}

/// `wpmu_welcome_notification( $blog_id, $user_id, $password, $title, $meta )`
/// (on `wpmu_activate_blog`): emails the new site's login details.
pub fn wpmu_welcome_notification(
    ctx: &mut Ctx,
    blog_id: i64,
    user_id: i64,
    password: &str,
    title: &str,
    meta: Value,
) -> bool {
    let network = current_network(ctx);
    let rest = [Value::Int(user_id), s(password), s(title), meta.clone()];
    if !apply_filters(ctx, "wpmu_welcome_notification", Value::Int(blog_id), &rest).to_bool() {
        return false;
    }
    let Some((login, user_email)) = user_login_email(ctx, user_id) else {
        return false;
    };
    let mut welcome_email = site_option_str(ctx, "welcome_email", "");
    if welcome_email.is_empty() || welcome_email == "0" {
        welcome_email = "Howdy USERNAME,\n\nYour new SITE_NAME site has been successfully set up at:\nBLOG_URL\n\nYou can log in to the administrator account with the following information:\n\nUsername: USERNAME\nPassword: PASSWORD\nLog in here: BLOG_URLwp-login.php\n\nWe hope you enjoy your new site. Thanks!\n\n--The Team @ SITE_NAME".to_string();
    }
    let url = super::blogs::get_blogaddress_by_id(ctx, blog_id);
    let welcome_email = welcome_email
        .replace("SITE_NAME", &network.site_name)
        .replace("BLOG_TITLE", title)
        .replace("BLOG_URL", &url)
        .replace("USERNAME", &login)
        .replace("PASSWORD", password);
    let message = lossy(&apply_filters(
        ctx,
        "update_welcome_email",
        s(&welcome_email),
        &[Value::Int(blog_id), Value::Int(user_id), s(password), s(title), meta],
    ));
    let (_, headers) = network_from_headers(ctx);
    let site_name = if network.site_name.is_empty() {
        "WordPress".to_string()
    } else {
        network.site_name.clone()
    };
    let title = lossy(&oxipress_formatting::deep::wp_unslash(s(title)));
    let subject = lossy(&apply_filters(
        ctx,
        "update_welcome_subject",
        s(&format!("New {site_name} Site: {title}")),
        &[],
    ));
    mail(ctx, &user_email, &specialchars_decode(&subject), &message, &headers);
    true
}

/// `wpmu_new_site_admin_notification( $site_id, $user_id )`: tells the
/// network admin that a user created a site (network/site-new.php).
pub fn wpmu_new_site_admin_notification(ctx: &mut Ctx, site_id: i64, user_id: i64) -> bool {
    let site = get_site(ctx, site_id);
    let user = user_login_email(ctx, user_id);
    let email = site_option_str(ctx, "admin_email", "");
    let (Some(site), Some((login, _))) = (site, user) else {
        return false;
    };
    if email.is_empty() || email == "0" {
        return false;
    }
    if !apply_filters(
        ctx,
        "send_new_site_email",
        Value::Bool(true),
        &[super::site_value(&site), Value::Int(user_id)],
    )
    .to_bool()
    {
        return false;
    }
    let network = current_network(ctx);
    let subject = format!("[{}] New Site Created", network.site_name);
    let id = site_int(&site, "id");
    ctx.switch_to_blog(id);
    let address = crate::login::site_url(ctx, "", None)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    ctx.restore_current_blog();
    let name = lossy(&super::blogs::get_blog_option(ctx, id, "blogname", Value::Bool(false)));
    let message = format!("New site created by {login}\n\nAddress: {address}\nName: {name}");
    let header = format!("From: \"Site Admin\" <{email}>");
    let mut new_site_email = PhpArray::new();
    new_site_email.insert(k("to"), s(&email));
    new_site_email.insert(k("subject"), s(&subject));
    new_site_email.insert(k("message"), s(&message));
    new_site_email.insert(k("headers"), s(&header));
    let filtered = apply_filters(
        ctx,
        "new_site_email",
        Value::Array(new_site_email.clone()),
        &[super::site_value(&site), Value::Int(user_id)],
    );
    let email_args = match filtered {
        Value::Array(arr) => arr,
        _ => new_site_email,
    };
    let field = |name: &str| get(&email_args, name).map(lossy).unwrap_or_default();
    mail(
        ctx,
        &field("to"),
        &specialchars_decode(&field("subject")),
        &field("message"),
        &field("headers"),
    );
    true
}

/// `wpmu_welcome_user_notification( $user_id, $password, $meta )` (on
/// `wpmu_activate_user`): emails a new user's login details.
pub fn wpmu_welcome_user_notification(ctx: &mut Ctx, user_id: i64, password: &str, meta: Value) -> bool {
    let network = current_network(ctx);
    if !apply_filters(
        ctx,
        "wpmu_welcome_user_notification",
        Value::Int(user_id),
        &[s(password), meta.clone()],
    )
    .to_bool()
    {
        return false;
    }
    let welcome_email = site_option_str(ctx, "welcome_user_email", "");
    let Some((login, user_email)) = user_login_email(ctx, user_id) else {
        return false;
    };
    let welcome_email = lossy(&apply_filters(
        ctx,
        "update_welcome_user_email",
        s(&welcome_email),
        &[Value::Int(user_id), s(password), meta],
    ));
    let login_url = crate::login::wp_login_url(ctx)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let message = welcome_email
        .replace("SITE_NAME", &network.site_name)
        .replace("USERNAME", &login)
        .replace("PASSWORD", password)
        .replace("LOGINLINK", &login_url);
    let (_, headers) = network_from_headers(ctx);
    let site_name = if network.site_name.is_empty() {
        "WordPress".to_string()
    } else {
        network.site_name.clone()
    };
    let subject = lossy(&apply_filters(
        ctx,
        "update_welcome_user_subject",
        s(&format!("New {site_name} User: {login}")),
        &[],
    ));
    mail(ctx, &user_email, &specialchars_decode(&subject), &message, &headers);
    true
}

/// `get_current_site()`: the network `ms-settings.php` resolved for the
/// request (`$current_site`), without the `get_network` filter.
pub fn get_current_site(ctx: &mut Ctx) -> WpNetwork {
    let id = current_network_id(ctx);
    match WpNetwork::get_instance(ctx, id) {
        Ok(Some(network)) => network,
        _ => WpNetwork::bare(id, &ctx.network_domain.clone(), &ctx.network_path.clone()),
    }
}

/// `get_most_recent_post_of_user( $user_id )`: the user's newest published
/// post across their sites (`blog_id`, `post_id`, `post_date_gmt`,
/// `post_gmt_ts`); empty when none.
pub fn get_most_recent_post_of_user(ctx: &mut Ctx, user_id: i64) -> PhpArray {
    let mut most_recent = PhpArray::new();
    let mut best_ts: Option<i64> = None;
    for (blog_id, _) in user_blogs(ctx, user_id, false) {
        let prefix = ctx.database.blog_prefix(blog_id);
        let rows = ctx
            .query_rows(&format!(
                "SELECT ID, post_date_gmt FROM {prefix}posts WHERE post_author = {user_id} AND post_type = 'post' AND post_status = 'publish' ORDER BY post_date_gmt DESC LIMIT 1"
            ))
            .unwrap_or_default();
        let Some(row) = rows.first() else {
            continue;
        };
        let date = row_get(row, "post_date_gmt");
        let ts = mysql_gmt_to_unix(&date);
        if best_ts.is_none_or(|best| ts > best) {
            best_ts = Some(ts);
            most_recent = PhpArray::new();
            most_recent.insert(k("blog_id"), Value::Int(blog_id));
            most_recent.insert(k("post_id"), s(&row_get(row, "ID")));
            most_recent.insert(k("post_date_gmt"), s(&date));
            most_recent.insert(k("post_gmt_ts"), Value::Int(ts));
        }
    }
    most_recent
}

/// `check_upload_mimes( $mimes )` (on `upload_mimes`): keeps the MIME types
/// whose extension pattern contains one of the network's `upload_filetypes`.
pub fn check_upload_mimes(ctx: &mut Ctx, mimes: &PhpArray) -> PhpArray {
    let filetypes = site_option_str(ctx, "upload_filetypes", "jpg jpeg png gif");
    let mut site_mimes = PhpArray::new();
    for ext in filetypes.split(' ') {
        for (pattern, mime) in mimes.iter() {
            if !ext.is_empty() && super::key_string(pattern).contains(ext) {
                site_mimes.insert(pattern.clone(), mime.clone());
            }
        }
    }
    site_mimes
}

/// `update_posts_count()`: the `post_count` option of the current site.
pub fn update_posts_count(ctx: &mut Ctx) {
    let posts = format!("{}posts", ctx.table_prefix());
    let count = ctx
        .query_column(&format!(
            "SELECT COUNT(ID) FROM {posts} WHERE post_status = 'publish' and post_type = 'post'"
        ))
        .ok()
        .and_then(|c| c.into_iter().next())
        .map_or(0, |v| Value::String(v).to_int());
    let _ = oxipress_options::update(ctx, "post_count", Value::Int(count), &Value::Bool(true));
}

/// `wpmu_log_new_registrations( $blog_id, $user_id )` (on
/// `wp_initialize_site`): logs the new site in `registration_log`.
pub fn wpmu_log_new_registrations(ctx: &mut Ctx, blog_id: i64, user_id: i64) {
    let Some((_, email)) = user_login_email(ctx, user_id) else {
        return;
    };
    let ip: String = remote_addr(ctx)
        .chars()
        .filter(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | ' '))
        .collect();
    let date = super::current_time_mysql(ctx, false);
    let _ = ctx.query_insert_row(
        "registration_log",
        &[
            ("email", oxipress_db::Field::text(&email)),
            ("IP", oxipress_db::Field::text(&ip)),
            ("blog_id", oxipress_db::Field::Int(blog_id)),
            ("date_registered", oxipress_db::Field::text(&date)),
        ],
    );
}

/// `redirect_this_site()` (on `allowed_redirect_hosts`): the network domain.
pub fn redirect_this_site(ctx: &mut Ctx) -> Vec<String> {
    vec![current_network(ctx).domain]
}

/// `upload_is_file_too_big( $upload )` (on `wp_upload_bits`): an upload over
/// the `fileupload_maxk` limit becomes an error message.
pub fn upload_is_file_too_big(ctx: &mut Ctx, upload: Value) -> Value {
    let Value::Array(arr) = &upload else {
        return upload;
    };
    if ctx.wp_constants.contains_key("WP_IMPORTING")
        || site_option(ctx, "upload_space_check_disabled", Value::Bool(false)).to_bool()
    {
        return upload;
    }
    let maxk = site_option(ctx, "fileupload_maxk", Value::Int(1500));
    let bits = get(arr, "bits").map(Value::to_string_bytes).unwrap_or_default();
    if bits.len() as i64 > KB_IN_BYTES * maxk.to_int() {
        return s(&format!(
            "This file is too big. Files must be less than {} KB in size.<br />",
            lossy(&maxk)
        ));
    }
    upload
}

/// `signup_nonce_fields()` (on `signup_hidden_fields`): the hidden form id and
/// its nonce field.
pub fn signup_nonce_fields(ctx: &mut Ctx) -> String {
    let id = mt_rand();
    let nonce = crate::login::nonce(ctx, &format!("signup_form_{id}"))
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    format!(
        "<input type='hidden' name='signup_form_id' value='{id}' /><input type=\"hidden\" id=\"_signup_form\" name=\"_signup_form\" value=\"{nonce}\" />"
    )
}

/// The posted `signup_form_id` / `_signup_form` pair of the request.
#[derive(Debug, Default)]
pub(crate) struct SignupPost {
    pub form_id: String,
    pub nonce: String,
}

/// `signup_nonce_check( $result )` (on `wpmu_validate_user_signup` and
/// `wpmu_validate_blog_signup`): on wp-signup.php a bad form nonce adds an
/// `invalid_nonce` error.
pub fn signup_nonce_check(ctx: &mut Ctx, result: Value) -> Value {
    if !String::from_utf8_lossy(&ctx.request_uri).contains("wp-signup.php") {
        return result;
    }
    let Value::Array(mut arr) = result else {
        return result;
    };
    let post = super::ms_state(ctx).signup_post.take().unwrap_or_default();
    let siteurl = lossy(&option(ctx, "siteurl"));
    let names = oxipress_auth::cookie::CookieNames::new(siteurl.as_bytes());
    let token = oxipress_auth::cookie::session_token(
        ctx.cookies
            .iter()
            .find(|(name, _)| *name == names.logged_in.as_bytes())
            .map(|(_, value)| value.as_slice()),
    );
    let action = s(&format!("signup_form_{}", post.form_id));
    let user = ctx.current_user;
    let valid = oxipress_auth::cookie::wp_verify_nonce(ctx, post.nonce.as_bytes(), &action, user, &token)
        .ok()
        .flatten()
        .is_some();
    if !valid {
        let mut errors = get(&arr, "errors")
            .and_then(|e| error_from_value(ctx, e))
            .unwrap_or_default();
        errors.add(ctx, "invalid_nonce", "Unable to submit this form, please try again.", Value::Null);
        arr.insert(k("errors"), error_value(&errors));
    }
    super::ms_state(ctx).signup_post = Some(post);
    Value::Array(arr)
}

/// `maybe_redirect_404()` (on `template_redirect`): a 404 on the main site
/// redirects to `NOBLOGREDIRECT` (filtered through `blog_redirect_404`).
pub fn maybe_redirect_404(
    ctx: &mut Ctx,
    main: &oxipress_query::wp_query::WpQuery,
) -> Result<Option<oxipress_feeds::Response>, String> {
    if !(super::is_main_site(ctx, None) && main.flags.is_404) {
        return Ok(None);
    }
    let Some(destination) = ctx.wp_constants.get("NOBLOGREDIRECT").map(|c| c.to_php_value()) else {
        return Ok(None);
    };
    let destination = apply_filters(ctx, "blog_redirect_404", destination, &[]);
    if !destination.to_bool() {
        return Ok(None);
    }
    let mut destination = lossy(&destination);
    if destination == "%siteurl%" {
        destination = crate::admin::multisite_ops::network_home_url(ctx, "");
    }
    crate::login::redirect(ctx, Vec::new(), destination.into_bytes(), 302).map(Some)
}

/// `maybe_add_existing_user_to_blog()` (on `init`): a `/newbloguser/{key}`
/// request adds the invited user stored in `new_user_{key}` to the site and
/// answers with `wp_die()`.
pub fn maybe_add_existing_user_to_blog(ctx: &mut Ctx) -> Result<Option<oxipress_feeds::Response>, String> {
    let uri = String::from_utf8_lossy(&ctx.request_uri).into_owned();
    if !uri.contains("/newbloguser/") {
        return Ok(None);
    }
    let mut parts: Vec<&str> = uri.split('/').collect();
    let mut key = parts.pop().unwrap_or("").to_string();
    if key.is_empty() {
        key = parts.pop().unwrap_or("").to_string();
    }
    let option_name = format!("new_user_{key}");
    let details = option(ctx, &option_name);
    if details.to_bool() {
        let _ = oxipress_options::delete(ctx, &option_name);
    }
    let home = crate::login::home_url(ctx, "")?;
    let home = String::from_utf8_lossy(&home).into_owned();
    let added = details.to_bool() && add_existing_user_to_blog(ctx, &details).is_some_and(|r| r.is_ok());
    if !added {
        let body = format!(
            "<div class=\"wp-die-message\">An error occurred adding you to this site. Go to the <a href=\"{home}\">homepage</a>.</div>"
        );
        return crate::login::die_page(ctx, b"WordPress &rsaquo; Error", body.as_bytes(), 500, Vec::new())
            .map(Some);
    }
    let admin = crate::login::admin_url(ctx, "", "admin")?;
    let admin = String::from_utf8_lossy(&admin).into_owned();
    let body = format!(
        "<div class=\"wp-die-message\">You have been added to this site. Please visit the <a href=\"{home}\">homepage</a> or <a href=\"{admin}\">log in</a> using your username and password.</div>"
    );
    crate::login::die_page(ctx, b"WordPress &rsaquo; Success", body.as_bytes(), 200, Vec::new()).map(Some)
}

/// `add_existing_user_to_blog( $details )`: adds `$details['user_id']` with
/// `$details['role']` to the current site and fires `added_existing_user`.
/// None when `$details` is not an array.
pub fn add_existing_user_to_blog(ctx: &mut Ctx, details: &Value) -> Option<Result<(), String>> {
    let Value::Array(details) = details else {
        return None;
    };
    let blog_id = current_blog_id(ctx);
    let user_id = get(details, "user_id").map_or(0, Value::to_int);
    let role = get(details, "role").map(lossy).unwrap_or_default();
    let result = crate::admin::multisite_ops::add_user_to_blog(ctx, blog_id, user_id.max(0) as u64, &role);
    let result_value = match &result {
        Ok(()) => Value::Bool(true),
        Err(message) => error_value(&wp_error(ctx, "add_user_to_blog", message)),
    };
    do_action(ctx, "added_existing_user", &[Value::Int(user_id), result_value]);
    Some(result)
}

/// `add_new_user_to_blog( $user_id, $password, $meta )` (on
/// `wpmu_activate_user`): a user invited to a site (`add_to_blog` /
/// `new_role` in the signup meta) is moved from the main site to it.
pub fn add_new_user_to_blog(ctx: &mut Ctx, user_id: i64, meta: &Value) {
    let Value::Array(meta) = meta else {
        return;
    };
    let Some(blog_id) = get(meta, "add_to_blog").filter(|v| v.to_bool()).map(Value::to_int) else {
        return;
    };
    let role = get(meta, "new_role").map(lossy).unwrap_or_default();
    let mut network = current_network(ctx);
    let main_site = network.get_main_site_id(ctx).unwrap_or(1);
    let _ = crate::admin::multisite_ops::remove_user_from_blog(ctx, main_site, user_id.max(0) as u64);
    if crate::admin::multisite_ops::add_user_to_blog(ctx, blog_id, user_id.max(0) as u64, &role).is_ok() {
        update_user_meta(ctx, user_id, "primary_blog", Value::Int(blog_id));
    }
}

/// `fix_phpmailer_messageid( $phpmailer )` (on `phpmailer_init`): the
/// network domain, which becomes `$phpmailer->Hostname` (the Message-ID host).
pub fn fix_phpmailer_messageid(ctx: &mut Ctx) -> String {
    current_network(ctx).domain
}

/// `is_user_spammy( $user )`: whether the user (by login, or the current
/// user) is marked as spam.
pub fn is_user_spammy(ctx: &mut Ctx, user_login: Option<&str>) -> bool {
    let base = ctx.base_prefix();
    let condition = match user_login {
        Some(login) if !login.is_empty() => format!("user_login = {}", sql_quote(login)),
        _ => format!("ID = {}", ctx.current_user),
    };
    ctx.query_rows(&format!("SELECT spam FROM `{base}users` WHERE {condition} LIMIT 1"))
        .ok()
        .and_then(|rows| rows.first().map(|row| row_get(row, "spam") == "1"))
        .unwrap_or(false)
}

/// `update_blog_public( $old_value, $value )` (on `update_option_blog_public`):
/// mirrors the option into the site's `public` flag.
pub fn update_blog_public(ctx: &mut Ctx, value: &Value) {
    let blog_id = current_blog_id(ctx);
    super::blogs::update_blog_status(ctx, blog_id, "public", Value::Int(value.to_int()));
}

/// `users_can_register_signup_filter()` (on `option_users_can_register`):
/// whether the network allows user registration.
pub fn users_can_register_signup_filter(ctx: &mut Ctx) -> bool {
    let registration = site_option_str(ctx, "registration", "");
    registration == "all" || registration == "user"
}

/// The default `welcome_user_email`.
const WELCOME_USER_EMAIL: &str = "Howdy USERNAME,\n\nYour new account is set up.\n\nYou can log in with the following information:\nUsername: USERNAME\nPassword: PASSWORD\nLOGINLINK\n\nThanks!\n\n--The Team @ SITE_NAME";

/// `welcome_user_msg_filter( $text )` (on `site_option_welcome_user_email`):
/// an empty welcome email is replaced (and stored) with the default.
pub fn welcome_user_msg_filter(ctx: &mut Ctx, text: Value) -> Value {
    if text.to_bool() {
        return text;
    }
    // Remove the filter so the update below does not recurse.
    ctx.hooks
        .remove("site_option_welcome_user_email", "welcome_user_msg_filter", 10);
    let _ = oxipress_options::site::update_site_option(ctx, "welcome_user_email", s(WELCOME_USER_EMAIL));
    s(WELCOME_USER_EMAIL)
}

/// `force_ssl_content( $force )`: sets (and returns the previous) or reads
/// whether content URLs are forced to HTTPS.
pub fn force_ssl_content(ctx: &mut Ctx, force: Option<bool>) -> bool {
    let state = super::ms_state(ctx);
    match force {
        Some(force) => std::mem::replace(&mut state.forced_content, force),
        None => state.forced_content,
    }
}

/// `filter_SSL( $url )`: an HTTPS URL when content is forced to SSL on an
/// HTTPS request; the home URL for a non-string.
pub fn filter_ssl(ctx: &mut Ctx, url: &Value) -> Value {
    let Value::String(url) = url else {
        return crate::login::home_url(ctx, "")
            .map(Value::String)
            .unwrap_or(Value::Bool(false));
    };
    if force_ssl_content(ctx, None) && ctx.is_ssl() {
        return crate::login::set_url_scheme(ctx, url, Some("https"))
            .map(Value::String)
            .unwrap_or_else(|_| Value::String(url.clone()));
    }
    Value::String(url.clone())
}

/// `wp_schedule_update_network_counts()` (on `admin_init`): schedules the
/// twice-daily `update_network_counts` event on the main site.
pub fn wp_schedule_update_network_counts(ctx: &mut Ctx) -> Result<(), String> {
    if !super::is_main_site(ctx, None) {
        return Ok(());
    }
    let scheduled = crate::cron_api::wp_next_scheduled(ctx, s("update_network_counts"), Value::Array(PhpArray::new()))
        .map_err(|e| format!("{e:?}"))?;
    if !scheduled.to_bool() && !ctx.installing {
        let time = now(ctx);
        let _ = crate::cron_api::wp_schedule_event(
            ctx,
            Value::Int(time),
            s("twicedaily"),
            s("update_network_counts"),
            Value::Array(PhpArray::new()),
            false,
        )
        .map_err(|e| format!("{e:?}"))?;
    }
    Ok(())
}

/// `wp_update_network_counts( $network_id )` (the `update_network_counts`
/// event): recounts the network's users and sites.
pub fn wp_update_network_counts(ctx: &mut Ctx, network_id: Option<i64>) {
    wp_update_network_user_counts(ctx, network_id);
    wp_update_network_site_counts(ctx, network_id);
}

/// `wp_maybe_update_network_site_counts( $network_id )`: recounts the sites
/// right away on small networks (`enable_live_network_counts`).
pub fn wp_maybe_update_network_site_counts(ctx: &mut Ctx, network_id: Option<i64>) {
    let is_small_network = !wp_is_large_network(ctx, "sites", network_id);
    if !apply_filters(ctx, "enable_live_network_counts", Value::Bool(is_small_network), &[s("sites")]).to_bool() {
        return;
    }
    wp_update_network_site_counts(ctx, network_id);
}

/// `wp_maybe_update_network_user_counts( $network_id )`: recounts the users
/// right away on small networks.
pub fn wp_maybe_update_network_user_counts(ctx: &mut Ctx, network_id: Option<i64>) {
    let is_small_network = !wp_is_large_network(ctx, "users", network_id);
    if !apply_filters(ctx, "enable_live_network_counts", Value::Bool(is_small_network), &[s("users")]).to_bool() {
        return;
    }
    wp_update_network_user_counts(ctx, network_id);
}

/// `wp_update_network_site_counts( $network_id )`: the network's
/// `blog_count` (sites that are not spam, deleted or archived).
pub fn wp_update_network_site_counts(ctx: &mut Ctx, network_id: Option<i64>) {
    let network_id = network_id
        .filter(|id| *id != 0)
        .unwrap_or_else(|| current_network_id(ctx));
    let mut args = PhpArray::new();
    args.insert(k("network_id"), Value::Int(network_id));
    args.insert(k("spam"), Value::Int(0));
    args.insert(k("deleted"), Value::Int(0));
    args.insert(k("archived"), Value::Int(0));
    args.insert(k("count"), Value::Bool(true));
    args.insert(k("update_site_meta_cache"), Value::Bool(false));
    let count = oxipress_query::wp_site_query::SiteQuery::new(ctx, None)
        .and_then(|mut q| q.query(ctx, &Value::Array(args)))
        .map(|c| c.to_int())
        .unwrap_or(0);
    let _ = oxipress_options::site::update_network(ctx, &Value::Int(network_id), "blog_count", Value::Int(count));
}

/// `wp_update_network_user_counts( $network_id )` = `wp_update_user_counts()`:
/// the network's `user_count` (users not marked spam or deleted).
pub fn wp_update_network_user_counts(ctx: &mut Ctx, network_id: Option<i64>) {
    let network_id = network_id
        .filter(|id| *id != 0)
        .unwrap_or_else(|| current_network_id(ctx));
    let base = ctx.base_prefix();
    let count = ctx
        .query_column(&format!(
            "SELECT COUNT(ID) as c FROM `{base}users` WHERE spam = '0' AND deleted = '0'"
        ))
        .ok()
        .and_then(|c| c.into_iter().next())
        .map_or(0, |v| Value::String(v).to_int());
    let _ = oxipress_options::site::update_network(ctx, &Value::Int(network_id), "user_count", Value::Int(count));
}

/// `get_space_used()`: the uploads directory size in MB
/// (`pre_get_space_used` can answer first).
pub fn get_space_used(ctx: &mut Ctx) -> f64 {
    let pre = apply_filters(ctx, "pre_get_space_used", Value::Bool(false), &[]);
    if !matches!(pre, Value::Bool(false)) {
        return pre.to_float();
    }
    let Some(basedir) = upload_basedir(ctx) else {
        return 0.0;
    };
    dir_size(&basedir) as f64 / MB_IN_BYTES as f64
}

/// `wp_upload_dir()['basedir']` of the current site.
fn upload_basedir(ctx: &mut Ctx) -> Option<std::path::PathBuf> {
    let root = crate::login::INSTALL_ROOT.get()?.join("wp-content").join("uploads");
    if super::is_main_site(ctx, None) {
        Some(root)
    } else {
        Some(root.join("sites").join(current_blog_id(ctx).to_string()))
    }
}

fn dir_size(path: &std::path::Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else {
        return 0;
    };
    entries
        .flatten()
        .map(|entry| match entry.metadata() {
            Ok(meta) if meta.is_dir() => dir_size(&entry.path()),
            Ok(meta) => meta.len(),
            Err(_) => 0,
        })
        .sum()
}

/// `get_space_allowed()`: the site's upload quota in MB (`blog_upload_space`
/// option, then network option, then 100), filtered.
pub fn get_space_allowed(ctx: &mut Ctx) -> Value {
    let mut space_allowed = option(ctx, "blog_upload_space");
    if space_allowed.numeric_value().is_none() {
        space_allowed = site_option(ctx, "blog_upload_space", Value::Bool(false));
    }
    if space_allowed.numeric_value().is_none() {
        space_allowed = Value::Int(100);
    }
    apply_filters(ctx, "get_space_allowed", space_allowed, &[])
}

/// `get_upload_space_available()`: the bytes left in the upload quota.
pub fn get_upload_space_available(ctx: &mut Ctx) -> i64 {
    let allowed = get_space_allowed(ctx).to_float().max(0.0);
    let space_allowed = (allowed * MB_IN_BYTES as f64) as i64;
    if site_option(ctx, "upload_space_check_disabled", Value::Bool(false)).to_bool() {
        return space_allowed;
    }
    let space_used = (get_space_used(ctx) * MB_IN_BYTES as f64) as i64;
    (space_allowed - space_used).max(0)
}

/// `is_upload_space_available()`.
pub fn is_upload_space_available(ctx: &mut Ctx) -> bool {
    if site_option(ctx, "upload_space_check_disabled", Value::Bool(false)).to_bool() {
        return true;
    }
    get_upload_space_available(ctx) != 0
}

/// `upload_size_limit_filter( $size )` (on `upload_size_limit`): caps the
/// upload size at `fileupload_maxk` and the space left.
pub fn upload_size_limit_filter(ctx: &mut Ctx, size: i64) -> i64 {
    let maxk = site_option(ctx, "fileupload_maxk", Value::Int(1500)).to_int();
    let max_bytes = KB_IN_BYTES * maxk;
    if site_option(ctx, "upload_space_check_disabled", Value::Bool(false)).to_bool() {
        return size.min(max_bytes);
    }
    size.min(max_bytes).min(get_upload_space_available(ctx))
}

/// `wp_is_large_network( $using, $network_id )`: over 10,000 sites (or a
/// large user count), filtered through `wp_is_large_network`.
pub fn wp_is_large_network(ctx: &mut Ctx, using: &str, network_id: Option<i64>) -> bool {
    let network_id = network_id
        .filter(|id| *id != 0)
        .unwrap_or_else(|| current_network_id(ctx));
    if using == "users" {
        let count = get_user_count(ctx, Some(network_id));
        let is_large = apply_filters(
            ctx,
            "wp_is_large_user_count",
            Value::Bool(count > 10000),
            &[Value::Int(count), Value::Int(network_id)],
        );
        return apply_filters(
            ctx,
            "wp_is_large_network",
            is_large,
            &[s("users"), Value::Int(count), Value::Int(network_id)],
        )
        .to_bool();
    }
    let count = get_blog_count(ctx, Some(network_id));
    let is_large = Value::Bool(count.to_int() > 10000);
    apply_filters(
        ctx,
        "wp_is_large_network",
        is_large,
        &[s("sites"), count, Value::Int(network_id)],
    )
    .to_bool()
}

/// `get_subdirectory_reserved_names()`: slugs a subdirectory site may not
/// use, filtered through `subdirectory_reserved_names`.
pub fn get_subdirectory_reserved_names(ctx: &mut Ctx) -> Vec<String> {
    let names = list(&[
        "page",
        "comments",
        "blog",
        "files",
        "feed",
        "wp-admin",
        "wp-content",
        "wp-includes",
        "wp-json",
        "embed",
    ]);
    values_of(&apply_filters(ctx, "subdirectory_reserved_names", names, &[]))
}

/// `update_network_option_new_admin_email( $old_value, $value )` (on
/// `update_site_option_new_admin_email`): stores a confirmation hash and
/// emails the new network admin address a confirmation link.
pub fn update_network_option_new_admin_email(ctx: &mut Ctx, value: &str) {
    if site_option_str(ctx, "admin_email", "") == value || !is_email(ctx, value) {
        return;
    }
    let hash = oxipress_php::functions::md5_hex(format!("{value}{}{}", now(ctx), mt_rand()).as_bytes());
    let mut new_admin_email = PhpArray::new();
    new_admin_email.insert(k("hash"), s(&hash));
    new_admin_email.insert(k("newemail"), s(value));
    let _ = oxipress_options::site::update_site_option(ctx, "network_admin_hash", Value::Array(new_admin_email.clone()));
    let email_text = "Howdy ###USERNAME###,\n\nYou recently requested to have the network admin email address on\nyour network changed.\n\nIf this is correct, please click on the following link to change it:\n###ADMIN_URL###\n\nYou can safely ignore and delete this email if you do not want to\ntake this action.\n\nThis email has been sent to ###EMAIL###\n\nRegards,\nAll at ###SITENAME###\n###SITEURL###";
    let content = lossy(&apply_filters(
        ctx,
        "new_network_admin_email_content",
        s(email_text),
        &[Value::Array(new_admin_email)],
    ));
    let user_id = ctx.current_user as i64;
    let (login, _) = user_login_email(ctx, user_id).unwrap_or_default();
    let admin_url = crate::admin::multisite_ops::network_admin_url(ctx, &format!("settings.php?network_admin_hash={hash}"));
    let admin_url = esc_url(ctx, &admin_url);
    let site_name = specialchars_decode(&site_option_str(ctx, "site_name", ""));
    let site_url = crate::admin::multisite_ops::network_home_url(ctx, "");
    let content = content
        .replace("###USERNAME###", &login)
        .replace("###ADMIN_URL###", &admin_url)
        .replace("###EMAIL###", value)
        .replace("###SITENAME###", &site_name)
        .replace("###SITEURL###", &site_url);
    mail(
        ctx,
        value,
        &format!("[{site_name}] Network Admin Email Change Request"),
        &content,
        "",
    );
}

/// `wp_network_admin_email_change_notification( $option_name, $new_email,
/// $old_email, $network_id )` (on `update_site_option_admin_email`): tells the
/// old network admin address about the change.
pub fn wp_network_admin_email_change_notification(
    ctx: &mut Ctx,
    new_email: &str,
    old_email: &str,
    network_id: i64,
) {
    let send = !(old_email.is_empty() || old_email == "you@example.com");
    if !apply_filters(
        ctx,
        "send_network_admin_email_change_email",
        Value::Bool(send),
        &[s(old_email), s(new_email), Value::Int(network_id)],
    )
    .to_bool()
    {
        return;
    }
    let text = "Hi,\n\nThis notice confirms that the network admin email address was changed on ###SITENAME###.\n\nThe new network admin email address is ###NEW_EMAIL###.\n\nThis email has been sent to ###OLD_EMAIL###\n\nRegards,\nAll at ###SITENAME###\n###SITEURL###";
    let mut email = PhpArray::new();
    email.insert(k("to"), s(old_email));
    email.insert(k("subject"), s("[%s] Network Admin Email Changed"));
    email.insert(k("message"), s(text));
    email.insert(k("headers"), s(""));
    let network_name = specialchars_decode(&site_option_str(ctx, "site_name", ""));
    let email = match apply_filters(
        ctx,
        "network_admin_email_change_email",
        Value::Array(email.clone()),
        &[s(old_email), s(new_email), Value::Int(network_id)],
    ) {
        Value::Array(filtered) => filtered,
        _ => email,
    };
    let field = |name: &str| get(&email, name).map(lossy).unwrap_or_default();
    let home = crate::login::home_url(ctx, "")
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    let message = field("message")
        .replace("###OLD_EMAIL###", old_email)
        .replace("###NEW_EMAIL###", new_email)
        .replace("###SITENAME###", &network_name)
        .replace("###SITEURL###", &home);
    let subject = sprintf(&field("subject"), &[&network_name]);
    mail(ctx, &field("to"), &subject, &message, &field("headers"));
}

#[cfg(test)]
mod tests {
    use super::mysql_gmt_to_unix;

    #[test]
    fn mysql_gmt_dates_become_unix_times() {
        assert_eq!(mysql_gmt_to_unix("1970-01-02 00:00:00"), 86_400);
        assert_eq!(mysql_gmt_to_unix("garbage"), 0);
    }
}

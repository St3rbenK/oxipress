//! `wp-includes/ms-deprecated.php`: each function raises
//! `_deprecated_function()` and then does what WordPress still does.

use super::{Ctx, deprecated, k, lossy, s, site_option, sql_quote};
use oxipress_hooks::{apply_filters, do_action};
use oxipress_php::{Key, PhpArray, Value};
use oxipress_query::QueryContext as _;
use oxipress_query::wp_site::WpSite;

/// The ID of the user with that `user_login` / `user_email`
/// (`get_user_by()`), if any.
fn user_id_by(ctx: &mut Ctx, field: &str, value: &str) -> Option<i64> {
    let base = ctx.base_prefix();
    ctx.query_column(&format!(
        "SELECT ID FROM `{base}users` WHERE {field} = {} LIMIT 1",
        sql_quote(value)
    ))
    .ok()?
    .into_iter()
    .next()
    .map(|id| Value::String(id).to_int())
}

/// `get_dashboard_blog()`, deprecated for `get_site()`: the
/// `dashboard_blog` site, else the network's main site.
pub fn get_dashboard_blog(ctx: &mut Ctx) -> Option<WpSite> {
    deprecated(ctx, "get_dashboard_blog", "3.1.0", "get_site()");
    let blog = site_option(ctx, "dashboard_blog", Value::Bool(false));
    if blog.to_bool() {
        return super::site::get_site(ctx, blog.to_int());
    }
    let mut network = super::current_network(ctx);
    let main = network.get_main_site_id(ctx).unwrap_or(1);
    super::site::get_site(ctx, main)
}

/// `generate_random_password( $len )`, deprecated for `wp_generate_password()`.
pub fn generate_random_password(ctx: &mut Ctx, len: usize) -> String {
    deprecated(ctx, "generate_random_password", "3.0.0", "wp_generate_password()");
    oxipress_auth::pluggable::generate_password(len).unwrap_or_default()
}

/// `is_site_admin( $user_login )`, deprecated for `is_super_admin()`.
pub fn is_site_admin(ctx: &mut Ctx, user_login: &str) -> bool {
    deprecated(ctx, "is_site_admin", "3.0.0", "is_super_admin()");
    let user_id = if user_login.is_empty() {
        ctx.current_user as i64
    } else {
        user_id_by(ctx, "user_login", user_login).unwrap_or(0)
    };
    user_id != 0 && oxipress_auth::capabilities::is_super_admin(ctx, user_id).unwrap_or(false)
}

/// The `graceful_fail_template` default.
const GRACEFUL_FAIL_TEMPLATE: &str = "<!DOCTYPE html>
<html><head>
<meta http-equiv=\"Content-Type\" content=\"text/html; charset=UTF-8\" />
<title>Error!</title>
<style>
img {
\tborder: 0;
}
body {
line-height: 1.6em; font-family: Georgia, serif; width: 390px; margin: auto;
text-align: center;
}
.message {
\tfont-size: 22px;
\twidth: 350px;
\tmargin: auto;
}
</style>
</head>
<body>
<p class=\"message\">%s</p>
</body>
</html>";

/// `graceful_fail( $message )`, deprecated for `wp_die()`: the page that
/// ends the request with the message.
pub fn graceful_fail(ctx: &mut Ctx, message: &str) -> oxipress_feeds::Response {
    deprecated(ctx, "graceful_fail", "3.0.0", "wp_die()");
    let message = apply_filters(ctx, "graceful_fail", s(message), &[]);
    let template = apply_filters(ctx, "graceful_fail_template", s(GRACEFUL_FAIL_TEMPLATE), &[]);
    let body = oxipress_php::sprintf::vsprintf(&template.to_string_bytes(), &[message]).unwrap_or_default();
    oxipress_feeds::Response {
        status: 200,
        headers: vec![("Content-Type".into(), "text/html; charset=UTF-8".into())],
        body,
    }
}

/// `get_user_details( $username )`, deprecated for `get_user_by()`.
pub fn get_user_details(ctx: &mut Ctx, username: &str) -> Option<oxipress_auth::capabilities::User> {
    deprecated(ctx, "get_user_details", "3.0.0", "get_user_by()");
    let id = user_id_by(ctx, "user_login", username)?;
    oxipress_auth::capabilities::get_userdata(ctx, &Value::Int(id)).ok().flatten()
}

/// `clear_global_post_cache( $post_id )`, deprecated for
/// `clean_post_cache()`: does nothing else.
pub fn clear_global_post_cache(ctx: &mut Ctx, _post_id: i64) {
    deprecated(ctx, "clear_global_post_cache", "3.0.0", "clean_post_cache()");
}

/// `is_main_blog()`, deprecated for `is_main_site()`.
pub fn is_main_blog(ctx: &mut Ctx) -> bool {
    deprecated(ctx, "is_main_blog", "3.0.0", "is_main_site()");
    super::is_main_site(ctx, None)
}

/// `validate_email( $email, $check_domain )`, deprecated for `is_email()`.
pub fn validate_email(ctx: &mut Ctx, email: &str) -> Value {
    deprecated(ctx, "validate_email", "3.0.0", "is_email()");
    oxipress_formatting::email::is_email(ctx, email.as_bytes())
}

/// `get_blog_list( $start, $num )`, deprecated for `wp_get_sites()`: the
/// network's public, active sites by registration date, keyed by ID, each
/// with its `postcount`. `num` None is `'all'`.
pub fn get_blog_list(ctx: &mut Ctx, start: usize, num: Option<usize>) -> Vec<(i64, PhpArray)> {
    deprecated(ctx, "get_blog_list", "3.0.0", "wp_get_sites()");
    let base = ctx.base_prefix();
    let network_id = super::current_network_id(ctx);
    let rows = ctx
        .query_rows(&format!(
            "SELECT blog_id, domain, path FROM `{base}blogs` WHERE site_id = {network_id} AND public = '1' AND archived = '0' AND mature = '0' AND spam = '0' AND deleted = '0' ORDER BY registered DESC"
        ))
        .unwrap_or_default();
    let mut blog_list: Vec<(i64, PhpArray)> = Vec::new();
    for row in rows {
        let mut details = PhpArray::new();
        for (column, value) in &row {
            details.insert(
                Key::from_bytes(column.as_bytes().to_vec()),
                value.clone().map_or(Value::Null, Value::String),
            );
        }
        let blog_id = details.get(&k("blog_id")).map_or(0, Value::to_int);
        let prefix = ctx.database.blog_prefix(blog_id);
        let count = ctx
            .query_column(&format!(
                "SELECT COUNT(ID) FROM {prefix}posts WHERE post_status='publish' AND post_type='post'"
            ))
            .ok()
            .and_then(|c| c.into_iter().next())
            .map_or(Value::Null, Value::String);
        details.insert(k("postcount"), count);
        match blog_list.iter_mut().find(|(id, _)| *id == blog_id) {
            Some(entry) => entry.1 = details,
            None => blog_list.push((blog_id, details)),
        }
    }
    let num = num.unwrap_or(blog_list.len());
    blog_list.into_iter().skip(start).take(num).collect()
}

/// `get_most_active_blogs( $num, $display )`, deprecated: the sites with
/// the most published posts, as `get_blog_list()` entries, plus the list
/// items `$display` echoes.
pub fn get_most_active_blogs(ctx: &mut Ctx, num: usize, display: bool) -> (Vec<(i64, PhpArray)>, String) {
    deprecated(ctx, "get_most_active_blogs", "3.0.0", "");
    let mut blogs = get_blog_list(ctx, 0, None);
    // arsort() on the post counts.
    blogs.sort_by(|a, b| {
        let count = |d: &PhpArray| d.get(&k("postcount")).map_or(0.0, Value::to_float);
        count(&b.1).total_cmp(&count(&a.1))
    });
    let mut html = String::new();
    if display {
        for (_, details) in &blogs {
            let field = |name: &str| details.get(&k(name)).map(lossy).unwrap_or_default();
            let url = crate::login::esc_url(
                ctx,
                format!("http://{}{}", field("domain"), field("path")).as_bytes(),
            )
            .map(|b| String::from_utf8_lossy(&b).into_owned())
            .unwrap_or_default();
            html.push_str(&format!("<li>{} <a href='{url}'>{url}</a></li>", field("postcount")));
        }
    }
    blogs.truncate(num);
    (blogs, html)
}

/// The `ref` / `redirect` request values `wpmu_admin_do_redirect()` reads.
#[derive(Debug, Default)]
pub struct AdminRedirectRequest {
    pub get_ref: Option<String>,
    pub post_ref: Option<String>,
    pub http_referer: Option<String>,
    pub get_redirect: Option<String>,
    pub post_redirect: Option<String>,
}

/// `wpmu_admin_do_redirect( $url )`, deprecated for `wp_redirect()`: the
/// redirect to the posted `ref`, the referer or `$url`.
pub fn wpmu_admin_do_redirect(
    ctx: &mut Ctx,
    url: &str,
    request: &AdminRedirectRequest,
) -> Result<oxipress_feeds::Response, String> {
    deprecated(ctx, "wpmu_admin_do_redirect", "3.3.0", "wp_redirect()");
    let mismatch = |ctx: &mut Ctx| {
        crate::login::die_page(
            ctx,
            b"Sorry, you are not allowed to view this item.",
            b"<div class=\"wp-die-message\">A variable mismatch has been detected.</div>",
            400,
            Vec::new(),
        )
    };
    let reference = match (&request.get_ref, &request.post_ref) {
        (Some(get), Some(post)) if get != post => return mismatch(ctx),
        (_, Some(post)) => post.clone(),
        (Some(get), None) => get.clone(),
        (None, None) => String::new(),
    };
    if !reference.is_empty() {
        let reference = wpmu_admin_redirect_add_updated_param(ctx, &reference);
        return crate::login::redirect(ctx, Vec::new(), reference.into_bytes(), 302);
    }
    if let Some(referer) = request.http_referer.as_ref().filter(|r| !r.is_empty()) {
        return crate::login::redirect(ctx, Vec::new(), referer.clone().into_bytes(), 302);
    }
    let mut url = wpmu_admin_redirect_add_updated_param(ctx, url);
    match (&request.get_redirect, &request.post_redirect) {
        (Some(get), Some(post)) if get != post => return mismatch(ctx),
        (Some(get), _) => {
            if let Some(search) = get.strip_prefix("s_") {
                let search = crate::login::esc_html(ctx, search.as_bytes())?;
                url.push_str(&format!("&action=blogs&s={}", String::from_utf8_lossy(&search)));
            }
        }
        (None, Some(post)) => url = wpmu_admin_redirect_add_updated_param(ctx, post),
        (None, None) => {}
    }
    crate::login::redirect(ctx, Vec::new(), url.into_bytes(), 302)
}

/// `wpmu_admin_redirect_add_updated_param( $url )`, deprecated for
/// `add_query_arg()`: appends `updated=true` unless present.
pub fn wpmu_admin_redirect_add_updated_param(ctx: &mut Ctx, url: &str) -> String {
    deprecated(ctx, "wpmu_admin_redirect_add_updated_param", "3.3.0", "add_query_arg()");
    add_updated_param(url)
}

fn add_updated_param(url: &str) -> String {
    if url.contains("updated=true") {
        url.to_string()
    } else if url.contains('?') {
        format!("{url}&updated=true")
    } else {
        format!("{url}?updated=true")
    }
}

/// `get_user_id_from_string( $email_or_login )`, deprecated for
/// `get_user_by()`: the user ID by email or login (a numeric string is
/// returned as is), 0 when none.
pub fn get_user_id_from_string(ctx: &mut Ctx, email_or_login: &str) -> Value {
    deprecated(ctx, "get_user_id_from_string", "3.6.0", "get_user_by()");
    let user = if oxipress_formatting::email::is_email(ctx, email_or_login.as_bytes()).to_bool() {
        user_id_by(ctx, "user_email", email_or_login)
    } else if s(email_or_login).numeric_value().is_some() {
        return s(email_or_login);
    } else {
        user_id_by(ctx, "user_login", email_or_login)
    };
    Value::Int(user.unwrap_or(0))
}

/// `get_blogaddress_by_domain( $domain, $path )`, deprecated: the address of
/// a site from its domain and path.
pub fn get_blogaddress_by_domain(ctx: &mut Ctx, domain: &str, path: &str) -> Value {
    deprecated(ctx, "get_blogaddress_by_domain", "3.7.0", "");
    let http_host = String::from_utf8_lossy(&ctx.request_host).into_owned();
    let url = blogaddress_by_domain(super::load::is_subdomain_install(ctx), &http_host, domain, path);
    oxipress_formatting::url::sanitize_url(ctx, s(&url), Value::Null).unwrap_or(s(""))
}

fn blogaddress_by_domain(subdomain: bool, http_host: &str, domain: &str, path: &str) -> String {
    if subdomain || domain == http_host {
        return format!("http://{domain}{path}");
    }
    // substr( $domain, 0, strpos( $domain, '.' ) ) with strpos() false as 0.
    let dot = domain.find('.').unwrap_or(0);
    let blogname = &domain[..dot];
    let mut url = format!("http://{}{path}", domain.get(dot + 1..).unwrap_or(""));
    // We're not installing the main blog.
    if blogname != "www." {
        url.push_str(&format!("{blogname}/"));
    }
    url
}

/// `create_empty_blog( $domain, $path, $weblog_title, $site_id )`,
/// deprecated: inserts and installs a site, or returns the error message.
pub fn create_empty_blog(
    ctx: &mut Ctx,
    domain: &str,
    path: &str,
    weblog_title: &str,
    site_id: i64,
) -> Result<i64, String> {
    deprecated(ctx, "create_empty_blog", "4.4.0", "");
    let path = if path.is_empty() { "/" } else { path };
    // Check if the domain has been used already. We should return an error message.
    if super::functions::domain_exists(ctx, domain, path, site_id).to_bool() {
        return Err("<strong>Error:</strong> Site URL you&#8217;ve entered is already taken.".into());
    }
    let Some(blog_id) = insert_blog(ctx, domain, path, site_id) else {
        return Err("<strong>Error:</strong> There was a problem creating site entry.".into());
    };
    ctx.switch_to_blog(blog_id);
    let installed = install_blog(ctx, blog_id, weblog_title);
    ctx.restore_current_blog();
    installed?;
    Ok(blog_id)
}

/// `get_admin_users_for_domain( $domain, $path )`, deprecated: the
/// `admin_user_id` users of the network at that address (the current one
/// when `$domain` is empty). None when no network matches.
pub fn get_admin_users_for_domain(ctx: &mut Ctx, domain: &str, path: &str) -> Option<Vec<PhpArray>> {
    deprecated(ctx, "get_admin_users_for_domain", "4.4.0", "");
    let base = ctx.base_prefix();
    let network_id = if domain.is_empty() {
        super::current_network_id(ctx)
    } else {
        ctx.query_column(&format!(
            "SELECT id FROM `{base}site` WHERE domain = {} AND path = {} ORDER BY id ASC LIMIT 1",
            sql_quote(domain),
            sql_quote(path)
        ))
        .ok()
        .and_then(|ids| ids.into_iter().next())
        .map_or(0, |id| Value::String(id).to_int())
    };
    if network_id == 0 {
        return None;
    }
    let rows = ctx
        .query_rows(&format!(
            "SELECT u.ID, u.user_login, u.user_pass FROM `{base}users` AS u, `{base}sitemeta` AS sm WHERE sm.meta_key = 'admin_user_id' AND u.ID = sm.meta_value AND sm.site_id = {network_id}"
        ))
        .unwrap_or_default();
    Some(
        rows.iter()
            .map(|row| {
                let mut out = PhpArray::new();
                for (column, value) in row {
                    out.insert(
                        Key::from_bytes(column.as_bytes().to_vec()),
                        value.clone().map_or(Value::Null, Value::String),
                    );
                }
                out
            })
            .collect(),
    )
}

/// `wp_get_sites( $args )`, deprecated for `get_sites()`: the matching sites
/// as arrays (none on a large network).
pub fn wp_get_sites(ctx: &mut Ctx, args: &PhpArray) -> Vec<PhpArray> {
    deprecated(ctx, "wp_get_sites", "4.6.0", "get_sites()");
    if super::functions::wp_is_large_network(ctx, "sites", None) {
        return Vec::new();
    }
    let mut parsed = PhpArray::new();
    parsed.insert(k("network_id"), Value::Int(super::current_network_id(ctx)));
    for name in ["public", "archived", "mature", "spam", "deleted"] {
        parsed.insert(k(name), Value::Null);
    }
    parsed.insert(k("limit"), Value::Int(100));
    parsed.insert(k("offset"), Value::Int(0));
    for (key, value) in args.iter() {
        parsed.insert(key.clone(), value.clone());
    }
    // Backward compatibility.
    if let Some(Value::Array(ids)) = parsed.get(&k("network_id")).cloned() {
        parsed.insert(k("network__in"), Value::Array(ids));
        parsed.insert(k("network_id"), Value::Null);
    }
    let limit = parsed.get(&k("limit")).cloned().unwrap_or(Value::Null);
    if limit.numeric_value().is_some() {
        parsed.insert(k("number"), limit);
        parsed.insert(k("limit"), Value::Null);
    } else if !limit.to_bool() {
        parsed.insert(k("number"), Value::Int(0));
        parsed.insert(k("limit"), Value::Null);
    }
    // Make sure count is disabled.
    parsed.insert(k("count"), Value::Bool(false));
    let sites = oxipress_query::wp_site_query::SiteQuery::new(ctx, None)
        .and_then(|mut q| q.query(ctx, &Value::Array(parsed)))
        .unwrap_or(Value::Null);
    let Value::Array(sites) = sites else {
        return Vec::new();
    };
    let mut results = Vec::new();
    for (_, site) in sites.iter() {
        let id = match site {
            Value::Object { properties, .. } => properties.get(&k("blog_id")).map_or(0, Value::to_int),
            other => other.to_int(),
        };
        if let Some(site) = super::site::get_site(ctx, id) {
            results.push(site.to_array());
        }
    }
    results
}

/// `is_user_option_local( $key, $user_id, $blog_id )`, deprecated: whether
/// the current user has the site-prefixed user option.
pub fn is_user_option_local(ctx: &mut Ctx, key: &str, blog_id: i64) -> bool {
    deprecated(ctx, "is_user_option_local", "4.9.0", "");
    let blog_id = if blog_id == 0 { super::current_blog_id(ctx) } else { blog_id };
    let local_key = format!("{}{key}", ctx.database.blog_prefix(blog_id));
    let user = ctx.current_user as i64;
    user > 0
        && oxipress_query::cache::get_meta_single(
            ctx,
            oxipress_query::cache::MetaGroup::User,
            user,
            local_key.as_bytes(),
        )
        .ok()
        .flatten()
        .is_some()
}

/// `insert_blog( $domain, $path, $site_id )`, deprecated for
/// `wp_insert_site()`.
pub fn insert_blog(ctx: &mut Ctx, domain: &str, path: &str, site_id: i64) -> Option<i64> {
    deprecated(ctx, "insert_blog", "5.1.0", "wp_insert_site()");
    let mut data = PhpArray::new();
    data.insert(k("domain"), s(domain));
    data.insert(k("path"), s(path));
    data.insert(k("site_id"), Value::Int(site_id));
    let site_id = super::site::wp_insert_site(ctx, &data).ok()?;
    let _ = oxipress_query::ms_site::clean_blog_cache(ctx, site_id);
    Some(site_id)
}

/// `install_blog( $blog_id, $blog_title )`, deprecated: creates and fills
/// the tables of the site switched to, without default content.
pub fn install_blog(ctx: &mut Ctx, blog_id: i64, blog_title: &str) -> Result<(), String> {
    deprecated(ctx, "install_blog", "5.1.0", "");
    let posts = format!("{}posts", ctx.table_prefix());
    if ctx.query_rows(&format!("DESCRIBE {posts}")).is_ok_and(|rows| !rows.is_empty()) {
        return Err("<h1>Already Installed</h1><p>You appear to have already installed WordPress. To reinstall please clear your old database tables first.</p></body></html>".into());
    }
    let url = super::blogs::get_blogaddress_by_id(ctx, blog_id);
    // Set everything up.
    ctx.database
        .create_blog_tables(&mut ctx.connection, blog_id)
        .map_err(|e| e.to_string())?;
    let untrailed = url.trim_end_matches(['/', '\\']).to_string();
    let (mut siteurl, mut home) = (untrailed.clone(), untrailed);
    if !super::load::is_subdomain_install(ctx) {
        let network_siteurl = lossy(&site_option(ctx, "siteurl", Value::Bool(false)));
        if network_siteurl.starts_with("https:") {
            siteurl = https(&siteurl);
        }
        let mut network = super::current_network(ctx);
        let main = network.get_main_site_id(ctx).unwrap_or(1);
        let main_home = lossy(&super::blogs::get_blog_option(ctx, main, "home", Value::Bool(false)));
        if main_home.starts_with("https:") {
            home = https(&home);
        }
    }
    let upload_path = if site_option(ctx, "ms_files_rewriting", Value::Bool(false)).to_bool() {
        let dir = ctx
            .wp_constants
            .get("UPLOADBLOGSDIR")
            .map(|c| lossy(&c.to_php_value()))
            .unwrap_or_else(|| "wp-content/blogs.dir".into());
        s(&format!("{dir}/{blog_id}/files"))
    } else {
        let mut network = super::current_network(ctx);
        let main = network.get_main_site_id(ctx).unwrap_or(1);
        super::blogs::get_blog_option(ctx, main, "upload_path", Value::Bool(false))
    };
    let mut options = PhpArray::new();
    options.insert(k("siteurl"), s(&siteurl));
    options.insert(k("home"), s(&home));
    options.insert(k("upload_path"), upload_path);
    options.insert(k("blogname"), oxipress_formatting::deep::wp_unslash(s(blog_title)));
    options.insert(k("admin_email"), s(""));
    oxipress_admin::install::populate_options(
        ctx,
        &oxipress_admin::install::Defaults {
            url: &siteurl,
            theme: "twentytwentyfive",
        },
        &options,
    )
    .map_err(|e| e.to_string())?;
    oxipress_auth::roles::populate(ctx).map_err(|e| e.to_string())?;
    // populate_roles() clears previous role definitions so we start over.
    ctx.roles = Default::default();
    // Remove all permissions.
    let table_prefix = ctx.table_prefix();
    let base = ctx.base_prefix();
    ctx.query_execute(&format!(
        "DELETE FROM `{base}usermeta` WHERE meta_key IN ({}, {})",
        sql_quote(&format!("{table_prefix}user_level")),
        sql_quote(&format!("{table_prefix}capabilities"))
    ))
    .map_err(|e| e.to_string())?;
    ctx.cache.flush_group(b"user_meta");
    Ok(())
}

fn https(url: &str) -> String {
    match url.split_once("://") {
        Some((_, rest)) => format!("https://{rest}"),
        None => url.to_string(),
    }
}

/// `install_blog_defaults( $blog_id, $user_id )`, deprecated: the default
/// content of the site switched to.
pub fn install_blog_defaults(ctx: &mut Ctx, _blog_id: i64, user_id: i64) -> Result<(), String> {
    deprecated(ctx, "install_blog_defaults", "MU", "");
    let title = lossy(&super::option(ctx, "blogname"));
    let siteurl = lossy(&super::option(ctx, "siteurl"));
    crate::admin::multisite_ops::wp_install_defaults(ctx, user_id.max(0) as u64, &title, &siteurl)
}

/// `update_user_status( $id, $pref, $value )`, deprecated for
/// `wp_update_user()`: sets a `users` column and fires `make_spam_user` /
/// `make_ham_user` for `spam`.
pub fn update_user_status(ctx: &mut Ctx, id: i64, pref: &str, value: Value) -> Value {
    deprecated(ctx, "update_user_status", "5.3.0", "wp_update_user()");
    let pref = lossy(&oxipress_formatting::strings::sanitize_key(ctx, pref.as_bytes()));
    let base = ctx.base_prefix();
    let _ = ctx.query_execute(&format!(
        "UPDATE `{base}users` SET `{pref}` = {} WHERE ID = {id}",
        sql_quote(&lossy(&value))
    ));
    oxipress_query::cache::clean_user_cache(ctx, &[id]);
    if pref == "spam" {
        let action = if value.to_int() == 1 { "make_spam_user" } else { "make_ham_user" };
        do_action(ctx, action, &[Value::Int(id)]);
    }
    value
}

/// `global_terms( $term_id )`, deprecated: returns the term ID.
pub fn global_terms(ctx: &mut Ctx, term_id: i64) -> i64 {
    deprecated(ctx, "global_terms", "6.1.0", "");
    term_id
}

#[cfg(test)]
mod tests {
    use super::{add_updated_param, blogaddress_by_domain};

    #[test]
    fn updated_param_is_added_once() {
        assert_eq!(add_updated_param("sites.php"), "sites.php?updated=true");
        assert_eq!(add_updated_param("sites.php?a=1"), "sites.php?a=1&updated=true");
        assert_eq!(add_updated_param("s.php?updated=true"), "s.php?updated=true");
    }

    #[test]
    fn blog_addresses_follow_the_install_type() {
        assert_eq!(blogaddress_by_domain(true, "x", "a.example.com", "/"), "http://a.example.com/");
        assert_eq!(blogaddress_by_domain(false, "example.com", "example.com", "/"), "http://example.com/");
        assert_eq!(
            blogaddress_by_domain(false, "example.com", "blog.example.com", "/"),
            "http://example.com/blog/"
        );
        assert_eq!(blogaddress_by_domain(false, "x", "localhost", "/"), "http://ocalhost//");
    }
}

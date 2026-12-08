//! `wp-includes/ms-load.php`: what `ms-settings.php` and `wp-settings.php`
//! run while loading a multisite request.

use super::{Ctx, current_network, deprecated, lossy, s, site_option, site_prop};
use oxipress_hooks::apply_filters;
use oxipress_php::{Key, PhpArray, Value};
use oxipress_query::wp_network::WpNetwork;

/// `is_subdomain_install()`: `SUBDOMAIN_INSTALL`, else the legacy
/// `VHOST === 'yes'`, else the install the runtime was configured with.
pub fn is_subdomain_install(ctx: &Ctx) -> bool {
    if let Some(constant) = ctx.wp_constants.get("SUBDOMAIN_INSTALL") {
        return constant.to_bool();
    }
    match ctx.wp_constants.get("VHOST") {
        Some(vhost) => lossy(&vhost.to_php_value()) == "yes",
        None => ctx.subdomain_install,
    }
}

/// `wp_get_active_network_plugins()`: the network-activated plugins, sorted,
/// that validate as files, end in `.php` and exist under `WP_PLUGIN_DIR`.
/// The runtime loads compiled plugins by their plugin file, so the files are
/// returned relative to `WP_PLUGIN_DIR`.
pub fn wp_get_active_network_plugins(ctx: &mut Ctx) -> Vec<String> {
    let active = site_option(ctx, "active_sitewide_plugins", Value::Array(PhpArray::new()));
    let Value::Array(active) = active else {
        return Vec::new();
    };
    let mut plugins: Vec<String> = active
        .iter()
        .map(|(key, _)| match key {
            Key::Int(i) => i.to_string(),
            Key::String(bytes) => String::from_utf8_lossy(bytes).into_owned(),
        })
        .collect();
    plugins.sort();
    let plugin_dir = crate::login::INSTALL_ROOT
        .get()
        .map(|root| root.join("wp-content").join("plugins"));
    plugins.retain(|plugin| {
        oxipress_php::functions_php::validate_file(plugin.as_bytes(), &[]) == 0
            && plugin.ends_with(".php")
            && plugin_dir
                .as_ref()
                .is_some_and(|dir| dir.join(plugin).exists())
    });
    plugins
}

/// `ms_site_check()`: a deleted, inactive, archived or spam site answers with
/// `wp_die()` unless `ms_site_check` returns non-null or the user is a super
/// admin. None lets the request go on.
///
/// The `blog-deleted.php` / `blog-inactive.php` / `blog-suspended.php`
/// drop-ins are PHP files the runtime cannot run, so the `wp_die()` messages
/// always answer.
pub fn ms_site_check(ctx: &mut Ctx) -> Result<Option<oxipress_feeds::Response>, String> {
    let check = apply_filters(ctx, "ms_site_check", Value::Null, &[]);
    if !matches!(check, Value::Null) {
        return Ok(None);
    }
    // Allow super admins to see blocked sites.
    let user = ctx.current_user as i64;
    if user > 0 && oxipress_auth::capabilities::is_super_admin(ctx, user).unwrap_or(false) {
        return Ok(None);
    }
    let blog_id = super::current_blog_id(ctx);
    let Some(blog) = super::site::get_site(ctx, blog_id) else {
        return Ok(None);
    };
    let deleted = site_prop(&blog, "deleted");
    let die = |ctx: &mut Ctx, message: &str, status: i64| {
        let body = format!("<div class=\"wp-die-message\">{message}</div>");
        crate::login::die_page(ctx, b"WordPress &rsaquo; Error", body.as_bytes(), status, Vec::new())
            .map(Some)
    };
    if deleted == "1" {
        return die(ctx, "This site is no longer available.", 410);
    }
    if deleted == "2" {
        let domain = current_network(ctx).domain;
        let admin_email = lossy(&site_option(ctx, "admin_email", s(&format!("support@{domain}"))))
            .replace('@', " AT ");
        return die(
            ctx,
            &format!(
                "This site has not been activated yet. If you are having problems activating your site, please contact <a href=\"mailto:{admin_email}\">{admin_email}</a>."
            ),
            500,
        );
    }
    if site_prop(&blog, "archived") == "1" || site_prop(&blog, "spam") == "1" {
        return die(ctx, "This site has been archived or suspended.", 410);
    }
    Ok(None)
}

/// `get_network_by_path( $domain, $path, $segments )` =
/// `WP_Network::get_by_path()`.
pub fn get_network_by_path(
    ctx: &mut Ctx,
    domain: &str,
    path: &str,
    segments: Option<i64>,
) -> Result<Value, String> {
    WpNetwork::get_by_path(ctx, domain, path, segments).map_err(|e| e.to_string())
}

/// `ms_not_installed( $domain, $path )`: the `wp_die()` page for a network or
/// site missing from the database. Outside the admin it is `dead_db()`.
pub fn ms_not_installed(
    ctx: &mut Ctx,
    domain: &str,
    path: &str,
    is_admin: bool,
) -> Result<oxipress_feeds::Response, String> {
    if !is_admin {
        let (message, title) = oxipress_hooks::core_runtime_compat::dead_db(false, false, "");
        let title = if title.is_empty() { "WordPress &rsaquo; Error".into() } else { title };
        return crate::login::die_page(ctx, title.as_bytes(), message.as_bytes(), 500, Vec::new());
    }
    let title = "Error establishing a database connection";
    let mut msg = format!("<h1>{title}</h1>");
    msg.push_str("<p>If your site does not display, please contact the owner of this network.");
    msg.push_str(" If you are the owner of this network please check that your host&#8217;s database server is running properly and all tables are error free.</p>");
    let base = oxipress_query::QueryContext::base_prefix(ctx);
    let site_table = format!("{base}site");
    let found = oxipress_query::QueryContext::query_column(
        ctx,
        &format!("SHOW TABLES LIKE {}", super::sql_quote(&site_table.replace('_', "\\_"))),
    )
    .unwrap_or_default();
    if found.first().is_none_or(|v| v.is_empty()) {
        msg.push_str(&format!(
            "<p><strong>Database tables are missing.</strong> This means that your host&#8217;s database server is not running, WordPress was not installed properly, or someone deleted <code>{site_table}</code>. You really should look at your database now.</p>"
        ));
    } else {
        let db_name = ctx
            .wp_constants
            .get("DB_NAME")
            .map(|c| lossy(&c.to_php_value()))
            .unwrap_or_default();
        msg.push_str(&format!(
            "<p><strong>Could not find site <code>{}</code>.</strong> Searched for table <code>{base}blogs</code> in database <code>{db_name}</code>. Is that right?</p>",
            format!("{domain}{path}").trim_end_matches('/')
        ));
    }
    msg.push_str("<p><strong>What do I do now?</strong> Read the <a href=\"https://developer.wordpress.org/advanced-administration/debug/debug-network/\" target=\"_blank\">Debugging a WordPress Network</a> article. Some of the suggestions there may help you figure out what went wrong.");
    msg.push_str(" If you are still stuck with this message, then check that your database contains the following tables:</p><ul>");
    for table in ["users", "usermeta", "blogs", "blogmeta", "signups", "site", "sitemeta", "registration_log"] {
        msg.push_str(&format!("<li>{base}{table}</li>"));
    }
    msg.push_str("</ul>");
    crate::login::die_page(ctx, title.as_bytes(), msg.as_bytes(), 500, Vec::new())
}

/// `get_current_site_name( $current_site )`, deprecated for
/// `get_current_site()`: returns the network unchanged.
pub fn get_current_site_name(ctx: &mut Ctx, current_site: WpNetwork) -> WpNetwork {
    deprecated(ctx, "get_current_site_name", "3.9.0", "get_current_site()");
    current_site
}

/// `wpmu_current_site()`, deprecated: the current network.
pub fn wpmu_current_site(ctx: &mut Ctx) -> WpNetwork {
    deprecated(ctx, "wpmu_current_site", "3.9.0", "");
    super::functions::get_current_site(ctx)
}

/// `wp_get_network( $network )`, deprecated for `get_network()`.
pub fn wp_get_network(ctx: &mut Ctx, network: i64) -> Option<WpNetwork> {
    deprecated(ctx, "wp_get_network", "4.7.0", "get_network()");
    WpNetwork::get_instance(ctx, network).ok().flatten()
}


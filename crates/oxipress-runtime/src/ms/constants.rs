//! `wp-includes/ms-default-constants.php`: the constants a multisite request
//! defines when `wp-config.php` did not, kept in the request's constants.

use super::{Ctx, current_network, define, lossy, ms_state, option, site_option};
use crate::config::Constant;
use oxipress_php::Value;

/// `ms_upload_constants()`: with `ms_files_rewriting` (which defaults to
/// true), the legacy `blogs.dir` upload constants.
pub fn ms_upload_constants(ctx: &mut Ctx) {
    // This filter is attached in ms-default-filters.php but that file is not included during SHORTINIT.
    ctx.hooks.add(
        "default_site_option_ms_files_rewriting",
        "__return_true",
        10,
        oxipress_hooks::Callback {
            accepted_args: 1,
            function: std::sync::Arc::new(|_, _| Value::Bool(true)),
        },
    );
    if !site_option(ctx, "ms_files_rewriting", Value::Bool(false)).to_bool() {
        return;
    }
    // Base uploads dir relative to ABSPATH.
    define(ctx, "UPLOADBLOGSDIR", Constant::String("wp-content/blogs.dir".into()));
    // Note, the main site in a post-MU network uses wp-content/uploads.
    // This is handled in wp_upload_dir() by ignoring UPLOADS for this case.
    if !ctx.wp_constants.contains_key("UPLOADS") {
        let site_id = super::current_blog_id(ctx);
        let base = ctx
            .wp_constants
            .get("UPLOADBLOGSDIR")
            .map(|c| lossy(&c.to_php_value()))
            .unwrap_or_default();
        define(ctx, "UPLOADS", Constant::String(format!("{base}/{site_id}/files/")));
        // Uploads dir relative to ABSPATH.
        if base == "wp-content/blogs.dir" {
            let content_dir = crate::login::INSTALL_ROOT
                .get()
                .map(|root| root.join("wp-content").display().to_string())
                .unwrap_or_else(|| "wp-content".into());
            define(
                ctx,
                "BLOGUPLOADDIR",
                Constant::String(format!("{content_dir}/blogs.dir/{site_id}/files/")),
            );
        }
    }
}

/// `ms_cookie_constants()`: the cookie paths and, on subdomain installs, the
/// cookie domain of the current network.
pub fn ms_cookie_constants(ctx: &mut Ctx) {
    let current_network = current_network(ctx);
    define(ctx, "COOKIEPATH", Constant::String(current_network.path.clone()));
    define(ctx, "SITECOOKIEPATH", Constant::String(current_network.path.clone()));
    let subdomain = super::load::is_subdomain_install(ctx);
    if !ctx.wp_constants.contains_key("ADMIN_COOKIE_PATH") {
        let siteurl = lossy(&option(ctx, "siteurl"));
        // parse_url( get_option( 'siteurl' ), PHP_URL_PATH ).
        let site_path = match oxipress_formatting::url_parse::wp_parse_url(siteurl.as_bytes(), 5) {
            Value::String(path) => Some(String::from_utf8_lossy(&path).into_owned()),
            _ => None,
        };
        let sitecookiepath = ctx
            .wp_constants
            .get("SITECOOKIEPATH")
            .map(|c| lossy(&c.to_php_value()))
            .unwrap_or_default();
        let admin = if !subdomain || site_path.is_some_and(|p| !p.trim_matches('/').is_empty()) {
            sitecookiepath
        } else {
            format!("{sitecookiepath}wp-admin")
        };
        define(ctx, "ADMIN_COOKIE_PATH", Constant::String(admin));
    }
    if subdomain {
        let domain = if current_network.cookie_domain.is_empty() {
            current_network.domain
        } else {
            current_network.cookie_domain
        };
        define(ctx, "COOKIE_DOMAIN", Constant::String(format!(".{domain}")));
    }
}

/// `ms_file_constants()`: `WPMU_SENDFILE` and `WPMU_ACCEL_REDIRECT` off.
pub fn ms_file_constants(ctx: &mut Ctx) {
    define(ctx, "WPMU_SENDFILE", Constant::Bool(false));
    define(ctx, "WPMU_ACCEL_REDIRECT", Constant::Bool(false));
}

/// `ms_subdomain_constants()`: keeps `SUBDOMAIN_INSTALL` and the legacy
/// `VHOST` in step, and reports a defined `VHOST` as deprecated.
pub fn ms_subdomain_constants(ctx: &mut Ctx) {
    let state = ms_state(ctx);
    if state.subdomain_error == Some(false) {
        return;
    }
    if state.subdomain_error == Some(true) {
        let warn = state.subdomain_error_warn;
        let vhost_deprecated = "The constant <code>VHOST</code> <strong>is deprecated</strong>. Use the boolean constant <code>SUBDOMAIN_INSTALL</code> in <code>wp-config.php</code> to enable a subdomain configuration. Use <code>is_subdomain_install()</code> to check whether a subdomain configuration is enabled.";
        let debug = super::wp_debug(ctx);
        if warn {
            let message = format!(
                "<strong>Conflicting values for the constants <code>VHOST</code> and <code>SUBDOMAIN_INSTALL</code>.</strong> The value of <code>SUBDOMAIN_INSTALL</code> will be assumed to be your subdomain configuration setting. {vhost_deprecated}"
            );
            // E_USER_WARNING
            let _ = oxipress_hooks::wp_trigger_error(
                ctx,
                b"ms_subdomain_constants",
                message.as_bytes(),
                512,
                debug,
                |_, text| text.to_vec(),
            );
        } else {
            oxipress_hooks::deprecated_argument(ctx, b"define()", b"3.0.0", vhost_deprecated.as_bytes(), debug);
        }
        return;
    }
    let subdomain = ctx.wp_constants.get("SUBDOMAIN_INSTALL").cloned();
    let vhost = ctx
        .wp_constants
        .get("VHOST")
        .map(|c| lossy(&c.to_php_value()));
    match (subdomain, vhost) {
        (Some(subdomain), Some(vhost)) => {
            let state = ms_state(ctx);
            state.subdomain_error = Some(true);
            // `SUBDOMAIN_INSTALL !== ( 'yes' === VHOST )` is strict: only a
            // boolean constant can match.
            let matches = matches!(subdomain, Constant::Bool(b) if b == (vhost == "yes"));
            if !matches {
                state.subdomain_error_warn = true;
            }
        }
        (Some(subdomain), None) => {
            ms_state(ctx).subdomain_error = Some(false);
            let vhost = if subdomain.to_bool() { "yes" } else { "no" };
            define(ctx, "VHOST", Constant::String(vhost.into()));
        }
        (None, Some(vhost)) => {
            ms_state(ctx).subdomain_error = Some(true);
            define(ctx, "SUBDOMAIN_INSTALL", Constant::Bool(vhost == "yes"));
        }
        (None, None) => {
            ms_state(ctx).subdomain_error = Some(false);
            define(ctx, "SUBDOMAIN_INSTALL", Constant::Bool(false));
            define(ctx, "VHOST", Constant::String("no".into()));
        }
    }
}

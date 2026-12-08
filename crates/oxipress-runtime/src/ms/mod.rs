//! The multisite API: `wp-includes/ms-blogs.php`, `ms-site.php`,
//! `ms-functions.php`, `ms-load.php`, `ms-network.php`,
//! `ms-default-constants.php`, `ms-default-filters.php` and
//! `ms-deprecated.php`, against the runtime's `{base_prefix}blogs`,
//! `{base_prefix}site`, `{base_prefix}sitemeta`, `{base_prefix}blogmeta`,
//! `{base_prefix}signups` and `{base_prefix}registration_log` tables.
//!
//! Sites travel through hooks as `WP_Site` objects (`Value::Object`) whose
//! properties are the `wp_blogs` columns; `WP_Error`s as `WP_Error` objects
//! with `errors` / `error_data` properties.

pub mod blogs;
pub mod constants;
pub mod deprecated;
pub mod filters;
pub mod functions;
pub mod load;
pub mod site;

use crate::Ctx;
use oxipress_hooks::class_wp_error::WpErrorObj;
use oxipress_php::{Key, PhpArray, Value};
use oxipress_query::{wp_network::WpNetwork, wp_site::WpSite};

pub(crate) fn k(name: &str) -> Key {
    Key::from_bytes(name.as_bytes().to_vec())
}

pub(crate) fn s(text: &str) -> Value {
    Value::String(text.as_bytes().to_vec())
}

pub(crate) fn lossy(value: &Value) -> String {
    String::from_utf8_lossy(&value.to_string_bytes()).into_owned()
}

pub(crate) fn key_string(key: &Key) -> String {
    match key {
        Key::Int(i) => i.to_string(),
        Key::String(bytes) => String::from_utf8_lossy(bytes).into_owned(),
    }
}

pub(crate) fn sql_quote(text: &str) -> String {
    let escaped = String::from_utf8_lossy(&oxipress_db::esc_sql(text.as_bytes())).into_owned();
    format!("'{escaped}'")
}

/// `get_current_blog_id()`.
pub(crate) fn current_blog_id(ctx: &Ctx) -> i64 {
    ctx.blog_id
}

/// `get_current_network_id()`.
pub(crate) fn current_network_id(ctx: &Ctx) -> i64 {
    if ctx.is_multisite {
        ctx.network_id.max(1)
    } else {
        1
    }
}

/// `get_site_option( $option, $default_value )`.
pub(crate) fn site_option(ctx: &mut Ctx, name: &str, default: Value) -> Value {
    oxipress_options::site::get(ctx, name, default).unwrap_or(Value::Bool(false))
}

/// `get_site_option()` read as PHP string.
pub(crate) fn site_option_str(ctx: &mut Ctx, name: &str, default: &str) -> String {
    lossy(&site_option(ctx, name, s(default)))
}

/// `get_option( $option )`.
pub(crate) fn option(ctx: &mut Ctx, name: &str) -> Value {
    oxipress_options::get(ctx, name, None).unwrap_or(Value::Bool(false))
}

/// A site as the `WP_Site` object hooks receive.
pub(crate) fn site_value(site: &WpSite) -> Value {
    Value::Object {
        class: "WP_Site".into(),
        properties: site.props.clone(),
    }
}

/// The `WP_Site` a hook returned (object or array of its properties).
pub(crate) fn site_from_value(value: &Value) -> Option<WpSite> {
    match value {
        Value::Object { properties, .. } | Value::Array(properties) => {
            Some(WpSite::new(properties))
        }
        _ => None,
    }
}

/// `$site->$name` for a `wp_blogs` column, as PHP string.
pub(crate) fn site_prop(site: &WpSite, name: &str) -> String {
    let column = match name {
        "id" => "blog_id",
        "network_id" => "site_id",
        other => other,
    };
    site.props.get(&k(column)).map(lossy).unwrap_or_default()
}

/// `$site->id` / `$site->network_id` as integers.
pub(crate) fn site_int(site: &WpSite, name: &str) -> i64 {
    Value::String(site_prop(site, name).into_bytes()).to_int()
}

/// `get_network()` for the current network: `WP_Network::get_instance()` of
/// the network resolved by `ms-settings.php`, or the bootstrap values when its
/// row cannot be read, filtered through `get_network`.
pub(crate) fn current_network(ctx: &mut Ctx) -> WpNetwork {
    let id = current_network_id(ctx);
    let network = match WpNetwork::get_instance(ctx, id) {
        Ok(Some(network)) => network,
        _ => {
            let mut props = PhpArray::new();
            props.insert(k("id"), Value::Int(id));
            props.insert(k("domain"), s(&ctx.network_domain));
            props.insert(k("path"), s(&ctx.network_path));
            match WpNetwork::new(ctx, &props) {
                Ok(network) => network,
                Err(_) => WpNetwork::bare(id, &ctx.network_domain, &ctx.network_path),
            }
        }
    };
    let filtered = oxipress_hooks::apply_filters(
        ctx,
        "get_network",
        Value::Object {
            class: "WP_Network".into(),
            properties: network.to_summary(),
        },
        &[],
    );
    match filtered {
        Value::Object { properties, .. } | Value::Array(properties) => {
            let mut network = network;
            if let Some(v) = properties.get(&k("domain")) {
                network.domain = lossy(v);
            }
            if let Some(v) = properties.get(&k("path")) {
                network.path = lossy(v);
            }
            if let Some(v) = properties.get(&k("site_name")) {
                network.site_name = lossy(v);
            }
            if let Some(v) = properties.get(&k("cookie_domain")) {
                network.cookie_domain = lossy(v);
            }
            network
        }
        _ => network,
    }
}

/// A `WP_Error` as the object hooks receive.
pub(crate) fn error_value(errors: &WpErrorObj) -> Value {
    let mut list = PhpArray::new();
    let mut data = PhpArray::new();
    for code in errors.get_error_codes() {
        let mut messages = PhpArray::new();
        for (i, message) in errors.get_error_messages(&code).into_iter().enumerate() {
            messages.insert(Key::Int(i as i64), s(&message));
        }
        list.insert(k(&code), Value::Array(messages));
        if let Some(d) = errors.get_error_data(&code) {
            data.insert(k(&code), d);
        }
    }
    let mut props = PhpArray::new();
    props.insert(k("errors"), Value::Array(list));
    props.insert(k("error_data"), Value::Array(data));
    Value::Object {
        class: "WP_Error".into(),
        properties: props,
    }
}

/// The `WP_Error` a hook returned, when it returned one.
pub(crate) fn error_from_value(ctx: &mut Ctx, value: &Value) -> Option<WpErrorObj> {
    let Value::Object { class, properties } = value else {
        return None;
    };
    if class != "WP_Error" {
        return None;
    }
    let mut out = WpErrorObj::default();
    if let Some(Value::Array(list)) = properties.get(&k("errors")) {
        for (code, messages) in list.iter() {
            let code = key_string(code);
            if let Value::Array(messages) = messages {
                for (_, message) in messages.iter() {
                    out.add(ctx, &code, &lossy(message), Value::Null);
                }
            }
        }
    }
    if let Some(Value::Array(data)) = properties.get(&k("error_data")) {
        for (code, d) in data.iter() {
            out.add_data(d.clone(), &key_string(code));
        }
    }
    Some(out)
}

/// `new WP_Error( $code, $message )`.
pub(crate) fn wp_error(ctx: &mut Ctx, code: &str, message: &str) -> WpErrorObj {
    WpErrorObj::new(ctx, code, message, Value::Null)
}

/// `current_time( 'mysql', true )` (UTC) or `current_time( 'mysql' )`.
pub(crate) fn current_time_mysql(ctx: &mut Ctx, gmt: bool) -> String {
    use oxipress_options::transients::TransientContext;
    let now = ctx.unix_time().unwrap_or(0);
    let offset = if gmt {
        0
    } else {
        let value = option(ctx, "gmt_offset");
        (value.to_float() * 3600.0) as i64
    };
    chrono::DateTime::from_timestamp(now + offset, 0)
        .map(|t| t.format("%Y-%m-%d %H:%M:%S").to_string())
        .unwrap_or_else(|| "0000-00-00 00:00:00".into())
}

/// `time()` for the request.
pub(crate) fn now(ctx: &mut Ctx) -> i64 {
    use oxipress_options::transients::TransientContext;
    ctx.unix_time().unwrap_or(0)
}

/// `is_main_site( $site_id )` for the current network.
pub(crate) fn is_main_site(ctx: &mut Ctx, site_id: Option<i64>) -> bool {
    if !ctx.is_multisite {
        return true;
    }
    let site_id = site_id.unwrap_or_else(|| current_blog_id(ctx));
    let mut network = current_network(ctx);
    site_id == network.get_main_site_id(ctx).unwrap_or(1)
}

/// Per-request multisite state: PHP statics and the by-reference `WP_Error`
/// that validation actions fill.
#[derive(Debug, Default)]
pub(crate) struct MsState {
    /// `force_ssl_content()`'s static `$forced_content`.
    pub forced_content: bool,
    /// `ms_subdomain_constants()`'s statics `$subdomain_error` and
    /// `$subdomain_error_warn` (`None` = not yet computed).
    pub subdomain_error: Option<bool>,
    pub subdomain_error_warn: bool,
    /// `WP_Error`s handed by reference to `wp_validate_site_data` and
    /// `wp_validate_site_deletion` while those actions run.
    pub pending_errors: Vec<WpErrorObj>,
    /// The signup form id and nonce posted to wp-signup.php, which
    /// `signup_nonce_check()` reads from `$_POST`.
    pub signup_post: Option<functions::SignupPost>,
}

pub(crate) fn ms_state(ctx: &mut Ctx) -> &mut MsState {
    oxipress_theme::ThemeContext::theme_state(ctx)
        .features
        .get_mut::<MsState>()
}

/// `WP_DEBUG`, which decides whether the deprecation notices trigger errors.
pub(crate) fn wp_debug(ctx: &Ctx) -> bool {
    ctx.wp_constants
        .get("WP_DEBUG")
        .is_some_and(crate::config::Constant::to_bool)
}

/// `_deprecated_function( $function_name, $version, $replacement )`.
pub(crate) fn deprecated(ctx: &mut Ctx, function_name: &str, version: &str, replacement: &str) {
    let debug = wp_debug(ctx);
    oxipress_hooks::deprecated_function(
        ctx,
        function_name.as_bytes(),
        version.as_bytes(),
        replacement.as_bytes(),
        debug,
    );
}

/// `define( $name, $value )` unless the constant is already defined.
pub(crate) fn define(ctx: &mut Ctx, name: &str, value: crate::config::Constant) {
    if !ctx.wp_constants.contains_key(name) {
        std::sync::Arc::make_mut(&mut ctx.wp_constants).insert(name.to_string(), value);
    }
}

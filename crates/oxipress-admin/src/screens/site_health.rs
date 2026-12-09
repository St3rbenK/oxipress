//! wp-admin/site-health.php (Status tab) with WP_Site_Health's tests and its
//! `SiteHealth` script data (wp-admin/includes/class-wp-site-health.php).
//!
//! Every test returns WordPress's result shape (label, status, badge,
//! description, actions, test) with WordPress's strings. The tests that probe
//! the server report what is true for this Rust runtime: the database it is
//! connected to, the binary's own HTTP client (dotorg communication, loopback,
//! HTTPS detection and page cache make real requests, as PHP does), the
//! filesystem it runs on, and the facts of a compiled binary where PHP would
//! ask its interpreter (version, extensions, opcode cache, sessions, default
//! timezone, php.ini upload settings). Each such mapping is documented on the
//! method that makes it.
use super::Result;
use super::options::Request;
use super::page::{self, Admin, esc_url, lossy, nonce, option};
use super::routes::Screen;
use crate::Ctx;
use serde_json::{Map, Value as Json};
use oxipress_feeds::Response;
use oxipress_hooks::HookContext as _;
use oxipress_php::{Key, PhpArray, Value};
use oxipress_query::QueryContext as _;
use oxipress_theme::ThemeContext as _;

const HEADER: &str = include_str!("templates/site_health_header.html");
const STATUS: &str = include_str!("templates/site_health_status.html");

/// The version wp_get_wp_version() reports.
const WP_VERSION: &str = "7.1.5";

/// `MB_IN_BYTES`.
const MB_IN_BYTES: i64 = 1024 * 1024;

const DEFAULT_THEMES: [&str; 17] = [
    "classic",
    "default",
    "twentyten",
    "twentyeleven",
    "twentytwelve",
    "twentythirteen",
    "twentyfourteen",
    "twentyfifteen",
    "twentysixteen",
    "twentyseventeen",
    "twentynineteen",
    "twentytwenty",
    "twentytwentyone",
    "twentytwentytwo",
    "twentytwentythree",
    "twentytwentyfour",
    "twentytwentyfive",
];

/// One test result in WP_Site_Health's array shape.
fn result(
    test: &str,
    label: &str,
    status: &str,
    badge: &str,
    description: String,
    actions: Option<String>,
) -> Json {
    let mut m = Map::new();
    m.insert("label".into(), Json::String(label.into()));
    m.insert("status".into(), Json::String(status.into()));
    let mut b = Map::new();
    b.insert("label".into(), Json::String(badge.into()));
    b.insert("color".into(), Json::String("blue".into()));
    m.insert("badge".into(), Json::Object(b));
    m.insert("description".into(), Json::String(description));
    if let Some(actions) = actions {
        m.insert("actions".into(), Json::String(actions));
    }
    m.insert("test".into(), Json::String(test.into()));
    Json::Object(m)
}

fn set(r: &mut Json, key: &str, value: &str) {
    if let Json::Object(m) = r {
        m.insert(key.into(), Json::String(value.into()));
    }
}

fn set_badge(r: &mut Json, label: &str) {
    if let Json::Object(m) = r {
        m.insert(
            "badge".into(),
            serde_json::json!({"label": label, "color": "blue"}),
        );
    }
}

fn append(r: &mut Json, key: &str, value: &str) {
    if let Json::Object(m) = r
        && let Some(Json::String(s)) = m.get_mut(key)
    {
        s.push_str(value);
    }
}

fn status_of(r: &Json) -> &str {
    r.get("status").and_then(Json::as_str).unwrap_or_default()
}

fn admin_link(ctx: &mut Ctx, path: &str) -> Result<String> {
    let url = crate::login::admin_url(ctx, path, "admin")?;
    esc_url(ctx, &url)
}

/// The `<p><a target="_blank">…(opens in a new tab)…</a></p>` action link.
fn external(url: &str, text: &str) -> String {
    format!(
        "<p><a href=\"{url}\" target=\"_blank\">{text}<span class=\"screen-reader-text\"> (opens in a new tab)</span><span aria-hidden=\"true\" class=\"dashicons dashicons-external\"></span></a></p>"
    )
}

/// number_format_i18n( $number ) for en_US: rounded, thousands separated.
fn number_format(value: f64) -> String {
    let digits = (value.round() as i64).to_string();
    let (sign, digits) = match digits.strip_prefix('-') {
        Some(d) => ("-", d.to_string()),
        None => ("", digits),
    };
    let mut out = String::from(sign);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// WP_Site_Health::maybe_create_scheduled_event().
pub fn maybe_create_scheduled_event(ctx: &mut Ctx) -> Result<()> {
    if super::cron::next_scheduled(ctx, "wp_site_health_scheduled_check")?.is_none() {
        super::cron::schedule_event_at(ctx, 86_400, "weekly", "wp_site_health_scheduled_check")?;
    }
    Ok(())
}

/// wp_get_environment_type(): constant, env var, or default 'production'.
fn environment_type(ctx: &Ctx) -> String {
    if let Some(c) = constant(ctx, "WP_ENVIRONMENT_TYPE") {
        let s = constant_text(&c);
        if matches!(
            s.as_str(),
            "local" | "development" | "staging" | "production"
        ) {
            return s;
        }
    }
    if let Ok(s) = std::env::var("WP_ENVIRONMENT_TYPE")
        && matches!(
            s.as_str(),
            "local" | "development" | "staging" | "production"
        )
    {
        return s;
    }
    "production".into()
}

/// The `$_SERVER['PHP_AUTH_USER']` / `PHP_AUTH_PW` Basic credentials as the
/// `Authorization` header of a loopback request.
fn loopback_auth_header(ctx: &Ctx) -> Option<(String, String)> {
    basic_auth_credentials(ctx).map(|(user, password)| {
        (
            "Authorization".to_string(),
            format!(
                "Basic {}",
                base64_encode(format!("{user}:{password}").as_bytes())
            ),
        )
    })
}

/// base64_encode( $data ).
fn base64_encode(input: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (u32::from(b[0]) << 16) | (u32::from(b[1]) << 8) | u32::from(b[2]);
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[((n >> (18 - 6 * i)) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// esc_attr() for a plain value.
fn esc_attr_plain(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#039;")
}

/// `wp_unslash( $_COOKIE )` as the cookies of a loopback request.
fn loopback_cookies(ctx: &Ctx) -> Vec<oxipress_http_client::WpHttpCookie> {
    ctx.cookies
        .iter()
        .map(|(name, value)| oxipress_http_client::WpHttpCookie {
            name: lossy(name),
            value: lossy(value),
            expires: None,
            path: None,
            domain: None,
            port: None,
            host_only: true,
            secure: false,
            http_only: false,
        })
        .collect()
}

/// apply_filters( 'https_local_ssl_verify', false, $url ).
fn local_ssl_verify(ctx: &mut Ctx, url: &str) -> bool {
    oxipress_hooks::apply_filters(
        ctx,
        "https_local_ssl_verify",
        Value::Bool(false),
        &[Value::String(url.as_bytes().to_vec())],
    )
    .to_bool()
}

/// `_get_cron_array()` flattened as WP_Site_Health::get_cron_tasks() keeps it.
#[derive(Debug, Clone, PartialEq)]
pub struct CronTask {
    pub hook: String,
    pub time: i64,
    pub sig: String,
}

/// The status and message of can_perform_loopback() and
/// detect_plugin_theme_auto_update_issues().
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusMessage {
    pub status: &'static str,
    pub message: String,
}

/// get_page_cache_detail()'s array.
#[derive(Debug, Clone, PartialEq)]
pub struct PageCacheDetail {
    pub status: &'static str,
    pub advanced_cache_present: bool,
    pub headers: Vec<String>,
    pub response_time: f64,
}

/// check_for_page_caching()'s array.
#[derive(Debug, Clone, PartialEq)]
pub struct PageCaching {
    pub advanced_cache_present: bool,
    pub page_caching_response_headers: Vec<Vec<String>>,
    pub response_timing: Vec<f64>,
}

/// A WP_Error code and message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestError {
    pub code: String,
    pub message: String,
}

/// A get_page_cache_headers() callback over one header value.
pub type CacheHeaderCheck = Option<fn(&str, i64) -> bool>;

/// The `$cache_hit_callback` of get_page_cache_headers().
fn cache_hit(value: &str, _now: i64) -> bool {
    let lower = value.to_ascii_lowercase();
    lower
        .split([' ', ','])
        .any(|token| token == "hit")
}

/// `WP_Site_Health`: the state its tests share within one request.
#[derive(Debug, Clone)]
pub struct WpSiteHealth {
    mysql_server_version: Option<String>,
    mysql_required_version: &'static str,
    mysql_recommended_version: &'static str,
    mariadb_recommended_version: &'static str,
    is_mariadb: bool,
    is_acceptable_mysql_version: bool,
    is_recommended_mysql_version: bool,
    /// wp_get_schedules()'s names, as wp_schedule_test_init() stores them.
    pub schedules: Vec<String>,
    /// get_cron_tasks(): the events, or the `no_tasks` WP_Error message.
    pub crons: Option<std::result::Result<Vec<CronTask>, String>>,
    pub last_missed_cron: Option<String>,
    pub last_late_cron: Option<String>,
    timeout_missed_cron: i64,
    timeout_late_cron: i64,
}

impl WpSiteHealth {
    /// `WP_Site_Health::__construct()`: the cron thresholds (DISABLE_WP_CRON
    /// widens them). The scheduled event is created by the screen
    /// (maybe_create_scheduled_event()).
    pub fn new(ctx: &Ctx) -> Self {
        let (late, missed) = if ctx.disable_wp_cron {
            (-15 * 60, -3600)
        } else {
            (0, -5 * 60)
        };
        Self::with_cron_timeouts(late, missed)
    }

    fn with_cron_timeouts(timeout_late_cron: i64, timeout_missed_cron: i64) -> Self {
        Self {
            mysql_server_version: None,
            mysql_required_version: "5.5",
            mysql_recommended_version: "8.0",
            mariadb_recommended_version: "10.11",
            is_mariadb: false,
            is_acceptable_mysql_version: false,
            is_recommended_mysql_version: false,
            schedules: Vec::new(),
            crons: None,
            last_missed_cron: None,
            last_late_cron: None,
            timeout_missed_cron,
            timeout_late_cron,
        }
    }

    /// `WP_Site_Health::perform_test( $callback )`: the callback's result
    /// through the `site_status_test_result` filter.
    pub fn perform_test(
        &mut self,
        ctx: &mut Ctx,
        callback: impl FnOnce(&mut Self, &mut Ctx) -> Result<Json>,
    ) -> Result<Json> {
        let result = callback(self, ctx)?;
        if !ctx.hooks().has("site_status_test_result", None, None).to_bool() {
            return Ok(result);
        }
        let filtered = oxipress_hooks::apply_filters(
            ctx,
            "site_status_test_result",
            Value::from_json(result),
            &[],
        );
        php_to_json(&filtered)
    }

    /// `WP_Site_Health::prepare_sql_data()`: the server version of the
    /// database the runtime is connected to. MySQL and MariaDB are compared
    /// with WordPress's required and recommended versions; SQLite and
    /// PostgreSQL have no MySQL version to compare, so they pass both checks
    /// and get_test_sql_server() notes that a MySQL database is not used.
    fn prepare_sql_data(&mut self, ctx: &mut Ctx) {
        let version = single_column_or(ctx, "SELECT VERSION()", "");
        self.prepare_sql_data_from(&version, ctx.database.driver());
    }

    fn prepare_sql_data_from(&mut self, version: &str, driver: oxipress_db::DatabaseDriver) {
        if version.to_ascii_lowercase().contains("mariadb") {
            self.is_mariadb = true;
            self.mysql_recommended_version = self.mariadb_recommended_version;
        }
        let le = |a: &str, b: &str| {
            oxipress_php::functions_php::php_version_compare(a.as_bytes(), b.as_bytes())
                != std::cmp::Ordering::Greater
        };
        let mysql = driver == oxipress_db::DatabaseDriver::MySql;
        self.is_acceptable_mysql_version = !mysql || le(self.mysql_required_version, version);
        self.is_recommended_mysql_version =
            !mysql || le(self.mysql_recommended_version, version);
        self.mysql_server_version = Some(version.to_string());
    }

    /// `WP_Site_Health::get_test_wordpress_version()` over the stored
    /// `update_core` offers (get_core_updates()).
    pub fn get_test_wordpress_version(&mut self, ctx: &mut Ctx) -> Result<Json> {
        let mut r = result(
            "wordpress_version",
            "",
            "",
            "Performance",
            String::new(),
            Some(String::new()),
        );
        let updates = oxipress_admin::update::get_core_updates(ctx, &PhpArray::new())
            .map_err(|e| e.to_string())?;
        let Value::Array(updates) = updates else {
            set(&mut r, "status", "recommended");
            set(&mut r, "label", &format!("WordPress version {WP_VERSION}"));
            set(
                &mut r,
                "description",
                "<p>Unable to check if any new versions of WordPress are available.</p>",
            );
            let url = admin_link(ctx, "update-core.php?force-check=1")?;
            set(
                &mut r,
                "actions",
                &format!("<a href=\"{url}\">Check for updates manually</a>"),
            );
            return Ok(r);
        };
        for (_, update) in updates.iter() {
            let prop = |name: &str| match update {
                Value::Object { properties, .. } | Value::Array(properties) => properties
                    .get(&Key::from_bytes(name.as_bytes().to_vec()))
                    .map(|v| lossy(&v.to_string_bytes()))
                    .unwrap_or_default(),
                _ => String::new(),
            };
            if prop("response") == "upgrade" {
                let version = prop("version");
                let major = |v: &str| {
                    let mut parts = v.split('.');
                    format!(
                        "{}.{}",
                        parts.next().unwrap_or_default(),
                        parts.next().unwrap_or_default()
                    )
                };
                set(
                    &mut r,
                    "label",
                    &format!("WordPress update available ({version})"),
                );
                let url = admin_link(ctx, "update-core.php")?;
                set(
                    &mut r,
                    "actions",
                    &format!("<a href=\"{url}\">Install the latest version of WordPress</a>"),
                );
                if major(WP_VERSION) != major(&version) {
                    set(&mut r, "status", "recommended");
                    set(
                        &mut r,
                        "description",
                        "<p>A new version of WordPress is available.</p>",
                    );
                } else {
                    set(&mut r, "status", "critical");
                    set_badge(&mut r, "Security");
                    set(
                        &mut r,
                        "description",
                        "<p>A new minor update is available for your site. Because minor updates often address security, it&#8217;s important to install them.</p>",
                    );
                }
            } else {
                set(&mut r, "status", "good");
                set(
                    &mut r,
                    "label",
                    &format!("Your version of WordPress ({WP_VERSION}) is up to date"),
                );
                set(
                    &mut r,
                    "description",
                    "<p>You are currently running the latest version of WordPress available, keep it up!</p>",
                );
            }
        }
        Ok(r)
    }

    /// `WP_Site_Health::get_test_plugin_version()`: get_plugins() is the
    /// plugins compiled into the binary; get_plugin_updates() reads the
    /// stored `update_plugins` offers. A plugin listed as active but not
    /// compiled in is not running, which the result also reports.
    pub fn get_test_plugin_version(&mut self, ctx: &mut Ctx) -> Result<Json> {
        let manage = admin_link(ctx, "plugins.php")?;
        let mut r = result(
            "plugin_version",
            "Your plugins are all up to date",
            "good",
            "Security",
            "<p>Plugins extend your site&#8217;s functionality with things like contact forms, ecommerce and much more. That means they have deep access to your site, so it&#8217;s vital to keep them up to date.</p>".into(),
            Some(format!("<p><a href=\"{manage}\">Manage your plugins</a></p>")),
        );
        let installed = ctx.installed_plugins();
        let active_list: Vec<String> = match option(ctx, "active_plugins")? {
            Value::Array(a) => a
                .iter()
                .filter_map(|(_, v)| match v {
                    Value::String(b) if !b.is_empty() => Some(lossy(b)),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        };
        let mut all = PhpArray::new();
        for plugin in &installed {
            all.insert(
                Key::from_bytes(plugin.file.as_bytes().to_vec()),
                Value::Array(PhpArray::new()),
            );
        }
        let updates =
            oxipress_admin::update::get_plugin_updates(ctx, &all).map_err(|e| e.to_string())?;
        let plugins_total = installed.len();
        let plugins_active = installed
            .iter()
            .filter(|p| active_list.iter().any(|a| *a == p.file))
            .count();
        let plugins_need_update = updates.len();
        if plugins_need_update > 0 {
            set(&mut r, "status", "critical");
            set(&mut r, "label", "You have plugins waiting to be updated");
            let text = if plugins_need_update == 1 {
                "Your site has 1 plugin waiting to be updated.".to_string()
            } else {
                format!("Your site has {plugins_need_update} plugins waiting to be updated.")
            };
            append(&mut r, "description", &format!("<p>{text}</p>"));
            let url = admin_link(ctx, "plugins.php?plugin_status=upgrade")?;
            append(
                &mut r,
                "actions",
                &format!("<p><a href=\"{url}\">Update your plugins</a></p>"),
            );
        } else {
            let text = match plugins_active {
                0 => "Your site does not have any active plugins.".to_string(),
                1 => "Your site has 1 active plugin, and it is up to date.".to_string(),
                n => format!("Your site has {n} active plugins, and they are all up to date."),
            };
            append(&mut r, "description", &format!("<p>{text}</p>"));
        }
        if plugins_total > plugins_active && !ctx.is_multisite {
            let unused = plugins_total - plugins_active;
            set(&mut r, "status", "recommended");
            set(&mut r, "label", "You should remove inactive plugins");
            let count = if unused == 1 {
                "Your site has 1 inactive plugin.".to_string()
            } else {
                format!("Your site has {unused} inactive plugins.")
            };
            append(
                &mut r,
                "description",
                &format!("<p>{count} Inactive plugins are tempting targets for attackers. If you are not going to use a plugin, you should consider removing it.</p>"),
            );
            let url = admin_link(ctx, "plugins.php?plugin_status=inactive")?;
            append(
                &mut r,
                "actions",
                &format!("<p><a href=\"{url}\">Manage inactive plugins</a></p>"),
            );
        }
        let uncompiled: Vec<&String> = active_list
            .iter()
            .filter(|a| !installed.iter().any(|p| p.file == **a))
            .collect();
        if !uncompiled.is_empty() {
            let mut names = Vec::with_capacity(uncompiled.len());
            for f in uncompiled {
                names.push(format!(
                    "<code>{}</code>",
                    page::esc_html(ctx, f.as_bytes())?
                ));
            }
            if status_of(&r) == "good" {
                set(&mut r, "status", "recommended");
            }
            append(
                &mut r,
                "description",
                &format!(
                    "<p>The following plugins are active in the database but are not compiled into this binary, so they are not running: {}.</p>",
                    names.join(", ")
                ),
            );
        }
        Ok(r)
    }

    /// `WP_Site_Health::get_test_theme_version()` over the themes the
    /// runtime has (wp_get_themes()) and the stored `update_themes` offers.
    pub fn get_test_theme_version(&mut self, ctx: &mut Ctx) -> Result<Json> {
        let manage = admin_link(ctx, "themes.php")?;
        let mut r = result(
            "theme_version",
            "Your themes are all up to date",
            "good",
            "Security",
            "<p>Themes add your site&#8217;s look and feel. It&#8217;s important to keep them up to date, to stay consistent with your brand and keep your site secure.</p>".into(),
            Some(format!("<p><a href=\"{manage}\">Manage your themes</a></p>")),
        );
        let theme_updates =
            oxipress_admin::update::get_theme_updates(ctx).map_err(|e| e.to_string())?;
        let themes = super::themes::installed(ctx)?;
        let name = |slug: &str| {
            themes
                .iter()
                .find(|t| t.stylesheet == slug)
                .map(|t| super::themes::file_header(t, "Name"))
        };
        let stylesheet = lossy(&page::option_bytes(ctx, "stylesheet")?);
        let template = lossy(&page::option_bytes(ctx, "template")?);
        let active_name = name(&stylesheet).unwrap_or_else(|| stylesheet.clone());
        let child = stylesheet != template;
        // WP_DEFAULT_THEME, else WP_Theme::get_core_default_theme().
        let default = if name("twentytwentyfive").is_some() {
            Some("twentytwentyfive")
        } else {
            DEFAULT_THEMES
                .iter()
                .rev()
                .copied()
                .find(|s| name(s).is_some())
        };
        let using_default = default.is_some_and(|d| stylesheet == d || (child && template == d));
        let themes_total = themes.len();
        let themes_need_updates = themes
            .iter()
            .filter(|t| {
                theme_updates
                    .get(&Key::from_bytes(t.stylesheet.as_bytes().to_vec()))
                    .is_some()
            })
            .count();
        let mut allowed = 1;
        if child {
            allowed += 1;
        }
        if default.is_some() && !using_default {
            allowed += 1;
        }
        let has_unused = themes_total > allowed;
        let inactive = themes_total.saturating_sub(allowed);
        if themes_need_updates > 0 {
            set(&mut r, "status", "critical");
            set(&mut r, "label", "You have themes waiting to be updated");
            let text = if themes_need_updates == 1 {
                "Your site has 1 theme waiting to be updated.".to_string()
            } else {
                format!("Your site has {themes_need_updates} themes waiting to be updated.")
            };
            append(&mut r, "description", &format!("<p>{text}</p>"));
        } else {
            let text = match themes_total {
                1 => "Your site has 1 installed theme, and it is up to date.".to_string(),
                0 => "Your site does not have any installed themes.".to_string(),
                n => format!("Your site has {n} installed themes, and they are all up to date."),
            };
            append(&mut r, "description", &format!("<p>{text}</p>"));
        }
        if has_unused && !ctx.is_multisite {
            set(&mut r, "status", "recommended");
            set(&mut r, "label", "You should remove inactive themes");
            let default_name = default
                .and_then(name)
                .unwrap_or_else(|| "twentytwentyfive".into());
            let count = if inactive == 1 {
                "Your site has 1 inactive theme.".to_string()
            } else {
                format!("Your site has {inactive} inactive themes.")
            };
            let themes_word = if inactive == 1 { "theme" } else { "themes" };
            let text = if child {
                let parent = name(&template).unwrap_or_default();
                if using_default {
                    format!(
                        "<p>{count} To enhance your site&#8217;s security, you should consider removing any themes you are not using. You should keep your active theme, {active_name}, and {parent}, its parent theme.</p>"
                    )
                } else {
                    format!(
                        "<p>{count} To enhance your site&#8217;s security, you should consider removing any themes you are not using. You should keep {default_name}, the default WordPress theme, {active_name}, your active theme, and {parent}, its parent theme.</p>"
                    )
                }
            } else if using_default {
                format!(
                    "<p>Your site has {inactive} inactive {themes_word}, other than {active_name}, your active theme. You should consider removing any unused themes to enhance your site&#8217;s security.</p>"
                )
            } else {
                format!(
                    "<p>Your site has {inactive} inactive {themes_word}, other than {default_name}, the default WordPress theme, and {active_name}, your active theme. You should consider removing any unused themes to enhance your site&#8217;s security.</p>"
                )
            };
            append(&mut r, "description", &text);
        }
        if default.is_none() {
            set(&mut r, "status", "recommended");
            set(&mut r, "label", "Have a default theme available");
            append(
                &mut r,
                "description",
                "<p>Your site does not have any default theme. Default themes are used by WordPress automatically if anything is wrong with your chosen theme.</p>",
            );
        }
        Ok(r)
    }

    /// `WP_Site_Health::get_test_php_version()`. There is no PHP interpreter:
    /// the site runs as a compiled Rust binary, which has no PHP release to
    /// fall out of support (wp_check_php_version() has nothing to look up),
    /// so the result is the test's good base result naming the runtime.
    pub fn get_test_php_version(&mut self, _ctx: &mut Ctx) -> Result<Json> {
        Ok(php_version_result(&runtime_php_version()))
    }

    /// `WP_Site_Health::test_php_extension_availability()`: whether the
    /// capability the PHP extension, function, constant or class provides is
    /// compiled into the runtime (see [`runtime_provides`]).
    pub fn test_php_extension_availability(
        &self,
        extension_name: Option<&str>,
        function_name: Option<&str>,
        constant_name: Option<&str>,
        class_name: Option<&str>,
    ) -> bool {
        if extension_name.is_none()
            && function_name.is_none()
            && constant_name.is_none()
            && class_name.is_none()
        {
            return false;
        }
        [extension_name, function_name, constant_name, class_name]
            .into_iter()
            .flatten()
            .all(runtime_provides)
    }

    /// `WP_Site_Health::get_test_php_extensions()`: WordPress's module list
    /// through `site_status_test_php_modules`, each checked with
    /// test_php_extension_availability().
    pub fn get_test_php_extensions(&mut self, ctx: &mut Ctx) -> Result<Json> {
        let mut r = result(
            "php_extensions",
            "Required and recommended modules are installed",
            "good",
            "Performance",
            "<p>PHP modules perform most of the tasks on the server that make your site run. Any changes to these must be made by your server administrator.</p><p>The WordPress Hosting Team maintains a list of those modules, both recommended and required, in <a href=\"https://make.wordpress.org/hosting/handbook/handbook/server-environment/#php-extensions\" target=\"_blank\">the team handbook<span class=\"screen-reader-text\"> (opens in a new tab)</span><span aria-hidden=\"true\" class=\"dashicons dashicons-external\"></span></a>.</p>".into(),
            Some(String::new()),
        );
        let modules =
            oxipress_admin::screen_health_hooks::site_status_test_php_modules_filter(ctx);
        let text = |m: &PhpArray, k: &str| match m.get(&Key::from_bytes(k.as_bytes().to_vec())) {
            Some(Value::String(s)) => Some(lossy(s)),
            _ => None,
        };
        let mut failures: Vec<(String, String)> = Vec::new();
        for (library, module) in modules.iter() {
            let library = match library {
                Key::String(s) => lossy(s),
                Key::Int(n) => n.to_string(),
            };
            let Value::Array(module) = module else {
                continue;
            };
            let mut required = module
                .get(&Key::from_bytes(b"required".to_vec()))
                .is_some_and(Value::to_bool);
            if let Some(fallback_for) = text(module, "fallback_for") {
                if failures.iter().any(|(l, _)| *l == fallback_for) {
                    required = true;
                } else {
                    continue;
                }
            }
            let available = self.test_php_extension_availability(
                text(module, "extension").as_deref(),
                text(module, "function").as_deref(),
                text(module, "constant").as_deref(),
                text(module, "class").as_deref(),
            );
            // php_bundled_version: the runtime is never older than it.
            if available || text(module, "php_bundled_version").is_some() {
                continue;
            }
            let (class, screen_reader, message) = if required {
                set(&mut r, "status", "critical");
                (
                    "error",
                    "Error",
                    format!("The required module, {library}, is not installed, or has been disabled."),
                )
            } else {
                (
                    "warning",
                    "Warning",
                    format!("The optional module, {library}, is not installed, or has been disabled."),
                )
            };
            if !required && status_of(&r) == "good" {
                set(&mut r, "status", "recommended");
            }
            failures.push((
                library,
                format!("<span class='dashicons {class}' aria-hidden='true'></span><span class='screen-reader-text'>{screen_reader}</span> {message}"),
            ));
        }
        if status_of(&r) != "good" {
            if status_of(&r) == "recommended" {
                set(&mut r, "label", "One or more recommended modules are missing");
            } else {
                set(&mut r, "label", "One or more required modules are missing");
            }
            let mut output = String::from("<ul>");
            for (_, failure) in &failures {
                output.push_str(&format!("<li>{failure}</li>"));
            }
            output.push_str("</ul>");
            append(&mut r, "description", &output);
        }
        Ok(r)
    }

    /// `WP_Site_Health::get_test_php_default_timezone()`: the runtime's
    /// default timezone is UTC (it reads the clock in UTC and applies the
    /// site's timezone setting itself), as WordPress sets it on loading.
    pub fn get_test_php_default_timezone(&mut self, _ctx: &mut Ctx) -> Result<Json> {
        Ok(php_default_timezone_result("UTC"))
    }

    /// `WP_Site_Health::get_test_php_sessions()`: the runtime never starts a
    /// PHP session, so session_status() is never PHP_SESSION_ACTIVE.
    pub fn get_test_php_sessions(&mut self, _ctx: &mut Ctx) -> Result<Json> {
        Ok(php_sessions_result(false))
    }

    /// `WP_Site_Health::get_test_sql_server()` for the connected database.
    pub fn get_test_sql_server(&mut self, ctx: &mut Ctx) -> Result<Json> {
        if self.mysql_server_version.is_none() {
            self.prepare_sql_data(ctx);
        }
        // wp-content/db.php: the runtime loads no drop-ins, but a SQLite or
        // PostgreSQL connection is what such a drop-in would mean.
        let db_dropin = ctx.database.driver() != oxipress_db::DatabaseDriver::MySql;
        Ok(self.sql_server_result(db_dropin))
    }

    fn sql_server_result(&self, db_dropin: bool) -> Json {
        let mut r = result(
            "sql_server",
            "SQL server is up to date",
            "good",
            "Performance",
            "<p>The SQL server is a required piece of software for the database WordPress uses to store all your site&#8217;s content and settings.</p>".into(),
            Some(external(
                "https://wordpress.org/about/requirements/",
                "Learn more about what WordPress requires to run.",
            )),
        );
        let product = if self.is_mariadb { "MariaDB" } else { "MySQL" };
        if !self.is_recommended_mysql_version {
            set(&mut r, "status", "recommended");
            set(&mut r, "label", "Outdated SQL server");
            append(
                &mut r,
                "description",
                &format!(
                    "<p>For optimal performance and security reasons, you should consider running {product} version {} or higher. Contact your web hosting company to correct this.</p>",
                    self.mysql_recommended_version
                ),
            );
        }
        if !self.is_acceptable_mysql_version {
            set(&mut r, "status", "critical");
            set(&mut r, "label", "Severely outdated SQL server");
            set_badge(&mut r, "Security");
            append(
                &mut r,
                "description",
                &format!(
                    "<p>WordPress requires {product} version {} or higher. Contact your web hosting company to correct this.</p>",
                    self.mysql_required_version
                ),
            );
        }
        if db_dropin {
            append(
                &mut r,
                "description",
                &format!("<p>You are using a <code>wp-content/db.php</code> drop-in which might mean that a {product} database is not being used.</p>"),
            );
        }
        r
    }

    /// `WP_Site_Health::get_test_dotorg_communication()`: a real GET of
    /// https://api.wordpress.org through the binary's HTTP client
    /// (WP_HTTP_BLOCK_EXTERNAL applies as it does in WordPress).
    pub fn get_test_dotorg_communication(&mut self, ctx: &mut Ctx) -> Result<Json> {
        let response = oxipress_http_client::wp_remote_get(
            ctx,
            "https://api.wordpress.org",
            oxipress_http_client::RequestArgs {
                timeout: Some(10.0),
                ..Default::default()
            },
        );
        let error = response.err().map(|e| e.message);
        let ip = if error.is_some() {
            gethostbyname("api.wordpress.org")
        } else {
            String::new()
        };
        Ok(dotorg_communication_result(error.as_deref(), &ip))
    }

    /// `WP_Site_Health::get_test_is_in_debug_mode()` over the configured
    /// WP_DEBUG, WP_DEBUG_LOG and WP_DEBUG_DISPLAY constants. A WP_DEBUG_LOG
    /// path inside the install root is the publicly reachable error log.
    pub fn get_test_is_in_debug_mode(&mut self, ctx: &mut Ctx) -> Result<Json> {
        let debug = constant_bool(ctx, "WP_DEBUG", false);
        let log = constant(ctx, "WP_DEBUG_LOG");
        let log_enabled = log.as_ref().is_some_and(crate::config::Constant::to_bool);
        // ini_get( 'error_log' ): WP_DEBUG_LOG's path, or wp-content/debug.log.
        let log_path = match &log {
            Some(crate::config::Constant::String(s))
                if !matches!(s.to_ascii_lowercase().as_str(), "" | "1" | "true") =>
            {
                std::path::PathBuf::from(s)
            }
            _ => super::content_dir(&root()).join("debug.log"),
        };
        let in_abspath = log_path.starts_with(root());
        let display = constant(ctx, "WP_DEBUG_DISPLAY").is_some_and(|c| c.to_bool());
        let dev = self.is_development_environment(ctx);
        Ok(is_in_debug_mode_result(
            debug,
            log_enabled,
            in_abspath,
            display,
            dev,
        ))
    }

    /// `WP_Site_Health::get_test_https_status()`. wp_is_https_supported()
    /// requests the HTTPS home URL through the binary's HTTP client, as
    /// wp_get_https_detection_errors() does.
    pub fn get_test_https_status(&mut self, ctx: &mut Ctx) -> Result<Json> {
        let default_update_url = oxipress_php::functions_php::wp_get_default_update_https_url();
        let mut r = result(
            "https_status",
            "Your website is using an active HTTPS connection",
            "good",
            "Security",
            "<p>An HTTPS connection is a more secure way of browsing the web. Many services now have HTTPS as a requirement. HTTPS allows you to take advantage of new features that can increase site speed, improve search rankings, and gain the trust of your visitors by helping to protect their online privacy.</p>".into(),
            Some(external(
                default_update_url,
                "Learn more about why you should use HTTPS",
            )),
        );
        let home = lossy(&crate::login::home_url(ctx, "")?);
        let siteurl = lossy(&page::option_bytes(ctx, "siteurl")?);
        if oxipress_hooks::core_apis_compat::wp_is_using_https(ctx, &home, &siteurl) {
            return Ok(r);
        }
        set(&mut r, "status", "recommended");
        set(&mut r, "label", "Your website does not use HTTPS");
        let general = crate::login::admin_url(ctx, "options-general.php", "admin")?;
        let site = esc_url(ctx, &[general.as_slice(), b"#siteurl"].concat())?;
        let home_link = esc_url(ctx, &[general.as_slice(), b"#home"].concat())?;
        let is_ssl = ctx.is_ssl();
        let site_https = oxipress_hooks::core_apis_compat::wp_is_site_url_using_https(ctx, &siteurl);
        let description = match (site_https, is_ssl) {
            (true, true) => format!(
                "<p>You are accessing this website using HTTPS, but your <a href=\"{home_link}\">Site Address</a> is not set up to use HTTPS by default.</p>"
            ),
            (true, false) => format!(
                "<p>Your <a href=\"{home_link}\">Site Address</a> is not set up to use HTTPS.</p>"
            ),
            (false, true) => format!(
                "<p>You are accessing this website using HTTPS, but your <a href=\"{site}\">WordPress Address</a> and <a href=\"{home_link}\">Site Address</a> are not set up to use HTTPS by default.</p>"
            ),
            (false, false) => format!(
                "<p>Your <a href=\"{site}\">WordPress Address</a> and <a href=\"{home_link}\">Site Address</a> are not set up to use HTTPS.</p>"
            ),
        };
        set(&mut r, "description", &description);
        if https_detection_errors(ctx)?.is_empty() {
            append(
                &mut r,
                "description",
                "<p>HTTPS is already supported for your website.</p>",
            );
            if constant(ctx, "WP_HOME").is_some() || constant(ctx, "WP_SITEURL").is_some() {
                append(
                    &mut r,
                    "description",
                    "<p>However, your WordPress Address is currently controlled by a PHP constant and therefore cannot be updated. You need to edit your <code>wp-config.php</code> and remove or update the definitions of <code>WP_HOME</code> and <code>WP_SITEURL</code>.</p>",
                );
            } else if oxipress_auth::capabilities::current_user_can(ctx, b"update_https", &[])
                .map_err(|e| e.to_string())?
            {
                let direct =
                    oxipress_hooks::wp_get_direct_update_https_url(ctx, None).to_string_bytes();
                if !direct.is_empty() {
                    let url = esc_url(ctx, &direct)?;
                    set(
                        &mut r,
                        "actions",
                        &format!(
                            "<p class=\"button-container\"><a class=\"button button-primary\" href=\"{url}\" target=\"_blank\">Update your site to use HTTPS<span class=\"screen-reader-text\"> (opens in a new tab)</span><span aria-hidden=\"true\" class=\"dashicons dashicons-external\"></span></a></p>"
                        ),
                    );
                } else {
                    let base = crate::login::admin_url(ctx, "site-health.php", "admin")?;
                    let token = nonce(ctx, "wp_update_https")?;
                    let sep = if base.contains(&b'?') { "&" } else { "?" };
                    let url = format!(
                        "{}{sep}action=update_https&_wpnonce={token}",
                        lossy(&base)
                    );
                    let url = esc_url(ctx, url.as_bytes())?;
                    set(
                        &mut r,
                        "actions",
                        &format!(
                            "<p class=\"button-container\"><a class=\"button button-primary\" href=\"{url}\">Update your site to use HTTPS</a></p>"
                        ),
                    );
                }
            }
        } else {
            let update_url = oxipress_hooks::wp_get_update_https_url(ctx, None).to_string_bytes();
            if update_url != default_update_url.as_bytes() {
                let url = esc_url(ctx, &update_url)?;
                append(
                    &mut r,
                    "description",
                    &external(&url, "Talk to your web host about supporting HTTPS for your website."),
                );
            } else {
                append(
                    &mut r,
                    "description",
                    "<p>Talk to your web host about supporting HTTPS for your website.</p>",
                );
            }
        }
        Ok(r)
    }

    /// `WP_Site_Health::get_test_ssl_support()`: wp_http_supports( 'ssl' ),
    /// the binary's HTTP transport with its compiled-in TLS (rustls).
    pub fn get_test_ssl_support(&mut self, ctx: &mut Ctx) -> Result<Json> {
        let mut capabilities = PhpArray::new();
        capabilities.insert(Key::from_bytes(b"ssl".to_vec()), Value::Bool(true));
        let supports =
            oxipress_http_client::get_first_available_transport(ctx, &capabilities, None).is_some();
        Ok(ssl_support_result(supports))
    }

    /// `WP_Site_Health::get_test_scheduled_events()`.
    pub fn get_test_scheduled_events(&mut self, ctx: &mut Ctx) -> Result<Json> {
        let mut r = result(
            "scheduled_events",
            "Scheduled events are running",
            "good",
            "Performance",
            "<p>Scheduled events are what periodically looks for updates to plugins, themes and WordPress itself. It is also what makes sure scheduled posts are published on time. It may also be used by various plugins to make sure that planned actions are executed.</p>".into(),
            Some(String::new()),
        );
        self.wp_schedule_test_init(ctx)?;
        let now = oxipress_auth::cookie::AuthContext::now(ctx);
        match self.has_missed_cron(now) {
            Err(message) => {
                set(&mut r, "status", "critical");
                set(
                    &mut r,
                    "label",
                    "It was not possible to check your scheduled events",
                );
                set(
                    &mut r,
                    "description",
                    &format!("<p>While trying to test your site&#8217;s scheduled events, the following error was returned: {message}</p>"),
                );
            }
            Ok(true) => {
                let hook = self.last_missed_cron.clone().unwrap_or_default();
                set(&mut r, "status", "recommended");
                set(&mut r, "label", "A scheduled event has failed");
                set(
                    &mut r,
                    "description",
                    &format!("<p>The scheduled event, {hook}, failed to run. Your site still works, but this may indicate that scheduling posts or automated updates may not work as intended.</p>"),
                );
            }
            Ok(false) => {
                if self.has_late_cron(now) == Ok(true) {
                    let hook = self.last_late_cron.clone().unwrap_or_default();
                    set(&mut r, "status", "recommended");
                    set(&mut r, "label", "A scheduled event is late");
                    set(
                        &mut r,
                        "description",
                        &format!("<p>The scheduled event, {hook}, is late to run. Your site still works, but this may indicate that scheduling posts or automated updates may not work as intended.</p>"),
                    );
                }
            }
        }
        Ok(r)
    }

    /// `WP_Site_Health::get_test_background_updates()` with
    /// WP_Site_Health_Auto_Updates::run_tests() over the install: the binary
    /// has no `wp_version_check` callback (update checks are removed), the
    /// filesystem method is direct when wp-content is writable, and no core
    /// checksums are fetched.
    pub fn get_test_background_updates(&mut self, ctx: &mut Ctx) -> Result<Json> {
        let attached = ctx
            .hooks()
            .has("wp_version_check", Some("wp_version_check"), None)
            .to_bool();
        let abspath = format!("{}/", path_text(&root()));
        let fs_direct = filesystem_is_direct(&super::content_dir(&root()));
        let tests = oxipress_admin::wp_site_health_auto_updates::WpSiteHealthAutoUpdates::new()
            .run_tests(ctx, &abspath, attached, fs_direct, None)
            .map_err(|e| e.to_string())?;
        let mut entries = Vec::new();
        for (_, test) in tests.iter() {
            let props = match test {
                Value::Object { properties, .. } | Value::Array(properties) => properties,
                _ => continue,
            };
            let field = |k: &str| {
                props
                    .get(&Key::from_bytes(k.as_bytes().to_vec()))
                    .map(|v| lossy(&v.to_string_bytes()))
                    .unwrap_or_default()
            };
            entries.push((field("severity"), field("description")));
        }
        Ok(background_updates_result(&entries))
    }

    /// `WP_Site_Health::get_test_plugin_theme_auto_updates()`.
    pub fn get_test_plugin_theme_auto_updates(&mut self, ctx: &mut Ctx) -> Result<Json> {
        let mut r = result(
            "plugin_theme_auto_updates",
            "Plugin and theme auto-updates appear to be configured correctly",
            "good",
            "Security",
            "<p>Plugin and theme auto-updates ensure that the latest versions are always installed.</p>".into(),
            Some(String::new()),
        );
        let check = self.detect_plugin_theme_auto_update_issues(ctx);
        set(&mut r, "status", check.status);
        if check.status != "good" {
            set(
                &mut r,
                "label",
                "Your site may have problems auto-updating plugins and themes",
            );
            append(&mut r, "description", &format!("<p>{}</p>", check.message));
        }
        Ok(r)
    }

    /// `WP_Site_Health::get_test_available_updates_disk_space()`:
    /// disk_free_space( WP_CONTENT_DIR ) from the filesystem holding
    /// wp-content (`df`), false when it cannot be determined.
    pub fn get_test_available_updates_disk_space(&mut self, _ctx: &mut Ctx) -> Result<Json> {
        Ok(available_updates_disk_space_result(disk_free_space(
            &super::content_dir(&root()),
        )))
    }

    /// `WP_Site_Health::get_test_insecure_registration()`.
    pub fn get_test_insecure_registration(&mut self, ctx: &mut Ctx) -> Result<Json> {
        let mut r = result(
            "insecure_registration",
            "Open Registration with privileged default role",
            "good",
            "Security",
            "<p>The combination of open registration setting and the default user role may lead to security issues.</p>".into(),
            Some(String::new()),
        );
        let open = option(ctx, "users_can_register")?.to_bool();
        let role = page::option_bytes(ctx, "default_role")?;
        if open && (role == b"editor" || role == b"administrator") {
            set(
                &mut r,
                "description",
                "Registration is open to anyone, and the default role is set to a privileged role.",
            );
            set(&mut r, "status", "critical");
            let url = admin_link(ctx, "options-general.php")?;
            set(
                &mut r,
                "actions",
                &format!("<p><a href=\"{url}\">Change these settings</a></p>"),
            );
        }
        Ok(r)
    }

    /// `WP_Site_Health::get_test_update_temp_backup_writable()` over the
    /// real wp-content directory. WP_Filesystem() connects with the direct
    /// method when wp-content is writable (get_filesystem_method()); any other
    /// method would need credentials, which request_filesystem_credentials()
    /// cannot get here.
    pub fn get_test_update_temp_backup_writable(&mut self, _ctx: &mut Ctx) -> Result<Json> {
        let content = super::content_dir(&root());
        if !filesystem_is_direct(&content) {
            let mut r = update_temp_backup_result(&TempBackupDirs::default());
            set(&mut r, "status", "recommended");
            set(&mut r, "label", "Could not access filesystem");
            set(
                &mut r,
                "description",
                "Unable to connect to the filesystem. Please confirm your credentials.",
            );
            return Ok(r);
        }
        let dir = |sub: &str| {
            let p = content.join(sub);
            (p.is_dir(), writable_path(&p))
        };
        let (upgrade_exists, upgrade_writable) = dir("upgrade");
        let (backup_exists, backup_writable) = dir("upgrade-temp-backup");
        let (plugins_exists, plugins_writable) = dir("upgrade-temp-backup/plugins");
        let (themes_exists, themes_writable) = dir("upgrade-temp-backup/themes");
        Ok(update_temp_backup_result(&TempBackupDirs {
            content_located: content.is_dir(),
            content_writable: writable_path(&content),
            upgrade_exists,
            upgrade_writable,
            backup_exists,
            backup_writable,
            plugins_exists,
            plugins_writable,
            themes_exists,
            themes_writable,
        }))
    }

    /// `WP_Site_Health::get_test_loopback_requests()`.
    pub fn get_test_loopback_requests(&mut self, ctx: &mut Ctx) -> Result<Json> {
        let check = self.can_perform_loopback(ctx)?;
        Ok(loopback_requests_result(&check))
    }

    /// `WP_Site_Health::get_test_http_requests()`: WP_HTTP_BLOCK_EXTERNAL and
    /// WP_ACCESSIBLE_HOSTS from the runtime's configuration.
    pub fn get_test_http_requests(&mut self, ctx: &mut Ctx) -> Result<Json> {
        let mut r = result(
            "http_requests",
            "HTTP requests seem to be working as expected",
            "good",
            "Performance",
            "<p>It is possible for site maintainers to block all, or some, communication to other sites and services. If set up incorrectly, this may prevent plugins and themes from working as intended.</p>".into(),
            Some(String::new()),
        );
        let hosts: Vec<String> = constant(ctx, "WP_ACCESSIBLE_HOSTS")
            .map(|c| constant_text(&c).split(',').map(str::to_string).collect())
            .unwrap_or_default();
        if ctx.block_external_http && hosts.is_empty() {
            set(&mut r, "status", "critical");
            set(&mut r, "label", "HTTP requests are blocked");
            append(
                &mut r,
                "description",
                "<p>HTTP requests have been blocked by the <code>WP_HTTP_BLOCK_EXTERNAL</code> constant, with no allowed hosts.</p>",
            );
        }
        if ctx.block_external_http && !hosts.is_empty() {
            set(&mut r, "status", "recommended");
            set(&mut r, "label", "HTTP requests are partially blocked");
            append(
                &mut r,
                "description",
                &format!(
                    "<p>HTTP requests have been blocked by the <code>WP_HTTP_BLOCK_EXTERNAL</code> constant, with some allowed hosts: {}.</p>",
                    hosts.join(",")
                ),
            );
        }
        Ok(r)
    }

    /// `WP_Site_Health::get_test_rest_availability()`: the GET of
    /// wp/v2/types/post with context=edit, answered in-process with the
    /// current user's session (only the capability decides its outcome).
    pub fn get_test_rest_availability(&mut self, ctx: &mut Ctx, admin: &mut Admin) -> Result<Json> {
        let mut r = result(
            "rest_availability",
            "The REST API is available",
            "good",
            "Performance",
            "<p>The REST API is one way that WordPress and other applications communicate with the server. For example, the block editor screen relies on the REST API to display and save your posts and pages.</p>".into(),
            Some(String::new()),
        );
        if !admin.can(ctx, "edit_posts")? {
            // rest_forbidden_context: 403 Forbidden.
            let url = page::rest_url_path(ctx, "wp/v2/types/post")?;
            let sep = if url.contains('?') { '&' } else { '?' };
            set(&mut r, "status", "recommended");
            set(
                &mut r,
                "label",
                "The REST API encountered an unexpected result",
            );
            append(
                &mut r,
                "description",
                &format!(
                    "<p>When testing the REST API, an unexpected result was returned:</p><p>REST API Endpoint: {url}{sep}context=edit<br>REST API Response: (403) Forbidden</p>"
                ),
            );
        }
        Ok(r)
    }

    /// `WP_Site_Health::get_test_file_uploads()`. The runtime always accepts
    /// uploads (`file_uploads` on); its upload limit (wp_max_upload_size())
    /// (2 MB, as the upload screens report it) stands for `upload_max_filesize`
    /// and the server's request body limit
    /// (16 MB by default) for `post_max_size`.
    pub fn get_test_file_uploads(&mut self, _ctx: &mut Ctx) -> Result<Json> {
        Ok(file_uploads_result(
            true,
            16 * MB_IN_BYTES,
            2 * MB_IN_BYTES,
        ))
    }

    /// `WP_Site_Health::get_test_authorization_header()`: the request's
    /// Basic credentials. The runtime is not Apache (got_mod_rewrite() is
    /// false), so the action links to the documentation.
    pub fn get_test_authorization_header(&mut self, ctx: &mut Ctx) -> Result<Json> {
        let credentials = basic_auth_credentials(ctx);
        Ok(authorization_header_result(
            credentials
                .as_ref()
                .map(|(u, p)| (u.as_str(), p.as_str())),
        ))
    }

    /// `WP_Site_Health::get_test_page_cache()`.
    pub fn get_test_page_cache(&mut self, ctx: &mut Ctx) -> Result<Json> {
        let headers: Vec<String> = self
            .get_page_cache_headers(ctx)
            .into_iter()
            .map(|(name, _)| name)
            .collect();
        let detail = self.get_page_cache_detail(ctx)?;
        let threshold = self.get_good_response_time_threshold(ctx);
        Ok(page_cache_result(&headers, &detail, threshold))
    }

    /// `WP_Site_Health::get_test_persistent_object_cache()`.
    pub fn get_test_persistent_object_cache(&mut self, ctx: &mut Ctx) -> Result<Json> {
        let mut r = result(
            "persistent_object_cache",
            "A persistent object cache is being used",
            "good",
            "Performance",
            "<p>A persistent object cache makes your site&#8217;s database more efficient, resulting in faster load times because WordPress can retrieve your site&#8217;s content and settings much more quickly.</p>".into(),
            Some(external(
                "https://developer.wordpress.org/advanced-administration/performance/optimization/#object-caching",
                "Learn more about persistent object caching.",
            )),
        );
        // should_suggest_persistent_object_cache(): the alloptions count and
        // serialized size, then the tables' row estimates.
        let alloptions = oxipress_options::load_all(ctx, false).map_err(|e| e.to_string())?;
        let count = match &alloptions {
            Value::Array(a) => a.len() as i64,
            _ => 0,
        };
        let serialized = oxipress_php::php_serialize(&alloptions)
            .map_err(|e| e.to_string())?
            .len() as i64;
        let mut suggest = count > 500 || serialized > 100_000;
        if !suggest {
            let p = ctx.table_prefix();
            let rows = ctx
                .query_column(&format!(
                    "SELECT TABLE_ROWS FROM information_schema.TABLES WHERE TABLE_SCHEMA = DATABASE() AND TABLE_NAME IN ('{p}comments','{p}options','{p}posts','{p}terms','{p}users')"
                ))
                .unwrap_or_default();
            suggest = rows.iter().any(|r| super::text(r).to_int() >= 1000);
        }
        if !suggest {
            set(&mut r, "label", "A persistent object cache is not required");
            return Ok(r);
        }
        set(&mut r, "status", "recommended");
        set(&mut r, "label", "You should use a persistent object cache");
        append(
            &mut r,
            "description",
            "<p>Your hosting provider can tell you if a persistent object cache can be enabled on your site.</p>",
        );
        Ok(r)
    }

    /// `WP_Site_Health::get_autoloaded_options_size()`: the length of every
    /// wp_load_alloptions() value, arrays and objects serialized.
    pub fn get_autoloaded_options_size(&mut self, ctx: &mut Ctx) -> Result<i64> {
        let alloptions = oxipress_options::load_all(ctx, false).map_err(|e| e.to_string())?;
        let Value::Array(all) = alloptions else {
            return Ok(0);
        };
        let mut total = 0i64;
        for (_, value) in all.iter() {
            total += match value {
                Value::Array(_) | Value::Object { .. } => oxipress_php::php_serialize(value)
                    .map_err(|e| e.to_string())?
                    .len() as i64,
                other => other.to_string_bytes().len() as i64,
            };
        }
        Ok(total)
    }

    /// `WP_Site_Health::get_test_autoloaded_options()`.
    pub fn get_test_autoloaded_options(&mut self, ctx: &mut Ctx) -> Result<Json> {
        let size = self.get_autoloaded_options_size(ctx)?;
        let count = match oxipress_options::load_all(ctx, false).map_err(|e| e.to_string())? {
            Value::Array(a) => a.len(),
            _ => 0,
        };
        let limit = oxipress_hooks::apply_filters(
            ctx,
            "site_status_autoloaded_options_size_limit",
            Value::Int(800_000),
            &[],
        )
        .to_int();
        let size_text = super::media_ajax::size_format(size);
        let base = "Autoloaded options are configuration settings for plugins and themes that are automatically loaded with every page load in WordPress. Having too many autoloaded options can slow down your site.";
        if size < limit {
            return Ok(result(
                "autoloaded_options",
                "Autoloaded options are acceptable",
                "good",
                "Performance",
                format!("<p>{base} Your site has {count} autoloaded options (size: {size_text}) in the options table, which is acceptable.</p>"),
                Some(String::new()),
            ));
        }
        Ok(result(
            "autoloaded_options",
            "Autoloaded options could affect performance",
            "critical",
            "Performance",
            format!("<p>{base} Your site has {count} autoloaded options (size: {size_text}) in the options table, which could cause your site to be slow. You can review the options being autoloaded in your database and remove any options that are no longer needed by your site.</p>"),
            Some("<p><a target=\"_blank\" href=\"https://developer.wordpress.org/advanced-administration/performance/optimization/#autoloaded-options\">More info about optimizing autoloaded options</a></p>".into()),
        ))
    }

    /// `WP_Site_Health::get_test_search_engine_visibility()`.
    pub fn get_test_search_engine_visibility(&mut self, ctx: &mut Ctx) -> Result<Json> {
        let url = admin_link(ctx, "options-reading.php#blog_public")?;
        let mut r = result(
            "search_engine_visibility",
            "Search engine indexing is enabled.",
            "good",
            "Privacy",
            "<p>Search engines can crawl and index your site. No action needed.</p>".into(),
            Some(format!(
                "<p><a href=\"{url}\">Review your visibility settings</a></p>"
            )),
        );
        if !option(ctx, "blog_public")?.to_bool() {
            set(&mut r, "status", "recommended");
            set(
                &mut r,
                "label",
                "Search engines are discouraged from indexing this site.",
            );
            set(
                &mut r,
                "description",
                "<p>Your site is hidden from search engines. Consider enabling indexing if this is a public site.</p>",
            );
        }
        Ok(r)
    }

    /// `WP_Site_Health::get_test_opcode_cache()`. The runtime is compiled
    /// ahead of time to machine code, so every request runs precompiled code
    /// held in memory: what an enabled opcode cache gives PHP.
    pub fn get_test_opcode_cache(&mut self, _ctx: &mut Ctx) -> Result<Json> {
        Ok(opcode_cache_result(true))
    }

    /// `WP_Site_Health::get_tests()`: the direct and asynchronous tests,
    /// through the `site_status_tests` filter.
    pub fn get_tests(ctx: &mut Ctx) -> Result<Json> {
        let direct_names: [(&str, &str, &str); 21] = [
            ("wordpress_version", "WordPress Version", "wordpress_version"),
            ("plugin_version", "Plugin Versions", "plugin_version"),
            ("theme_version", "Theme Versions", "theme_version"),
            ("php_version", "PHP Version", "php_version"),
            ("php_extensions", "PHP Extensions", "php_extensions"),
            (
                "php_default_timezone",
                "PHP Default Timezone",
                "php_default_timezone",
            ),
            ("php_sessions", "PHP Sessions", "php_sessions"),
            ("sql_server", "Database Server version", "sql_server"),
            ("ssl_support", "Secure communication", "ssl_support"),
            ("scheduled_events", "Scheduled events", "scheduled_events"),
            ("http_requests", "HTTP Requests", "http_requests"),
            ("rest_availability", "REST API availability", "rest_availability"),
            ("debug_enabled", "Debugging enabled", "is_in_debug_mode"),
            ("file_uploads", "File uploads", "file_uploads"),
            (
                "plugin_theme_auto_updates",
                "Plugin and theme auto-updates",
                "plugin_theme_auto_updates",
            ),
            (
                "update_temp_backup_writable",
                "Plugin and theme temporary backup directory access",
                "update_temp_backup_writable",
            ),
            (
                "available_updates_disk_space",
                "Available disk space",
                "available_updates_disk_space",
            ),
            ("autoloaded_options", "Autoloaded options", "autoloaded_options"),
            (
                "insecure_registration",
                "Open Registration with privileged default role",
                "insecure_registration",
            ),
            (
                "search_engine_visibility",
                "Search Engine Visibility",
                "search_engine_visibility",
            ),
            ("opcode_cache", "Opcode cache", "opcode_cache"),
        ];
        let mut direct = Map::new();
        for (key, label, test) in direct_names {
            let mut t = Map::new();
            t.insert("label".into(), Json::String(label.into()));
            t.insert("test".into(), Json::String(test.into()));
            if key == "rest_availability" {
                t.insert("skip_cron".into(), Json::Bool(true));
            }
            direct.insert(key.into(), Json::Object(t));
        }
        let mut asynchronous = Map::new();
        let async_test = |ctx: &mut Ctx, label: &str, route: &str| -> Result<Json> {
            let url = page::rest_url_path(ctx, &format!("wp-site-health/v1/tests/{route}"))?;
            Ok(serde_json::json!({
                "label": label,
                "test": url,
                "has_rest": true,
                "async_direct_test": route.replace('-', "_"),
            }))
        };
        for (key, label, route) in [
            (
                "dotorg_communication",
                "Communication with WordPress.org",
                "dotorg-communication",
            ),
            ("background_updates", "Background updates", "background-updates"),
            ("loopback_requests", "Loopback request", "loopback-requests"),
            ("https_status", "HTTPS status", "https-status"),
        ] {
            asynchronous.insert(key.into(), async_test(ctx, label, route)?);
        }
        let credentials = basic_auth_credentials(ctx);
        let protected = oxipress_hooks::load_php::wp_is_site_protected_by_basic_auth(
            ctx,
            "",
            Some("site-health.php"),
            true,
            credentials.as_ref().map(|(u, _)| u.as_str()),
            credentials.as_ref().map(|(_, p)| p.as_str()),
        );
        if !protected {
            let url = page::rest_url_path(ctx, "wp-site-health/v1/tests/authorization-header")?;
            asynchronous.insert(
                "authorization_header".into(),
                serde_json::json!({
                    "label": "Authorization header",
                    "test": url,
                    "has_rest": true,
                    "headers": {"Authorization": "Basic dXNlcjpwd2Q="},
                    "skip_cron": true,
                }),
            );
        }
        if environment_type(ctx) == "production" {
            asynchronous.insert(
                "page_cache".into(),
                async_test(ctx, "Page cache", "page-cache")?,
            );
            direct.insert(
                "persistent_object_cache".into(),
                serde_json::json!({"label": "Persistent object cache", "test": "persistent_object_cache"}),
            );
        }
        let tests = serde_json::json!({"direct": direct, "async": asynchronous});
        let mut tests = if ctx.hooks().has("site_status_tests", None, None).to_bool() {
            let filtered = oxipress_hooks::apply_filters(
                ctx,
                "site_status_tests",
                Value::from_json(tests),
                &[],
            );
            php_to_json(&filtered)?
        } else {
            tests
        };
        if let Json::Object(m) = &mut tests {
            for k in ["direct", "async"] {
                if !m.get(k).is_some_and(Json::is_object) {
                    m.insert(k.into(), Json::Object(Map::new()));
                }
            }
        }
        Ok(tests)
    }

    /// The `get_test_{$test}` method get_tests() names, run through
    /// perform_test(); None when there is no such method.
    pub fn run_named_test(
        &mut self,
        ctx: &mut Ctx,
        admin: Option<&mut Admin>,
        test: &str,
    ) -> Result<Option<Json>> {
        type Test = fn(&mut WpSiteHealth, &mut Ctx) -> Result<Json>;
        let method: Test = match test {
            "wordpress_version" => Self::get_test_wordpress_version,
            "plugin_version" => Self::get_test_plugin_version,
            "theme_version" => Self::get_test_theme_version,
            "php_version" => Self::get_test_php_version,
            "php_extensions" => Self::get_test_php_extensions,
            "php_default_timezone" => Self::get_test_php_default_timezone,
            "php_sessions" => Self::get_test_php_sessions,
            "sql_server" => Self::get_test_sql_server,
            "ssl_support" => Self::get_test_ssl_support,
            "scheduled_events" => Self::get_test_scheduled_events,
            "http_requests" => Self::get_test_http_requests,
            "is_in_debug_mode" => Self::get_test_is_in_debug_mode,
            "file_uploads" => Self::get_test_file_uploads,
            "plugin_theme_auto_updates" => Self::get_test_plugin_theme_auto_updates,
            "update_temp_backup_writable" => Self::get_test_update_temp_backup_writable,
            "available_updates_disk_space" => Self::get_test_available_updates_disk_space,
            "autoloaded_options" => Self::get_test_autoloaded_options,
            "insecure_registration" => Self::get_test_insecure_registration,
            "search_engine_visibility" => Self::get_test_search_engine_visibility,
            "opcode_cache" => Self::get_test_opcode_cache,
            "persistent_object_cache" => Self::get_test_persistent_object_cache,
            "dotorg_communication" => Self::get_test_dotorg_communication,
            "background_updates" => Self::get_test_background_updates,
            "loopback_requests" => Self::get_test_loopback_requests,
            "https_status" => Self::get_test_https_status,
            "authorization_header" => Self::get_test_authorization_header,
            "page_cache" => Self::get_test_page_cache,
            "rest_availability" => {
                let Some(admin) = admin else {
                    return Ok(None);
                };
                return self
                    .perform_test(ctx, |s, ctx| s.get_test_rest_availability(ctx, admin))
                    .map(Some);
            }
            _ => return Ok(None),
        };
        self.perform_test(ctx, method).map(Some)
    }

    /// `WP_Site_Health::wp_schedule_test_init()`.
    fn wp_schedule_test_init(&mut self, ctx: &mut Ctx) -> Result<()> {
        self.schedules = ["hourly", "twicedaily", "daily", "weekly"]
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        self.get_cron_tasks(ctx)
    }

    /// `WP_Site_Health::get_cron_tasks()`.
    fn get_cron_tasks(&mut self, ctx: &mut Ctx) -> Result<()> {
        let cron = super::cron::cron_array(ctx)?;
        self.crons = Some(cron_tasks_from(&cron));
        Ok(())
    }

    /// `WP_Site_Health::has_missed_cron()`: Err is the WP_Error message.
    pub fn has_missed_cron(&mut self, now: i64) -> std::result::Result<bool, String> {
        let crons = match &self.crons {
            Some(Ok(c)) => c,
            Some(Err(e)) => return Err(e.clone()),
            None => return Ok(false),
        };
        if let Some(cron) = crons
            .iter()
            .find(|c| c.time - now < self.timeout_missed_cron)
        {
            self.last_missed_cron = Some(cron.hook.clone());
            return Ok(true);
        }
        Ok(false)
    }

    /// `WP_Site_Health::has_late_cron()`: Err is the WP_Error message.
    pub fn has_late_cron(&mut self, now: i64) -> std::result::Result<bool, String> {
        let crons = match &self.crons {
            Some(Ok(c)) => c,
            Some(Err(e)) => return Err(e.clone()),
            None => return Ok(false),
        };
        if let Some(cron) = crons.iter().find(|c| {
            let offset = c.time - now;
            offset >= self.timeout_missed_cron && offset < self.timeout_late_cron
        }) {
            self.last_late_cron = Some(cron.hook.clone());
            return Ok(true);
        }
        Ok(false)
    }

    /// `WP_Site_Health::detect_plugin_theme_auto_update_issues()`.
    pub fn detect_plugin_theme_auto_update_issues(&mut self, ctx: &mut Ctx) -> StatusMessage {
        let object = |pairs: &[(&str, &str)]| {
            let mut props = PhpArray::new();
            for (k, v) in pairs {
                props.insert(
                    Key::from_bytes(k.as_bytes().to_vec()),
                    Value::String(v.as_bytes().to_vec()),
                );
            }
            Value::Object {
                class: "stdClass".into(),
                properties: props,
            }
        };
        let mock_plugin = object(&[
            ("id", "w.org/plugins/a-fake-plugin"),
            ("slug", "a-fake-plugin"),
            ("plugin", "a-fake-plugin/a-fake-plugin.php"),
            ("new_version", "9.9"),
            ("url", "https://wordpress.org/plugins/a-fake-plugin/"),
            (
                "package",
                "https://downloads.wordpress.org/plugin/a-fake-plugin.9.9.zip",
            ),
            ("tested", "5.5.0"),
            ("requires_php", "5.6.20"),
        ]);
        let mock_theme = object(&[
            ("theme", "a-fake-theme"),
            ("new_version", "9.9"),
            ("url", "https://wordpress.org/themes/a-fake-theme/"),
            (
                "package",
                "https://downloads.wordpress.org/theme/a-fake-theme.9.9.zip",
            ),
            ("requires", "5.0.0"),
            ("requires_php", "5.6.20"),
        ]);
        use oxipress_admin::update::{wp_is_auto_update_enabled_for_type, wp_is_auto_update_forced_for_item};
        let plugins_enabled =
            wp_is_auto_update_forced_for_item(ctx, "plugin", Value::Bool(true), mock_plugin)
                .to_bool();
        let themes_enabled =
            wp_is_auto_update_forced_for_item(ctx, "theme", Value::Bool(true), mock_theme)
                .to_bool();
        let ui_plugins = wp_is_auto_update_enabled_for_type(ctx, "plugin");
        let ui_themes = wp_is_auto_update_enabled_for_type(ctx, "theme");
        let plugin_filter = ctx.hooks().has("auto_update_plugin", None, None).to_bool();
        let theme_filter = ctx.hooks().has("auto_update_theme", None, None).to_bool();
        auto_update_issues(
            plugins_enabled,
            themes_enabled,
            ui_plugins,
            ui_themes,
            plugin_filter,
            theme_filter,
        )
    }

    /// `WP_Site_Health::can_perform_loopback()`: a real POST to
    /// site_url( 'wp-cron.php' ) through the binary's HTTP client, with the
    /// request's cookies and Basic credentials.
    pub fn can_perform_loopback(&mut self, ctx: &mut Ctx) -> Result<StatusMessage> {
        let url = lossy(&crate::login::site_url(ctx, "wp-cron.php", None)?);
        let sslverify = local_ssl_verify(ctx, &url);
        let mut headers = vec![
            ("Cache-Control".to_string(), "no-cache".to_string()),
            (
                "Content-Type".to_string(),
                "application/x-www-form-urlencoded; charset=UTF-8".to_string(),
            ),
        ];
        headers.extend(loopback_auth_header(ctx));
        let response = oxipress_http_client::wp_remote_post(
            ctx,
            &url,
            oxipress_http_client::RequestArgs {
                timeout: Some(10.0),
                sslverify,
                headers,
                cookies: loopback_cookies(ctx),
                body: Some(b"site-health=loopback-test".to_vec()),
                ..Default::default()
            },
        );
        Ok(loopback_status(response.as_ref().map(|r| r.response.code).map_err(|e| TestError {
            code: e.code.clone(),
            message: e.message.clone(),
        })))
    }

    /// `WP_Site_Health::is_development_environment()`.
    pub fn is_development_environment(&self, ctx: &Ctx) -> bool {
        matches!(environment_type(ctx).as_str(), "development" | "local")
    }

    /// `WP_Site_Health::get_page_cache_headers()`: header names with their
    /// checks, through `site_status_page_cache_supported_cache_headers`. A
    /// header a filter adds has no Rust check, so its presence counts.
    pub fn get_page_cache_headers(&self, ctx: &mut Ctx) -> Vec<(String, CacheHeaderCheck)> {
        let defaults = page_cache_headers();
        if !ctx
            .hooks()
            .has("site_status_page_cache_supported_cache_headers", None, None)
            .to_bool()
        {
            return defaults
                .into_iter()
                .map(|(n, c)| (n.to_string(), c))
                .collect();
        }
        let mut arr = PhpArray::new();
        for (name, _) in &defaults {
            arr.insert(Key::from_bytes(name.as_bytes().to_vec()), Value::Null);
        }
        let filtered = oxipress_hooks::apply_filters(
            ctx,
            "site_status_page_cache_supported_cache_headers",
            Value::Array(arr),
            &[],
        );
        let Value::Array(filtered) = filtered else {
            return Vec::new();
        };
        filtered
            .iter()
            .map(|(k, _)| {
                let name = match k {
                    Key::String(s) => lossy(s),
                    Key::Int(n) => n.to_string(),
                };
                let check = defaults
                    .iter()
                    .find(|(n, _)| *n == name)
                    .and_then(|(_, c)| *c);
                (name, check)
            })
            .collect()
    }

    /// `WP_Site_Health::check_for_page_caching()`: three real GETs of the
    /// home page through the binary's HTTP client, timed, with the caching
    /// headers each response carries.
    pub fn check_for_page_caching(
        &mut self,
        ctx: &mut Ctx,
    ) -> Result<std::result::Result<PageCaching, TestError>> {
        let home = lossy(&crate::login::home_url(ctx, "/")?);
        let sslverify = local_ssl_verify(ctx, &home);
        let headers: Vec<(String, String)> = loopback_auth_header(ctx).into_iter().collect();
        let caching_headers = self.get_page_cache_headers(ctx);
        let now = oxipress_auth::cookie::AuthContext::now(ctx);
        let mut page_caching_response_headers = Vec::new();
        let mut response_timing = Vec::new();
        for _ in 0..3 {
            let start = std::time::Instant::now();
            let response = oxipress_http_client::wp_remote_get(
                ctx,
                &home,
                oxipress_http_client::RequestArgs {
                    sslverify,
                    headers: headers.clone(),
                    ..Default::default()
                },
            );
            let elapsed = start.elapsed().as_secs_f64() * 1000.0;
            let response = match response {
                Ok(r) => r,
                Err(e) => {
                    return Ok(Err(TestError {
                        code: e.code,
                        message: e.message,
                    }));
                }
            };
            if response.response.code != 200 {
                return Ok(Err(TestError {
                    code: format!("http_{}", response.response.code),
                    message: response.response.message.clone(),
                }));
            }
            let mut found = Vec::new();
            for (name, check) in &caching_headers {
                let Some(values) = response.headers.get(name) else {
                    continue;
                };
                let values = values.as_vec();
                if values.iter().all(|v| v.is_empty()) {
                    continue;
                }
                if check.is_none_or(|check| values.iter().any(|v| check(v, now))) {
                    found.push(name.clone());
                }
            }
            page_caching_response_headers.push(found);
            response_timing.push(elapsed);
        }
        let advanced_cache_present = super::content_dir(&root())
            .join("advanced-cache.php")
            .is_file()
            && constant_bool(ctx, "WP_CACHE", false)
            && oxipress_admin::screen_health_hooks::enable_loading_advanced_cache_dropin_filter(ctx);
        Ok(Ok(PageCaching {
            advanced_cache_present,
            page_caching_response_headers,
            response_timing,
        }))
    }

    /// `WP_Site_Health::get_page_cache_detail()`.
    pub fn get_page_cache_detail(
        &mut self,
        ctx: &mut Ctx,
    ) -> Result<std::result::Result<PageCacheDetail, TestError>> {
        let caching = match self.check_for_page_caching(ctx)? {
            Ok(c) => c,
            Err(e) => return Ok(Err(e)),
        };
        let threshold = self.get_good_response_time_threshold(ctx);
        Ok(Ok(page_cache_detail(&caching, threshold)))
    }

    /// `WP_Site_Health::get_good_response_time_threshold()`.
    fn get_good_response_time_threshold(&self, ctx: &mut Ctx) -> i64 {
        oxipress_hooks::apply_filters(
            ctx,
            "site_status_good_response_time_threshold",
            Value::Int(600),
            &[],
        )
        .to_int()
    }
}

/// A PHP value as the JSON a test result is.
fn php_to_json(value: &Value) -> Result<Json> {
    let bytes = oxipress_php::functions_php::wp_json_encode(value, 0, 512)
        .ok_or("an unencodable Site Health value")?;
    serde_json::from_slice(&bytes).map_err(|e| e.to_string())
}

/// gethostbyname(): the host's first IPv4 address, or the host itself.
fn gethostbyname(host: &str) -> String {
    use std::net::ToSocketAddrs;
    match (host, 80).to_socket_addrs() {
        Ok(addresses) => addresses
            .filter_map(|a| match a.ip() {
                std::net::IpAddr::V4(ip) => Some(ip.to_string()),
                std::net::IpAddr::V6(_) => None,
            })
            .next()
            .unwrap_or_else(|| host.to_string()),
        Err(_) => host.to_string(),
    }
}

/// The version the PHP version test names: the runtime itself.
fn runtime_php_version() -> String {
    format!(
        "none (compiled Rust binary, oxipress {})",
        env!("CARGO_PKG_VERSION")
    )
}

/// The capability behind a PHP extension, function, constant or class name
/// that WordPress's module list checks, as the runtime provides it: HTTP
/// with TLS (curl, openssl), HTML/XML parsing (dom, libxml, simplexml,
/// xmlreader), hashing, JSON, multibyte strings, the MySQL client (mysqli),
/// PCRE, the filter and iconv functions, gzip (zlib), file type detection
/// (fileinfo), EXIF reading (exif_read_data()), zip archives (PclZip) and
/// image editing for PNG, JPEG, GIF and WebP (gd). Imagick, intl, libsodium
/// and mcrypt are not compiled in.
pub fn runtime_provides(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "curl"
            | "curl_version"
            | "dom"
            | "domnode"
            | "exif"
            | "exif_read_data"
            | "zip"
            | "ziparchive"
            | "fileinfo"
            | "finfo_file"
            | "hash"
            | "json"
            | "json_last_error"
            | "mbstring"
            | "mb_check_encoding"
            | "mysqli"
            | "mysqli_connect"
            | "openssl"
            | "openssl_encrypt"
            | "pcre"
            | "preg_match"
            | "libxml"
            | "filter"
            | "filter_list"
            | "gd"
            | "iconv"
            | "simplexml"
            | "xmlreader"
            | "zlib"
    )
}

/// get_test_php_version()'s good base result for a runtime version string.
fn php_version_result(version: &str) -> Json {
    result(
        "php_version",
        &format!("Your site is running PHP {version}"),
        "good",
        "Performance",
        "<p>PHP is one of the programming languages used to build WordPress. Newer versions of PHP receive regular security updates and may increase your site&#8217;s performance.</p>".into(),
        Some(external(
            oxipress_php::functions_php::wp_get_default_update_php_url(),
            "Learn more about updating PHP",
        )),
    )
}

/// get_test_php_default_timezone() for date_default_timezone_get().
fn php_default_timezone_result(timezone: &str) -> Json {
    let mut r = result(
        "php_default_timezone",
        "PHP default timezone is valid",
        "good",
        "Performance",
        "<p>PHP default timezone was configured by WordPress on loading. This is necessary for correct calculations of dates and times.</p>".into(),
        Some(String::new()),
    );
    if timezone != "UTC" {
        set(&mut r, "status", "critical");
        set(&mut r, "label", "PHP default timezone is invalid");
        set(
            &mut r,
            "description",
            "<p>PHP default timezone was changed after WordPress loading by a <code>date_default_timezone_set()</code> function call. This interferes with correct calculations of dates and times.</p>",
        );
    }
    r
}

/// get_test_php_sessions() for whether a session is active.
fn php_sessions_result(active: bool) -> Json {
    let mut r = result(
        "php_sessions",
        "No PHP sessions detected",
        "good",
        "Performance",
        "<p>PHP sessions created by a <code>session_start()</code> function call may interfere with REST API and loopback requests. An active session should be closed by <code>session_write_close()</code> before making any HTTP requests.</p>".into(),
        None,
    );
    if active {
        set(&mut r, "status", "critical");
        set(&mut r, "label", "An active PHP session was detected");
        set(
            &mut r,
            "description",
            "<p>A PHP session was created by a <code>session_start()</code> function call. This interferes with REST API and loopback requests. The session should be closed by <code>session_write_close()</code> before making any HTTP requests.</p>",
        );
    }
    r
}

/// get_test_dotorg_communication() for the request's error, if any.
fn dotorg_communication_result(error: Option<&str>, ip: &str) -> Json {
    let mut r = result(
        "dotorg_communication",
        "Can communicate with WordPress.org",
        "good",
        "Security",
        "<p>Communicating with the WordPress servers is used to check for new versions, and to both install and update WordPress core, themes or plugins.</p>".into(),
        Some(String::new()),
    );
    if let Some(error) = error {
        set(&mut r, "status", "critical");
        set(&mut r, "label", "Could not reach WordPress.org");
        append(
            &mut r,
            "description",
            &format!("<p><span class=\"dashicons error\" aria-hidden=\"true\"></span><span class=\"screen-reader-text\">Error</span> Your site is unable to reach WordPress.org at {ip}, and returned the error: {error}</p>"),
        );
        set(
            &mut r,
            "actions",
            &external(
                "https://wordpress.org/support/forums/",
                "Get help resolving this issue.",
            ),
        );
    }
    r
}

/// get_test_is_in_debug_mode() for the debug constants.
fn is_in_debug_mode_result(
    debug: bool,
    log: bool,
    log_in_abspath: bool,
    display: bool,
    development: bool,
) -> Json {
    let mut r = result(
        "is_in_debug_mode",
        "Your site is not set to output debug information",
        "good",
        "Security",
        "<p>Debug mode is often enabled to gather more details about an error or site failure, but may contain sensitive information which should not be available on a publicly available website.</p>".into(),
        Some(external(
            "https://developer.wordpress.org/advanced-administration/debug/debug-wordpress/",
            "Learn more about debugging in WordPress.",
        )),
    );
    if debug {
        if log {
            set(
                &mut r,
                "label",
                "Your site is set to log errors to a potentially public file",
            );
            set(
                &mut r,
                "status",
                if log_in_abspath { "critical" } else { "recommended" },
            );
            append(
                &mut r,
                "description",
                "<p>The value, <code>WP_DEBUG_LOG</code>, has been added to this website&#8217;s configuration file. This means any errors on the site will be written to a file which is potentially available to all users.</p>",
            );
        }
        if display {
            set(
                &mut r,
                "label",
                "Your site is set to display errors to site visitors",
            );
            set(
                &mut r,
                "status",
                if development { "recommended" } else { "critical" },
            );
            append(
                &mut r,
                "description",
                "<p>The value, <code>WP_DEBUG_DISPLAY</code>, has either been enabled by <code>WP_DEBUG</code> or added to your configuration file. This will make errors display on the front end of your site.</p>",
            );
        }
    }
    r
}

/// get_test_ssl_support() for wp_http_supports( array( 'ssl' ) ).
fn ssl_support_result(supports_https: bool) -> Json {
    let mut r = result(
        "ssl_support",
        "",
        "",
        "Security",
        "<p>Securely communicating between servers are needed for transactions such as fetching files, conducting sales on store sites, and much more.</p>".into(),
        Some(String::new()),
    );
    if supports_https {
        set(&mut r, "status", "good");
        set(
            &mut r,
            "label",
            "Your site can communicate securely with other services",
        );
    } else {
        set(&mut r, "status", "critical");
        set(
            &mut r,
            "label",
            "Your site is unable to communicate securely with other services",
        );
        append(
            &mut r,
            "description",
            "<p>Talk to your web host about OpenSSL support for PHP.</p>",
        );
    }
    r
}

/// get_cron_tasks() over _get_cron_array(): Err is the `no_tasks` message.
fn cron_tasks_from(cron: &PhpArray) -> std::result::Result<Vec<CronTask>, String> {
    if cron.is_empty() {
        return Err("No scheduled events exist on this site.".into());
    }
    let text = |k: &Key| match k {
        Key::Int(n) => n.to_string(),
        Key::String(s) => lossy(s),
    };
    let mut tasks = Vec::new();
    for (time, hooks) in cron.iter() {
        let time = match time {
            Key::Int(n) => *n,
            Key::String(s) => Value::String(s.clone()).to_int(),
        };
        let Value::Array(hooks) = hooks else { continue };
        for (hook, sigs) in hooks.iter() {
            let Value::Array(sigs) = sigs else { continue };
            for (sig, _) in sigs.iter() {
                tasks.push(CronTask {
                    hook: text(hook),
                    time,
                    sig: text(sig),
                });
            }
        }
    }
    Ok(tasks)
}

/// get_test_background_updates() for run_tests()' (severity, description)s.
fn background_updates_result(tests: &[(String, String)]) -> Json {
    let mut r = result(
        "background_updates",
        "Background updates are working",
        "good",
        "Security",
        "<p>Background updates ensure that WordPress can auto-update if a security update is released for the version you are currently using.</p>".into(),
        Some(String::new()),
    );
    let mut output = String::from("<ul>");
    for (severity, description) in tests {
        let mut severity_string = "Passed";
        if severity == "fail" {
            set(
                &mut r,
                "label",
                "Background updates are not working as expected",
            );
            set(&mut r, "status", "critical");
            severity_string = "Error";
        }
        if severity == "warning" && status_of(&r) == "good" {
            set(
                &mut r,
                "label",
                "Background updates may not be working properly",
            );
            set(&mut r, "status", "recommended");
            severity_string = "Warning";
        }
        output.push_str(&format!(
            "<li><span class=\"dashicons {}\"><span class=\"screen-reader-text\">{severity_string}</span></span> {description}</li>",
            esc_attr_plain(severity)
        ));
    }
    output.push_str("</ul>");
    if status_of(&r) != "good" {
        append(&mut r, "description", &output);
    }
    r
}

/// detect_plugin_theme_auto_update_issues()'s decision.
fn auto_update_issues(
    test_plugins_enabled: bool,
    test_themes_enabled: bool,
    ui_enabled_for_plugins: bool,
    ui_enabled_for_themes: bool,
    plugin_filter_present: bool,
    theme_filter_present: bool,
) -> StatusMessage {
    let msg = |status, message: &str| StatusMessage {
        status,
        message: message.into(),
    };
    if (!test_plugins_enabled && ui_enabled_for_plugins)
        || (!test_themes_enabled && ui_enabled_for_themes)
    {
        return msg(
            "critical",
            "Auto-updates for plugins and/or themes appear to be disabled, but settings are still set to be displayed. This could cause auto-updates to not work as expected.",
        );
    }
    let plugins_off = !test_plugins_enabled && plugin_filter_present;
    let themes_off = !test_themes_enabled && theme_filter_present;
    if plugins_off && themes_off {
        msg(
            "recommended",
            "Auto-updates for plugins and themes appear to be disabled. This will prevent your site from receiving new versions automatically when available.",
        )
    } else if plugins_off {
        msg(
            "recommended",
            "Auto-updates for plugins appear to be disabled. This will prevent your site from receiving new versions automatically when available.",
        )
    } else if themes_off {
        msg(
            "recommended",
            "Auto-updates for themes appear to be disabled. This will prevent your site from receiving new versions automatically when available.",
        )
    } else {
        msg(
            "good",
            "There appear to be no issues with plugin and theme auto-updates.",
        )
    }
}

/// disk_free_space( $directory ): the bytes `df` reports available on the
/// filesystem holding the directory, None (false) when it cannot tell.
fn disk_free_space(directory: &std::path::Path) -> Option<i64> {
    let output = std::process::Command::new("df")
        .arg("-Pk")
        .arg(directory)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_df_available(&String::from_utf8_lossy(&output.stdout))
}

/// The available kilobytes column of `df -Pk`'s data line, in bytes.
fn parse_df_available(output: &str) -> Option<i64> {
    let line = output.lines().nth(1)?;
    let available: i64 = line.split_whitespace().nth(3)?.parse().ok()?;
    Some(available * 1024)
}

/// get_test_available_updates_disk_space() for disk_free_space().
fn available_updates_disk_space_result(available: Option<i64>) -> Json {
    let mut r = result(
        "available_updates_disk_space",
        "Disk space available to safely perform updates",
        "good",
        "Security",
        format!(
            "<p>{} available disk space was detected, update routines can be performed safely.</p>",
            available.map_or_else(|| "0 B".to_string(), super::media_ajax::size_format)
        ),
        Some(String::new()),
    );
    match available {
        None => {
            set(
                &mut r,
                "description",
                "Could not determine available disk space for updates.",
            );
            set(&mut r, "status", "recommended");
        }
        Some(space) if space < 20 * MB_IN_BYTES => {
            set(
                &mut r,
                "description",
                &format!(
                    "Available disk space is critically low, less than {} available. Proceed with caution, updates may fail.",
                    super::media_ajax::size_format(20 * MB_IN_BYTES)
                ),
            );
            set(&mut r, "status", "critical");
        }
        Some(space) if space < 100 * MB_IN_BYTES => {
            set(
                &mut r,
                "description",
                &format!(
                    "Available disk space is low, less than {} available.",
                    super::media_ajax::size_format(100 * MB_IN_BYTES)
                ),
            );
            set(&mut r, "status", "recommended");
        }
        Some(_) => {}
    }
    r
}

/// get_filesystem_method() is 'direct': a file can be created (and removed)
/// in the directory.
fn filesystem_is_direct(directory: &std::path::Path) -> bool {
    let probe = directory.join(format!(
        "temp-write-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    match std::fs::File::create(&probe) {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// wp_is_writable() for a file or directory.
fn writable_path(path: &std::path::Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| !m.permissions().readonly())
}

/// The wp-content directories get_test_update_temp_backup_writable() checks.
#[derive(Debug, Default, Clone, Copy)]
struct TempBackupDirs {
    content_located: bool,
    content_writable: bool,
    upgrade_exists: bool,
    upgrade_writable: bool,
    backup_exists: bool,
    backup_writable: bool,
    plugins_exists: bool,
    plugins_writable: bool,
    themes_exists: bool,
    themes_writable: bool,
}

/// get_test_update_temp_backup_writable() once the filesystem is connected.
fn update_temp_backup_result(d: &TempBackupDirs) -> Json {
    let mut r = result(
        "update_temp_backup_writable",
        "Plugin and theme temporary backup directory is writable",
        "good",
        "Security",
        "<p>The <code>wp-content/upgrade-temp-backup</code> directory used to improve the stability of plugin and theme updates is writable.</p>".into(),
        Some(String::new()),
    );
    let mut fail = |status: &str, label: &str, description: &str| {
        set(&mut r, "status", status);
        set(&mut r, "label", label);
        set(&mut r, "description", description);
    };
    if !d.content_located {
        fail(
            "critical",
            "Unable to locate WordPress content directory",
            "<p>The <code>wp-content</code> directory cannot be located.</p>",
        );
    } else if d.plugins_exists && !d.plugins_writable && d.themes_exists && !d.themes_writable {
        fail(
            "critical",
            "Plugin and theme temporary backup directories exist but are not writable",
            "<p>The <code>wp-content/upgrade-temp-backup/plugins</code> and <code>wp-content/upgrade-temp-backup/themes</code> directories exist but are not writable. These directories are used to improve the stability of plugin updates. Please make sure the server has write permissions to these directories.</p>",
        );
    } else if d.plugins_exists && !d.plugins_writable {
        fail(
            "critical",
            "Plugin temporary backup directory exists but is not writable",
            "<p>The <code>wp-content/upgrade-temp-backup/plugins</code> directory exists but is not writable. This directory is used to improve the stability of plugin updates. Please make sure the server has write permissions to this directory.</p>",
        );
    } else if d.themes_exists && !d.themes_writable {
        fail(
            "critical",
            "Theme temporary backup directory exists but is not writable",
            "<p>The <code>wp-content/upgrade-temp-backup/themes</code> directory exists but is not writable. This directory is used to improve the stability of theme updates. Please make sure the server has write permissions to this directory.</p>",
        );
    } else if (!d.plugins_exists || !d.themes_exists) && d.backup_exists && !d.backup_writable {
        fail(
            "critical",
            "The temporary backup directory exists but is not writable",
            "<p>The <code>wp-content/upgrade-temp-backup</code> directory exists but is not writable. This directory is used to improve the stability of plugin and theme updates. Please make sure the server has write permissions to this directory.</p>",
        );
    } else if !d.backup_exists && d.upgrade_exists && !d.upgrade_writable {
        fail(
            "critical",
            "The upgrade directory exists but is not writable",
            "<p>The <code>wp-content/upgrade</code> directory exists but is not writable. This directory is used for plugin and theme updates. Please make sure the server has write permissions to this directory.</p>",
        );
    } else if !d.upgrade_exists && !d.content_writable {
        fail(
            "critical",
            "The upgrade directory cannot be created",
            "<p>The <code>wp-content/upgrade</code> directory does not exist, and the server does not have write permissions in <code>wp-content</code> to create it. This directory is used for plugin and theme updates. Please make sure the server has write permissions in <code>wp-content</code>.</p>",
        );
    }
    r
}

/// can_perform_loopback() for the response code, or the request's WP_Error.
fn loopback_status(response: std::result::Result<u16, TestError>) -> StatusMessage {
    match response {
        Err(e) => StatusMessage {
            status: "critical",
            message: format!(
                "The loopback request to your site failed, this means features relying on them are not currently working as expected.<br>Error: {} ({})",
                e.message, e.code
            ),
        },
        Ok(200) => StatusMessage {
            status: "good",
            message: "The loopback request to your site completed successfully.".into(),
        },
        Ok(code) => StatusMessage {
            status: "recommended",
            message: format!(
                "The loopback request returned an unexpected http status code, {code}, it was not possible to determine if this will prevent features from working as expected."
            ),
        },
    }
}

/// get_test_loopback_requests() for can_perform_loopback().
fn loopback_requests_result(check: &StatusMessage) -> Json {
    let mut r = result(
        "loopback_requests",
        "Your site can perform loopback requests",
        "good",
        "Performance",
        "<p>Loopback requests are used to run scheduled events, and are also used by the built-in editors for themes and plugins to verify code stability.</p>".into(),
        Some(String::new()),
    );
    set(&mut r, "status", check.status);
    if check.status != "good" {
        set(
            &mut r,
            "label",
            "Your site could not complete a loopback request",
        );
        append(&mut r, "description", &format!("<p>{}</p>", check.message));
    }
    r
}

/// wp_convert_hr_to_bytes( $value ).
fn convert_hr_to_bytes(value: &str) -> i64 {
    let value = value.trim().to_ascii_lowercase();
    let digits: String = value
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '-')
        .collect();
    let mut bytes: i64 = digits.parse().unwrap_or(0);
    if value.contains('g') {
        bytes = bytes.saturating_mul(1 << 30);
    } else if value.contains('m') {
        bytes = bytes.saturating_mul(1 << 20);
    } else if value.contains('k') {
        bytes = bytes.saturating_mul(1 << 10);
    }
    bytes.min(i64::MAX)
}

/// get_test_file_uploads() for `file_uploads`, `post_max_size` and
/// `upload_max_filesize` (in bytes).
fn file_uploads_result(file_uploads: bool, post_max_size: i64, upload_max_filesize: i64) -> Json {
    let mut r = result(
        "file_uploads",
        "Files can be uploaded",
        "good",
        "Performance",
        "<p>The <code>file_uploads</code> directive in <code>php.ini</code> determines if uploading files is allowed on your site.</p>".into(),
        Some(String::new()),
    );
    if !file_uploads {
        set(&mut r, "status", "critical");
        append(
            &mut r,
            "description",
            "<p><code>file_uploads</code> is set to <code>0</code>. You won't be able to upload files on your site.</p>",
        );
        return r;
    }
    if post_max_size < upload_max_filesize {
        set(
            &mut r,
            "label",
            "The \"post_max_size\" value is smaller than \"upload_max_filesize\"",
        );
        set(&mut r, "status", "recommended");
        if post_max_size == 0 {
            set(
                &mut r,
                "description",
                "<p>The setting for <code>post_max_size</code> is currently configured as 0, this could cause some problems when trying to upload files through plugin or theme features that rely on various upload methods. It is recommended to configure this setting to a fixed value, ideally matching the value of <code>upload_max_filesize</code>, as some upload methods read the value 0 as either unlimited, or disabled.</p>",
            );
        } else {
            set(
                &mut r,
                "description",
                "<p>The setting for <code>post_max_size</code> is smaller than <code>upload_max_filesize</code>, this could cause some problems when trying to upload files.</p>",
            );
        }
    }
    r
}

/// get_test_authorization_header() for the Basic credentials received.
fn authorization_header_result(credentials: Option<(&str, &str)>) -> Json {
    let mut r = result(
        "authorization_header",
        "The Authorization header is working as expected",
        "good",
        "Security",
        "<p>The Authorization header is used by third-party applications you have approved for this site. Without this header, those apps cannot connect to your site.</p>".into(),
        Some(String::new()),
    );
    match credentials {
        None => set(&mut r, "label", "The authorization header is missing"),
        Some((user, password)) if user != "user" || password != "pwd" => {
            set(&mut r, "label", "The authorization header is invalid")
        }
        Some(_) => return r,
    }
    set(&mut r, "status", "recommended");
    append(
        &mut r,
        "description",
        "<p>If you are still seeing this warning after having tried the actions below, you may need to contact your hosting provider for further assistance.</p>",
    );
    append(
        &mut r,
        "actions",
        &external(
            "https://developer.wordpress.org/rest-api/frequently-asked-questions/#why-is-authentication-not-working",
            "Learn how to configure the Authorization header.",
        ),
    );
    r
}

/// get_page_cache_headers()'s default table.
fn page_cache_headers() -> Vec<(&'static str, CacheHeaderCheck)> {
    fn check(f: fn(&str, i64) -> bool) -> CacheHeaderCheck {
        Some(f)
    }
    vec![
        (
            "cache-control",
            check(|v: &str, _| {
                v.match_indices("max-age=")
                    .any(|(i, m)| v[i + m.len()..].starts_with(|c: char| ('1'..='9').contains(&c)))
            }),
        ),
        (
            "expires",
            check(|v: &str, now| {
                httpdate::parse_http_date(v)
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .is_some_and(|d| d.as_secs() as i64 > now)
            }),
        ),
        (
            "age",
            check(|v: &str, _| v.trim().parse::<f64>().is_ok_and(|n| n > 0.0)),
        ),
        ("last-modified", None),
        ("etag", None),
        ("via", None),
        (
            "x-cache-enabled",
            check(|v: &str, _| v.eq_ignore_ascii_case("true")),
        ),
        (
            "x-cache-disabled",
            check(|v: &str, _| !v.eq_ignore_ascii_case("on")),
        ),
        ("cf-cache-status", check(cache_hit)),
        ("x-cache", check(cache_hit)),
        ("x-litespeed-cache", check(cache_hit)),
        (
            "x-srcache-store-status",
            check(|v: &str, _| v.eq_ignore_ascii_case("store")),
        ),
        ("x-srcache-fetch-status", check(cache_hit)),
        ("x-cache-status", check(cache_hit)),
        ("x-proxy-cache", check(cache_hit)),
        (
            "x-varnish",
            check(|v: &str, _| {
                let mut parts = v.splitn(2, ' ');
                let first = parts.next().unwrap_or_default();
                let rest = parts.next().unwrap_or_default();
                !first.is_empty()
                    && first.bytes().all(|b| b.is_ascii_digit())
                    && rest.starts_with(|c: char| c.is_ascii_digit())
            }),
        ),
    ]
}

/// get_page_cache_detail() over check_for_page_caching()'s array.
fn page_cache_detail(caching: &PageCaching, threshold: i64) -> PageCacheDetail {
    let mut timings = caching.response_timing.clone();
    timings.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
    let page_speed = timings.get(timings.len() / 2).copied().unwrap_or(0.0);
    let mut headers: Vec<String> = Vec::new();
    for set in &caching.page_caching_response_headers {
        for h in set {
            if !headers.contains(h) {
                headers.push(h.clone());
            }
        }
    }
    let has_page_caching = !headers.is_empty() || caching.advanced_cache_present;
    let status = if page_speed != 0.0 && page_speed < threshold as f64 {
        if has_page_caching { "good" } else { "recommended" }
    } else {
        "critical"
    };
    PageCacheDetail {
        status,
        advanced_cache_present: caching.advanced_cache_present,
        headers,
        response_time: page_speed,
    }
}

/// get_test_page_cache() for get_page_cache_detail().
fn page_cache_result(
    header_names: &[String],
    detail: &std::result::Result<PageCacheDetail, TestError>,
    threshold: i64,
) -> Json {
    let description = format!(
        "<p>Page cache enhances the speed and performance of your site by saving and serving static pages instead of calling for a page every time a user visits.</p><p>Page cache is detected by looking for an active page cache plugin as well as making three requests to the homepage and looking for one or more of the following HTTP client caching response headers:</p><code>{}.</code>",
        header_names.join("</code>, <code>")
    );
    let mut r = result(
        "page_cache",
        "",
        "good",
        "Performance",
        description,
        Some("<p><a href=\"https://developer.wordpress.org/advanced-administration/performance/optimization/#caching\" target=\"_blank\" rel=\"noreferrer\">Learn more about page cache<span class=\"screen-reader-text\"> (opens in a new tab)</span><span aria-hidden=\"true\" class=\"dashicons dashicons-external\"></span></a></p>".into()),
    );
    let detail = match detail {
        Err(e) => {
            set(&mut r, "label", "Unable to detect the presence of page cache");
            set(&mut r, "status", "recommended");
            let current = r["description"].as_str().unwrap_or_default().to_string();
            set(
                &mut r,
                "description",
                &format!(
                    "<p>Unable to detect page cache due to possible loopback request problem. Please verify that the loopback request test is passing. Error: {} (Code: {})</p>{current}",
                    e.message, e.code
                ),
            );
            return r;
        }
        Ok(d) => d,
    };
    set(&mut r, "status", detail.status);
    let label = match detail.status {
        "recommended" => "Page cache is not detected but the server response time is OK",
        "good" => "Page cache is detected and the server response time is good",
        _ if detail.headers.is_empty() && !detail.advanced_cache_present => {
            "Page cache is not detected and the server response time is slow"
        }
        _ => "Page cache is detected but the server response time is still slow",
    };
    set(&mut r, "label", label);
    let mut summary = Vec::new();
    if detail.response_time == 0.0 {
        summary.push("<span class=\"dashicons dashicons-dismiss\" aria-hidden=\"true\"></span> Server response time could not be determined. Verify that loopback requests are working.".to_string());
    } else {
        let (time, limit) = (
            number_format(detail.response_time),
            number_format(threshold as f64),
        );
        if detail.response_time < threshold as f64 {
            summary.push(format!("<span class=\"dashicons dashicons-yes-alt\" aria-hidden=\"true\"></span> Median server response time was {time} milliseconds. This is less than the recommended {limit} milliseconds threshold."));
        } else {
            summary.push(format!("<span class=\"dashicons dashicons-warning\" aria-hidden=\"true\"></span> Median server response time was {time} milliseconds. It should be less than the recommended {limit} milliseconds threshold."));
        }
        if detail.headers.is_empty() {
            summary.push("<span class=\"dashicons dashicons-warning\" aria-hidden=\"true\"></span> No client caching response headers were detected.".to_string());
        } else {
            let n = detail.headers.len();
            let count = if n == 1 {
                "There was 1 client caching response header detected:".to_string()
            } else {
                format!("There were {n} client caching response headers detected:")
            };
            summary.push(format!(
                "<span class=\"dashicons dashicons-yes-alt\" aria-hidden=\"true\"></span> {count} <code>{}</code>.",
                detail.headers.join("</code>, <code>")
            ));
        }
    }
    if detail.advanced_cache_present {
        summary.push("<span class=\"dashicons dashicons-yes-alt\" aria-hidden=\"true\"></span> A page cache plugin was detected.".to_string());
    } else if detail.headers.is_empty() {
        summary.push("<span class=\"dashicons dashicons-warning\" aria-hidden=\"true\"></span> A page cache plugin was not detected.".to_string());
    }
    append(
        &mut r,
        "description",
        &format!("<ul><li>{}</li></ul>", summary.join("</li><li>")),
    );
    r
}

/// get_test_opcode_cache() for whether the opcode cache is enabled.
fn opcode_cache_result(enabled: bool) -> Json {
    let mut r = result(
        "opcode_cache",
        "Opcode cache is enabled",
        "good",
        "Performance",
        "<p>Opcode cache improves PHP performance by storing precompiled script bytecode in memory, reducing the need for PHP to load and parse scripts on each request.</p>".into(),
        Some(external(
            "https://www.php.net/manual/en/book.opcache.php",
            "Learn more about OPcache.",
        )),
    );
    if !enabled {
        set(&mut r, "status", "recommended");
        set(&mut r, "label", "Opcode cache is not enabled");
        append(
            &mut r,
            "description",
            "<p>Enabling this cache can significantly improve the performance of your site.</p>",
        );
    }
    r
}

/// wp_get_https_detection_errors(): `pre_wp_get_https_detection_errors`,
/// else a real request of the HTTPS home URL (verified, then unverified)
/// whose response must be this site's HTML.
fn https_detection_errors(ctx: &mut Ctx) -> Result<Vec<(String, String)>> {
    if ctx
        .hooks()
        .has("pre_wp_get_https_detection_errors", None, None)
        .to_bool()
    {
        return Ok(oxipress_hooks::core_apis_compat::wp_get_https_detection_errors(ctx)
            .into_iter()
            .map(|(code, messages)| (code, messages.join(" ")))
            .collect());
    }
    // home_url( '/', 'https' ).
    let home = lossy(&crate::login::home_url(ctx, "/")?);
    let url = match home.strip_prefix("http://") {
        Some(rest) => format!("https://{rest}"),
        None => home,
    };
    let request = |ctx: &mut Ctx, sslverify: bool| {
        oxipress_http_client::wp_remote_request(
            ctx,
            &url,
            oxipress_http_client::RequestArgs {
                headers: vec![("Cache-Control".into(), "no-cache".into())],
                sslverify,
                ..Default::default()
            },
        )
    };
    let mut errors = Vec::new();
    let mut response = request(ctx, true);
    if response.is_err() {
        let unverified = request(ctx, false);
        if unverified.is_err() {
            errors.push((
                "https_request_failed".into(),
                "HTTPS request failed.".into(),
            ));
        } else {
            errors.push((
                "ssl_verification_failed".into(),
                "SSL verification failed.".into(),
            ));
        }
        response = unverified;
    }
    if let Ok(response) = response {
        if response.response.code != 200 {
            errors.push(("bad_response_code".into(), response.response.message.clone()));
        } else {
            let rest = page::rest_url_path(ctx, "")?;
            let html = String::from_utf8_lossy(&response.body);
            if oxipress_hooks::core_apis_compat::wp_is_local_html_output(&html, false, "", true, &rest)
                == Some(false)
            {
                errors.push((
                    "bad_response_source".into(),
                    "It looks like the response did not come from this site.".into(),
                ));
            }
        }
    }
    Ok(errors)
}

/// The test behind each `/wp-site-health/v1/tests/*` route and deprecated
/// Ajax action, run as the controller does (perform_test() is not applied).
pub fn async_test(ctx: &mut Ctx, check: &str) -> std::result::Result<Json, String> {
    let mut health = WpSiteHealth::new(ctx);
    match check {
        "loopback_requests" => health.get_test_loopback_requests(ctx),
        "https_status" => health.get_test_https_status(ctx),
        "authorization_header" => health.get_test_authorization_header(ctx),
        "dotorg_communication" => health.get_test_dotorg_communication(ctx),
        "background_updates" => health.get_test_background_updates(ctx),
        "page_cache" => health.get_test_page_cache(ctx),
        "is_in_debug_mode" => health.get_test_is_in_debug_mode(ctx),
        other => Err(format!("the Site Health {other} test")),
    }
}

/// The direct tests get_tests() lists, each run through perform_test();
/// `skip_cron` tests are left out of the cron run.
fn direct_tests(ctx: &mut Ctx, mut admin: Option<&mut Admin>, cron: bool) -> Result<Vec<Json>> {
    let tests = WpSiteHealth::get_tests(ctx)?;
    let mut health = WpSiteHealth::new(ctx);
    let mut out = Vec::new();
    if let Some(Json::Object(direct)) = tests.get("direct") {
        for test in direct.values() {
            if cron && test.get("skip_cron").is_some_and(|v| v.as_bool() == Some(true)) {
                continue;
            }
            let Some(name) = test.get("test").and_then(Json::as_str) else {
                continue;
            };
            if let Some(r) = health.run_named_test(ctx, admin.as_deref_mut(), name)? {
                out.push(r);
            }
        }
    }
    Ok(out)
}

/// WP_Site_Health::wp_cron_scheduled_check(): runs direct and async tests
/// (excluding skip_cron tests) and stores the status counts transient.
/// Set while `wp_cron_scheduled_check( false )` pre-flights the tests, so that
/// the dry run leaves no `theme_roots` write behind: PHP writes it only when
/// the event itself runs, after the cron lock and the reschedule.
#[derive(Debug, Default)]
pub struct DryRun(pub bool);

/// `WP_Site_Health::wp_cron_scheduled_check()`. With `run` false the direct
/// tests are pre-flighted only: the asynchronous tests, which make real
/// HTTP requests, run with the event itself.
pub fn wp_cron_scheduled_check(ctx: &mut Ctx, run: bool) -> Result<()> {
    ctx.theme_state().features.get_mut::<DryRun>().0 = !run;
    let result = scheduled_check(ctx, run);
    ctx.theme_state().features.get_mut::<DryRun>().0 = false;
    result
}

fn scheduled_check(ctx: &mut Ctx, run: bool) -> Result<()> {
    let mut results = direct_tests(ctx, None, true)?;
    if !run {
        return Ok(());
    }
    let mut tests = WpSiteHealth::get_tests(ctx)?;
    let mut health = WpSiteHealth::new(ctx);
    // Don't run https test on development environments.
    if health.is_development_environment(ctx)
        && let Some(Json::Object(a)) = tests.get_mut("async")
    {
        a.remove("https_status");
    }
    if let Some(Json::Object(asynchronous)) = tests.get("async") {
        for test in asynchronous.values() {
            if test.get("skip_cron").is_some_and(|v| v.as_bool() == Some(true)) {
                continue;
            }
            let direct = test.get("async_direct_test").and_then(Json::as_str);
            match direct.map(|name| health.run_named_test(ctx, None, name)) {
                Some(r) => {
                    if let Some(r) = r? {
                        results.push(r);
                    }
                }
                None => results.push(serde_json::json!({
                    "status": "recommended",
                    "label": "A test is unavailable",
                })),
            }
        }
    }
    let (mut good, mut recommended, mut critical) = (0usize, 0usize, 0usize);
    for r in &results {
        match r.get("status").and_then(Json::as_str) {
            Some("critical") => critical += 1,
            Some("recommended") => recommended += 1,
            _ => good += 1,
        }
    }
    let encoded =
        format!("{{\"good\":{good},\"recommended\":{recommended},\"critical\":{critical}}}");
    oxipress_options::transients::set(
        ctx,
        "health-check-site-status-result",
        Value::String(encoded.into_bytes()),
        &Value::Int(0),
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// WP_Site_Health::enqueue_scripts() on the site-health screen.
fn localize(ctx: &mut Ctx, admin: &mut Admin, status_tab: bool) -> Result<()> {
    let issues = match super::dashboard::site_health_counts(ctx).ok().flatten() {
        Some(map) if !map.is_empty() => Json::Object(map),
        _ => serde_json::json!({"good": 0, "recommended": 0, "critical": 0}),
    };
    let mut direct = Vec::new();
    let mut asynchronous = Vec::new();
    if status_tab {
        direct = direct_tests(ctx, Some(admin), false)?;
        let tests = WpSiteHealth::get_tests(ctx)?;
        if let Some(Json::Object(a)) = tests.get("async") {
            for test in a.values() {
                let mut m = Map::new();
                m.insert(
                    "test".into(),
                    test.get("test").cloned().unwrap_or(Json::Null),
                );
                m.insert(
                    "has_rest".into(),
                    Json::Bool(test.get("has_rest").and_then(Json::as_bool).unwrap_or(false)),
                );
                m.insert("completed".into(), Json::Bool(false));
                m.insert(
                    "headers".into(),
                    test.get("headers")
                        .cloned()
                        .unwrap_or(Json::Array(Vec::new())),
                );
                asynchronous.push(Json::Object(m));
            }
        }
    }
    let data = serde_json::json!({
        "screen": "site-health",
        "nonce": {
            "site_status": nonce(ctx, "health-check-site-status")?,
            "site_status_result": nonce(ctx, "health-check-site-status-result")?,
        },
        "site_status": {"direct": direct, "async": asynchronous, "issues": issues},
    });
    admin
        .scripts
        .localize_raw("site-health", "SiteHealth", &page::php_json(&data));
    Ok(())
}

fn get_text(request: &Request, name: &str) -> Option<Vec<u8>> {
    match request.get.get(&Key::from_bytes(name.as_bytes().to_vec())) {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

/// The screens this module serves.
pub const SCREENS: &[Screen] = &[Screen::get("site-health.php", |ctx, _, query| {
    serve(ctx, query)
})];

pub fn serve(ctx: &mut Ctx, query: &str) -> Result<Response> {
    let request = Request::parse(ctx, query)?;
    let mut admin = match super::screens::bootstrap(ctx, "site-health.php", "")? {
        Ok(admin) => admin,
        Err(denied) => return Ok(denied),
    };
    if let Some(Value::String(action)) = request.request_value("action")
        && action == b"update_https"
    {
        let location = crate::login::admin_url(ctx, "site-health.php?https_updated=0", "admin")?;
        let headers = page::response_headers(ctx, &admin)?;
        return crate::login::redirect(ctx, headers, location, 302);
    }
    let tab = get_text(&request, "tab");
    let current = tab.clone().unwrap_or_default();
    admin.title = format!(
        "Site Health - {}",
        if current == b"debug" {
            "Info"
        } else {
            "Status"
        }
    );
    if !admin.can(ctx, "view_site_health_checks")? {
        return super::screens::die(
            ctx,
            &admin,
            "Sorry, you are not allowed to access site health information.",
            None,
            403,
        );
    }
    admin.enqueue_style("site-health")?;
    admin.enqueue_script("site-health")?;
    // WP_Site_Health::get_instance().
    maybe_create_scheduled_event(ctx)?;
    admin.screen.add_help(("overview".into(), "Overview".into(), "<p>This screen allows you to obtain a health diagnosis of your site, and displays an overall rating of the status of your installation.</p><p>In the Status tab, you can see critical information about your Oxipress configuration, along with anything else that requires your attention.</p><p>In the Info tab, you will find all the details about the configuration of your Oxipress site, server, and database. There is also an export feature that allows you to copy all of the information about your site to the clipboard, to help solve problems on your site when obtaining support.</p>".into()));
    admin.screen.set_help_sidebar("<p><strong>For more information:</strong></p><p><a href=\"https://oxipress.github.io/\">Documentation on Site Health tool</a></p>".into());
    // check_wp_version_check_exists(): core hooks wp_version_check.
    if get_text(&request, "health-check-test-wp_version_check").is_some()
        && admin.can(ctx, "update_core")?
    {
        let headers = page::response_headers(ctx, &admin)?;
        return Ok(Response {
            status: 200,
            headers,
            body: b"yes".to_vec(),
        });
    }
    let status_tab = tab.as_ref().is_none_or(|t| t.is_empty());
    localize(ctx, &mut admin, status_tab)?;
    // WP_Site_Health::admin_body_class().
    admin.admin_body_class.push_str(" site-health");
    let mut tabs = String::new();
    for (slug, label) in [("", "Status"), ("debug", "Info")] {
        let path = if slug.is_empty() {
            "site-health.php?tab".to_string()
        } else {
            format!("site-health.php?tab={slug}")
        };
        let url = admin_link(ctx, &path)?;
        let active = if current == slug.as_bytes() {
            "active"
        } else {
            ""
        };
        tabs.push_str(&format!(
            "<a href=\"{url}\" class=\"health-check-tab {active}\">{label}</a>"
        ));
    }
    let notice = match get_text(&request, "https_updated") {
        None => String::new(),
        Some(v) if Value::String(v.clone()).to_bool() => "<div id=\"message\" class=\"notice notice-success is-dismissible\"><p>Site URLs switched to HTTPS.</p></div>".into(),
        Some(_) => "<div id=\"message\" class=\"notice notice-error is-dismissible\"><p>Site URLs could not be switched to HTTPS.</p></div>".into(),
    };
    let menu_html = super::menu::output(ctx, &mut admin)?;
    let mut body = page::header(ctx, &mut admin, &menu_html)?;
    body.extend(
        HEADER
            .replace("{{tabs}}", &tabs)
            .replace("{{notice}}", &notice)
            .into_bytes(),
    );
    if status_tab {
        body.extend(STATUS.as_bytes());
    } else if current == b"debug" {
        // WP_Site_Health::show_site_health_tab(): site-health-info.php.
        body.extend(info_tab(ctx, &admin)?.into_bytes());
    }
    body.extend(page::footer(ctx, &mut admin)?);
    let headers = page::response_headers(ctx, &admin)?;
    Ok(Response {
        status: 200,
        headers,
        body,
    })
}

/// Decode HTTP Basic credentials from the Authorization header
/// (`$_SERVER['PHP_AUTH_USER']` / `$_SERVER['PHP_AUTH_PW']`).
pub fn basic_auth_credentials(ctx: &Ctx) -> Option<(String, String)> {
    use oxipress_rest::RestContext as _;
    let value = String::from_utf8(ctx.request_header("authorization")?).ok()?;
    let encoded = value
        .strip_prefix("Basic ")
        .or_else(|| value.strip_prefix("basic "))?;
    let decoded = base64_decode(encoded.trim())?;
    let decoded = String::from_utf8(decoded).ok()?;
    let (user, password) = decoded.split_once(':')?;
    Some((user.to_string(), password.to_string()))
}

fn base64_decode(input: &str) -> Option<Vec<u8>> {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = Vec::new();
    let mut buffer = 0u32;
    let mut bits = 0;
    for byte in input.bytes() {
        if byte == b'=' {
            break;
        }
        let value = ALPHABET.iter().position(|b| *b == byte)? as u32;
        buffer = (buffer << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Some(out)
}

/// One WP_Debug_Data field: label, displayed value, the `debug` value the
/// clipboard text uses (already formatted as format() prints it), whether
/// it is private (left out of the clipboard) and whether its cell carries
/// the field name as a class (the directory sizes).
struct Field {
    name: String,
    label: String,
    value: String,
    debug: String,
    private: bool,
    size: bool,
}

fn field(name: &str, label: &str, value: impl Into<String>) -> Field {
    let value = value.into();
    Field {
        name: name.into(),
        label: label.into(),
        debug: debug_text(&value),
        value,
        private: false,
        size: false,
    }
}

fn field_debug(name: &str, label: &str, value: impl Into<String>, debug: &str) -> Field {
    Field {
        debug: debug_text(debug),
        ..field(name, label, value)
    }
}

fn private(name: &str, label: &str, value: impl Into<String>) -> Field {
    Field {
        private: true,
        ..field(name, label, value)
    }
}

/// format(): an empty value other than '0' prints as `undefined`.
fn debug_text(value: &str) -> String {
    if value.is_empty() {
        "undefined".into()
    } else {
        value.into()
    }
}

struct Section {
    key: &'static str,
    label: &'static str,
    show_count: bool,
    description: Option<String>,
    fields: Vec<Field>,
}

fn root() -> std::path::PathBuf {
    crate::login::INSTALL_ROOT
        .get()
        .cloned()
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_default())
}

fn path_text(path: &std::path::Path) -> String {
    path.to_string_lossy().into_owned()
}

/// wp_is_writable() for a directory.
fn writable(path: &std::path::Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_dir() && !m.permissions().readonly())
}

fn constant(ctx: &Ctx, name: &str) -> Option<crate::config::Constant> {
    ctx.wp_constants.get(name).cloned()
}

fn constant_text(value: &crate::config::Constant) -> String {
    match value {
        crate::config::Constant::Bool(true) => "1".into(),
        crate::config::Constant::Bool(false) => String::new(),
        crate::config::Constant::Integer(n) => n.to_string(),
        crate::config::Constant::String(s) => s.clone(),
    }
}

fn constant_bool(ctx: &Ctx, name: &str, default: bool) -> bool {
    constant(ctx, name).map_or(default, |c| c.to_bool())
}

fn single_column_or(ctx: &mut Ctx, sql: &str, default: &str) -> String {
    ctx.query_column(sql)
        .ok()
        .and_then(|rows| rows.into_iter().next())
        .map(|v| lossy(&v))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default.to_string())
}

/// `WP_Debug_Data::get_wp_core()`.
fn get_wp_core(ctx: &mut Ctx, admin: &Admin) -> Result<Section> {
    let permalink = lossy(&page::option_bytes(ctx, "permalink_structure")?);
    let registration = lossy(&page::option_bytes(ctx, "users_can_register")?);
    let blog_public = lossy(&page::option_bytes(ctx, "blog_public")?);
    let comment_status = lossy(&page::option_bytes(ctx, "default_comment_status")?);
    let locale = lossy(&page::option_bytes(ctx, "WPLANG")?);
    let locale = if locale.is_empty() {
        "en_US".to_string()
    } else {
        locale
    };
    let user_locale = match page::user_option(ctx, admin.user_id, "locale")? {
        Value::String(s) => lossy(&s),
        _ => String::new(),
    };
    let user_locale = if user_locale.is_empty() {
        locale.clone()
    } else {
        user_locale
    };
    // wp_timezone_string() (wp-includes/functions.php).
    let timezone = {
        let tz = lossy(&page::option_bytes(ctx, "timezone_string")?);
        if !tz.is_empty() {
            tz
        } else {
            let offset = option(ctx, "gmt_offset")?.to_float();
            let hours = offset.trunc() as i64;
            let minutes = offset - (hours as f64);
            let sign = if offset < 0.0 { '-' } else { '+' };
            let abs_hour = hours.unsigned_abs();
            let abs_mins = (minutes * 60.0).abs().trunc() as u64;
            format!("{sign}{abs_hour:02}:{abs_mins:02}")
        }
    };
    let home = lossy(&page::option_bytes(ctx, "home")?);
    let siteurl = lossy(&page::option_bytes(ctx, "siteurl")?);
    let user_count = match option(ctx, "user_count")? {
        Value::Bool(false) => "-1".to_string(),
        other => other.to_int().to_string(),
    };
    let flag = |v: &str| {
        if Value::String(v.as_bytes().to_vec()).to_bool() {
            "Yes"
        } else {
            "No"
        }
    };
    let env_type = environment_type(ctx);
    // WordPress features requiring processing: a real GET of
    // https://wordpress.org through the binary's HTTP client.
    let dotorg = match oxipress_http_client::wp_remote_get(
        ctx,
        "https://wordpress.org",
        oxipress_http_client::RequestArgs {
            timeout: Some(10.0),
            ..Default::default()
        },
    ) {
        Ok(_) => field_debug(
            "dotorg_communication",
            "Communication with WordPress.org",
            "WordPress.org is reachable",
            "true",
        ),
        Err(e) => field_debug(
            "dotorg_communication",
            "Communication with WordPress.org",
            format!(
                "Unable to reach WordPress.org at {}: {}",
                gethostbyname("wordpress.org"),
                e.message
            ),
            &e.message,
        ),
    };
    Ok(Section {
        key: "wp-core",
        label: "Oxipress",
        show_count: false,
        description: None,
        fields: vec![
            field_debug("version", "Version", "7.1.5", "7.1.5"),
            field("site_language", "Site Language", locale),
            field("user_language", "User Language", user_locale),
            field("timezone", "Timezone", timezone),
            private("home_url", "Home URL", home),
            private("site_url", "Site URL", siteurl),
            field_debug(
                "permalink",
                "Permalink structure",
                if permalink.is_empty() {
                    "No permalink structure set".to_string()
                } else {
                    permalink.clone()
                },
                &permalink,
            ),
            field_debug("https_status", "Is this site using HTTPS?", "No", "false"),
            field_debug("multisite", "Is this a multisite?", "No", "false"),
            field_debug(
                "user_registration",
                "Can anyone register on this site?",
                flag(&registration),
                &registration,
            ),
            field_debug(
                "blog_public",
                "Is this site discouraging search engines?",
                if flag(&blog_public) == "Yes" {
                    "No"
                } else {
                    "Yes"
                },
                &blog_public,
            ),
            field_debug(
                "default_comment_status",
                "Default comment status",
                if comment_status == "open" {
                    "Open"
                } else {
                    "Closed"
                },
                &comment_status,
            ),
            field_debug(
                "environment_type",
                "Environment type",
                env_type.clone(),
                &env_type,
            ),
            field("user_count", "User count", user_count),
            dotorg,
        ],
    })
}

/// `WP_Debug_Data::get_wp_paths_sizes()`: locations, with the sizes left
/// loading for the directory-sizes request.
fn get_wp_paths_sizes() -> Section {
    let root = root();
    let content = root.join("wp-content");
    let loading = |name: &str, label: &str| Field {
        size: true,
        ..field_debug(name, label, "Loading&hellip;", "loading...")
    };
    Section {
        key: "wp-paths-sizes",
        label: "Directories and Sizes",
        show_count: false,
        description: None,
        fields: vec![
            field(
                "wordpress_path",
                "Oxipress directory location",
                path_text(&root),
            ),
            loading("wordpress_size", "Oxipress directory size"),
            field(
                "uploads_path",
                "Uploads directory location",
                path_text(&content.join("uploads")),
            ),
            loading("uploads_size", "Uploads directory size"),
            field(
                "themes_path",
                "Themes directory location",
                path_text(&content.join("themes")),
            ),
            loading("themes_size", "Themes directory size"),
            field(
                "plugins_path",
                "Plugins directory location",
                path_text(&content.join("plugins")),
            ),
            loading("plugins_size", "Plugins directory size"),
            field(
                "fonts_path",
                "Fonts directory location",
                path_text(&content.join("uploads").join("fonts")),
            ),
            loading("fonts_size", "Fonts directory size"),
            loading("database_size", "Database size"),
            loading("total_size", "Total installation size"),
        ],
    }
}

/// `WP_Debug_Data::get_wp_active_theme()`.
fn get_wp_active_theme(ctx: &mut Ctx) -> Result<Section> {
    let themes = super::themes::installed(ctx)?;
    let stylesheet = lossy(&page::option_bytes(ctx, "stylesheet")?);
    let template = lossy(&page::option_bytes(ctx, "template")?);
    let header = |t: &super::themes::Installed, h: &str| super::themes::file_header(t, h);
    let is_child = !template.is_empty() && template != stylesheet;
    let parent_display = if is_child {
        themes
            .iter()
            .find(|t| t.stylesheet == template)
            .map(|p| format!("{} ({})", header(p, "Name"), p.stylesheet))
            .unwrap_or_else(|| template.clone())
    } else {
        "None".to_string()
    };
    let parent_debug = if is_child {
        parent_display.as_str()
    } else {
        "none"
    };
    let active_section = if let Some(active) = themes.iter().find(|t| t.stylesheet == stylesheet) {
        // $_wp_theme_features in registration order: core's, then the theme's.
        let features = if let Some(bundled) = active.bundled {
            let mut f = vec![
                "core-block-patterns",
                "post-thumbnails",
                "responsive-embeds",
                "editor-styles",
                "html5",
                "automatic-feed-links",
                "widgets-block-editor",
                "block-templates",
            ];
            if bundled.post_formats.is_some() {
                f.push("post-formats");
            }
            if !bundled.editor_styles.is_empty() {
                f.push("editor-style");
            }
            f
        } else {
            vec![
                "core-block-patterns",
                "automatic-feed-links",
                "title-tag",
                "post-thumbnails",
                "html5",
                "responsive-embeds",
                "widgets",
                "widgets-block-editor",
            ]
        };
        let uri = header(active, "AuthorURI");
        let theme_path = root()
            .join("wp-content")
            .join("themes")
            .join(active.stylesheet);
        let version = header(active, "Version");
        let author = header(active, "Author");
        Section {
            key: "wp-active-theme",
            label: "Active Theme",
            show_count: false,
            description: None,
            fields: vec![
                field(
                    "name",
                    "Name",
                    format!("{} ({})", header(active, "Name"), active.stylesheet),
                ),
                field_debug("version", "Version", version.clone(), &version),
                field("author", "Author", author),
                field_debug(
                    "author_website",
                    "Author website",
                    if uri.is_empty() {
                        "Undefined".to_string()
                    } else {
                        uri.clone()
                    },
                    if uri.is_empty() { "(undefined)" } else { &uri },
                ),
                field_debug(
                    "parent_theme",
                    "Parent theme",
                    parent_display.clone(),
                    parent_debug,
                ),
                field("theme_features", "Theme features", features.join(", ")),
                field(
                    "theme_path",
                    "Theme directory location",
                    path_text(&theme_path),
                ),
            ],
        }
    } else {
        let theme_path = root().join("wp-content").join("themes").join(&stylesheet);
        Section {
            key: "wp-active-theme",
            label: "Active Theme",
            show_count: false,
            description: None,
            fields: vec![
                field(
                    "name",
                    "Name",
                    if stylesheet.is_empty() {
                        "None".to_string()
                    } else {
                        format!("{stylesheet} (not compiled into Oxipress)")
                    },
                ),
                field_debug("version", "Version", "Undefined", "undefined"),
                field("author", "Author", "Undefined"),
                field_debug(
                    "author_website",
                    "Author website",
                    "Undefined",
                    "(undefined)",
                ),
                field_debug(
                    "parent_theme",
                    "Parent theme",
                    parent_display.clone(),
                    parent_debug,
                ),
                field("theme_features", "Theme features", "None"),
                field(
                    "theme_path",
                    "Theme directory location",
                    path_text(&theme_path),
                ),
            ],
        }
    };
    Ok(active_section)
}

/// `WP_Debug_Data::get_wp_parent_theme()`: no fields unless the active
/// theme is a child theme.
fn get_wp_parent_theme(ctx: &mut Ctx) -> Result<Section> {
    let themes = super::themes::installed(ctx)?;
    let stylesheet = lossy(&page::option_bytes(ctx, "stylesheet")?);
    let template = lossy(&page::option_bytes(ctx, "template")?);
    let mut fields = Vec::new();
    if !template.is_empty()
        && template != stylesheet
        && let Some(parent) = themes.iter().find(|t| t.stylesheet == template)
    {
        let header = |h: &str| super::themes::file_header(parent, h);
        let version = header("Version");
        let uri = header("AuthorURI");
        fields = vec![
            field(
                "name",
                "Name",
                format!("{} ({})", header("Name"), parent.stylesheet),
            ),
            field_debug("version", "Version", version.clone(), &version),
            field("author", "Author", header("Author")),
            field_debug(
                "author_website",
                "Author website",
                if uri.is_empty() {
                    "Undefined".to_string()
                } else {
                    uri.clone()
                },
                if uri.is_empty() { "(undefined)" } else { &uri },
            ),
            field(
                "theme_path",
                "Theme directory location",
                path_text(&root().join("wp-content").join("themes").join(parent.stylesheet)),
            ),
        ];
    }
    Ok(Section {
        key: "wp-parent-theme",
        label: "Parent Theme",
        show_count: false,
        description: None,
        fields,
    })
}

/// `WP_Debug_Data::get_wp_themes_inactive()`: every theme but the active one.
fn get_wp_themes_inactive(ctx: &mut Ctx) -> Result<Section> {
    let themes = super::themes::installed(ctx)?;
    let stylesheet = lossy(&page::option_bytes(ctx, "stylesheet")?);
    let header = |t: &super::themes::Installed, h: &str| super::themes::file_header(t, h);
    let mut inactive = Vec::new();
    for theme in themes.iter().filter(|t| t.stylesheet != stylesheet) {
        let (name, version, author) = (
            header(theme, "Name"),
            header(theme, "Version"),
            header(theme, "Author"),
        );
        let (value, debug) = match (version.is_empty(), author.is_empty()) {
            (false, false) => (
                format!("Version {version} by {author}"),
                format!("version: {version}, author: {author}"),
            ),
            (false, true) => (
                format!("Version {version}"),
                format!("author: (undefined), version: {version}"),
            ),
            (true, false) => (
                format!("By {author}"),
                format!("author: {author}, version: (undefined)"),
            ),
            (true, true) => (
                "No version or author information is available.".into(),
                "undefined".into(),
            ),
        };
        inactive.push(Field {
            name: name.clone(),
            label: format!("{name} ({})", theme.stylesheet),
            value,
            debug,
            private: false,
            size: false,
        });
    }
    Ok(Section {
        key: "wp-themes-inactive",
        label: "Inactive Themes",
        show_count: true,
        description: None,
        fields: inactive,
    })
}

/// `WP_Debug_Data::get_wp_media()`: the runtime's compiled-in image editor
/// and upload limit.
fn get_wp_media() -> Section {
    Section {
        key: "wp-media",
        label: "Media Handling",
        show_count: false,
        description: None,
        fields: vec![
            field(
                "image_editor",
                "Active editor",
                "oxipress image processing (compiled in)",
            ),
            field("file_uploads", "File uploads", "Enabled"),
            field("max_effective_size", "Max effective file size", "2 MB"),
        ],
    }
}

/// `WP_Debug_Data::get_wp_server()`: the binary's platform and server; there
/// is no PHP interpreter to describe.
fn get_wp_server() -> Section {
    let os = format!("{} {}", std::env::consts::OS, std::env::consts::ARCH);
    Section {
        key: "wp-server",
        label: "Server",
        show_count: false,
        description: Some("The options shown below relate to your server setup. If changes are required, you may need your web host&#8217;s assistance.".into()),
        fields: vec![
            field("server_architecture", "Server architecture", os),
            field("httpd_software", "Web server", format!("oxipress/{}", env!("CARGO_PKG_VERSION"))),
            field("php_version", "PHP version", "Not applicable (compiled Rust)"),
        ],
    }
}

/// `WP_Debug_Data::get_mysql_var( $mysql_var )`: the `Value` column of
/// `SHOW VARIABLES LIKE %s`, or None (null) when the server has no such
/// variable (SQLite and PostgreSQL have no MySQL variables).
pub fn get_mysql_var(ctx: &mut Ctx, mysql_var: &str) -> Option<String> {
    let quoted = mysql_var.replace('\\', "\\\\").replace('\'', "\\'");
    let rows = ctx
        .query_rows(&format!("SHOW VARIABLES LIKE '{quoted}'"))
        .ok()?;
    let row = rows.first()?;
    Some(lossy(&oxipress_feeds::content::field(row, "Value")))
}

/// `WP_Debug_Data::get_wp_database()` for the connected database.
fn get_wp_database(ctx: &mut Ctx) -> Section {
    let server = single_column_or(ctx, "SELECT VERSION()", "Unknown");
    let charset = single_column_or(ctx, "SELECT @@character_set_connection", "utf8mb4");
    let collate = single_column_or(ctx, "SELECT @@collation_connection", "");
    let user = single_column_or(ctx, "SELECT SUBSTRING_INDEX(CURRENT_USER(), '@', 1)", "");
    let name = single_column_or(ctx, "SELECT DATABASE()", "");
    let packet = get_mysql_var(ctx, "max_allowed_packet").unwrap_or_default();
    let connections = get_mysql_var(ctx, "max_connections").unwrap_or_default();
    let prefix = ctx.table_prefix();
    Section {
        key: "wp-database",
        label: "Database",
        show_count: false,
        description: None,
        fields: vec![
            field("extension", "Database Extension", "oxipress-db"),
            field("server_version", "Server version", server),
            field(
                "client_version",
                "Client version",
                format!("oxipress {}", env!("CARGO_PKG_VERSION")),
            ),
            private("database_user", "Database username", user),
            private("database_host", "Database host", "127.0.0.1"),
            private("database_name", "Database name", name),
            private("database_prefix", "Table prefix", prefix),
            private("database_charset", "Database charset", charset),
            private("database_collate", "Database collation", collate),
            field("max_allowed_packet", "Max allowed packet size", packet),
            field("max_connections", "Max connections number", connections),
        ],
    }
}

/// `WP_Debug_Data::get_wp_constants()` from the configured constants.
fn get_wp_constants(ctx: &mut Ctx) -> Section {
    let root = root();
    let defined = |ctx: &Ctx, name: &str| constant(ctx, name).map(|c| constant_text(&c));
    let on_off = |b: bool| if b { "Enabled" } else { "Disabled" };
    let tri = |ctx: &Ctx, name: &str| match constant(ctx, name) {
        Some(c) => (
            on_off(c.to_bool()).to_string(),
            if c.to_bool() { "true" } else { "false" }.to_string(),
        ),
        None => ("Undefined".into(), "undefined".into()),
    };
    let home = defined(ctx, "WP_HOME");
    let siteurl = defined(ctx, "WP_SITEURL");
    let debug = constant_bool(ctx, "WP_DEBUG", false);
    let display = constant_bool(ctx, "WP_DEBUG_DISPLAY", true);
    let log = constant(ctx, "WP_DEBUG_LOG");
    let log_value = match &log {
        Some(crate::config::Constant::String(s)) => s.clone(),
        Some(c) if c.to_bool() => "Enabled".into(),
        _ => "Disabled".into(),
    };
    let script_debug = constant_bool(ctx, "SCRIPT_DEBUG", false);
    let cache = constant_bool(ctx, "WP_CACHE", false);
    let (concat, concat_debug) = tri(ctx, "CONCATENATE_SCRIPTS");
    let (compress, compress_debug) = tri(ctx, "COMPRESS_SCRIPTS");
    let (css, css_debug) = tri(ctx, "COMPRESS_CSS");
    let (env_value, env_debug) = match defined(ctx, "WP_ENVIRONMENT_TYPE") {
        Some(v) if v.is_empty() => ("Empty value".to_string(), v),
        Some(v) => (v.clone(), v),
        None => ("Undefined".into(), "undefined".into()),
    };
    let mode = defined(ctx, "WP_DEVELOPMENT_MODE").unwrap_or_default();
    // DB_CHARSET: oxipress's `[database] charset`, the connection's character set.
    let charset = single_column_or(ctx, "SELECT @@character_set_client", "utf8mb4");
    // DB_COLLATE: oxipress's `[database]` names no collation, which uses the
    // charset's default, as WordPress does for DB_COLLATE ''.
    let (collate, collate_debug) = match defined(ctx, "DB_COLLATE").or(Some(String::new())) {
        Some(v) if v.is_empty() => ("Empty value".to_string(), v),
        Some(v) => (v.clone(), v),
        None => ("Undefined".into(), "undefined".into()),
    };
    let trash = defined(ctx, "EMPTY_TRASH_DAYS").unwrap_or_else(|| "30".into());
    let bool_debug = |b: bool| if b { "true" } else { "false" };
    let content = path_text(&root.join("wp-content"));
    Section {
        key: "wp-constants",
        label: "Oxipress Constants",
        show_count: false,
        description: Some("These settings alter where and how parts of Oxipress are loaded.".into()),
        fields: vec![
            private("ABSPATH", "ABSPATH", format!("{}/", path_text(&root))),
            field_debug(
                "WP_HOME",
                "WP_HOME",
                home.clone().unwrap_or_else(|| "Undefined".into()),
                &home.unwrap_or_else(|| "undefined".into()),
            ),
            field_debug(
                "WP_SITEURL",
                "WP_SITEURL",
                siteurl.clone().unwrap_or_else(|| "Undefined".into()),
                &siteurl.unwrap_or_else(|| "undefined".into()),
            ),
            field("WP_CONTENT_DIR", "WP_CONTENT_DIR", content.clone()),
            field(
                "WP_PLUGIN_DIR",
                "WP_PLUGIN_DIR",
                format!("{content}/plugins"),
            ),
            // Memory limits are PHP settings (compared as runtime facts).
            field("WP_MEMORY_LIMIT", "WP_MEMORY_LIMIT", "Not applicable"),
            field(
                "WP_MAX_MEMORY_LIMIT",
                "WP_MAX_MEMORY_LIMIT",
                "Not applicable",
            ),
            field_debug("WP_DEBUG", "WP_DEBUG", on_off(debug), bool_debug(debug)),
            field_debug(
                "WP_DEBUG_DISPLAY",
                "WP_DEBUG_DISPLAY",
                on_off(display),
                bool_debug(display),
            ),
            field_debug(
                "WP_DEBUG_LOG",
                "WP_DEBUG_LOG",
                log_value,
                &match &log {
                    Some(crate::config::Constant::String(s)) => s.clone(),
                    Some(c) => bool_debug(c.to_bool()).into(),
                    None => "false".into(),
                },
            ),
            field_debug(
                "SCRIPT_DEBUG",
                "SCRIPT_DEBUG",
                on_off(script_debug),
                bool_debug(script_debug),
            ),
            field_debug("WP_CACHE", "WP_CACHE", on_off(cache), bool_debug(cache)),
            field_debug(
                "CONCATENATE_SCRIPTS",
                "CONCATENATE_SCRIPTS",
                concat,
                &concat_debug,
            ),
            field_debug(
                "COMPRESS_SCRIPTS",
                "COMPRESS_SCRIPTS",
                compress,
                &compress_debug,
            ),
            field_debug("COMPRESS_CSS", "COMPRESS_CSS", css, &css_debug),
            field_debug(
                "WP_ENVIRONMENT_TYPE",
                "WP_ENVIRONMENT_TYPE",
                env_value,
                &env_debug,
            ),
            field_debug(
                "WP_DEVELOPMENT_MODE",
                "WP_DEVELOPMENT_MODE",
                if mode.is_empty() {
                    "Disabled".to_string()
                } else {
                    mode.clone()
                },
                &mode,
            ),
            field_debug("DB_CHARSET", "DB_CHARSET", charset.clone(), &charset),
            field_debug("DB_COLLATE", "DB_COLLATE", collate, &collate_debug),
            field_debug(
                "EMPTY_TRASH_DAYS",
                "EMPTY_TRASH_DAYS",
                if trash.is_empty() || trash == "0" {
                    "Empty value".to_string()
                } else {
                    trash.clone()
                },
                &trash,
            ),
        ],
    }
}

/// `WP_Debug_Data::get_wp_filesystem()`.
fn get_wp_filesystem() -> Section {
    let root = root();
    let content = super::content_dir(&root);
    let state = |p: &std::path::Path| {
        if writable(p) {
            ("Writable", "writable")
        } else {
            ("Not writable", "not writable")
        }
    };
    let row = |name: &str, label: &str, p: &std::path::Path| {
        let (v, d) = state(p);
        field_debug(name, label, v, d)
    };
    let uploads = super::content_subdir(&root, "uploads");
    let plugins = super::content_subdir(&root, "plugins");
    let themes = super::content_subdir(&root, "themes");
    let fonts = uploads.join("fonts");
    let mut fields = vec![
        row("wordpress", "The main Oxipress directory", &root),
        row("wp-content", "The wp-content directory", &content),
        row("uploads", "The uploads directory", &uploads),
        row("plugins", "The plugins directory", &plugins),
        row("themes", "The themes directory", &themes),
        if fonts.exists() {
            row("fonts", "The fonts directory", &fonts)
        } else {
            field_debug(
                "fonts",
                "The fonts directory",
                "Does not exist",
                "does not exist",
            )
        },
    ];
    let mu = content.join("mu-plugins");
    if mu.is_dir() {
        fields.push(row("mu-plugins", "The must use plugins directory", &mu));
    }
    Section {
        key: "wp-filesystem",
        label: "Filesystem Permissions",
        show_count: false,
        description: Some(
            "Shows whether Oxipress is able to write to the directories it needs access to.".into(),
        ),
        fields,
    }
}

/// WP_Debug_Data::format( $info, 'debug' ).
fn clipboard(sections: &[Section]) -> String {
    let mut out = String::from("`\n");
    for s in sections.iter().filter(|s| !s.fields.is_empty()) {
        let count = if s.show_count {
            format!(" ({})", s.fields.len())
        } else {
            String::new()
        };
        out.push_str(&format!("### {}{count} ###\n\n", s.key));
        for f in s.fields.iter().filter(|f| !f.private) {
            out.push_str(&format!("{}: {}\n", f.name, f.debug));
        }
        out.push('\n');
    }
    out.push('`');
    out
}

/// `WP_Debug_Data::debug_data()`: the Info tab's sections in WordPress's
/// order. The plugin and drop-in sections are left out: the runtime loads
/// no drop-ins or must-use plugins, and its plugins are compiled in. The
/// `debug_information` filter is not applied to these native sections.
fn debug_data(ctx: &mut Ctx, admin: &Admin) -> Result<Vec<Section>> {
    Ok(vec![
        get_wp_core(ctx, admin)?,
        get_wp_paths_sizes(),
        get_wp_active_theme(ctx)?,
        get_wp_parent_theme(ctx)?,
        get_wp_themes_inactive(ctx)?,
        get_wp_media(),
        get_wp_server(),
        get_wp_database(ctx),
        get_wp_constants(ctx),
        get_wp_filesystem(),
    ])
}

/// site-health-info.php.
fn info_tab(ctx: &mut Ctx, admin: &Admin) -> Result<String> {
    // WP_Debug_Data::check_for_updates().
    super::screens::wp_version_check(ctx, false)?;
    let sections = debug_data(ctx, admin)?;
    let status = admin_link(ctx, "site-health.php")?;
    let copy = page::esc_attr(ctx, clipboard(&sections).as_bytes())?;
    let mut out = format!(
        "\n\n<div class=\"notice notice-error hide-if-js\"><p>The Site Health check requires JavaScript.</p></div>\n<div class=\"health-check-body health-check-debug-tab hide-if-no-js\">\n\t\n\t<h2>\n\t\tSite Health Info\t</h2>\n\n\t<p>\n\t\tThis page can show you every detail about the configuration of your Oxipress website. For any improvements that could be made, see the <a href=\"{status}\">Site Health Status</a> page.\t</p>\n\t<p>\n\t\tIf you want to export a handy list of all the information on this page, you can use the button below to copy it to the clipboard. You can then paste it in a text file and save it to your device, or paste it in an email exchange with a support engineer or theme/plugin developer for example.\t</p>\n\n\t<div class=\"site-health-copy-buttons\">\n\t\t<div class=\"copy-button-wrapper\">\n\t\t\t<button type=\"button\" class=\"button copy-button\" data-clipboard-text=\"{copy}\">\n\t\t\t\tCopy site info to clipboard\t\t\t</button>\n\t\t\t<span class=\"success hidden\" aria-hidden=\"true\">Copied!</span>\n\t\t</div>\n\t</div>\n\n\t<div id=\"health-check-debug\" class=\"health-check-accordion\">\n\n\t\t"
    );
    for s in sections.iter().filter(|s| !s.fields.is_empty()) {
        let count = if s.show_count {
            format!("({})", s.fields.len())
        } else {
            String::new()
        };
        let spinner = if s.key == "wp-paths-sizes" {
            "\t<span class=\"health-check-wp-paths-sizes spinner\"></span>\n\t\t\t\t\t\t\t\t\t\t\t"
        } else {
            "\t\t\t\t\t"
        };
        let description = s
            .description
            .as_ref()
            .map_or("\t\t\t\t".to_string(), |d| format!("<p>{d}</p>"));
        let key = s.key;
        let label = page::esc_html(ctx, s.label.as_bytes())?;
        out.push_str(&format!("\t\t\t<h3 class=\"health-check-accordion-heading\">\n\t\t\t\t<button id=\"health-check-section-{key}\" aria-expanded=\"false\" class=\"health-check-accordion-trigger\" aria-controls=\"health-check-accordion-block-{key}\" type=\"button\">\n\t\t\t\t\t<span class=\"title\">\n\t\t\t\t\t\t{label}\t\t\t\t\t\t{count}\t\t\t\t\t</span>\n\t\t\t\t\t{spinner}\t\t\t\t\t<span class=\"icon\"></span>\n\t\t\t\t</button>\n\t\t\t</h3>\n\n\t\t\t<div id=\"health-check-accordion-block-{key}\" class=\"health-check-accordion-panel\" hidden=\"hidden\">\n\t\t\t\t{description}\t\t\t\t<table class=\"widefat striped health-check-table\">\n\t\t\t\t\t<tbody>\n\t\t\t\t\t"));
        for f in &s.fields {
            let label = page::esc_html(ctx, f.label.as_bytes())?;
            let value = page::esc_html(ctx, f.value.as_bytes())?;
            if f.size {
                out.push_str(&format!(
                    "<tr><th scope=\"row\">{label}</th><td class=\"{}\">{value}</td></tr>",
                    f.name
                ));
            } else {
                out.push_str(&format!(
                    "<tr><th scope=\"row\">{label}</th><td>{value}</td></tr>"
                ));
            }
        }
        out.push_str("\t\t\t\t\t</tbody>\n\t\t\t\t</table>\n\t\t\t</div>\n\t\t");
    }
    out.push_str("\t</div>\n</div>\n\n");
    Ok(out)
}

/// size_format( $bytes, 2 ).
fn size_format_2(bytes: i64) -> String {
    for (unit, mag) in [
        ("TB", 1i64 << 40),
        ("GB", 1 << 30),
        ("MB", 1 << 20),
        ("KB", 1 << 10),
        ("B", 1),
    ] {
        if bytes >= mag {
            let value = bytes as f64 / mag as f64;
            let fixed = format!("{value:.2}");
            let (int, frac) = fixed.split_once('.').unwrap_or((&fixed, "00"));
            let mut grouped = String::new();
            for (i, c) in int.chars().enumerate() {
                if i > 0 && (int.len() - i).is_multiple_of(3) {
                    grouped.push(',');
                }
                grouped.push(c);
            }
            return format!("{grouped}.{frac} {unit}");
        }
    }
    // size_format( 0, 2 ): number_format_i18n( 0, 2 ) . ' B'.
    "0.00 B".into()
}

/// recurse_dirsize(): Some(Some(size)), Some(None) on timeout, None when the
/// directory cannot be read (or is excluded).
fn recurse_dirsize(
    directory: &str,
    exclude: &[String],
    started: std::time::Instant,
    budget: f64,
    cache: &mut PhpArray,
) -> Option<Option<i64>> {
    let directory = directory.trim_end_matches('/');
    if let Some(Value::Int(n)) = cache
        .get(&Key::from_bytes(directory.as_bytes().to_vec()))
        .cloned()
    {
        return Some(Some(n));
    }
    let path = std::path::Path::new(directory);
    if !path.is_dir() {
        return None;
    }
    let Ok(entries) = std::fs::read_dir(path) else {
        return None;
    };
    if exclude.iter().any(|e| e == directory) {
        return None;
    }
    let mut size: Option<i64> = Some(0);
    for entry in entries.flatten() {
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        // is_file() / is_dir() follow symbolic links, as PHP's do.
        let Ok(mut kind) = entry.file_type() else {
            continue;
        };
        let mut len = None;
        if kind.is_symlink() {
            match std::fs::metadata(entry.path()) {
                Ok(meta) => {
                    kind = meta.file_type();
                    len = Some(meta.len());
                }
                Err(_) => continue,
            }
        }
        if kind.is_file() {
            let len = match len {
                Some(len) => len,
                None => entry.metadata().map(|m| m.len()).unwrap_or(0),
            };
            if let Some(s) = size.as_mut() {
                *s += len as i64;
            }
        } else if kind.is_dir() {
            let child = format!("{directory}/{name}");
            if let Some(Some(inner)) = recurse_dirsize(&child, exclude, started, budget, cache)
                && inner > 0
                && let Some(s) = size.as_mut()
            {
                *s += inner;
            }
        }
        if started.elapsed().as_secs_f64() > budget {
            size = None;
            break;
        }
    }
    cache.insert(
        Key::from_bytes(directory.as_bytes().to_vec()),
        size.map_or(Value::Null, Value::Int),
    );
    Some(size)
}

/// WP_Debug_Data::get_sizes() over oxipress's install, then
/// WP_REST_Site_Health_Controller::get_directory_sizes()'s shaping. Err(sizes)
/// when the total is not available.
pub fn directory_sizes(
    ctx: &mut Ctx,
) -> std::result::Result<std::result::Result<Json, Json>, String> {
    let started = std::time::Instant::now();
    // max_execution_time 30 (the default), less two seconds.
    let budget = 28.0;
    let root_path = root();
    let root = path_text(&root_path);
    let themes = path_text(&super::content_subdir(&root_path, "themes"));
    let plugins = path_text(&super::content_subdir(&root_path, "plugins"));
    let uploads = path_text(&super::content_subdir(&root_path, "uploads"));
    let fonts = format!("{uploads}/fonts");
    let paths = [
        ("wordpress_size", root.clone()),
        ("themes_size", themes),
        ("plugins_size", plugins),
        ("uploads_size", uploads),
        ("fonts_size", fonts),
    ];
    let exclude: Vec<String> = paths.iter().skip(1).map(|(_, p)| p.clone()).collect();
    let mut total: Option<i64> = Some(0);
    let mut out = Map::new();
    out.insert("raw".into(), Json::from(0));
    for (name, path) in &paths {
        if !std::path::Path::new(path).is_dir() {
            out.insert((*name).into(), serde_json::json!({"size": "The directory does not exist.", "debug": "directory not found"}));
            continue;
        }
        // Each top-level call reads and saves the dirsize_cache transient.
        let mut cache =
            match oxipress_options::transients::get(ctx, "dirsize_cache").map_err(|e| e.to_string())? {
                Value::Array(a) => a,
                _ => PhpArray::new(),
            };
        let excluded: &[String] = if *name == "wordpress_size" {
            &exclude
        } else {
            &[]
        };
        let size = if started.elapsed().as_secs_f64() < budget {
            recurse_dirsize(path, excluded, started, budget, &mut cache)
        } else {
            Some(None)
        };
        oxipress_options::transients::set(
            ctx,
            "dirsize_cache",
            Value::Array(cache),
            &Value::Int(10 * 365 * 86_400),
        )
        .map_err(|e| e.to_string())?;
        let entry = match size {
            None => {
                total = None;
                serde_json::json!({"size": "The size cannot be calculated. The directory is not accessible. Usually caused by invalid permissions.", "debug": "not accessible"})
            }
            Some(None) => {
                total = None;
                serde_json::json!({"size": "The directory size calculation has timed out. Usually caused by a very large number of sub-directories and files.", "debug": "timeout while calculating size"})
            }
            Some(Some(bytes)) => {
                if let Some(t) = total.as_mut() {
                    *t += bytes;
                }
                let size = size_format_2(bytes);
                let mut m = Map::new();
                m.insert("size".into(), Json::String(size.clone()));
                m.insert(
                    "debug".into(),
                    Json::String(format!("{size} ({bytes} bytes)")),
                );
                if bytes != 0 {
                    m.insert("raw".into(), Json::from(bytes));
                }
                Json::Object(m)
            }
        };
        out.insert((*name).into(), entry);
    }
    // get_database_size(): SHOW TABLE STATUS data and index lengths.
    let rows = ctx.query_rows("SHOW TABLE STATUS").unwrap_or_default();
    let db: i64 = rows
        .iter()
        .map(|r| {
            super::text(&oxipress_feeds::content::field(r, "Data_length")).to_int()
                + super::text(&oxipress_feeds::content::field(r, "Index_length")).to_int()
        })
        .sum();
    if db > 0 {
        let size = size_format_2(db);
        out.insert(
            "database_size".into(),
            serde_json::json!({"size": size, "debug": format!("{size} ({db} bytes)"), "raw": db}),
        );
    } else {
        out.insert(
            "database_size".into(),
            serde_json::json!({"size": "Not available", "debug": "not available"}),
        );
    }
    match total {
        Some(t) if db > 0 => {
            let all = t + db;
            let size = size_format_2(all);
            out.insert("total_size".into(), serde_json::json!({"size": size, "debug": format!("{size} ({all} bytes)"), "raw": all}));
            Ok(Ok(Json::Object(out)))
        }
        _ => {
            out.insert("total_size".into(), serde_json::json!({"size": "Total size is not available. Some errors were encountered when determining the size of your installation.", "debug": "not available"}));
            Ok(Err(Json::Object(out)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn health() -> WpSiteHealth {
        WpSiteHealth::with_cron_timeouts(0, -5 * 60)
    }

    #[test]
    fn result_shape_matches_wp_site_health() {
        let r = php_sessions_result(false);
        let keys: Vec<&str> = r.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(keys, ["label", "status", "badge", "description", "test"]);
        assert_eq!(r["badge"], serde_json::json!({"label": "Performance", "color": "blue"}));
        assert_eq!(r["label"], "No PHP sessions detected");
        let active = php_sessions_result(true);
        assert_eq!(active["status"], "critical");
        assert_eq!(active["label"], "An active PHP session was detected");
    }

    #[test]
    fn timezone_and_opcode_cache() {
        assert_eq!(php_default_timezone_result("UTC")["status"], "good");
        let bad = php_default_timezone_result("America/Sao_Paulo");
        assert_eq!(bad["status"], "critical");
        assert_eq!(bad["label"], "PHP default timezone is invalid");
        assert_eq!(opcode_cache_result(true)["label"], "Opcode cache is enabled");
        let off = opcode_cache_result(false);
        assert_eq!(off["status"], "recommended");
        assert!(off["description"].as_str().unwrap().ends_with(
            "<p>Enabling this cache can significantly improve the performance of your site.</p>"
        ));
    }

    #[test]
    fn sql_server_versions() {
        let mut h = health();
        h.prepare_sql_data_from("8.0.36", oxipress_db::DatabaseDriver::MySql);
        assert_eq!(h.sql_server_result(false)["status"], "good");

        let mut h = health();
        h.prepare_sql_data_from("5.7.44", oxipress_db::DatabaseDriver::MySql);
        let r = h.sql_server_result(false);
        assert_eq!(r["status"], "recommended");
        assert_eq!(r["label"], "Outdated SQL server");
        assert!(r["description"].as_str().unwrap().contains(
            "you should consider running MySQL version 8.0 or higher"
        ));

        let mut h = health();
        h.prepare_sql_data_from("10.6.18-MariaDB", oxipress_db::DatabaseDriver::MySql);
        let r = h.sql_server_result(false);
        assert_eq!(r["status"], "recommended");
        assert!(r["description"].as_str().unwrap().contains("MariaDB version 10.11"));

        let mut h = health();
        h.prepare_sql_data_from("5.1.73", oxipress_db::DatabaseDriver::MySql);
        let r = h.sql_server_result(false);
        assert_eq!(r["status"], "critical");
        assert_eq!(r["badge"]["label"], "Security");

        let mut h = health();
        h.prepare_sql_data_from("SQLite 3.45.0", oxipress_db::DatabaseDriver::Sqlite);
        let r = h.sql_server_result(true);
        assert_eq!(r["status"], "good");
        assert!(r["description"].as_str().unwrap().ends_with(
            "<p>You are using a <code>wp-content/db.php</code> drop-in which might mean that a MySQL database is not being used.</p>"
        ));
    }

    #[test]
    fn php_extension_availability() {
        let h = health();
        assert!(!h.test_php_extension_availability(None, None, None, None));
        assert!(h.test_php_extension_availability(None, Some("curl_version"), None, None));
        assert!(h.test_php_extension_availability(Some("gd"), None, None, None));
        assert!(!h.test_php_extension_availability(Some("imagick"), None, None, None));
        assert!(!h.test_php_extension_availability(Some("intl"), None, None, None));
        assert!(!h.test_php_extension_availability(
            Some("curl"),
            Some("curl_version"),
            Some("SODIUM_LIBRARY_VERSION"),
            None
        ));
    }

    #[test]
    fn cron_missed_and_late() {
        let mut cron = PhpArray::new();
        let mut hooks = PhpArray::new();
        let mut sigs = PhpArray::new();
        sigs.insert(Key::from_bytes(b"40cd750bba9870f18aada2478b24840a".to_vec()), Value::Array(PhpArray::new()));
        hooks.insert(Key::from_bytes(b"wp_privacy_delete_old_export_files".to_vec()), Value::Array(sigs));
        cron.insert(Key::Int(1000), Value::Array(hooks));
        let tasks = cron_tasks_from(&cron).unwrap();
        assert_eq!(tasks[0].hook, "wp_privacy_delete_old_export_files");
        assert_eq!(tasks[0].time, 1000);

        let mut h = health();
        h.crons = Some(Ok(tasks.clone()));
        // 100 seconds late: not missed (-300), late (< 0).
        assert_eq!(h.has_missed_cron(1100), Ok(false));
        assert_eq!(h.has_late_cron(1100), Ok(true));
        assert_eq!(h.last_late_cron.as_deref(), Some("wp_privacy_delete_old_export_files"));
        // 400 seconds late: missed.
        assert_eq!(h.has_missed_cron(1400), Ok(true));
        // DISABLE_WP_CRON: late below -15 minutes, missed below -1 hour.
        let mut h = WpSiteHealth::with_cron_timeouts(-15 * 60, -3600);
        h.crons = Some(Ok(tasks));
        assert_eq!(h.has_missed_cron(1400), Ok(false));
        assert_eq!(h.has_late_cron(1400), Ok(false));
        assert_eq!(h.has_late_cron(2000), Ok(true));

        assert_eq!(
            cron_tasks_from(&PhpArray::new()),
            Err("No scheduled events exist on this site.".to_string())
        );
    }

    #[test]
    fn debug_mode_constants() {
        assert_eq!(is_in_debug_mode_result(false, true, true, true, false)["status"], "good");
        let log = is_in_debug_mode_result(true, true, true, false, false);
        assert_eq!(log["status"], "critical");
        assert_eq!(log["label"], "Your site is set to log errors to a potentially public file");
        let outside = is_in_debug_mode_result(true, true, false, false, false);
        assert_eq!(outside["status"], "recommended");
        let display = is_in_debug_mode_result(true, false, false, true, true);
        assert_eq!(display["status"], "recommended");
        assert_eq!(display["label"], "Your site is set to display errors to site visitors");
        assert_eq!(is_in_debug_mode_result(true, false, false, true, false)["status"], "critical");
    }

    #[test]
    fn disk_space_thresholds() {
        let none = available_updates_disk_space_result(None);
        assert_eq!(none["status"], "recommended");
        assert_eq!(none["description"], "Could not determine available disk space for updates.");
        let low = available_updates_disk_space_result(Some(10 * MB_IN_BYTES));
        assert_eq!(low["status"], "critical");
        assert_eq!(
            low["description"],
            "Available disk space is critically low, less than 20 MB available. Proceed with caution, updates may fail."
        );
        let medium = available_updates_disk_space_result(Some(50 * MB_IN_BYTES));
        assert_eq!(medium["description"], "Available disk space is low, less than 100 MB available.");
        let ok = available_updates_disk_space_result(Some(5 * 1024 * MB_IN_BYTES));
        assert_eq!(ok["status"], "good");
        assert_eq!(
            ok["description"],
            "<p>5 GB available disk space was detected, update routines can be performed safely.</p>"
        );
        assert_eq!(
            parse_df_available("Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/disk1s1 488245288 400000000 88245288 82% /\n"),
            Some(88_245_288 * 1024)
        );
    }

    #[test]
    fn temp_backup_directories() {
        let mut d = TempBackupDirs {
            content_located: true,
            content_writable: true,
            ..Default::default()
        };
        assert_eq!(update_temp_backup_result(&d)["status"], "good");
        d.plugins_exists = true;
        d.themes_exists = true;
        assert_eq!(
            update_temp_backup_result(&d)["label"],
            "Plugin and theme temporary backup directories exist but are not writable"
        );
        d.themes_writable = true;
        assert_eq!(
            update_temp_backup_result(&d)["label"],
            "Plugin temporary backup directory exists but is not writable"
        );
        let d = TempBackupDirs {
            content_located: true,
            ..Default::default()
        };
        assert_eq!(update_temp_backup_result(&d)["label"], "The upgrade directory cannot be created");
    }

    #[test]
    fn loopback_outcomes() {
        assert_eq!(loopback_status(Ok(200)).status, "good");
        let unexpected = loopback_status(Ok(403));
        assert_eq!(unexpected.status, "recommended");
        assert_eq!(
            unexpected.message,
            "The loopback request returned an unexpected http status code, 403, it was not possible to determine if this will prevent features from working as expected."
        );
        let failed = loopback_status(Err(TestError {
            code: "http_request_failed".into(),
            message: "cURL error 7".into(),
        }));
        assert_eq!(failed.status, "critical");
        let r = loopback_requests_result(&failed);
        assert_eq!(r["label"], "Your site could not complete a loopback request");
        assert!(r["description"].as_str().unwrap().ends_with(
            "<p>The loopback request to your site failed, this means features relying on them are not currently working as expected.<br>Error: cURL error 7 (http_request_failed)</p>"
        ));
    }

    #[test]
    fn file_uploads_limits() {
        assert_eq!(file_uploads_result(true, 8 << 20, 2 << 20)["status"], "good");
        assert_eq!(convert_hr_to_bytes("8M"), 8 << 20);
        assert_eq!(convert_hr_to_bytes("2g"), 2 << 30);
        let small = file_uploads_result(true, 1 << 20, 2 << 20);
        assert_eq!(small["status"], "recommended");
        assert_eq!(small["label"], "The \"post_max_size\" value is smaller than \"upload_max_filesize\"");
        let off = file_uploads_result(false, 0, 0);
        assert_eq!(off["status"], "critical");
    }

    #[test]
    fn authorization_header_labels() {
        assert_eq!(authorization_header_result(Some(("user", "pwd")))["status"], "good");
        assert_eq!(authorization_header_result(None)["label"], "The authorization header is missing");
        let invalid = authorization_header_result(Some(("user", "x")));
        assert_eq!(invalid["label"], "The authorization header is invalid");
        assert_eq!(invalid["status"], "recommended");
    }

    #[test]
    fn auto_update_issue_detection() {
        assert_eq!(auto_update_issues(true, true, true, true, false, false).status, "good");
        assert_eq!(auto_update_issues(false, true, true, true, true, false).status, "critical");
        let both = auto_update_issues(false, false, false, false, true, true);
        assert_eq!(both.status, "recommended");
        assert!(both.message.starts_with("Auto-updates for plugins and themes"));
        assert!(auto_update_issues(true, false, false, false, false, true)
            .message
            .starts_with("Auto-updates for themes"));
    }

    #[test]
    fn background_update_severities() {
        let r = background_updates_result(&[("pass".into(), "ok".into())]);
        assert_eq!(r["status"], "good");
        assert_eq!(r["label"], "Background updates are working");
        let r = background_updates_result(&[
            ("warning".into(), "w".into()),
            ("fail".into(), "f".into()),
        ]);
        assert_eq!(r["status"], "critical");
        assert!(r["description"].as_str().unwrap().ends_with(
            "<ul><li><span class=\"dashicons warning\"><span class=\"screen-reader-text\">Warning</span></span> w</li><li><span class=\"dashicons fail\"><span class=\"screen-reader-text\">Error</span></span> f</li></ul>"
        ));
    }

    #[test]
    fn page_cache_detection() {
        let checks = page_cache_headers();
        let check = |name: &str, value: &str| {
            let (_, c) = checks.iter().find(|(n, _)| *n == name).unwrap();
            c.is_none_or(|c| c(value, 1_700_000_000))
        };
        assert!(check("cache-control", "public, max-age=600"));
        assert!(!check("cache-control", "max-age=0"));
        assert!(check("x-cache", "HIT from proxy"));
        assert!(!check("x-cache", "MISS"));
        assert!(check("cf-cache-status", "hit"));
        assert!(check("x-varnish", "123 456"));
        assert!(!check("x-varnish", "123"));
        assert!(check("expires", "Thu, 01 Jan 2099 00:00:00 GMT"));
        assert!(!check("expires", "Thu, 01 Jan 1970 00:00:00 GMT"));
        assert!(check("etag", "\"abc\""));

        let detail = page_cache_detail(
            &PageCaching {
                advanced_cache_present: false,
                page_caching_response_headers: vec![vec!["etag".into()], vec![], vec!["etag".into(), "age".into()]],
                response_timing: vec![120.0, 80.0, 900.0],
            },
            600,
        );
        assert_eq!(detail.response_time, 120.0);
        assert_eq!(detail.headers, ["etag", "age"]);
        assert_eq!(detail.status, "good");

        let names: Vec<String> = vec!["cache-control".into(), "etag".into()];
        let r = page_cache_result(&names, &Ok(detail), 600);
        assert_eq!(r["label"], "Page cache is detected and the server response time is good");
        assert!(r["description"].as_str().unwrap().contains(
            "<code>cache-control</code>, <code>etag.</code><ul><li><span class=\"dashicons dashicons-yes-alt\" aria-hidden=\"true\"></span> Median server response time was 120 milliseconds. This is less than the recommended 600 milliseconds threshold.</li><li><span class=\"dashicons dashicons-yes-alt\" aria-hidden=\"true\"></span> There were 2 client caching response headers detected: <code>etag</code>, <code>age</code>.</li></ul>"
        ));

        let slow = page_cache_detail(
            &PageCaching {
                advanced_cache_present: false,
                page_caching_response_headers: vec![vec![]; 3],
                response_timing: vec![1200.0, 1500.0, 1300.0],
            },
            600,
        );
        assert_eq!(slow.status, "critical");
        let r = page_cache_result(&names, &Ok(slow), 600);
        assert_eq!(r["label"], "Page cache is not detected and the server response time is slow");
        assert!(r["description"].as_str().unwrap().contains("Median server response time was 1,300 milliseconds. It should be less than the recommended 600 milliseconds threshold."));

        let err = page_cache_result(
            &names,
            &Err(TestError {
                code: "http_500".into(),
                message: "Internal Server Error".into(),
            }),
            600,
        );
        assert_eq!(err["status"], "recommended");
        assert!(err["description"].as_str().unwrap().starts_with(
            "<p>Unable to detect page cache due to possible loopback request problem. Please verify that the loopback request test is passing. Error: Internal Server Error (Code: http_500)</p><p>Page cache enhances"
        ));
    }

    #[test]
    fn dotorg_and_ssl() {
        assert_eq!(dotorg_communication_result(None, "")["status"], "good");
        let r = dotorg_communication_result(Some("cURL error 6: Could not resolve host"), "api.wordpress.org");
        assert_eq!(r["status"], "critical");
        assert_eq!(r["label"], "Could not reach WordPress.org");
        assert!(r["description"].as_str().unwrap().ends_with(
            "<p><span class=\"dashicons error\" aria-hidden=\"true\"></span><span class=\"screen-reader-text\">Error</span> Your site is unable to reach WordPress.org at api.wordpress.org, and returned the error: cURL error 6: Could not resolve host</p>"
        ));
        assert_eq!(ssl_support_result(true)["label"], "Your site can communicate securely with other services");
        assert_eq!(ssl_support_result(false)["status"], "critical");
    }

    #[test]
    fn encoders() {
        assert_eq!(base64_encode(b"user:pwd"), "dXNlcjpwd2Q=");
        assert_eq!(base64_encode(b"ab"), "YWI=");
        assert_eq!(base64_encode(b"abc"), "YWJj");
        assert_eq!(number_format(1234567.4), "1,234,567");
        assert_eq!(number_format(999.5), "1,000");
    }
}

#![forbid(unsafe_code)]
//! **Oxipress Security** (`oxipress-plugin-security`) — native security & brute-force
//! hardening plugin for Oxipress (`oxipress`).
//!
//! Features:
//! - Custom login URL slug (hides `/wp-login.php`, `/login`, and unauthenticated `/wp-admin` redirects behind 404)
//! - Disable XML-RPC (`/xmlrpc.php` returns 403 Forbidden)
//! - Brute-force login rate limiting & IP lockouts with admin unlock dashboard
//! - Generic login error messages (prevents username/email probing)
//! - Block unauthenticated REST API user enumeration (`/wp-json/wp/v2/users`)
//! - Block unauthenticated author archive enumeration (`/?author=N`)
//! - Optional Application Passwords kill-switch
//! - HTTP security headers (`X-Content-Type-Options`, `X-Frame-Options`, `Referrer-Policy`, `Permissions-Policy`)

pub mod admin_ui;
pub mod limiter;
pub mod settings;

pub use limiter::{FailureOutcome, LockoutEntry, SecurityEvent, SecurityLimiter};
pub use settings::{
    OPTION_SECURITY_SETTINGS, SecuritySettings, load_settings, normalize_login_slug, save_settings,
};

use std::sync::Arc;
use oxipress_php::Value;
use oxipress_sdk::{
    Plugin, PluginHost, PluginMeta, SecurityFailureOutcome, SecurityGate, set_security_gate,
    set_security_policy,
};

impl SecurityGate for SecurityLimiter {
    fn check_lockout(&self, ip: &str) -> Option<u64> {
        SecurityLimiter::check_lockout(self, ip)
    }

    fn record_failure(
        &self,
        ip: &str,
        username: &str,
        kind: &str,
        max_attempts: u32,
        window_mins: u32,
        lockout_mins: u32,
    ) -> SecurityFailureOutcome {
        match SecurityLimiter::record_failure(
            self,
            ip,
            username,
            kind,
            max_attempts,
            window_mins,
            lockout_mins,
        ) {
            FailureOutcome::Recorded { attempts, .. } => {
                SecurityFailureOutcome::Recorded { attempts }
            }
            FailureOutcome::LockedOut { remaining_mins } => {
                SecurityFailureOutcome::LockedOut { remaining_mins }
            }
        }
    }

    fn clear_failures(&self, ip: &str) {
        SecurityLimiter::clear_failures(self, ip);
    }

    fn record_block(&self, ip: &str, username: &str, kind: &str, detail: &str) {
        SecurityLimiter::record_block(self, ip, username, kind, detail);
    }
}

/// Host context required by [`OxipressSecurityPlugin`].
/// Automatically implemented for any [`oxipress_sdk::PluginHost`].
pub trait OxipressSecurityContext: PluginHost {
    /// Base site URL (e.g. `https://example.com`).
    fn security_site_url(&mut self) -> String {
        self.host_site_url()
    }

    /// Build a `wp-admin` URL (e.g. `admin_url("admin.php?page=oxipress-security")`).
    fn security_admin_url(&mut self, path: &str) -> String {
        self.host_admin_url(path)
    }

    /// Check whether the current authenticated user has `cap` (e.g. `"manage_options"`).
    fn security_current_user_can(&mut self, cap: &str) -> bool {
        self.host_current_user_can(cap)
    }

    /// Create a WordPress CSRF nonce for `action`.
    fn security_create_nonce(&mut self, action: &str) -> String {
        self.host_create_nonce(action)
    }

    /// Verify a WordPress CSRF nonce for `action`.
    fn security_verify_nonce(&mut self, nonce: &str, action: &str) -> bool {
        self.host_verify_nonce(nonce, action)
    }

    /// Access the shared brute-force rate limiter & lockout store.
    fn security_limiter(&self) -> Arc<SecurityLimiter> {
        self.host_shared_state().get_or_init(SecurityLimiter::new)
    }
}

impl<C: PluginHost> OxipressSecurityContext for C {}

/// Compiled-in Oxipress Security plugin (`oxipress-security/oxipress-security.php`).
#[derive(Debug, Default, Clone, Copy)]
pub struct OxipressSecurityPlugin;

impl OxipressSecurityPlugin {
    pub const SLUG: &'static str = "oxipress-security";
    pub const FILE: &'static str = "oxipress-security/oxipress-security.php";
    pub const VERSION: &'static str = "1.0.0";

    pub fn plugin_meta() -> PluginMeta {
        let mut meta = PluginMeta::new(Self::SLUG, "Oxipress Security", Self::VERSION)
            .with_file(Self::FILE)
            .with_author("Oxipress Contributors")
            .with_description(
                "Login URL hiding, XML-RPC disabling, brute-force lockout protection, user enumeration blocking, and security headers for Oxipress.",
            )
            .with_text_domain(Self::SLUG);
        meta.author_uri = "https://wordpress.org/".into();
        meta.plugin_uri = "https://wordpress.org/".into();
        meta
    }
}

/// Rewrite `/wp-login.php` inside a generated URL string to `/<slug>`.
pub fn rewrite_login_url(url: &str, slug: &str) -> String {
    if let Some(idx) = url.find("/wp-login.php") {
        let mut out = String::with_capacity(url.len() + slug.len());
        out.push_str(&url[..idx + 1]);
        out.push_str(slug);
        out.push_str(&url[idx + "/wp-login.php".len()..]);
        out
    } else if let Some(rest) = url.strip_prefix("wp-login.php") {
        format!("{slug}{rest}")
    } else {
        url.to_owned()
    }
}

impl<C: OxipressSecurityContext + 'static> Plugin<C> for OxipressSecurityPlugin {
    fn meta(&self) -> PluginMeta {
        Self::plugin_meta()
    }

    fn activate(&self, cx: &mut C) {
        if oxipress_options::get(cx, OPTION_SECURITY_SETTINGS, None).is_err()
            || matches!(
                oxipress_options::get(cx, OPTION_SECURITY_SETTINGS, None),
                Ok(Value::Bool(false) | Value::Null)
            )
        {
            let _ = save_settings(cx, &SecuritySettings::default());
        }
    }

    fn load(&self, cx: &mut C) {
        let settings = load_settings(cx);
        let policy = settings.to_policy();
        set_security_policy(cx, policy);
        let limiter = cx.security_limiter();
        set_security_gate(cx, limiter);
        admin_ui::register_security_admin_page(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};
    use oxipress_formatting::{
        entities::EntityTables,
        escaping::EscapeContext,
        kses::{KsesContext, KsesState},
        protocols::{ProtocolContext, ProtocolState},
        url::UrlContext,
        utf8::Utf8Context,
    };
    use oxipress_hooks::{HookContext, Hooks};
    use oxipress_options::{Flags, OptionError, OptionsContext, OptionsWriteContext, Rows};
    use oxipress_php::{Key, PhpArray};
    use oxipress_sdk::cache::ObjectCache;
    use oxipress_sdk::{
        AdminPageRequest, AdminPageResponse, ExtensionContext, ExtensionRegistry, SharedStateMap,
    };

    struct TestCtx {
        hooks: Hooks<Self>,
        ext: ExtensionRegistry<Self>,
        cache: ObjectCache,
        entities: EntityTables,
        utf8_charset: Option<bool>,
        protocols: ProtocolState,
        kses: KsesState<OptionError>,
        options: HashMap<Vec<u8>, Vec<u8>>,
        caps: HashSet<String>,
        shared_state: SharedStateMap,
    }

    impl Default for TestCtx {
        fn default() -> Self {
            let mut caps = HashSet::new();
            caps.insert("manage_options".into());
            Self {
                hooks: Hooks::default(),
                ext: ExtensionRegistry::new(),
                cache: ObjectCache::default(),
                entities: EntityTables::default(),
                utf8_charset: Some(true),
                protocols: ProtocolState::default(),
                kses: KsesState::default(),
                options: HashMap::new(),
                caps,
                shared_state: SharedStateMap::new(),
            }
        }
    }

    impl Utf8Context for TestCtx {
        type Error = OptionError;
        fn blog_charset(&mut self) -> Result<Value, Self::Error> {
            Ok(Value::String(b"UTF-8".to_vec()))
        }
        fn cached_utf8_charset(&mut self) -> &mut Option<bool> {
            &mut self.utf8_charset
        }
    }

    impl EscapeContext for TestCtx {
        fn entity_tables(&self) -> &EntityTables {
            &self.entities
        }
    }

    impl ProtocolContext for TestCtx {
        fn protocol_state(&mut self) -> &mut ProtocolState {
            &mut self.protocols
        }
    }

    impl UrlContext for TestCtx {
        fn url_entity_tables(&self) -> &EntityTables {
            &self.entities
        }
    }

    impl KsesContext for TestCtx {
        fn kses_state(&mut self) -> &mut KsesState<Self::Error> {
            &mut self.kses
        }
    }

    impl oxipress_formatting::OptionSanitizeContext for TestCtx {}

    impl ExtensionContext for TestCtx {
        fn extensions(&mut self) -> &mut ExtensionRegistry<Self> {
            &mut self.ext
        }
        fn extensions_ref(&self) -> &ExtensionRegistry<Self> {
            &self.ext
        }
    }

    impl HookContext for TestCtx {
        fn hooks(&mut self) -> &mut Hooks<Self> {
            &mut self.hooks
        }
    }

    impl OptionsContext for TestCtx {
        fn cache(&mut self) -> &mut ObjectCache {
            &mut self.cache
        }
        fn option_flags(&self) -> Flags {
            Flags::default()
        }
        fn option_rows(&mut self, _: Option<&[Vec<u8>]>) -> Result<Rows, OptionError> {
            Ok(self
                .options
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect())
        }
        fn option_rows_named(&mut self, names: &[Vec<u8>]) -> Result<Rows, OptionError> {
            Ok(names
                .iter()
                .filter_map(|n| self.options.get(n).map(|v| (n.clone(), v.clone())))
                .collect())
        }
        fn option_value(&mut self, name: &[u8]) -> Result<Option<Vec<u8>>, OptionError> {
            Ok(self.options.get(name).cloned())
        }
    }

    impl OptionsWriteContext for TestCtx {
        fn insert_option_row(
            &mut self,
            name: &[u8],
            value: &[u8],
            _: &[u8],
        ) -> Result<bool, OptionError> {
            if self.options.contains_key(name) {
                return Ok(false);
            }
            self.options.insert(name.to_vec(), value.to_vec());
            Ok(true)
        }
        fn update_option_row(
            &mut self,
            name: &[u8],
            value: &[u8],
            _: Option<&[u8]>,
        ) -> Result<bool, OptionError> {
            let changed = self.options.get(name).map(Vec::as_slice) != Some(value);
            self.options.insert(name.to_vec(), value.to_vec());
            Ok(changed)
        }
        fn delete_option_row(&mut self, name: &[u8]) -> Result<bool, OptionError> {
            Ok(self.options.remove(name).is_some())
        }
        fn option_autoload(&mut self, name: &[u8]) -> Result<Option<Vec<u8>>, OptionError> {
            Ok(self.options.contains_key(name).then(|| b"auto".to_vec()))
        }
        fn autoload_candidates(
            &mut self,
            names: &[Vec<u8>],
            _: &[Vec<u8>],
        ) -> Result<Vec<Vec<u8>>, OptionError> {
            Ok(names
                .iter()
                .filter(|n| self.options.contains_key(*n))
                .cloned()
                .collect())
        }
        fn set_autoload_rows(&mut self, _: &[Vec<u8>], _: &[u8]) -> Result<bool, OptionError> {
            Ok(true)
        }
    }

    impl PluginHost for TestCtx {
        fn host_site_url(&mut self) -> String {
            "https://example.com".into()
        }
        fn host_admin_url(&mut self, path: &str) -> String {
            format!("https://example.com/wp-admin/{path}")
        }
        fn host_current_user_can(&mut self, cap: &str) -> bool {
            self.caps.contains(cap)
        }
        fn host_create_nonce(&mut self, action: &str) -> String {
            format!("nonce:{action}")
        }
        fn host_verify_nonce(&mut self, nonce: &str, action: &str) -> bool {
            nonce == format!("nonce:{action}")
        }
        fn host_shared_state(&self) -> &SharedStateMap {
            &self.shared_state
        }
    }

    #[test]
    fn slug_validation_accepts_safe_slugs_and_rejects_reserved_or_bad() {
        assert_eq!(normalize_login_slug("").unwrap(), None);
        assert_eq!(normalize_login_slug("  /  ").unwrap(), None);
        assert_eq!(
            normalize_login_slug("/My-Secret_Gate/").unwrap(),
            Some("my-secret_gate".into())
        );
        assert!(normalize_login_slug("ab").is_err());
        assert!(normalize_login_slug("wp-admin").is_err());
        assert!(normalize_login_slug("wp-login.php").is_err());
        assert!(normalize_login_slug("xmlrpc.php").is_err());
        assert!(normalize_login_slug("foo/bar").is_err());
        assert!(normalize_login_slug("bad slug!").is_err());
    }

    #[test]
    fn limiter_enforces_threshold_lockout_expiry_and_unlock() {
        let lim = SecurityLimiter::new();
        assert_eq!(lim.check_lockout_at("203.0.113.5", 1000), None);
        assert_eq!(
            lim.record_failure_at("203.0.113.5", "admin", "login", 3, 15, 30, 1000),
            FailureOutcome::Recorded {
                attempts: 1,
                max_attempts: 3
            }
        );
        assert_eq!(
            lim.record_failure_at("203.0.113.5", "admin", "login", 3, 15, 30, 1010),
            FailureOutcome::Recorded {
                attempts: 2,
                max_attempts: 3
            }
        );
        assert_eq!(
            lim.record_failure_at("203.0.113.5", "admin", "login", 3, 15, 30, 1020),
            FailureOutcome::LockedOut { remaining_mins: 30 }
        );
        assert_eq!(lim.check_lockout_at("203.0.113.5", 1025), Some(30));
        // Expires after 30 minutes (1800s).
        assert_eq!(lim.check_lockout_at("203.0.113.5", 2821), None);

        // Lock again and unlock manually.
        for i in 0..3 {
            lim.record_failure_at("198.51.100.9", "root", "login", 3, 15, 30, 5000 + i);
        }
        assert!(lim.check_lockout_at("198.51.100.9", 5010).is_some());
        assert!(lim.unlock_ip("198.51.100.9"));
        assert_eq!(lim.check_lockout_at("198.51.100.9", 5010), None);
    }

    #[test]
    fn admin_page_saves_settings_and_installs_policy_and_logout_filter() {
        let mut cx = TestCtx::default();
        OxipressSecurityPlugin.activate(&mut cx);
        OxipressSecurityPlugin.load(&mut cx);

        let page = cx
            .extensions_ref()
            .find_admin_page(admin_ui::ADMIN_PAGE_SLUG)
            .expect("security admin page registered");

        let mut post = PhpArray::new();
        let ins = |arr: &mut PhpArray, k: &str, v: &str| {
            arr.insert(
                Key::from_bytes(k.as_bytes().to_vec()),
                Value::String(v.as_bytes().to_vec()),
            );
        };
        ins(
            &mut post,
            "oxipress_security_nonce",
            "nonce:oxipress_security_manage",
        );
        ins(&mut post, "oxipress_security_action", "save_settings");
        ins(&mut post, "custom_login_slug", "/secret-door/");
        ins(&mut post, "disable_xmlrpc", "1");
        ins(&mut post, "block_rest_user_enum", "1");
        ins(&mut post, "block_author_enum", "1");
        ins(&mut post, "generic_login_errors", "1");
        ins(&mut post, "disable_app_passwords", "1");
        ins(&mut post, "security_headers", "1");
        ins(&mut post, "rate_limit_enabled", "1");
        ins(&mut post, "max_login_attempts", "4");
        ins(&mut post, "attempt_window_mins", "10");
        ins(&mut post, "lockout_duration_mins", "45");

        let resp = (page.handler)(
            &mut cx,
            &AdminPageRequest {
                method: "POST".into(),
                post,
                ..Default::default()
            },
        );
        assert!(matches!(resp, AdminPageResponse::Redirect(_)));

        // Reload plugin to pick up saved settings.
        OxipressSecurityPlugin.load(&mut cx);
        let policy = cx
            .extensions_ref()
            .security_policy
            .clone()
            .expect("security policy installed");
        assert_eq!(policy.custom_login_slug.as_deref(), Some("secret-door"));
        assert!(policy.disable_xmlrpc);
        assert!(policy.disable_app_passwords);
        assert_eq!(policy.max_login_attempts, 4);
        assert_eq!(policy.lockout_duration_mins, 45);

        assert_eq!(
            rewrite_login_url(
                "https://example.com/wp-login.php?action=logout&amp;_wpnonce=abc",
                "secret-door"
            ),
            "https://example.com/secret-door?action=logout&amp;_wpnonce=abc"
        );
    }
}

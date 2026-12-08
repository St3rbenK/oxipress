//! Port of `WP_Customize_Setting` multidimensional & aggregated preview helpers
//! (`wp-includes/class-wp-customize-setting.php`).

use std::collections::{BTreeMap, BTreeSet};
use oxipress_formatting::escaping::EscapeContext;
use oxipress_hooks::deprecated_function;
use oxipress_php::{Key, PhpArray, Value};

fn key(name: &str) -> Key {
    Key::from_bytes(name.as_bytes().to_vec())
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Int(i) => *i != 0,
        Value::Float(f) => *f != 0.0,
        Value::String(s) => !s.is_empty() && s != b"0",
        Value::Array(a) => a.iter().next().is_some(),
        Value::Object { .. } => true,
    }
}

/// Parses a Customize setting ID like `my_opt[a][b]` into `(base, keys)`.
pub fn parse_id_data(id: &str) -> (String, Vec<String>) {
    let stripped = id.replace(']', "");
    let mut parts = stripped.split('[');
    let base = parts.next().unwrap_or("").to_owned();
    let keys = parts.map(str::to_owned).collect();
    (base, keys)
}

/// Entry for one `(setting_type, id_base)` bucket in
/// `WP_Customize_Setting::$aggregated_multidimensionals`.
#[derive(Debug, Clone)]
pub struct AggregatedMultidimensionalBucket {
    pub previewed_instances: Vec<MultidimensionalSetting>,
    pub preview_applied_instances: BTreeSet<String>,
    pub root_value: Value,
}

/// Registry equivalent of `WP_Customize_Setting::$aggregated_multidimensionals`.
#[derive(Debug, Clone, Default)]
pub struct AggregatedMultidimensionals {
    pub buckets: BTreeMap<(String, String), AggregatedMultidimensionalBucket>,
    /// `WP_Customize_Setting::$suspended_option_previews`: suspension count per option name.
    pub suspended_option_previews: BTreeMap<String, u32>,
}

impl AggregatedMultidimensionals {
    /// `WP_Customize_Setting::reset_aggregated_multidimensionals()`.
    pub fn reset(&mut self) {
        self.buckets.clear();
    }
}

/// A `WP_Customize_Setting` instance participating in multidimensional access & preview aggregation.
#[derive(Debug, Clone)]
pub struct MultidimensionalSetting {
    pub id: String,
    pub kind: String,
    pub id_base: String,
    pub id_keys: Vec<String>,
    pub default: Value,
    pub post_value: Option<Value>,
    pub previewed_blog_id: Option<i64>,
    pub is_multidimensional_aggregated: bool,
    /// `$is_saving`: set while `save()` reads the post value.
    pub is_saving: bool,
}

impl MultidimensionalSetting {
    pub fn new(id: &str, kind: &str, default: Value) -> Self {
        let (id_base, id_keys) = parse_id_data(id);
        Self {
            id: id.to_owned(),
            kind: kind.to_owned(),
            id_base,
            id_keys,
            default,
            post_value: None,
            previewed_blog_id: None,
            is_multidimensional_aggregated: false,
            is_saving: false,
        }
    }

    pub fn is_current_blog_previewed(&self, current_blog_id: i64) -> bool {
        self.previewed_blog_id == Some(current_blog_id)
    }

    /// `WP_Customize_Setting::multidimensional( &$root, $keys, $create = false )`.
    ///
    /// Returns `Some((parent_node_snapshot, last_key))` when resolved (mutating `root` in place
    /// when `create` is true), or `None` when not found.
    pub fn multidimensional(
        root: &mut Value,
        keys: &[String],
        create: bool,
    ) -> Option<(Value, String)> {
        if create && !truthy(root) {
            *root = Value::Array(PhpArray::new());
        }
        if matches!(root, Value::Null) || keys.is_empty() {
            return None;
        }
        let (last, parents) = keys.split_last()?;
        let mut node: &mut Value = root;
        for k in parents {
            let php_k = key(k);
            if create {
                // WordPress 7.1.5: an array overrides a string or object value at
                // every level, not only the last.
                if !matches!(node, Value::Array(_)) {
                    *node = Value::Array(PhpArray::new());
                }
                if let Value::Array(arr) = node
                    && arr.get(&php_k).is_none_or(|v| matches!(v, Value::Null))
                {
                    arr.insert(php_k.clone(), Value::Array(PhpArray::new()));
                }
            }
            match node {
                Value::Array(arr) => {
                    let exists = arr.get(&php_k).is_some_and(|v| !matches!(v, Value::Null));
                    if !exists {
                        return None;
                    }
                    node = arr.get_mut(&php_k)?;
                }
                _ => return None,
            }
        }
        let last_k = key(last);
        if create {
            if !matches!(node, Value::Array(_)) {
                *node = Value::Array(PhpArray::new());
            }
            if let Value::Array(arr) = node
                && arr.get(&last_k).is_none_or(|v| matches!(v, Value::Null))
            {
                arr.insert(last_k.clone(), Value::Array(PhpArray::new()));
            }
        }
        match node {
            Value::Array(arr) if arr.get(&last_k).is_some_and(|v| !matches!(v, Value::Null)) => {
                Some((Value::Array(arr.clone()), last.clone()))
            }
            _ => None,
        }
    }

    /// `WP_Customize_Setting::multidimensional_replace( $root, $keys, $value )`.
    pub fn multidimensional_replace(mut root: Value, keys: &[String], value: &Value) -> Value {
        if matches!(value, Value::Null) {
            return root;
        }
        if keys.is_empty() {
            return value.clone();
        }
        if !truthy(&root) {
            root = Value::Array(PhpArray::new());
        }
        let Some((last, parents)) = keys.split_last() else {
            return root;
        };
        let mut node: &mut Value = &mut root;
        for k in parents {
            let php_k = key(k);
            let Value::Array(arr) = node else {
                return root;
            };
            if arr.get(&php_k).is_none_or(|v| matches!(v, Value::Null)) {
                arr.insert(php_k.clone(), Value::Array(PhpArray::new()));
            }
            let Some(next) = arr.get_mut(&php_k) else {
                return root;
            };
            node = next;
        }
        if !matches!(node, Value::Array(_)) {
            *node = Value::Array(PhpArray::new());
        }
        if let Value::Array(arr) = node {
            arr.insert(key(last), value.clone());
        }
        root
    }

    /// `WP_Customize_Setting::multidimensional_get( $root, $keys, $default_value = null )`.
    pub fn multidimensional_get(root: &Value, keys: &[String], default_value: Value) -> Value {
        if keys.is_empty() {
            return if matches!(root, Value::Null) {
                default_value
            } else {
                root.clone()
            };
        }
        let mut copy = root.clone();
        match Self::multidimensional(&mut copy, keys, false) {
            Some((Value::Array(node), last)) => {
                node.get(&key(&last)).cloned().unwrap_or(default_value)
            }
            _ => default_value,
        }
    }

    /// `WP_Customize_Setting::multidimensional_isset( $root, $keys )`.
    pub fn multidimensional_isset(root: &Value, keys: &[String]) -> bool {
        !matches!(
            Self::multidimensional_get(root, keys, Value::Null),
            Value::Null
        )
    }

    /// `WP_Customize_Setting::aggregate_multidimensional()`.
    pub fn aggregate_multidimensional<F>(
        &mut self,
        agg: &mut AggregatedMultidimensionals,
        get_root_value: F,
    ) where
        F: FnOnce() -> Value,
    {
        let bucket_key = (self.kind.clone(), self.id_base.clone());
        agg.buckets
            .entry(bucket_key)
            .or_insert_with(|| AggregatedMultidimensionalBucket {
                previewed_instances: Vec::new(),
                preview_applied_instances: BTreeSet::new(),
                root_value: get_root_value(),
            });
        if !self.id_keys.is_empty() {
            self.is_multidimensional_aggregated = true;
        }
    }

    /// `WP_Customize_Setting::_clear_aggregated_multidimensional_preview_applied_flag()`.
    pub fn clear_aggregated_multidimensional_preview_applied_flag(
        &self,
        agg: &mut AggregatedMultidimensionals,
    ) {
        if let Some(bucket) = agg
            .buckets
            .get_mut(&(self.kind.clone(), self.id_base.clone()))
        {
            bucket.preview_applied_instances.remove(&self.id);
        }
    }

    /// Registers this setting as a previewed instance in its aggregated bucket.
    pub fn register_previewed_instance(
        &mut self,
        agg: &mut AggregatedMultidimensionals,
        current_blog_id: i64,
    ) {
        self.previewed_blog_id = Some(current_blog_id);
        let bucket = agg
            .buckets
            .entry((self.kind.clone(), self.id_base.clone()))
            .or_insert_with(|| AggregatedMultidimensionalBucket {
                previewed_instances: Vec::new(),
                preview_applied_instances: BTreeSet::new(),
                root_value: Value::Array(PhpArray::new()),
            });
        bucket.previewed_instances.retain(|s| s.id != self.id);
        bucket.previewed_instances.push(self.clone());
    }

    /// `WP_Customize_Setting::_multidimensional_preview_filter( $original )`.
    pub fn multidimensional_preview_filter(
        &self,
        agg: &mut AggregatedMultidimensionals,
        original: Value,
        current_blog_id: i64,
    ) -> Value {
        if !self.is_current_blog_previewed(current_blog_id)
            || self.is_option_preview_suspended(agg)
        {
            return original;
        }
        let bucket_key = (self.kind.clone(), self.id_base.clone());
        let Some(bucket) = agg.buckets.get_mut(&bucket_key) else {
            return original;
        };
        if bucket.previewed_instances.is_empty() {
            return original;
        }
        let instances = bucket.previewed_instances.clone();
        for inst in instances {
            if bucket.preview_applied_instances.contains(&inst.id) {
                continue;
            }
            let val = inst
                .post_value
                .clone()
                .unwrap_or_else(|| inst.default.clone());
            let next_root =
                Self::multidimensional_replace(bucket.root_value.clone(), &inst.id_keys, &val);
            bucket.root_value = next_root;
            bucket.preview_applied_instances.insert(inst.id);
        }
        bucket.root_value.clone()
    }

    /// `WP_Customize_Setting::suspend_option_preview()`: while suspended, the option's preview
    /// filters pass the original value through.
    pub fn suspend_option_preview(&self, agg: &mut AggregatedMultidimensionals) {
        *agg.suspended_option_previews
            .entry(self.id_base.clone())
            .or_insert(0) += 1;
    }

    /// `WP_Customize_Setting::resume_option_preview()`.
    pub fn resume_option_preview(&self, agg: &mut AggregatedMultidimensionals) {
        let Some(count) = agg.suspended_option_previews.get_mut(&self.id_base) else {
            return;
        };
        if *count > 1 {
            *count -= 1;
        } else {
            agg.suspended_option_previews.remove(&self.id_base);
        }
    }

    /// `WP_Customize_Setting::is_option_preview_suspended()`.
    pub fn is_option_preview_suspended(&self, agg: &AggregatedMultidimensionals) -> bool {
        self.kind == "option" && agg.suspended_option_previews.contains_key(&self.id_base)
    }

    /// `WP_Customize_Setting::end_saving()`.
    pub fn end_saving(&mut self, agg: &mut AggregatedMultidimensionals) {
        self.is_saving = false;
        if self.kind == "option" {
            self.resume_option_preview(agg);
        }
    }

    /// `WP_Customize_Setting::_preview_filter( $original )`: the posted value (or the default)
    /// in place of the stored value, unless previewing is not active for the current blog or
    /// is suspended for this option.
    pub fn _preview_filter(
        &self,
        agg: &AggregatedMultidimensionals,
        original: Value,
        current_blog_id: i64,
    ) -> Value {
        if !self.is_current_blog_previewed(current_blog_id) || self.is_option_preview_suspended(agg)
        {
            return original;
        }
        match &self.post_value {
            Some(value) => value.clone(),
            None => self.default.clone(),
        }
    }

    /// `WP_Customize_Setting::sanitize_option_value( $value )`: runs `sanitize_option()` on the
    /// whole option (the aggregated root for a multidimensional setting) with this option's
    /// preview suspended, turning the settings errors it adds into a `WP_Error`.
    ///
    /// `sanitize_option` stands for `sanitize_option( $option, $value )` and returns the
    /// sanitized value with the `(code, message, type)` settings errors added meanwhile.
    pub fn sanitize_option_value<F>(
        &self,
        agg: &mut AggregatedMultidimensionals,
        value: Value,
        sanitize_option: F,
    ) -> Value
    where
        F: FnOnce(&str, Value) -> (Value, Vec<(String, String, String)>),
    {
        let mut value = value;
        if self.is_multidimensional_aggregated {
            let root = agg
                .buckets
                .get(&(self.kind.clone(), self.id_base.clone()))
                .map(|b| b.root_value.clone())
                .unwrap_or(Value::Null);
            value = Self::multidimensional_replace(root, &self.id_keys, &value);
        }
        self.suspend_option_preview(agg);
        let (sanitized, settings_errors) = sanitize_option(&self.id_base, value);
        self.resume_option_preview(agg);

        let mut errors = PhpArray::new();
        for (code, message, kind) in settings_errors {
            if kind != "error" {
                continue;
            }
            let k = key(&code);
            let mut messages = match errors.get(&k) {
                Some(Value::Array(list)) => list.clone(),
                _ => PhpArray::new(),
            };
            let next = messages.iter().count() as i64;
            messages.insert(Key::Int(next), Value::String(message.into_bytes()));
            errors.insert(k, Value::Array(messages));
        }
        if errors.iter().next().is_some() {
            let mut properties = PhpArray::new();
            properties.insert(key("errors"), Value::Array(errors));
            properties.insert(key("error_data"), Value::Array(PhpArray::new()));
            return Value::Object {
                class: "WP_Error".to_owned(),
                properties,
            };
        }
        if self.is_multidimensional_aggregated {
            return Self::multidimensional_get(&sanitized, &self.id_keys, Value::Null);
        }
        sanitized
    }

    /// `WP_Customize_Setting::set_root_value( $value )`: `update_option()` (with the aggregated
    /// autoload flag) for options, `set_theme_mod()` for theme mods, `false` otherwise.
    pub fn set_root_value<FO, FT>(
        &self,
        autoload: Option<bool>,
        value: Value,
        update_option: FO,
        set_theme_mod: FT,
    ) -> bool
    where
        FO: FnOnce(&str, Value, bool) -> bool,
        FT: FnOnce(&str, Value),
    {
        match self.kind.as_str() {
            "option" => update_option(&self.id_base, value, autoload.unwrap_or(true)),
            "theme_mod" => {
                set_theme_mod(&self.id_base, value);
                true
            }
            _ => false,
        }
    }

    /// `WP_Customize_Setting::_update_theme_mod()` (deprecated 4.4.0).
    pub fn _update_theme_mod<C: EscapeContext>(&self, ctx: &mut C) {
        deprecated_function(
            ctx,
            b"WP_Customize_Setting::_update_theme_mod",
            b"4.4.0",
            b"WP_Customize_Setting::update()",
            false,
        );
    }

    /// `WP_Customize_Setting::_update_option()` (deprecated 4.4.0).
    pub fn _update_option<C: EscapeContext>(&self, ctx: &mut C) {
        deprecated_function(
            ctx,
            b"WP_Customize_Setting::_update_option",
            b"4.4.0",
            b"WP_Customize_Setting::update()",
            false,
        );
    }
}

/// `WP_Customize_Custom_CSS_Setting` (`wp-includes/customize/class-wp-customize-custom-css-setting.php`).
#[derive(Debug, Clone, Default)]
pub struct CustomCssSetting {
    /// `$stylesheet`: the theme the CSS belongs to (`custom_css[$stylesheet]`).
    pub stylesheet: String,
    /// `$this->post_value( null )`.
    pub post_value: Option<Value>,
    /// `$is_previewed`.
    pub is_previewed: bool,
}

impl CustomCssSetting {
    /// `WP_Customize_Custom_CSS_Setting::filter_previewed_wp_get_custom_css( $css, $stylesheet )`.
    pub fn filter_previewed_wp_get_custom_css(&self, css: Value, stylesheet: &str) -> Value {
        if stylesheet == self.stylesheet
            && let Some(customized) = self.post_value.as_ref().filter(|v| !matches!(v, Value::Null))
        {
            return customized.clone();
        }
        css
    }

}

#[cfg(test)]
mod option_preview_tests {
    use super::*;

    fn option(id: &str) -> MultidimensionalSetting {
        MultidimensionalSetting::new(id, "option", Value::String(b"default".to_vec()))
    }

    #[test]
    fn option_preview_suspension_is_counted_per_option() {
        let mut agg = AggregatedMultidimensionals::default();
        let a = option("blogname");
        let b = option("blogname");
        assert!(!a.is_option_preview_suspended(&agg));
        a.suspend_option_preview(&mut agg);
        b.suspend_option_preview(&mut agg);
        assert!(a.is_option_preview_suspended(&agg));
        a.resume_option_preview(&mut agg);
        assert!(b.is_option_preview_suspended(&agg));
        b.resume_option_preview(&mut agg);
        assert!(!a.is_option_preview_suspended(&agg));
        // Resuming an option that is not suspended does nothing.
        a.resume_option_preview(&mut agg);
        assert!(agg.suspended_option_previews.is_empty());
        // Only option settings can be suspended.
        let mod_setting = MultidimensionalSetting::new("blogname", "theme_mod", Value::Null);
        mod_setting.suspend_option_preview(&mut agg);
        assert!(!mod_setting.is_option_preview_suspended(&agg));
    }

    #[test]
    fn end_saving_resumes_the_option_preview() {
        let mut agg = AggregatedMultidimensionals::default();
        let mut setting = option("blogdescription");
        setting.is_saving = true;
        setting.suspend_option_preview(&mut agg);
        setting.end_saving(&mut agg);
        assert!(!setting.is_saving);
        assert!(!setting.is_option_preview_suspended(&agg));
    }

    #[test]
    fn preview_filter_uses_post_value_then_default() {
        let mut agg = AggregatedMultidimensionals::default();
        let mut setting = option("blogname");
        let original = || Value::String(b"stored".to_vec());
        // Not previewed for this blog.
        assert_eq!(setting._preview_filter(&agg, original(), 1), original());
        setting.previewed_blog_id = Some(1);
        assert_eq!(setting._preview_filter(&agg, original(), 2), original());
        assert_eq!(
            setting._preview_filter(&agg, original(), 1),
            Value::String(b"default".to_vec())
        );
        setting.post_value = Some(Value::String(b"posted".to_vec()));
        assert_eq!(
            setting._preview_filter(&agg, original(), 1),
            Value::String(b"posted".to_vec())
        );
        setting.suspend_option_preview(&mut agg);
        assert_eq!(setting._preview_filter(&agg, original(), 1), original());
    }

    #[test]
    fn sanitize_option_value_suspends_preview_and_collects_errors() {
        let mut agg = AggregatedMultidimensionals::default();
        let setting = option("admin_email");
        let value = setting.sanitize_option_value(&mut agg, Value::String(b"x".to_vec()), |name, v| {
            assert_eq!(name, "admin_email");
            (
                v,
                vec![
                    ("invalid_admin_email".into(), "Bad email.".into(), "error".into()),
                    ("note".into(), "Ignored.".into(), "updated".into()),
                ],
            )
        });
        assert!(!setting.is_option_preview_suspended(&agg));
        let Value::Object { class, properties } = value else {
            panic!("expected WP_Error");
        };
        assert_eq!(class, "WP_Error");
        let Some(Value::Array(errors)) = properties.get_bytes(b"errors") else {
            panic!()
        };
        assert_eq!(errors.iter().count(), 1);
        assert!(errors.get_bytes(b"invalid_admin_email").is_some());

        let clean = setting.sanitize_option_value(&mut agg, Value::Int(5), |_, v| (v, vec![]));
        assert_eq!(clean, Value::Int(5));
    }

    #[test]
    fn set_root_value_dispatches_by_type() {
        let mut seen = None;
        assert!(option("blogname").set_root_value(
            None,
            Value::Int(1),
            |name, _, autoload| {
                seen = Some((name.to_owned(), autoload));
                true
            },
            |_, _| panic!(),
        ));
        assert_eq!(seen, Some(("blogname".to_owned(), true)));
        let mut mod_set = None;
        assert!(
            MultidimensionalSetting::new("header_textcolor", "theme_mod", Value::Null)
                .set_root_value(Some(false), Value::Int(2), |_, _, _| panic!(), |name, _| {
                    mod_set = Some(name.to_owned());
                })
        );
        assert_eq!(mod_set.as_deref(), Some("header_textcolor"));
        assert!(
            !MultidimensionalSetting::new("x", "custom", Value::Null).set_root_value(
                None,
                Value::Null,
                |_, _, _| panic!(),
                |_, _| panic!()
            )
        );
    }

    #[test]
    fn custom_css_filter_only_replaces_its_own_stylesheet() {
        let css = || Value::String(b"body{}".to_vec());
        let mut setting = CustomCssSetting {
            stylesheet: "twentytwentyfive".into(),
            post_value: None,
            is_previewed: true,
        };
        assert_eq!(setting.filter_previewed_wp_get_custom_css(css(), "twentytwentyfive"), css());
        setting.post_value = Some(Value::String(b"a{}".to_vec()));
        assert_eq!(
            setting.filter_previewed_wp_get_custom_css(css(), "twentytwentyfive"),
            Value::String(b"a{}".to_vec())
        );
        assert_eq!(setting.filter_previewed_wp_get_custom_css(css(), "other"), css());
    }
}

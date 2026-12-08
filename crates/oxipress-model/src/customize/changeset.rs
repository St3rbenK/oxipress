//! Changeset persistence of `WP_Customize_Manager` (`wp-includes/class-wp-customize-manager.php`):
//! `changeset_post_id()`, `changeset_data()`, `validate_setting_values()`,
//! `save_changeset_post()`, `_publish_changeset_values()` and `has_published_pages()`, plus
//! `_wp_customize_publish_changeset()` (`wp-includes/theme.php`).
//!
//! The post/option/user operations those methods call (`get_post()`, `wp_insert_post()`,
//! `wp_set_current_user()`, `WP_Customize_Setting::save()`, ...) are reached through
//! [`ChangesetStore`]; the hooks fire on the store's [`HookContext`].

use super::manager::{CustomizeManager, CustomizeSettingEntry};
use chrono::{DateTime, NaiveDateTime};
use oxipress_hooks::{HookContext, apply_filters, do_action};
use oxipress_php::functions_php::wp_json_encode;
use oxipress_php::{Key, PhpArray, Value};

fn key(name: &str) -> Key {
    Key::from_bytes(name.as_bytes().to_vec())
}

fn text(s: &str) -> Value {
    Value::String(s.as_bytes().to_vec())
}

fn php_str(v: &Value) -> String {
    String::from_utf8_lossy(&v.to_string_bytes()).into_owned()
}

fn key_string(k: &Key) -> String {
    match k {
        Key::Int(i) => i.to_string(),
        Key::String(s) => String::from_utf8_lossy(s).into_owned(),
    }
}

/// `new WP_Error( $code, $message, $data )`.
pub fn wp_error(code: &str, message: &str, data: Option<Value>) -> Value {
    let mut errors = PhpArray::new();
    let mut error_data = PhpArray::new();
    let mut messages = PhpArray::new();
    messages.insert(Key::Int(0), text(message));
    errors.insert(key(code), Value::Array(messages));
    if let Some(data) = data {
        error_data.insert(key(code), data);
    }
    let mut properties = PhpArray::new();
    properties.insert(key("errors"), Value::Array(errors));
    properties.insert(key("error_data"), Value::Array(error_data));
    Value::Object {
        class: "WP_Error".to_owned(),
        properties,
    }
}

/// `is_wp_error( $thing )`.
pub fn is_wp_error(value: &Value) -> bool {
    matches!(value, Value::Object { class, .. } if class == "WP_Error")
}

/// `WP_Error::has_errors()`.
fn wp_error_has_errors(value: &Value) -> bool {
    match value {
        Value::Object { properties, .. } => properties
            .get(&key("errors"))
            .is_some_and(|e| matches!(e, Value::Array(a) if a.iter().next().is_some())),
        _ => false,
    }
}

/// `WP_Error::get_error_code()`.
fn wp_error_code(value: &Value) -> String {
    match value {
        Value::Object { properties, .. } => match properties.get(&key("errors")) {
            Some(Value::Array(errors)) => errors
                .iter()
                .next()
                .map(|(k, _)| key_string(k))
                .unwrap_or_default(),
            _ => String::new(),
        },
        _ => String::new(),
    }
}

/// `mysql2date( 'U', $date, false )` for a GMT `Y-m-d H:i:s` date.
fn mysql_gmt_to_unix(date: &str) -> i64 {
    NaiveDateTime::parse_from_str(date, "%Y-%m-%d %H:%M:%S")
        .map(|d| d.and_utc().timestamp())
        .unwrap_or(0)
}

/// `gmdate( $format, $timestamp )` for `Y-m-d H:i:s`-like chrono formats.
fn gmdate(format: &str, timestamp: i64) -> String {
    DateTime::from_timestamp(timestamp, 0)
        .map(|d| d.format(format).to_string())
        .unwrap_or_default()
}

/// The WordPress operations `WP_Customize_Manager`'s changeset methods depend on.
pub trait ChangesetStore: HookContext {
    /// `WP_Customize_Manager::find_changeset_post_id( $uuid )`.
    fn find_changeset_post_id(&mut self, uuid: &str) -> Option<i64>;
    /// A field of `get_post( $post_id )` (`post_type`, `post_status`, `post_name`,
    /// `post_parent`, `post_content`, `post_date_gmt`), `None` when the post does not exist.
    fn post_field(&mut self, post_id: i64, field: &str) -> Option<String>;
    /// `wp_get_post_autosave( $post_id, $user_id )->ID`.
    fn get_post_autosave(&mut self, post_id: i64, user_id: i64) -> Option<i64>;
    /// `is_user_logged_in()`.
    fn is_user_logged_in(&mut self) -> bool;
    /// `get_current_user_id()`.
    fn current_user_id(&mut self) -> i64;
    /// `wp_set_current_user( $id )`.
    fn set_current_user(&mut self, user_id: i64);
    /// `current_user_can( $capability )`.
    fn current_user_can(&mut self, capability: &str) -> bool;
    /// `wp_generate_uuid4()`.
    fn generate_uuid4(&mut self) -> String;
    /// `time()`.
    fn now(&mut self) -> i64;
    /// `get_date_from_gmt( $date_gmt )`.
    fn get_date_from_gmt(&mut self, date_gmt: &str) -> String;
    /// `current_time( 'mysql' )`.
    fn current_time_mysql_local(&mut self) -> String;
    /// `wp_insert_post( wp_slash( $postarr ), true )`.
    fn insert_post(&mut self, postarr: &PhpArray) -> Result<i64, Value>;
    /// `wp_update_post( wp_slash( $postarr ), true )`.
    fn update_post(&mut self, postarr: &PhpArray) -> Result<i64, Value>;
    /// `wp_create_post_autosave( wp_slash( $post_data ) )`.
    fn create_post_autosave(&mut self, post_data: &PhpArray) -> Result<i64, Value>;
    /// `wp_delete_post( $post_id, true )`.
    fn delete_post(&mut self, post_id: i64);
    /// `switch_theme( $stylesheet )`.
    fn switch_theme(&mut self, stylesheet: &str);
    /// `get_option( $option )`.
    fn get_option(&mut self, option: &str) -> Value;
    /// `update_option( $option, $value )`.
    fn update_option(&mut self, option: &str, value: Value) -> bool;
    /// `WP_Customize_Setting::validate( $value )`.
    fn validate_setting(&mut self, setting: &CustomizeSettingEntry, value: &Value) -> Value;
    /// `WP_Customize_Setting::sanitize( $value )`.
    fn sanitize_setting(&mut self, setting: &CustomizeSettingEntry, value: &Value) -> Value;
    /// `WP_Customize_Setting::check_capabilities()`.
    fn setting_check_capabilities(&mut self, setting: &CustomizeSettingEntry) -> bool {
        self.current_user_can(&setting.capability)
    }
    /// `WP_Customize_Setting::save()`, with `$setting->capability` as given.
    fn save_setting(&mut self, setting: &CustomizeSettingEntry);
    /// `WP_Customize_Setting::value()`.
    fn setting_value(&mut self, setting: &CustomizeSettingEntry) -> Value;
    /// `0 !== count( get_pages( array( 'number' => 1, 'hierarchical' => 0 ) ) )`.
    fn has_pages(&mut self) -> bool;
    /// `wp_get_post_revisions( $post_id, array( 'check_enabled' => false ) )`: `(ID, post_name)`.
    fn post_revisions(&mut self, post_id: i64) -> Vec<(i64, String)>;
    /// The `$wpdb->update()` + `clean_post_cache()` that turns an autosave revision into an
    /// `auto-draft` changeset named `$uuid` with no parent.
    fn detach_autosave_revision(&mut self, revision_id: i64, uuid: &str);
    /// `wp_revisions_enabled( $post )`.
    fn revisions_enabled(&mut self, post_id: i64) -> bool;
    /// `WP_Customize_Manager::trash_changeset_post( $post_id )`.
    fn trash_changeset_post(&mut self, post_id: i64);
    /// `WP_Customize_Manager::register_controls()` followed by `do_action( 'customize_register' )`.
    fn register_customize_settings(&mut self, manager: &mut CustomizeManager);
}

/// Arguments of `WP_Customize_Manager::save_changeset_post( $args )`.
#[derive(Debug, Clone, Default)]
pub struct SaveChangesetArgs {
    pub status: Option<String>,
    pub title: Option<String>,
    /// Setting ID => params array (or `Value::Null` to remove the setting from the changeset).
    pub data: PhpArray,
    pub date_gmt: Option<String>,
    /// `None` means `get_current_user_id()`.
    pub user_id: Option<i64>,
    pub starter_content: bool,
    pub autosave: bool,
}

impl CustomizeManager {
    /// `WP_Customize_Manager::get_changeset_post_data( $post_id )` through the store.
    fn changeset_post_data_from<S: ChangesetStore>(
        store: &mut S,
        post_id: i64,
    ) -> Result<PhpArray, &'static str> {
        let looked_up = (post_id > 0)
            .then(|| {
                let post_type = store.post_field(post_id, "post_type")?;
                let parent = store
                    .post_field(post_id, "post_parent")
                    .and_then(|p| p.parse().ok())
                    .unwrap_or(0);
                let content = store.post_field(post_id, "post_content").unwrap_or_default();
                Some((post_type, parent, content))
            })
            .flatten();
        let parent_type = looked_up
            .as_ref()
            .filter(|(post_type, _, _)| post_type == "revision")
            .and_then(|(_, parent, _)| store.post_field(*parent, "post_type"));
        Self::get_changeset_post_data(post_id, |_| looked_up, |_| parent_type)
    }

    /// `WP_Customize_Manager::changeset_post_id()`.
    pub fn changeset_post_id<S: ChangesetStore>(&mut self, store: &mut S) -> Option<i64> {
        if !self.changeset_post_id_resolved && self.changeset_post_id.is_none() {
            let uuid = self.changeset_uuid.clone();
            self.changeset_post_id = store.find_changeset_post_id(&uuid).filter(|id| *id > 0);
        }
        self.changeset_post_id_resolved = true;
        self.changeset_post_id
    }

    /// `WP_Customize_Manager::changeset_data()`: the changeset's data, with the current user's
    /// autosave revision on top when `autosaved()`.
    pub fn changeset_data<S: ChangesetStore>(&mut self, store: &mut S) -> PhpArray {
        if self.changeset_data_loaded {
            return self.changeset_data.clone();
        }
        let mut loaded: Option<PhpArray> = None;
        if let Some(changeset_post_id) = self.changeset_post_id(store) {
            if self.autosaved() && store.is_user_logged_in() {
                let user_id = store.current_user_id();
                if let Some(autosave_id) = store.get_post_autosave(changeset_post_id, user_id)
                    && let Ok(data) = Self::changeset_post_data_from(store, autosave_id)
                {
                    loaded = Some(data);
                }
            }
            if loaded.is_none() {
                loaded = Some(
                    Self::changeset_post_data_from(store, changeset_post_id).unwrap_or_default(),
                );
            }
        }
        self.changeset_data = loaded.unwrap_or_default();
        self.changeset_data_loaded = true;
        self.changeset_data.clone()
    }

    /// `WP_Customize_Manager::validate_setting_values( $setting_values, $options )`.
    ///
    /// Returns setting ID => `true` or a `WP_Error` object.
    pub fn validate_setting_values<S: ChangesetStore>(
        &self,
        store: &mut S,
        setting_values: &PhpArray,
        validate_capability: bool,
        validate_existence: bool,
    ) -> PhpArray {
        let mut validities = PhpArray::new();
        for (setting_key, unsanitized_value) in setting_values.iter() {
            let setting_id = key_string(setting_key);
            let Some(setting) = self.get_setting(&setting_id).cloned() else {
                if validate_existence {
                    validities.insert(
                        setting_key.clone(),
                        wp_error(
                            "unrecognized",
                            "Setting does not exist or is unrecognized.",
                            None,
                        ),
                    );
                }
                continue;
            };
            let mut validity = if validate_capability && !store.current_user_can(&setting.capability)
            {
                wp_error(
                    "unauthorized",
                    "Unauthorized to modify setting due to capability.",
                    None,
                )
            } else {
                if matches!(unsanitized_value, Value::Null) {
                    continue;
                }
                store.validate_setting(&setting, unsanitized_value)
            };
            if !is_wp_error(&validity) {
                let late_validity = apply_filters(
                    store,
                    &format!("customize_validate_{}", setting.id),
                    wp_error_empty(),
                    &[unsanitized_value.clone(), Value::Null],
                );
                if is_wp_error(&late_validity) && wp_error_has_errors(&late_validity) {
                    validity = late_validity;
                }
            }
            if !is_wp_error(&validity) {
                let value = store.sanitize_setting(&setting, unsanitized_value);
                if matches!(value, Value::Null) {
                    validity = Value::Bool(false);
                } else if is_wp_error(&value) {
                    validity = value;
                }
            }
            if matches!(validity, Value::Bool(false)) {
                validity = wp_error("invalid_value", "Invalid value.", None);
            }
            validities.insert(setting_key.clone(), validity);
        }
        validities
    }

    /// `WP_Customize_Manager::save_changeset_post( $args )`.
    ///
    /// Returns the response array (`setting_validities`) or a `WP_Error`.
    pub fn save_changeset_post<S: ChangesetStore>(
        &mut self,
        store: &mut S,
        mut args: SaveChangesetArgs,
    ) -> Result<PhpArray, Value> {
        let user_id = match args.user_id {
            Some(id) => id,
            None => store.current_user_id(),
        };
        let changeset_post_id = self.changeset_post_id(store);
        if let Some(post_id) = changeset_post_id {
            let existing_status = store.post_field(post_id, "post_status").unwrap_or_default();
            if existing_status == "publish" || existing_status == "trash" {
                let mut data = PhpArray::new();
                data.insert(key("next_changeset_uuid"), text(&store.generate_uuid4()));
                return Err(wp_error(
                    "changeset_already_published",
                    "The previous set of changes has already been published. Please try saving your current set of changes again.",
                    Some(Value::Array(data)),
                ));
            }
            // `$existing_changeset_data` only feeds the (unused) `$changed_setting_ids`; its
            // retrieval error is still returned.
            Self::changeset_post_data_from(store, post_id)
                .map_err(|code| wp_error(code, "", None))?;
        }

        let status = args.status.clone().filter(|s| !s.is_empty());
        // Fail if attempting to publish but publish hook is missing.
        if status.as_deref() == Some("publish")
            && matches!(
                store.hooks().has_action(
                    "transition_post_status",
                    Some("_wp_customize_publish_changeset"),
                    None
                ),
                Value::Bool(false)
            )
        {
            return Err(wp_error("missing_publish_callback", "", None));
        }

        // Validate date.
        let now = gmdate("%Y-%m-%d %H:%M:59", store.now());
        let date_gmt = args.date_gmt.clone().filter(|d| !d.is_empty());
        let mut is_future_dated = false;
        if let Some(date_gmt) = &date_gmt {
            is_future_dated = mysql_gmt_to_unix(date_gmt) > mysql_gmt_to_unix(&now);
            if !is_future_dated {
                return Err(wp_error(
                    "not_future_date",
                    "You must supply a future date to schedule.",
                    None,
                ));
            }
            if !self.is_theme_active() && (status.as_deref() == Some("future") || is_future_dated)
            {
                return Err(wp_error("cannot_schedule_theme_switches", "", None));
            }
            let will_remain_auto_draft = status.is_none()
                && changeset_post_id.is_none_or(|id| {
                    store.post_field(id, "post_status").as_deref() == Some("auto-draft")
                });
            if will_remain_auto_draft {
                return Err(wp_error(
                    "cannot_supply_date_for_auto_draft_changeset",
                    "",
                    None,
                ));
            }
        } else if let Some(post_id) = changeset_post_id
            && status.as_deref() == Some("future")
        {
            let post_date_gmt = store.post_field(post_id, "post_date_gmt").unwrap_or_default();
            if mysql_gmt_to_unix(&post_date_gmt) <= mysql_gmt_to_unix(&now) {
                return Err(wp_error(
                    "not_future_date",
                    "You must supply a future date to schedule.",
                    None,
                ));
            }
        }
        let status = if is_future_dated && status.as_deref() == Some("publish") {
            Some("future".to_owned())
        } else {
            status
        };

        // Validate autosave param.
        if args.autosave {
            if date_gmt.is_some() {
                return Err(wp_error("illegal_autosave_with_date_gmt", "", None));
            } else if status.is_some() {
                return Err(wp_error("illegal_autosave_with_status", "", None));
            } else if user_id != 0 && store.current_user_id() != user_id {
                return Err(wp_error("illegal_autosave_with_non_current_user", "", None));
            }
        }

        let update_transactionally = status.is_some();
        let allow_revision = status.is_some();

        // Amend post values with any supplied data.
        for (setting_key, setting_params) in args.data.clone().iter() {
            if let Value::Array(params) = setting_params
                && let Some(value) = params.get(&key("value"))
            {
                self.set_post_value(store, &key_string(setting_key), value.clone());
            }
        }

        let post_values = self.unsanitized_post_values(true, false);
        let post_value_ids: Vec<String> = post_values.iter().map(|(k, _)| key_string(k)).collect();
        self.add_dynamic_settings(store, &post_value_ids);

        do_action(store, "customize_save_validation_before", &[Value::Null]);

        // Validate settings.
        let mut validated_values = PhpArray::new();
        for (setting_key, _) in args.data.iter() {
            validated_values.insert(setting_key.clone(), Value::Null);
        }
        for (setting_key, value) in post_values.iter() {
            validated_values.insert(setting_key.clone(), value.clone());
        }
        let setting_validities =
            self.validate_setting_values(store, &validated_values, true, true);
        let invalid_setting_count = setting_validities
            .iter()
            .filter(|(_, v)| is_wp_error(v))
            .count();

        if update_transactionally && invalid_setting_count > 0 {
            let message = if invalid_setting_count == 1 {
                "Unable to save due to 1 invalid setting.".to_owned()
            } else {
                format!("Unable to save due to {invalid_setting_count} invalid settings.")
            };
            let mut response = PhpArray::new();
            response.insert(
                key("setting_validities"),
                Value::Array(setting_validities),
            );
            response.insert(key("message"), text(&message));
            return Err(wp_error("transaction_fail", "", Some(Value::Array(response))));
        }

        // Obtain/merge data for changeset.
        let original_changeset_data =
            Self::changeset_post_data_from(store, changeset_post_id.unwrap_or(0));
        let mut data = original_changeset_data.clone().unwrap_or_default();

        // Ensure that all post values are included in the changeset data.
        for (setting_key, post_value) in post_values.iter() {
            let mut params = match args.data.get(setting_key) {
                Some(Value::Array(params)) => params.clone(),
                _ => PhpArray::new(),
            };
            if params.get(&key("value")).is_none_or(|v| matches!(v, Value::Null)) {
                params.insert(key("value"), post_value.clone());
            }
            args.data.insert(setting_key.clone(), Value::Array(params));
        }

        let stylesheet = self.stylesheet.clone();
        let date_modified_gmt = gmdate("%Y-%m-%d %H:%M:%S", store.now());
        for (setting_key, setting_params) in args.data.iter() {
            let setting_id = key_string(setting_key);
            let Some(setting) = self.get_setting(&setting_id).cloned() else {
                continue;
            };
            if !store.setting_check_capabilities(&setting) {
                continue;
            }
            // Skip updating changeset for invalid setting values.
            if setting_validities.get(setting_key).is_some_and(is_wp_error) {
                continue;
            }
            let changeset_setting_id = if setting.kind == "theme_mod" {
                format!("{stylesheet}::{setting_id}")
            } else {
                setting_id.clone()
            };
            let changeset_key = key(&changeset_setting_id);
            match setting_params {
                Value::Null => {
                    data.remove(&changeset_key);
                }
                params => {
                    let existing = match data.get(&changeset_key) {
                        Some(Value::Array(existing)) => existing.clone(),
                        _ => PhpArray::new(),
                    };
                    // Merge any additional setting params with the existing params.
                    let mut merged = existing.clone();
                    if let Value::Array(params) = params {
                        for (k, v) in params.iter() {
                            merged.insert(k.clone(), v.clone());
                        }
                    }
                    // Skip updating setting params if unchanged.
                    if data.get(&changeset_key).is_some() && existing == merged {
                        continue;
                    }
                    merged.insert(key("type"), text(&setting.kind));
                    merged.insert(key("user_id"), Value::Int(user_id));
                    merged.insert(key("date_modified_gmt"), text(&date_modified_gmt));
                    if !args.starter_content {
                        merged.remove(&key("starter_content"));
                    }
                    data.insert(changeset_key, Value::Array(merged));
                }
            }
        }

        let mut filter_context = PhpArray::new();
        filter_context.insert(key("uuid"), text(&self.changeset_uuid));
        filter_context.insert(
            key("title"),
            args.title.as_deref().map_or(Value::Null, text),
        );
        filter_context.insert(key("status"), status.as_deref().map_or(Value::Null, text));
        filter_context.insert(
            key("date_gmt"),
            date_gmt.as_deref().map_or(Value::Null, text),
        );
        filter_context.insert(
            key("post_id"),
            changeset_post_id.map_or(Value::Null, Value::Int),
        );
        filter_context.insert(
            key("previous_data"),
            Value::Array(original_changeset_data.clone().unwrap_or_default()),
        );
        filter_context.insert(key("manager"), Value::Null);
        let data = match apply_filters(
            store,
            "customize_changeset_save_data",
            Value::Array(data),
            &[Value::Array(filter_context)],
        ) {
            Value::Array(filtered) => filtered,
            _ => PhpArray::new(),
        };

        // Switch theme if publishing changes now.
        if status.as_deref() == Some("publish") && !self.is_theme_active() {
            self.stop_previewing_theme(store);
            store.switch_theme(&stylesheet);
            store.update_option("theme_switched_via_customizer", Value::Bool(true));
            self.start_previewing_theme(store);
        }

        // Gather the data for wp_insert_post()/wp_update_post().
        let mut post_array = PhpArray::new();
        let content = wp_json_encode(&Value::Array(data), 64 | 128, 512).unwrap_or_default();
        post_array.insert(key("post_content"), Value::String(content));
        if let Some(title) = args.title.as_deref().filter(|t| !t.is_empty() && *t != "0") {
            post_array.insert(key("post_title"), text(title));
        }
        if let Some(post_id) = changeset_post_id {
            post_array.insert(key("ID"), Value::Int(post_id));
        } else {
            post_array.insert(key("post_type"), text("customize_changeset"));
            post_array.insert(key("post_name"), text(&self.changeset_uuid));
            post_array.insert(key("post_status"), text("auto-draft"));
        }
        if let Some(status) = &status {
            post_array.insert(key("post_status"), text(status));
        }
        if status.as_deref() == Some("publish") {
            post_array.insert(key("post_date_gmt"), text("0000-00-00 00:00:00"));
            post_array.insert(key("post_date"), text("0000-00-00 00:00:00"));
        } else if let Some(date_gmt) = &date_gmt {
            post_array.insert(key("post_date_gmt"), text(date_gmt));
            let local = store.get_date_from_gmt(date_gmt);
            post_array.insert(key("post_date"), text(&local));
        } else if let Some(post_id) = changeset_post_id
            && store.post_field(post_id, "post_status").as_deref() == Some("auto-draft")
        {
            // Keep bumping the date for the auto-draft whenever it is modified.
            let local = store.current_time_mysql_local();
            post_array.insert(key("post_date"), text(&local));
            post_array.insert(key("post_date_gmt"), text(""));
        }

        // `_filter_revision_post_has_changed()` and `preserve_insert_changeset_post_content()`
        // consult this while the store writes the post.
        self.store_changeset_revision = allow_revision;

        let result = if let Some(post_id) = changeset_post_id {
            if args.autosave
                && store.post_field(post_id, "post_status").as_deref() != Some("auto-draft")
            {
                post_array.insert(key("post_ID"), Value::Int(post_id));
                post_array.insert(key("post_type"), text("customize_changeset"));
                store.create_post_autosave(&post_array)
            } else {
                post_array.insert(key("edit_date"), Value::Bool(true));
                let result = store.update_post(&post_array);
                // Delete autosave revision for user when the changeset is updated.
                if user_id != 0
                    && let Some(autosave_id) = store.get_post_autosave(post_id, user_id)
                {
                    store.delete_post(autosave_id);
                }
                result
            }
        } else {
            let result = store.insert_post(&post_array);
            if let Ok(new_id) = result {
                self.changeset_post_id = Some(new_id);
                self.changeset_post_id_resolved = true;
            }
            result
        };

        // Reset so changeset_data() will re-populate with updated contents.
        self.changeset_data = PhpArray::new();
        self.changeset_data_loaded = false;

        let mut response = PhpArray::new();
        response.insert(key("setting_validities"), Value::Array(setting_validities));
        match result {
            Ok(_) => Ok(response),
            Err(error) => {
                response.insert(
                    key("changeset_post_save_failure"),
                    text(&wp_error_code(&error)),
                );
                Err(wp_error(
                    "changeset_post_save_failure",
                    "",
                    Some(Value::Array(response)),
                ))
            }
        }
    }

    /// `WP_Customize_Manager::_publish_changeset_values( $changeset_post_id )`.
    pub fn _publish_changeset_values<S: ChangesetStore>(
        &mut self,
        store: &mut S,
        changeset_post_id: i64,
    ) -> Result<bool, Value> {
        let publishing_changeset_data = Self::changeset_post_data_from(store, changeset_post_id)
            .map_err(|code| wp_error(code, "", None))?;
        let changeset_post_name = store
            .post_field(changeset_post_id, "post_name")
            .unwrap_or_default();

        // Temporarily override the changeset context so that it will be read in calls to
        // unsanitized_post_values().
        let previous_changeset_post_id = self.changeset_post_id;
        let previous_resolved = self.changeset_post_id_resolved;
        let previous_changeset_uuid = std::mem::replace(&mut self.changeset_uuid, changeset_post_name);
        let previous_changeset_data =
            std::mem::replace(&mut self.changeset_data, publishing_changeset_data);
        let previous_data_loaded = self.changeset_data_loaded;
        self.changeset_post_id = Some(changeset_post_id);
        self.changeset_post_id_resolved = true;
        self.changeset_data_loaded = true;

        // Identify theme mod settings and user IDs associated with settings to be saved.
        let mut setting_user_ids: Vec<(String, Value)> = Vec::new();
        let mut theme_mod_settings: Vec<(String, PhpArray)> = Vec::new();
        let stylesheet = self.stylesheet.clone();
        for (raw_key, setting_params) in self.changeset_data.iter() {
            let raw_setting_id = key_string(raw_key);
            let Value::Array(params) = setting_params else {
                continue;
            };
            let isset = |name: &str| params.get(&key(name)).is_some_and(|v| !matches!(v, Value::Null));
            let namespaced = raw_setting_id
                .split_once("::")
                .filter(|(sheet, id)| !sheet.is_empty() && !id.is_empty());
            let is_theme_mod_setting = isset("value")
                && isset("type")
                && params.get(&key("type")).map(php_str).as_deref() == Some("theme_mod")
                && namespaced.is_some();
            let actual_setting_id = if is_theme_mod_setting {
                let (sheet, id) = namespaced.unwrap_or_default();
                match theme_mod_settings.iter_mut().find(|(s, _)| s == sheet) {
                    Some((_, settings)) => {
                        settings.insert(key(id), setting_params.clone());
                    }
                    None => {
                        let mut settings = PhpArray::new();
                        settings.insert(key(id), setting_params.clone());
                        theme_mod_settings.push((sheet.to_owned(), settings));
                    }
                }
                (sheet == stylesheet).then(|| id.to_owned())
            } else {
                Some(raw_setting_id.clone())
            };
            if let Some(actual) = actual_setting_id.filter(|id| !id.is_empty() && id != "0")
                && isset("user_id")
            {
                let user = params.get(&key("user_id")).cloned().unwrap_or(Value::Null);
                setting_user_ids.retain(|(id, _)| *id != actual);
                setting_user_ids.push((actual, user));
            }
        }

        let changeset_setting_values = self.unsanitized_post_values(false, true);
        let changeset_setting_ids: Vec<String> = changeset_setting_values
            .iter()
            .map(|(k, _)| key_string(k))
            .collect();
        self.add_dynamic_settings(store, &changeset_setting_ids);

        do_action(store, "customize_save", &[Value::Null]);

        // Ensure that all settings will allow themselves to be saved.
        let mut original_setting_capabilities: Vec<(String, String)> = Vec::new();
        for setting_id in &changeset_setting_ids {
            if !setting_user_ids.iter().any(|(id, _)| id == setting_id)
                && let Some(setting) = self.settings.get_mut(setting_id)
            {
                original_setting_capabilities
                    .push((setting.id.clone(), setting.capability.clone()));
                setting.capability = "exist".to_owned();
            }
        }

        let original_user_id = store.current_user_id();
        for setting_id in &changeset_setting_ids {
            let Some(setting) = self.get_setting(setting_id).cloned() else {
                continue;
            };
            // Set the current user to match the user who saved the value into the changeset.
            match setting_user_ids.iter().find(|(id, _)| id == setting_id) {
                Some((_, user)) => store.set_current_user(user.to_int()),
                None => store.set_current_user(original_user_id),
            }
            store.save_setting(&setting);
        }
        store.set_current_user(original_user_id);

        // Update the stashed theme mod settings, removing the active theme's stashed settings.
        if store.hooks().did_action("switch_theme") > 0 {
            let mut others = PhpArray::new();
            for (sheet, settings) in theme_mod_settings {
                if sheet != stylesheet {
                    others.insert(key(&sheet), Value::Array(settings));
                }
            }
            let stashed = store.get_option("customize_stashed_theme_mods");
            let mut to_update: Option<PhpArray> = None;
            self.update_stashed_theme_mod_settings(
                &others,
                || stashed,
                |value| {
                    to_update = Some(value.clone());
                    true
                },
            );
            if let Some(value) = to_update {
                store.update_option("customize_stashed_theme_mods", Value::Array(value));
            }
        }

        do_action(store, "customize_save_after", &[Value::Null]);

        // Restore original capabilities.
        for (setting_id, capability) in original_setting_capabilities {
            if let Some(setting) = self.settings.get_mut(&setting_id) {
                setting.capability = capability;
            }
        }

        // Restore original changeset data.
        self.changeset_data = previous_changeset_data;
        self.changeset_data_loaded = previous_data_loaded;
        self.changeset_post_id = previous_changeset_post_id;
        self.changeset_post_id_resolved = previous_resolved;
        self.changeset_uuid = previous_changeset_uuid;

        // Convert the autosave revisions into their own auto-draft posts.
        let autosave_name = format!("{changeset_post_id}-autosave");
        for (revision_id, post_name) in store.post_revisions(changeset_post_id) {
            if post_name.contains(&autosave_name) {
                let uuid = store.generate_uuid4();
                store.detach_autosave_revision(revision_id, &uuid);
            }
        }

        Ok(true)
    }

    /// `WP_Customize_Manager::has_published_pages()`.
    pub fn has_published_pages<S: ChangesetStore>(&self, store: &mut S) -> bool {
        if let Some(setting) = self.get_setting("nav_menus_created_posts").cloned()
            && let Value::Array(post_ids) = store.setting_value(&setting)
        {
            for (_, post_id) in post_ids.iter() {
                if store.post_field(post_id.to_int(), "post_type").as_deref() == Some("page") {
                    return true;
                }
            }
        }
        store.has_pages()
    }
}

/// `new WP_Error()`.
fn wp_error_empty() -> Value {
    let mut properties = PhpArray::new();
    properties.insert(key("errors"), Value::Array(PhpArray::new()));
    properties.insert(key("error_data"), Value::Array(PhpArray::new()));
    Value::Object {
        class: "WP_Error".to_owned(),
        properties,
    }
}

/// `_wp_customize_publish_changeset( $new_status, $old_status, $changeset_post )`
/// (`wp-includes/theme.php`), hooked to `transition_post_status`.
///
/// `wp_customize` is the global `$wp_customize`; when `None`, a manager for the changeset's
/// UUID is created with `settings_previewed` off (`stylesheet`/`template`/`theme_name` describe
/// the active theme).
pub fn _wp_customize_publish_changeset<S: ChangesetStore>(
    store: &mut S,
    wp_customize: &mut Option<CustomizeManager>,
    new_status: &str,
    old_status: &str,
    changeset_post_id: i64,
    active_theme: (&str, &str, &str),
) -> bool {
    let post_type = store.post_field(changeset_post_id, "post_type");
    let is_publishing_changeset = post_type.as_deref() == Some("customize_changeset")
        && new_status == "publish"
        && old_status != "publish";
    if !is_publishing_changeset {
        return false;
    }
    let manager = wp_customize.get_or_insert_with(|| {
        let (stylesheet, template, theme_name) = active_theme;
        let mut manager = CustomizeManager::new(stylesheet, template, theme_name);
        manager.changeset_uuid = store
            .post_field(changeset_post_id, "post_name")
            .unwrap_or_default();
        manager.settings_previewed = false;
        manager
    });
    if store.hooks().did_action("customize_register") == 0 {
        // Registers the core settings up front, then does the customize_register action.
        store.register_customize_settings(manager);
    }
    let _ = manager._publish_changeset_values(store, changeset_post_id);
    // Trash the changeset post if revisions are not enabled.
    if !store.revisions_enabled(changeset_post_id) {
        store.trash_changeset_post(changeset_post_id);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct Store {
        hooks: oxipress_hooks::Hooks<Self>,
        posts: BTreeMap<i64, BTreeMap<String, String>>,
        caps: Vec<&'static str>,
        saved: Vec<(String, Value)>,
        options: BTreeMap<String, Value>,
        next_id: i64,
    }

    impl HookContext for Store {
        fn hooks(&mut self) -> &mut oxipress_hooks::Hooks<Self> {
            &mut self.hooks
        }
    }

    impl Store {
        fn post(&mut self, postarr: &PhpArray) -> i64 {
            let id = match postarr.get(&key("ID")) {
                Some(Value::Int(id)) => *id,
                _ => {
                    self.next_id += 1;
                    self.next_id
                }
            };
            let entry = self.posts.entry(id).or_default();
            for (k, v) in postarr.iter() {
                entry.insert(key_string(k), php_str(v));
            }
            id
        }
    }

    impl ChangesetStore for Store {
        fn find_changeset_post_id(&mut self, uuid: &str) -> Option<i64> {
            self.posts
                .iter()
                .find(|(_, p)| p.get("post_name").map(String::as_str) == Some(uuid))
                .map(|(id, _)| *id)
        }
        fn post_field(&mut self, post_id: i64, field: &str) -> Option<String> {
            let post = self.posts.get(&post_id)?;
            Some(post.get(field).cloned().unwrap_or_default())
        }
        fn get_post_autosave(&mut self, _: i64, _: i64) -> Option<i64> {
            None
        }
        fn is_user_logged_in(&mut self) -> bool {
            true
        }
        fn current_user_id(&mut self) -> i64 {
            1
        }
        fn set_current_user(&mut self, _: i64) {}
        fn current_user_can(&mut self, capability: &str) -> bool {
            self.caps.contains(&capability)
        }
        fn generate_uuid4(&mut self) -> String {
            "00000000-0000-4000-8000-000000000000".into()
        }
        fn now(&mut self) -> i64 {
            1_700_000_000 // 2023-11-14 22:13:20 UTC
        }
        fn get_date_from_gmt(&mut self, date_gmt: &str) -> String {
            date_gmt.to_owned()
        }
        fn current_time_mysql_local(&mut self) -> String {
            "2023-11-14 22:13:20".into()
        }
        fn insert_post(&mut self, postarr: &PhpArray) -> Result<i64, Value> {
            Ok(self.post(postarr))
        }
        fn update_post(&mut self, postarr: &PhpArray) -> Result<i64, Value> {
            Ok(self.post(postarr))
        }
        fn create_post_autosave(&mut self, post_data: &PhpArray) -> Result<i64, Value> {
            Ok(self.post(post_data))
        }
        fn delete_post(&mut self, post_id: i64) {
            self.posts.remove(&post_id);
        }
        fn switch_theme(&mut self, _: &str) {}
        fn get_option(&mut self, option: &str) -> Value {
            self.options.get(option).cloned().unwrap_or(Value::Bool(false))
        }
        fn update_option(&mut self, option: &str, value: Value) -> bool {
            self.options.insert(option.to_owned(), value);
            true
        }
        fn validate_setting(&mut self, _: &CustomizeSettingEntry, value: &Value) -> Value {
            if php_str(value) == "bad" {
                wp_error("bad_value", "Bad.", None)
            } else {
                Value::Bool(true)
            }
        }
        fn sanitize_setting(&mut self, _: &CustomizeSettingEntry, value: &Value) -> Value {
            if php_str(value).is_empty() { Value::Null } else { value.clone() }
        }
        fn save_setting(&mut self, setting: &CustomizeSettingEntry) {
            self.saved.push((setting.id.clone(), Value::Null));
        }
        fn setting_value(&mut self, setting: &CustomizeSettingEntry) -> Value {
            setting.default.clone()
        }
        fn has_pages(&mut self) -> bool {
            false
        }
        fn post_revisions(&mut self, _: i64) -> Vec<(i64, String)> {
            Vec::new()
        }
        fn detach_autosave_revision(&mut self, _: i64, _: &str) {}
        fn revisions_enabled(&mut self, _: i64) -> bool {
            false
        }
        fn trash_changeset_post(&mut self, _: i64) {}
        fn register_customize_settings(&mut self, _: &mut CustomizeManager) {}
    }

    fn manager(store: &mut Store) -> CustomizeManager {
        let mut m = CustomizeManager::new("twentyten", "twentyten", "Twenty Ten");
        m.original_stylesheet = "twentyten".into();
        m.changeset_uuid = "11111111-1111-4111-8111-111111111111".into();
        let mut option_args = PhpArray::new();
        option_args.insert(key("type"), text("option"));
        m.add_setting(store, "blogname", &option_args);
        m.add_setting(store, "header_textcolor", &PhpArray::new());
        m
    }

    fn error_code(v: &Value) -> String {
        wp_error_code(v)
    }

    #[test]
    fn validate_setting_values_reports_each_failure() {
        let mut store = Store {
            caps: vec!["edit_theme_options"],
            ..Default::default()
        };
        let m = manager(&mut store);
        let mut values = PhpArray::new();
        values.insert(key("blogname"), text("Site"));
        values.insert(key("header_textcolor"), text("bad"));
        values.insert(key("missing"), text("x"));
        values.insert(key("blogname_empty"), text(""));
        let validities = m.validate_setting_values(&mut store, &values, true, true);
        assert_eq!(validities.get(&key("blogname")), Some(&Value::Bool(true)));
        assert_eq!(error_code(validities.get(&key("header_textcolor")).unwrap()), "bad_value");
        assert_eq!(error_code(validities.get(&key("missing")).unwrap()), "unrecognized");
        // Unknown settings are skipped without `validate_existence`.
        let validities = m.validate_setting_values(&mut store, &values, true, false);
        assert!(validities.get(&key("missing")).is_none());

        // Without the capability every known setting is unauthorized.
        store.caps.clear();
        let validities = m.validate_setting_values(&mut store, &values, true, false);
        assert_eq!(error_code(validities.get(&key("blogname")).unwrap()), "unauthorized");
        // A value sanitized to null is invalid.
        store.caps = vec!["edit_theme_options"];
        let mut empty = PhpArray::new();
        empty.insert(key("blogname"), text(""));
        let validities = m.validate_setting_values(&mut store, &empty, true, true);
        assert_eq!(error_code(validities.get(&key("blogname")).unwrap()), "invalid_value");
    }

    #[test]
    fn save_changeset_post_rejects_invalid_requests() {
        let mut store = Store {
            caps: vec!["edit_theme_options"],
            ..Default::default()
        };
        let mut m = manager(&mut store);
        let err = m
            .save_changeset_post(&mut store, SaveChangesetArgs {
                status: Some("publish".into()),
                ..Default::default()
            })
            .unwrap_err();
        assert_eq!(error_code(&err), "missing_publish_callback");
        let err = m
            .save_changeset_post(&mut store, SaveChangesetArgs {
                date_gmt: Some("2020-01-01 00:00:00".into()),
                ..Default::default()
            })
            .unwrap_err();
        assert_eq!(error_code(&err), "not_future_date");
        let err = m
            .save_changeset_post(&mut store, SaveChangesetArgs {
                date_gmt: Some("2030-01-01 00:00:00".into()),
                ..Default::default()
            })
            .unwrap_err();
        assert_eq!(error_code(&err), "cannot_supply_date_for_auto_draft_changeset");
        let err = m
            .save_changeset_post(&mut store, SaveChangesetArgs {
                status: Some("draft".into()),
                autosave: true,
                ..Default::default()
            })
            .unwrap_err();
        assert_eq!(error_code(&err), "illegal_autosave_with_status");
    }

    #[test]
    fn save_changeset_post_inserts_then_updates_the_changeset() {
        let mut store = Store {
            caps: vec!["edit_theme_options"],
            ..Default::default()
        };
        let mut m = manager(&mut store);
        let mut params = PhpArray::new();
        params.insert(key("value"), text("#ff0000"));
        let mut data = PhpArray::new();
        data.insert(key("header_textcolor"), Value::Array(params));
        let response = m
            .save_changeset_post(&mut store, SaveChangesetArgs {
                data,
                ..Default::default()
            })
            .unwrap();
        let Some(Value::Array(validities)) = response.get(&key("setting_validities")) else {
            panic!()
        };
        assert_eq!(validities.get(&key("header_textcolor")), Some(&Value::Bool(true)));
        let post_id = m.changeset_post_id(&mut store).unwrap();
        let post = store.posts.get(&post_id).unwrap().clone();
        assert_eq!(post["post_type"], "customize_changeset");
        assert_eq!(post["post_status"], "auto-draft");
        assert_eq!(post["post_name"], m.changeset_uuid);
        assert_eq!(
            post["post_content"],
            "{\n    \"twentyten::header_textcolor\": {\n        \"value\": \"#ff0000\",\n        \"type\": \"theme_mod\",\n        \"user_id\": 1,\n        \"date_modified_gmt\": \"2023-11-14 22:13:20\"\n    }\n}"
        );
        let stored = m.changeset_data(&mut store);
        assert!(stored.get(&key("twentyten::header_textcolor")).is_some());

        // Removing the setting with a null param drops it from the changeset.
        let mut data = PhpArray::new();
        data.insert(key("header_textcolor"), Value::Null);
        let mut fresh = manager(&mut store);
        fresh.changeset_uuid = m.changeset_uuid.clone();
        fresh
            .save_changeset_post(&mut store, SaveChangesetArgs {
                data,
                status: Some("draft".into()),
                ..Default::default()
            })
            .unwrap();
        let post = &store.posts[&post_id];
        assert_eq!(post["post_status"], "draft");
        assert_eq!(post["post_content"], "[]");
        // A published changeset cannot be saved again.
        store.posts.get_mut(&post_id).unwrap().insert("post_status".into(), "publish".into());
        let mut again = manager(&mut store);
        again.changeset_uuid = m.changeset_uuid.clone();
        let err = again.save_changeset_post(&mut store, SaveChangesetArgs::default()).unwrap_err();
        assert_eq!(error_code(&err), "changeset_already_published");
    }

    #[test]
    fn has_published_pages_and_publish_values() {
        let mut store = Store {
            caps: vec!["edit_theme_options"],
            ..Default::default()
        };
        let mut m = manager(&mut store);
        assert!(!m.has_published_pages(&mut store));
        let mut postarr = PhpArray::new();
        postarr.insert(key("post_type"), text("customize_changeset"));
        postarr.insert(key("post_name"), text("22222222-2222-4222-8222-222222222222"));
        postarr.insert(
            key("post_content"),
            text("{\"blogname\":{\"value\":\"New\",\"type\":\"option\",\"user_id\":1}}"),
        );
        let id = store.insert_post(&postarr).unwrap();
        assert_eq!(m._publish_changeset_values(&mut store, id), Ok(true));
        assert_eq!(store.saved.iter().map(|(id, _)| id.as_str()).collect::<Vec<_>>(), ["blogname"]);
        // The manager's own changeset context is restored afterwards.
        assert_eq!(m.changeset_uuid, "11111111-1111-4111-8111-111111111111");
        assert!(m._publish_changeset_values(&mut store, 999).is_err());
    }
}

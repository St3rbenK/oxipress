use crate::*;

impl oxipress_feeds::FeedContext for Ctx {
    fn feed_state(&mut self) -> &mut oxipress_feeds::FeedState {
        &mut self.feed
    }
    fn conditional_headers(&self) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
        (
            oxipress_rest::RestContext::request_header(self, "if-none-match"),
            oxipress_rest::RestContext::request_header(self, "if-modified-since"),
        )
    }
    fn request_uri(&self) -> Vec<u8> {
        self.request_uri.clone()
    }
    fn request_is_ssl(&self) -> bool {
        Ctx::is_ssl(self)
    }
    fn request_host(&self) -> Vec<u8> {
        self.request_host.clone()
    }
    /// The only bundled theme is the block theme Twenty Twenty-Five.
    fn is_block_theme(&self) -> bool {
        self.theme.classic.theme.is_none()
    }
    fn theme_supports_html5(&mut self, kind: &str) -> Option<bool> {
        if oxipress_theme::classic::loaded(self).is_none() {
            // _add_default_theme_supports() for block themes.
            return Some(true);
        }
        oxipress_theme::classic::supports::current_theme_supports(
            self,
            "html5",
            &[oxipress_php::Value::String(kind.as_bytes().to_vec())],
        )
        .ok()
    }
    fn version(&self) -> &'static str {
        "7.1.5"
    }
    fn languages_dir(&self) -> Option<std::path::PathBuf> {
        if let Some(config::Constant::String(dir)) = self.wp_constants.get("WP_LANG_DIR")
            && !dir.is_empty()
        {
            return Some(std::path::PathBuf::from(dir));
        }
        crate::login::INSTALL_ROOT
            .get()
            .map(|root| root.join("wp-content/languages"))
    }
    /// WP_ADMIN is defined by every wp-admin entry point.
    fn is_admin(&self) -> bool {
        self.request_uri.starts_with(b"/wp-admin/")
    }
    fn post_password_cookie_matches(&mut self, post_password: &[u8]) -> bool {
        if post_password.is_empty() {
            return true;
        }
        let siteurl = match oxipress_options::get(self, "siteurl", None) {
            Ok(oxipress_php::Value::String(s)) => s,
            _ => return false,
        };
        let cookie_name = format!(
            "wp-postpass_{}",
            oxipress_auth::cookie::CookieNames::new(&siteurl).hash
        );
        let Some((_, cookie_val)) = self
            .cookies
            .iter()
            .find(|(n, _)| *n == cookie_name.as_bytes())
        else {
            return false;
        };
        if oxipress_auth::pluggable::check_password(post_password, cookie_val) {
            return true;
        }
        if let Ok(hash_str) = std::str::from_utf8(cookie_val)
            && (hash_str.starts_with("$P$") || hash_str.starts_with("$H$"))
        {
            return oxipress_auth::class_phpass::PasswordHash::new(8, true)
                .check_password(post_password, hash_str);
        }
        false
    }
    fn kses_one_attr(
        &mut self,
        attr: &[u8],
        element: &[u8],
    ) -> Option<Result<Vec<u8>, oxipress_feeds::FeedError>> {
        Some(
            oxipress_formatting::kses::one_attr(self, attr, element)
                .map_err(|e| oxipress_feeds::FeedError::Unsupported(e.to_string())),
        )
    }
    fn gallery_shortcode(
        &mut self,
        attr: &oxipress_php::PhpArray,
        instance: i64,
    ) -> Option<Result<Vec<u8>, oxipress_feeds::FeedError>> {
        Some(
            oxipress_theme::gallery_shortcode::render(self, attr, instance).map_err(|e| match e {
                oxipress_theme::ThemeError::Unsupported(what) => {
                    oxipress_feeds::FeedError::Unsupported(what)
                }
                other => oxipress_feeds::FeedError::Unsupported(other.to_string()),
            }),
        )
    }
    fn playlist_shortcode(
        &mut self,
        attr: &oxipress_php::PhpArray,
    ) -> Option<Result<Vec<u8>, oxipress_feeds::FeedError>> {
        Some(
            oxipress_theme::playlist_shortcode::render(self, attr).map_err(|e| match e {
                oxipress_theme::ThemeError::Unsupported(what) => {
                    oxipress_feeds::FeedError::Unsupported(what)
                }
                other => oxipress_feeds::FeedError::Unsupported(other.to_string()),
            }),
        )
    }
    fn has_plugin_shortcodes(&self) -> bool {
        !self.plugin_extensions.shortcodes.is_empty()
    }
    fn plugin_shortcode(
        &mut self,
        tag: &[u8],
        attr: &oxipress_php::PhpArray,
        content: Option<&[u8]>,
    ) -> Option<Result<Vec<u8>, oxipress_feeds::FeedError>> {
        if self.plugin_extensions.shortcodes.is_empty() {
            return None;
        }
        let tag_str = std::str::from_utf8(tag).ok()?;
        let reg = self.plugin_extensions.find_shortcode(tag_str)?;
        let rendered = (reg.callback)(self, attr, content, tag_str);
        Some(Ok(rendered.into_bytes()))
    }
    fn block_external_http(&self) -> bool {
        self.block_external_http
    }
    fn update_post_meta(
        &mut self,
        id: i64,
        key: &str,
        value: &[u8],
    ) -> Result<(), oxipress_feeds::FeedError> {
        oxipress_rest::media_writes::set_meta(self, id, key, &oxipress_php::Value::String(value.to_vec()))
            .map_err(|e| oxipress_feeds::FeedError::Unsupported(e.to_string()))
    }
    fn local_oembed(
        &mut self,
        url: &[u8],
        width: i64,
    ) -> Result<Option<oxipress_feeds::LocalOembed>, oxipress_feeds::FeedError> {
        let data = oxipress_rest::oembed::response_data_for_url(self, url, width)
            .map_err(|e| oxipress_feeds::FeedError::Unsupported(e.to_string()))?;
        Ok(data.map(|d| (d.title, d.html)))
    }
    fn enqueue_script(&mut self, handle: &str) -> Result<(), oxipress_feeds::FeedError> {
        if !oxipress_feeds::FeedContext::is_block_theme(self) {
            // Classic themes print the head before the content enqueues it;
            // the late header script's footer printing is not ported.
            return Err(oxipress_feeds::FeedError::Unsupported(format!(
                "late wp_enqueue_script( '{handle}' ) in classic themes"
            )));
        }
        let scripts = &mut oxipress_theme::ThemeContext::theme_state(self).enqueued_scripts;
        if !scripts.iter().any(|h| h == handle) {
            scripts.push(handle.into());
        }
        Ok(())
    }
    fn attachment_url(&mut self, id: i64) -> Result<Option<Vec<u8>>, oxipress_feeds::FeedError> {
        oxipress_theme::attachment::wp_get_attachment_url(self, id).map_err(|e| match e {
            oxipress_theme::ThemeError::Unsupported(what) => oxipress_feeds::FeedError::Unsupported(what),
            other => oxipress_feeds::FeedError::Unsupported(other.to_string()),
        })
    }
    fn enqueue_mediaelement(&mut self, vimeo: bool) -> Result<(), oxipress_feeds::FeedError> {
        let styles = &mut oxipress_blocks::render::RenderContext::render_state(self).enqueued_styles;
        if !styles.iter().any(|h| h == "wp-mediaelement") {
            styles.push("wp-mediaelement".into());
        }
        let scripts = &mut oxipress_theme::ThemeContext::theme_state(self).enqueued_scripts;
        for handle in ["wp-mediaelement", "mediaelement-vimeo"] {
            if (vimeo || handle == "wp-mediaelement") && !scripts.iter().any(|h| h == handle) {
                scripts.push(handle.into());
            }
        }
        Ok(())
    }
    fn enqueue_wp_embed(&mut self) -> Result<(), oxipress_feeds::FeedError> {
        let scripts = &mut oxipress_theme::ThemeContext::theme_state(self).enqueued_scripts;
        if !scripts.iter().any(|h| h == "wp-embed") {
            scripts.push("wp-embed".into());
        }
        Ok(())
    }
    fn oembed_get(
        &mut self,
        url: &str,
        width: i64,
        height: i64,
        discover: bool,
    ) -> Result<Option<Vec<u8>>, oxipress_feeds::FeedError> {
        let args = oxipress_http_client::oembed::OEmbedArgs {
            width: Some(width),
            height: Some(height),
            discover,
        };
        Ok(oxipress_http_client::oembed::wp_oembed_get(self, url, &args).map(|s| s.into_bytes()))
    }
    fn upsert_oembed_cache_post(
        &mut self,
        cached_post_id: Option<i64>,
        key_suffix: &str,
        content: &[u8],
    ) -> Result<(), oxipress_feeds::FeedError> {
        use oxipress_model::{Field, RowContext as _};
        let now_local = oxipress_query::QueryContext::query_current_time(self)?;
        let now_gmt =
            chrono::DateTime::from_timestamp(oxipress_query::QueryContext::query_time(self)?, 0)
                .map(|dt| dt.format("%Y-%m-%d %H:%M:%S").to_string().into_bytes())
                .unwrap_or_else(|| now_local.clone());
        if let Some(id) = cached_post_id {
            self.update_rows(
                "posts",
                &[
                    ("post_content", Field::text(content)),
                    ("post_modified", Field::text(&now_local)),
                    ("post_modified_gmt", Field::text(&now_gmt)),
                ],
                &[("ID", Field::Int(id))],
            )
            .map_err(|_| oxipress_feeds::FeedError::Database)?;
        } else {
            self.insert_row(
                "posts",
                &[
                    ("post_author", Field::Int(0)),
                    ("post_date", Field::text(&now_local)),
                    ("post_date_gmt", Field::text(&now_gmt)),
                    ("post_content", Field::text(content)),
                    ("post_content_filtered", Field::text(b"")),
                    ("post_title", Field::text(b"")),
                    ("post_excerpt", Field::text(b"")),
                    ("post_status", Field::text(b"publish")),
                    ("post_type", Field::text(b"oembed_cache")),
                    ("comment_status", Field::text(b"closed")),
                    ("ping_status", Field::text(b"closed")),
                    ("post_password", Field::text(b"")),
                    ("post_name", Field::text(key_suffix.as_bytes())),
                    ("to_ping", Field::text(b"")),
                    ("pinged", Field::text(b"")),
                    ("post_modified", Field::text(&now_local)),
                    ("post_modified_gmt", Field::text(&now_gmt)),
                    ("post_parent", Field::Int(0)),
                    ("menu_order", Field::Int(0)),
                    ("post_mime_type", Field::text(b"")),
                    ("guid", Field::text(b"")),
                ],
            )
            .map_err(|_| oxipress_feeds::FeedError::Database)?;
        }
        Ok(())
    }
}

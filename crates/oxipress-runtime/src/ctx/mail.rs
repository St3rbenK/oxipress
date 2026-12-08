use crate::*;

impl oxipress_mail::MailContext for Ctx {
    fn mail_config(&self) -> Arc<oxipress_mail::MailConfig> {
        Arc::clone(&self.mail)
    }
    /// network_home_url() is home_url() on a single site.
    fn network_home_url(&mut self) -> Result<Vec<u8>, oxipress_mail::MailError> {
        login::home_url(self, "").map_err(oxipress_mail::MailError::Context)
    }
    /// get_bloginfo( 'charset' ).
    fn blog_charset(&mut self) -> Result<Vec<u8>, oxipress_mail::MailError> {
        let value = oxipress_options::get(self, "blog_charset", None)
            .map_err(|e| oxipress_mail::MailError::Context(e.to_string()))?;
        Ok(match value {
            oxipress_php::Value::String(v) if !v.is_empty() => v,
            _ => b"UTF-8".to_vec(),
        })
    }
    fn mail_time(&mut self) -> i64 {
        oxipress_auth::cookie::AuthContext::now(self)
    }
    /// `fix_phpmailer_messageid()` on `phpmailer_init` in multisite.
    fn phpmailer_hostname(&mut self) -> Option<Vec<u8>> {
        self.is_multisite
            .then(|| ms::functions::fix_phpmailer_messageid(self).into_bytes())
    }
    /// `$_SERVER['SERVER_NAME']`: the Host header without its port.
    fn server_name(&self) -> Vec<u8> {
        let host = &self.request_host;
        match host.iter().rposition(|b| *b == b':') {
            Some(at) if !host.starts_with(b"[") || host[..at].ends_with(b"]") => {
                host[..at].to_vec()
            }
            _ => host.clone(),
        }
    }
}

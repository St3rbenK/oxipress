//! Root entry points `/wp-signup.php` and `/wp-activate.php`, matching
//! WordPress 7.1.5 behavior on single-site and multisite installations.

use crate::admin::multisite_ops;
use crate::{Ctx, login, ms};
use oxipress_feeds::Response;
use oxipress_php::{Key, PhpArray, Value};
use oxipress_query::QueryContext as _;

fn nocache_headers() -> Vec<(String, String)> {
    vec![
        ("Content-Type".into(), "text/html; charset=UTF-8".into()),
        ("X-Robots-Tag".into(), "noindex, nofollow".into()),
        ("Expires".into(), "Wed, 11 Jan 1984 05:00:00 GMT".into()),
        (
            "Cache-Control".into(),
            "no-cache, must-revalidate, max-age=0, no-store, private".into(),
        ),
    ]
}

fn param(arr: &PhpArray, name: &str) -> String {
    match arr.get(&Key::from_bytes(name.as_bytes().to_vec())) {
        Some(Value::String(s)) => String::from_utf8_lossy(s).into_owned(),
        Some(Value::Int(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn col_num(text: &str) -> i64 {
    Value::String(text.as_bytes().to_vec()).to_int()
}

fn registration_url(ctx: &mut Ctx) -> Result<Vec<u8>, String> {
    login::site_url(ctx, "wp-login.php?action=register", Some("login"))
}

fn site_opt_str(ctx: &mut Ctx, key: &str, default: &str) -> String {
    match oxipress_options::site::get(ctx, key, Value::String(default.as_bytes().to_vec())) {
        Ok(Value::String(s)) => String::from_utf8_lossy(&s).into_owned(),
        _ => default.to_string(),
    }
}

fn render_signup_shell(
    ctx: &mut Ctx,
    title: &str,
    content: &str,
    status: u16,
) -> Result<Response, String> {
    let net_name = site_opt_str(ctx, "site_name", "Oxipress");
    let net_name_esc =
        String::from_utf8_lossy(&login::esc_html(ctx, net_name.as_bytes())?).into_owned();
    let title_esc = String::from_utf8_lossy(&login::esc_html(ctx, title.as_bytes())?).into_owned();
    let home_url = multisite_ops::network_home_url(ctx, "");
    let body = format!(
        "<!DOCTYPE html>\n\
         <html lang=\"en-US\">\n\
         <head>\n\
         <meta charset=\"UTF-8\" />\n\
         <meta name=\"robots\" content=\"noindex, nofollow\" />\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1.0\" />\n\
         <title>{title_esc} &#8212; {net_name_esc}</title>\n\
         <style type=\"text/css\">\n\
           body {{ font-family: -apple-system, BlinkMacSystemFont, \"Segoe UI\", Roboto, sans-serif; margin: 2em auto; max-width: 640px; padding: 0 1em; }}\n\
           .mu_register, .wp-activate-container {{ width: 90%; margin: 0 auto; }}\n\
           .error {{ background: #ffebe8; border: 1px solid #c00; padding: 8px 12px; margin: 12px 0; }}\n\
           label {{ display: block; font-weight: 600; margin-top: 10px; }}\n\
           input[type=text], input[type=email] {{ width: 100%; padding: 6px; box-sizing: border-box; }}\n\
           .submit {{ margin-top: 16px; }}\n\
         </style>\n\
         </head>\n\
         <body>\n\
         <div id=\"signup-content\" class=\"widecolumn\">\n\
           <p><a href=\"{home_url}\">&larr; Back to {net_name_esc}</a></p>\n\
           {content}\n\
         </div>\n\
         </body>\n\
         </html>\n"
    );
    Ok(Response {
        status,
        headers: nocache_headers(),
        body: body.into_bytes(),
    })
}

/// `/wp-signup.php`.
pub(crate) fn serve_signup(ctx: &mut Ctx, query: &str) -> Result<Option<Response>, String> {
    if !ctx.is_multisite {
        let loc = registration_url(ctx)?;
        return login::redirect(ctx, nocache_headers(), loc, 302).map(Some);
    }
    if ctx.blog_id != 1 {
        let loc = multisite_ops::network_site_url(ctx, "wp-signup.php").into_bytes();
        return login::redirect(ctx, nocache_headers(), loc, 302).map(Some);
    }

    let get = oxipress_php::functions::parse_str_arrays(query.as_bytes());
    let new_slug = param(&get, "new");
    if !new_slug.is_empty()
        && let Ok(Value::Array(illegal)) =
            oxipress_options::site::get(ctx, "illegal_names", Value::Array(PhpArray::new()))
        && illegal
            .iter()
            .any(|(_, v)| String::from_utf8_lossy(&v.to_string_bytes()) == new_slug)
    {
        let loc = multisite_ops::network_home_url(ctx, "").into_bytes();
        return login::redirect(ctx, nocache_headers(), loc, 302).map(Some);
    }

    let active_signup = site_opt_str(ctx, "registration", "none");
    if active_signup == "none" {
        let html = "<div class=\"mu_register wp-signup-container\">\
                    <h2>Registration has been disabled.</h2>\
                    <p>Site and user registration is currently disabled on this network.</p>\
                    </div>";
        return render_signup_shell(ctx, "Registration Disabled", html, 200).map(Some);
    }

    let mut error_msg = String::new();
    let mut confirmation_html = String::new();
    if ctx.method == "POST" {
        let post = oxipress_php::functions::parse_str_arrays(&ctx.rest_body.0);
        let signup_for = {
            let v = param(&post, "signup_for");
            if v.is_empty() {
                if active_signup == "user" {
                    "user".to_string()
                } else {
                    "blog".to_string()
                }
            } else {
                v
            }
        };
        ms::ms_state(ctx).signup_post = Some(ms::functions::SignupPost {
            form_id: param(&post, "signup_form_id"),
            nonce: param(&post, "_signup_form"),
        });
        // validate_user_form().
        let user = ms::functions::wpmu_validate_user_signup(
            ctx,
            &param(&post, "user_name"),
            &param(&post, "user_email"),
        );
        let field = |result: &PhpArray, name: &str| param(result, name);
        let user_name = field(&user.result, "user_name");
        let user_email = field(&user.result, "user_email");
        let signup_meta = |ctx: &mut Ctx, meta: PhpArray| {
            oxipress_hooks::apply_filters(ctx, "add_signup_meta", Value::Array(meta), &[])
        };
        if signup_for == "blog" && active_signup != "user" {
            // validate_blog_form().
            let blog = ms::functions::wpmu_validate_blog_signup(
                ctx,
                &param(&post, "blogname"),
                &param(&post, "blog_title"),
                Some(&user_name),
            );
            if user.errors.has_errors() {
                error_msg = user.errors.get_error_message("");
            } else if blog.errors.has_errors() {
                error_msg = blog.errors.get_error_message("");
            } else {
                let domain = field(&blog.result, "domain");
                let path = field(&blog.result, "path");
                let blog_title = field(&blog.result, "blog_title");
                let public = if param(&post, "blog_public").is_empty() {
                    1
                } else {
                    col_num(&param(&post, "blog_public"))
                };
                let mut meta = PhpArray::new();
                meta.insert(Key::from_bytes(b"lang_id".to_vec()), Value::Int(1));
                meta.insert(Key::from_bytes(b"public".to_vec()), Value::Int(public));
                let meta = signup_meta(ctx, meta);
                ms::functions::wpmu_signup_blog(
                    ctx, &domain, &path, &blog_title, &user_name, &user_email, meta,
                );
                // confirm_blog_signup().
                let site_url = login::esc_url(ctx, format!("http://{domain}{path}").as_bytes())?;
                let title_esc = login::esc_html(ctx, blog_title.as_bytes())?;
                let email_esc = login::esc_html(ctx, user_email.as_bytes())?;
                confirmation_html = format!(
                    "<div class=\"mu_register wp-signup-container\">\
                     <h2>Congratulations! Your new site, <a href=\"{}\">{}</a>, is almost ready.</h2>\
                     <p>But, before you can start using your site, <strong>you must activate it</strong>.</p>\
                     <p>Check your inbox at <strong>{}</strong> and click the link given.</p>\
                     </div>",
                    String::from_utf8_lossy(&site_url),
                    String::from_utf8_lossy(&title_esc),
                    String::from_utf8_lossy(&email_esc),
                );
            }
        } else if user.errors.has_errors() {
            error_msg = user.errors.get_error_message("");
        } else {
            let meta = signup_meta(ctx, PhpArray::new());
            ms::functions::wpmu_signup_user(ctx, &user_name, &user_email, meta);
            // confirm_user_signup().
            let user_esc = login::esc_html(ctx, user_name.as_bytes())?;
            let email_esc = login::esc_html(ctx, user_email.as_bytes())?;
            confirmation_html = format!(
                "<div class=\"mu_register wp-signup-container\">\
                 <h2>{} is your new username</h2>\
                 <p>But, before you can start using your new username, <strong>you must activate it</strong>.</p>\
                 <p>Check your inbox at <strong>{}</strong> and click the link given.</p>\
                 </div>",
                String::from_utf8_lossy(&user_esc),
                String::from_utf8_lossy(&email_esc),
            );
        }
        ms::ms_state(ctx).signup_post = None;
    }

    if !confirmation_html.is_empty() {
        return render_signup_shell(ctx, "Signup Confirmation", &confirmation_html, 200).map(Some);
    }

    let err_html = if error_msg.is_empty() {
        String::new()
    } else {
        let e = String::from_utf8_lossy(&login::esc_html(ctx, error_msg.as_bytes())?).into_owned();
        format!("<p class=\"error\">{e}</p>")
    };
    let blog_fields = if active_signup == "all" || active_signup == "blog" {
        "<p><label for=\"blogname\">Site Name:</label>\
         <input type=\"text\" name=\"blogname\" id=\"blogname\" /></p>\
         <p><label for=\"blog_title\">Site Title:</label>\
         <input type=\"text\" name=\"blog_title\" id=\"blog_title\" /></p>"
    } else {
        ""
    };
    let action_url = multisite_ops::network_site_url(ctx, "wp-signup.php");
    let nonce_fields = ms::functions::signup_nonce_fields(ctx);
    let form_html = format!(
        "<div class=\"mu_register wp-signup-container\">\n\
         <h2>Get your own account</h2>\n\
         {err_html}\n\
         <form id=\"setupform\" method=\"post\" action=\"{action_url}\">\n\
           <input type=\"hidden\" name=\"signup_for\" value=\"{}\" />\n\
           {nonce_fields}\n\
           <p><label for=\"user_name\">Username:</label>\
              <input type=\"text\" name=\"user_name\" id=\"user_name\" required /></p>\n\
           <p><label for=\"user_email\">Email Address:</label>\
              <input type=\"email\" name=\"user_email\" id=\"user_email\" required /></p>\n\
           {blog_fields}\n\
           <p class=\"submit\"><input type=\"submit\" name=\"submit\" class=\"submit\" value=\"Signup\" /></p>\n\
         </form>\n\
         </div>",
        if active_signup == "user" {
            "user"
        } else {
            "blog"
        }
    );
    render_signup_shell(ctx, "Sign Up", &form_html, 200).map(Some)
}

/// `/wp-activate.php`.
pub(crate) fn serve_activate(ctx: &mut Ctx, query: &str) -> Result<Option<Response>, String> {
    if !ctx.is_multisite {
        let loc = registration_url(ctx)?;
        return login::redirect(ctx, nocache_headers(), loc, 302).map(Some);
    }

    let get = oxipress_php::functions::parse_str_arrays(query.as_bytes());
    let post = if ctx.method == "POST" {
        oxipress_php::functions::parse_str_arrays(&ctx.rest_body.0)
    } else {
        PhpArray::new()
    };
    let gkey = param(&get, "key");
    let pkey = param(&post, "key");
    if !gkey.is_empty() && !pkey.is_empty() && gkey != pkey {
        let html = "<div class=\"wp-activate-container\"><h2>An error occurred during the activation</h2>\
                    <p>A key value mismatch has been detected. Please follow the link provided in your activation email.</p></div>";
        return render_signup_shell(ctx, "Activation Error", html, 400).map(Some);
    }
    let key = if !gkey.is_empty() { gkey } else { pkey };
    if key.is_empty() {
        let action_url = multisite_ops::network_site_url(ctx, "wp-activate.php");
        let html = format!(
            "<div class=\"wp-activate-container\">\n\
             <h2>Activation Key Required</h2>\n\
             <form name=\"activateform\" id=\"activateform\" method=\"post\" action=\"{action_url}\">\n\
               <p><label for=\"key\">Activation Key:</label>\
                  <input type=\"text\" name=\"key\" id=\"key\" value=\"\" size=\"50\" /></p>\n\
               <p class=\"submit\"><input id=\"submit\" type=\"submit\" name=\"Submit\" class=\"submit\" value=\"Activate\" /></p>\n\
             </form>\n\
             </div>"
        );
        return render_signup_shell(ctx, "Activate", &html, 404).map(Some);
    }

    let activation = match ms::functions::wpmu_activate_signup(ctx, &key) {
        Ok(activation) => activation,
        Err(error) if error.get_error_code() == "already_active" => {
            let html = "<div class=\"wp-activate-container\"><h2>Your account is already active.</h2>\
                        <p>This signup has already been activated.</p></div>";
            return render_signup_shell(ctx, "Already Active", html, 200).map(Some);
        }
        Err(error) => {
            let message = login::esc_html(ctx, error.get_error_message("").as_bytes())?;
            let html = format!(
                "<div class=\"wp-activate-container\"><h2>An error occurred during the activation</h2>\
                 <p>{}</p></div>",
                String::from_utf8_lossy(&message)
            );
            return render_signup_shell(ctx, "Activation Error", &html, 200).map(Some);
        }
    };
    let user_login = oxipress_query::QueryContext::query_column(
        ctx,
        &format!(
            "SELECT user_login FROM `{}users` WHERE ID = {}",
            ctx.base_prefix(),
            activation.user_id
        ),
    )
    .map_err(|e| e.to_string())?
    .into_iter()
    .next()
    .map(|login| String::from_utf8_lossy(&login).into_owned())
    .unwrap_or_default();
    let password = activation.password;
    let site_msg = match activation.blog_id {
        Some(blog_id) => {
            let site_url = ms::blogs::get_blogaddress_by_id(ctx, blog_id);
            format!(
                "<p>Your site (#{blog_id}) is now active at <a href=\"{site_url}\">{site_url}</a>.</p>"
            )
        }
        None => String::new(),
    };

    let login_esc =
        String::from_utf8_lossy(&login::esc_html(ctx, user_login.as_bytes())?).into_owned();
    let pass_esc =
        String::from_utf8_lossy(&login::esc_html(ctx, password.as_bytes())?).into_owned();
    let html = format!(
        "<div class=\"wp-activate-container\">\n\
         <h2>Your account is now active!</h2>\n\
         <p>Username: <strong>{login_esc}</strong></p>\n\
         <p>Password: <code>{pass_esc}</code></p>\n\
         {site_msg}\n\
         </div>"
    );
    render_signup_shell(ctx, "Account Active", &html, 200).map(Some)
}

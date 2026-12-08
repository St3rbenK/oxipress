//! `wp-includes/ms-default-filters.php`: the multisite core callbacks,
//! registered at boot on multisite installs.
//!
//! Callbacks whose hooks the runtime requires to stay unhooked (it runs those
//! paths natively) are called where WordPress fires the hook instead:
//! `admin_init` (`wp_schedule_update_network_counts`), `allowed_redirect_hosts`
//! (`redirect_this_site`), `upload_mimes` (`check_upload_mimes`),
//! `upload_size_limit` (`upload_size_limit_filter`), `phpmailer_init`
//! (`fix_phpmailer_messageid`), `template_redirect` (`maybe_redirect_404`),
//! `init` (`maybe_add_existing_user_to_blog`), `switch_blog`
//! (`wp_switch_roles_and_user`), `signup_hidden_fields`
//! (`signup_nonce_fields`), the post hooks (`_update_blog_date_on_post_*`,
//! `_update_posts_count_*`), `deleted_user` (`wp_delete_signup_on_user_delete`)
//! and the `update_network_counts` cron event.

use super::{Ctx, lossy, site_from_value};
use std::sync::Arc;
use oxipress_hooks::{Callback, Registry};
use oxipress_php::Value;

fn add(
    registry: &mut Registry<Ctx>,
    name: &str,
    id: &str,
    priority: i64,
    accepted_args: i64,
    function: impl Fn(&mut Ctx, &[Value]) -> Value + Send + Sync + 'static,
) {
    registry.add(
        name,
        id,
        priority,
        Callback {
            accepted_args,
            function: Arc::new(function),
        },
    );
}

fn arg(args: &[Value], i: usize) -> Value {
    args.get(i).cloned().unwrap_or(Value::Null)
}

fn int(args: &[Value], i: usize) -> i64 {
    args.get(i).map_or(0, Value::to_int)
}

fn text(args: &[Value], i: usize) -> String {
    args.get(i).map(lossy).unwrap_or_default()
}

/// The `$site->id` of a `WP_Site` argument (or a site ID).
fn site_id(args: &[Value], i: usize) -> i64 {
    match args.get(i) {
        Some(value @ (Value::Object { .. } | Value::Array(_))) => {
            site_from_value(value).map_or(0, |site| super::site_int(&site, "id"))
        }
        Some(other) => other.to_int(),
        None => 0,
    }
}

/// Registers the ms-default-filters.php callbacks.
pub fn register(registry: &mut Registry<Ctx>) {
    use super::{blogs, constants, functions as f, site};

    // Functions.
    add(registry, "init", "ms_subdomain_constants", 10, 1, |ctx, _| {
        constants::ms_subdomain_constants(ctx);
        Value::Null
    });
    add(registry, "update_option_blog_public", "update_blog_public", 10, 2, |ctx, args| {
        f::update_blog_public(ctx, &arg(args, 1));
        Value::Null
    });
    add(
        registry,
        "option_users_can_register",
        "users_can_register_signup_filter",
        10,
        1,
        |ctx, _| Value::Bool(f::users_can_register_signup_filter(ctx)),
    );
    add(registry, "site_option_welcome_user_email", "welcome_user_msg_filter", 10, 1, |ctx, args| {
        f::welcome_user_msg_filter(ctx, arg(args, 0))
    });

    // Users.
    add(registry, "wpmu_validate_user_signup", "signup_nonce_check", 10, 1, |ctx, args| {
        f::signup_nonce_check(ctx, arg(args, 0))
    });
    add(registry, "wpmu_new_user", "newuser_notify_siteadmin", 10, 1, |ctx, args| {
        Value::Bool(f::newuser_notify_siteadmin(ctx, int(args, 0)))
    });
    add(registry, "wpmu_activate_user", "add_new_user_to_blog", 10, 3, |ctx, args| {
        f::add_new_user_to_blog(ctx, int(args, 0), &arg(args, 2));
        Value::Null
    });
    add(registry, "wpmu_activate_user", "wpmu_welcome_user_notification", 10, 3, |ctx, args| {
        Value::Bool(f::wpmu_welcome_user_notification(ctx, int(args, 0), &text(args, 1), arg(args, 2)))
    });
    add(registry, "after_signup_user", "wpmu_signup_user_notification", 10, 4, |ctx, args| {
        Value::Bool(f::wpmu_signup_user_notification(
            ctx,
            &text(args, 0),
            &text(args, 1),
            &text(args, 2),
            arg(args, 3),
        ))
    });

    // Blogs.
    add(registry, "wpmu_validate_blog_signup", "signup_nonce_check", 10, 1, |ctx, args| {
        f::signup_nonce_check(ctx, arg(args, 0))
    });
    add(registry, "wpmu_activate_blog", "wpmu_welcome_notification", 10, 5, |ctx, args| {
        Value::Bool(f::wpmu_welcome_notification(
            ctx,
            int(args, 0),
            int(args, 1),
            &text(args, 2),
            &text(args, 3),
            arg(args, 4),
        ))
    });
    add(registry, "after_signup_site", "wpmu_signup_blog_notification", 10, 7, |ctx, args| {
        Value::Bool(f::wpmu_signup_blog_notification(
            ctx,
            &text(args, 0),
            &text(args, 1),
            &text(args, 2),
            &text(args, 3),
            &text(args, 4),
            &text(args, 5),
            arg(args, 6),
        ))
    });
    add(registry, "wp_normalize_site_data", "wp_normalize_site_data", 10, 1, |_, args| {
        match arg(args, 0) {
            Value::Array(data) => Value::Array(site::wp_normalize_site_data(data)),
            other => other,
        }
    });
    add(registry, "wp_validate_site_data", "wp_validate_site_data", 10, 3, |ctx, args| {
        site::wp_validate_site_data_action(ctx, args);
        Value::Null
    });
    let counts_on_update = |ctx: &mut Ctx, args: &[Value]| {
        if let Some(new_site) = args.first().and_then(site_from_value) {
            let old_site = args.get(1).and_then(site_from_value);
            site::wp_maybe_update_network_site_counts_on_update(ctx, &new_site, old_site.as_ref());
        }
        Value::Null
    };
    add(registry, "wp_insert_site", "wp_maybe_update_network_site_counts_on_update", 10, 1, counts_on_update);
    add(registry, "wp_update_site", "wp_maybe_update_network_site_counts_on_update", 10, 2, counts_on_update);
    add(registry, "wp_delete_site", "wp_maybe_update_network_site_counts_on_update", 10, 1, counts_on_update);
    let statuses_on_update = |ctx: &mut Ctx, args: &[Value]| {
        if let Some(new_site) = args.first().and_then(site_from_value) {
            let old_site = args.get(1).and_then(site_from_value);
            site::wp_maybe_transition_site_statuses_on_update(ctx, &new_site, old_site.as_ref());
        }
        Value::Null
    };
    add(registry, "wp_insert_site", "wp_maybe_transition_site_statuses_on_update", 10, 1, statuses_on_update);
    add(registry, "wp_update_site", "wp_maybe_transition_site_statuses_on_update", 10, 2, statuses_on_update);
    add(registry, "wp_update_site", "wp_maybe_clean_new_site_cache_on_update", 10, 2, |ctx, args| {
        if let (Some(new_site), Some(old_site)) = (
            args.first().and_then(site_from_value),
            args.get(1).and_then(site_from_value),
        ) {
            site::wp_maybe_clean_new_site_cache_on_update(ctx, &new_site, &old_site);
        }
        Value::Null
    });
    add(registry, "wp_initialize_site", "wp_initialize_site", 10, 2, |ctx, args| {
        let site_args = match arg(args, 1) {
            Value::Array(site_args) => site_args,
            _ => oxipress_php::PhpArray::new(),
        };
        if let Err(error) = site::wp_initialize_site(ctx, site_id(args, 0), &site_args) {
            tracing::warn!(error = %error.get_error_message(""), "wp_initialize_site failed");
        }
        Value::Null
    });
    add(registry, "wp_initialize_site", "wpmu_log_new_registrations", 100, 2, |ctx, args| {
        let user_id = match arg(args, 1) {
            Value::Array(site_args) => site_args
                .get(&super::k("user_id"))
                .map_or(0, Value::to_int),
            other => other.to_int(),
        };
        f::wpmu_log_new_registrations(ctx, site_id(args, 0), user_id);
        Value::Null
    });
    add(registry, "wp_initialize_site", "newblog_notify_siteadmin", 100, 1, |ctx, args| {
        Value::Bool(f::newblog_notify_siteadmin(ctx, site_id(args, 0)))
    });
    add(registry, "wp_uninitialize_site", "wp_uninitialize_site", 10, 1, |ctx, args| {
        if let Err(error) = site::wp_uninitialize_site(ctx, site_id(args, 0)) {
            tracing::warn!(error = %error.get_error_message(""), "wp_uninitialize_site failed");
        }
        Value::Null
    });
    add(
        registry,
        "update_blog_public",
        "wp_update_blog_public_option_on_site_update",
        1,
        2,
        |ctx, args| {
            site::wp_update_blog_public_option_on_site_update(ctx, int(args, 0), arg(args, 1));
            Value::Null
        },
    );

    // Site meta.
    for action in ["added_blog_meta", "updated_blog_meta", "deleted_blog_meta"] {
        add(registry, action, "wp_cache_set_sites_last_changed", 10, 1, |ctx, _| {
            oxipress_query::ms_site::wp_cache_set_sites_last_changed(ctx);
            Value::Null
        });
    }
    for filter in [
        "get_blog_metadata",
        "add_blog_metadata",
        "update_blog_metadata",
        "delete_blog_metadata",
        // Not `get_blog_metadata_by_mid`: delete_metadata_by_mid() runs
        // natively only while it is unhooked, and the prefilter passes the
        // check through whenever blogmeta exists.
        "update_blog_metadata_by_mid",
        "delete_blog_metadata_by_mid",
        "update_blog_metadata_cache",
    ] {
        add(registry, filter, "wp_check_site_meta_support_prefilter", 10, 1, |ctx, args| {
            site::wp_check_site_meta_support_prefilter(ctx, arg(args, 0))
        });
    }

    // Counts.
    for action in ["wpmu_new_user", "make_spam_user", "make_ham_user"] {
        add(registry, action, "wp_maybe_update_network_user_counts", 10, 0, |ctx, _| {
            f::wp_maybe_update_network_user_counts(ctx, None);
            Value::Null
        });
    }
    for action in [
        "make_spam_blog",
        "make_ham_blog",
        "archive_blog",
        "unarchive_blog",
        "make_delete_blog",
        "make_undelete_blog",
    ] {
        add(registry, action, "wp_maybe_update_network_site_counts", 10, 0, |ctx, _| {
            f::wp_maybe_update_network_site_counts(ctx, None);
            Value::Null
        });
    }

    // Clear cache when options change.
    for action in [
        "update_option_blogname",
        "update_option_siteurl",
        "update_option_post_count",
        "update_option_home",
    ] {
        add(registry, action, "clean_site_details_cache", 10, 0, |ctx, _| {
            blogs::clean_site_details_cache(ctx, 0);
            Value::Null
        });
    }

    // ms_upload_constants() attaches this one too.
    add(
        registry,
        "default_site_option_ms_files_rewriting",
        "__return_true",
        10,
        1,
        |_, _| Value::Bool(true),
    );
}

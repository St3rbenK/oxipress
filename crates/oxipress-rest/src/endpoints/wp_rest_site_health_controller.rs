//! WP_REST_Site_Health_Controller's test routes (`/wp-site-health/v1/tests/*`).
//! The tests themselves are WP_Site_Health methods, which live with the admin
//! screens; RestContext::site_health_test runs them.
use crate::{
    Outcome, RestContext, RestError, RestErrorResponse, RestResponse, can, require_unhooked,
};
use oxipress_php::Value;

/// (route, test name for validate_request_permission and the callback).
pub(crate) const SIZES: &str = "/wp-site-health/v1/directory-sizes";

pub(crate) const TESTS: [(&str, &str); 6] = [
    (
        "/wp-site-health/v1/tests/background-updates",
        "background_updates",
    ),
    (
        "/wp-site-health/v1/tests/loopback-requests",
        "loopback_requests",
    ),
    ("/wp-site-health/v1/tests/https-status", "https_status"),
    (
        "/wp-site-health/v1/tests/dotorg-communication",
        "dotorg_communication",
    ),
    (
        "/wp-site-health/v1/tests/authorization-header",
        "authorization_header",
    ),
    ("/wp-site-health/v1/tests/page-cache", "page_cache"),
];

pub(crate) fn test_name(route: &str) -> Option<&'static str> {
    TESTS.iter().find(|(r, _)| *r == route).map(|(_, t)| *t)
}

/// validate_request_permission( $check ).
pub(crate) fn permission<C: RestContext>(
    ctx: &mut C,
    check: &str,
) -> Result<Result<(), RestErrorResponse>, RestError> {
    require_unhooked(ctx, &format!("site_health_test_rest_capability_{check}"))?;
    if can(ctx, b"view_site_health_checks", &[])? {
        Ok(Ok(()))
    } else {
        Ok(Err(RestErrorResponse {
            code: "rest_forbidden",
            message: "Sorry, you are not allowed to do that.",
            status: crate::auth_required_code(ctx),
        }))
    }
}

/// The WP_Site_Health result array of one test, as a REST response.
pub(crate) fn test<C: RestContext>(ctx: &mut C, check: &str) -> Outcome {
    let result = ctx
        .site_health_test(check)
        .map_err(RestError::Unsupported)?;
    Ok(Ok(RestResponse::new(Value::from_json(result))))
}

/// `WP_REST_Site_Health_Controller::test_background_updates()`.
pub(crate) fn test_background_updates<C: RestContext>(ctx: &mut C) -> Outcome {
    test(ctx, "background_updates")
}

/// `WP_REST_Site_Health_Controller::test_dotorg_communication()`.
pub(crate) fn test_dotorg_communication<C: RestContext>(ctx: &mut C) -> Outcome {
    test(ctx, "dotorg_communication")
}

/// `WP_REST_Site_Health_Controller::test_loopback_requests()`.
pub(crate) fn test_loopback_requests<C: RestContext>(ctx: &mut C) -> Outcome {
    test(ctx, "loopback_requests")
}

/// `WP_REST_Site_Health_Controller::test_https_status()`.
pub(crate) fn test_https_status<C: RestContext>(ctx: &mut C) -> Outcome {
    test(ctx, "https_status")
}

/// `WP_REST_Site_Health_Controller::test_authorization_header()`.
pub(crate) fn test_authorization_header<C: RestContext>(ctx: &mut C) -> Outcome {
    test(ctx, "authorization_header")
}

/// `WP_REST_Site_Health_Controller::test_page_cache()`.
pub(crate) fn test_page_cache<C: RestContext>(ctx: &mut C) -> Outcome {
    test(ctx, "page_cache")
}

/// The test route's callback (register_routes()).
fn callback<C: RestContext>(ctx: &mut C, check: &str) -> Outcome {
    match check {
        "background_updates" => test_background_updates(ctx),
        "loopback_requests" => test_loopback_requests(ctx),
        "https_status" => test_https_status(ctx),
        "dotorg_communication" => test_dotorg_communication(ctx),
        "authorization_header" => test_authorization_header(ctx),
        "page_cache" => test_page_cache(ctx),
        other => test(ctx, other),
    }
}

/// This module's REST handlers (see `crate::handlers`).
pub(crate) fn handlers<C: RestContext + 'static>() -> Vec<crate::handlers::Handler<C>> {
    use crate::handlers::{Handler, READABLE};
    let mut handlers: Vec<Handler<C>> = TESTS
        .iter()
        .map(|(route, _)| {
            Handler::new(route, READABLE, |ctx, c| {
                callback(ctx, test_name(c.route).unwrap_or_default())
            })
        })
        .collect();
    handlers.push(Handler::new(SIZES, READABLE, |ctx, _| sizes(ctx)));
    handlers
}

/// The permission callback of each route.
pub(crate) fn permissions<C: RestContext>() -> Vec<crate::handlers::Permission<C>> {
    use crate::handlers::{Permission, READABLE};
    let mut permissions: Vec<Permission<C>> = TESTS
        .iter()
        .map(|(route, _)| {
            Permission::new(route, READABLE, |ctx, c| {
                permission(ctx, test_name(c.route).unwrap_or_default())
            })
        })
        .collect();
    permissions.push(Permission::new(SIZES, READABLE, |ctx, _| {
        permission(ctx, "directory_sizes")
    }));
    permissions
}

/// get_directory_sizes(): WP_Error( 'not_available', 500 ) when the total
/// size is not available.
pub(crate) fn sizes<C: RestContext>(ctx: &mut C) -> Outcome {
    match ctx.site_health_sizes().map_err(RestError::Unsupported)? {
        Ok(sizes) => Ok(Ok(RestResponse::new(Value::from_json(sizes)))),
        Err(_) => Ok(Err(RestErrorResponse {
            code: "not_available",
            message: "Directory sizes could not be returned.",
            status: 500,
        })),
    }
}

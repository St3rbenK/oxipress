//! query.php conditional tags and comment-status reads for classic
//! templates, answered from the main query and the global post.
use crate::{ThemeContext, ThemeError, page};
use oxipress_query::wp_query::{WpQuery, get_queried_object};

fn unsupported<T>(part: impl Into<String>) -> Result<T, ThemeError> {
    Err(ThemeError::Unsupported(part.into()))
}

/// The main WP_Query of the request.
pub fn main_query<C: ThemeContext>(ctx: &mut C) -> Result<WpQuery, ThemeError> {
    match ctx.theme_state().main.clone() {
        Some(main) => Ok(main),
        None => unsupported("conditional tags without a main query"),
    }
}

/// is_singular().
pub fn is_singular<C: ThemeContext>(ctx: &mut C) -> Result<bool, ThemeError> {
    Ok(main_query(ctx)?.flags.is_singular)
}

/// is_home().
pub fn is_home<C: ThemeContext>(ctx: &mut C) -> Result<bool, ThemeError> {
    Ok(main_query(ctx)?.flags.is_home)
}

/// is_paged().
pub fn is_paged<C: ThemeContext>(ctx: &mut C) -> Result<bool, ThemeError> {
    Ok(main_query(ctx)?.flags.is_paged)
}

/// is_search().
pub fn is_search<C: ThemeContext>(ctx: &mut C) -> Result<bool, ThemeError> {
    Ok(main_query(ctx)?.flags.is_search)
}

/// is_attachment().
pub fn is_attachment<C: ThemeContext>(ctx: &mut C) -> Result<bool, ThemeError> {
    Ok(main_query(ctx)?.flags.is_attachment)
}

/// is_front_page().
pub fn is_front_page<C: ThemeContext>(ctx: &mut C) -> Result<bool, ThemeError> {
    let main = main_query(ctx)?;
    let (queried, _) = get_queried_object(ctx, &main)?;
    page::is_front_page(ctx, &main, &queried)
}

/// comments_open() for the global post.
pub fn comments_open<C: ThemeContext>(ctx: &mut C) -> Result<bool, ThemeError> {
    let post = ctx.feed_state().post.clone();
    crate::comments::comments_open(ctx, post.as_ref())
}

/// pings_open() for the global post.
pub fn pings_open<C: ThemeContext>(ctx: &mut C) -> Result<bool, ThemeError> {
    let post = ctx.feed_state().post.clone();
    let open = post
        .as_ref()
        .is_some_and(|post| oxipress_feeds::content::field(post, "ping_status") == b"open");
    let id = post.as_ref().map_or(0, oxipress_query::wp_query::post_id);
    let filtered = oxipress_hooks::apply_filters(
        ctx,
        "pings_open",
        oxipress_php::Value::Bool(open),
        &[oxipress_php::Value::Int(id)],
    );
    super::take_hook_error(ctx)?;
    Ok(filtered.to_bool())
}

/// is_single().
pub fn is_single<C: ThemeContext>(ctx: &mut C) -> Result<bool, ThemeError> {
    Ok(main_query(ctx)?.flags.is_single)
}

/// is_page().
pub fn is_page<C: ThemeContext>(ctx: &mut C) -> Result<bool, ThemeError> {
    Ok(main_query(ctx)?.flags.is_page)
}

macro_rules! main_flag_tags {
    ($($name:ident),* $(,)?) => {
        $(
            #[doc = concat!("query.php `", stringify!($name), "()`: `$wp_query->", stringify!($name), "()`.")]
            pub fn $name<C: ThemeContext>(ctx: &mut C) -> Result<bool, ThemeError> {
                Ok(oxipress_query::query_tags::$name(&main_query(ctx)?))
            }
        )*
    };
}
main_flag_tags!(
    is_archive,
    is_comment_feed,
    is_date,
    is_day,
    is_embed,
    is_favicon,
    is_month,
    is_robots,
    is_sitemap,
    is_time,
    is_year,
);

/// query.php `is_privacy_policy()`.
pub fn is_privacy_policy<C: ThemeContext>(ctx: &mut C) -> Result<bool, ThemeError> {
    let main = main_query(ctx)?;
    Ok(oxipress_query::query_tags::is_privacy_policy(ctx, &main)?)
}

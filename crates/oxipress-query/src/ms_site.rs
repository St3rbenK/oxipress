//! `wp-includes/ms-site.php` and `wp-includes/ms-network.php` object-cache
//! helpers shared by `WP_Site_Query`, `WP_Network_Query` and the multisite
//! site API: priming, filling and cleaning the `sites`, `blog-details`,
//! `blog_meta` and `networks` cache groups.

use oxipress_hooks::{apply_filters, do_action};
use oxipress_php::{Key, PhpArray, Value};

use crate::{QueryContext, QueryError, Row, key, text, wp_site::WpSite};

fn row_to_array(row: &Row) -> PhpArray {
    let mut arr = PhpArray::new();
    for (col, val) in row {
        arr.insert(
            Key::from_bytes(col.as_bytes().to_vec()),
            match val {
                Some(b) => Value::String(b.clone()),
                None => Value::Null,
            },
        );
    }
    arr
}

fn id_of(arr: &PhpArray, name: &str) -> i64 {
    arr.get(&key(name)).map_or(0, Value::to_int)
}

fn ids_sql(ids: &[i64]) -> String {
    ids.iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

/// `_get_non_cached_ids( $ids, $group )`: IDs without an entry in `group`.
fn non_cached_ids<C: QueryContext>(ctx: &mut C, ids: &[i64], group: &[u8]) -> Vec<i64> {
    let mut out = Vec::new();
    for &id in ids {
        if id <= 0 || out.contains(&id) {
            continue;
        }
        let found = ctx
            .cache()
            .get(&Value::Int(id), group, false)
            .is_ok_and(|lookup| lookup.found);
        if !found {
            out.push(id);
        }
    }
    out
}

/// `_prime_site_caches( $ids, $update_meta_cache = true )`: loads the sites
/// that are not cached yet with one query, then (optionally) their meta.
pub fn _prime_site_caches<C: QueryContext>(
    ctx: &mut C,
    ids: &[i64],
    update_meta_cache: bool,
) -> Result<(), QueryError> {
    let non_cached = non_cached_ids(ctx, ids, b"sites");
    if !non_cached.is_empty() {
        let blogs = format!("{}blogs", ctx.base_prefix());
        let rows = ctx.query_rows(&format!(
            "SELECT * FROM {blogs} WHERE blog_id IN ({})",
            ids_sql(&non_cached)
        ))?;
        let fresh: Vec<PhpArray> = rows.iter().map(row_to_array).collect();
        update_site_cache(ctx, &fresh, false)?;
    }
    if update_meta_cache {
        wp_lazyload_site_meta(ctx, ids)?;
    }
    Ok(())
}

/// `wp_lazyload_site_meta( $site_ids )`. WordPress queues the IDs on the
/// metadata lazyloader, which primes them on the first `get_blog_metadata`
/// read; this runtime has no lazyloader for site meta, so the queued IDs are
/// primed right away through `update_sitemeta_cache()` (same cache contents).
pub fn wp_lazyload_site_meta<C: QueryContext>(
    ctx: &mut C,
    site_ids: &[i64],
) -> Result<(), QueryError> {
    if site_ids.is_empty() {
        return Ok(());
    }
    update_sitemeta_cache(ctx, site_ids).map(|_| ())
}

/// `update_site_cache( $sites, $update_meta_cache = true )`: adds the site
/// rows to the `sites` group and their short details to `blog-details`.
pub fn update_site_cache<C: QueryContext>(
    ctx: &mut C,
    sites: &[PhpArray],
    update_meta_cache: bool,
) -> Result<(), QueryError> {
    if sites.is_empty() {
        return Ok(());
    }
    let mut site_ids = Vec::with_capacity(sites.len());
    for site in sites {
        let id = id_of(site, "blog_id");
        site_ids.push(id);
        let value = Value::Array(site.clone());
        let _ = ctx.cache().add(&Value::Int(id), value.clone(), b"sites", 0);
        let _ = ctx
            .cache()
            .add(&text(format!("{id}short").as_bytes()), value, b"blog-details", 0);
    }
    if update_meta_cache {
        update_sitemeta_cache(ctx, &site_ids)?;
    }
    Ok(())
}

/// `update_sitemeta_cache( $site_ids )` = `update_meta_cache( 'blog', $site_ids )`:
/// caches every `blogmeta` row of the sites in the `blog_meta` group as
/// `meta_key => [ values ]`. Returns the cached arrays keyed by site ID, or
/// false when the `update_blog_metadata_cache` short-circuit (where
/// `wp_check_site_meta_support_prefilter` hooks in) said so.
pub fn update_sitemeta_cache<C: QueryContext>(
    ctx: &mut C,
    site_ids: &[i64],
) -> Result<Value, QueryError> {
    if site_ids.is_empty() {
        return Ok(Value::Bool(false));
    }
    let mut ids_arr = PhpArray::new();
    for (i, id) in site_ids.iter().enumerate() {
        ids_arr.insert(Key::Int(i as i64), Value::Int(*id));
    }
    let check = apply_filters(
        ctx,
        "update_blog_metadata_cache",
        Value::Null,
        &[Value::Array(ids_arr)],
    );
    if !matches!(check, Value::Null) {
        return Ok(check);
    }
    let non_cached = non_cached_ids(ctx, site_ids, b"blog_meta");
    let mut cache: PhpArray = PhpArray::new();
    for &id in site_ids {
        if !non_cached.contains(&id)
            && let Ok(lookup) = ctx.cache().get(&Value::Int(id), b"blog_meta", false)
            && lookup.found
        {
            cache.insert(Key::Int(id), lookup.value);
        }
    }
    if non_cached.is_empty() {
        return Ok(Value::Array(cache));
    }
    let table = format!("{}blogmeta", ctx.base_prefix());
    let rows = ctx.query_rows(&format!(
        "SELECT blog_id, meta_key, meta_value FROM {table} WHERE blog_id IN ({}) ORDER BY meta_id ASC",
        ids_sql(&non_cached)
    ))?;
    let mut grouped: Vec<(i64, PhpArray)> =
        non_cached.iter().map(|id| (*id, PhpArray::new())).collect();
    for row in &rows {
        let arr = row_to_array(row);
        let id = id_of(&arr, "blog_id");
        let meta_key = arr.get(&key("meta_key")).cloned().unwrap_or(Value::Null);
        let meta_value = arr.get(&key("meta_value")).cloned().unwrap_or(Value::Null);
        if let Some((_, metas)) = grouped.iter_mut().find(|(gid, _)| *gid == id) {
            let k = Key::from_bytes(meta_key.to_string_bytes());
            let mut list = match metas.get(&k) {
                Some(Value::Array(list)) => list.clone(),
                _ => PhpArray::new(),
            };
            list.insert(Key::Int(list.len() as i64), meta_value);
            metas.insert(k, Value::Array(list));
        }
    }
    for (id, metas) in grouped {
        let _ = ctx
            .cache()
            .add(&Value::Int(id), Value::Array(metas.clone()), b"blog_meta", 0);
        cache.insert(Key::Int(id), Value::Array(metas));
    }
    Ok(Value::Array(cache))
}

/// `wp_cache_set_sites_last_changed()`: `wp_cache_set_last_changed( 'sites' )`.
pub fn wp_cache_set_sites_last_changed<C: QueryContext>(ctx: &mut C) {
    let before = ctx.cache().get_last_changed(b"sites");
    let after = ctx.cache().set_last_changed(b"sites");
    do_action(
        ctx,
        "wp_cache_set_last_changed",
        &[
            text(b"sites"),
            Value::String(after.to_string().into_bytes()),
            Value::String(before.to_string().into_bytes()),
        ],
    );
}

/// `clean_blog_cache( $blog )` for a site ID: drops the site from every
/// site cache group, fires `clean_site_cache` and bumps the `sites`
/// last-changed time. A missing site still has its ID-keyed entries cleaned.
pub fn clean_blog_cache<C: QueryContext>(ctx: &mut C, blog_id: i64) -> Result<(), QueryError> {
    if blog_id == 0 {
        return Ok(());
    }
    let site = WpSite::get_instance(ctx, blog_id)?;
    let (domain, path) = match &site {
        Some(site) => (
            site.props
                .get(&key("domain"))
                .map(Value::to_string_bytes)
                .unwrap_or_default(),
            site.props
                .get(&key("path"))
                .map(Value::to_string_bytes)
                .unwrap_or_default(),
        ),
        None => (Vec::new(), Vec::new()),
    };
    let domain_path_key = oxipress_php::functions::md5_hex(&[domain, path].concat());
    let id = Value::Int(blog_id);
    let short = text(format!("{blog_id}short").as_bytes());
    let dp = text(domain_path_key.as_bytes());
    {
        let cache = ctx.cache();
        let _ = cache.delete(&id, b"sites");
        let _ = cache.delete(&id, b"site-details");
        let _ = cache.delete(&id, b"blog-details");
        let _ = cache.delete(&short, b"blog-details");
        let _ = cache.delete(&dp, b"blog-lookup");
        let _ = cache.delete(&dp, b"blog-id-cache");
        let _ = cache.delete(&id, b"blog_meta");
    }
    let site_value = match site {
        Some(site) => Value::Object {
            class: "WP_Site".into(),
            properties: site.props,
        },
        None => {
            let mut props = PhpArray::new();
            props.insert(key("blog_id"), Value::Int(blog_id));
            props.insert(key("domain"), Value::Null);
            props.insert(key("path"), Value::Null);
            Value::Object {
                class: "WP_Site".into(),
                properties: WpSite::new(&props).props,
            }
        }
    };
    do_action(
        ctx,
        "clean_site_cache",
        &[id.clone(), site_value, dp],
    );
    wp_cache_set_sites_last_changed(ctx);
    if ctx.hooks().has("refresh_blog_details", None, None).to_bool() {
        do_action(ctx, "refresh_blog_details", &[id]);
    }
    Ok(())
}

/// `update_network_cache( $networks )`: adds the network rows to `networks`.
pub fn update_network_cache<C: QueryContext>(ctx: &mut C, networks: &[PhpArray]) {
    for network in networks {
        let id = id_of(network, "id");
        let _ = ctx
            .cache()
            .add(&Value::Int(id), Value::Array(network.clone()), b"networks", 0);
    }
}

/// `_prime_network_caches( $network_ids )`: loads the networks that are not
/// cached yet with one query.
pub fn _prime_network_caches<C: QueryContext>(
    ctx: &mut C,
    network_ids: &[i64],
) -> Result<(), QueryError> {
    let non_cached = non_cached_ids(ctx, network_ids, b"networks");
    if non_cached.is_empty() {
        return Ok(());
    }
    let site = format!("{}site", ctx.base_prefix());
    let rows = ctx.query_rows(&format!(
        "SELECT {site}.* FROM {site} WHERE id IN ({})",
        ids_sql(&non_cached)
    ))?;
    let fresh: Vec<PhpArray> = rows.iter().map(row_to_array).collect();
    update_network_cache(ctx, &fresh);
    Ok(())
}

/// `clean_network_cache( $ids )`: drops the networks from `networks`, fires
/// `clean_network_cache` for each and bumps the `networks` last-changed time.
pub fn clean_network_cache<C: QueryContext>(ctx: &mut C, ids: &[i64]) {
    for &id in ids {
        let _ = ctx.cache().delete(&Value::Int(id), b"networks");
    }
    for &id in ids {
        do_action(ctx, "clean_network_cache", &[Value::Int(id)]);
    }
    let before = ctx.cache().get_last_changed(b"networks");
    let after = ctx.cache().set_last_changed(b"networks");
    do_action(
        ctx,
        "wp_cache_set_last_changed",
        &[
            text(b"networks"),
            Value::String(after.to_string().into_bytes()),
            Value::String(before.to_string().into_bytes()),
        ],
    );
}

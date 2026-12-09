//! Core multisite provisioning and mutation operations shared by:
//! - `oxipress install --multisite`
//! - WP-CLI (`wp site`, `wp network meta`, `wp super-admin`, `wp core multisite-*`)
//! - Network Admin UI (`wp-admin/network/*`, `wp-admin/my-sites.php`)
//! - `/wp-signup.php` and `/wp-activate.php`

use crate::Ctx;
use oxipress_db::esc_sql;
use oxipress_php::{Key, PhpArray, Value};
use oxipress_query::QueryContext as _;

/// A row from `{base_prefix}blogs`.
#[derive(Clone, Debug)]
pub struct SiteRecord {
    pub blog_id: i64,
    pub site_id: i64,
    pub domain: String,
    pub path: String,
    pub registered: String,
    pub last_updated: String,
    pub public: i64,
    pub archived: i64,
    pub mature: i64,
    pub spam: i64,
    pub deleted: i64,
    pub lang_id: i64,
}

impl SiteRecord {
    /// Full URL (`http(s)://{domain}{path}`, trimmed of trailing slash unless root).
    pub fn url(&self, scheme: &str) -> String {
        let p = self.path.trim_end_matches('/');
        if p.is_empty() {
            format!("{scheme}://{}/", self.domain)
        } else {
            format!("{scheme}://{}{}/", self.domain, p)
        }
    }

    pub fn siteurl_option(&self, scheme: &str) -> String {
        let p = self.path.trim_end_matches('/');
        format!("{scheme}://{}{}", self.domain, p)
    }
}

/// Parameters for `create_site()` (`wp_insert_site` / `wpmu_create_blog`).
#[derive(Clone, Debug)]
pub struct CreateSiteArgs {
    pub domain: String,
    pub path: String,
    pub title: String,
    pub user_id: u64,
    pub network_id: i64,
    pub public: bool,
    pub scheme: String,
    pub default_theme: String,
    pub admin_email: String,
}

fn col_str(row: &oxipress_query::Row, name: &str) -> String {
    row.iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .and_then(|(_, v)| v.as_deref())
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default()
}

fn col_i64(row: &oxipress_query::Row, name: &str) -> i64 {
    col_str(row, name).trim().parse::<i64>().unwrap_or(0)
}

fn row_to_site(row: &oxipress_query::Row) -> SiteRecord {
    SiteRecord {
        blog_id: col_i64(row, "blog_id"),
        site_id: col_i64(row, "site_id").max(1),
        domain: col_str(row, "domain"),
        path: {
            let p = col_str(row, "path");
            if p.is_empty() { "/".to_string() } else { p }
        },
        registered: col_str(row, "registered"),
        last_updated: col_str(row, "last_updated"),
        public: col_i64(row, "public"),
        archived: col_i64(row, "archived"),
        mature: col_i64(row, "mature"),
        spam: col_i64(row, "spam"),
        deleted: col_i64(row, "deleted"),
        lang_id: col_i64(row, "lang_id"),
    }
}

fn sql_quote(text: &str) -> String {
    let escaped = String::from_utf8_lossy(&esc_sql(text.as_bytes())).into_owned();
    format!("'{escaped}'")
}

fn key(s: &str) -> Key {
    Key::from_bytes(s.as_bytes().to_vec())
}

fn val_str(s: &str) -> Value {
    Value::String(s.as_bytes().to_vec())
}

/// Extract `(scheme, domain, path)` from a URL like `http://127.0.0.1:8101/sub`.
pub fn parse_site_url(url: &str) -> (String, String, String) {
    let (scheme, rest) = if let Some(r) = url.strip_prefix("https://") {
        ("https".to_string(), r)
    } else if let Some(r) = url.strip_prefix("http://") {
        ("http".to_string(), r)
    } else {
        ("http".to_string(), url)
    };
    let (domain, raw_path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let mut path = raw_path.to_string();
    if !path.starts_with('/') {
        path.insert(0, '/');
    }
    if !path.ends_with('/') {
        path.push('/');
    }
    (scheme, domain.to_ascii_lowercase(), path)
}

/// Normalize a site path (always starts and ends with `/`).
pub fn normalize_site_path(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('/');
    if trimmed.is_empty() {
        "/".to_string()
    } else {
        format!("/{trimmed}/")
    }
}

/// Sanitize a sub-site slug (lowercase ASCII alphanumeric and hyphens).
pub fn sanitize_site_slug(raw: &str) -> String {
    raw.trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
        .collect()
}

/// Current network scheme (`http` or `https`), derived from `siteurl`.
pub fn network_scheme(ctx: &mut Ctx) -> String {
    if let Ok(Value::String(s)) = oxipress_options::site::get(ctx, "siteurl", Value::Bool(false))
        && s.starts_with(b"https://")
    {
        return "https".to_string();
    }
    if let Ok(Value::String(s)) = oxipress_options::get(ctx, "siteurl", None)
        && s.starts_with(b"https://")
    {
        return "https".to_string();
    }
    "http".to_string()
}

/// Current network domain (`$current_site->domain`).
pub fn current_network_domain(ctx: &mut Ctx) -> String {
    if !ctx.network_domain.is_empty() {
        return ctx.network_domain.clone();
    }
    let base = ctx.base_prefix();
    if let Ok(rows) = ctx.query_rows(&format!(
        "SELECT domain FROM `{base}site` WHERE id = {} LIMIT 1",
        ctx.network_id.max(1)
    )) && let Some(row) = rows.first()
    {
        let d = col_str(row, "domain");
        if !d.is_empty() {
            return d;
        }
    }
    if let Ok(Value::String(s)) = oxipress_options::get(ctx, "siteurl", None) {
        let (_, d, _) = parse_site_url(&String::from_utf8_lossy(&s));
        if !d.is_empty() {
            return d;
        }
    }
    String::from_utf8_lossy(&ctx.request_host).into_owned()
}

/// Current network path (`$current_site->path`, always starts and ends with `/`).
pub fn current_network_path(ctx: &mut Ctx) -> String {
    if !ctx.network_path.is_empty() {
        return normalize_site_path(&ctx.network_path);
    }
    "/".to_string()
}

/// `network_home_url( $path )`.
pub fn network_home_url(ctx: &mut Ctx, path: &str) -> String {
    let scheme = network_scheme(ctx);
    let domain = current_network_domain(ctx);
    let base_path = current_network_path(ctx);
    let tail = path.trim_start_matches('/');
    format!("{scheme}://{domain}{base_path}{tail}")
}

/// `network_site_url( $path )`.
pub fn network_site_url(ctx: &mut Ctx, path: &str) -> String {
    network_home_url(ctx, path)
}

/// `network_admin_url( $path )`.
pub fn network_admin_url(ctx: &mut Ctx, path: &str) -> String {
    let tail = path.trim_start_matches('/');
    if tail.is_empty() {
        network_site_url(ctx, "wp-admin/network/")
    } else {
        network_site_url(ctx, &format!("wp-admin/network/{tail}"))
    }
}

/// Install the multisite network tables and seed `wp_site`, `wp_blogs`,
/// `wp_sitemeta`, and admin usermeta (`source_domain`, `primary_blog`).
/// Idempotent when called on a site that already has network rows.
pub fn install_multisite_network(
    ctx: &mut Ctx,
    url: &str,
    network_title: &str,
    admin_email: &str,
    admin_user_id: u64,
    admin_login: &str,
    subdomains: bool,
) -> Result<(), String> {
    ctx.database
        .create_multisite_tables(&mut ctx.connection)
        .map_err(|e| e.to_string())?;

    let (scheme, domain, path) = parse_site_url(url);
    let base = ctx.base_prefix();

    // Ensure network 1 exists in `wp_site`.
    let existing_site = ctx
        .query_rows(&format!("SELECT id FROM `{base}site` WHERE id = 1 LIMIT 1"))
        .map_err(|e| e.to_string())?;
    if existing_site.is_empty() {
        ctx.query_execute(&format!(
            "INSERT INTO `{base}site` (id, domain, path) VALUES (1, {}, {})",
            sql_quote(&domain),
            sql_quote(&path)
        ))
        .map_err(|e| e.to_string())?;
    }

    // Ensure main blog 1 exists in `wp_blogs`.
    let existing_blog = ctx
        .query_rows(&format!(
            "SELECT blog_id FROM `{base}blogs` WHERE blog_id = 1 LIMIT 1"
        ))
        .map_err(|e| e.to_string())?;
    if existing_blog.is_empty() {
        ctx.query_execute(&format!(
            "INSERT INTO `{base}blogs` (blog_id, site_id, domain, path, registered, last_updated, public) \
             VALUES (1, 1, {}, {}, NOW(), NOW(), 1)",
            sql_quote(&domain),
            sql_quote(&path)
        ))
        .map_err(|e| e.to_string())?;
    }

    // Seed `wp_sitemeta` using SPEC §5.3 JSON storage via `oxipress_php::encode_stored`.
    let mut site_admins = PhpArray::new();
    site_admins.insert(Key::Int(0), val_str(admin_login));

    let stylesheet = match oxipress_options::get(ctx, "stylesheet", None) {
        Ok(Value::String(s)) if !s.is_empty() => String::from_utf8_lossy(&s).into_owned(),
        _ => "twentytwentyfive".to_string(),
    };
    let mut allowed_themes = PhpArray::new();
    allowed_themes.insert(key(&stylesheet), Value::Bool(true));

    let mut illegal = vec![
        "www",
        "web",
        "root",
        "admin",
        "main",
        "invite",
        "administrator",
        "files",
    ];
    if !subdomains {
        illegal.push("blog");
    }
    let mut illegal_arr = PhpArray::new();
    for (i, item) in illegal.iter().enumerate() {
        illegal_arr.insert(Key::Int(i as i64), val_str(item));
    }

    let siteurl_slash = format!("{scheme}://{domain}{path}");
    let title = if network_title.trim().is_empty() {
        "My Network"
    } else {
        network_title.trim()
    };

    let entries: Vec<(&str, Value)> = vec![
        ("site_name", val_str(title)),
        ("admin_email", val_str(admin_email)),
        ("admin_user_id", Value::Int(admin_user_id as i64)),
        ("registration", val_str("none")),
        ("registrationnotification", val_str("yes")),
        ("upload_filetypes", val_str("jpg jpeg png gif pdf")),
        ("blog_upload_space", Value::Int(100)),
        ("fileupload_maxk", Value::Int(1500)),
        ("site_admins", Value::Array(site_admins)),
        ("allowedthemes", Value::Array(allowed_themes)),
        ("illegal_names", Value::Array(illegal_arr)),
        ("wpmu_upgrade_site", val_str(oxipress_db::DB_VERSION)),
        (
            "welcome_email",
            val_str(
                "Howdy USERNAME,\n\nYour new SITE_NAME site has been successfully set up at:\nBLOG_URL\n",
            ),
        ),
        (
            "welcome_user_email",
            val_str("Howdy USERNAME,\n\nYour new account is set up.\n"),
        ),
        (
            "first_post",
            val_str(
                "Welcome to %s. This is your first post. Edit or delete it, then start writing!",
            ),
        ),
        ("first_page", val_str("This is an example page.")),
        ("first_comment", val_str("Hi, this is a comment.")),
        ("first_comment_author", val_str("A Oxipress Commenter")),
        ("first_comment_email", val_str("wapuu@wordpress.example")),
        ("first_comment_url", val_str("https://wordpress.org/")),
        ("siteurl", val_str(&siteurl_slash)),
        ("add_new_users", val_str("0")),
        ("upload_space_check_disabled", val_str("1")),
        (
            "subdomain_install",
            val_str(if subdomains { "1" } else { "0" }),
        ),
        ("ms_files_rewriting", val_str("0")),
        ("main_site", val_str("1")),
        ("active_sitewide_plugins", Value::Array(PhpArray::new())),
        ("WPLANG", val_str("en_US")),
        ("menu_items", Value::Array(PhpArray::new())),
    ];

    for (meta_key, value) in entries {
        let existing = ctx
            .database
            .sitemeta_value(&mut ctx.connection, 1, meta_key.as_bytes())
            .map_err(|e| e.to_string())?;
        if existing.is_none() {
            let encoded = oxipress_php::encode_stored(&value).map_err(|e| e.to_string())?;
            ctx.database
                .insert_sitemeta_row(&mut ctx.connection, 1, meta_key.as_bytes(), &encoded)
                .map_err(|e| e.to_string())?;
        }
    }

    if admin_user_id > 0 {
        oxipress_model::meta::update(
            ctx,
            oxipress_model::meta::MetaType::User,
            admin_user_id,
            b"source_domain",
            val_str(&domain),
        )
        .map_err(|e| e.to_string())?;
        oxipress_model::meta::update(
            ctx,
            oxipress_model::meta::MetaType::User,
            admin_user_id,
            b"primary_blog",
            val_str("1"),
        )
        .map_err(|e| e.to_string())?;
    }

    Ok(())
}

/// Create a new multisite sub-site through `wpmu_create_blog()`: inserts the
/// `wp_blogs` row (`wp_insert_site`), whose `wp_initialize_site` callback
/// creates the `wp_{id}_*` tables, populates options, roles and the default
/// content, and makes `args.user_id` the site's administrator.
pub fn create_site(ctx: &mut Ctx, args: &CreateSiteArgs) -> Result<i64, String> {
    let domain = args.domain.trim().to_ascii_lowercase();
    let path = normalize_site_path(&args.path);
    if domain.is_empty() {
        return Err("Missing site domain.".to_string());
    }
    let network_id = args.network_id.max(1);
    let theme = if args.default_theme.is_empty() {
        "twentytwentyfive"
    } else {
        &args.default_theme
    };
    let title = if args.title.trim().is_empty() {
        "New Site"
    } else {
        args.title.trim()
    };
    let admin_email = if args.admin_email.trim().is_empty() {
        "admin@example.com"
    } else {
        args.admin_email.trim()
    };
    let mut options = PhpArray::new();
    options.insert(key("public"), Value::Int(i64::from(args.public)));
    options.insert(key("admin_email"), val_str(admin_email));
    options.insert(key("template"), val_str(theme));
    options.insert(key("stylesheet"), val_str(theme));
    crate::ms::functions::wpmu_create_blog(
        ctx,
        &domain,
        &path,
        title,
        args.user_id as i64,
        &options,
        network_id,
    )
    .map_err(|error| error.get_error_message(""))
}

/// `wp_install_defaults( $user_id )` for a new sub-site (run switched to it):
/// the "Uncategorized" category, the "Hello world!" post with its comment and
/// the "Sample Page".
pub fn wp_install_defaults(
    ctx: &mut Ctx,
    user_id: u64,
    title: &str,
    site_url: &str,
) -> Result<(), String> {
    // Default category "Uncategorized" (term_id = 1).
    let bp = ctx.table_prefix();
    ctx.query_execute(&format!(
        "INSERT INTO `{bp}terms` (term_id, name, slug, term_group) VALUES (1, 'Uncategorized', 'uncategorized', 0)"
    ))
    .map_err(|e| e.to_string())?;
    ctx.query_execute(&format!(
        "INSERT INTO `{bp}term_taxonomy` (term_taxonomy_id, term_id, taxonomy, description, parent, count) \
         VALUES (1, 1, 'category', '', 0, 1)"
    ))
    .map_err(|e| e.to_string())?;

    // Default "Hello world!" post (ID = 1) and "Sample Page" (ID = 2).
    let author = user_id.max(1);
    let first_post_content = format!(
        "<!-- wp:paragraph -->\n<p>Welcome to {}. This is your first post. Edit or delete it, then start writing!</p>\n<!-- /wp:paragraph -->",
        title
    );
    let post_guid = format!("{site_url}/?p=1");
    ctx.query_execute(&format!(
        "INSERT INTO `{bp}posts` \
         (post_author, post_date, post_date_gmt, post_content, post_title, post_excerpt, \
          post_status, comment_status, ping_status, post_password, post_name, to_ping, pinged, \
          post_modified, post_modified_gmt, post_content_filtered, post_parent, guid, menu_order, \
          post_type, post_mime_type, comment_count) \
         VALUES ({author}, NOW(), UTC_TIMESTAMP(), {}, 'Hello world!', '', \
          'publish', 'open', 'open', '', 'hello-world', '', '', \
          NOW(), UTC_TIMESTAMP(), '', 0, {}, 0, 'post', '', 1)",
        sql_quote(&first_post_content),
        sql_quote(&post_guid)
    ))
    .map_err(|e| e.to_string())?;
    ctx.query_execute(&format!(
        "INSERT INTO `{bp}term_relationships` (object_id, term_taxonomy_id, term_order) VALUES (1, 1, 0)"
    ))
    .map_err(|e| e.to_string())?;

    let page_guid = format!("{site_url}/?page_id=2");
    ctx.query_execute(&format!(
        "INSERT INTO `{bp}posts` \
         (post_author, post_date, post_date_gmt, post_content, post_title, post_excerpt, \
          post_status, comment_status, ping_status, post_password, post_name, to_ping, pinged, \
          post_modified, post_modified_gmt, post_content_filtered, post_parent, guid, menu_order, \
          post_type, post_mime_type, comment_count) \
         VALUES ({author}, NOW(), UTC_TIMESTAMP(), \
          '<!-- wp:paragraph --><p>This is an example page.</p><!-- /wp:paragraph -->', \
          'Sample Page', '', 'publish', 'closed', 'open', '', 'sample-page', '', '', \
          NOW(), UTC_TIMESTAMP(), '', 0, {}, 0, 'page', '', 0)",
        sql_quote(&page_guid)
    ))
    .map_err(|e| e.to_string())?;

    // Default comment on post 1.
    ctx.query_execute(&format!(
        "INSERT INTO `{bp}comments` \
         (comment_post_ID, comment_author, comment_author_email, comment_author_url, \
          comment_author_IP, comment_date, comment_date_gmt, comment_content, comment_karma, \
          comment_approved, comment_agent, comment_type, comment_parent, user_id) \
         VALUES (1, 'A Oxipress Commenter', 'commenter@oxipress.example', 'https://oxipress.github.io/', \
          '', NOW(), UTC_TIMESTAMP(), 'Hi, this is a comment.', 0, '1', '', 'comment', 0, 0)"
    ))
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Delete a multisite sub-site (`wpmu_delete_blog( $blog_id, $drop )`):
/// `wp_delete_site()` with `drop_tables`, else the site is only flagged
/// `deleted`. Refuses deleting the main site (`blog_id <= 1`).
pub fn delete_site(ctx: &mut Ctx, blog_id: i64, drop_tables: bool) -> Result<(), String> {
    if blog_id <= 1 {
        return Err("Cannot delete the main site.".to_string());
    }
    if drop_tables {
        crate::ms::site::wp_delete_site(ctx, blog_id)
            .map(|_| ())
            .map_err(|e| e.get_error_message(""))
    } else {
        crate::ms::blogs::update_blog_status(ctx, blog_id, "deleted", Value::Int(1));
        Ok(())
    }
}

/// Update one status flag (`public`, `archived`, `mature`, `spam`, `deleted`)
/// through `update_blog_status()`.
pub fn update_site_status(
    ctx: &mut Ctx,
    blog_id: i64,
    field: &str,
    value: i64,
) -> Result<(), String> {
    if !matches!(field, "public" | "archived" | "mature" | "spam" | "deleted") {
        return Err(format!("Invalid site status field: {field}"));
    }
    crate::ms::blogs::update_blog_status(ctx, blog_id, field, Value::Int(value));
    Ok(())
}

/// Update site info columns (`network/site-info.php`) through `wp_update_site()`.
#[allow(clippy::too_many_arguments)]
pub fn update_site_info(
    ctx: &mut Ctx,
    blog_id: i64,
    domain: &str,
    path: &str,
    registered: &str,
    last_updated: &str,
    public: i64,
    archived: i64,
    mature: i64,
    spam: i64,
    deleted: i64,
) -> Result<(), String> {
    let mut data = PhpArray::new();
    let mut set = |name: &str, value: Value| {
        data.insert(Key::from_bytes(name.as_bytes().to_vec()), value);
    };
    set("domain", Value::String(domain.trim().to_ascii_lowercase().into_bytes()));
    set("path", Value::String(normalize_site_path(path).into_bytes()));
    set("registered", Value::String(registered.as_bytes().to_vec()));
    set("last_updated", Value::String(last_updated.as_bytes().to_vec()));
    set("public", Value::Int(public));
    set("archived", Value::Int(archived));
    set("mature", Value::Int(mature));
    set("spam", Value::Int(spam));
    set("deleted", Value::Int(deleted));
    crate::ms::site::wp_update_site(ctx, blog_id, &data)
        .map(|_| ())
        .map_err(|e| e.get_error_message(""))
}

/// List all sites in `{base_prefix}blogs`, optionally filtered by `network_id`.
pub fn list_sites(ctx: &mut Ctx, network_id: Option<i64>) -> Result<Vec<SiteRecord>, String> {
    let base = ctx.base_prefix();
    let sql = match network_id {
        Some(nid) => {
            format!("SELECT * FROM `{base}blogs` WHERE site_id = {nid} ORDER BY blog_id ASC")
        }
        None => format!("SELECT * FROM `{base}blogs` ORDER BY blog_id ASC"),
    };
    let rows = ctx.query_rows(&sql).map_err(|e| e.to_string())?;
    Ok(rows.iter().map(row_to_site).collect())
}

/// Fetch one site row by `blog_id`.
pub fn get_site_record(ctx: &mut Ctx, blog_id: i64) -> Result<Option<SiteRecord>, String> {
    let base = ctx.base_prefix();
    let rows = ctx
        .query_rows(&format!(
            "SELECT * FROM `{base}blogs` WHERE blog_id = {blog_id} LIMIT 1"
        ))
        .map_err(|e| e.to_string())?;
    Ok(rows.first().map(row_to_site))
}

/// Find a sub-site by its slug (matching either `path = '/{slug}/'` or subdomain `'{slug}.%'`).
pub fn get_site_by_slug(ctx: &mut Ctx, slug: &str) -> Result<Option<SiteRecord>, String> {
    let slug = sanitize_site_slug(slug);
    let path = normalize_site_path(&slug);
    let base = ctx.base_prefix();
    let rows = ctx
        .query_rows(&format!(
            "SELECT * FROM `{base}blogs` WHERE path = {} OR domain LIKE {} ORDER BY blog_id ASC LIMIT 1",
            sql_quote(&path),
            sql_quote(&format!("{slug}.%"))
        ))
        .map_err(|e| e.to_string())?;
    Ok(rows.first().map(row_to_site))
}

/// Count sites in `{base_prefix}blogs`.
pub fn count_sites(ctx: &mut Ctx) -> Result<i64, String> {
    let base = ctx.base_prefix();
    let rows = ctx
        .query_rows(&format!("SELECT COUNT(*) AS cnt FROM `{base}blogs`"))
        .map_err(|e| e.to_string())?;
    Ok(rows.first().map(|r| col_i64(r, "cnt")).unwrap_or(0))
}

/// Count users in `{base_prefix}users`.
pub fn count_users(ctx: &mut Ctx) -> Result<i64, String> {
    let base = ctx.base_prefix();
    let rows = ctx
        .query_rows(&format!("SELECT COUNT(*) AS cnt FROM `{base}users`"))
        .map_err(|e| e.to_string())?;
    Ok(rows.first().map(|r| col_i64(r, "cnt")).unwrap_or(0))
}

/// Read `blogname` and `siteurl` for a specific `blog_id` by temporarily switching blogs.
pub fn site_name_and_url(ctx: &mut Ctx, site: &SiteRecord) -> (String, String) {
    let scheme = network_scheme(ctx);
    let fallback_url = site.siteurl_option(&scheme);
    ctx.switch_to_blog(site.blog_id);
    let name = match oxipress_options::get(ctx, "blogname", None) {
        Ok(Value::String(s)) if !s.is_empty() => String::from_utf8_lossy(&s).into_owned(),
        _ => format!("{}{}", site.domain, site.path),
    };
    let url = match oxipress_options::get(ctx, "siteurl", None) {
        Ok(Value::String(s)) if !s.is_empty() => String::from_utf8_lossy(&s).into_owned(),
        _ => fallback_url,
    };
    ctx.restore_current_blog();
    (name, url)
}

/// Return all blogs a user belongs to (`get_blogs_of_user`), as `(SiteRecord, blogname, siteurl)`.
pub fn get_user_blogs(
    ctx: &mut Ctx,
    user_id: u64,
) -> Result<Vec<(SiteRecord, String, String)>, String> {
    let sites = list_sites(ctx, None)?;
    let is_super = oxipress_auth::capabilities::is_super_admin(ctx, user_id as i64).unwrap_or(false);
    let base = ctx.base_prefix();
    let cap_rows = ctx
        .query_rows(&format!(
            "SELECT meta_key FROM `{base}usermeta` WHERE user_id = {user_id} AND meta_key LIKE '%capabilities'"
        ))
        .map_err(|e| e.to_string())?;
    let cap_keys: std::collections::HashSet<String> =
        cap_rows.iter().map(|r| col_str(r, "meta_key")).collect();

    let mut out = Vec::new();
    for site in sites {
        if site.deleted != 0 {
            continue;
        }
        let expected_key = format!("{}capabilities", ctx.database.blog_prefix(site.blog_id));
        if is_super || cap_keys.contains(&expected_key) {
            let (name, url) = site_name_and_url(ctx, &site);
            out.push((site, name, url));
        }
    }
    Ok(out)
}

/// Create a new user in `{base_prefix}users` (`wpmu_create_user`), returning `(user_id, password)`.
pub fn create_network_user(
    ctx: &mut Ctx,
    login: &str,
    email: &str,
    password: Option<&str>,
) -> Result<(u64, String), String> {
    let login = login.trim();
    let email = email.trim();
    if login.is_empty() {
        return Err("Username is required.".to_string());
    }
    if !oxipress_formatting::email::is_email(ctx, email.as_bytes()).to_bool() {
        return Err("Invalid email address.".to_string());
    }
    if oxipress_model::user::username_exists(ctx, login.as_bytes())
        .map_err(|e| e.to_string())?
        .is_some()
    {
        return Err("Sorry, that username already exists!".to_string());
    }
    let base = ctx.base_prefix();
    let dup_email = ctx
        .query_rows(&format!(
            "SELECT ID FROM `{base}users` WHERE user_email = {} LIMIT 1",
            sql_quote(email)
        ))
        .map_err(|e| e.to_string())?;
    if !dup_email.is_empty() {
        return Err("Sorry, that email address is already used!".to_string());
    }
    let pass = match password.filter(|p| !p.is_empty()) {
        Some(p) => p.to_string(),
        None => oxipress_auth::pluggable::generate_password(12).map_err(|e| e.to_string())?,
    };
    let uid = crate::ms::functions::wpmu_create_user(ctx, login, &pass, email)
        .ok_or_else(|| "Could not create user".to_string())?;
    Ok((uid as u64, pass))
}

/// `add_user_to_blog( $blog_id, $user_id, $role )`: gives the user the role
/// on the site (subject to `can_add_user_to_blog`), making it their primary
/// site when they have none, and fires `add_user_to_blog`.
pub fn add_user_to_blog(
    ctx: &mut Ctx,
    blog_id: i64,
    user_id: u64,
    role: &str,
) -> Result<(), String> {
    ctx.switch_to_blog(blog_id);
    let res = add_user_to_switched_blog(ctx, blog_id, user_id, role);
    ctx.restore_current_blog();
    res
}

fn add_user_to_switched_blog(
    ctx: &mut Ctx,
    blog_id: i64,
    user_id: u64,
    role: &str,
) -> Result<(), String> {
    let exists = oxipress_auth::capabilities::get_userdata(ctx, &Value::Int(user_id as i64))
        .map_err(|e| e.to_string())?
        .is_some();
    if !exists {
        return Err("The requested user does not exist.".to_string());
    }
    let can_add_user = oxipress_hooks::apply_filters(
        ctx,
        "can_add_user_to_blog",
        Value::Bool(true),
        &[Value::Int(user_id as i64), val_str(role), Value::Int(blog_id)],
    );
    if can_add_user != Value::Bool(true) {
        return Err("User cannot be added to this site.".to_string());
    }
    let primary = oxipress_query::cache::get_meta_single(
        ctx,
        oxipress_query::cache::MetaGroup::User,
        user_id as i64,
        b"primary_blog",
    )
    .map_err(|e| e.to_string())?;
    if primary.is_none_or(|v| v.is_empty() || v == b"0") {
        oxipress_model::meta::update(
            ctx,
            oxipress_model::meta::MetaType::User,
            user_id,
            b"primary_blog",
            Value::Int(blog_id),
        )
        .map_err(|e| e.to_string())?;
        let domain = crate::ms::site::get_site(ctx, blog_id)
            .map(|site| crate::ms::site_prop(&site, "domain"))
            .unwrap_or_default();
        oxipress_model::meta::update(
            ctx,
            oxipress_model::meta::MetaType::User,
            user_id,
            b"source_domain",
            val_str(&domain),
        )
        .map_err(|e| e.to_string())?;
    }
    oxipress_model::user::set_role(ctx, user_id, role.as_bytes()).map_err(|e| e.to_string())?;
    oxipress_hooks::do_action(
        ctx,
        "add_user_to_blog",
        &[Value::Int(user_id as i64), val_str(role), Value::Int(blog_id)],
    );
    ctx.cache
        .clean_meta_cache(oxipress_cache::MetaGroup::User, user_id as i64);
    let _ = ctx
        .cache
        .delete(&val_str(&format!("{blog_id}_user_count")), b"blog-details");
    Ok(())
}

/// Remove a user from a blog (`remove_user_from_blog`).
pub fn remove_user_from_blog(ctx: &mut Ctx, blog_id: i64, user_id: u64) -> Result<(), String> {
    let base = ctx.base_prefix();
    let bp = ctx.database.blog_prefix(blog_id);
    let cap_key = format!("{bp}capabilities");
    let lvl_key = format!("{bp}user_level");
    ctx.query_execute(&format!(
        "DELETE FROM `{base}usermeta` WHERE user_id = {user_id} AND meta_key IN ({}, {})",
        sql_quote(&cap_key),
        sql_quote(&lvl_key)
    ))
    .map_err(|e| e.to_string())?;
    ctx.cache
        .clean_meta_cache(oxipress_cache::MetaGroup::User, user_id as i64);
    Ok(())
}

/// Network-enabled themes map (`allowedthemes` in `wp_sitemeta`).
pub fn get_network_allowed_themes(
    ctx: &mut Ctx,
) -> Result<std::collections::BTreeSet<String>, String> {
    let val = oxipress_options::site::get(ctx, "allowedthemes", Value::Array(PhpArray::new()))
        .map_err(|e| e.to_string())?;
    let mut set = std::collections::BTreeSet::new();
    if let Value::Array(arr) = val {
        for (k, v) in arr.iter() {
            if v.to_bool()
                && let Key::String(s) = k
            {
                set.insert(String::from_utf8_lossy(s).into_owned());
            }
        }
    }
    Ok(set)
}

/// Enable or disable a theme network-wide (`allowedthemes` in `wp_sitemeta`).
pub fn set_network_theme_enabled(
    ctx: &mut Ctx,
    stylesheet: &str,
    enabled: bool,
) -> Result<(), String> {
    let mut set = get_network_allowed_themes(ctx)?;
    if enabled {
        set.insert(stylesheet.to_string());
    } else {
        set.remove(stylesheet);
    }
    let mut arr = PhpArray::new();
    for slug in set {
        arr.insert(key(&slug), Value::Bool(true));
    }
    oxipress_options::site::update_site_option(ctx, "allowedthemes", Value::Array(arr))
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// Per-site enabled themes (`allowedthemes` option in `wp_{blog_id}_options`).
pub fn get_blog_allowed_themes(
    ctx: &mut Ctx,
    blog_id: i64,
) -> Result<std::collections::BTreeSet<String>, String> {
    ctx.switch_to_blog(blog_id);
    let val = oxipress_options::get(ctx, "allowedthemes", Some(Value::Array(PhpArray::new())))
        .map_err(|e| e.to_string());
    ctx.restore_current_blog();
    let mut set = std::collections::BTreeSet::new();
    if let Ok(Value::Array(arr)) = val {
        for (k, v) in arr.iter() {
            if v.to_bool()
                && let Key::String(s) = k
            {
                set.insert(String::from_utf8_lossy(s).into_owned());
            }
        }
    }
    Ok(set)
}

/// Enable or disable a theme for a specific site (`allowedthemes` in `wp_{blog_id}_options`).
pub fn set_blog_theme_enabled(
    ctx: &mut Ctx,
    blog_id: i64,
    stylesheet: &str,
    enabled: bool,
) -> Result<(), String> {
    let mut set = get_blog_allowed_themes(ctx, blog_id)?;
    if enabled {
        set.insert(stylesheet.to_string());
    } else {
        set.remove(stylesheet);
    }
    let mut arr = PhpArray::new();
    for slug in set {
        arr.insert(key(&slug), Value::Bool(true));
    }
    ctx.switch_to_blog(blog_id);
    let res = oxipress_options::update(ctx, "allowedthemes", Value::Array(arr), &Value::Null)
        .map_err(|e| e.to_string());
    ctx.restore_current_blog();
    res?;
    Ok(())
}

/// Network-active plugins (`active_sitewide_plugins` in `wp_sitemeta`).
pub fn get_network_active_plugins(
    ctx: &mut Ctx,
) -> Result<std::collections::BTreeMap<String, i64>, String> {
    let val = oxipress_options::site::get(
        ctx,
        "active_sitewide_plugins",
        Value::Array(PhpArray::new()),
    )
    .map_err(|e| e.to_string())?;
    let mut map = std::collections::BTreeMap::new();
    if let Value::Array(arr) = val {
        for (k, v) in arr.iter() {
            if let Key::String(s) = k {
                map.insert(String::from_utf8_lossy(s).into_owned(), v.to_int());
            }
        }
    }
    Ok(map)
}

/// Network-activate or deactivate a compiled plugin (`active_sitewide_plugins` in `wp_sitemeta`).
pub fn set_network_plugin_active(
    ctx: &mut Ctx,
    plugin_file: &str,
    active: bool,
) -> Result<(), String> {
    let mut map = get_network_active_plugins(ctx)?;
    if active {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(1);
        map.insert(plugin_file.to_string(), now);
    } else {
        map.remove(plugin_file);
    }
    let mut arr = PhpArray::new();
    for (file, ts) in map {
        arr.insert(key(&file), Value::Int(ts));
    }
    oxipress_options::site::update_site_option(ctx, "active_sitewide_plugins", Value::Array(arr))
        .map_err(|e| e.to_string())?;
    Ok(())
}

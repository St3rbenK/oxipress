//! XML-RPC comment methods:
//! `_prepare_comment`, `wp_getComment`, `wp_getComments`, `wp_deleteComment`,
//! `wp_editComment`, `wp_newComment`, `wp_getCommentCount`.

use super::ixr_server::{CallOutcome, IxrError, convert_date_gmt, key, site_zone, text};
use super::server::{WpXmlrpcServer, extract_credentials};
use super::types;
use oxipress_auth::capabilities::current_user_can;
use oxipress_feeds::content::{get_the_title, post_password_required};
use oxipress_feeds::rss2::comments_open;
use oxipress_formatting::deep::wp_unslash;
use oxipress_formatting::email::is_email;
use oxipress_formatting::time::get_date_from_gmt;
use oxipress_hooks::{apply_filters, do_action};
use oxipress_http_client::ixr_classes::date_get_iso;
use oxipress_model::comment_api::get_comment_statuses;
use oxipress_php::{Key, PhpArray, Value};
use oxipress_query::{QueryContext, Row};
use oxipress_rest::delete_or_trash_comment;
use oxipress_rest::oembed::url_to_postid;
use oxipress_runtime::Ctx;
use oxipress_runtime::comment_post::{
    AdminCommentUpdate, insert_admin_reply, update_admin_comment_rows,
};
use oxipress_theme::comment_tags::get_comment_count;
use oxipress_theme::comments::comment_link;

fn row_field(row: &Row, col: &str) -> Vec<u8> {
    row.iter()
        .find(|(k, _)| k == col)
        .and_then(|(_, v)| v.clone())
        .unwrap_or_default()
}

fn row_int(row: &Row, col: &str) -> i64 {
    Value::String(row_field(row, col)).to_int()
}

fn php_trim_bytes(bytes: &[u8]) -> &[u8] {
    oxipress_auth::pluggable::php_trim(bytes)
}

fn rtrim_byte(bytes: &[u8], ch: u8) -> &[u8] {
    let mut end = bytes.len();
    while end > 0 && bytes[end - 1] == ch {
        end -= 1;
    }
    &bytes[..end]
}

fn php_empty_val(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) | Value::Int(0) => true,
        Value::Float(f) => *f == 0.0,
        Value::String(s) => s.is_empty() || s == b"0",
        Value::Array(a) => a.is_empty(),
        _ => false,
    }
}

fn get_comment_row(ctx: &mut Ctx, comment_id: i64) -> Result<Option<Row>, String> {
    if comment_id <= 0 {
        return Ok(None);
    }
    oxipress_query::cache::get_comment(ctx, comment_id).map_err(|e| format!("{e:?}"))
}

fn get_post_row(ctx: &mut Ctx, post_id: i64) -> Result<Option<Row>, String> {
    if post_id <= 0 {
        return Ok(None);
    }
    oxipress_query::cache::get_post(ctx, post_id).map_err(|e| format!("{e:?}"))
}

/// `wp_xmlrpc_server::_prepare_comment( $comment )`.
pub fn prepare_comment(ctx: &mut Ctx, comment: &Row) -> Result<Value, String> {
    let comment_date = row_field(comment, "comment_date");
    let comment_date_gmt = row_field(comment, "comment_date_gmt");
    let date_gmt = convert_date_gmt(ctx, &comment_date_gmt, &comment_date)?;

    let approved = row_field(comment, "comment_approved");
    let comment_status = match approved.as_slice() {
        b"0" => b"hold".to_vec(),
        b"spam" => b"spam".to_vec(),
        b"1" => b"approve".to_vec(),
        _ => approved,
    };

    let link = comment_link(ctx, comment).map_err(|e| format!("{e:?}"))?;
    let post_id = row_int(comment, "comment_post_ID");
    let post_title = match get_post_row(ctx, post_id)? {
        Some(post) => get_the_title(ctx, &post).map_err(|e| e.to_string())?,
        None => Vec::new(),
    };

    // WordPress 7.1.5: the author's email and IP only for whoever can moderate or
    // edit the comment.
    let comment_id = row_int(comment, "comment_ID");
    let can_moderate_or_edit = current_user_can(ctx, b"moderate_comments", &[])
        .map_err(|e| format!("{e:?}"))?
        || current_user_can(ctx, b"edit_comment", &[Value::Int(comment_id)])
            .map_err(|e| format!("{e:?}"))?;
    let private = |name: &str| {
        if can_moderate_or_edit {
            Value::String(row_field(comment, name))
        } else {
            Value::String(Vec::new())
        }
    };

    let mut out = PhpArray::new();
    out.insert(key("date_created_gmt"), date_gmt);
    out.insert(key("user_id"), Value::String(row_field(comment, "user_id")));
    out.insert(
        key("comment_id"),
        Value::String(row_field(comment, "comment_ID")),
    );
    out.insert(
        key("parent"),
        Value::String(row_field(comment, "comment_parent")),
    );
    out.insert(key("status"), Value::String(comment_status));
    out.insert(
        key("content"),
        Value::String(row_field(comment, "comment_content")),
    );
    out.insert(key("link"), Value::String(link));
    out.insert(
        key("post_id"),
        Value::String(row_field(comment, "comment_post_ID")),
    );
    out.insert(key("post_title"), Value::String(post_title));
    out.insert(
        key("author"),
        Value::String(row_field(comment, "comment_author")),
    );
    out.insert(
        key("author_url"),
        Value::String(row_field(comment, "comment_author_url")),
    );
    out.insert(key("author_email"), private("comment_author_email"));
    out.insert(key("author_ip"), private("comment_author_IP"));
    out.insert(
        key("type"),
        Value::String(row_field(comment, "comment_type")),
    );
    let mut comment_arr = PhpArray::new();
    for (k, v) in comment {
        comment_arr.insert(key(k), Value::String(v.clone().unwrap_or_default()));
    }
    Ok(apply_filters(
        ctx,
        "xmlrpc_prepare_comment",
        Value::Array(out),
        &[Value::Array(comment_arr)],
    ))
}

/// `wp_xmlrpc_server::wp_getComment( $args )`.
pub fn wp_get_comment(server: &mut WpXmlrpcServer, ctx: &mut Ctx, mut args: Value) -> CallOutcome {
    WpXmlrpcServer::escape(&mut args);
    let (username, password) = extract_credentials(&args, 1, 2);
    let comment_id = match &args {
        Value::Array(arr) => arr.get(&Key::Int(3)).map_or(0, Value::to_int),
        _ => 0,
    };

    if let Err(fail) = server.login(ctx, &username, &password) {
        return fail.into_outcome();
    }

    do_action(ctx, "xmlrpc_call", &[text("wp.getComment"), args.clone()]);

    let comment = match get_comment_row(ctx, comment_id) {
        Ok(Some(c)) => c,
        Ok(None) => return CallOutcome::Fault(IxrError::new(404, "Invalid comment ID.")),
        Err(e) => return CallOutcome::Unsupported(e),
    };

    match current_user_can(ctx, b"edit_comment", &[Value::Int(comment_id)]) {
        Ok(true) => {}
        Ok(false) => {
            return CallOutcome::Fault(IxrError::new(
                403,
                "Sorry, you are not allowed to moderate or edit this comment.",
            ));
        }
        Err(e) => return CallOutcome::Unsupported(format!("{e:?}")),
    }

    match prepare_comment(ctx, &comment) {
        Ok(val) => CallOutcome::Value(val),
        Err(e) => CallOutcome::Unsupported(e),
    }
}

/// The `$has_public_status` closure of wp_getComments (7.1.5): whether
/// get_post_status( $post ) names a public status. An attachment inherits its
/// parent's status, or 'publish' without a parent.
fn has_public_status(ctx: &mut Ctx, post_id: i64) -> Result<bool, String> {
    let Some(post) = get_post_row(ctx, post_id)? else {
        return Ok(false);
    };
    let mut status = row_field(&post, "post_status");
    if row_field(&post, "post_type") == b"attachment" && status == b"inherit" {
        let parent = row_int(&post, "post_parent");
        status = match (parent != 0).then(|| get_post_row(ctx, parent)).transpose()?.flatten() {
            Some(parent) => {
                let s = row_field(&parent, "post_status");
                if s == b"trash" {
                    // get_post_status() would read the parent's pre-trash status;
                    // a trashed parent is treated as not public here.
                    return Ok(false);
                }
                s
            }
            None => b"publish".to_vec(),
        };
    }
    Ok(oxipress_model::registry::post_status(&status).is_some_and(|s| s.public))
}

/// The per-comment check of wp_getComments (7.1.5) for a user who cannot
/// moderate: hidden unless the user can edit the comment, or its post exists,
/// has a viewable type, needs no password and is public or readable.
fn comment_hidden_from_user(ctx: &mut Ctx, comment: &Row) -> Result<bool, String> {
    let id = row_int(comment, "comment_ID");
    if current_user_can(ctx, b"edit_comment", &[Value::Int(id)]).map_err(|e| format!("{e:?}"))? {
        return Ok(false);
    }
    let post_id = row_int(comment, "comment_post_ID");
    let Some(post) = get_post_row(ctx, post_id)? else {
        return Ok(true);
    };
    let viewable = oxipress_model::registry::post_type(&row_field(&post, "post_type"))
        .is_some_and(oxipress_model::registry::is_post_type_viewable);
    if !viewable || post_password_required(ctx, &post) {
        return Ok(true);
    }
    if has_public_status(ctx, post_id)? {
        return Ok(false);
    }
    Ok(!current_user_can(ctx, b"read_post", &[Value::Int(post_id)])
        .map_err(|e| format!("{e:?}"))?)
}

/// `wp_xmlrpc_server::wp_getComments( $args )`.
pub fn wp_get_comments(server: &mut WpXmlrpcServer, ctx: &mut Ctx, mut args: Value) -> CallOutcome {
    WpXmlrpcServer::escape(&mut args);
    let (username, password) = extract_credentials(&args, 1, 2);
    let struct_arr = match &args {
        Value::Array(arr) => match arr.get(&Key::Int(3)) {
            Some(Value::Array(m)) => m.clone(),
            _ => PhpArray::new(),
        },
        _ => PhpArray::new(),
    };

    if let Err(fail) = server.login(ctx, &username, &password) {
        return fail.into_outcome();
    }

    do_action(ctx, "xmlrpc_call", &[text("wp.getComments"), args.clone()]);

    let status = struct_arr
        .get(&key("status"))
        .filter(|v| !matches!(v, Value::Null))
        .map(Value::to_string_bytes)
        .unwrap_or_default();

    let can_moderate = match current_user_can(ctx, b"moderate_comments", &[]) {
        Ok(v) => v,
        Err(e) => return CallOutcome::Unsupported(format!("{e:?}")),
    };
    if !can_moderate && status != b"approve" {
        return CallOutcome::Fault(IxrError::new(401, "Invalid comment status."));
    }

    let post_id = struct_arr
        .get(&key("post_id"))
        .filter(|v| !matches!(v, Value::Null))
        .map(|v| v.to_int().abs());

    // WordPress 7.1.5: without moderation rights, a post that is not public must be
    // readable by the user.
    if let Some(pid) = post_id
        && pid != 0
        && !can_moderate
    {
        let public = match has_public_status(ctx, pid) {
            Ok(v) => v,
            Err(e) => return CallOutcome::Unsupported(e),
        };
        let readable = public
            || match current_user_can(ctx, b"read_post", &[Value::Int(pid)]) {
                Ok(v) => v,
                Err(e) => return CallOutcome::Unsupported(format!("{e:?}")),
            };
        if !readable {
            return CallOutcome::Fault(IxrError::new(401, "Invalid post ID."));
        }
    }

    let post_type = if let Some(pt_val) = struct_arr
        .get(&key("post_type"))
        .filter(|v| !matches!(v, Value::Null))
    {
        let pt_bytes = pt_val.to_string_bytes();
        let pt_name = String::from_utf8_lossy(&pt_bytes).into_owned();
        let exists = match oxipress_rest::post_type_object(ctx, &pt_name) {
            Ok(Some(_)) => true,
            Ok(None) => false,
            Err(e) => return CallOutcome::Unsupported(format!("{e:?}")),
        };
        let supports = if exists {
            match types::post_type_supports_feature(ctx, &pt_name, "comments") {
                Ok(v) => v,
                Err(e) => return CallOutcome::Unsupported(e),
            }
        } else {
            false
        };
        if !exists || !supports {
            return CallOutcome::Fault(IxrError::new(404, "Invalid post type."));
        }
        Some(pt_name)
    } else {
        None
    };

    let offset = struct_arr
        .get(&key("offset"))
        .filter(|v| !matches!(v, Value::Null))
        .map_or(0, |v| v.to_int().abs());
    let number = struct_arr
        .get(&key("number"))
        .filter(|v| !matches!(v, Value::Null))
        .map_or(10, |v| v.to_int().abs());

    // Build WP_Comment_Query SQL matching get_comments().
    let prefix = ctx.table_prefix();
    let c_tbl = format!("{prefix}comments");
    let p_tbl = format!("{prefix}posts");

    let mut join = String::new();
    let mut clauses: Vec<String> = Vec::new();

    match status.as_slice() {
        b"any" => {}
        b"hold" => clauses.push(format!("{c_tbl}.comment_approved = '0'")),
        b"approve" => clauses.push(format!("{c_tbl}.comment_approved = '1'")),
        b"all" | b"" => clauses.push(format!(
            "( {c_tbl}.comment_approved = '0' OR {c_tbl}.comment_approved = '1' )"
        )),
        other => {
            let esc = String::from_utf8_lossy(&oxipress_db::esc_sql(other)).into_owned();
            clauses.push(format!("{c_tbl}.comment_approved = '{esc}'"));
        }
    }

    // WP_Comment_Query excludes 'note' unless explicitly requested.
    clauses.push(format!("{c_tbl}.comment_type != 'note'"));

    if let Some(pid) = post_id
        && pid != 0
    {
        clauses.push(format!("{c_tbl}.comment_post_ID = {pid}"));
    }

    if let Some(pt) = &post_type {
        join = format!("JOIN {p_tbl} ON {p_tbl}.ID = {c_tbl}.comment_post_ID");
        let esc = String::from_utf8_lossy(&oxipress_db::esc_sql(pt.as_bytes())).into_owned();
        clauses.push(format!("{p_tbl}.post_type = '{esc}'"));
    }

    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", clauses.join(" AND "))
    };

    let limit_sql = if number > 0 {
        format!("LIMIT {offset},{number}")
    } else {
        String::new()
    };

    let sql = format!(
        "SELECT {c_tbl}.* FROM {c_tbl} {join} {where_sql} \
         ORDER BY {c_tbl}.comment_date_gmt DESC {limit_sql}"
    );
    let rows = match ctx.query_rows(&sql) {
        Ok(r) => r,
        Err(e) => return CallOutcome::Unsupported(e.to_string()),
    };

    let mut out = PhpArray::new();
    let mut idx = 0;
    for row in rows {
        // WordPress 7.1.5: skip comments on posts the user may not see.
        if !can_moderate {
            match comment_hidden_from_user(ctx, &row) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(e) => return CallOutcome::Unsupported(e),
            }
        }
        match prepare_comment(ctx, &row) {
            Ok(prepared) => out.insert(Key::Int(idx), prepared),
            Err(e) => return CallOutcome::Unsupported(e),
        }
        idx += 1;
    }
    CallOutcome::Value(Value::Array(out))
}

/// `wp_xmlrpc_server::wp_deleteComment( $args )`.
pub fn wp_delete_comment(
    server: &mut WpXmlrpcServer,
    ctx: &mut Ctx,
    mut args: Value,
) -> CallOutcome {
    WpXmlrpcServer::escape(&mut args);
    let (username, password) = extract_credentials(&args, 1, 2);
    let comment_id = match &args {
        Value::Array(arr) => arr.get(&Key::Int(3)).map_or(0, Value::to_int),
        _ => 0,
    };

    if let Err(fail) = server.login(ctx, &username, &password) {
        return fail.into_outcome();
    }

    match get_comment_row(ctx, comment_id) {
        Ok(Some(_)) => {}
        Ok(None) => return CallOutcome::Fault(IxrError::new(404, "Invalid comment ID.")),
        Err(e) => return CallOutcome::Unsupported(e),
    }

    match current_user_can(ctx, b"edit_comment", &[Value::Int(comment_id)]) {
        Ok(true) => {}
        Ok(false) => {
            return CallOutcome::Fault(IxrError::new(
                403,
                "Sorry, you are not allowed to delete this comment.",
            ));
        }
        Err(e) => return CallOutcome::Unsupported(format!("{e:?}")),
    }

    do_action(
        ctx,
        "xmlrpc_call",
        &[text("wp.deleteComment"), args.clone()],
    );

    match delete_or_trash_comment(ctx, comment_id) {
        Ok(true) => {
            do_action(
                ctx,
                "xmlrpc_call_success_wp_deleteComment",
                &[Value::Int(comment_id), args],
            );
            CallOutcome::Value(Value::Bool(true))
        }
        Ok(false) => CallOutcome::Value(Value::Bool(false)),
        Err(e) => CallOutcome::Unsupported(format!("{e:?}")),
    }
}

/// `wp_xmlrpc_server::wp_editComment( $args )`.
pub fn wp_edit_comment(server: &mut WpXmlrpcServer, ctx: &mut Ctx, mut args: Value) -> CallOutcome {
    WpXmlrpcServer::escape(&mut args);
    let (username, password) = extract_credentials(&args, 1, 2);
    let (comment_id, content_struct) = match &args {
        Value::Array(arr) => (
            arr.get(&Key::Int(3)).map_or(0, Value::to_int),
            match arr.get(&Key::Int(4)) {
                Some(Value::Array(m)) => m.clone(),
                _ => PhpArray::new(),
            },
        ),
        _ => (0, PhpArray::new()),
    };

    if let Err(fail) = server.login(ctx, &username, &password) {
        return fail.into_outcome();
    }

    match get_comment_row(ctx, comment_id) {
        Ok(Some(_)) => {}
        Ok(None) => return CallOutcome::Fault(IxrError::new(404, "Invalid comment ID.")),
        Err(e) => return CallOutcome::Unsupported(e),
    }

    match current_user_can(ctx, b"edit_comment", &[Value::Int(comment_id)]) {
        Ok(true) => {}
        Ok(false) => {
            return CallOutcome::Fault(IxrError::new(
                403,
                "Sorry, you are not allowed to moderate or edit this comment.",
            ));
        }
        Err(e) => return CallOutcome::Unsupported(format!("{e:?}")),
    }

    do_action(ctx, "xmlrpc_call", &[text("wp.editComment"), args.clone()]);

    let mut update = AdminCommentUpdate {
        id: comment_id,
        post_id: None,
        author: None,
        email: None,
        url: None,
        content: None,
        approved: None,
        parent: None,
        date: None,
    };

    if let Some(status_val) = content_struct.get(&key("status"))
        && !matches!(status_val, Value::Null)
    {
        let status_bytes = status_val.to_string_bytes();
        let valid_statuses = get_comment_statuses();
        let ok = valid_statuses.iter().any(|(k, _)| match k {
            Key::String(s) => s.as_slice() == status_bytes.as_slice(),
            _ => false,
        });
        if !ok {
            return CallOutcome::Fault(IxrError::new(401, "Invalid comment status."));
        }
        update.approved = Some(status_bytes);
    }

    if let Some(date_val) = content_struct.get(&key("date_created_gmt"))
        && !php_empty_val(date_val)
    {
        let iso = date_get_iso(date_val);
        let mut date_created = rtrim_byte(&iso, b'Z').to_vec();
        date_created.push(b'Z');
        let zone = match site_zone(ctx) {
            Ok(z) => z,
            Err(e) => return CallOutcome::Unsupported(e),
        };
        let local_date = get_date_from_gmt(&date_created, "Y-m-d H:i:s", zone).unwrap_or_default();
        update.date = Some(local_date);
    }

    if let Some(v) = content_struct.get(&key("content"))
        && !matches!(v, Value::Null)
    {
        update.content = Some(v.to_string_bytes());
    }
    if let Some(v) = content_struct.get(&key("author"))
        && !matches!(v, Value::Null)
    {
        update.author = Some(v.to_string_bytes());
    }
    if let Some(v) = content_struct.get(&key("author_url"))
        && !matches!(v, Value::Null)
    {
        update.url = Some(v.to_string_bytes());
    }
    if let Some(v) = content_struct.get(&key("author_email"))
        && !matches!(v, Value::Null)
    {
        update.email = Some(v.to_string_bytes());
    }

    match update_admin_comment_rows(ctx, &update) {
        Ok(0) => CallOutcome::Fault(IxrError::new(
            500,
            "Sorry, the comment could not be updated.",
        )),
        Ok(_) => {
            do_action(
                ctx,
                "xmlrpc_call_success_wp_editComment",
                &[Value::Int(comment_id), args],
            );
            CallOutcome::Value(Value::Bool(true))
        }
        Err(e) => CallOutcome::Unsupported(e),
    }
}

/// `wp_xmlrpc_server::wp_newComment( $args )`.
pub fn wp_new_comment(server: &mut WpXmlrpcServer, ctx: &mut Ctx, mut args: Value) -> CallOutcome {
    WpXmlrpcServer::escape(&mut args);
    let (username, password) = extract_credentials(&args, 1, 2);
    let (post_arg, content_struct) = match &args {
        Value::Array(arr) => (
            arr.get(&Key::Int(3)).cloned().unwrap_or(Value::Null),
            match arr.get(&Key::Int(4)) {
                Some(Value::Array(m)) => m.clone(),
                _ => PhpArray::new(),
            },
        ),
        _ => (Value::Null, PhpArray::new()),
    };

    let allow_anon = apply_filters(
        ctx,
        "xmlrpc_allow_anonymous_comments",
        Value::Bool(false),
        &[],
    )
    .to_bool();

    let logged_in_uid = match server.login(ctx, &username, &password) {
        Ok(uid) => Some(uid),
        Err(super::server::LoginFailure::Unsupported(e)) => return CallOutcome::Unsupported(e),
        Err(super::server::LoginFailure::Fault(err)) => {
            let reg_required = match oxipress_options::get(ctx, "comment_registration", None) {
                Ok(v) => v.to_bool(),
                Err(e) => return CallOutcome::Unsupported(e.to_string()),
            };
            if allow_anon && reg_required {
                return CallOutcome::Fault(IxrError::new(
                    403,
                    "Sorry, you must be logged in to comment.",
                ));
            } else if !allow_anon {
                return CallOutcome::Fault(err);
            }
            None
        }
    };

    let post_id = if post_arg.numeric_value().is_some() {
        post_arg.to_int().abs()
    } else {
        let url_bytes = wp_unslash(post_arg).to_string_bytes();
        match url_to_postid(ctx, &url_bytes) {
            Ok(id) => id,
            Err(e) => return CallOutcome::Unsupported(format!("{e:?}")),
        }
    };

    if post_id == 0 {
        return CallOutcome::Fault(IxrError::new(404, "Invalid post ID."));
    }

    let post_row = match get_post_row(ctx, post_id) {
        Ok(Some(p)) => p,
        Ok(None) => return CallOutcome::Fault(IxrError::new(404, "Invalid post ID.")),
        Err(e) => return CallOutcome::Unsupported(e),
    };

    match comments_open(ctx, &post_row) {
        Ok(true) => {}
        Ok(false) => {
            return CallOutcome::Fault(IxrError::new(
                403,
                "Sorry, comments are closed for this item.",
            ));
        }
        Err(e) => return CallOutcome::Unsupported(e.to_string()),
    }

    let post_status = row_field(&post_row, "post_status");
    if post_status == b"publish" {
        let can_edit = match current_user_can(ctx, b"edit_post", &[Value::Int(post_id)]) {
            Ok(v) => v,
            Err(e) => return CallOutcome::Unsupported(format!("{e:?}")),
        };
        if !can_edit && post_password_required(ctx, &post_row) {
            return CallOutcome::Fault(IxrError::new(
                403,
                "Sorry, you are not allowed to comment on this post.",
            ));
        }
    }

    if post_status == b"private" {
        let can_read = match current_user_can(ctx, b"read_post", &[Value::Int(post_id)]) {
            Ok(v) => v,
            Err(e) => return CallOutcome::Unsupported(format!("{e:?}")),
        };
        if !can_read {
            return CallOutcome::Fault(IxrError::new(
                403,
                "Sorry, you are not allowed to comment on this post.",
            ));
        }
    }

    let content_raw = content_struct
        .get(&key("content"))
        .map(Value::to_string_bytes)
        .unwrap_or_default();
    let comment_content = php_trim_bytes(&content_raw).to_vec();

    let (author, author_email, author_url, comment_user_id) = if let Some(uid) = logged_in_uid {
        let prefix = ctx.table_prefix();
        let user_row = match ctx.query_rows(&format!(
            "SELECT ID, display_name, user_email, user_url FROM {prefix}users WHERE ID = {uid} LIMIT 1"
        )) {
            Ok(rows) => rows.into_iter().next(),
            Err(e) => return CallOutcome::Unsupported(e.to_string()),
        };
        let Some(ur) = user_row else {
            return CallOutcome::Unsupported("logged-in user missing from users table".into());
        };
        (
            row_field(&ur, "display_name"),
            row_field(&ur, "user_email"),
            row_field(&ur, "user_url"),
            uid as i64,
        )
    } else {
        let a = content_struct
            .get(&key("author"))
            .filter(|v| !matches!(v, Value::Null))
            .map(|v| wp_unslash(v.clone()).to_string_bytes())
            .unwrap_or_default();
        let e = content_struct
            .get(&key("author_email"))
            .filter(|v| !matches!(v, Value::Null))
            .map(|v| wp_unslash(v.clone()).to_string_bytes())
            .unwrap_or_default();
        let u = content_struct
            .get(&key("author_url"))
            .filter(|v| !matches!(v, Value::Null))
            .map(|v| wp_unslash(v.clone()).to_string_bytes())
            .unwrap_or_default();

        let req_name_email = match oxipress_options::get(ctx, "require_name_email", None) {
            Ok(v) => v.to_bool(),
            Err(err) => return CallOutcome::Unsupported(err.to_string()),
        };
        if req_name_email {
            if e.len() < 6 || a.is_empty() {
                return CallOutcome::Fault(IxrError::new(
                    403,
                    "Comment author name and email are required.",
                ));
            }
            if !is_email(ctx, &e).to_bool() {
                return CallOutcome::Fault(IxrError::new(
                    403,
                    "A valid email address is required.",
                ));
            }
        }
        (a, e, u, 0)
    };

    let comment_parent = content_struct
        .get(&key("comment_parent"))
        .filter(|v| !matches!(v, Value::Null))
        .map_or(0, |v| v.to_int().abs());

    let allow_empty = apply_filters(ctx, "allow_empty_comment", Value::Bool(false), &[]).to_bool();
    if !allow_empty && comment_content.is_empty() {
        return CallOutcome::Fault(IxrError::new(403, "Comment is required."));
    }

    do_action(ctx, "xmlrpc_call", &[text("wp.newComment"), args.clone()]);

    let kses = match current_user_can(ctx, b"unfiltered_html", &[]) {
        Ok(can) => !can,
        Err(e) => return CallOutcome::Unsupported(format!("{e:?}")),
    };

    match insert_admin_reply(
        ctx,
        post_id,
        author,
        author_email,
        author_url,
        comment_content,
        b"comment".to_vec(),
        comment_parent,
        comment_user_id,
        kses,
    ) {
        Ok(Ok(comment_id)) => {
            if comment_id <= 0 {
                return CallOutcome::Fault(IxrError::new(
                    403,
                    "An error occurred while processing your comment. Please ensure all fields are filled correctly and try again.",
                ));
            }
            do_action(
                ctx,
                "xmlrpc_call_success_wp_newComment",
                &[Value::Int(comment_id), args],
            );
            CallOutcome::Value(Value::Int(comment_id))
        }
        Ok(Err((msg, _))) => CallOutcome::Fault(IxrError::new(403, msg)),
        Err(e) => CallOutcome::Unsupported(e),
    }
}

/// `wp_xmlrpc_server::wp_getCommentCount( $args )`.
pub fn wp_get_comment_count(
    server: &mut WpXmlrpcServer,
    ctx: &mut Ctx,
    mut args: Value,
) -> CallOutcome {
    WpXmlrpcServer::escape(&mut args);
    let (username, password) = extract_credentials(&args, 1, 2);
    let post_id = match &args {
        Value::Array(arr) => arr.get(&Key::Int(3)).map_or(0, Value::to_int),
        _ => 0,
    };

    if let Err(fail) = server.login(ctx, &username, &password) {
        return fail.into_outcome();
    }

    match get_post_row(ctx, post_id) {
        Ok(Some(_)) => {}
        Ok(None) => return CallOutcome::Fault(IxrError::new(404, "Invalid post ID.")),
        Err(e) => return CallOutcome::Unsupported(e),
    }

    match current_user_can(ctx, b"edit_post", &[Value::Int(post_id)]) {
        Ok(true) => {}
        Ok(false) => {
            return CallOutcome::Fault(IxrError::new(
                403,
                "Sorry, you are not allowed to access details of this post.",
            ));
        }
        Err(e) => return CallOutcome::Unsupported(format!("{e:?}")),
    }

    do_action(
        ctx,
        "xmlrpc_call",
        &[text("wp.getCommentCount"), args.clone()],
    );

    let counts = match get_comment_count(ctx, post_id) {
        Ok(c) => c,
        Err(e) => return CallOutcome::Unsupported(format!("{e:?}")),
    };
    let find = |name: &str| -> i64 {
        counts
            .iter()
            .find(|(k, _)| *k == name)
            .map_or(0, |(_, v)| *v)
    };

    let mut out = PhpArray::new();
    out.insert(key("approved"), Value::Int(find("approved")));
    out.insert(
        key("awaiting_moderation"),
        Value::Int(find("awaiting_moderation")),
    );
    out.insert(key("spam"), Value::Int(find("spam")));
    out.insert(key("total_comments"), Value::Int(find("total_comments")));
    CallOutcome::Value(Value::Array(out))
}

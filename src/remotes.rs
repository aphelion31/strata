//! Purpose: Remotes pages: the list with storage use, New Remote, Edit Remote and delete,
//!          ported from the original React UI (web/src/pages/Remotes*.tsx).
//! Caller: web::router.
//! Dependencies: rc (config/dump, config/get, config/create, config/update, config/delete,
//!               operations/about), options (shared option form), format, settings (usage switch).
//! Main functions: routes, page, table, usage, new_page, new_submit, edit_page, edit_submit,
//!                 delete_dialog, delete_submit.
//! Side effects: Creates, changes and deletes remote configs in rclone. Never touches files.

use crate::options::{self, Backend, Refresh};
use crate::rc::RcError;
use crate::web::{App, Shell, encode, fail, render};
use askama::Template;
use axum::{
    Form, Router,
    extract::{Path, Query, State},
    http::{HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::time::Duration;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/remotes", get(page))
        .route("/remotes/list", get(list))
        .route("/remotes/usage", get(usage))
        .route("/remotes/new", get(new_page).post(new_submit))
        .route("/remotes/options", get(options_fields))
        .route("/remotes/{name}/edit", get(edit_page).post(edit_submit))
        .route(
            "/remotes/{name}/delete",
            get(delete_dialog).post(delete_submit),
        )
}

/// Usage columns: the app settings switch (`settings::usage_enabled`), read on every render.
async fn usage_enabled() -> bool {
    crate::settings::usage_enabled().await
}

/// Remote types whose storage use rclone can report (the original's SUPPORTS_ABOUT list).
const SUPPORTS_ABOUT: &[&str] = &[
    "box",
    "dropbox",
    "gofile",
    "drive",
    "filen",
    "hdfs",
    "internetarchive",
    "jottacloud",
    "koofr",
    "mailru",
    "mega",
    "azurefiles",
    "onedrive",
    "opendrive",
    "swift",
    "pcloud",
    "pikpak",
    "pixeldrain",
    "premiumizeme",
    "putio",
    "protondrive",
    "quatrix",
    "seafile",
    "sftp",
    "webdav",
    "yandex",
    "zoho",
    "local",
];

/// Bars from this share used upward are red, as in the original.
const FULL_PERCENT: u32 = 85;

/// Usage calls give up after this long, as the original does.
const ABOUT_TIMEOUT: Duration = Duration::from_secs(8);

/// Remote name as rclone stores it, and what the page accepts from a form.
fn name_ok(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Remote is required.".into());
    }
    if name
        .chars()
        .any(|c| matches!(c, ':' | '/' | '\\' | '<' | '>' | '&' | '"' | '\'') || c.is_control())
    {
        return Err("Remote name cannot contain : / \\ < > & \" ' or control characters".into());
    }
    Ok(name)
}

/// One path segment: every byte but the unreserved ones is escaped.
fn seg(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// All remotes as name -> type, from config/dump.
async fn remotes(app: &App) -> Result<Map<String, Value>, String> {
    let dump = app
        .rc
        .call("config/dump", json!({}))
        .await
        .map_err(|e| e.0)?;
    Ok(dump.as_object().cloned().unwrap_or_default())
}

/// The type of a configured remote. Anything not configured is refused before an RC call.
async fn remote_kind(app: &App, name: &str) -> Result<String, String> {
    let all = remotes(app).await?;
    all.get(name)
        .map(|section| section["type"].as_str().unwrap_or("").to_string())
        .ok_or_else(|| "Unknown remote".to_string())
}

// ---- list --------------------------------------------------------------------------------

#[derive(Deserialize, Default)]
struct ListQuery {
    #[serde(default)]
    q: String,
}

#[derive(Template)]
#[template(path = "remotes.html")]
struct Page {
    shell: Shell,
    query: String,
    table: String,
    notice: String,
}

/// `?notice=created|updated&name=...` after a save: the toast is shown on arrival.
#[derive(Deserialize, Default)]
struct PageQuery {
    #[serde(default)]
    notice: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    q: String,
}

fn notice_text(kind: &str, name: &str) -> String {
    match kind {
        "created" => format!("Remote \"{name}\" created successfully."),
        "updated" => format!("Remote \"{name}\" updated successfully."),
        _ => String::new(),
    }
}

async fn page(State(app): State<App>, Query(q): Query<PageQuery>) -> Response {
    let shell = Shell::new(&app, "remotes").await;
    let table = table_html(&app, &shell.base, &q.q).await;
    render(Page {
        shell,
        query: q.q,
        table,
        notice: notice_text(&q.notice, &q.name),
    })
}

#[derive(Template)]
#[template(path = "remotes_table.html")]
struct Table {
    base: String,
    error: String,
    rows: Vec<Row>,
    empty: bool,
}

struct Row {
    name: String,
    name_url: String,
    kind: String,
    /// "load": fetch usage on arrival; "check": a button fetches it; "none": a dash.
    usage_mode: &'static str,
    usage_url: String,
    edit_url: String,
    delete_url: String,
}

/// The list table, for the page and for search and refresh (see remotes.html).
async fn list(State(app): State<App>, Query(q): Query<ListQuery>) -> Response {
    let base = app.cfg.base_path.clone();
    render(table_view(&app, &base, &q.q).await)
}

/// The list rendered to HTML, for embedding in the page.
async fn table_html(app: &App, base: &str, query: &str) -> String {
    table_view(app, base, query)
        .await
        .render()
        .unwrap_or_default()
}

async fn table_view(app: &App, base: &str, query: &str) -> Table {
    let usage_on = usage_enabled().await;
    let needle = query.trim().to_lowercase();
    match remotes(app).await {
        Ok(all) => {
            let mut names: Vec<(String, String)> = all
                .iter()
                .map(|(name, section)| {
                    (
                        name.clone(),
                        section["type"].as_str().unwrap_or("").to_string(),
                    )
                })
                .collect();
            names.sort_by_key(|(name, _)| name.to_lowercase());
            let total = names.len();
            let rows: Vec<Row> = names
                .into_iter()
                .filter(|(name, kind)| {
                    needle.is_empty()
                        || name.to_lowercase().contains(&needle)
                        || kind.to_lowercase().contains(&needle)
                })
                .map(|(name, kind)| {
                    let supported = SUPPORTS_ABOUT.contains(&kind.as_str());
                    let usage_mode = match (usage_on, supported) {
                        (true, true) => "load",
                        (false, true) => "check",
                        _ => "none",
                    };
                    Row {
                        name_url: format!("{base}/remotes/{}", seg(&name)),
                        usage_url: format!(
                            "{base}/remotes/usage?fs={}",
                            encode(&format!("{name}:"))
                        ),
                        edit_url: format!("{base}/remotes/{}/edit", seg(&name)),
                        delete_url: format!("{base}/remotes/{}/delete", seg(&name)),
                        kind,
                        usage_mode,
                        name,
                    }
                })
                .collect();
            Table {
                base: base.to_string(),
                error: String::new(),
                empty: total == 0 && needle.is_empty(),
                rows,
            }
        }
        Err(message) => Table {
            base: base.to_string(),
            error: message,
            rows: Vec::new(),
            empty: false,
        },
    }
}

// ---- usage -------------------------------------------------------------------------------

#[derive(Deserialize)]
struct UsageQuery {
    fs: String,
}

#[derive(Template)]
#[template(path = "remote_usage.html")]
struct UsageView {
    /// "meter" (bar with total), "used" (no total), "dash", "auth", "error".
    state: &'static str,
    used: String,
    total: String,
    percent: u32,
    percent_label: String,
    full: bool,
    message: String,
}

impl UsageView {
    fn dash() -> Self {
        Self::blank("dash")
    }
    fn blank(state: &'static str) -> Self {
        Self {
            state,
            used: String::new(),
            total: String::new(),
            percent: 0,
            percent_label: String::new(),
            full: false,
            message: String::new(),
        }
    }
}

/// Mirrors `isAuthError`: a token or login problem asks the user to reconnect the remote.
fn is_auth_error(message: &str) -> bool {
    [
        "token expired",
        "invalid_grant",
        "401",
        "403",
        "Unauthorized",
        "Forbidden",
        "empty token found",
    ]
    .iter()
    .any(|needle| message.contains(needle))
}

/// Storage use of one remote, loaded after the table so a slow Drive does not hold it back.
async fn usage(State(app): State<App>, Query(q): Query<UsageQuery>) -> Response {
    let Some(name) = q.fs.strip_suffix(':') else {
        return remote_error(StatusCode::BAD_REQUEST, "Unknown remote");
    };
    let kind = match remote_kind(&app, name).await {
        Ok(kind) => kind,
        Err(message) => return remote_error(StatusCode::NOT_FOUND, &message),
    };
    if !SUPPORTS_ABOUT.contains(&kind.as_str()) {
        return render(UsageView::dash());
    }
    let fs = format!("{name}:");
    let about = tokio::time::timeout(
        ABOUT_TIMEOUT,
        app.rc.call("operations/about", json!({ "fs": fs })),
    )
    .await;
    let answer = match about {
        Err(_) => Err(RcError("Request timed out".into())),
        Ok(answer) => answer,
    };
    match answer {
        Ok(about) => render(usage_view(&about)),
        Err(RcError(message)) if is_auth_error(&message) => {
            let mut view = UsageView::blank("auth");
            view.message = message;
            render(view)
        }
        Err(RcError(message)) => {
            let mut view = UsageView::blank("error");
            view.message = message;
            render(view)
        }
    }
}

fn remote_error(status: StatusCode, message: &str) -> Response {
    (status, message.to_string()).into_response()
}

/// Same arithmetic as `parseRemoteUsage`: no `used` means no answer, no total means no bar.
fn usage_view(about: &Value) -> UsageView {
    let Some(used) = about["used"].as_f64() else {
        return UsageView::dash();
    };
    let total = about["total"].as_f64().filter(|t| *t > 0.0);
    let Some(total) = total else {
        let mut view = UsageView::blank("used");
        view.used = crate::format::bytes(used);
        return view;
    };
    let percent = ((used / total) * 100.0).round();
    UsageView {
        state: "meter",
        used: crate::format::bytes(used),
        total: crate::format::bytes(total),
        percent: percent.clamp(0.0, 100.0) as u32,
        percent_label: format!("{percent}%"),
        full: percent as u32 >= FULL_PERCENT,
        message: String::new(),
    }
}

// ---- shared form pages (New and Edit) -----------------------------------------------------

#[derive(Template)]
#[template(path = "remotes_form.html")]
struct RemoteForm {
    shell: Shell,
    title: String,
    description: String,
    /// Form action (POST) and the cancel link.
    action: String,
    cancel_url: String,
    reset_url: String,
    is_edit: bool,
    name: String,
    kind: String,
    kind_label: String,
    /// New: the type select lists these; Edit: unused.
    backends: Vec<(String, String, bool)>,
    options: String,
    error: String,
    submit_label: String,
    options_url: String,
}

fn kind_label(b: &Backend) -> String {
    if b.description.is_empty() {
        b.name.clone()
    } else {
        b.description.clone()
    }
}

fn form_refresh(base: &str) -> Refresh {
    Refresh {
        url: format!("{base}/remotes/options"),
        target: "#remote-options".into(),
    }
}

/// The option fields for the chosen type. The provider field refreshes this fragment; the
/// type select refreshes it too, and then the typed values are dropped (as the original does).
async fn options_fields(
    State(app): State<App>,
    headers: axum::http::HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> Response {
    let base = app.cfg.base_path.clone();
    let kind = q.get("type").cloned().unwrap_or_default();
    let backends = match options::backends(&app).await {
        Ok(backends) => backends,
        Err(message) => return fail(&format!("Unable to load remote providers: {message}")),
    };
    let Some(backend) = options::find(&backends, &kind) else {
        return Html(String::new()).into_response();
    };
    // A changed type starts from the defaults; a changed provider keeps what was typed.
    let from_type = headers.get("hx-trigger-name").and_then(|v| v.to_str().ok()) == Some("type");
    let values: HashMap<String, String> = if from_type {
        HashMap::new()
    } else {
        q.iter()
            .filter_map(|(k, v)| {
                k.strip_prefix(options::PREFIX)
                    .map(|n| (n.to_string(), v.clone()))
            })
            .collect()
    };
    let provider = q
        .get(&format!("{}provider", options::PREFIX))
        .cloned()
        .unwrap_or_default();
    let sections = options::sections(&backend.options, &kind, &provider, &values, "", false);
    Html(options::form_html(&sections, Some(&form_refresh(&base)))).into_response()
}

async fn new_page(State(app): State<App>) -> Response {
    let shell = Shell::new(&app, "remotes").await;
    let base = app.cfg.base_path.clone();
    match options::backends(&app).await {
        Ok(list) => render(new_form(
            shell,
            &base,
            &list,
            String::new(),
            String::new(),
            HashMap::new(),
            String::new(),
        )),
        Err(message) => {
            let mut form = new_form(
                shell,
                &base,
                &[],
                String::new(),
                String::new(),
                HashMap::new(),
                String::new(),
            );
            form.error = message;
            render(form)
        }
    }
}

fn new_form(
    shell: Shell,
    base: &str,
    list: &[Backend],
    name: String,
    kind: String,
    values: HashMap<String, String>,
    provider: String,
) -> RemoteForm {
    let backend = options::find(list, &kind);
    let options_html = match backend {
        Some(b) => {
            let s = options::sections(&b.options, &kind, &provider, &values, "", false);
            options::form_html(&s, Some(&form_refresh(base)))
        }
        None => String::new(),
    };
    RemoteForm {
        shell,
        title: "New Remote".into(),
        description: "Set up a new remote endpoint and choose its connection settings.".into(),
        action: format!("{base}/remotes/new"),
        cancel_url: format!("{base}/remotes"),
        reset_url: format!("{base}/remotes/new"),
        is_edit: false,
        name,
        kind_label: backend.map(kind_label).unwrap_or_default(),
        backends: list
            .iter()
            .map(|b| (b.name.clone(), kind_label(b), b.name == kind))
            .collect(),
        kind,
        options: options_html,
        error: String::new(),
        submit_label: "Create Remote".into(),
        options_url: format!("{base}/remotes/options"),
    }
}

/// POST /remotes/new: config/create with the values that differ from the defaults.
async fn new_submit(State(app): State<App>, Form(posted): Form<Vec<(String, String)>>) -> Response {
    let field = |key: &str| {
        posted
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    let name = match name_ok(&field("name")) {
        Ok(name) => name.to_string(),
        Err(message) => return fail(&message),
    };
    let kind = field("type");
    let provider = field(&format!("{}provider", options::PREFIX));
    let backends = match options::backends(&app).await {
        Ok(list) => list,
        Err(message) => return fail(&format!("Unable to load remote providers: {message}")),
    };
    let Some(backend) = options::find(&backends, &kind) else {
        return fail("Select a remote type.");
    };
    match remotes(&app).await {
        Ok(all) if all.contains_key(&name) => {
            return fail(&format!("A remote named \"{name}\" already exists."));
        }
        Err(message) => return fail(&message),
        Ok(_) => {}
    }
    let parameters = options::parameters(&backend.options, &kind, &provider, &posted, false);
    match app
        .rc
        .call(
            "config/create",
            json!({ "name": name, "type": kind, "parameters": parameters }),
        )
        .await
    {
        Ok(_) => redirect_to_list(&app, "created", &name),
        Err(RcError(message)) if message.contains("address already in use") => {
            fail("Rclone Oauth Client is stuck, please restart the UI to add new remotes.")
        }
        Err(RcError(message)) => fail(&format!("Could not create remote: {message}")),
    }
}

/// Success after a save: HTMX follows HX-Redirect; the list shows the toast from the query.
fn redirect_to_list(app: &App, notice: &str, name: &str) -> Response {
    let target = format!(
        "{}/remotes?notice={notice}&name={}",
        app.cfg.base_path,
        encode(name)
    );
    let mut res = StatusCode::NO_CONTENT.into_response();
    if let Ok(v) = HeaderValue::from_str(&target) {
        res.headers_mut().insert("hx-redirect", v);
    }
    res
}

async fn edit_page(State(app): State<App>, Path(name): Path<String>) -> Response {
    let shell = Shell::new(&app, "remotes").await;
    let base = app.cfg.base_path.clone();
    let title_name = name.clone();
    let config = match app.rc.call("config/get", json!({ "name": name })).await {
        Ok(config) => config,
        Err(RcError(message)) => {
            return render(edit_error(shell, &base, &title_name, message));
        }
    };
    let kind = config["type"].as_str().unwrap_or("").to_string();
    let backends = match options::backends(&app).await {
        Ok(list) => list,
        Err(message) => return render(edit_error(shell, &base, &title_name, message)),
    };
    let values: HashMap<String, String> = config
        .as_object()
        .into_iter()
        .flatten()
        .filter(|(k, _)| k.as_str() != "type")
        .map(|(k, v)| (k.clone(), options::as_text(v)))
        .collect();
    let provider = values.get("provider").cloned().unwrap_or_default();
    let (options_html, kind_text) = match options::find(&backends, &kind) {
        Some(b) => {
            let s = options::sections(&b.options, &kind, &provider, &values, "", false);
            (
                options::form_html(&s, Some(&form_refresh(&base))),
                kind_label(b),
            )
        }
        None => (String::new(), kind.clone()),
    };
    render(RemoteForm {
        shell,
        title: format!("Edit Remote: {name}"),
        description: "Modify the configuration for this remote.".into(),
        action: format!("{base}/remotes/{}/edit", seg(&name)),
        cancel_url: format!("{base}/remotes"),
        reset_url: String::new(),
        is_edit: true,
        name,
        kind,
        kind_label: kind_text,
        backends: Vec::new(),
        options: options_html,
        error: String::new(),
        submit_label: "Save Changes".into(),
        options_url: format!("{base}/remotes/options"),
    })
}

fn edit_error(shell: Shell, base: &str, name: &str, message: String) -> RemoteForm {
    RemoteForm {
        shell,
        title: format!("Edit Remote: {name}"),
        description: "Modify the configuration for this remote.".into(),
        action: format!("{base}/remotes/{}/edit", seg(name)),
        cancel_url: format!("{base}/remotes"),
        reset_url: String::new(),
        is_edit: true,
        name: name.to_string(),
        kind: String::new(),
        kind_label: String::new(),
        backends: Vec::new(),
        options: String::new(),
        error: message,
        submit_label: "Save Changes".into(),
        options_url: format!("{base}/remotes/options"),
    }
}

/// POST /remotes/{name}/edit: config/update with every shown option.
async fn edit_submit(
    State(app): State<App>,
    Path(name): Path<String>,
    Form(posted): Form<Vec<(String, String)>>,
) -> Response {
    let kind = match remote_kind(&app, &name).await {
        Ok(kind) => kind,
        Err(message) => return fail(&message),
    };
    let backends = match options::backends(&app).await {
        Ok(list) => list,
        Err(message) => return fail(&format!("Unable to load remote providers: {message}")),
    };
    let Some(backend) = options::find(&backends, &kind) else {
        return fail("Unknown remote type");
    };
    let provider = posted
        .iter()
        .find(|(k, _)| k == &format!("{}provider", options::PREFIX))
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    let parameters: Map<String, Value> =
        options::parameters(&backend.options, &kind, &provider, &posted, true);
    match app
        .rc
        .call(
            "config/update",
            json!({ "name": name, "parameters": parameters }),
        )
        .await
    {
        Ok(_) => redirect_to_list(&app, "updated", &name),
        Err(RcError(message)) => fail(&format!("Could not update remote: {message}")),
    }
}

// ---- delete --------------------------------------------------------------------------------

#[derive(Template)]
#[template(path = "remotes_delete.html")]
struct DeleteDialog {
    name: String,
    action: String,
    query: String,
}

#[derive(Deserialize, Default)]
struct DeleteQuery {
    #[serde(default)]
    q: String,
}

/// Confirmation for delete: the list's search stays in place after the table is redrawn.
async fn delete_dialog(
    State(app): State<App>,
    Path(name): Path<String>,
    Query(q): Query<DeleteQuery>,
) -> Response {
    if let Err(message) = remote_kind(&app, &name).await {
        return fail(&message);
    }
    render(DeleteDialog {
        action: format!("{}/remotes/{}/delete", app.cfg.base_path, seg(&name)),
        name,
        query: q.q,
    })
}

#[derive(Deserialize, Default)]
struct DeleteForm {
    #[serde(default)]
    q: String,
}

/// config/delete, then the list is redrawn and the dialog closes.
async fn delete_submit(
    State(app): State<App>,
    Path(name): Path<String>,
    Form(form): Form<DeleteForm>,
) -> Response {
    if let Err(message) = remote_kind(&app, &name).await {
        return fail(&message);
    }
    if let Err(RcError(message)) = app.rc.call("config/delete", json!({ "name": name })).await {
        return fail(&format!("Could not delete remote: {message}"));
    }
    let base = app.cfg.base_path.clone();
    let table = table_html(&app, &base, &form.q).await;
    let mut res = ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], table).into_response();
    crate::web::notify(
        &mut res,
        true,
        "Remote deleted successfully.",
        &["closeDialog"],
    );
    res
}

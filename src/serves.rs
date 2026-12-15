//! Purpose: Serves page, ported from web/src/pages/Serves.tsx: every active serve (serve/list) as a table
//! row, with stop behind a confirmation. Only serve ids rclone lists can be stopped.
//! Caller: web::router.
//! Dependencies: rc (serve/list, serve/stop, serve/start, serve/types, options), web, mounts::remote_name.
//! Main functions: routes, serve_rows, auth_label, stop.
//! Side effects: Stopping a serve closes its endpoint for every client.

use crate::mounts::{Choice, Group, remote_name};
use crate::options;
use crate::rc::RcError;
use crate::web::{App, Shell, encode, fail, notify, render};
use askama::Template;
use axum::{
    Form, Router,
    extract::{Query, State},
    response::Response,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Map, Value, json};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/serves", get(page))
        .route("/serves/list", get(list))
        .route("/serves/stop-dialog", get(stop_dialog))
        .route("/serves/stop", post(stop))
        .route("/serves/new", get(new_page).post(new_submit))
        .route("/serves/new/form", get(new_fragment))
}

/// One row of the serves table.
pub struct Serve {
    pub id: String,
    pub remote: String,
    pub source: String,
    pub protocol: String,
    pub address: String,
    pub auth: String,
    pub stop_url: String,
    pub confirm: String,
}

/// The table, or why serve/list could not be read.
pub struct Live {
    pub base: String,
    pub error: String,
    pub serves: Vec<Serve>,
}

#[derive(Template)]
#[template(path = "serves.html")]
struct Page {
    shell: Shell,
    live: Live,
    notice: String,
}

#[derive(Template)]
#[template(path = "serves_live.html")]
struct ListPartial {
    live: Live,
}

#[derive(Template)]
#[template(path = "serves_stop.html")]
struct StopDialog {
    base: String,
    id: String,
    confirm: String,
}

/// `hasTruthyValue`: a key set to a non-empty string, a true flag, a non-zero number or a non-empty list.
fn truthy(config: &Map<String, Value>, keys: &[&str]) -> bool {
    keys.iter().any(|key| match config.get(*key) {
        Some(Value::String(s)) => !s.trim().is_empty(),
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|n| n != 0.0),
        Some(Value::Array(items)) => !items.is_empty(),
        Some(Value::Null) | None => false,
        Some(_) => true,
    })
}

/// Same as getServeAuthLabel: how clients authenticate, read from the serve params and their `opt`.
pub fn auth_label(params: &Value) -> &'static str {
    let mut merged = params.as_object().cloned().unwrap_or_default();
    if let Some(opt) = params["opt"].as_object() {
        merged.extend(opt.clone());
    }
    if truthy(&merged, &["no_auth"]) {
        return "none";
    }
    if truthy(
        &merged,
        &[
            "key",
            "key_file",
            "key_file_pass",
            "key_pem",
            "authorized_keys",
            "authorized_keys_file",
        ],
    ) {
        return "key";
    }
    if truthy(
        &merged,
        &["user", "username", "pass", "password", "htpasswd"],
    ) {
        return "basic";
    }
    if truthy(&merged, &["auth_proxy"]) {
        return "proxy";
    }
    "none"
}

fn serve_of(item: &Value, base: &str) -> Option<Serve> {
    let id = item["id"].as_str()?.to_string();
    let params = &item["params"];
    let fs = params["fs"].as_str().unwrap_or_default();
    Some(Serve {
        stop_url: format!("{base}/serves/stop-dialog?id={}", encode(&id)),
        confirm: format!("Are you sure you want to stop serve \"{id}\"?"),
        id,
        remote: if fs.is_empty() {
            "Unknown".into()
        } else {
            remote_name(fs).to_string()
        },
        source: if fs.is_empty() {
            "-".into()
        } else {
            fs.to_string()
        },
        protocol: params["type"].as_str().unwrap_or("unknown").to_string(),
        address: item["addr"].as_str().unwrap_or_default().to_string(),
        auth: auth_label(params).to_string(),
    })
}

async fn serve_list(app: &App) -> Live {
    let base = app.cfg.base_path.clone();
    match app.rc.call("serve/list", json!({})).await {
        Ok(answer) => Live {
            serves: answer["list"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| serve_of(item, &base))
                .collect(),
            base,
            error: String::new(),
        },
        Err(RcError(message)) => Live {
            base,
            error: message,
            serves: Vec::new(),
        },
    }
}

/// `?notice=started&id=...` after a start: the list shows the toast on arrival.
#[derive(Deserialize)]
struct Notice {
    #[serde(default)]
    notice: String,
    #[serde(default)]
    id: String,
}

async fn page(State(app): State<App>, Query(q): Query<Notice>) -> Response {
    let shell = Shell::new(&app, "serves").await;
    let notice = match (q.notice.as_str(), q.id.is_empty()) {
        ("started", false) => format!("Serve started (id: {}).", q.id),
        ("started", true) => "Serve started successfully.".to_string(),
        _ => String::new(),
    };
    render(Page {
        live: serve_list(&app).await,
        shell,
        notice,
    })
}

async fn list(State(app): State<App>) -> Response {
    render(ListPartial {
        live: serve_list(&app).await,
    })
}

#[derive(Deserialize)]
struct Target {
    id: String,
}

async fn stop_dialog(State(app): State<App>, Query(target): Query<Target>) -> Response {
    let live = serve_list(&app).await;
    match live.serves.into_iter().find(|s| s.id == target.id) {
        Some(serve) => render(StopDialog {
            base: app.cfg.base_path.clone(),
            id: serve.id,
            confirm: serve.confirm,
        }),
        None => fail("Could not stop serve: serve not found"),
    }
}

async fn stop(State(app): State<App>, Form(target): Form<Target>) -> Response {
    let live = serve_list(&app).await;
    if !live.serves.iter().any(|s| s.id == target.id) {
        return fail("Could not stop serve: serve not found");
    }
    match app.rc.call("serve/stop", json!({"id": target.id})).await {
        Ok(_) => {
            let mut res = render(ListPartial {
                live: serve_list(&app).await,
            });
            notify(
                &mut res,
                true,
                "Serve stopped successfully.",
                &["closeDialog"],
            );
            res
        }
        Err(RcError(message)) => fail(&format!("Could not stop serve: {message}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_follows_the_original_order() {
        assert_eq!(auth_label(&json!({"no_auth": true, "user": "a"})), "none");
        assert_eq!(
            auth_label(&json!({"key_file": "id_rsa", "user": "a"})),
            "key"
        );
        assert_eq!(auth_label(&json!({"user": "a"})), "basic");
        assert_eq!(auth_label(&json!({"opt": {"htpasswd": "x"}})), "basic");
        assert_eq!(auth_label(&json!({"auth_proxy": "cmd"})), "proxy");
        assert_eq!(auth_label(&json!({"user": "  "})), "none");
        assert_eq!(auth_label(&json!({})), "none");
    }
}

/// Blocks of options/info that name a serve protocol (SERVE_BLOCK_CANDIDATES in the original).
const SERVE_BLOCK_CANDIDATES: [&str; 8] = [
    "dlna", "ftp", "http", "nfs", "restic", "s3", "sftp", "webdav",
];

/// Serve types: serve/types merged with the protocol blocks options/info describes, sorted.
fn serve_types(types: &Value, info: &Value) -> Vec<String> {
    let mut names: Vec<String> = types
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t.as_str().map(str::to_string))
        .collect();
    for candidate in SERVE_BLOCK_CANDIDATES {
        if info[candidate].as_array().is_some_and(|b| !b.is_empty()) {
            names.push(candidate.to_string());
        }
    }
    names.dedup();
    names.sort();
    names.dedup();
    crate::mounts::sorted(names)
}

/// The serve form: the protocol group for `kind`, then vfs, filter and config (the original's order).
fn serve_groups(info: &Value, current: &Value, kind: &str) -> Vec<Group> {
    let shared = [
        (
            "vfs",
            "VFS",
            "Virtual file system behavior for serve backends.",
            "vfs",
        ),
        (
            "filter",
            "Filter",
            "Inclusion and exclusion rules for served data.",
            "filter",
        ),
        (
            "config",
            "Config",
            "Runtime rclone configuration overrides.",
            "main",
        ),
    ];
    let mut groups = vec![Group {
        key: "serve".into(),
        title: format!("Serve ({kind})"),
        description: "Protocol-specific options including listen address and auth.".into(),
        options: options::option_list(info, kind),
        initial: crate::mounts::initial_values(&current[kind]),
    }];
    groups.extend(shared.iter().map(|(key, title, description, block)| Group {
        key: key.to_string(),
        title: title.to_string(),
        description: description.to_string(),
        options: options::option_list(info, block),
        initial: crate::mounts::initial_values(&current[*block]),
    }));
    groups
}

/// The form of a new serve: remote, subpath, protocol, then the option groups.
pub struct NewForm {
    pub base: String,
    pub failed: Vec<String>,
    pub remotes: Vec<Choice>,
    pub types: Vec<Choice>,
    pub subpath: String,
    pub groups: Vec<String>,
}

#[derive(Template)]
#[template(path = "serves_new.html")]
struct NewPage {
    shell: Shell,
    form: NewForm,
}

#[derive(Template)]
#[template(path = "serves_new_form.html")]
struct FormFragment {
    form: NewForm,
}

/// Builds the form for the protocol in `posted` (or the first one). `reset_serve` drops the protocol
/// options typed for another protocol, as the original does on a type change.
async fn new_form(app: &App, posted: &[(String, String)], reset_serve: bool) -> NewForm {
    let mut deps = crate::mounts::dependencies(app).await;
    let types_value = match app.rc.call("serve/types", json!({})).await {
        Ok(v) => v["types"].clone(),
        Err(RcError(message)) => {
            deps.failed.push(format!("Serve types: {message}"));
            Value::Null
        }
    };
    let types = serve_types(&types_value, &deps.info);
    let posted_type = crate::mounts::field(posted, "type");
    let chosen = if types.contains(&posted_type) {
        posted_type
    } else {
        types.first().cloned().unwrap_or_default()
    };
    let mut groups = Vec::new();
    if deps.failed.is_empty() && !chosen.is_empty() {
        let fields: Vec<(String, String)> = if reset_serve {
            posted
                .iter()
                .filter(|(k, _)| !k.starts_with("serve."))
                .cloned()
                .collect()
        } else {
            posted.to_vec()
        };
        for group in serve_groups(&deps.info, &deps.current, &chosen) {
            let (values, changed) = crate::mounts::group_state(&group, &fields);
            groups.push(crate::mounts::group_card(&group, &values, changed));
        }
    }
    NewForm {
        base: app.cfg.base_path.clone(),
        failed: deps.failed,
        remotes: deps
            .remotes
            .iter()
            .map(|name| Choice {
                selected: *name == crate::mounts::field(posted, "remote"),
                name: name.clone(),
            })
            .collect(),
        types: types
            .iter()
            .map(|name| Choice {
                selected: *name == chosen,
                name: name.clone(),
            })
            .collect(),
        subpath: crate::mounts::field(posted, "subpath"),
        groups,
    }
}

/// GET /serves/new: the full page with the first protocol selected.
async fn new_page(State(app): State<App>) -> Response {
    let shell = Shell::new(&app, "serves").await;
    render(NewPage {
        form: new_form(&app, &[], false).await,
        shell,
    })
}

#[derive(Deserialize)]
struct Redraw {
    #[serde(default)]
    reset: String,
}

/// GET /serves/new/form: the form again after a protocol change (`reset=serve` drops its typed options).
async fn new_fragment(
    State(app): State<App>,
    Query(redraw): Query<Redraw>,
    Query(posted): Query<Vec<(String, String)>>,
) -> Response {
    render(FormFragment {
        form: new_form(&app, &posted, redraw.reset == "serve").await,
    })
}

/// POST /serves/new: serve/start with the protocol's options, then vfs, filter and config.
async fn new_submit(State(app): State<App>, Form(posted): Form<Vec<(String, String)>>) -> Response {
    const ERROR: &str = "Could not start serve";
    let remote = crate::mounts::field(&posted, "remote");
    let kind = crate::mounts::field(&posted, "type");
    let addr = crate::mounts::field(&posted, "serve.opt.addr");
    if remote.is_empty() || kind.is_empty() || addr.is_empty() {
        return fail(&format!(
            "{ERROR}: Remote, serve type, and addr are required"
        ));
    }
    let deps = crate::mounts::dependencies(&app).await;
    if !deps.remotes.contains(&remote) {
        return fail(&format!("{ERROR}: remote \"{remote}\" does not exist"));
    }
    let types = match app.rc.call("serve/types", json!({})).await {
        Ok(v) => serve_types(&v["types"], &deps.info),
        Err(RcError(message)) => return fail(&format!("{ERROR}: {message}")),
    };
    if !types.contains(&kind) {
        return fail(&format!("{ERROR}: unknown serve type \"{kind}\""));
    }
    let Some(fs) = crate::mounts::compose_fs(&remote, &crate::mounts::field(&posted, "subpath"))
    else {
        return fail(&format!("{ERROR}: source subpath cannot contain \"..\""));
    };
    let mut body = Map::new();
    body.insert("type".into(), Value::String(kind.clone()));
    body.insert("fs".into(), Value::String(fs));
    body.insert("addr".into(), Value::String(addr));
    for group in serve_groups(&deps.info, &deps.current, &kind) {
        let edited = crate::mounts::edited_parameters(&group, &posted);
        match group.key.as_str() {
            "serve" => body.extend(edited.into_iter().filter(|(k, _)| k != "addr")),
            "vfs" => body.extend(edited),
            "filter" if !edited.is_empty() => {
                body.insert("_filter".into(), Value::Object(edited));
            }
            "config" if !edited.is_empty() => {
                body.insert("_config".into(), Value::Object(edited));
            }
            _ => {}
        }
    }
    match app.rc.call("serve/start", Value::Object(body)).await {
        Ok(answer) => {
            let id = answer["id"].as_str().unwrap_or_default();
            crate::mounts::redirect(&app, &format!("/serves?notice=started&id={}", encode(id)))
        }
        Err(RcError(message)) => fail(&format!("{ERROR}: {message}")),
    }
}

#[cfg(test)]
mod new_tests {
    use super::*;

    #[test]
    fn serve_types_merge_the_protocol_blocks() {
        let info = json!({"sftp": [{"Name": "addr"}], "http": [], "webdav": [{"Name": "addr"}]});
        let types = serve_types(&json!(["dlna", "webdav"]), &info);
        assert_eq!(types, vec!["dlna", "sftp", "webdav"]);
    }
}

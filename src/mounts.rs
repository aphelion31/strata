//! Purpose: Mounts page, ported from web/src/pages/Mounts.tsx: each active rclone mount as a card, with
//! eject behind a confirmation. Mount points are only accepted when rclone lists them.
//! Caller: web::router.
//! Dependencies: rc (mount/listmounts, mount/unmount), format, web.
//! Main functions: routes, list_mounts, uptime, unmount.
//! Side effects: Unmounting detaches a mount from the container.

use crate::format;
use crate::options::{self, OptionDef};
use crate::rc::RcError;
use crate::web::{App, Shell, encode, fail, notify, render};
use askama::Template;
use axum::{
    Form, Router,
    extract::{Query, State},
    http::{HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::HashMap;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/mounts", get(page))
        .route("/mounts/list", get(list))
        .route("/mounts/eject", get(eject_dialog))
        .route("/mounts/unmount", post(unmount))
        .route("/mounts/new", get(new_page).post(new_submit))
}

/// One option group of a mount or serve form (mount, vfs, filter, config; serve adds its own).
pub struct Group {
    pub key: String,
    pub title: String,
    pub description: String,
    pub options: Vec<OptionDef>,
    /// Current values by rclone option name (options/get); a missing one shows the default.
    pub initial: HashMap<String, String>,
}

/// The current values of one option block from options/get.
pub fn initial_values(current: &Value) -> HashMap<String, String> {
    current
        .as_object()
        .map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), options::as_text(v)))
                .collect()
        })
        .unwrap_or_default()
}

/// The posted fields of one group (`<key>.opt.<name>`), with the group prefix removed.
pub fn scoped(posted: &[(String, String)], key: &str) -> Vec<(String, String)> {
    let prefix = format!("{key}.");
    posted
        .iter()
        .filter_map(|(k, v)| {
            k.strip_prefix(&prefix)
                .map(|rest| (rest.to_string(), v.clone()))
        })
        .collect()
}

/// An OptionGroupCard: the group's fields rendered from `values`, named `<key>.opt.<name>` so the
/// groups of one page never clash. `changed` is the count of options the user edited.
pub fn group_card(group: &Group, values: &HashMap<String, String>, changed: usize) -> String {
    // The original starts every group collapsed and opens it once the user has edited something.
    let html = group_card_open(group, values, changed);
    if changed == 0 {
        html.replacen("card option-group\" open>", "card option-group\">", 1)
    } else {
        html
    }
}

fn group_card_open(group: &Group, values: &HashMap<String, String>, changed: usize) -> String {
    let sections = options::sections(
        &group.options,
        "",
        "",
        values,
        &format!("{}-", group.key),
        true,
    );
    let body = options::form_html(&sections, None)
        .replace("name=\"opt.", &format!("name=\"{}.opt.", group.key));
    options::group_html(&group.title, &group.description, changed, &body)
}

/// The options a group sends to rclone: only the ones that differ from what it had (the original's
/// editedValues). Empty when the user changed nothing in this group.
pub fn edited_parameters(group: &Group, posted: &[(String, String)]) -> Map<String, Value> {
    let values = options::values_from(&group.options, &scoped(posted, &group.key));
    let pairs: Vec<(String, String)> = values
        .into_iter()
        .filter(|(name, value)| group.initial.get(name) != Some(value))
        .map(|(name, value)| (format!("{}{name}", options::PREFIX), value))
        .collect();
    options::parameters(&group.options, "", "", &pairs, true)
}

/// The values a group shows and how many options the user changed. Nothing posted: the current
/// values and no edits. Posted: the current values with the posted ones over them.
pub fn group_state(group: &Group, posted: &[(String, String)]) -> (HashMap<String, String>, usize) {
    let scoped_fields = scoped(posted, &group.key);
    if scoped_fields.is_empty() {
        return (group.initial.clone(), 0);
    }
    let mut values = group.initial.clone();
    values.extend(options::values_from(&group.options, &scoped_fields));
    (values, edited_parameters(group, posted).len())
}

/// A sorted list of names, as localeCompare orders them in the original.
pub fn sorted(mut names: Vec<String>) -> Vec<String> {
    names.sort_by_key(|n| (n.to_lowercase(), n.clone()));
    names
}

/// Redirect the browser to `path`; HTMX follows HX-Redirect.
pub fn redirect(app: &App, path: &str) -> Response {
    let mut res = StatusCode::NO_CONTENT.into_response();
    if let Ok(v) = HeaderValue::from_str(&format!("{}{path}", app.cfg.base_path)) {
        res.headers_mut().insert("hx-redirect", v);
    }
    res
}

/// A form field by name, or empty.
pub fn field(posted: &[(String, String)], name: &str) -> String {
    posted
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.trim().to_string())
        .unwrap_or_default()
}

/// Same as normalizeSubpath and composeFs: `remote:` or `remote:/subpath`. None for a `..` segment.
pub fn compose_fs(remote: &str, subpath: &str) -> Option<String> {
    let sub = subpath.trim().trim_start_matches('/');
    if sub.split('/').any(|part| part == "..") {
        return None;
    }
    Some(if sub.is_empty() {
        format!("{remote}:")
    } else {
        format!("{remote}:/{sub}")
    })
}

/// Remotes, mount types and option blocks for the New pages; each failed load is named.
pub struct Dependencies {
    pub remotes: Vec<String>,
    pub info: Value,
    pub current: Value,
    pub failed: Vec<String>,
}

pub async fn dependencies(app: &App) -> Dependencies {
    let mut failed = Vec::new();
    let mut take = |name: &str, res: Result<Value, RcError>| match res {
        Ok(v) => v,
        Err(RcError(message)) => {
            failed.push(format!("{name}: {message}"));
            Value::Null
        }
    };
    let remotes = take(
        "Remotes",
        app.rc.call("config/listremotes", json!({})).await,
    );
    let info = take(
        "Options metadata",
        app.rc.call("options/info", json!({})).await,
    );
    let current = take(
        "Current options",
        app.rc.call("options/get", json!({})).await,
    );
    Dependencies {
        remotes: sorted(
            remotes["remotes"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect(),
        ),
        info,
        current,
        failed,
    }
}

/// A radio-style choice in a select.
pub struct Choice {
    pub name: String,
    pub selected: bool,
}

#[derive(Template)]
#[template(path = "mounts_new.html")]
struct NewPage {
    shell: Shell,
    failed: Vec<String>,
    remotes: Vec<Choice>,
    mount_types: Vec<Choice>,
    mount_point: String,
    subpath: String,
    groups: Vec<String>,
}

/// GET /mounts/new: the source card and the four option groups.
async fn new_page(State(app): State<App>) -> Response {
    let shell = Shell::new(&app, "mounts").await;
    let deps = dependencies(&app).await;
    let mut failed = deps.failed.clone();
    let mount_types = match app.rc.call("mount/types", json!({})).await {
        Ok(v) => v["mountTypes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t.as_str().map(str::to_string))
            .collect::<Vec<_>>(),
        Err(RcError(message)) => {
            failed.push(format!("Mount types: {message}"));
            Vec::new()
        }
    };
    let groups = if failed.is_empty() {
        mount_groups(&deps.info, &deps.current)
            .iter()
            .map(|g| group_card(g, &g.initial, 0))
            .collect()
    } else {
        Vec::new()
    };
    render(NewPage {
        shell,
        failed,
        remotes: deps
            .remotes
            .iter()
            .map(|name| Choice {
                name: name.clone(),
                selected: false,
            })
            .collect(),
        // The first mount type is chosen when there is one, as the original does.
        mount_types: mount_types
            .iter()
            .enumerate()
            .map(|(i, name)| Choice {
                name: name.clone(),
                selected: i == 0,
            })
            .collect(),
        mount_point: String::new(),
        subpath: String::new(),
        groups,
    })
}

/// The mount, vfs, filter and config groups, in the order of the original page. Each group keeps the
/// rclone option block it reads from options/info and options/get.
fn mount_groups(info: &Value, current: &Value) -> Vec<Group> {
    const BLOCKS: [(&str, &str, &str, &str); 4] = [
        ("mount", "Mount", "Mount-specific options.", "mount"),
        ("vfs", "VFS", "Virtual file system behavior.", "vfs"),
        (
            "filter",
            "Filter",
            "Inclusion and exclusion rules.",
            "filter",
        ),
        (
            "config",
            "Config",
            "Runtime rclone configuration overrides.",
            "main",
        ),
    ];
    BLOCKS
        .iter()
        .map(|(key, title, description, block)| Group {
            key: key.to_string(),
            title: title.to_string(),
            description: description.to_string(),
            options: options::option_list(info, block),
            initial: initial_values(&current[*block]),
        })
        .collect()
}

/// POST /mounts/new: mount/mount with the fields and the edited options of each group.
async fn new_submit(State(app): State<App>, Form(posted): Form<Vec<(String, String)>>) -> Response {
    const ERROR: &str = "Could not create mount";
    let remote = field(&posted, "remote");
    let mount_point = field(&posted, "mount_point");
    let mount_type = field(&posted, "mount_type");
    if remote.is_empty() || mount_point.is_empty() {
        return fail(&format!("{ERROR}: Remote and mount point are required"));
    }
    let deps = dependencies(&app).await;
    if !deps.failed.is_empty() {
        return fail(&format!("{ERROR}: {}", deps.failed.join("; ")));
    }
    if !deps.remotes.contains(&remote) {
        return fail(&format!("{ERROR}: remote \"{remote}\" does not exist"));
    }
    let Some(fs) = compose_fs(&remote, &field(&posted, "subpath")) else {
        return fail(&format!("{ERROR}: source subpath cannot contain \"..\""));
    };
    let mut body = Map::new();
    body.insert("fs".into(), Value::String(fs));
    body.insert("mountPoint".into(), Value::String(mount_point));
    if !mount_type.is_empty() {
        body.insert("mountType".into(), Value::String(mount_type));
    }
    for (group, key) in mount_groups(&deps.info, &deps.current)
        .iter()
        .zip(["mountOpt", "vfsOpt", "_filter", "_config"])
    {
        let edited = edited_parameters(group, &posted);
        if !edited.is_empty() {
            body.insert(key.into(), Value::Object(edited));
        }
    }
    match app.rc.call("mount/mount", Value::Object(body)).await {
        Ok(_) => redirect(&app, "/mounts?notice=created"),
        Err(RcError(message)) => fail(&format!("{ERROR}: {message}")),
    }
}

/// One active mount, as the card shows it.
pub struct Mount {
    pub remote: String,
    pub source: String,
    pub mount_point: String,
    pub mounted_on: String,
    pub uptime: String,
    pub eject_url: String,
    pub confirm: String,
}

/// The card list, or why it could not be read.
pub struct Live {
    pub base: String,
    pub error: String,
    pub mounts: Vec<Mount>,
}

#[derive(Template)]
#[template(path = "mounts.html")]
struct Page {
    shell: Shell,
    live: Live,
    notice: String,
}

#[derive(Template)]
#[template(path = "mounts_live.html")]
struct ListPartial {
    live: Live,
}

#[derive(Template)]
#[template(path = "mounts_eject.html")]
struct EjectDialog {
    base: String,
    mount_point: String,
    confirm: String,
}

/// Same as getRemoteName: the part before the first colon, or the whole path.
pub fn remote_name(fs: &str) -> &str {
    match fs.find(':') {
        Some(index) if index > 0 => &fs[..index],
        _ => fs,
    }
}

/// Same as formatUptime: `2d 3h`, `4h 5m` or `6m` since the mount started.
pub fn uptime(mounted_on: &str, now: DateTime<Utc>) -> String {
    let Ok(started) = DateTime::parse_from_rfc3339(mounted_on) else {
        return "Unknown".into();
    };
    let elapsed_ms = (now.timestamp_millis() - started.timestamp_millis()).max(0);
    let total_minutes = elapsed_ms / 60_000;
    let (days, hours, minutes) = (
        total_minutes / 1_440,
        (total_minutes % 1_440) / 60,
        total_minutes % 60,
    );
    if days > 0 {
        format!("{days}d {hours}h")
    } else if hours > 0 {
        format!("{hours}h {minutes}m")
    } else {
        format!("{minutes}m")
    }
}

fn mount_of(item: &Value, base: &str, now: DateTime<Utc>) -> Option<Mount> {
    let source = item["Fs"].as_str()?.to_string();
    let mount_point = item["MountPoint"].as_str()?.to_string();
    let mounted_on = item["MountedOn"].as_str().unwrap_or_default().to_string();
    let remote = remote_name(&source).to_string();
    Some(Mount {
        eject_url: format!("{base}/mounts/eject?mount_point={}", encode(&mount_point)),
        confirm: format!("Are you sure you want to unmount {remote}?"),
        remote,
        source,
        uptime: uptime(&mounted_on, now),
        mounted_on: format::time(&mounted_on),
        mount_point,
    })
}

async fn list_mounts(app: &App) -> Live {
    let base = app.cfg.base_path.clone();
    match app.rc.call("mount/listmounts", json!({})).await {
        Ok(answer) => {
            let now = Utc::now();
            let mounts = answer["mountPoints"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| mount_of(item, &base, now))
                .collect();
            Live {
                base,
                error: String::new(),
                mounts,
            }
        }
        Err(RcError(message)) => Live {
            base,
            error: message,
            mounts: Vec::new(),
        },
    }
}

/// `?notice=created` after a save: the list shows the toast on arrival.
#[derive(Deserialize)]
struct Notice {
    #[serde(default)]
    notice: String,
}

async fn page(State(app): State<App>, Query(q): Query<Notice>) -> Response {
    let shell = Shell::new(&app, "mounts").await;
    let notice = match q.notice.as_str() {
        "created" => "Mount created successfully.".to_string(),
        _ => String::new(),
    };
    render(Page {
        live: list_mounts(&app).await,
        shell,
        notice,
    })
}

async fn list(State(app): State<App>) -> Response {
    render(ListPartial {
        live: list_mounts(&app).await,
    })
}

#[derive(Deserialize)]
struct Target {
    mount_point: String,
}

/// The confirmation for one mount. Only a mount rclone lists can be ejected.
async fn eject_dialog(State(app): State<App>, Query(target): Query<Target>) -> Response {
    let live = list_mounts(&app).await;
    match live
        .mounts
        .into_iter()
        .find(|m| m.mount_point == target.mount_point)
    {
        Some(mount) => render(EjectDialog {
            base: app.cfg.base_path.clone(),
            mount_point: mount.mount_point,
            confirm: mount.confirm,
        }),
        None => fail("Could not eject mount: mount not found"),
    }
}

async fn unmount(State(app): State<App>, Form(target): Form<Target>) -> Response {
    let live = list_mounts(&app).await;
    if !live
        .mounts
        .iter()
        .any(|m| m.mount_point == target.mount_point)
    {
        return fail("Could not eject mount: mount not found");
    }
    match app
        .rc
        .call("mount/unmount", json!({"mountPoint": target.mount_point}))
        .await
    {
        Ok(_) => {
            let mut res = render(ListPartial {
                live: list_mounts(&app).await,
            });
            notify(
                &mut res,
                true,
                "Mount ejected successfully.",
                &["closeDialog"],
            );
            res
        }
        Err(RcError(message)) => fail(&format!("Could not eject mount: {message}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    #[test]
    fn remote_names_stop_at_the_colon() {
        assert_eq!(remote_name("gdrive:"), "gdrive");
        assert_eq!(remote_name("/tmp"), "/tmp");
        assert_eq!(remote_name(":local"), ":local");
    }

    #[test]
    fn uptime_picks_the_largest_unit() {
        let now = Utc.with_ymd_and_hms(2026, 12, 15, 12, 0, 0).unwrap();
        assert_eq!(uptime("2026-12-13T10:00:00Z", now), "2d 2h");
        assert_eq!(uptime("2026-12-15T10:00:00Z", now), "2h 0m");
        assert_eq!(uptime("2026-12-15T11:54:00Z", now), "6m");
        assert_eq!(uptime("not a date", now), "Unknown");
    }
}

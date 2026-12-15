//! Purpose: Explorer for one remote or disk, as the original RemotesDetails page: disks and
//!          remotes in the sidebar, breadcrumbs, search, sorting, upload, download, new folder,
//!          rename, delete and the transfer list (copy or move into the folder on screen).
//! Caller: web::router.
//! Dependencies: rc (core/disks, config/*, operations/*, sync/*, serve/*, job/status), format.
//! Main functions: routes, explorer, listing, transfer, url.
//! Side effects: Changes files on remotes and disks. Folder moves and copies run as rclone jobs,
//!               visible under Transfer. Every path and name is checked before it reaches rclone.

use crate::format;
use crate::web::{App, Shell, encode, fail, notify, render};
use askama::Template;
use axum::{
    Form, Router,
    body::Body,
    extract::{Path, Query, Request, State},
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use chrono::{DateTime, FixedOffset};
use futures_util::TryStreamExt as _;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{cmp::Ordering, sync::LazyLock, time::Duration};

/// Remote types whose backend reports usage (`operations/about`), as in the original.
const ABOUT_TYPES: &[&str] = &[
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

pub fn routes() -> Router<App> {
    Router::new()
        .route("/local", get(local_page))
        .route("/remotes/{name}", get(remote_page))
        .route("/explore/list", get(list_part))
        .route("/explore/usage", get(usage_part))
        .route("/explore/basket", post(basket_part))
        .route("/explore/mkdir", post(mkdir))
        .route("/explore/rename", post(rename))
        .route("/explore/delete", post(delete))
        .route("/explore/transfer", post(transfer))
        .route("/explore/upload", post(upload))
        .route("/explore/download", get(download))
}

/// Address of a folder in the explorer: `/remotes/{name}?path=` for a remote,
/// `/local?disk=&path=` for a disk. `fs` is rclone's form: `name:` or `/disk/`.
pub fn url(base: &str, fs: &str, path: &str) -> String {
    match fs.strip_suffix(':') {
        Some(name) => remote_url(base, name, path),
        None => local_url(base, disk_of(fs), path),
    }
}

fn remote_url(base: &str, name: &str, path: &str) -> String {
    let mut url = format!("{base}/remotes/{}", encode(name));
    push_path(&mut url, path);
    url
}

fn local_url(base: &str, disk: &str, path: &str) -> String {
    let mut url = format!("{base}/local?disk={}", encode(disk));
    push_path(&mut url, path);
    url
}

fn push_path(url: &mut String, path: &str) {
    if !path.is_empty() {
        url.push_str(if url.contains('?') {
            "&path="
        } else {
            "?path="
        });
        url.push_str(&encode(path));
    }
}

/// Disk path as listed by `core/disks`: "/Users/me". The root stays "/".
fn disk_of(fs: &str) -> &str {
    match fs.strip_suffix('/') {
        Some("") | None => fs,
        Some(disk) => disk,
    }
}

/// rclone's form of a disk: always with a trailing slash.
fn disk_fs(disk: &str) -> String {
    if disk.ends_with('/') {
        disk.to_string()
    } else {
        format!("{disk}/")
    }
}

/// Remote names, sorted like the original (locale order, close to case-insensitive).
async fn remote_names(app: &App) -> Result<Vec<String>, String> {
    let v = app
        .rc
        .call("config/listremotes", json!({}))
        .await
        .map_err(|e| e.0)?;
    let mut names: Vec<String> = v["remotes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    names.sort_by(|a, b| cmp_name(a, b));
    Ok(names)
}

async fn disks(app: &App) -> Result<Vec<String>, String> {
    let v = app
        .rc
        .call("core/disks", json!({}))
        .await
        .map_err(|e| e.0)?;
    let listed: Vec<String> = v["disks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_string)
        .collect();
    // core/disks also names the usual home folders (Desktop, Music, ...) when they do not
    // exist, as in a container. Keep only folders rclone can stat.
    let mut found = Vec::with_capacity(listed.len());
    for disk in listed {
        if disk == "/" || is_drive_root(&disk) || disk_exists(app, &disk).await {
            found.push(disk);
        }
    }
    Ok(found)
}

async fn disk_exists(app: &App, disk: &str) -> bool {
    let (parent, name) = match disk.trim_end_matches(['/', '\\']).rsplit_once(['/', '\\']) {
        Some((parent, name)) if !name.is_empty() => (parent, name),
        _ => return true,
    };
    let parent = if parent.is_empty() { "/" } else { parent };
    app.rc
        .call(
            "operations/stat",
            json!({ "fs": disk_fs(parent), "remote": name }),
        )
        .await
        .is_ok_and(|v| v["item"]["IsDir"].as_bool() == Some(true))
}

/// Only a configured remote ("name:") or a listed disk may be browsed or changed.
async fn checked(app: &App, fs: &str) -> Result<(), String> {
    if let Some(name) = fs.strip_suffix(':') {
        return if remote_names(app).await?.iter().any(|n| n == name) {
            Ok(())
        } else {
            Err("Remote not found".into())
        };
    }
    if valid_disk(disk_of(fs)) {
        Ok(())
    } else {
        Err("Disk not found".into())
    }
}

/// An absolute local folder without "." or ".." parts. Any folder the server user can read may be
/// opened, as the original allowed; the disks in the sidebar are only shortcuts to them.
fn valid_disk(disk: &str) -> bool {
    disk.starts_with('/') && !disk.split('/').any(|p| p == "." || p == "..")
}

/// "a//b/" -> "a/b". Refuses "." and ".." so a path never leaves its remote.
fn clean(path: &str) -> Result<String, String> {
    let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if parts.iter().any(|p| *p == "." || *p == "..") {
        return Err("Invalid path".into());
    }
    Ok(parts.join("/"))
}

/// A single new or renamed file or folder name.
fn name_ok(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty() || name == "." || name == ".." || name.contains('/') {
        return Err("Name cannot be empty or contain /".into());
    }
    Ok(name)
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

/// Checks shared by every action: a known remote or disk and a clean folder path.
async fn validate(app: &App, fs: &str, path: &str) -> Result<String, String> {
    checked(app, fs).await?;
    clean(path)
}

fn cmp_name(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

// ---------- sorting and filtering of the listing ----------

#[derive(Clone, Copy, PartialEq)]
enum Column {
    Name,
    Size,
    Modified,
}

#[derive(Clone, Copy)]
struct Sort {
    column: Column,
    desc: bool,
}

impl Sort {
    fn parse(sort: &str, order: &str) -> Self {
        let column = match sort {
            "size" => Column::Size,
            "modTime" => Column::Modified,
            _ => Column::Name,
        };
        Self {
            column,
            desc: order == "desc",
        }
    }

    fn key(column: Column) -> &'static str {
        match column {
            Column::Name => "name",
            Column::Size => "size",
            Column::Modified => "modTime",
        }
    }
}

/// One column header with the sort it switches to when pressed (`handleSort` in the original).
struct Head {
    label: &'static str,
    class: &'static str,
    aria: &'static str,
    icon: &'static str,
    icon_class: &'static str,
    href: String,
}

fn heads(sort: Sort, base: &str) -> Vec<Head> {
    [
        (Column::Name, "Name", "col-name"),
        (Column::Size, "Size", "col-size"),
        (Column::Modified, "Modified", "col-date"),
    ]
    .into_iter()
    .map(|(column, label, class)| {
        let active = sort.column == column;
        // Size and date are most useful largest or newest first; name starts A to Z.
        let next = if active {
            Sort {
                column,
                desc: !sort.desc,
            }
        } else {
            Sort {
                column,
                desc: column != Column::Name,
            }
        };
        let (aria, icon, icon_class) = match (active, sort.desc) {
            (false, _) => ("none", "arrow-up-down", "dim"),
            (true, false) => ("ascending", "arrow-up", ""),
            (true, true) => ("descending", "arrow-down", ""),
        };
        Head {
            label,
            class,
            aria,
            icon,
            icon_class,
            href: format!(
                "{base}/explore/list?sort={}&order={}",
                Sort::key(column),
                if next.desc { "desc" } else { "asc" }
            ),
        }
    })
    .collect()
}

struct Row {
    name: String,
    /// Full path inside the remote or disk.
    path: String,
    folder: bool,
    /// Link to open a folder; empty for files.
    href: String,
    size: String,
    size_num: f64,
    modified: String,
    mtime: i64,
    icon: &'static str,
    icon_class: &'static str,
    confirm: String,
    download_title: &'static str,
}

/// Folders first; ties fall back to name, as `sortListItems` does.
fn sort_rows(rows: &mut [Row], sort: Sort) {
    rows.sort_by(|a, b| {
        if a.folder != b.folder {
            return if a.folder {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        let order = match sort.column {
            Column::Size if !a.folder => a
                .size_num
                .partial_cmp(&b.size_num)
                .unwrap_or(Ordering::Equal),
            Column::Modified => a.mtime.cmp(&b.mtime),
            _ => Ordering::Equal,
        };
        let order = if order != Ordering::Equal && sort.desc {
            order.reverse()
        } else {
            order
        };
        if order != Ordering::Equal {
            return order;
        }
        let name = cmp_name(&a.name, &b.name);
        if sort.column == Column::Name && sort.desc {
            name.reverse()
        } else {
            name
        }
    });
}

fn parse_millis(rfc3339: &str) -> i64 {
    DateTime::parse_from_rfc3339(rfc3339)
        .map(|t| t.timestamp_millis())
        .unwrap_or(0)
}

/// The original shows the local date (`Dec 15, 2026`), here in the server's Jakarta time.
fn modified_label(rfc3339: &str) -> String {
    let wib = FixedOffset::east_opt(7 * 3600).expect("valid offset");
    DateTime::parse_from_rfc3339(rfc3339)
        .map(|t| t.with_timezone(&wib).format("%b %-d, %Y").to_string())
        .unwrap_or_else(|_| "\u{2014}".into())
}

/// Icon and tint of a file by its extension (`getFileTypeIcon` in the original).
fn file_icon(name: &str) -> (&'static str, &'static str) {
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "pdf" => ("file-text", "ico-rose"),
        "xlsx" | "xls" | "csv" | "ods" | "tsv" | "numbers" => ("file-spreadsheet", "ico-emerald"),
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "svg" | "bmp" | "ico" | "tiff" | "tif"
        | "avif" => ("file-image", "ico-sky"),
        "zip" | "tar" | "gz" | "bz2" | "rar" | "7z" | "xz" | "zst" | "tgz" => {
            ("archive", "ico-amber")
        }
        _ => ("file-text", "ico-muted"),
    }
}

// ---------- pages ----------

/// The sidebar disks and their icon and tint (`getDiskIcon` in the original).
fn disk_style(disk: &str) -> (&'static str, &'static str) {
    let last = disk
        .split(['/', '\\'])
        .rfind(|s: &&str| !s.is_empty())
        .unwrap_or("")
        .to_lowercase();
    match last.as_str() {
        "desktop" => return ("monitor", "c-sky"),
        "documents" => return ("file-text", "c-blue"),
        "downloads" => return ("download", "c-green"),
        "music" => return ("music", "c-pink"),
        "pictures" => return ("image", "c-purple"),
        "videos" | "movies" => return ("video", "c-red"),
        _ => {}
    }
    if disk == "/" || is_drive_root(disk) {
        return ("hard-drive", "c-zinc");
    }
    let lower = disk.to_lowercase();
    let external = ["/media/", "/volumes/", "/mnt/"]
        .iter()
        .any(|seg| lower.contains(seg) || lower.contains(&seg.replace('/', "\\")));
    if external {
        return ("usb", "c-orange");
    }
    ("house", "c-amber")
}

/// `C:`, `C:\` or `c:/`.
fn is_drive_root(disk: &str) -> bool {
    let b = disk.as_bytes();
    matches!(b.len(), 2 | 3)
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b.len() == 2 || b[2] == b'/' || b[2] == b'\\')
}

fn disk_label(disk: &str) -> String {
    disk.split(['/', '\\'])
        .rfind(|s: &&str| !s.is_empty())
        .unwrap_or(disk)
        .to_string()
}

struct DiskLink {
    path: String,
    label: String,
    href: String,
    active: bool,
    icon: &'static str,
    color: &'static str,
}

struct RemoteLink {
    name: String,
    href: String,
    active: bool,
}

struct Crumb {
    label: String,
    href: String,
    last: bool,
}

/// What the page is about: a disk, a remote, or nothing yet.
enum View {
    Local(String),
    Remote(String),
}

#[derive(Template)]
#[template(path = "explore.html")]
struct Page {
    shell: Shell,
    title: String,
    /// The remote or disk is missing: the original "Remote Not Found" view.
    missing: bool,
    remote: String,
    /// A folder is open: the toolbar, the table and storage show.
    browse: bool,
    fs: String,
    path: String,
    disks: Vec<DiskLink>,
    remotes: Vec<RemoteLink>,
    remotes_error: String,
    home: String,
    crumbs: Vec<Crumb>,
    q: String,
    sort_key: &'static str,
    order: &'static str,
    listing: String,
    usage_url: String,
}

#[derive(Deserialize)]
struct LocalQuery {
    #[serde(default)]
    disk: String,
    #[serde(default)]
    path: String,
}

#[derive(Deserialize)]
struct RemoteQuery {
    #[serde(default)]
    path: String,
}

async fn local_page(State(app): State<App>, Query(q): Query<LocalQuery>) -> Response {
    explorer(&app, View::Local(q.disk), &q.path).await
}

async fn remote_page(
    State(app): State<App>,
    Path(name): Path<String>,
    Query(q): Query<RemoteQuery>,
) -> Response {
    explorer(&app, View::Remote(name), &q.path).await
}

async fn explorer(app: &App, view: View, path: &str) -> Response {
    let shell = Shell::new(app, "explore").await;
    let base = app.cfg.base_path.clone();
    let remote_result = remote_names(app).await;
    let remotes_error = remote_result.as_ref().err().cloned().unwrap_or_default();
    let names = remote_result.unwrap_or_default();
    let disk_list = disks(app).await.unwrap_or_default();
    let mut status = StatusCode::OK;

    let (local, disk, remote, fs, browse, missing) = match view {
        View::Local(d) => {
            let known = valid_disk(&d);
            let fs = if known { disk_fs(&d) } else { String::new() };
            (true, d, String::new(), fs, known, false)
        }
        View::Remote(name) => {
            let missing = remotes_error.is_empty() && !names.contains(&name);
            if missing {
                status = StatusCode::NOT_FOUND;
            }
            let fs = format!("{name}:");
            (false, String::new(), name, fs, !missing, missing)
        }
    };

    let listing = if browse {
        listing(app, &fs, path, "", Sort::parse("", "")).await
    } else {
        Listing::empty(&base)
    };
    let shown_path = listing.path.clone();
    let crumbs = if browse && listing.error.is_empty() {
        let parts: Vec<&str> = shown_path.split('/').filter(|s| !s.is_empty()).collect();
        let mut walked = String::new();
        parts
            .iter()
            .enumerate()
            .map(|(i, part)| {
                walked = join(&walked, part);
                Crumb {
                    label: part.to_string(),
                    href: url(&base, &fs, &walked),
                    last: i + 1 == parts.len(),
                }
            })
            .collect()
    } else {
        Vec::new()
    };

    let disks = disk_list
        .iter()
        .map(|d| {
            let (icon, color) = disk_style(d);
            DiskLink {
                path: d.clone(),
                label: disk_label(d),
                href: local_url(&base, d, ""),
                active: local && &disk == d,
                icon,
                color,
            }
        })
        .collect();
    let remotes = names
        .iter()
        .map(|n| RemoteLink {
            name: n.clone(),
            href: remote_url(&base, n, ""),
            active: !local && &remote == n,
        })
        .collect();

    let title = if local {
        "Explorer | Strata".to_string()
    } else {
        format!("{remote} | Strata")
    };
    let usage_url = if browse {
        format!("{base}/explore/usage?fs={}", encode(&fs))
    } else {
        String::new()
    };
    let page = Page {
        shell,
        title,
        missing,
        remote,
        browse,
        fs: fs.clone(),
        path: shown_path,
        disks,
        remotes,
        remotes_error,
        home: url(&base, &fs, ""),
        crumbs,
        q: String::new(),
        sort_key: Sort::key(Column::Name),
        order: "asc",
        listing: listing.render().unwrap_or_default(),
        usage_url,
    };
    let mut res = render(page);
    *res.status_mut() = status;
    res
}

// ---------- listing ----------

#[derive(Template)]
#[template(path = "explore_list.html")]
struct Listing {
    base: String,
    path: String,
    q: String,
    heads: Vec<Head>,
    rows: Vec<Row>,
    error: String,
}

impl Listing {
    fn empty(base: &str) -> Self {
        Self {
            base: base.into(),
            path: String::new(),
            q: String::new(),
            heads: heads(Sort::parse("", ""), base),
            rows: Vec::new(),
            error: String::new(),
        }
    }
}

async fn listing(app: &App, fs: &str, path: &str, q: &str, sort: Sort) -> Listing {
    let base = app.cfg.base_path.clone();
    let mut out = Listing {
        base: base.clone(),
        path: String::new(),
        q: q.trim().to_string(),
        heads: heads(sort, &base),
        rows: Vec::new(),
        error: String::new(),
    };
    let path = match validate(app, fs, path).await {
        Ok(p) => p,
        Err(e) => {
            out.error = e;
            return out;
        }
    };
    out.path = path.clone();
    match app
        .rc
        .call(
            "operations/list",
            json!({"fs": fs, "remote": path, "opt": {"noMimeType": true}}),
        )
        .await
    {
        Ok(v) => {
            let mut rows: Vec<Row> = v["list"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|item| {
                    let name = item["Name"].as_str().unwrap_or_default().to_string();
                    let folder = item["IsDir"].as_bool().unwrap_or(false)
                        || item["IsBucket"].as_bool().unwrap_or(false);
                    let size = item["Size"].as_f64().unwrap_or(0.0);
                    let modified = item["ModTime"].as_str().unwrap_or_default();
                    let full = join(&path, &name);
                    let (icon, icon_class) = if folder {
                        ("folder", "ico-folder")
                    } else {
                        file_icon(&name)
                    };
                    let confirm = if folder {
                        format!("Are you sure you want to delete \"{name}\"? This will delete all contents.")
                    } else {
                        format!("Are you sure you want to delete \"{name}\"?")
                    };
                    Row {
                        href: if folder { url(&base, fs, &full) } else { String::new() },
                        path: full,
                        folder,
                        size: if folder {
                            "--".into()
                        } else {
                            format::bytes(size)
                        },
                        size_num: size,
                        modified: modified_label(modified),
                        mtime: parse_millis(modified),
                        icon,
                        icon_class,
                        confirm,
                        download_title: if folder { "Download (ZIP)" } else { "Download" },
                        name,
                    }
                })
                .collect();
            sort_rows(&mut rows, sort);
            let needle = out.q.to_lowercase();
            if !needle.is_empty() {
                rows.retain(|r| r.name.to_lowercase().contains(&needle));
            }
            out.rows = rows;
        }
        Err(e) => out.error = e.0,
    }
    out
}

#[derive(Deserialize)]
struct ViewQuery {
    fs: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    sort: String,
    #[serde(default)]
    order: String,
    #[serde(default)]
    q: String,
}

/// The table again, for sorting, searching and refresh.
async fn list_part(State(app): State<App>, Query(v): Query<ViewQuery>) -> Response {
    let sort = Sort::parse(&v.sort, &v.order);
    render(listing(&app, &v.fs, &v.path, &v.q, sort).await)
}

// ---------- storage card ----------

#[derive(Template)]
#[template(path = "explore_usage.html")]
struct Usage {
    show: bool,
    has_total: bool,
    used: String,
    total: String,
    percent: u32,
    bar: u32,
}

impl Usage {
    fn unavailable() -> Self {
        Self {
            show: false,
            has_total: false,
            used: String::new(),
            total: String::new(),
            percent: 0,
            bar: 0,
        }
    }

    /// `parseRemoteUsage`: used is required; without a total the bar sits at 50%.
    fn from_about(about: &Value) -> Self {
        let Some(used) = about["used"].as_f64() else {
            return Self::unavailable();
        };
        match about["total"].as_f64().filter(|t| *t > 0.0) {
            Some(total) => {
                let percent = ((used / total) * 100.0).round();
                Self {
                    show: true,
                    has_total: true,
                    used: format::bytes(used),
                    total: format::bytes(total),
                    percent: percent as u32,
                    bar: percent.clamp(0.0, 100.0) as u32,
                }
            }
            None => Self {
                show: true,
                has_total: false,
                used: format::bytes(used),
                total: String::new(),
                percent: 0,
                bar: 50,
            },
        }
    }
}

#[derive(Deserialize)]
struct FsQuery {
    fs: String,
}

/// Storage of a remote or disk, loaded after the page; gives up after 8 seconds as the original.
async fn usage_part(State(app): State<App>, Query(q): Query<FsQuery>) -> Response {
    let usage = match checked(&app, &q.fs).await {
        Err(_) => Usage::unavailable(),
        Ok(()) => {
            let supported = match q.fs.strip_suffix(':') {
                None => true,
                Some(name) => remote_type(&app, name)
                    .await
                    .is_some_and(|t| ABOUT_TYPES.contains(&t.as_str())),
            };
            if !supported {
                Usage::unavailable()
            } else {
                let call = app.rc.call("operations/about", json!({"fs": q.fs}));
                match tokio::time::timeout(Duration::from_secs(8), call).await {
                    Ok(Ok(about)) => Usage::from_about(&about),
                    _ => Usage::unavailable(),
                }
            }
        }
    };
    render(usage)
}

async fn remote_type(app: &App, name: &str) -> Option<String> {
    let dump = app.rc.call("config/dump", json!({})).await.ok()?;
    dump[name]["type"].as_str().map(str::to_string)
}

// ---------- transfer list ----------

/// One item in the transfer list. The browser keeps the list; the server only checks it.
#[derive(Serialize, Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Item {
    fs: String,
    path: String,
    name: String,
    is_dir: bool,
}

struct BasketItem {
    key: String,
    name: String,
    folder: bool,
}

struct BasketGroup {
    remote: String,
    dir: String,
    items: Vec<BasketItem>,
}

#[derive(Template)]
#[template(path = "explore_basket.html")]
struct Basket {
    base: String,
    fs: String,
    path: String,
    items_json: String,
    count: usize,
    groups: Vec<BasketGroup>,
}

#[derive(Deserialize)]
struct BasketForm {
    #[serde(default)]
    items: String,
    #[serde(default)]
    fs: String,
    #[serde(default)]
    path: String,
}

/// Renders the transfer card for the list the browser sends.
async fn basket_part(State(app): State<App>, Form(f): Form<BasketForm>) -> Response {
    let items: Vec<Item> = serde_json::from_str(&f.items).unwrap_or_default();
    let mut groups: Vec<BasketGroup> = Vec::new();
    for item in &items {
        let dir = item
            .path
            .rsplit_once('/')
            .map(|(d, _)| d)
            .unwrap_or("")
            .to_string();
        let entry = BasketItem {
            key: json!([item.fs, item.path]).to_string(),
            name: item.name.clone(),
            folder: item.is_dir,
        };
        match groups
            .iter_mut()
            .find(|g| g.remote == item.fs && g.dir == dir)
        {
            Some(group) => group.items.push(entry),
            None => groups.push(BasketGroup {
                remote: item.fs.trim_end_matches(['/', ':']).to_string(),
                dir,
                items: vec![entry],
            }),
        }
    }
    let base = app.cfg.base_path.clone();
    render(Basket {
        base,
        fs: f.fs,
        path: f.path,
        items_json: serde_json::to_string(&items).unwrap_or_else(|_| "[]".into()),
        count: items.len(),
        groups,
    })
}

// ---------- actions ----------

/// Form fields of every action. Also the view state (sort, search) that the table keeps.
#[derive(Deserialize)]
struct Act {
    fs: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    sort: String,
    #[serde(default)]
    order: String,
    #[serde(default)]
    q: String,
    #[serde(default)]
    name: String,
    /// "true" for a folder; a string because a flattened form can not read bools.
    #[serde(default)]
    folder: String,
    #[serde(default)]
    new_name: String,
    #[serde(default)]
    items: String,
    #[serde(default)]
    mode: String,
}

/// No change and no swap, for an action that asks for nothing.
fn quiet() -> Response {
    let mut res = StatusCode::NO_CONTENT.into_response();
    res.headers_mut()
        .insert("hx-reswap", HeaderValue::from_static("none"));
    res
}

/// The table again with a success toast, as every change answers.
async fn changed(app: &App, a: &Act, message: &str) -> Response {
    let mut res = render(listing(app, &a.fs, &a.path, &a.q, Sort::parse(&a.sort, &a.order)).await);
    notify(&mut res, true, message, &[]);
    res
}

async fn mkdir(State(app): State<App>, Form(a): Form<Act>) -> Response {
    let new = a.new_name.trim();
    if new.is_empty() {
        return quiet();
    }
    let path = match validate(&app, &a.fs, &a.path).await {
        Ok(p) => p,
        Err(e) => return fail(&e),
    };
    let new = match name_ok(new) {
        Ok(n) => n,
        Err(e) => return fail(&e),
    };
    match app
        .rc
        .call(
            "operations/mkdir",
            json!({"fs": a.fs, "remote": join(&path, new)}),
        )
        .await
    {
        Ok(_) => changed(&app, &a, "Folder created.").await,
        Err(e) => fail(&format!("Could not create folder: {}", e.0)),
    }
}

async fn rename(State(app): State<App>, Form(a): Form<Act>) -> Response {
    let new = a.new_name.trim();
    if new.is_empty() || new == a.name {
        return quiet();
    }
    let path = match validate(&app, &a.fs, &a.path).await {
        Ok(p) => p,
        Err(e) => return fail(&e),
    };
    let (new, old) = match (name_ok(new), name_ok(&a.name)) {
        (Ok(n), Ok(o)) => (n.to_string(), o.to_string()),
        (Err(e), _) | (_, Err(e)) => return fail(&e),
    };
    let (from, to) = (join(&path, &old), join(&path, &new));
    let result = if a.folder == "true" {
        app.rc
            .call(
                "sync/move",
                json!({
                    "srcFs": format!("{}{from}/", a.fs),
                    "dstFs": format!("{}{to}/", a.fs),
                    "deleteEmptySrcDirs": true,
                }),
            )
            .await
    } else {
        app.rc
            .call(
                "operations/movefile",
                json!({"srcFs": a.fs, "srcRemote": from, "dstFs": a.fs, "dstRemote": to}),
            )
            .await
    };
    match result {
        Ok(_) => changed(&app, &a, "Renamed successfully.").await,
        Err(e) => fail(&format!("Rename failed: {}", e.0)),
    }
}

async fn delete(State(app): State<App>, Form(a): Form<Act>) -> Response {
    let path = match validate(&app, &a.fs, &a.path).await {
        Ok(p) => p,
        Err(e) => return fail(&e),
    };
    let name = match name_ok(&a.name) {
        Ok(n) => n.to_string(),
        Err(e) => return fail(&e),
    };
    let target = join(&path, &name);
    let result = if a.folder == "true" {
        app.rc
            .call("operations/purge", json!({"fs": a.fs, "remote": target}))
            .await
    } else {
        app.rc
            .call(
                "operations/deletefile",
                json!({"fs": a.fs, "remote": target}),
            )
            .await
    };
    match result {
        Ok(_) => changed(&app, &a, "Deleted successfully.").await,
        Err(e) => fail(&format!("Delete failed: {}", e.0)),
    }
}

/// Waits for a copy or move job the way the original does: one second, then its status.
async fn wait_job(app: &App, started: &Value) -> Result<(), String> {
    let jobid = started.get("jobid").cloned().ok_or("No job ID returned")?;
    tokio::time::sleep(Duration::from_secs(1)).await;
    let status = app
        .rc
        .call("job/status", json!({"jobid": jobid}))
        .await
        .map_err(|_| "Could not verify job status".to_string())?;
    match status["error"].as_str() {
        Some(e) if !e.is_empty() => Err(e.to_string()),
        _ => Ok(()),
    }
}

/// Copies or moves one item into `dst_dir` of `dst_fs` (`transferItem` in the original).
async fn transfer_one(
    app: &App,
    item: &Item,
    dst_fs: &str,
    dst_dir: &str,
    mv: bool,
) -> Result<(), String> {
    checked(app, &item.fs).await?;
    let src = clean(&item.path)?;
    let name = name_ok(&item.name)?.to_string();
    let dst = join(dst_dir, &name);
    if item.is_dir {
        app.rc
            .call("operations/mkdir", json!({"fs": dst_fs, "remote": dst}))
            .await
            .map_err(|e| e.0)?;
        let call = if mv { "sync/move" } else { "sync/copy" };
        let started = app
            .rc
            .call(
                call,
                json!({
                    "srcFs": format!("{}{src}", item.fs),
                    "dstFs": format!("{dst_fs}{dst}"),
                    "createEmptySrcDirs": true,
                    "_async": true,
                }),
            )
            .await
            .map_err(|e| e.0)?;
        return wait_job(app, &started).await;
    }
    // The file stats only give the path inside srcFs; the parent folders keep both paths right.
    let parent = src.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let call = if mv {
        "operations/movefile"
    } else {
        "operations/copyfile"
    };
    let started = app
        .rc
        .call(
            call,
            json!({
                "srcFs": format!("{}{parent}", item.fs),
                "srcRemote": name,
                "dstFs": format!("{dst_fs}{dst_dir}"),
                "dstRemote": name,
                "_async": true,
            }),
        )
        .await
        .map_err(|e| e.0)?;
    wait_job(app, &started).await
}

/// Runs every item at once. Failed items stay in the list; the browser gets them back.
async fn transfer(State(app): State<App>, Form(a): Form<Act>) -> Response {
    let items: Vec<Item> = serde_json::from_str(&a.items).unwrap_or_default();
    if items.is_empty() {
        return quiet();
    }
    if let Err(e) = validate(&app, &a.fs, &a.path).await {
        return fail(&e);
    }
    let mv = a.mode == "move";
    let mut set = tokio::task::JoinSet::new();
    for (i, item) in items.iter().cloned().enumerate() {
        let (app, dst_fs, dst_dir) = (app.clone(), a.fs.clone(), a.path.clone());
        set.spawn(async move {
            let result = transfer_one(&app, &item, &dst_fs, &dst_dir, mv).await;
            (i, item, result)
        });
    }
    let mut results: Vec<Option<(Item, Result<(), String>)>> = vec![None; items.len()];
    while let Some(joined) = set.join_next().await {
        if let Ok((i, item, result)) = joined {
            results[i] = Some((item, result));
        }
    }

    let mut started = 0;
    let mut failed: Vec<Item> = Vec::new();
    let mut messages: Vec<String> = Vec::new();
    for (item, result) in results.into_iter().flatten() {
        match result {
            Ok(()) => started += 1,
            Err(message) => {
                messages.push(format!("{}: {message}", item.name));
                failed.push(item);
            }
        }
    }

    let mut events = Map::new();
    let failure =
        (!messages.is_empty()).then(|| format!("Transfer failed: {}", messages.join(", ")));
    if started > 0 {
        let message = if mv {
            "Move started successfully."
        } else {
            "Copy started successfully."
        };
        events.insert(
            "strataToast".into(),
            json!({"message": message, "variant": "success"}),
        );
    } else if let Some(message) = &failure {
        events.insert(
            "strataToast".into(),
            json!({"message": message, "variant": "error"}),
        );
    }
    // With some items started, the failure is shown next to the success message.
    let partial = if started > 0 {
        failure.unwrap_or_default()
    } else {
        String::new()
    };
    events.insert(
        "strataBasket".into(),
        json!({"items": failed, "error": partial}),
    );

    let mut res = StatusCode::NO_CONTENT.into_response();
    res.headers_mut()
        .insert("hx-reswap", HeaderValue::from_static("none"));
    if let Ok(v) = HeaderValue::from_str(&Value::Object(events).to_string()) {
        res.headers_mut().insert("hx-trigger", v);
    }
    res
}

// ---------- upload and download ----------

#[derive(Deserialize)]
struct Place {
    fs: String,
    #[serde(default)]
    path: String,
}

/// Streams the browser's multipart body to rclone untouched, so a large upload is never buffered.
/// One file per request: the browser sends the files one after the other.
async fn upload(State(app): State<App>, Query(p): Query<Place>, request: Request) -> Response {
    let path = match validate(&app, &p.fs, &p.path).await {
        Ok(path) => path,
        Err(e) => return (StatusCode::BAD_REQUEST, e).into_response(),
    };
    let content_type = request
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_string();
    if !content_type.starts_with("multipart/form-data") {
        return (
            StatusCode::BAD_REQUEST,
            "Upload must be multipart/form-data",
        )
            .into_response();
    }
    let stream = request.into_body().into_data_stream();
    match app
        .rc
        .upload(
            &p.fs,
            &path,
            &content_type,
            reqwest::Body::wrap_stream(stream),
        )
        .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(e) => (StatusCode::BAD_GATEWAY, e.0).into_response(),
    }
}

#[derive(Deserialize)]
struct Download {
    fs: String,
    path: String,
    #[serde(default)]
    folder: String,
}

static HTTP: LazyLock<reqwest::Client> = LazyLock::new(reqwest::Client::new);

async fn download(State(app): State<App>, Query(d): Query<Download>) -> Response {
    let path = match validate(&app, &d.fs, &d.path).await {
        Ok(p) if !p.is_empty() => p,
        Ok(_) => return (StatusCode::NOT_FOUND, "Nothing to download").into_response(),
        Err(e) => return (StatusCode::NOT_FOUND, e).into_response(),
    };
    let name = path.rsplit('/').next().unwrap_or("download").to_string();
    if d.folder == "true" {
        return match zip(&app, &d.fs, &path).await {
            Ok(body) => {
                let mut res = body.into_response();
                let headers = res.headers_mut();
                headers.insert(
                    header::CONTENT_TYPE,
                    HeaderValue::from_static("application/zip"),
                );
                if let Ok(v) = HeaderValue::from_str(&format!(
                    "attachment; filename*=UTF-8''{}",
                    encode(&format!("{name}.zip"))
                )) {
                    headers.insert(header::CONTENT_DISPOSITION, v);
                }
                res
            }
            Err(e) => (StatusCode::BAD_GATEWAY, e).into_response(),
        };
    }
    let upstream = match app.rc.download(&d.fs, &path).await {
        Ok(r) => r,
        Err(e) => return (StatusCode::BAD_GATEWAY, e.0).into_response(),
    };
    let mut res =
        Body::from_stream(upstream.bytes_stream().map_err(std::io::Error::other)).into_response();
    let headers = res.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/octet-stream"),
    );
    if let Ok(v) = HeaderValue::from_str(&format!("attachment; filename*=UTF-8''{}", encode(&name)))
    {
        headers.insert(header::CONTENT_DISPOSITION, v);
    }
    res
}

/// Stops the temporary `serve http` once the zip stream ends or the browser goes away.
struct ServeGuard {
    app: App,
    id: Value,
}

impl Drop for ServeGuard {
    fn drop(&mut self) {
        let (app, id) = (self.app.clone(), self.id.take());
        tokio::spawn(async move {
            let _ = app.rc.call("serve/stop", json!({"id": id})).await;
        });
    }
}

/// A folder as zip: a temporary `serve http` on the remote, asked for `?download=zip` as the
/// original does. The archive is streamed through, never held in memory (Drive folders can be
/// far larger than the container's memory limit); the serve stops when the stream is dropped.
async fn zip(app: &App, fs: &str, path: &str) -> Result<Body, String> {
    let served = app
        .rc
        .call(
            "serve/start",
            json!({"type": "http", "fs": fs, "addr": "127.0.0.1:0"}),
        )
        .await
        .map_err(|e| e.0)?;
    let guard = ServeGuard {
        app: app.clone(),
        id: served["id"].clone(),
    };
    let port = served["addr"]
        .as_str()
        .and_then(|a| a.rsplit_once(':'))
        .map(|(_, p)| p.to_string())
        .ok_or("Could not parse serve address")?;
    let segments: Vec<String> = path.split('/').map(encode).collect();
    let url = format!(
        "http://127.0.0.1:{port}/{}/?download=zip",
        segments.join("/")
    );
    let res = HTTP.get(url).send().await.map_err(|e| e.to_string())?;
    if !res.status().is_success() {
        return Err(format!("Download failed: {}", res.status()));
    }
    // The closure owns the guard, so the serve lives exactly as long as the stream.
    let stream = res.bytes_stream().map_err(move |e| {
        let _keep_serving = &guard;
        std::io::Error::other(e)
    });
    Ok(Body::from_stream(stream))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_stay_inside_the_remote() {
        assert_eq!(clean("/a//b/").unwrap(), "a/b");
        assert_eq!(clean("").unwrap(), "");
        assert!(clean("a/../b").is_err());
        assert!(clean("./a").is_err());
        assert!(name_ok("x/y").is_err());
        assert!(name_ok(" ").is_err());
        assert_eq!(name_ok(" Laporan 2026 ").unwrap(), "Laporan 2026");
        assert_eq!(join("", "a"), "a");
        assert_eq!(join("a", "b"), "a/b");
    }

    #[test]
    fn addresses_follow_the_original_routes() {
        assert_eq!(url("", "docs:", ""), "/remotes/docs");
        assert_eq!(url("", "docs:", "a/b"), "/remotes/docs?path=a/b");
        assert_eq!(url("", "/Users/me/", ""), "/local?disk=/Users/me");
        assert_eq!(url("", "/", "x"), "/local?disk=/&path=x");
        assert_eq!(disk_fs("/Users/me"), "/Users/me/");
        assert_eq!(disk_fs("/"), "/");
    }

    #[test]
    fn folders_sort_first_then_by_column() {
        let row = |name: &str, folder: bool, size: f64| Row {
            name: name.into(),
            path: name.into(),
            folder,
            href: String::new(),
            size: String::new(),
            size_num: size,
            modified: String::new(),
            mtime: 0,
            icon: "file",
            icon_class: "",
            confirm: String::new(),
            download_title: "",
        };
        let mut rows = vec![
            row("b.txt", false, 5.0),
            row("z", true, 0.0),
            row("a.txt", false, 9.0),
        ];
        sort_rows(&mut rows, Sort::parse("name", "asc"));
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["z", "a.txt", "b.txt"]);
        sort_rows(&mut rows, Sort::parse("size", "desc"));
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["z", "a.txt", "b.txt"]);
    }

    #[test]
    fn disk_icons_and_labels() {
        assert_eq!(disk_style("/Users/me/Downloads"), ("download", "c-green"));
        assert_eq!(disk_style("/Volumes/USB"), ("usb", "c-orange"));
        assert_eq!(disk_style("/"), ("hard-drive", "c-zinc"));
        assert_eq!(disk_style("C:\\"), ("hard-drive", "c-zinc"));
        assert_eq!(disk_style("/Users/me"), ("house", "c-amber"));
        assert_eq!(disk_label("/Users/me/Downloads"), "Downloads");
        assert_eq!(disk_label("/"), "/");
    }

    #[test]
    fn usage_bar_follows_the_original() {
        let full = Usage::from_about(&json!({"used": 1.0, "total": 4.0}));
        assert_eq!((full.percent, full.bar), (25, 25));
        let no_total = Usage::from_about(&json!({"used": 1.0}));
        assert_eq!(no_total.bar, 50);
        assert!(!no_total.has_total);
        assert!(!Usage::from_about(&json!({"total": 1.0})).show);
    }
}

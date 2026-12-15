//! Purpose: Dashboard page, ported from the original React UI (web/src/pages/Dashboard.tsx) with its Changelog card.
//! Caller: web::router.
//! Dependencies: web, rc, format, settings (usage_enabled), reqwest (changelog only).
//! Main functions: routes, page, live, changelog.
//! Side effects: Calls the rclone RC API (about per remote, cached 5 min). Fetches rclone's changelog from GitHub (cached 1 h).

use crate::{
    format, settings,
    web::{App, Shell, render},
};
use askama::Template;
use axum::{Router, extract::State, response::Response, routing::get};
use futures_util::{StreamExt, stream};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/", get(page))
        .route("/dashboard/live", get(live))
        .route("/dashboard/changelog", get(changelog))
}

// ---------- view models ----------

/// One line in a "Needs attention" list.
struct Item {
    title: String,
    description: String,
    /// Shown above the description when set (job start or finish time).
    meta: String,
}

struct Attention {
    heading: String,
    items: Vec<Item>,
}

/// A metric card: the count, an optional warning, or an error.
struct Metric {
    title: &'static str,
    /// Inline SVG of the card icon.
    icon: &'static str,
    value: String,
    error: bool,
    attention: Option<Attention>,
}

struct StatTile {
    label: &'static str,
    value: String,
}

struct Stats {
    tiles: Vec<StatTile>,
    last_error: String,
    last_error_location: String,
}

struct About {
    version: String,
    os: String,
    arch: String,
}

#[derive(Template)]
#[template(path = "dashboard_live.html")]
pub struct Live {
    base: String,
    alert_svg: &'static str,
    check_svg: &'static str,
    external_svg: &'static str,
    discord_svg: &'static str,
    cards: Vec<Metric>,
    stats: Option<Stats>,
    about: Option<About>,
    links: &'static [Link],
}

struct Link {
    label: &'static str,
    href: &'static str,
    discord: bool,
}

const LINKS: &[Link] = &[
    Link {
        label: "Docs",
        href: "https://rclone.org/docs/",
        discord: false,
    },
    Link {
        label: "Forum",
        href: "https://forum.rclone.org/",
        discord: false,
    },
    Link {
        label: "Discord",
        href: "https://discord.gg/rclone",
        discord: true,
    },
    Link {
        label: "Business",
        href: "https://rclone.com/",
        discord: false,
    },
];

#[derive(Template)]
#[template(path = "dashboard.html")]
struct Page {
    shell: Shell,
    live: String,
    refresh_svg: &'static str,
}

async fn page(State(app): State<App>) -> Response {
    let shell = Shell::new(&app, "dashboard").await;
    let live = build_live(&app, &shell.base).await;
    let live = match Template::render(&live) {
        Ok(html) => html,
        Err(error) => {
            tracing::error!(%error, "dashboard rendering failed");
            return render(Page {
                shell,
                live: String::new(),
                refresh_svg: icon("refresh"),
            });
        }
    };
    render(Page {
        shell,
        live,
        refresh_svg: icon("refresh"),
    })
}

/// The live part of the dashboard, polled every 3 s like the original `refetchInterval`.
async fn live(State(app): State<App>) -> Response {
    let base = app.cfg.base_path.clone();
    render(build_live(&app, &base).await)
}

// ---------- data ----------

async fn build_live(app: &App, base: &str) -> Live {
    let remotes = remotes_with_usage(app).await;
    let mounts = app
        .rc
        .call("mount/listmounts", json!({}))
        .await
        .map(|v| v["mountPoints"].as_array().map_or(0, Vec::len));
    let serves = app
        .rc
        .call("serve/list", json!({}))
        .await
        .map(|v| serve_list(&v));
    let stats = app.rc.call("core/stats", json!({})).await;
    let transferred = app.rc.call("core/transferred", json!({})).await;
    let about = app.rc.call("core/version", json!({})).await;

    let jobs = match (&stats, &transferred) {
        (Ok(stats), Ok(transferred)) => Some(JobSnapshot::new(stats, transferred)),
        _ => None,
    };

    let remote_card = match &remotes {
        Ok(list) => {
            let errors: Vec<Item> = list
                .iter()
                .filter(|r| !r.reachable)
                .map(|r| Item {
                    title: r.name.clone(),
                    description: "Not reachable".into(),
                    meta: String::new(),
                })
                .collect();
            let mut near: Vec<(f64, Item)> = list
                .iter()
                .filter(|r| {
                    let threshold = if r.kind == "local" { 99.0 } else { 85.0 };
                    r.bar_percent >= threshold
                })
                .map(|r| {
                    (
                        r.bar_percent,
                        Item {
                            title: r.name.clone(),
                            description: format!("{}% used", r.percent),
                            meta: String::new(),
                        },
                    )
                })
                .collect();
            near.sort_by(|a, b| b.0.total_cmp(&a.0));
            let attention = if !errors.is_empty() {
                Some(Attention {
                    heading: "Some remotes are not reachable".into(),
                    items: errors,
                })
            } else if !near.is_empty() {
                Some(Attention {
                    heading: "Some remotes are nearing full usage".into(),
                    items: near.into_iter().map(|(_, i)| i).collect(),
                })
            } else {
                None
            };
            Metric {
                title: "Remotes",
                icon: icon("cloud"),
                value: list.len().to_string(),
                error: false,
                attention,
            }
        }
        Err(_) => metric_error("Remotes", "cloud"),
    };

    let mounts_card = Metric {
        title: "Mounts",
        icon: icon("hard-drive"),
        value: mounts.as_ref().map_or("--".into(), |n| n.to_string()),
        error: mounts.is_err(),
        attention: None,
    };

    let serves_card = match &serves {
        Ok(list) => {
            let open: Vec<Item> = list
                .iter()
                .filter(|s| s.auth == "none")
                .map(|s| Item {
                    title: format!("{} · {}", s.protocol.to_uppercase(), s.remote_name),
                    description: s.addr.clone(),
                    meta: String::new(),
                })
                .collect();
            Metric {
                title: "Serves",
                icon: icon("globe"),
                value: list.len().to_string(),
                error: false,
                attention: (!open.is_empty()).then(|| Attention {
                    heading: "Serves without authentication".into(),
                    items: open,
                }),
            }
        }
        Err(_) => metric_error("Serves", "globe"),
    };

    let operations_card = match &jobs {
        Some(jobs) => {
            let failed = jobs.failed_attention();
            Metric {
                title: "Operations",
                icon: icon("activity"),
                value: jobs.running.len().to_string(),
                error: false,
                attention: (!failed.is_empty()).then(|| Attention {
                    heading: "Recent failed jobs".into(),
                    items: failed,
                }),
            }
        }
        None => metric_error("Operations", "activity"),
    };

    let stats_view = stats.as_ref().ok().map(|s| {
        let num = |k: &str| s[k].as_f64().unwrap_or(0.0);
        let last_error = s["lastError"].as_str().unwrap_or("").trim().to_string();
        let location = jobs
            .as_ref()
            .and_then(|j| j.location_for(&last_error))
            .unwrap_or_default();
        Stats {
            tiles: vec![
                StatTile {
                    label: "Bytes Transferred",
                    value: format::bytes(num("bytes")),
                },
                StatTile {
                    label: "Average Speed",
                    value: format!("{}PS", format::bytes(num("speed"))),
                },
                StatTile {
                    label: "Checks",
                    value: format!("{}", num("checks")),
                },
                StatTile {
                    label: "Deletes",
                    value: format!("{}", num("deletes")),
                },
                StatTile {
                    label: "Running Since",
                    value: format::duration(num("elapsedTime")),
                },
                StatTile {
                    label: "Errors",
                    value: format!("{}", num("errors")),
                },
                StatTile {
                    label: "Transfers",
                    value: format!("{}", num("transfers")),
                },
            ],
            last_error: if last_error.is_empty() {
                "--".into()
            } else {
                last_error
            },
            last_error_location: location,
        }
    });

    let about_view = about.as_ref().ok().map(|v| {
        let text = |k: &str| {
            v[k].as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or("--")
                .to_string()
        };
        About {
            version: text("version"),
            os: text("os"),
            arch: text("arch"),
        }
    });

    Live {
        base: base.to_string(),
        alert_svg: icon("alert"),
        check_svg: icon("check"),
        external_svg: icon("external"),
        discord_svg: icon("discord"),
        cards: vec![remote_card, mounts_card, serves_card, operations_card],
        stats: stats_view,
        about: about_view,
        links: LINKS,
    }
}

fn metric_error(title: &'static str, name: &'static str) -> Metric {
    Metric {
        title,
        icon: icon(name),
        value: "--".into(),
        error: true,
        attention: None,
    }
}

struct ServeRow {
    addr: String,
    protocol: String,
    remote_name: String,
    auth: &'static str,
}

fn serve_list(v: &Value) -> Vec<ServeRow> {
    v["list"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|serve| {
            let params = &serve["params"];
            let fs = params["fs"].as_str().unwrap_or("");
            ServeRow {
                addr: serve["addr"].as_str().unwrap_or("").to_string(),
                protocol: params["type"].as_str().unwrap_or("unknown").to_string(),
                remote_name: if fs.is_empty() {
                    "Unknown".into()
                } else {
                    remote_name(fs).to_string()
                },
                auth: serve_auth(params),
            }
        })
        .collect()
}

fn remote_name(fs: &str) -> &str {
    match fs.find(':') {
        Some(i) if i > 0 => &fs[..i],
        _ => fs,
    }
}

/// Same rules as `getServeAuthLabel`: `opt` values count as params.
fn serve_auth(params: &Value) -> &'static str {
    let mut merged = serde_json::Map::new();
    if let Some(obj) = params.as_object() {
        merged.extend(obj.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    if let Some(obj) = params["opt"].as_object() {
        merged.extend(obj.iter().map(|(k, v)| (k.clone(), v.clone())));
    }
    let any = |keys: &[&str]| keys.iter().any(|k| truthy(merged.get(*k)));
    if any(&["no_auth"]) {
        "none"
    } else if any(&[
        "key",
        "key_file",
        "key_file_pass",
        "key_pem",
        "authorized_keys",
        "authorized_keys_file",
    ]) {
        "key"
    } else if any(&["user", "username", "pass", "password", "htpasswd"]) {
        "basic"
    } else if any(&["auth_proxy"]) {
        "proxy"
    } else {
        "none"
    }
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::String(s)) => !s.trim().is_empty(),
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(_)) => true,
    }
}

/// Jobs as the dashboard reads them: running job ids, and failed transfers grouped by job.
struct JobSnapshot {
    running: Vec<u64>,
    failed: Vec<FailedJob>,
}

struct FailedJob {
    id: u64,
    error: String,
    location: String,
    finished: String,
}

impl JobSnapshot {
    fn new(stats: &Value, transferred: &Value) -> Self {
        let job_id = |item: &Value| {
            item["group"]
                .as_str()
                .and_then(|g| g.strip_prefix("job/"))
                .and_then(|n| n.parse::<u64>().ok())
        };
        let mut running: Vec<u64> = stats["transferring"]
            .as_array()
            .into_iter()
            .chain(stats["checking"].as_array())
            .flatten()
            .filter_map(job_id)
            .collect();
        running.sort_unstable();
        running.dedup();

        let mut failed: Vec<FailedJob> = transferred["transferred"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| {
                let error = item["error"].as_str()?.trim();
                if error.is_empty() {
                    return None;
                }
                Some(FailedJob {
                    id: job_id(item)?,
                    error: error.to_string(),
                    location: location(item),
                    finished: item["completed_at"].as_str().unwrap_or("").to_string(),
                })
            })
            .collect();
        // Newest first, one row per job.
        failed.sort_by(|a, b| b.finished.cmp(&a.finished));
        Self { running, failed }
    }

    fn failed_attention(&self) -> Vec<Item> {
        let mut seen = Vec::new();
        self.failed
            .iter()
            .filter(|job| {
                if seen.contains(&job.id) {
                    false
                } else {
                    seen.push(job.id);
                    true
                }
            })
            .map(|job| Item {
                title: format!("Job {}", job.id),
                description: if job.error.is_empty() {
                    "Job failed".into()
                } else {
                    job.error.clone()
                },
                meta: job.finished.clone(),
            })
            .collect()
    }

    /// Where the failure in `Last Error` happened: the failed transfer whose message matches it.
    fn location_for(&self, last_error: &str) -> Option<String> {
        if last_error.is_empty() {
            return None;
        }
        let matched = self
            .failed
            .iter()
            .find(|job| matches_error(&job.error, last_error));
        let job = matched.or_else(|| (self.failed.len() == 1).then(|| &self.failed[0]))?;
        Some(job.location.clone()).filter(|l| !l.is_empty())
    }
}

fn matches_error(job_error: &str, last_error: &str) -> bool {
    let job_error = job_error.trim();
    if job_error.is_empty() {
        return false;
    }
    if job_error == last_error {
        return true;
    }
    job_error.lines().any(|line| {
        let line = line.trim();
        line == last_error
            || line.ends_with(&format!(": {last_error}"))
            || line.contains(last_error)
            || last_error.contains(line)
    })
}

/// `source -> destination` of a transfer, as the dashboard's Last Error shows it.
fn location(item: &Value) -> String {
    let src = join_path(item["srcFs"].as_str(), item["name"].as_str());
    let dst = join_path(item["dstFs"].as_str(), item["name"].as_str());
    match (src.is_empty(), dst.is_empty()) {
        (false, false) => format!("{src} -> {dst}"),
        (false, true) => src,
        (true, false) => dst,
        _ => String::new(),
    }
}

fn join_path(fs: Option<&str>, remote: Option<&str>) -> String {
    let fs = fs.unwrap_or("").trim();
    let remote = remote.unwrap_or("").trim();
    if fs.is_empty() {
        return remote.to_string();
    }
    if remote.is_empty() {
        return fs.to_string();
    }
    if fs.ends_with(['/', '\\', ':']) || remote.starts_with(['/', '\\']) {
        format!("{fs}{remote}")
    } else {
        format!("{fs}/{remote}")
    }
}

/// One remote in the Remotes card, with its usage when it was checked.
struct RemoteRow {
    name: String,
    kind: String,
    reachable: bool,
    bar_percent: f64,
    percent: u32,
}

/// Remotes and their usage. Usage is only asked for when the user allows it (cookie `strata-usage`),
/// and results are cached for 5 minutes like the original `staleTime`.
async fn remotes_with_usage(app: &App) -> Result<Vec<RemoteRow>, ()> {
    let list = app
        .rc
        .call("config/listremotes", json!({}))
        .await
        .map_err(|_| ())?;
    let dump = app
        .rc
        .call("config/dump", json!({}))
        .await
        .map_err(|_| ())?;
    let mut names: Vec<String> = list["remotes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str().map(str::to_string))
        .collect();
    names.sort_by_key(|n| n.to_lowercase());

    let check = settings::usage_enabled().await;
    let rows = stream::iter(names)
        .map(|name| {
            let kind = dump[&name]["type"]
                .as_str()
                .unwrap_or("unknown")
                .to_string();
            async move {
                let usage = if check && supports_about(&kind) {
                    Some(usage_of(app, &format!("{name}:")).await)
                } else {
                    None
                };
                let (reachable, bar_percent, percent) = match &usage {
                    Some(Usage::Ok { bar, percent }) => (true, *bar, *percent),
                    Some(Usage::Failed) => (false, 0.0, 0),
                    _ => (true, 0.0, 0),
                };
                RemoteRow {
                    name,
                    kind,
                    reachable,
                    bar_percent,
                    percent,
                }
            }
        })
        .buffered(15)
        .collect::<Vec<_>>()
        .await;
    Ok(rows)
}

#[derive(Clone)]
enum Usage {
    Ok { bar: f64, percent: u32 },
    Failed,
    Unsupported,
}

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

fn supports_about(kind: &str) -> bool {
    SUPPORTS_ABOUT.contains(&kind)
}

type UsageCache = Mutex<HashMap<String, (Instant, Usage)>>;

static USAGE: LazyLock<UsageCache> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// `operations/about` for one remote, with the original's 8 s limit and 5 min cache.
async fn usage_of(app: &App, fs: &str) -> Usage {
    const TTL: Duration = Duration::from_secs(5 * 60);
    if let Ok(cache) = USAGE.lock()
        && let Some((at, usage)) = cache.get(fs)
        && at.elapsed() < TTL
    {
        return usage.clone();
    }
    let call = app.rc.call("operations/about", json!({"fs": fs}));
    let usage = match tokio::time::timeout(Duration::from_secs(8), call).await {
        Ok(Ok(about)) => parse_usage(&about),
        Ok(Err(e)) if is_auth_error(&e.0) => Usage::Failed,
        Ok(Err(_)) => Usage::Failed,
        Err(_) => Usage::Failed,
    };
    if let Ok(mut cache) = USAGE.lock() {
        cache.insert(fs.to_string(), (Instant::now(), usage.clone()));
    }
    usage
}

fn parse_usage(about: &Value) -> Usage {
    let Some(used) = about["used"].as_f64() else {
        return Usage::Unsupported;
    };
    match about["total"].as_f64().filter(|t| *t > 0.0) {
        Some(total) => {
            let percent = ((used / total) * 100.0).round();
            Usage::Ok {
                bar: percent.min(100.0),
                percent: percent.max(0.0) as u32,
            }
        }
        None => Usage::Unsupported,
    }
}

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

// ---------- changelog ----------

const CHANGELOG_SOURCE: &str =
    "https://raw.githubusercontent.com/rclone/rclone/refs/heads/master/docs/content/changelog.md";
const CHANGELOG_URL: &str = "https://rclone.org/changelog/";

/// The raw upstream changelog, kept for an hour. A failed fetch is not cached, so it is tried again.
static CHANGELOG: LazyLock<Mutex<Option<(Instant, String)>>> = LazyLock::new(|| Mutex::new(None));

async fn fetch_changelog() -> Option<String> {
    const TTL: Duration = Duration::from_secs(60 * 60);
    if let Ok(cache) = CHANGELOG.lock()
        && let Some((at, text)) = cache.as_ref()
        && at.elapsed() < TTL
    {
        return Some(text.clone());
    }
    static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
        reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap_or_default()
    });
    let text = CLIENT
        .get(CHANGELOG_SOURCE)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .text()
        .await
        .ok()?;
    if let Ok(mut cache) = CHANGELOG.lock() {
        *cache = Some((Instant::now(), text.clone()));
    }
    Some(text)
}

/// The changelog card. Offline, or the version is not in the upstream file, the card says so.
#[derive(Template)]
#[template(path = "dashboard_changelog.html")]
struct ChangelogCard {
    /// Rendered release notes, already escaped; empty when there is nothing to show.
    body: String,
    version: String,
    state: &'static str,
    view_full: &'static str,
}

async fn changelog(State(app): State<App>) -> Response {
    let version = app
        .rc
        .call("core/version", json!({}))
        .await
        .ok()
        .and_then(|v| v["version"].as_str().map(str::to_string))
        .unwrap_or_default();
    let (state, body) = if version.is_empty() {
        ("unavailable", String::new())
    } else {
        match fetch_changelog().await {
            None => ("load_error", String::new()),
            Some(markdown) => match extract_section(&markdown, &version) {
                Some(section) => ("ok", render_section(&section)),
                None => ("no_match", String::new()),
            },
        }
    };
    render(ChangelogCard {
        body,
        version,
        state,
        view_full: CHANGELOG_URL,
    })
}

/// The `## <version>` section, up to the next `## v...` heading (same rule as `extractChangelogSection`).
fn extract_section(markdown: &str, version: &str) -> Option<String> {
    let version = version.trim();
    if version.is_empty() {
        return None;
    }
    let start = markdown.find(&format!("## {version}")).filter(|&i| {
        // The version must end at a word boundary, so 1.7 does not match 1.70.
        markdown[i + 3 + version.len()..]
            .chars()
            .next()
            .is_none_or(|c| !c.is_alphanumeric() && c != '.')
            && (i == 0 || markdown[..i].ends_with('\n'))
    })?;
    let line_end = markdown[start..]
        .find('\n')
        .map_or(markdown.len(), |i| start + i);
    let rest = &markdown[line_end..];
    let end = rest.find("\n## v").map_or(markdown.len(), |i| line_end + i);
    Some(markdown[start..end].trim().to_string())
}

/// Markdown to HTML with the same blocks as the React card: headings, paragraphs and nested lists,
/// with inline code and links. Every piece of text is escaped.
fn render_section(section: &str) -> String {
    let lines: Vec<&str> = section.lines().collect();
    let mut out = String::new();
    let mut i = 0;
    let mut paragraph: Vec<String> = Vec::new();
    let flush = |out: &mut String, paragraph: &mut Vec<String>| {
        if !paragraph.is_empty() {
            out.push_str(&format!(
                "<p class=\"cl-text\">{}</p>",
                inline(&paragraph.join(" "))
            ));
            paragraph.clear();
        }
    };
    while i < lines.len() {
        let trimmed = lines[i].trim();
        if trimmed.is_empty() {
            flush(&mut out, &mut paragraph);
            i += 1;
        } else if let Some(heading) = trimmed.strip_prefix("## ") {
            flush(&mut out, &mut paragraph);
            let mut parts = heading.trim().splitn(2, " - ");
            let version = parts.next().unwrap_or("");
            out.push_str(&format!(
                "<div class=\"cl-head\"><h3>{}</h3>",
                esc(version.trim())
            ));
            if let Some(date) = parts.next() {
                out.push_str(&format!("<p>{}</p>", esc(date.trim())));
            }
            out.push_str("</div>");
            i += 1;
        } else if is_list_item(lines[i]) {
            flush(&mut out, &mut paragraph);
            let (html, next) = render_list(&lines, i, indent(lines[i]));
            out.push_str(&format!("<div class=\"cl-text\">{html}</div>"));
            i = next;
        } else {
            paragraph.push(trimmed.to_string());
            i += 1;
        }
    }
    flush(&mut out, &mut paragraph);
    out
}

fn is_list_item(line: &str) -> bool {
    let t = line.trim_start();
    t.starts_with("- ") || t.starts_with("* ")
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// A nested `<ul>` starting at `start` with the given indent. Returns the HTML and the next line.
fn render_list(lines: &[&str], start: usize, base: usize) -> (String, usize) {
    let mut html = String::from("<ul class=\"cl-list\">");
    let mut i = start;
    while i < lines.len() {
        let line = lines[i];
        if line.trim().is_empty() {
            i += 1;
            continue;
        }
        if !is_list_item(line) || indent(line) < base {
            break;
        }
        let here = indent(line);
        if here > base {
            // A deeper list belongs to the item before it.
            let (nested, next) = render_list(lines, i, here);
            html.push_str(&nested);
            i = next;
            continue;
        }
        let text = line.trim_start()[2..].trim();
        html.push_str(&format!(
            "<li><span class=\"cl-dot\"></span><span>{}</span>",
            inline(text)
        ));
        i += 1;
        // Children are rendered inside the `li` so they sit under their item.
        if i < lines.len() && is_list_item(lines[i]) && indent(lines[i]) > base {
            let (nested, next) = render_list(lines, i, indent(lines[i]));
            html.push_str(&nested);
            i = next;
        }
        html.push_str("</li>");
    }
    html.push_str("</ul>");
    (html, i)
}

/// `code` and `[text](href)`, the two inline forms the card renders.
fn inline(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while !rest.is_empty() {
        let code = rest.find('`');
        let link = rest.find('[');
        match (code, link) {
            (Some(c), l) if l.is_none_or(|l| c < l) => {
                out.push_str(&esc(&rest[..c]));
                let after = &rest[c + 1..];
                match after.find('`') {
                    Some(end) => {
                        out.push_str(&format!(
                            "<code class=\"cl-code\">{}</code>",
                            esc(&after[..end])
                        ));
                        rest = &after[end + 1..];
                    }
                    None => {
                        out.push_str(&esc(&rest[c..]));
                        rest = "";
                    }
                }
            }
            (_, Some(l)) => {
                out.push_str(&esc(&rest[..l]));
                let after = &rest[l..];
                if let Some(parsed) = parse_link(after) {
                    out.push_str(&format!(
                        "<a href=\"{}\" target=\"_blank\" rel=\"noreferrer\" class=\"cl-link\">{}</a>",
                        esc(&parsed.href),
                        esc(parsed.text)
                    ));
                    rest = &after[parsed.len..];
                } else {
                    out.push('[');
                    rest = &after[1..];
                }
            }
            _ => {
                out.push_str(&esc(rest));
                rest = "";
            }
        }
    }
    out
}

struct ParsedLink<'a> {
    text: &'a str,
    href: String,
    len: usize,
}

fn parse_link(s: &str) -> Option<ParsedLink<'_>> {
    let close = s.find(']')?;
    let text = &s[1..close];
    let after = s[close + 1..].strip_prefix('(')?;
    let end = after.find(')')?;
    let raw = &after[..end];
    let href = if let Some(path) = raw.strip_prefix('/') {
        format!("https://rclone.org/{path}")
    } else {
        raw.to_string()
    };
    // Only web links: a changelog must not smuggle in `javascript:` or other schemes.
    if !(href.starts_with("https://") || href.starts_with("http://")) {
        return None;
    }
    Some(ParsedLink {
        text,
        href,
        len: close + 1 + 1 + end + 1,
    })
}

fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// Inline SVG for the dashboard icons (lucide paths). Only static markup comes from here.
pub fn icon(name: &str) -> &'static str {
    match name {
        "cloud" => r#"<path d="M17.5 19H9a7 7 0 1 1 6.71-9h1.79a4.5 4.5 0 1 1 0 9Z"/>"#,
        "hard-drive" => {
            r#"<line x1="22" x2="2" y1="12" y2="12"/><path d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"/><line x1="6" x2="6.01" y1="16" y2="16"/><line x1="10" x2="10.01" y1="16" y2="16"/>"#
        }
        "globe" => {
            r#"<circle cx="12" cy="12" r="10"/><path d="M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20"/><path d="M2 12h20"/>"#
        }
        "activity" => {
            r#"<path d="M22 12h-2.48a2 2 0 0 0-1.93 1.46l-2.35 8.36a.25.25 0 0 1-.48 0L9.24 2.18a.25.25 0 0 0-.48 0l-2.35 8.36A2 2 0 0 1 4.49 12H2"/>"#
        }
        "alert" => {
            r#"<path d="m21.73 18-8-14a2 2 0 0 0-3.48 0l-8 14A2 2 0 0 0 4 21h16a2 2 0 0 0 1.73-3"/><path d="M12 9v4"/><path d="M12 17h.01"/>"#
        }
        "check" => r#"<circle cx="12" cy="12" r="10"/><path d="m9 12 2 2 4-4"/>"#,
        "external" => {
            r#"<path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/>"#
        }
        "refresh" => {
            r#"<path d="M21 12a9 9 0 1 1-9-9c2.52 0 4.93 1 6.74 2.74L21 8"/><path d="M21 3v5h-5"/>"#
        }
        "info" => r#"<circle cx="12" cy="12" r="10"/><path d="M12 16v-4"/><path d="M12 8h.01"/>"#,
        "discord" => {
            r#"<path d="M20.317 4.3698a19.7913 19.7913 0 0 0-4.8851-1.5152.0741.0741 0 0 0-.0785.0371c-.211.3753-.4447.8648-.6083 1.2495-1.8447-.2762-3.68-.2762-5.4868 0-.1636-.3933-.4058-.8742-.6177-1.2495a.077.077 0 0 0-.0785-.037 19.7363 19.7363 0 0 0-4.8852 1.515.0699.0699 0 0 0-.0321.0277C.5334 9.0458-.319 13.5799.0992 18.0578a.0824.0824 0 0 0 .0312.0561c2.0528 1.5076 4.0413 2.4228 5.9929 3.0294a.0777.0777 0 0 0 .0842-.0276c.4616-.6304.8731-1.2952 1.226-1.9942a.076.076 0 0 0-.0416-.1057c-.6528-.2476-1.2743-.5495-1.8722-.8923a.077.077 0 0 1-.0076-.1277c.1258-.0943.2517-.1923.3718-.2914a.0743.0743 0 0 1 .0776-.0105c3.9278 1.7933 8.18 1.7933 12.0614 0a.0739.0739 0 0 1 .0785.0095c.1202.099.246.198.3728.2924a.077.077 0 0 1-.0066.1276 12.2986 12.2986 0 0 1-1.873.8914.0766.0766 0 0 0-.0407.1067c.3604.698.7719 1.3628 1.225 1.9932a.076.076 0 0 0 .0842.0286c1.961-.6067 3.9495-1.5219 6.0023-3.0294a.077.077 0 0 0 .0313-.0552c.5004-5.177-.8382-9.6739-3.5485-13.6604a.061.061 0 0 0-.0312-.0286zM8.02 15.3312c-1.1825 0-2.1569-1.0857-2.1569-2.419 0-1.3332.9555-2.4189 2.157-2.4189 1.2108 0 2.1757 1.0952 2.1568 2.419 0 1.3332-.9555 2.4189-2.1569 2.4189zm7.9748 0c-1.1825 0-2.1569-1.0857-2.1569-2.419 0-1.3332.9554-2.4189 2.1569-2.4189 1.2108 0 2.1757 1.0952 2.1568 2.419 0 1.3332-.946 2.4189-2.1568 2.4189Z"/>"#
        }
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn section_stops_at_next_release() {
        let md =
            "# Changelog\n\n## v1.70.0 - 2026-01-01\n\n* New\n\n## v1.69.0 - 2025-12-01\n\n* Old\n";
        let section = extract_section(md, "v1.70.0").unwrap();
        assert!(section.contains("New"));
        assert!(!section.contains("Old"));
        assert!(extract_section(md, "v1.7").is_none());
    }

    #[test]
    fn list_and_links_render_safely() {
        let html = render_section(
            "## v1.0 - 2026-01-01\n\n* Fix `x` [docs](/docs/) <b>\n    * child\n* [bad](javascript:alert(1))\n",
        );
        assert!(html.contains("<code class=\"cl-code\">x</code>"));
        assert!(html.contains("https://rclone.org/docs/"));
        assert!(html.contains("&lt;b&gt;"));
        assert!(!html.contains("href=\"javascript"));
        assert!(html.contains("child"));
    }

    #[test]
    fn serve_auth_rules() {
        assert_eq!(serve_auth(&json!({"opt": {"no_auth": true}})), "none");
        assert_eq!(serve_auth(&json!({"user": "a"})), "basic");
        assert_eq!(serve_auth(&json!({"key_pem": "k"})), "key");
        assert_eq!(serve_auth(&json!({})), "none");
    }
}

//! Purpose: Transfers page, ported from web/src/pages/Transfers.tsx and rclone/jobs.ts: every running,
//! checking and recent rclone job as one table row per file, refreshed every 1.5 s.
//! Caller: web::router.
//! Dependencies: rc (core/stats, core/transferred, job/status, job/stop, config/listremotes), format, web.
//! Main functions: routes, snapshot, job_rows, path_label, progress.
//! Side effects: Stopping a job cancels its transfers.

use crate::format;
use crate::rc::RcError;
use crate::web::{App, Shell, encode, fail, notify, render};
use askama::Template;
use axum::{
    Form, Router,
    extract::State,
    response::Response,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/transfers", get(page))
        .route("/transfers/live", get(live))
        .route("/transfers/stop", post(stop))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Running,
    Completed,
    Failed,
}

impl Status {
    fn class(self) -> &'static str {
        match self {
            Status::Running => "running",
            Status::Completed => "completed",
            Status::Failed => "failed",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Status::Running => "RUNNING",
            Status::Completed => "COMPLETED",
            Status::Failed => "FAILED",
        }
    }

    /// Running rows first, then failed, then completed (statusOrder in jobs.ts).
    fn order(self) -> u8 {
        match self {
            Status::Running => 0,
            Status::Failed => 1,
            Status::Completed => 2,
        }
    }
}

/// One table row: a file moving or checked in a job, or a file a job already finished.
pub struct Row {
    pub id: u64,
    pub status: Status,
    pub source: String,
    pub destination: String,
    pub moved: String,
    pub progress: u32,
    pub speed: String,
    pub eta: String,
    pub error: String,
    pub can_stop: bool,
    completed_at: i64,
}

impl Row {
    pub fn class(&self) -> &'static str {
        self.status.class()
    }

    pub fn label(&self) -> &'static str {
        self.status.label()
    }

    pub fn is_running(&self) -> bool {
        self.status == Status::Running
    }

    pub fn is_completed(&self) -> bool {
        self.status == Status::Completed
    }

    pub fn is_failed(&self) -> bool {
        self.status == Status::Failed
    }

    /// The status badge explains a failure on hover, as the original tooltip does.
    pub fn has_tooltip(&self) -> bool {
        self.is_failed() && !self.error.is_empty()
    }
}

/// What the table shows: the job rows, or why they could not be read.
pub struct Live {
    pub base: String,
    pub error: String,
    pub rows: Vec<Row>,
}

#[derive(Template)]
#[template(path = "transfers.html")]
struct Page {
    shell: Shell,
    new_transfer: String,
    live: Live,
}

#[derive(Template)]
#[template(path = "transfers_live.html")]
struct LivePartial {
    live: Live,
}

/// A job's status as rclone reports it, reduced to what the table reads.
#[derive(Clone, Default)]
struct JobStatus {
    error: String,
    output: Value,
}

fn num(v: &Value) -> f64 {
    v.as_f64().filter(|n| n.is_finite()).unwrap_or(0.0)
}

fn text(v: &Value) -> String {
    v.as_str().map(str::trim).unwrap_or_default().to_string()
}

fn array(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

/// The job id of a `job/<id>` group, as the original's `^job\/(\d+)$` reads it.
fn job_of(item: &Value) -> Option<u64> {
    let group = text(&item["group"]);
    let digits = group.strip_prefix("job/")?;
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// Same joining rules as buildPathLabel: `fs` and `remote` make `fs/remote`, falling back in order.
fn path_label(fs: &str, remote: &str, fallback: &str) -> String {
    let (fs, remote, fallback) = (fs.trim(), remote.trim(), fallback.trim());
    if !fs.is_empty() && !remote.is_empty() {
        return join(fs, remote);
    }
    if !fs.is_empty() && !fallback.is_empty() {
        return join(fs, fallback);
    }
    [remote, fs, fallback]
        .into_iter()
        .find(|part| !part.is_empty())
        .unwrap_or_default()
        .to_string()
}

fn join(fs: &str, rest: &str) -> String {
    if fs.ends_with(['/', '\\', ':']) || rest.starts_with(['/', '\\']) {
        format!("{fs}{rest}")
    } else {
        format!("{fs}/{rest}")
    }
}

/// The error text of a job: its own error, else the errors of its results, one per line.
fn job_error_text(status: &JobStatus) -> String {
    if !status.error.is_empty() {
        return status.error.clone();
    }
    array(&status.output["results"])
        .iter()
        .filter_map(|result| {
            let error = text(&result["error"]);
            if error.is_empty() {
                return None;
            }
            let input = &result["input"];
            let path = if input.is_object() {
                let fallback = input["dstRemote"]
                    .as_str()
                    .or(input["_path"].as_str())
                    .unwrap_or_default();
                path_label(
                    input["srcFs"].as_str().unwrap_or_default(),
                    input["srcRemote"].as_str().unwrap_or_default(),
                    fallback,
                )
            } else {
                String::new()
            };
            Some(if path.is_empty() {
                error
            } else {
                format!("{path}: {error}")
            })
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Percent done, as getProgressPercent: from the bytes when the size is known, else rclone's percentage.
fn progress(bytes: f64, total: f64, percentage: Option<f64>, finished: bool, failed: bool) -> u32 {
    if total > 0.0 {
        if finished && !failed {
            return 100;
        }
        return ((bytes / total) * 100.0).round().clamp(0.0, 100.0) as u32;
    }
    match percentage.filter(|p| p.is_finite()) {
        Some(p) => p.round().clamp(0.0, 100.0) as u32,
        None if finished && !failed => 100,
        None => 0,
    }
}

fn moved_label(bytes: f64, total: f64) -> String {
    if total > 0.0 {
        format!("{} / {}", format::bytes(bytes), format::bytes(total))
    } else {
        format::bytes(bytes)
    }
}

/// `/job/status` for one job. None when rclone no longer knows the job (jobs.ts returns null then).
async fn job_status(app: &App, id: u64) -> Option<JobStatus> {
    match app.rc.call("job/status", json!({"jobid": id})).await {
        Ok(status) => Some(JobStatus {
            error: text(&status["error"]),
            output: status["output"].clone(),
        }),
        Err(RcError(message)) => {
            // Same cases as jobs.ts: a job that is gone or a transport hiccup is not a failed job.
            let gone = message.contains("job not found")
                || message.contains("Failed to fetch")
                || message.starts_with('{')
                || is_http_status(&message);
            (!gone).then_some(JobStatus {
                error: message,
                output: Value::Null,
            })
        }
    }
}

/// `^\d{3}\s`: an HTTP status code at the start of an error message.
fn is_http_status(message: &str) -> bool {
    let bytes = message.as_bytes();
    bytes.len() > 3 && bytes[..3].iter().all(u8::is_ascii_digit) && bytes[3].is_ascii_whitespace()
}

/// Every job row, in the order of rows() in jobs.ts: running, failed, then completed (newest first).
async fn job_rows(app: &App, stats: &Value, transferred: &Value) -> Vec<Row> {
    let transferring = array(&stats["transferring"]);
    let checking = array(&stats["checking"]);
    let done = array(&transferred["transferred"]);

    let ids: BTreeSet<u64> = transferring
        .iter()
        .chain(checking)
        .chain(done)
        .filter_map(job_of)
        .collect();
    let mut statuses: BTreeMap<u64, Option<JobStatus>> = BTreeMap::new();
    for id in ids {
        statuses.insert(id, job_status(app, id).await);
    }
    // A missing status falls back to the error the row already knows, as getStatus does.
    let status_for = |id: u64, fallback: &str| -> JobStatus {
        statuses.get(&id).cloned().flatten().unwrap_or(JobStatus {
            error: fallback.to_string(),
            output: Value::Null,
        })
    };

    let mut rows = Vec::new();
    for item in transferring {
        let Some(id) = job_of(item) else { continue };
        let bytes = num(&item["bytes"]);
        let total = num(&item["size"]);
        let eta = num(&item["eta"]);
        rows.push(Row {
            id,
            status: Status::Running,
            source: or_dash(path_label(
                item["srcFs"].as_str().unwrap_or_default(),
                item["name"].as_str().unwrap_or_default(),
                "",
            )),
            destination: or_dash(path_label(
                item["dstFs"].as_str().unwrap_or_default(),
                item["name"].as_str().unwrap_or_default(),
                "",
            )),
            moved: moved_label(bytes, total),
            progress: progress(bytes, total, item["percentage"].as_f64(), false, false),
            speed: format!("{}/s", format::bytes(num(&item["speed"]))),
            eta: if eta > 0.0 {
                format::duration(eta)
            } else {
                "—".into()
            },
            error: job_error_text(&status_for(id, "")),
            can_stop: true,
            completed_at: 0,
        });
    }
    for item in checking {
        let Some(id) = job_of(item) else { continue };
        let name = text(&item["name"]);
        let total = num(&item["size"]);
        rows.push(Row {
            id,
            status: Status::Running,
            source: or_dash(name),
            destination: "—".into(),
            moved: moved_label(0.0, total),
            progress: progress(0.0, total, None, false, false),
            speed: format!("{}/s", format::bytes(0.0)),
            eta: "Checking".into(),
            error: job_error_text(&status_for(id, "")),
            can_stop: true,
            completed_at: 0,
        });
    }

    // Files a job already finished, in the order rclone reports them (sorted below).
    let mut finished: Vec<Row> = Vec::new();
    for item in done {
        let Some(id) = job_of(item) else { continue };
        let bytes = num(&item["bytes"]);
        let total = num(&item["size"]);
        let error = text(&item["error"]);
        let failed = !error.is_empty();
        let completed_at = text(&item["completed_at"]);
        finished.push(Row {
            id,
            status: if failed {
                Status::Failed
            } else {
                Status::Completed
            },
            source: or_dash(path_label(
                item["srcFs"].as_str().unwrap_or_default(),
                item["name"].as_str().unwrap_or_default(),
                "",
            )),
            destination: or_dash(path_label(
                item["dstFs"].as_str().unwrap_or_default(),
                item["name"].as_str().unwrap_or_default(),
                "",
            )),
            moved: moved_label(bytes, total),
            progress: progress(bytes, total, None, true, failed),
            speed: format!("{}/s", format::bytes(0.0)),
            eta: if failed { "Stopped" } else { "Done" }.into(),
            error,
            can_stop: false,
            completed_at: chrono::DateTime::parse_from_rfc3339(&completed_at)
                .map(|t| t.timestamp_millis())
                .unwrap_or(0),
        });
    }
    rows.extend(finished);

    // Stable sort: status order, then newest completion first.
    rows.sort_by(|a, b| {
        a.status
            .order()
            .cmp(&b.status.order())
            .then(b.completed_at.cmp(&a.completed_at))
    });
    rows
}

fn or_dash(value: String) -> String {
    if value.is_empty() {
        "—".into()
    } else {
        value
    }
}

async fn snapshot(app: &App) -> Live {
    let base = app.cfg.base_path.clone();
    let loaded = tokio::try_join!(
        app.rc.call("core/stats", json!({})),
        app.rc.call("core/transferred", json!({})),
    );
    match loaded {
        Ok((stats, transferred)) => Live {
            base,
            error: String::new(),
            rows: job_rows(app, &stats, &transferred).await,
        },
        Err(RcError(message)) => Live {
            base,
            error: message,
            rows: Vec::new(),
        },
    }
}

async fn page(State(app): State<App>) -> Response {
    let shell = Shell::new(&app, "transfers").await;
    // The original's "New Transfer" opens the first remote alphabetically.
    let mut names = shell.remotes.clone();
    names.sort_by_key(|name| (name.to_lowercase(), name.clone()));
    let new_transfer = names
        .first()
        .map(|name| format!("{}/remotes/{}", shell.base, encode(name)))
        .unwrap_or_default();
    render(Page {
        live: snapshot(&app).await,
        shell,
        new_transfer,
    })
}

async fn live(State(app): State<App>) -> Response {
    render(LivePartial {
        live: snapshot(&app).await,
    })
}

#[derive(Deserialize)]
struct Stop {
    jobid: u64,
}

async fn stop(State(app): State<App>, Form(form): Form<Stop>) -> Response {
    match app.rc.call("job/stop", json!({"jobid": form.jobid})).await {
        Ok(_) => {
            let mut res = render(LivePartial {
                live: snapshot(&app).await,
            });
            notify(&mut res, true, "Job stopped.", &[]);
            res
        }
        Err(RcError(message)) => fail(&format!("Could not stop job: {message}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_join_like_the_original() {
        assert_eq!(path_label("gdrive:", "a.txt", ""), "gdrive:a.txt");
        assert_eq!(path_label("gdrive:dir", "a.txt", ""), "gdrive:dir/a.txt");
        assert_eq!(path_label("/tmp", "/x", ""), "/tmp/x");
        assert_eq!(path_label("", "", "fallback"), "fallback");
    }

    #[test]
    fn progress_follows_bytes_then_percentage() {
        assert_eq!(progress(50.0, 200.0, None, false, false), 25);
        assert_eq!(progress(200.0, 200.0, None, true, false), 100);
        assert_eq!(progress(10.0, 200.0, None, true, true), 5);
        assert_eq!(progress(0.0, 0.0, Some(42.4), false, false), 42);
        assert_eq!(progress(0.0, 0.0, None, true, false), 100);
    }

    #[test]
    fn http_status_prefix_is_detected() {
        assert!(is_http_status("404 not found"));
        assert!(!is_http_status("40 short"));
        assert!(!is_http_status("job not found"));
    }

    #[test]
    fn group_ids_are_read_strictly() {
        assert_eq!(job_of(&json!({"group": "job/12"})), Some(12));
        assert_eq!(job_of(&json!({"group": "job/x"})), None);
        assert_eq!(job_of(&json!({"group": "job/"})), None);
    }

    #[test]
    fn job_error_text_uses_results() {
        let status = JobStatus {
            error: String::new(),
            output: json!({"results": [
                {"error": "denied", "input": {"srcFs": "gdrive:", "srcRemote": "a.txt"}},
                {"error": "", "input": {}},
            ]}),
        };
        assert_eq!(job_error_text(&status), "gdrive:a.txt: denied");
    }
}

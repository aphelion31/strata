//! Purpose: Settings page (rclone options, log, config file, version) with saving, the app settings dialog
//! from the header logo, and Strata's own "Check usage automatically" flag kept on the server.
//! Caller: web::router (routes), dashboard and remotes (usage_enabled).
//! Dependencies: web, rc (options/*, config/*, core/*, operations/uploadfile), serde, tokio::fs.
//! Main functions: usage_enabled, routes, page, save.
//! Side effects: Changes rclone options and the rclone config file. Reads and writes
//! `$HOME/strata/settings.json` (atomic temp file + rename).

use crate::web::{App, Shell, fail, notify, render};
use askama::Template;
use axum::{
    Form, Router,
    body::Bytes,
    extract::State,
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

pub fn routes() -> Router<App> {
    Router::new()
        .route("/app-settings", get(dialog))
        .route("/app-settings/usage", post(set_usage))
        .route("/settings", get(page).post(save))
}

/// What Strata stores. A missing field takes its default, so older files keep working.
#[derive(Serialize, Deserialize, Clone, Copy)]
#[serde(default)]
struct Stored {
    /// Ask every remote for its usage on the dashboard and the remotes page. On by default.
    check_remote_usage: bool,
}

impl Default for Stored {
    fn default() -> Self {
        Self {
            check_remote_usage: true,
        }
    }
}

fn file() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/config"));
    home.join("strata").join("settings.json")
}

/// Missing or unreadable settings mean the defaults, never an error page.
async fn load() -> Stored {
    match tokio::fs::read(file()).await {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
        Err(_) => Stored::default(),
    }
}

/// Whether the dashboard and remotes pages may ask remotes for their usage.
pub async fn usage_enabled() -> bool {
    load().await.check_remote_usage
}

/// Write through a temp file in the same folder, then rename, so a crash never leaves half a file.
async fn store(settings: &Stored) -> Result<(), String> {
    let path = file();
    let dir = path
        .parent()
        .ok_or_else(|| "Invalid settings location".to_string())?
        .to_path_buf();
    tokio::fs::create_dir_all(&dir)
        .await
        .map_err(|e| e.to_string())?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = dir.join(format!("settings.{}.{nonce}.tmp", std::process::id()));
    let body = serde_json::to_vec_pretty(settings).map_err(|e| e.to_string())?;
    tokio::fs::write(&tmp, body)
        .await
        .map_err(|e| e.to_string())?;
    tokio::fs::rename(&tmp, &path).await.map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

// ---------- app settings dialog ----------

#[derive(Template)]
#[template(path = "app_settings.html")]
struct Dialog {
    base: String,
    usage: bool,
}

/// The dialog opened by the header logo. Theme state is set by theme.js once the dialog is swapped in.
async fn dialog(State(app): State<App>) -> Response {
    render(Dialog {
        base: app.cfg.base_path.clone(),
        usage: usage_enabled().await,
    })
}

/// Saved as the switch changes. The dashboard and remotes pick it up on their next refresh.
/// A checked switch posts `enabled=1`; an unchecked one posts nothing, so an empty body means off.
async fn set_usage(body: Bytes) -> Response {
    let enabled = body
        .split(|&b| b == b'&')
        .any(|pair| pair == b"enabled" || pair.starts_with(b"enabled="));
    let settings = Stored {
        check_remote_usage: enabled,
    };
    match store(&settings).await {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => {
            tracing::error!(%error, "could not save settings");
            fail(&format!("Could not save settings: {error}"))
        }
    }
}

// ---------- settings page ----------

/// Log levels rclone accepts, as the original select lists them.
const LOG_LEVELS: &[&str] = &["DEBUG", "INFO", "NOTICE", "WARNING", "ERROR"];

/// The rclone options the form edits, as rclone reports them now.
struct Options {
    transfers: String,
    checkers: String,
    bw_limit: String,
    tps_limit: String,
    log_level: String,
    log_file: String,
}

fn text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

async fn read_options(app: &App) -> Result<Options, String> {
    let all = app
        .rc
        .call("options/get", json!({}))
        .await
        .map_err(|e| e.0)?;
    let main = &all["main"];
    Ok(Options {
        transfers: text(&main["Transfers"]),
        checkers: text(&main["Checkers"]),
        bw_limit: text(&main["BwLimit"]),
        tps_limit: text(&main["TPSLimit"]),
        log_level: match text(&main["LogLevel"]) {
            s if s.is_empty() => "NOTICE".into(),
            s => s,
        },
        log_file: text(&all["log"]["File"]),
    })
}

/// The config file path rclone uses, and its contents when the path is known.
async fn read_config(app: &App) -> (Result<String, String>, Result<Option<String>, String>) {
    let path = app
        .rc
        .call("config/paths", json!({}))
        .await
        .map(|v| text(&v["config"]))
        .map_err(|e| e.0);
    let contents = match &path {
        Ok(p) if !p.is_empty() => app
            .rc
            .call(
                "core/command",
                json!({"command": "cat", "arg": [p.replace('\\', "/").trim()]}),
            )
            .await
            .map(|v| Some(text(&v["result"])))
            .map_err(|e| e.0),
        _ => Ok(None),
    };
    (path, contents)
}

#[derive(Template)]
#[template(path = "settings_form.html")]
struct FormView {
    base: String,
    options: Option<Options>,
    options_error: String,
    log_levels: &'static [&'static str],
    config_path: String,
    config_path_error: String,
    config_contents: String,
    config_contents_error: String,
}

async fn form_view(app: &App) -> FormView {
    let (options, options_error) = match read_options(app).await {
        Ok(o) => (Some(o), String::new()),
        Err(e) => (None, e),
    };
    let (path, contents) = read_config(app).await;
    let (config_path, config_path_error) = match path {
        Ok(p) => (p, String::new()),
        Err(e) => (String::new(), e),
    };
    let (config_contents, config_contents_error) = match contents {
        Ok(c) => (c.unwrap_or_default(), String::new()),
        Err(e) => (String::new(), e),
    };
    FormView {
        base: app.cfg.base_path.clone(),
        options,
        options_error,
        log_levels: LOG_LEVELS,
        config_path,
        config_path_error,
        config_contents,
        config_contents_error,
    }
}

#[derive(Template)]
#[template(path = "settings.html")]
struct Page {
    shell: Shell,
    form: String,
    version: String,
}

/// rclone's version as the original shows it: the core/version answer plus the web version.
async fn version_text(app: &App, shell_version: &str) -> String {
    match app.rc.call("core/version", json!({})).await {
        Ok(Value::Object(mut obj)) => {
            obj.insert("webVersion".into(), json!(format!("v{shell_version}")));
            serde_json::to_string_pretty(&Value::Object(obj)).unwrap_or_default()
        }
        Ok(_) => "Unknown error while fetching core/version".into(),
        Err(e) => e.0,
    }
}

async fn page(State(app): State<App>) -> Response {
    let shell = Shell::new(&app, "settings").await;
    let form = match Template::render(&form_view(&app).await) {
        Ok(html) => html,
        Err(error) => {
            tracing::error!(%error, "settings form rendering failed");
            String::new()
        }
    };
    let version = version_text(&app, env!("CARGO_PKG_VERSION")).await;
    render(Page {
        shell,
        form,
        version,
    })
}

/// What the form posts. A field the page did not show (options failed to load) is missing and left alone.
#[derive(Deserialize)]
struct SaveForm {
    transfers: Option<String>,
    checkers: Option<String>,
    bw_limit: Option<String>,
    tps_limit: Option<String>,
    log_level: Option<String>,
    log_file: Option<String>,
    config_path: Option<String>,
    config_contents: Option<String>,
}

/// Like `Number(value) || 0` in the original: anything that is not a finite number counts as 0.
fn number(value: &str) -> f64 {
    value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite())
        .unwrap_or(0.0)
}

fn number_json(value: &str) -> Value {
    let n = number(value);
    if n.fract() == 0.0 && n.abs() < 9.0e15 {
        json!(n as i64)
    } else {
        json!(n)
    }
}

/// Where a config file is uploaded: the folder (as rclone's `fs`) and the file name.
/// Same rules as `getConfigUploadTarget` in the original.
fn upload_target(path: &str) -> Result<(String, String), String> {
    let normalized = path.trim().replace('\\', "/");
    let normalized = normalized.trim_end_matches('/');
    if normalized.is_empty() {
        return Err("Config path is required.".into());
    }
    let (dir, filename) = match normalized.rfind('/') {
        None => (".".to_string(), normalized),
        Some(i) => {
            let dir = &normalized[..i];
            let dir = if dir.is_empty() { "/" } else { dir };
            (dir.to_string(), &normalized[i + 1..])
        }
    };
    // A bare drive letter needs its slash (`C:/`), as the original adds it.
    let is_drive = dir.len() == 2 && dir.as_bytes()[0].is_ascii_alphabetic() && dir.ends_with(':');
    let fs = if is_drive { format!("{dir}/") } else { dir };
    if filename.is_empty() || filename.contains(['"', '\r', '\n']) {
        return Err("Config path must include a file name.".into());
    }
    Ok((fs, filename.to_string()))
}

/// Upload the config text as a file, the way the original's `rcloneUploadFile` does.
async fn upload_config(app: &App, path: &str, contents: &str) -> Result<(), String> {
    let (fs, filename) = upload_target(path)?;
    let boundary = format!(
        "strata{}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    );
    let body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{filename}\"\r\nContent-Type: text/plain\r\n\r\n{contents}\r\n--{boundary}--\r\n"
    );
    app.rc
        .upload(
            &fs,
            "",
            &format!("multipart/form-data; boundary={boundary}"),
            reqwest::Body::from(body),
        )
        .await
        .map_err(|e| e.0)
}

/// Saves what changed. Each option is compared with rclone's current value first, as the original's
/// edit tracking did, so untouched fields are never sent.
async fn save_changes(app: &App, form: SaveForm) -> Result<(), String> {
    let mut main = Map::new();
    let mut log = Map::new();

    let option_fields = [
        &form.transfers,
        &form.checkers,
        &form.bw_limit,
        &form.tps_limit,
        &form.log_level,
        &form.log_file,
    ];
    if option_fields.iter().any(|f| f.is_some()) {
        let current = read_options(app).await?;
        if let Some(v) = &form.transfers
            && *v != current.transfers
        {
            main.insert("Transfers".into(), number_json(v));
        }
        if let Some(v) = &form.checkers
            && *v != current.checkers
        {
            main.insert("Checkers".into(), number_json(v));
        }
        if let Some(v) = &form.bw_limit
            && *v != current.bw_limit
        {
            main.insert("BwLimit".into(), json!(v));
        }
        if let Some(v) = &form.tps_limit
            && *v != current.tps_limit
        {
            main.insert("TPSLimit".into(), json!(number(v)));
        }
        if let Some(v) = &form.log_level
            && *v != current.log_level
        {
            if !LOG_LEVELS.contains(&v.as_str()) {
                return Err("Invalid log level".into());
            }
            main.insert("LogLevel".into(), json!(v));
        }
        if let Some(v) = &form.log_file
            && *v != current.log_file
        {
            log.insert("File".into(), json!(v));
        }
    }
    let mut body = Map::new();
    if !main.is_empty() {
        body.insert("main".into(), Value::Object(main));
    }
    if !log.is_empty() {
        body.insert("log".into(), Value::Object(log));
    }
    if !body.is_empty() {
        app.rc
            .call("options/set", Value::Object(body))
            .await
            .map_err(|e| e.0)?;
    }

    if form.config_path.is_some() || form.config_contents.is_some() {
        let (current_path, current_contents) = read_config(app).await;
        let current_path = current_path?;
        let path_changed = form
            .config_path
            .as_ref()
            .is_some_and(|p| *p != current_path);
        let contents_changed = match (&form.config_contents, current_contents?) {
            (Some(new), Some(old)) => *new != old,
            (Some(new), None) => !new.is_empty(),
            (None, _) => false,
        };

        if path_changed {
            let next = form.config_path.clone().unwrap_or_default();
            if next.trim().is_empty() {
                return Err("Config path is required.".into());
            }
            if contents_changed {
                upload_config(app, &next, form.config_contents.as_deref().unwrap_or("")).await?;
            }
            app.rc
                .call("config/setpath", json!({"path": next}))
                .await
                .map_err(|e| e.0)?;
        } else if contents_changed {
            upload_config(
                app,
                &current_path,
                form.config_contents.as_deref().unwrap_or(""),
            )
            .await?;
        }
    }
    Ok(())
}

/// Save, then show the form again with what rclone now holds, and a toast. Errors keep the page as it is.
async fn save(State(app): State<App>, Form(form): Form<SaveForm>) -> Response {
    match save_changes(&app, form).await {
        Ok(()) => {
            let mut res = render(form_view(&app).await);
            notify(&mut res, true, "Settings saved.", &[]);
            res
        }
        Err(message) => fail(&format!("Could not save settings: {message}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_to_on() {
        assert!(Stored::default().check_remote_usage);
        let parsed: Stored = serde_json::from_str("{}").unwrap();
        assert!(parsed.check_remote_usage);
    }

    #[test]
    fn upload_target_splits_folder_and_file() {
        assert_eq!(
            upload_target("/config/rclone.conf").unwrap(),
            ("/config".into(), "rclone.conf".into())
        );
        assert_eq!(
            upload_target("rclone.conf").unwrap(),
            (".".into(), "rclone.conf".into())
        );
        assert_eq!(
            upload_target("C:\\cfg\\rclone.conf").unwrap(),
            ("C:/cfg".into(), "rclone.conf".into())
        );
        assert!(upload_target("  ").is_err());
        assert_eq!(
            upload_target("/config/").unwrap(),
            ("/".into(), "config".into())
        );
    }

    #[test]
    fn numbers_fall_back_to_zero() {
        assert_eq!(number("4"), 4.0);
        assert_eq!(number(""), 0.0);
        assert_eq!(number("abc"), 0.0);
        assert_eq!(number_json("8"), json!(8));
    }

    #[test]
    fn round_trips_off() {
        let off = Stored {
            check_remote_usage: false,
        };
        let text = serde_json::to_string(&off).unwrap();
        let back: Stored = serde_json::from_str(&text).unwrap();
        assert!(!back.check_remote_usage);
    }
}

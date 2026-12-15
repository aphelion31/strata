//! Purpose: Client for the rclone RC API and the `rclone rcd` child process.
//! Caller: main (spawn, wait_ready), page handlers (call, upload, download).
//! Dependencies: reqwest, tokio::process.
//! Main functions: Rc::call, Rc::upload, Rc::download, spawn.
//! Side effects: Starts rclone; every call acts on the configured remotes.

use crate::config::Config;
use serde_json::{Value, json};
use std::time::Duration;

#[derive(Clone)]
pub struct Rc {
    http: reqwest::Client,
    base: String,
}

/// An RC call that failed, with rclone's own message when it gave one.
#[derive(Debug)]
pub struct RcError(pub String);

impl std::fmt::Display for RcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl Rc {
    pub fn new(base: &str) -> Self {
        Self {
            // No total timeout: listing a big Drive folder or a synchronous delete can take minutes.
            http: reqwest::Client::builder()
                .connect_timeout(Duration::from_secs(5))
                .build()
                .expect("valid rclone client"),
            base: base.trim_end_matches('/').to_string(),
        }
    }

    /// POST a JSON call such as `operations/list` and return the JSON answer.
    pub async fn call(&self, path: &str, input: Value) -> Result<Value, RcError> {
        let res = self
            .http
            .post(format!("{}/{path}", self.base))
            .json(&input)
            .send()
            .await
            .map_err(|e| RcError(format!("could not reach rclone: {e}")))?;
        let ok = res.status().is_success();
        let body: Value = res
            .json()
            .await
            .map_err(|e| RcError(format!("could not read the rclone response: {e}")))?;
        if ok {
            Ok(body)
        } else {
            Err(RcError(
                body["error"]
                    .as_str()
                    .unwrap_or("rclone refused the request")
                    .to_string(),
            ))
        }
    }

    /// Stream a multipart upload body straight to `operations/uploadfile`.
    pub async fn upload(
        &self,
        fs: &str,
        dir: &str,
        content_type: &str,
        body: reqwest::Body,
    ) -> Result<(), RcError> {
        let mut url = reqwest::Url::parse(&format!("{}/operations/uploadfile", self.base))
            .map_err(|e| RcError(e.to_string()))?;
        url.query_pairs_mut()
            .append_pair("fs", fs)
            .append_pair("remote", dir);
        let res = self
            .http
            .post(url)
            .header(reqwest::header::CONTENT_TYPE, content_type)
            .body(body)
            .send()
            .await
            .map_err(|e| RcError(format!("upload failed: {e}")))?;
        if res.status().is_success() {
            return Ok(());
        }
        let body: Value = res.json().await.unwrap_or_default();
        Err(RcError(
            body["error"]
                .as_str()
                .unwrap_or("rclone refused the upload")
                .to_string(),
        ))
    }

    /// Open a file for download through `--rc-serve` (`/[remote:]/path`).
    pub async fn download(&self, fs: &str, path: &str) -> Result<reqwest::Response, RcError> {
        let mut url = reqwest::Url::parse(&self.base).map_err(|e| RcError(e.to_string()))?;
        url.path_segments_mut()
            .map_err(|()| RcError("invalid rclone address".into()))?
            .push(&format!("[{fs}]"))
            .extend(path.split('/').filter(|s| !s.is_empty()));
        let res = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| RcError(format!("download failed: {e}")))?;
        if res.status().is_success() {
            Ok(res)
        } else {
            Err(RcError(format!("download failed ({})", res.status())))
        }
    }

    pub async fn ready(&self) -> bool {
        self.call("rc/noop", json!({})).await.is_ok()
    }
}

/// Start `rclone rcd` on localhost without auth: only this process can reach it.
pub fn spawn(cfg: &Config) -> anyhow::Result<tokio::process::Child> {
    let child = tokio::process::Command::new(&cfg.rclone_bin)
        .args([
            "rcd",
            "--rc-addr",
            cfg.rclone_addr(),
            "--rc-no-auth",
            "--rc-serve",
        ])
        .args(["--log-level", "NOTICE"])
        // rclone maps RCLONE_RC_* to its own flags; none of them may turn auth or a web GUI on.
        .env_remove("RCLONE_RC_USER")
        .env_remove("RCLONE_RC_PASS")
        .env_remove("RCLONE_RC_WEB_GUI")
        .kill_on_drop(true)
        .spawn()?;
    Ok(child)
}

/// Wait up to 30 seconds for the RC API to answer.
pub async fn wait_ready(rc: &Rc) -> anyhow::Result<()> {
    for _ in 0..60 {
        if rc.ready().await {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    anyhow::bail!("rclone RC API did not start")
}

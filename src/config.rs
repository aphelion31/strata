//! Purpose: Read Strata settings from the environment.
//! Caller: main.
//! Dependencies: std::env.
//! Main functions: Config::from_env.
//! Side effects: None.

use anyhow::{Context, bail};

#[derive(Clone, Debug)]
pub struct Config {
    /// Address the web UI listens on.
    pub bind: String,
    /// Path prefix the UI is served under: "" at the root, "/tools/strata" behind Orbit.
    pub base_path: String,
    /// Basic auth the browser (or the Orbit proxy) must send.
    pub user: String,
    pub pass: String,
    /// rclone RC API, only reachable from inside the container.
    pub rclone_url: String,
    /// Start `rclone rcd` as a child process. Off when an rcd already runs (development).
    pub spawn_rclone: bool,
    pub rclone_bin: String,
}

impl Config {
    pub fn from_env() -> anyhow::Result<Self> {
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        let user = var("STRATA_AUTH_USER").context("STRATA_AUTH_USER is required")?;
        let pass = var("STRATA_AUTH_PASS").context("STRATA_AUTH_PASS is required")?;
        if pass.len() < 16 {
            bail!("STRATA_AUTH_PASS must be at least 16 characters");
        }
        let base_path = var("STRATA_BASE_PATH").unwrap_or_default();
        let base_path = base_path.trim().trim_end_matches('/').to_string();
        if !(base_path.is_empty() || base_path.starts_with('/')) {
            bail!("STRATA_BASE_PATH must be empty or start with /");
        }
        Ok(Self {
            bind: var("STRATA_BIND").unwrap_or_else(|| "0.0.0.0:5572".into()),
            base_path,
            user: user.trim().to_string(),
            pass,
            rclone_url: var("STRATA_RCLONE_URL")
                .unwrap_or_else(|| "http://127.0.0.1:5573".into())
                .trim_end_matches('/')
                .to_string(),
            spawn_rclone: var("STRATA_RCLONE_SPAWN").is_none_or(|v| v != "false" && v != "0"),
            rclone_bin: var("STRATA_RCLONE_BIN").unwrap_or_else(|| "rclone".into()),
        })
    }

    /// The rclone listen address taken from `rclone_url`, e.g. "127.0.0.1:5573".
    pub fn rclone_addr(&self) -> &str {
        self.rclone_url
            .split_once("://")
            .map_or(self.rclone_url.as_str(), |(_, rest)| rest)
    }
}

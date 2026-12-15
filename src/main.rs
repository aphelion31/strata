//! Purpose: Strata entry point: start rclone, then serve the web UI.
//! Caller: Container entrypoint (`strata`), `cargo run` in development.
//! Dependencies: config, rc, web.
//! Main functions: main.
//! Side effects: Spawns `rclone rcd`, binds STRATA_BIND.

mod config;
mod dashboard;
mod explore;
mod format;
mod mounts;
mod options;
mod rc;
mod remotes;
mod serves;
mod settings;
mod transfers;
mod web;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().with_target(false).init();
    let cfg = config::Config::from_env()?;
    let rc = rc::Rc::new(&cfg.rclone_url);

    let mut child = if cfg.spawn_rclone {
        Some(rc::spawn(&cfg)?)
    } else {
        None
    };
    rc::wait_ready(&rc).await?;
    let rclone_version = rc
        .call("core/version", serde_json::json!({}))
        .await
        .ok()
        .and_then(|v| v["version"].as_str().map(str::to_string))
        .unwrap_or_default();

    let app = web::router(web::App::new(cfg.clone(), rc));
    let listener = tokio::net::TcpListener::bind(&cfg.bind).await?;
    tracing::info!(
        "strata {} (rclone {rclone_version}) listening on {}{}/",
        env!("CARGO_PKG_VERSION"),
        cfg.bind,
        cfg.base_path
    );

    let server = axum::serve(listener, app).with_graceful_shutdown(shutdown());
    match child.as_mut() {
        // rclone gone means every page fails: exit so the container restarts both.
        Some(child) => tokio::select! {
            result = server => result?,
            status = child.wait() => anyhow::bail!("rclone exited: {status:?}"),
        },
        None => server.await?,
    }
    Ok(())
}

/// Ctrl+C in a terminal, SIGTERM from `docker stop`.
async fn shutdown() {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
}

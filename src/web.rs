//! Purpose: Router, shared state, auth, CSRF and security headers, embedded assets, page shell.
//! Caller: main.
//! Dependencies: axum, askama, subtle, rc.
//! Main functions: router, App, Shell, render, notify, fail.
//! Side effects: Serves pages and static files.

use crate::{config::Config, rc::Rc};
use askama::Template;
use axum::{
    Router,
    extract::{Request, State},
    http::{HeaderValue, Method, StatusCode, header},
    middleware::{self, Next},
    response::{Html, IntoResponse, Response},
    routing::get,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::json;
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::{Arc, LazyLock},
};
use subtle::ConstantTimeEq;

#[derive(Clone)]
pub struct App(Arc<Inner>);

pub struct Inner {
    pub cfg: Config,
    pub rc: Rc,
    /// The `Authorization` header value a request must carry.
    expected_auth: String,
}

impl App {
    pub fn new(cfg: Config, rc: Rc) -> Self {
        let expected_auth = format!(
            "Basic {}",
            STANDARD.encode(format!("{}:{}", cfg.user, cfg.pass))
        );
        Self(Arc::new(Inner {
            cfg,
            rc,
            expected_auth,
        }))
    }
}

impl std::ops::Deref for App {
    type Target = Inner;
    fn deref(&self) -> &Inner {
        &self.0
    }
}

pub fn router(app: App) -> Router {
    // One module per page of the original UI; each owns its routes.
    let pages = Router::new()
        .merge(crate::dashboard::routes())
        .merge(crate::explore::routes())
        .merge(crate::remotes::routes())
        .merge(crate::mounts::routes())
        .merge(crate::serves::routes())
        .merge(crate::transfers::routes())
        .merge(crate::settings::routes())
        .fallback(not_found)
        .layer(middleware::from_fn(csrf))
        .layer(middleware::from_fn_with_state(app.clone(), authenticate));
    Router::new()
        .route("/health", get(health))
        .route("/static/{name}", get(asset))
        .merge(pages)
        .layer(middleware::from_fn(security))
        .with_state(app)
}

/// Liveness for the container healthcheck: Strata answers and rclone answers it.
async fn health(State(app): State<App>) -> StatusCode {
    if app.rc.ready().await {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    }
}

/// Basic auth. Behind Orbit the proxy sends it after its own login, so a browser never sees the prompt.
async fn authenticate(State(app): State<App>, request: Request, next: Next) -> Response {
    let given = request
        .headers()
        .get(header::AUTHORIZATION)
        .map(HeaderValue::as_bytes)
        .unwrap_or_default();
    if bool::from(given.ct_eq(app.expected_auth.as_bytes())) {
        return next.run(request).await;
    }
    (
        StatusCode::UNAUTHORIZED,
        [(
            header::WWW_AUTHENTICATE,
            r#"Basic realm="Strata", charset="UTF-8""#,
        )],
    )
        .into_response()
}

/// Changes must come from Strata's own pages: same-origin fetch metadata, or the HTMX header a
/// cross-site form cannot set without a CORS preflight.
async fn csrf(request: Request, next: Next) -> Response {
    if !matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    ) {
        let headers = request.headers();
        let allowed = match headers.get("sec-fetch-site") {
            Some(site) => site == "same-origin",
            None => headers.contains_key("hx-request"),
        };
        if !allowed {
            return StatusCode::FORBIDDEN.into_response();
        }
    }
    next.run(request).await
}

async fn security(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.entry("content-security-policy").or_insert(HeaderValue::from_static(
        // The Orbit session bar script is served by Orbit on the same origin, so 'self' covers it.
        "default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; script-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'",
    ));
    headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    headers.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    if !headers.contains_key(header::CACHE_CONTROL) {
        headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    }
    response
}

/// Embedded static files: name, content type, content.
const ASSETS: &[(&str, &str, &str)] = &[
    (
        "app.css",
        "text/css; charset=utf-8",
        include_str!("../static/app.css"),
    ),
    (
        "app.js",
        "text/javascript; charset=utf-8",
        include_str!("../static/app.js"),
    ),
    (
        "theme.js",
        "text/javascript; charset=utf-8",
        include_str!("../static/theme.js"),
    ),
    (
        "page-dashboard.css",
        "text/css; charset=utf-8",
        include_str!("../static/pages/dashboard.css"),
    ),
    (
        "page-explore.css",
        "text/css; charset=utf-8",
        include_str!("../static/pages/explore.css"),
    ),
    (
        "page-remotes.css",
        "text/css; charset=utf-8",
        include_str!("../static/pages/remotes.css"),
    ),
    (
        "page-mounts.css",
        "text/css; charset=utf-8",
        include_str!("../static/pages/mounts.css"),
    ),
    (
        "page-serves.css",
        "text/css; charset=utf-8",
        include_str!("../static/pages/serves.css"),
    ),
    (
        "page-transfers.css",
        "text/css; charset=utf-8",
        include_str!("../static/pages/transfers.css"),
    ),
    (
        "page-settings.css",
        "text/css; charset=utf-8",
        include_str!("../static/pages/settings.css"),
    ),
    (
        "page-dashboard.js",
        "text/javascript; charset=utf-8",
        include_str!("../static/pages/dashboard.js"),
    ),
    (
        "page-explore.js",
        "text/javascript; charset=utf-8",
        include_str!("../static/pages/explore.js"),
    ),
    (
        "page-remotes.js",
        "text/javascript; charset=utf-8",
        include_str!("../static/pages/remotes.js"),
    ),
    (
        "page-mounts.js",
        "text/javascript; charset=utf-8",
        include_str!("../static/pages/mounts.js"),
    ),
    (
        "page-serves.js",
        "text/javascript; charset=utf-8",
        include_str!("../static/pages/serves.js"),
    ),
    (
        "page-transfers.js",
        "text/javascript; charset=utf-8",
        include_str!("../static/pages/transfers.js"),
    ),
    (
        "page-settings.js",
        "text/javascript; charset=utf-8",
        include_str!("../static/pages/settings.js"),
    ),
    (
        "basecoat.min.css",
        "text/css; charset=utf-8",
        include_str!("../static/vendor/basecoat.min.css"),
    ),
    (
        "basecoat.min.js",
        "text/javascript; charset=utf-8",
        include_str!("../static/vendor/basecoat.min.js"),
    ),
    (
        "htmx.min.js",
        "text/javascript; charset=utf-8",
        include_str!("../static/vendor/htmx.min.js"),
    ),
    (
        "inkfolk.min.js",
        "text/javascript; charset=utf-8",
        include_str!("../static/vendor/inkfolk.min.js"),
    ),
    (
        "strata-mark.svg",
        "image/svg+xml; charset=utf-8",
        include_str!("../static/strata-mark.svg"),
    ),
];

/// Cache key for asset URLs: a rebuilt asset gets a new URL, so the immutable cache never goes stale.
pub fn asset_version() -> &'static str {
    static VERSION: LazyLock<String> = LazyLock::new(|| {
        let mut hasher = DefaultHasher::new();
        ASSETS.hash(&mut hasher);
        format!("{:016x}", hasher.finish())
    });
    &VERSION
}

async fn asset(axum::extract::Path(name): axum::extract::Path<String>) -> Response {
    let Some((_, content_type, content)) = ASSETS.iter().find(|(n, ..)| *n == name) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    (
        [
            (header::CONTENT_TYPE, *content_type),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        *content,
    )
        .into_response()
}

/// What every full page needs for the header (see templates/base.html).
pub struct Shell {
    pub base: String,
    pub assets: &'static str,
    /// Nav item to highlight: dashboard, explore, remotes, mounts, serves, transfers, settings.
    pub section: &'static str,
    /// Configured remote names (without the colon), for pages that offer a remote picker.
    pub remotes: Vec<String>,
}

impl Shell {
    pub async fn new(app: &App, section: &'static str) -> Self {
        let remotes = app
            .rc
            .call("config/listremotes", json!({}))
            .await
            .ok()
            .and_then(|v| serde_json::from_value(v["remotes"].clone()).ok())
            .unwrap_or_default();
        Self {
            base: app.cfg.base_path.clone(),
            assets: asset_version(),
            section,
            remotes,
        }
    }
}

/// Percent-encode a query value.
pub fn encode(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for b in value.bytes() {
        match b {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'~'
            | b'@'
            | b'/'
            | b':' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn render(template: impl Template) -> Response {
    match template.render() {
        Ok(html) => Html(html).into_response(),
        Err(error) => {
            tracing::error!(%error, "template rendering failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// Ask the page to show a toast and fire client events (see app.js).
pub fn notify(response: &mut Response, ok: bool, message: &str, events: &[&str]) {
    let mut value = json!({"strataToast": {"message": message, "variant": if ok { "success" } else { "error" }}});
    for event in events {
        value[*event] = true.into();
    }
    if let Ok(v) = HeaderValue::from_str(&value.to_string()) {
        response.headers_mut().insert("hx-trigger", v);
    }
}

/// An HTMX action that failed: keep the page as it is and show rclone's message.
pub fn fail(message: &str) -> Response {
    let mut res = StatusCode::NO_CONTENT.into_response();
    res.headers_mut()
        .insert("hx-reswap", HeaderValue::from_static("none"));
    notify(&mut res, false, message, &[]);
    res
}

#[derive(Template)]
#[template(path = "not_found.html")]
struct NotFound {
    shell: Shell,
}

async fn not_found(State(app): State<App>) -> Response {
    let mut res = render(NotFound {
        shell: Shell::new(&app, "").await,
    });
    *res.status_mut() = StatusCode::NOT_FOUND;
    res
}

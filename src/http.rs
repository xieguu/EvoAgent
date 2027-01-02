//! HTTP routing, local-request policy and common response types.
mod assets;
mod control;
mod host;
mod state;
#[cfg(test)]
mod tests;

use crate::{images, members, moltbook, projects::App, room, studio, system};
use axum::{
    extract::{DefaultBodyLimit, Request},
    http::{header, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
pub(crate) use host::WebHost;
use serde_json::{json, Value};
use std::sync::Arc;

#[derive(Debug)]
pub(crate) struct Fault(pub(crate) anyhow::Error);
impl From<anyhow::Error> for Fault {
    fn from(e: anyhow::Error) -> Self {
        Self(e)
    }
}
impl IntoResponse for Fault {
    fn into_response(self) -> Response {
        (
            StatusCode::BAD_REQUEST,
            Json(json!({
                "error":format!("{:#}", self.0)
            })),
        )
            .into_response()
    }
}
pub(crate) type Reply = std::result::Result<Json<Value>, Fault>;
pub(crate) fn ack() -> Reply {
    Ok(Json(json!({"ok":true})))
}

async fn guard(req: Request, next: Next) -> Response {
    let host = req
        .headers()
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .unwrap_or("");
    let local = matches!(host, "127.0.0.1:47831" | "127.0.0.1:47832");
    let origin = req
        .headers()
        .get(header::ORIGIN)
        .and_then(|h| h.to_str().ok());
    let same = origin.is_none_or(|s| s.strip_prefix("http://") == Some(host));
    let api = req.uri().path().starts_with("/api/");
    let marked = req.headers().get("x-evo-request").is_some_and(|v| v == "1");
    if !local || !same || (api && !marked) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let mut res = next.run(req).await;
    let headers = res.headers_mut();
    if api
        && headers
            .get(header::CONTENT_TYPE)
            .is_some_and(|v| v == "application/json")
    {
        headers.insert(
            header::CONTENT_TYPE,
            "application/json; charset=utf-8".parse().unwrap(),
        );
    }
    headers.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    headers.insert("x-frame-options", "DENY".parse().unwrap());
    headers.insert("x-content-type-options", "nosniff".parse().unwrap());
    headers.insert("content-security-policy", "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' blob:; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'".parse().unwrap());
    res
}

pub(crate) fn routes(host: Arc<WebHost>) -> Router {
    assets::routes()
        .route("/api/setup", post(host::setup).get(host::suggestions))
        .route("/api/settings", post(host::save))
        .fallback(host::dispatch)
        .layer(DefaultBodyLimit::max(65536))
        .layer(middleware::from_fn(guard))
        .with_state(host)
}

fn demo_api(app: App) -> Router {
    Router::new()
        .route("/api/demo/state", get(state::read))
        .route("/api/demo/studio", post(studio::command))
        .route("/api/demo/studio/{id}/download", get(studio::download))
        .with_state(app)
}

fn project_api(app: App) -> Router {
    Router::new()
        .route("/api/state", get(state::read))
        .merge(images::routes())
        .route("/api/studio", post(studio::command))
        .route("/api/studio/{id}/download", get(studio::download))
        .route("/api/system", get(system::read))
        .route("/api/room", get(room::get))
        .route("/api/room/{op}", post(room::command))
        .merge(control::routes())
        .route("/api/member", post(members::save))
        .route("/api/model-test", post(members::probe))
        .route("/api/moltbook/posts", get(moltbook::posts))
        .route("/api/moltbook/account", get(moltbook::account))
        .route("/api/moltbook/register", post(moltbook::register))
        .route("/api/moltbook/research", post(moltbook::settings))
        .route("/api/log/{id}", get(state::stream))
        .with_state(app)
}

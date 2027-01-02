//! Only the console pages and explicitly registered static assets are served.
use super::WebHost;
use axum::{
    extract::{Path as RoutePath, State as Shared},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
    Router,
};
use std::sync::Arc;

pub(super) fn routes() -> Router<Arc<WebHost>> {
    Router::new()
        .route("/", get(index))
        .route(
            "/demo",
            get(|| web_file("index.html", "text/html; charset=utf-8")),
        )
        .route(
            "/projects",
            get(|| web_file("setup.html", "text/html; charset=utf-8")),
        )
        .route("/assets/{name}", get(assets))
}

async fn web_file(name: &str, mime: &'static str) -> Response {
    match tokio::fs::read(std::path::Path::new("web").join(name)).await {
        Ok(bytes) => ([(header::CONTENT_TYPE, mime)], bytes).into_response(),
        Err(_) => (
            StatusCode::NOT_FOUND,
            "找不到网页文件，请检查 web 目录并从 EvoAgent 根目录启动。",
        )
            .into_response(),
    }
}

async fn index(Shared(host): Shared<Arc<WebHost>>) -> Response {
    web_file(
        if host.ready().await {
            "index.html"
        } else {
            "setup.html"
        },
        "text/html; charset=utf-8",
    )
    .await
}
async fn assets(RoutePath(name): RoutePath<String>) -> Response {
    let mime = match name.as_str() {
        "images.css" | "studio.css" | "style.css" | "theme.css" | "flow.css" => {
            "text/css; charset=utf-8"
        }
        "images.js" | "studio.js" | "theme.js" | "flow.js" | "icons.js" | "community.js"
        | "api.js" | "app.js" | "models.js" | "room.js" | "system.js" | "setup.js" => {
            "application/javascript; charset=utf-8"
        }
        "art.webp" => "image/webp",
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    web_file(&name, mime).await
}

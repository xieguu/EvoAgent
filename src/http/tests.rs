use super::*;
use crate::projects::Catalog;
use anyhow::Result;
use axum::body::{to_bytes, Body};
use tower::ServiceExt;

fn host(dir: &std::path::Path) -> Result<Arc<WebHost>> {
    let catalog = Catalog::new(dir.join("config.json"), dir.join("legacy"), false)?;
    Ok(Arc::new(WebHost::new(catalog)))
}

#[tokio::test]
async fn local_routes_require_the_right_host_origin_and_api_marker() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let api = routes(host(tmp.path())?);
    let local = "127.0.0.1:47831";
    for (host, origin, marked) in [
        (
            "example.invalid:47831",
            "http://example.invalid:47831",
            true,
        ),
        (local, "http://127.0.0.1:47832", true),
        (local, "http://127.0.0.1:47831", false),
    ] {
        let mut request = Request::get("/api/setup")
            .header(header::HOST, host)
            .header(header::ORIGIN, origin);
        if marked {
            request = request.header("x-evo-request", "1");
        }
        let response = api.clone().oneshot(request.body(Body::empty())?).await?;
        assert_eq!(response.status(), StatusCode::FORBIDDEN);
    }
    for port in [47831, 47832] {
        let request = Request::get("/api/setup")
            .header(header::HOST, format!("127.0.0.1:{port}"))
            .header(header::ORIGIN, format!("http://127.0.0.1:{port}"))
            .header("x-evo-request", "1")
            .body(Body::empty())?;
        let res = api.clone().oneshot(request).await?;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers()[header::CONTENT_TYPE],
            "application/json; charset=utf-8"
        );
        assert_eq!(res.headers()[header::CACHE_CONTROL], "no-store");
    }
    Ok(())
}

#[tokio::test]
async fn both_pages_load_only_registered_assets() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let router = routes(host(tmp.path())?);
    let get = |path: &str| {
        router.clone().oneshot(
            Request::get(path)
                .header(header::HOST, "127.0.0.1:47832")
                .body(Body::empty())
                .unwrap(),
        )
    };
    for path in ["/", "/projects", "/demo"] {
        let response = get(path).await?;
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = to_bytes(response.into_body(), 1024 * 1024).await?;
        let html = std::str::from_utf8(&bytes)?;
        assert!(html.contains(if path == "/demo" {
            "app.js"
        } else {
            "setup.js"
        }));
        for asset in html.split('"').filter(|v| v.starts_with("/assets/")) {
            let res = get(asset).await?;
            assert_eq!(res.status(), StatusCode::OK, "{asset}");
            assert_eq!(res.headers()["x-content-type-options"], "nosniff");
        }
    }
    assert_eq!(
        get("/assets/config.json").await?.status(),
        StatusCode::NOT_FOUND
    );
    Ok(())
}

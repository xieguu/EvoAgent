//! A single active project serves both local ports. Readers hold the lease
//! for the full HTTP request, including asynchronous work and config writes.
use crate::{
    ack, defaults, engine, members, model::App, moltbook, project_api, settings, startup::Catalog,
    state, studio, Fault, Reply,
};
use anyhow::{ensure, Context, Result};
use axum::{
    extract::{Request, State as Shared},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::json;
use std::{fs, path::PathBuf, sync::Arc, time::SystemTime};
use tokio::{
    sync::{Mutex, OnceCell, OwnedMutexGuard, RwLock},
    task::JoinHandle,
};
use tower::ServiceExt;

#[cfg(test)]
mod tests;

const PROJECT: &str = "x-evo-project";

struct Active {
    app: App,
    api: Router,
    token: String,
    dispatch: Arc<Mutex<()>>,
    scheduler: JoinHandle<()>,
}

impl Active {
    fn start(app: App, token: String) -> Self {
        let api = project_api(app.clone());
        let dispatch = Arc::new(Mutex::new(()));
        let scheduler = tokio::spawn(engine::scheduler(app.clone(), dispatch.clone()));
        Self {
            app,
            api,
            token,
            dispatch,
            scheduler,
        }
    }

    async fn idle(&self) -> Result<OwnedMutexGuard<()>> {
        let guard = self.dispatch.clone().lock_owned().await;
        let state = self.app.state.lock().unwrap();
        ensure!(
            !state.jobs.iter().any(|j| j.status == "running"),
            "当前项目还有任务正在运行，请等待任务完成，或在「运行控制」中停止后重试"
        );
        Ok(guard)
    }

    async fn close(self) -> String {
        self.scheduler.abort();
        let _ = self.scheduler.await;
        self.token
    }
}

pub struct WebHost {
    catalog: Arc<Catalog>,
    active: RwLock<Option<Active>>,
    startup_error: RwLock<Option<String>>,
    demo: OnceCell<Router>,
}

impl WebHost {
    pub fn new(catalog: Catalog) -> Self {
        Self {
            catalog: Arc::new(catalog),
            active: RwLock::new(None),
            startup_error: RwLock::new(None),
            demo: OnceCell::new(),
        }
    }

    pub async fn initialize(&self, root: Option<PathBuf>, launch: bool) -> Result<()> {
        let automatic = launch && root.is_none();
        let selected = match root {
            Some(root) => Ok(Some(root)),
            None => self.catalog.initial(),
        };
        let result = match selected {
            Ok(Some(root)) => self.switch(root, None).await,
            Ok(None) => Ok(()),
            Err(e) => Err(e),
        };
        if automatic {
            if let Err(e) = result {
                let message = format!("无法恢复上次的项目，请重新选择。{e:#}");
                eprintln!("{message}");
                *self.startup_error.write().await = Some(message);
            }
            return Ok(());
        }
        result
    }

    pub async fn ready(&self) -> bool {
        self.active.read().await.is_some()
    }

    async fn switch(&self, root: PathBuf, expected: Option<String>) -> Result<()> {
        ensure!(
            root.is_absolute() && root.is_dir(),
            "请填写已存在的项目目录的完整路径"
        );
        let mut active = self.active.write().await;
        let token = active.as_ref().map_or("", |a| a.token.as_str());
        ensure!(
            expected.is_none_or(|v| v == token),
            "其他页面已切换项目，请刷新后重试"
        );
        let _permit = if let Some(old) = active.as_ref() {
            if old.app.root == root.canonicalize()? {
                return Ok(());
            }
            Some(old.idle().await?)
        } else {
            None
        };
        // Keep the original app alive until the replacement is fully usable.
        let catalog = self.catalog.clone();
        let app = tokio::task::spawn_blocking(move || -> Result<App> {
            let app = catalog.open(&root)?;
            if let Err(e) = moltbook::migrate_legacy(&app) {
                eprintln!("Moltbook 账号迁移待处理：{e:#}");
            }
            members::restore_folders(&app)?;
            catalog.remember(&app)?;
            Ok(app)
        })
        .await
        .context("打开项目失败")??;
        if let Some(old) = active.take() {
            old.close().await;
        }
        let token = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)?
            .as_nanos()
            .to_string();
        *active = Some(Active::start(app, token));
        *self.startup_error.write().await = None;
        Ok(())
    }

    // Windows won't move a directory containing an open redb file. Drain
    // requests and stop dispatch before releasing the last database handle.
    async fn save_settings(
        &self,
        headers: HeaderMap,
        input: settings::Settings,
    ) -> Result<Response> {
        let mut slot = self.active.write().await;
        let Some(active) = slot.as_ref() else {
            return Ok(changed());
        };
        if stale(active, &headers) {
            return Ok(changed());
        }
        let app = &active.app;
        if !app.managed || app.config().project_name == input.project_name {
            settings::update(app, input)?;
        } else {
            let _permit = active.idle().await?;
            let (cfg, doc) = settings::prepare(app, input)?;
            let old = app.data.clone();
            let root = app.root.clone();
            let new = members::session::rename_target(app, &cfg.project_name)?;
            ensure!(
                !app.state.lock().unwrap().jobs.iter().any(|j| j
                    .workspace
                    .as_deref()
                    .map(std::path::Path::new)
                    .is_some_and(|p| p.starts_with(&old) && p.join(".git").exists())),
                "项目还有已登记的 Git 工作树，移动会使其路径失效，请先处理工作树"
            );
            let token = slot.take().unwrap().close().await;
            let moved = fs::rename(&old, &new).context("无法移动项目会话目录");
            let result = moved.and_then(|()| {
                let saved = (|| -> Result<App> {
                    let app = Catalog::reopen(&new, &root)?;
                    members::write_json(&new, "config.json", doc)?;
                    *app.live.write().unwrap() = Arc::new(cfg);
                    Ok(app)
                })();
                if let Err(e) = &saved {
                    fs::rename(&new, &old)
                        .with_context(|| format!("保存失败（{e:#}），还原会话目录也失败"))?;
                }
                saved
            });
            match result {
                Ok(app) => {
                    *slot = Some(Active::start(app, token));
                    slot.as_ref().unwrap().app.change(|s| {
                        s.event("已更新项目运行设置");
                        Ok(())
                    })?;
                }
                Err(e) => {
                    let app = Catalog::reopen(&old, &root)
                        .with_context(|| format!("更名失败（{e:#}），原项目无法重新打开"))?;
                    *slot = Some(Active::start(app, token));
                    return Err(e);
                }
            }
        }
        Ok(Json(json!({"ok":true})).into_response())
    }

    async fn demo_api(&self) -> Result<Router> {
        let router = self
            .demo
            .get_or_try_init(|| async {
                let app = App::open_sandbox(self.catalog.data.join("offline"))?;
                let router = Router::new()
                    .route("/api/demo/state", get(state))
                    .route("/api/demo/studio", post(studio::command))
                    .route("/api/demo/studio/{id}/download", get(studio::download))
                    .with_state(app.clone());
                tokio::spawn(engine::scheduler(app, Arc::default()));
                Ok::<_, anyhow::Error>(router)
            })
            .await?;
        Ok(router.clone())
    }
}

#[derive(Deserialize)]
pub struct BindProject {
    project_root: String,
    current: Option<String>,
}

pub async fn suggestions(Shared(host): Shared<Arc<WebHost>>) -> Reply {
    let active = host.active.read().await;
    let mut warnings = host.catalog.warnings.clone();
    if let Some(error) = host.startup_error.read().await.as_ref() {
        warnings.push(error.clone());
    }
    let sessions = host.catalog.known(&mut warnings)?;
    Ok(Json(json!({
        "projects":defaults::Defaults::load().projects,
        "sessions":sessions,
        "current":active.as_ref().map_or("", |a| &a.token),
        "root":active.as_ref().map(|a| &a.app.root),
        "warnings":warnings,
    })))
}

pub async fn setup(Shared(host): Shared<Arc<WebHost>>, Json(input): Json<BindProject>) -> Reply {
    let path = input.project_root.trim();
    let path = path
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .unwrap_or(path);
    let root = PathBuf::from(path);
    // Disconnecting a browser midway must not cancel an in-progress switch.
    tokio::spawn(async move { host.switch(root, input.current).await })
        .await
        .context("切换项目失败")??;
    ack()
}

pub async fn save(
    Shared(host): Shared<Arc<WebHost>>,
    headers: HeaderMap,
    Json(input): Json<settings::Settings>,
) -> Result<Response, Fault> {
    Ok(
        tokio::spawn(async move { host.save_settings(headers, input).await })
            .await
            .context("保存配置失败")??,
    )
}

fn stale(active: &Active, headers: &HeaderMap) -> bool {
    headers
        .get(PROJECT)
        .is_some_and(|token| token != active.token.as_str())
}

fn changed() -> Response {
    (
        StatusCode::CONFLICT,
        Json(json!({"error":"当前项目已切换，请刷新页面", "project_changed":true})),
    )
        .into_response()
}

pub async fn dispatch(Shared(host): Shared<Arc<WebHost>>, request: Request) -> Response {
    if request.uri().path().starts_with("/api/demo/") {
        return match host.demo_api().await {
            Ok(api) => api
                .oneshot(request)
                .await
                .unwrap_or_else(|never| match never {}),
            Err(e) => Fault(e).into_response(),
        };
    }
    let guard = host.active.read().await;
    match guard.as_ref() {
        Some(active) if stale(active, request.headers()) => changed(),
        Some(active) => {
            let mut response = active
                .api
                .clone()
                .oneshot(request)
                .await
                .unwrap_or_else(|never| match never {});
            response
                .headers_mut()
                .insert(PROJECT, active.token.parse().unwrap());
            response
        }
        None => (
            StatusCode::CONFLICT,
            Json(json!({"error":"请先在首页选择要管理的项目目录"})),
        )
            .into_response(),
    }
}

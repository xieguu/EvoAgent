//! Validate configuration, preserve extension fields and move managed sessions.
//! Rename is prepared before closing redb so invalid inputs leave the live app intact.
use super::{files, session, App, Catalog};
use crate::model::Config;
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use serde_json::Value;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub project_name: String,
    codex_path: String,
    claude_path: String,
    max_parallel_tasks: usize,
    task_timeout_secs: u64,
    iteration_interval_secs: Option<u64>,
    research_interval_secs: Option<u64>,
    iteration_goal: String,
    research_query: String,
    research_scope: Option<String>,
    max_calls_per_cycle: Option<u32>,
    max_calls_per_day: Option<u32>,
    daily_reported_usd_limit: Option<f64>,
    allow_cycle_edits: bool,
}
fn prepare(app: &App, v: Settings) -> Result<(Config, Value)> {
    ensure!(
        !v.project_name.trim().is_empty() && v.project_name.chars().count() <= 120,
        "请输入项目名称（最多 120 字）"
    );
    ensure!(
        (1..=32).contains(&v.max_parallel_tasks)
            && v.task_timeout_secs > 0
            && v.task_timeout_secs <= 86400,
        "并发须为 1–32，超时须为 1–86400 秒"
    );
    ensure!(
        v.max_calls_per_day != Some(0)
            && v.max_calls_per_cycle != Some(0)
            && v.daily_reported_usd_limit
                .is_none_or(|x| x.is_finite() && x > 0.0),
        "额度须为正数或留空"
    );
    ensure!(
        matches!(v.research_scope.as_deref(), None | Some("project" | "open")),
        "探索范围无效"
    );
    let text = fs::read_to_string(&app.config_path)?;
    let mut doc: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
    let obj = doc.as_object_mut().context("配置须为 JSON 对象")?;
    obj.extend(serde_json::to_value(v)?.as_object().unwrap().clone());
    let cfg: Config = serde_json::from_value(doc.clone())?;
    ensure!(
        cfg.project_root == app.config().project_root,
        "项目路径已经更改，请重新启动"
    );
    Ok((cfg, doc))
}
pub fn update(app: &App, v: Settings) -> Result<()> {
    let _guard = app.config_lock.lock().unwrap();
    let (cfg, doc) = prepare(app, v)?;
    let dir = app.config_path.parent().context("配置文件目录不存在")?;
    let tmp = files::stage_json(dir, &doc)?;
    let _folders = app.folder_lock.lock().unwrap();
    session::rename_with_config(app, &cfg.project_name, || {
        tmp.persist(&app.config_path)?;
        Ok(())
    })?;
    *app.live.write().unwrap() = Arc::new(cfg);
    record_update(app)
}

fn record_update(app: &App) -> Result<()> {
    app.change(|s| {
        s.event("已更新项目运行设置");
        Ok(())
    })
}

// Keep no App or database handle in the plan. Windows requires closing the
// database before moving its directory.
pub struct Rename {
    old: PathBuf,
    new: PathBuf,
    root: PathBuf,
    config: Config,
    document: Value,
}

// A rejected move can still have a healthy, reopened original project. The
// caller must resume that project before reporting the failure to the browser.
pub struct Reopened {
    pub app: App,
    pub saved: Result<()>,
}

impl Rename {
    pub fn prepare(app: &App, input: Settings) -> Result<Self> {
        ensure!(app.managed, "只能移动托管项目的会话目录");
        let (config, document) = prepare(app, input)?;
        let old = app.data.clone();
        let new = session::rename_target(app, &config.project_name)?;
        let in_use = app
            .state
            .lock()
            .unwrap()
            .jobs
            .iter()
            .filter_map(|j| j.workspace.as_deref().map(Path::new))
            .any(|path| path.starts_with(&old) && path.join(".git").exists());
        ensure!(
            !in_use,
            "项目还有已登记的 Git 工作树，移动会使其路径失效，请先处理工作树"
        );
        Ok(Self {
            old,
            new,
            root: app.root.clone(),
            config,
            document,
        })
    }

    pub fn execute(self) -> Result<Reopened> {
        let Self {
            old,
            new,
            root,
            config,
            document,
        } = self;
        let result = fs::rename(&old, &new)
            .context("无法移动项目会话目录")
            .and_then(|()| {
                let saved = (|| -> Result<App> {
                    let app = Catalog::reopen(&new, &root)?;
                    files::write_json(&new, "config.json", document)?;
                    *app.live.write().unwrap() = Arc::new(config);
                    Ok(app)
                })();
                if let Err(err) = &saved {
                    fs::rename(&new, &old)
                        .with_context(|| format!("保存失败（{err:#}），还原会话目录也失败"))?;
                }
                saved
            });
        match result {
            Ok(app) => Ok(Reopened {
                saved: record_update(&app),
                app,
            }),
            Err(err) => {
                let app = Catalog::reopen(&old, &root)
                    .with_context(|| format!("更名失败（{err:#}），原项目无法重新打开"))?;
                Ok(Reopened {
                    app,
                    saved: Err(err),
                })
            }
        }
    }
}

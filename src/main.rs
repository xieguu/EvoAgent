mod engine;
mod moltbook;
mod schedule;
mod startup;
mod model;
mod process;

use anyhow::{ensure, Context, Result};
use axum::{extract::{DefaultBodyLimit, Path as RoutePath, Query, Request, State as Shared}, http::{header, StatusCode},
    middleware::{
        self,
        Next
    }, response::{
        IntoResponse,
        Response
    }, routing::{
        get,
        post
    }, Json, Router
};
use model::*;
use std::sync::{Arc, Mutex, OnceLock};
use tower::ServiceExt;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{env, fs, io::{Read, Seek, SeekFrom}, path::PathBuf};

#[derive(Debug)] struct Fault(anyhow::Error);
impl From<anyhow::Error> for Fault {fn from(e:anyhow::Error)->Self {Self(e)}}
impl IntoResponse for Fault {
    fn into_response(self)->Response {
        (StatusCode::BAD_REQUEST, Json(json!({
            "error":format!("{:#}", self.0)
        }))).into_response()
    }
}
type Reply=std::result::Result<Json<Value>, Fault>;
fn ack()->Reply {Ok(Json(json!({"ok":true})))}

async fn guard(req:Request, next:Next)->Response {
    let host=req.headers().get(header::HOST).and_then(|h|h.to_str().ok()).unwrap_or("");
    let local=host=="127.0.0.1:47831";
    let origin=req.headers().get(header::ORIGIN).and_then(|h|h.to_str().ok());
    let same=origin.is_none_or(|s|s=="http://127.0.0.1:47831");
    let api=req.uri().path().starts_with("/api/");
    let marked=req.headers().get("x-evo-request").is_some_and(|v|v=="1");
    if !local || !same || (api && !marked) {
        return StatusCode::FORBIDDEN.into_response()
    }
    let mut res=next.run(req).await;
    let headers=res.headers_mut();
    if api && headers.get(header::CONTENT_TYPE).is_some_and(|v|v=="application/json") {
        headers.insert(header::CONTENT_TYPE,"application/json; charset=utf-8".parse().unwrap());
    }
    headers.insert(header::CACHE_CONTROL, "no-store".parse().unwrap());
    headers.insert("x-frame-options", "DENY".parse().unwrap());
    headers.insert("x-content-type-options", "nosniff".parse().unwrap());
    headers.insert("content-security-policy", "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'".parse().unwrap());
    res
}
struct WebHost {
    config: PathBuf,
    data: PathBuf,
    api: OnceLock<Router>,
    initializing: Mutex<()>,
}

impl WebHost {
    fn initialize(&self, root: Option<&std::path::Path>) -> Result<()> {
        let _guard = self.initializing.lock().unwrap();
        ensure!(self.api.get().is_none(), "项目已启动，请刷新打开控制台");
        let app = startup::open_project(&self.config, self.data.clone(), root)?;
        if let Err(e) = moltbook::migrate_legacy(&app) { eprintln!("Moltbook 账号迁移待处理：{e:#}"); }
        let router = project_api(app.clone());
        self.api.set(router).map_err(|_| anyhow::anyhow!("项目已启动"))?;
        tokio::spawn(engine::scheduler(app));
        Ok(())
    }
}

async fn web_file(name: &str, mime: &'static str) -> Response {
    match tokio::fs::read(std::path::Path::new("web").join(name)).await {
        Ok(bytes) => ([(header::CONTENT_TYPE, mime)], bytes).into_response(),
        Err(_) => (StatusCode::NOT_FOUND, "找不到网页文件，请完整解压项目包并从 EvoAgent 目录启动。").into_response(),
    }
}

async fn index(Shared(host): Shared<Arc<WebHost>>) -> Response {
    web_file(if host.api.get().is_some() { "index.html" } else { "setup.html" }, "text/html; charset=utf-8").await
}
async fn assets(RoutePath(name): RoutePath<String>) -> Response {
    let mime = match name.as_str() {
        "style.css" => "text/css; charset=utf-8",
        "icons.js" | "community.js" | "app.js" | "setup.js" => "application/javascript; charset=utf-8",
        "art.webp" => "image/webp",
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    web_file(&name, mime).await
}

#[derive(Deserialize)]
struct BindProject { project_root: String }

async fn setup(Shared(host): Shared<Arc<WebHost>>, Json(input): Json<BindProject>) -> Reply {
    let path = input.project_root.trim();
    let path = path.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(path);
    let root = PathBuf::from(path);
    tokio::task::spawn_blocking(move || host.initialize(Some(&root))).await.context("无法启动项目")??;
    ack()
}

async fn dispatch(Shared(host): Shared<Arc<WebHost>>, request: Request) -> Response {
    match host.api.get() {
        Some(api) => api.clone().oneshot(request).await.unwrap_or_else(|never| match never {}),
        None => (StatusCode::CONFLICT, Json(json!({"error":"请先在首页选择要管理的项目目录"}))).into_response(),
    }
}
#[derive(Deserialize)]struct StateQuery {revision:Option<u64>}
async fn state(Shared(app):Shared<App>, Query(q):Query<StateQuery>)->Response {
    if q.revision.is_some_and(|n|n==app.state.lock().unwrap().revision) {
        return StatusCode::NO_CONTENT.into_response()
    }
    let cfg=&app.cfg;
    Json(json!({
        "state":app.snapshot(),
        "project":cfg.project_name,
        "root":app.root,
        "settings":{
            "endpoint":cfg.api_endpoint, "model":cfg.api_model, "codex":process::resolve(cfg, Actor::Codex).is_ok(),
            "claude":process::resolve(cfg, Actor::Claude).is_ok(), "lead_ready":cfg.api_ready().is_ok(),
            "iteration_interval_secs":cfg.iteration_interval_secs, "research_interval_secs":cfg.research_interval_secs,
            "research_scope":cfg.research_scope, "research_query":cfg.research_query, "iteration_goal":cfg.iteration_goal,
            "max_parallel_tasks":cfg.max_parallel_tasks, "cycle_cap":cfg.max_calls_per_cycle, "day_cap":cfg.max_calls_per_day, "timeout":cfg.task_timeout_secs, "cycle_edits":cfg.allow_cycle_edits, "daily_reported_usd_limit":cfg.daily_reported_usd_limit
        }})).into_response()
}
#[derive(Deserialize)]struct SendMsg {message:String, #[serde(default)]edit:bool}
async fn send(Shared(app):Shared<App>, Json(req):Json<SendMsg>)->Reply {
    let id=app.change(|s| {
        let(m, text)=address(&req.message, &s.team)?;let m=m.clone();
        if m.engine==Actor::Lead {
            app.cfg.api_ready()?
        }else {
            process::resolve(&app.cfg, m.engine)?;
        }
        Ok(s.job(&m, text, "direct", None, None, req.edit, None))
    })?;Ok(Json(json!({"id":id})))
}
#[derive(Deserialize)]struct MemberInput {id:Option<String>, name:String, engine:Option<Actor>, position:Option<String>, stage:Option<u16>}
async fn member(Shared(app):Shared<App>, Json(req):Json<MemberInput>)->Reply {
    app.change(|s| {
        let id=req.id.as_deref().unwrap_or("");let name=req.name.trim();
        validate_name(name, &s.team, id)?;
        let position = req.position.as_deref().map(str::trim);
        if let Some(title) = position {
            ensure!(!title.is_empty() && title.chars().count() <= 80 && !title.chars().any(char::is_control),
                "职位须为 1–80 个字符，不能包含控制字符");
        }
        if let Some(stage) = req.stage { ensure!((1..=999).contains(&stage), "执行顺序须为 1–999 的整数"); }
        if let Some(id)=&req.id {
            let m=s.team.iter_mut().find(|m|&m.id==id).context("成员不存在")?;
            if let Some(engine) = req.engine {
                ensure!((engine == Actor::Lead) == (m.engine == Actor::Lead), "统筹成员与 CLI 执行成员不可互换");
                m.engine = engine;
            }
            let old=std::mem::replace(&mut m.name, name.into());
            if let Some(title) = position { m.position = title.into(); }
            if let Some(stage) = req.stage { m.stage = stage; }
            s.event(format!("已更新成员 {old}（{name}）的设置"));
        }else {
            let engine=req.engine.context("请选择执行器")?;
            ensure!(engine!=Actor::Lead, "每个项目只使用一个统筹模型");
            let id=format!("member-{}", s.id());
            s.team.push(Member {
                id,
                name:name.into(),
                position:position.unwrap_or("项目成员").into(),
                stage:req.stage.unwrap_or(1),
                engine
            });
            s.event(format!("已添加成员 {name}"));
        }
        Ok(())
    })?;ack()
}
#[derive(Deserialize)]struct Action {action:String, id:Option<u64>}
async fn control(Shared(app):Shared<App>, Json(req):Json<Action>)->Reply {
    app.change(|s| {match req.action.as_str() {
            "resume"=> {
                ensure!(!s.jobs.iter().any(|j|j.status=="running" && j.cancel), "正在终止当前任务");
                s.mode="ready".into();
            }
            "pause"=>s.mode=if s.jobs.iter().any(|j|j.status=="running") {
                "pausing"
            }else {
                "paused"
            }.into(),
            "stop"=> {
                s.mode="stopped".into();
                for j in &mut s.jobs {
                    if j.status=="running" {
                        j.cancel=true;
                    }
                }
            }
            "auto_on"=> {ensure!(!s.jobs.iter().any(|j|j.status=="running" && j.cancel), "正在终止当前任务");app.cfg.cycle_ready()?;s.auto=true;s.mode="ready".into();}
            "auto_off"=>s.auto=false,
            "iteration"|"research"=> {
                ensure!(s.mode=="ready", "请先恢复调度器");
                ensure!(req.action != "iteration" || !s.iteration_quiet_hours.as_ref().is_some_and(schedule::QuietHours::active),
                    "当前为每日非迭代时段，可在结束后启动迭代");
                engine::new_cycle(s, &app, &req.action)?;
            }
            "end_cycle"=> {
                let id=s.current().context("当前没有周期")?.id;
                for j in s.jobs.iter_mut().filter(|j|j.cycle==Some(id)) {
                    if j.status=="running" {
                        j.cancel=true;
                    }else if j.status=="queued" {
                        j.status="cancelled".into();
                        j.ended=Some(now());
                    }
                }
                let c=s.cycles.last_mut().unwrap();
                c.ended=Some(now());
                c.status="cancelled".into();
                s.auto=false;
                s.mode="paused".into();
            }
            "retry"=> {let id=req.id.context("缺少任务 ID")?;let old=s.get(id)?.clone();
                ensure!(matches!(old.status.as_str(), "failed"|"interrupted"|"cancelled"), "仅可重试失败或中断的任务");
                if let Some(c)=old.cycle {
                    ensure!(s.current().is_some_and(|v|v.id==c), "周期已经关闭");
                }
                let m=Member { id:old.member_id.clone(), name:old.addressed_as.clone(), engine:old.actor,
                    position:old.position.clone(), stage:old.stage };
                s.get_mut(id)?.status="superseded".into();
                let new_id=s.job(&m, old.prompt, &old.role, old.parent, old.cycle, old.edit, old.workspace);
                // A retry must run before any dependent summary or later sibling.
                let replacement=s.jobs.pop().unwrap();
                let pos=s.jobs.iter().position(|j|j.id==id).unwrap()+1;
                s.jobs.insert(pos, replacement);
                s.event(format!("任务 #{new_id} 重试 #{id}"));
            }
            _=>anyhow::bail!("未知控制操作"),
        }s.event(format!("操作员：{}", req.action));Ok(())})?;ack()
}
#[derive(Deserialize)]
struct ScheduleInput { hours: Option<schedule::QuietHours> }
async fn save_hours(Shared(app): Shared<App>, Json(input): Json<ScheduleInput>) -> Reply {
    if let Some(hours) = &input.hours { hours.validate()?; }
    app.change(|s| {
        s.iteration_quiet_hours = input.hours;
        s.event("已更新每日非迭代时段");
        Ok(())
    })?;
    ack()
}

#[derive(Deserialize)]struct Note {text:String}
async fn memory(Shared(app):Shared<App>, Json(req):Json<Note>)->Reply {
    let text=req.text.trim();
    if text.is_empty() || text.chars().count()>12000 {
        return Err(Fault(anyhow::anyhow!("核心记忆需为 1–12000 字符")))
    }
    app.change(|s| {
        s.memory("core", text.into(), "操作员", None, None, "人工确认");
        s.event("核心记忆已保存新版本");
        Ok(())
    })?;
    ack()
}
async fn stream(Shared(app):Shared<App>, RoutePath(id):RoutePath<u64>)->Reply {
    let exists=app.state.lock().unwrap().jobs.iter().any(|j|j.id==id);
    if !exists {
        return Err(Fault(anyhow::anyhow!("任务不存在")))
    }
    let path=app.data.join("logs").join(format!("{id}.jsonl"));
    let mut events=Vec::new();
    if path.exists() {
        let mut file=fs::File::open(path).context("打开日志失败")?;
        let size=file.metadata().context("读取文件状态失败")?.len();
        file.seek(SeekFrom::Start(size.saturating_sub(48000))).context("日志定位失败")?;
        let mut bytes=Vec::new();
        file.read_to_end(&mut bytes).context("读取日志失败")?;
        for line in String::from_utf8_lossy(&bytes).lines() {
            if let Ok(v)=serde_json::from_str::<Value>(line) {
                events.push(v);
            }
        }
    }
    Ok(Json(json!({"events":events})))
}
fn project_api(app: App) -> Router {
    Router::new().route("/api/state", get(state))
    .route("/api/messages", post(send)).route("/api/member", post(member)).route("/api/control", post(control))
    .route("/api/schedule", post(save_hours))
    .route("/api/moltbook/posts", get(moltbook::posts))
    .route("/api/moltbook/account", get(moltbook::account))
    .route("/api/moltbook/register", post(moltbook::register))
    .route("/api/moltbook/research", post(moltbook::settings))
    .route("/api/memory", post(memory)).route("/api/log/{id}", get(stream)).with_state(app)
}

async fn serve(launch: bool) -> Result<()> {
    let config = env::var_os("EVO_CONFIG").map(PathBuf::from).unwrap_or_else(|| "config.json".into());
    let root = env::var_os("EVO_START_ROOT").filter(|_| launch).map(std::path::absolute).transpose()?;
    let data = env::var_os("EVO_DATA_DIR").map(PathBuf::from)
        .or_else(|| env::var_os("LOCALAPPDATA").map(|s| PathBuf::from(s).join("EvoAgent")))
        .unwrap_or_else(|| "evo-data".into());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:47831").await
        .context("端口 47831 已被占用。如果 EvoAgent 已经启动，请打开 http://127.0.0.1:47831/")?;
    let host = Arc::new(WebHost { config, data, api: OnceLock::new(), initializing: Mutex::new(()) });
    if host.config.try_exists()? || root.is_some() || !launch {
        host.initialize(root.as_deref())?;
    }
    let router = Router::new().route("/", get(index)).route("/assets/{name}", get(assets))
        .route("/api/setup", post(setup)).fallback(dispatch)
        .layer(DefaultBodyLimit::max(65536)).layer(middleware::from_fn(guard)).with_state(host);
    println!("EvoAgent  http://127.0.0.1:47831");
    #[cfg(windows)]
    if launch && env::var_os("EVO_START_BROWSER").is_some() {
        startup::open_browser();
    }
    axum::serve(listener, router).await?;
    Ok(())
}
fn main() {
    let argument = env::args_os().nth(1);
    if argument.as_deref() == Some(std::ffi::OsStr::new("--agent-host")) {
        std::process::exit(match process::host() {
            Ok(n)=>n,
            Err(e)=> {
                eprintln!("{e:#}");
                1
            }
        });
    }
    let launch = argument.as_deref() == Some(std::ffi::OsStr::new("--launch"));
    let result = tokio::runtime::Runtime::new()
        .map_err(anyhow::Error::from)
        .and_then(|runtime| runtime.block_on(serve(launch)));
    if let Err(e) = result {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}

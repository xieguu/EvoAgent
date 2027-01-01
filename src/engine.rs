use crate::{model::*, process, prompts, studio};
use anyhow::{bail, ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::VecDeque, fs::OpenOptions, io::Write, path::PathBuf, process::Stdio, time::Duration};
use tokio::{task::JoinSet, io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader}, sync::mpsc, time::{sleep, timeout}};

#[derive(Default)]
pub(crate) struct Outcome {
    pub text:String,
    pub dispatch:Vec<String>,
    pub roster:Vec<Member>,
    pub usage:Usage,
    pub exit:Option<i32>,
    pub changes:String,
}
#[derive(Deserialize)] struct Plan {reply:String, #[serde(default)] assignments:Vec<String>}
fn latest_context(s:&State)->String {
    let mut parts=Vec::new();
    for (kind, n) in [("core", 1), ("iteration", 2), ("exploration", 2)] {
        for m in s.memories.iter().rev().filter(|m|m.kind==kind).take(n) {
            parts.push(format!("[{} / {}] {}", kind, m.verification, clip(&m.text, 1800)));
        }
    }
    parts.join("\n")
}
pub(crate) fn usage(v:&Value)->Usage {
    let u=&v["usage"];
    Usage {
        input:u["prompt_tokens"].as_u64().or(u["input_tokens"].as_u64()),
        output:u["completion_tokens"].as_u64().or(u["output_tokens"].as_u64()),
        cached:u["prompt_tokens_details"]["cached_tokens"].as_u64().or(u["input_tokens_details"]["cached_tokens"].as_u64()).or(u["cached_input_tokens"].as_u64()).or(u["cache_read_input_tokens"].as_u64()),
        reasoning:u["completion_tokens_details"]["reasoning_tokens"].as_u64().or(u["output_tokens_details"]["reasoning_tokens"].as_u64()).or(u["reasoning_output_tokens"].as_u64()),
        usd:v["total_cost_usd"].as_f64().or(u["cost_usd"].as_f64()), model:v["model"].as_str().map(String::from)
    }
}
async fn github_sources(app:&App)->Result<Vec<Value>> {
    let cfg=&app.config();
    let response=app.http.get("https://api.github.com/search/repositories")
    .query(&[("q", cfg.research_query.as_str()), ("per_page", "4"), ("sort", "updated")]).send().await?.error_for_status()?;
    let value:Value=response.json().await?;
    let items=value["items"].as_array().context("GitHub 未返回检索结果")?;
    let sources:Vec<Value>=items.iter().map(|r|json!({
        "title":r["full_name"],
        "owner":r["owner"]["login"],
        "url":r["html_url"],
        "description":r["description"],
        "updated":r["updated_at"],
        "type":"GitHub 仓库元数据",
        "verification":"未交叉验证"
    })).collect();
    Ok(sources)
}

async fn research(app: &App, include_forum: bool) -> Result<(String, String)> {
    let (sources, errors, origin) = if include_forum {
        let cfg=app.config();
        let (github, forum) = tokio::join!(github_sources(app), crate::moltbook::search(app, &cfg.research_query));
        let mut sources = Vec::new();
        let mut errors = Vec::new();
        let mut origins = Vec::new();
        for (name, result) in [("GitHub", github), ("Moltbook", forum)] {
            match result {
                Ok(items) => { origins.push(name); sources.extend(items); }
                Err(e) => errors.push(format!("{name}：{e}")),
            }
        }
        ensure!(!origins.is_empty(), "检索失败：{}", errors.join("；"));
        (sources, errors, origins.join(" + "))
    } else { (github_sources(app).await?, Vec::new(), "GitHub Search".into()) };
    let evidence = json!({"query":app.config().research_query, "scope":app.config().research_scope,
        "retrieved":now(), "sources":sources, "errors":errors});
    Ok((serde_json::to_string_pretty(&evidence)?, origin))
}
async fn coordinate(app:&App, job:&Job)->Result<Outcome> {
    process::ready(&app.config(),job.actor,&job.profile)?;
    let state=app.snapshot();
    let members:Vec<_>=state.team.iter().filter(|m|m.id!=LEAD_ID).map(|m|format!("{}（职位：{}，执行顺序：{}，执行器：{:?}）", mention(&m.name), m.position, m.stage, m.engine)).collect();
    let mut evidence=None;
    if job.role=="research" {
        let (sources, origin) = research(app, state.moltbook_research).await?;
        app.change(|s| {
            s.memory("exploration", sources.clone(), &origin, Some(job.id), job.cycle, "原始元数据，未交叉验证");
            Ok(())
        })?;
        evidence=Some(sources);
    }
    let workspace=job.workspace.as_ref().map(PathBuf::from).unwrap_or_else(||app.root.clone());
    let git_status=process::git(&workspace, &["status", "--short", "--branch"]).await.unwrap_or_else(|_|"无可用的 Git 状态".into());
    let files=process::git(&workspace, &["ls-files"]).await.unwrap_or_default();
    let diff=if matches!(job.role.as_str(), "summary"|"review") {
        process::git(&workspace, &["diff", "--no-ext-diff", "--no-textconv", "--unified=2", "HEAD", "--"]).await.unwrap_or_default()
    } else {String::new()};
    let related:Vec<_>=state.jobs.iter().filter(|j| j.id!=job.id && ((job.cycle.is_some() && j.cycle==job.cycle)||(job.parent.is_some() && (j.parent==job.parent || Some(j.id)==job.parent))))
    .rev().take(34).map(|j|json!({
        "task":j.id,
        "from":j.addressed_as, "assignment":clip(&j.prompt,1000), "exit_code":j.exit_code,
        "position":j.position, "stage":j.stage, "status":j.status,
        "result":clip(&j.output, 2400),
        "changes":clip(&j.changes, 1200), "workspace":j.workspace,
        "error":j.error
    })).collect();
    let system=prompts::coordinator(job,&members.join("、"));
    if job.lookup!=crate::online::Source::Off {
        evidence=Some(crate::online::collect(app,job).await?);
    }
    let payload=json!({
        "model":job.profile.model,
        "messages":[{
            "role":"system",
            "content":system
        }, {
            "role":"user",
            "content":serde_json::to_string(&json!({
                "request":job.prompt,
                "original_goal":prompts::original_goal(&state,job),
                "prompt_version":prompts::VERSION,
                "role":job.role,
                "project":app.config().project_name,
                "memory":latest_context(&state),
                "repository_status":clip(&git_status, 1400),
                "tracked_files":clip(&files, 2600),
                "tracked_diff_excerpt":clip(&diff, 9000),
                "prior_results":related,
                "sources":evidence,
                "can_edit_isolated_worktree":job.edit
            }))?
        }],
        "stream":false
    });
    let mut out=if job.actor==Actor::Api {
        let (text,usage)=crate::curl::chat(app,&job.profile,&payload["messages"]).await?;
        Outcome {text,usage,..Default::default()}
    } else {
        let text=format!("{}\n{}",system,payload["messages"][1]["content"].as_str().unwrap_or(""));
        let isolated=tempfile::tempdir()?;
        let root=if job.actor==Actor::Agy {isolated.path()} else {workspace.as_path()};
        run_cli_at(app,job,text,root,false).await?
    };
    out.roster=state.team.clone();
    let content=out.text.clone();
    let text=content.trim().strip_prefix("```json").unwrap_or(content.trim()).trim_end_matches("```").trim();
    match serde_json::from_str::<Plan>(text) {
        Ok(plan)=> {out.text=clip(&plan.reply, 24000);out.dispatch=plan.assignments;}
        Err(_)=> {out.text=clip(&content, 24000);}
    }
    Ok(out)
}
fn stream_event(actor:Actor, v:&Value, out:&mut Outcome)->String {
    let ty=v["type"].as_str().unwrap_or("event");
    match (actor, ty) {
        (Actor::Codex, "item.completed") if v["item"]["type"]=="agent_message"=> {
            let txt=v["item"]["text"].as_str().unwrap_or("");
            out.text=clip(txt, 24000);
            return clip(txt, 1800)
        }
        (Actor::Codex, "turn.completed")=>out.usage=usage(v),
        (Actor::Claude, "system")=>out.usage.model=v["model"].as_str().map(String::from),
        (Actor::Claude, "result")=> {
            let model=out.usage.model.take();
            out.usage=usage(v);
            out.usage.model=out.usage.model.take().or(model);
            // Claude reports uncached input separately from reads and cache creation.
            if let Some(input)=out.usage.input {
                out.usage.input=Some(input.saturating_add(out.usage.cached.unwrap_or(0)).saturating_add(v["usage"]["cache_creation_input_tokens"].as_u64().unwrap_or(0)))
            }
            out.text=clip(v["result"].as_str().unwrap_or(""), 24000);
            return clip(&out.text, 1800)
        }
        _=> {}
    }
    let label=v["item"]["type"].as_str().or(v["subtype"].as_str()).unwrap_or("");
    format!("{ty} {label}")
}
async fn read_stream<R:AsyncRead+Unpin>(reader:R, kind:&'static str, tx:mpsc::Sender<(&'static str, String)>) {
    let mut lines=BufReader::new(reader).lines();
    while let Ok(Some(line))=lines.next_line().await {
        if tx.send((kind, line)).await.is_err() {
            break
        }
    }
}
async fn verify_tree(app:&App,path:&std::path::Path)->Result<()> {
    let dir=path.canonicalize()?;
    let base=app.data.join("worktrees");
    ensure!(base.canonicalize()?==base && dir==path && dir.parent()==Some(base.as_path()), "隔离工作树路径异常，拒绝写入");
    let name=dir.file_name().and_then(|n|n.to_str()).context("工作树名称异常")?;
    ensure!(name.starts_with("task-") && process::git(&dir,&["branch","--show-current"]).await?.trim()==format!("evo/{name}"),
        "工作树分支发生变化，请核对任务记录");
    Ok(())
}
async fn prepare_workspace(app:&App, job:&Job)->Result<PathBuf> {
    if let Some(w)=&job.workspace {
        let p=PathBuf::from(w);
        ensure!(p.is_dir(), "工作树已移走，请检查任务记录");
        if job.edit { verify_tree(app,&p).await?; }
        return Ok(p)
    }
    if !job.edit {return Ok(app.root.clone())}
    let group=worktree_group(job);
    let base=app.data.join("worktrees");
    std::fs::create_dir_all(&base)?;
    ensure!(base.canonicalize()?==base,"工作树目录不能是链接");
    let path=base.join(format!("task-{group}"));
    let branch=format!("evo/task-{group}");
    if path.exists() {
        ensure!(process::git(&path, &["branch", "--show-current"]).await?.trim()==branch, "同名工作目录不属于预期分支");
    }else {
        let raw=path.to_str().context("无效的工作树路径")?;
        // Git for Windows expects a DOS drive path for an absolute path argument.
        #[cfg(windows)]
        let raw=raw.strip_prefix(r"\\?\").filter(|v|v.as_bytes().get(1)==Some(&b':')).unwrap_or(raw);
        process::git(&app.root, &["worktree", "add", "-b", &branch, raw, "HEAD"]).await
            .context("无法创建独立工作树。请确认 Git 已安装、项目已有一次提交，且数据目录可写")?;
    }
    verify_tree(app,&path).await?;
    app.change(|s| {
        let w=path.to_string_lossy().into_owned();
        s.get_mut(job.id)?.workspace=Some(w.clone());
        if job.separate_tree {return Ok(())}
        if let Some(id)=job.cycle {
            if let Some(c)=s.cycles.iter_mut().find(|c|c.id==id) {
                c.workspace=Some(w.clone());
            }
        }
        // Later read-only review jobs for the same plan see the actual worktree.
        for j in &mut s.jobs {
            if j.status=="queued" && !j.separate_tree && ((job.cycle.is_some() && j.cycle==job.cycle)||(job.parent.is_some() && j.parent==job.parent)) {
                j.workspace=Some(w.clone());
            }
        }
        Ok(())})?;
    Ok(path)
}
fn handoff(s: &State, job: &Job) -> String {
    if job.role != "worker" || job.parent.is_none() { return String::new(); }
    let mut notes = Vec::new();
    for prior in s.jobs.iter().filter(|j| j.parent == job.parent && j.role == "worker"
            && j.stage < job.stage && j.status != "superseded") {
        notes.push(format!("#{} {}（{}，{}）：{}", prior.id, prior.addressed_as, prior.position,
            prior.status, clip(if prior.error.is_empty() { &prior.output } else { &prior.error }, 1200)));
        if let Some(w)=&prior.workspace {
            notes.push(format!("工作树 {}，独立结果未自动合并。{}",w,clip(&prior.changes,800)));
        }
    }
    if notes.is_empty() { String::new() }
    else { format!("\n前序成员的结果（仅供核验）：\n{}", notes.join("\n")) }
}

fn write_allowed(app:&App,s:&State,job:&Job)->bool{
    job.edit && !job.cancel && if job.cycle.is_some(){
        app.config().allow_cycle_edits
    }else{s.room.policy.permission!=crate::room::Permission::Read}
}
pub(crate) fn check_api_write(app:&App,id:u64)->Result<()>{
    let s=app.state.lock().unwrap();
    let j=s.get(id)?;
    ensure!(j.status=="running" && j.actor==Actor::Api && j.api_write && s.room.policy.curl_write && write_allowed(app,&s,j),
            "API 编辑权限已关闭或任务已停止");
    Ok(())
}

fn cycle_calls(s:&State,cycle:u64)->u64{
    s.jobs.iter().filter(|j|j.cycle==Some(cycle) && j.started.is_some()).map(|j|1+u64::from(j.extra_calls)).sum()
}

// Tool requests share the same quotas as a first model call. Record the last
// confirmed usage even if the next step has to be refused.
pub(crate) fn reserve_api_step(app:&App,id:u64,previous:&Usage)->Result<()> {
    let reason=app.change(|s|{
        let cfg=app.config();
        let j=s.get_mut(id)?;
        j.usage=previous.clone();
        let cycle=j.cycle;
        if s.day!=now()/86400 {s.day=now()/86400;s.daily=0;}
        let stop=if s.get(id)?.cancel || s.mode=="stopped" {Some("任务已停止")}
            else if cfg.max_calls_per_day.is_some_and(|n|s.daily>=n)
              || cycle.is_some_and(|c|cfg.max_calls_per_cycle.is_some_and(|n|cycle_calls(s,c)>=u64::from(n))) {
                Some("工具调用已达到派单上限")
            }else if let Some(cap)=cfg.daily_reported_usd_limit{
                let amount:Option<f64>=s.jobs.iter().filter(|j| !studio::local(j) && (j.id==id || j.started.is_some_and(|t|t/86400==s.day)))
                    .map(|j|j.usage.usd).sum();
                if amount.is_none_or(|v|v>=cap){Some("费用待报告或达到当日上限")}else{None}
            }else{None};
        if let Some(msg)=stop{
            if s.mode!="stopped"{s.mode="paused".into()}
            s.event(msg);return Ok(Some(msg))
        }
        s.daily=s.daily.saturating_add(1);
        let j=s.get_mut(id)?;
        j.extra_calls+=1;
        // An interrupted request has no confirmed price until its response arrives.
        j.usage.usd=None;
        Ok(None)
    })?;
    if let Some(reason)=reason{bail!("{reason}")}
    Ok(())
}

async fn run_cli(app:&App, job:&Job)->Result<Outcome> {
    let isolated=tempfile::tempdir()?;
    let probe=job.role=="probe";
    let chat=matches!(job.role.as_str(),"discussion"|"report");
    let task=job.role=="room_task";
    let history=crate::room::context(&app.state.lock().unwrap(),job);
    let evidence=crate::online::collect(app,job).await?;
    let mut request=job.prompt.clone();
    if let Some(d)=&job.delivery{
        if d.passes>1{
            request.push_str(&format!("\n这是第 {} / {} 轮。结合前面发言补充新内容，最后一轮给出结论。每轮直接给出本轮内容，等待和投递由本机处理。",d.pass,d.passes));
        }
        if d.due>0{request.push_str("\n由本机调度器负责准时投递。现在请直接撰写完整的最终总结，忽略原文中的等待要求。不要只回复确认或承诺。");}
    }
    if chat || probe {
        let msg=if probe{job.prompt.clone()}else{format!("{history}{request}")};
        let system=prompts::dialogue(&job.role);
        if job.actor==Actor::Api{
            if !evidence.is_empty(){
                let (text,usage)=crate::curl::sourced(app,job,system,&msg,&evidence).await?;
                return Ok(Outcome{text,usage,..Default::default()})
            }
            let messages=if probe{json!([{"role":"user","content":msg}])}else{
                json!([{"role":"system","content":system},{"role":"user","content":msg}])
            };
            let (text,usage)=crate::curl::chat(app,&job.profile,&messages).await?;
            return Ok(Outcome{text,usage,..Default::default()})
        }
        let input=if probe{msg}else{format!("{system}\n{msg}\n{evidence}")};
        return run_cli_at(app,job,input,isolated.path(),false).await
    }
    if job.edit{
        ensure!(write_allowed(app,&app.state.lock().unwrap(),job),"编辑权限已撤销，未执行写入");
        if job.actor==Actor::Api{check_api_write(app,job.id)?;}
    }
    let root=prepare_workspace(app,job).await?;
    let prior = handoff(&app.state.lock().unwrap(), job);
    let mut text=if task {format!("{history}当前任务：\n{request}")}
        else {prompts::worker(job,&prior)};
    if !evidence.is_empty(){
        if job.actor==Actor::Api && !job.edit && !job.api_read {
            let (text,usage)=crate::curl::sourced(app,job,"直接回答任务，按来源编号引用。",&text,&evidence).await?;
            return Ok(Outcome{text,usage,..Default::default()})
        }
        text.push_str(&format!("\n{evidence}"));
    }
    if job.api_read {
        let (text,usage)=crate::api_tools::run(app,job,&root,&text).await?;
        return Ok(Outcome{text,usage,..Default::default()})
    }
    if job.edit{
        text.push_str("\n只在当前独立工作树内完成任务，不推送、部署、访问凭据或安装依赖。如实说明改动和验证结果。");
    }else if job.actor==Actor::Api{
        text.push_str("\n本次仅文本答复，未授权本地文件操作。");
    }else{text.push_str("\n此任务仅可读取，不能修改文件。");}
    if job.actor==Actor::Api && job.edit {
        let (text,usage)=crate::api_tools::run(app,job,&root,&text).await?;
        let changes=process::git(&root,&["status","--short","--branch","--untracked-files=all"]).await
            .unwrap_or_else(|e|format!("无法读取 Git 状态：{e}"));
        return Ok(Outcome{text,usage,changes:clip(&changes,6000),..Default::default()})
    }
    if job.actor==Actor::Api || (job.actor==Actor::Agy && !job.edit) {
        let files=process::git(&root,&["ls-files"]).await.unwrap_or_default();
        let status=process::git(&root,&["status","--short","--branch"]).await.unwrap_or_default();
        text.push_str(&format!("\n项目文件列表（节选）\n{}\nGit 状态\n{}",clip(&files,5000),clip(&status,2000)));
    }
    if job.actor==Actor::Api {
        let (text,usage)=crate::curl::chat(app,&job.profile,&json!([{"role":"user","content":text}])).await?;
        return Ok(Outcome{text,usage,..Default::default()})
    }
    let cwd=if job.actor==Actor::Agy && !job.edit {isolated.path()} else {root.as_path()};
    run_cli_at(app,job,text,cwd,job.edit).await
}

pub(crate) async fn run_cli_at(app:&App,job:&Job,text:String,root:&std::path::Path,edit:bool)->Result<Outcome> {
    if edit {ensure!(write_allowed(app,&app.state.lock().unwrap(),job),"启动前编辑权限已撤销");}
    let spec=process::launch(&app.config(), job.actor, &job.profile, text, edit, matches!(job.role.as_str(),"discussion"|"report"|"probe"))?;
    let mut cmd=tokio::process::Command::new(std::env::current_exe()?);
    cmd.arg("--agent-host").current_dir(root).kill_on_drop(true).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    if job.role=="studio_demo" {
        cmd.env_clear();
        for name in ["SystemRoot","WINDIR","TEMP","TMP","LANG"] {
            if let Some(value)=std::env::var_os(name) {cmd.env(name,value);}
        }
    }
    cmd.env_remove("EVO_IMAGE_API_KEY").env_remove("MOLTBOOK_API_KEY").env_remove("BRAVE_SEARCH_API_KEY");
    if !app.config().api_key_env.is_empty() {cmd.env_remove(&app.config().api_key_env);}
    let mut child=cmd.spawn()?;let pid=child.id().context("CLI 进程未启动")?;
    let _tree=process::Tree::attach(pid).context("无法将执行进程加入 Windows Job Object")?;
    app.change(|s| {s.get_mut(job.id)?.pid=Some(pid);Ok(())})?;
    let bytes=serde_json::to_vec(&spec)?;
    let mut stdin=child.stdin.take().context("缺少进程输入管道")?;
    let (tx, mut rx)=mpsc::channel(64);
    tokio::spawn(read_stream(child.stdout.take().unwrap(), "stdout", tx.clone()));
    tokio::spawn(read_stream(child.stderr.take().unwrap(), "stderr", tx));
    stdin.write_all(&bytes).await?;drop(stdin);
    let file=app.data.join("logs").join(format!("{}.jsonl", job.id));
    let mut log=OpenOptions::new().create(true).append(true).open(file)?;
    let mut out=Outcome::default();
    let mut diagnostics=VecDeque::new();
    let mut protocol_error=None;
    while let Some((stream, line))=rx.recv().await {
        let summary=if stream=="stdout" {match serde_json::from_str::<Value>(&line) {
                Ok(v)=> {
                    if v["type"]=="turn.failed" || (v["type"]=="result" && v["is_error"]==true) || (v["event"]=="result" && v["result"]["is_error"]==true) {
                        protocol_error=Some(clip(v["error"]["message"].as_str().or(v["result"]["error"].as_str()).or(v["result"].as_str()).unwrap_or("模型返回失败"),1000));
                    }
                    if job.actor==Actor::Agy && v["event"]=="result" {
                        out.text=clip(v["result"]["response"].as_str().unwrap_or(""),24000);
                        out.usage=usage(&v["result"]);
                        clip(&out.text,1800)
                    } else if v["type"]=="error" {
                        let message=clip(v["message"].as_str().unwrap_or("模型错误"),800);
                        if diagnostics.len()>=3 {diagnostics.pop_front();}
                        diagnostics.push_back(message.clone());message
                    } else { stream_event(job.actor, &v, &mut out) }
                },
                Err(_)=>clip(&line, 1200),
            }
        }else {
            if diagnostics.len()>=3 {
                diagnostics.pop_front();
            }
            diagnostics.push_back(clip(&line, 400));
            clip(&line, 1200)
        };
        writeln!(log, "{}", json!({"time":now(), "stream":stream, "text":summary}))?;
    }
    let status=child.wait().await?;out.exit=status.code();
    app.change(|s| {
        let j=s.get_mut(job.id)?;
        j.exit_code=out.exit;
        j.usage=out.usage.clone();
        Ok(())
    })?;
    ensure!(status.success() && protocol_error.is_none(), "{:?} 调用失败（退出码 {:?}）{} {}",job.actor,status.code(),protocol_error.unwrap_or_default(),diagnostics.into_iter().collect::<Vec<_>>().join(" "));
    ensure!(!out.text.is_empty(), "CLI 已退出，未收到最终结果；请检查事件日志及 CLI 版本");
    if edit {
        out.changes=clip(&process::git(root, &["status", "--short", "--branch"]).await?, 6000);
    }
    Ok(out)
}
pub fn new_cycle(s:&mut State, app:&App, phase:&str)->Result<()> {
    app.config().phase_ready(phase)?;
    ensure!(s.current().is_none(), "当前周期尚未结束");
    ensure!(matches!(phase, "iteration"|"research"), "无效阶段");
    let lead=s.team.iter().find(|m|m.id==LEAD_ID).context("缺少统筹成员")?.clone();
    app.ready(&lead)?;
    let id=s.id();
    s.cycles.push(Cycle {
        id,
        phase:phase.into(),
        started:now(),
        ended:None,
        status:"running".into(),
        step:"plan".into(),
        workspace:None
    });
    let (role, prompt)=if phase=="iteration" {
        ("plan", format!("依据项目状态为此目标制定可验收的任务并派单：{}", app.config().iteration_goal))
    }
    else {
        ("research", format!("接续最近的探索线索，整理本次信息检索来源、可信度和待查问题。范围：{:?}；关键词：{}", app.config().research_scope, app.config().research_query))
    };
    s.job(&lead, prompt, role, None, Some(id), phase=="iteration" && app.config().allow_cycle_edits, None);
    s.event(format!("周期 #{id} 开始"));
    Ok(())
}
fn close_cycle(s:&mut State, app:&App, c:&Cycle) {
    let kind=if c.phase=="iteration" {"iteration"}else {"exploration"};
    let last=s.jobs.iter().rev().find(|j|j.cycle==Some(c.id)&&j.status=="done").cloned();
    if let Some(job)=last {
        s.memory(kind, job.output, "周期总结", Some(job.id), Some(c.id), "待人工核验");
    }
    if let Some(cycle)=s.cycles.last_mut() {
        cycle.ended=Some(now());
        cycle.status="done".into();
        cycle.step="completed".into();
    }
    s.next_phase=if c.phase=="iteration" {"research"}else {"iteration"}.into();
    let wait=if c.phase=="iteration" {
        app.config().iteration_interval_secs
    }else {
        app.config().research_interval_secs
    };
    s.next_at=now().saturating_add(wait.unwrap_or(0));
    s.event(format!("周期 #{} 已归档", c.id));
}
fn worktree_group(job: &Job) -> u64 {
    if job.separate_tree {job.id}else{job.cycle.or(job.parent).unwrap_or(job.id)}
}

fn next_job(s: &State, quiet: bool, limit: usize) -> Option<usize> {
    let running: Vec<_> = s.jobs.iter().filter(|j| j.status == "running").collect();
    if running.len() >= limit { return None; }
    let held = s.current().filter(|c| quiet && c.phase == "iteration").map(|c| c.id);
    let pending: Vec<_> = s.jobs.iter().filter(|j| j.status == "queued" || j.status == "running").collect();
    s.jobs.iter().position(|job| {
        if job.status != "queued" || (held.is_some() && job.cycle == held) { return false; }
        if running.iter().any(|other| {
            other.member_id == job.member_id ||
            ((job.edit || other.edit) && (worktree_group(job) == worktree_group(other) ||
                (job.workspace.is_some() && job.workspace == other.workspace)))
        }) { return false; }
        if pending.iter().any(|other|crate::room::blocked(job,other)){return false}
        if job.parent.is_none() { return true; }
        !pending.iter().any(|other| other.parent == job.parent && other.role == "worker"
            && (job.role == "summary" || other.stage < job.stage))
    })
}

fn auto_due(s: &State, quiet: bool) -> bool {
    s.auto && s.current().is_none() && now() >= s.next_at && !(quiet && s.next_phase == "iteration")
}

fn tick(app:&App)->Result<Option<Job>> {
    if !app.sandbox { crate::room::tick(app)?; }
    // With a monetary ceiling, settle one call's reported cost before authorizing the next.
    let limit = if app.config().daily_reported_usd_limit.is_some() { 1 } else { app.config().max_parallel_tasks };
    {
        let s = app.state.lock().unwrap();
        if s.mode != "ready" { return Ok(None); }
        let quiet = s.iteration_quiet_hours.as_ref().is_some_and(|h| h.active());
        let needs_bookkeeping = s.current().is_some_and(|c| {
            let mut jobs = s.jobs.iter().filter(|j| j.cycle == Some(c.id));
            jobs.clone().all(|j| matches!(j.status.as_str(), "done" | "superseded"))
                || jobs.any(|j| matches!(j.status.as_str(), "failed" | "interrupted" | "cancelled"))
        });
        if !needs_bookkeeping && next_job(&s, quiet, limit).is_none() && !auto_due(&s, quiet) {
            return Ok(None);
        }
    }
    app.change(|s| {
        if s.mode!="ready" {return Ok(None)}
        let quiet = s.iteration_quiet_hours.as_ref().is_some_and(|h| h.active());
        if let Some(c)=s.current().cloned() {
            let group:Vec<_>=s.jobs.iter().filter(|j|j.cycle==Some(c.id)).collect();
            if group.iter().any(|j|matches!(j.status.as_str(), "failed"|"interrupted"|"cancelled")) {
                s.mode="paused".into();s.event("周期任务未完成，请查看失败记录并重试或结束本周期");return Ok(None);
            }
            if group.iter().all(|j|matches!(j.status.as_str(), "done"|"superseded")) {
                if c.phase=="iteration" && c.step!="review" {
                    let lead=s.team.iter().find(|m|m.id==LEAD_ID).unwrap().clone();
                    s.job(&lead, "审查本轮实际结果，列出验证证据、遗留问题和下一轮目标。".into(), "review", None, Some(c.id), false, c.workspace.clone());
                    s.cycles.last_mut().unwrap().step="review".into();
                } else {close_cycle(s, app, &c);}
            }
        }
        if let Some(index)=next_job(s, quiet, limit) {
            if s.day!=now()/86400 {s.day=now()/86400;s.daily=0;}
            let local=studio::local(&s.jobs[index]);
            if !local {
                if let Some(cap)=app.config().daily_reported_usd_limit {
                    let mut used=0.0;let mut unknown=false;
                    for job in s.jobs.iter().filter(|j|!studio::local(j) && j.started.is_some_and(|t|t/86400==s.day)) {
                        match job.usage.usd {Some(v)=>used+=v, None=>unknown=true}
                    }
                    if unknown || used>=cap {
                        s.mode="paused".into();
                        s.event(if unknown {
                            "前次费用待报告，已暂停后续调用"
                        } else {
                            "已达到当日费用阈值"
                        });
                        return Ok(None);
                    }
                }
                let c=s.jobs[index].cycle;
                let exhausted=app.config().max_calls_per_day.is_some_and(|n|s.daily>=n) ||
                (c.is_some() && app.config().max_calls_per_cycle.is_some_and(|n|cycle_calls(s,c.unwrap())>=u64::from(n)));
                if exhausted {
                    s.mode="paused".into();
                    s.event("已达到派单次数上限，队列已暂停");
                    return Ok(None);
                }
                s.daily=s.daily.saturating_add(1);
            }
            let j=&mut s.jobs[index];
            j.started=Some(now());
            j.status="running".into();
            let job=j.clone();
            studio::started(s,&job);
            s.event(format!("开始 #{} · {}", job.id, job.addressed_as));return Ok(Some(job))
        }
        if auto_due(s, quiet) {
            let phase=s.next_phase.clone();
            new_cycle(s, app, &phase)?;
        }
        Ok(None)
    })
}
fn complete(app:&App, job:&Job, result:Result<Outcome>)->Result<()> {
    app.change(|s| {
        let cancelled=s.get(job.id)?.cancel;
        let mut error=None;
        match result {
            Ok(out) if !cancelled=> {
                let j=s.get_mut(job.id)?;
                j.output=out.text;
                j.usage=out.usage;
                j.exit_code=out.exit;
                j.changes=out.changes;
                let allow=job.member_id==LEAD_ID && matches!(job.role.as_str(), "direct"|"plan");
                let assignments=(||->Result<Vec<(Member, String)>> {
                    ensure!(out.dispatch.len()<=32, "单批派单最多 32 项");
                    ensure!(allow||out.dispatch.is_empty(), "总结阶段禁止继续派单");
                    let mut tasks=vec![];
                    for msg in &out.dispatch {
                        let(original, text)=address(msg, &out.roster)?;
                        let m=s.team.iter().find(|m|m.id==original.id).context("投递时的成员已不存在")?;
                        ensure!(m.id!=LEAD_ID, "统筹不能向自己递归派单");
                        tasks.push((original.clone(), text));
                    }
                    Ok(tasks)
                })();
                match assignments {
                    Ok(tasks)=> {
                        let spawned=!tasks.is_empty();
                        // Never put two parallel writers on the same branch.
                        // A linear CLI plan keeps its shared tree for handoff.
                        let split=job.edit && (tasks.iter().any(|(m,_)|m.engine==Actor::Api) ||
                            tasks.iter().any(|(a,_)|tasks.iter().any(|(b,_)|a.id!=b.id && a.stage==b.stage)));
                        let grant=write_allowed(app,s,job);
                        for(m, text)in tasks {
                            let edit=grant && (m.engine!=Actor::Api || (job.api_write && s.room.policy.curl_write));
                            let id=s.job(&m, text, "worker", Some(job.id), job.cycle, edit, if split{None}else{job.workspace.clone()});
                            let worker=s.get_mut(id)?;
                            worker.separate_tree=split;
                            worker.api_write=edit && job.api_write;
                        }
                        if spawned && job.cycle.is_none() {
                            let lead=s.team.iter().find(|m|m.id==job.member_id).unwrap().clone();
                            s.job(&lead, "汇总已派任务的结果、失败及未验证事项，向用户交付结论。".into(), "summary", Some(job.id), None, false, None);
                        }
                        if spawned {
                            if let Some(c)=s.cycles.last_mut().filter(|c|Some(c.id)==job.cycle) {
                                c.step="work".into();
                            }
                        }
                    }
                    Err(e)=>error=Some(e.to_string()),
                }
            }
            Ok(_)=> {}, Err(e)=>error=Some(clip(&format!("{e:#}"), if job.role=="studio_check"{18000}else{2000})),
        }
        let j=s.get_mut(job.id)?;
        j.pid=None;
        j.ended=Some(now());
        j.error=error.clone().unwrap_or_default();
        j.status=if cancelled {
            "cancelled"
        }else if error.is_some() {
            "failed"
        }else {
            "done"
        }.into();
        let status=j.status.clone();
        s.event(format!("任务 #{} · {}", job.id, status));
        if studio::managed(job){studio::complete(s,job.id)?;}else{crate::room::complete(s,job.id);}
        if s.mode=="pausing" && !s.jobs.iter().any(|j|j.status=="running") {s.mode="paused".into();}
        Ok(())
    })?;
    if studio::managed(job){return Ok(())}
    if let Err(e)=crate::members::archive(app,job.id) {
        app.change(|s|{s.event(format!("任务 #{} 已保存到数据库，成员目录写入失败：{e:#}",job.id));Ok(())})?;
    }
    Ok(())
}
async fn execute(app:&App, job:&Job)->Result<Outcome> {
    let work=async {
        if studio::managed(job){
            studio::execute(app,job).await
        }else if app.sandbox{
            bail!("体验空间只支持内置任务")
        }else if job.member_id==LEAD_ID && job.role!="probe" && job.delivery.is_none() {
            coordinate(app, job).await
        }else {
            run_cli(app, job).await
        }
    };
    let timed=timeout(Duration::from_secs(app.config().task_timeout_secs.max(1)), work);
    tokio::pin!(timed);
    loop {tokio::select!{
            result=&mut timed=>return result.context("任务超时")?,
            _=sleep(Duration::from_millis(250))=> {
                if app.state.lock().unwrap().get(job.id)?.cancel {
                    bail!("操作员请求停止");
                }
            }
        }}
}
pub async fn scheduler(app:App, dispatch:std::sync::Arc<tokio::sync::Mutex<()>>) {
    let mut workers = JoinSet::new();
    loop {
        // A switch holds this gate from the idle check until the old
        // scheduler exits. No new job can start between those two events.
        let next = {
            let _permit = dispatch.lock().await;
            tick(&app)
        };
        match next {
            Ok(Some(job)) => {
                let app = app.clone();
                workers.spawn(async move {
                    let result = execute(&app, &job).await;
                    (job, result)
                });
                continue;
            }
            Ok(None) => {}
            Err(e) => {
                let msg = format!("调度器暂停：{e:#}");
                if app.change(|s| { s.mode = "paused".into(); s.event(&msg); Ok(()) }).is_err() {
                    eprintln!("{msg}");
                    return;
                }
            }
        }
        tokio::select! {
            Some(finished) = workers.join_next(), if !workers.is_empty() => {
                let saved = finished.map_err(anyhow::Error::from)
                    .and_then(|(job, result)| complete(&app, &job, result));
                if let Err(e) = saved {
                    eprintln!("无法完成任务，派发器已停机。请重启恢复队列：{e:#}");
                    return;
                }
            }
            _ = sleep(Duration::from_millis(200)) => {}
        }
    }
}

#[cfg(test)]
mod schedule_tests {
    use super::*;

    #[test]
    fn parallelism_respects_member_slots_and_shared_worktree_writers() -> Result<()> {
        let mut s = State::default();
        let a = s.team[1].clone();
        let b = s.team[2].clone();
        let first = s.job(&a, "write".into(), "worker", Some(42), None, true, None);
        s.get_mut(first)?.status = "running".into();
        s.job(&a, "same member".into(), "direct", None, None, false, None);
        s.job(&b, "shared tree".into(), "worker", Some(42), None, true, None);
        s.job(&b, "separate worktree".into(), "direct", None, None, true, None);
        assert_eq!(next_job(&s, false, 1), None);
        assert_eq!(next_job(&s, false, 2), Some(3));
        s.get_mut(first)?.status = "done".into();
        assert_eq!(next_job(&s, false, 2), Some(1));
        Ok(())
    }

    #[test]
    fn quiet_hours_hold_iteration_but_allow_manual_work_and_research() {
        let mut s = State {auto:true,..State::default()};
        assert!(!auto_due(&s, true));
        assert!(auto_due(&s, false));
        s.next_phase = "research".into();
        assert!(auto_due(&s, true));
        s.cycles.push(Cycle { id: 1, phase: "iteration".into(), started: 1,
            ended: None, status: "running".into(), step: "plan".into(), workspace: None });
        let lead = s.team[0].clone();
        s.job(&lead, "plan".into(), "plan", None, Some(1), false, None);
        assert_eq!(next_job(&s, true, 4), None);
        s.job(&lead, "manual".into(), "direct", None, None, false, None);
        assert_eq!(next_job(&s, true, 4), Some(1));
        assert_eq!(next_job(&s, false, 4), Some(0));
        s.cycles[0].phase = "research".into();
        assert_eq!(next_job(&s, true, 4), Some(0));
    }
}

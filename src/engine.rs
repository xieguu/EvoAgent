//! Run the active project's worker pool and commit each finished task once.
mod coordinator;
mod queue;
mod runner;
mod workspace;

use crate::{model::*, projects::App, studio};
use anyhow::{bail, ensure, Context, Result};
pub(crate) use queue::{new_cycle, reserve_api_step};
pub(crate) use runner::run_cli_at;
use serde_json::Value;
use std::time::Duration;
use tokio::{
    task::JoinSet,
    time::{sleep, timeout},
};
pub(crate) use workspace::{check_api_write, check_worktree_path};

#[derive(Default)]
pub(crate) struct Outcome {
    pub text: String,
    pub dispatch: Vec<String>,
    pub roster: Vec<Member>,
    pub usage: Usage,
    pub exit: Option<i32>,
    pub changes: String,
}
pub(crate) fn usage(v: &Value) -> Usage {
    let u = &v["usage"];
    Usage {
        input: u["prompt_tokens"].as_u64().or(u["input_tokens"].as_u64()),
        output: u["completion_tokens"]
            .as_u64()
            .or(u["output_tokens"].as_u64()),
        cached: u["prompt_tokens_details"]["cached_tokens"]
            .as_u64()
            .or(u["input_tokens_details"]["cached_tokens"].as_u64())
            .or(u["cached_input_tokens"].as_u64())
            .or(u["cache_read_input_tokens"].as_u64()),
        reasoning: u["completion_tokens_details"]["reasoning_tokens"]
            .as_u64()
            .or(u["output_tokens_details"]["reasoning_tokens"].as_u64())
            .or(u["reasoning_output_tokens"].as_u64()),
        usd: v["total_cost_usd"].as_f64().or(u["cost_usd"].as_f64()),
        model: v["model"].as_str().map(String::from),
    }
}
fn complete(app: &App, job: &Job, result: Result<Outcome>) -> Result<()> {
    app.change(|s| {
        let cancelled = s.get(job.id)?.cancel;
        let mut error = None;
        match result {
            Ok(out) if !cancelled => {
                let j = s.get_mut(job.id)?;
                j.output = out.text;
                j.usage = out.usage;
                j.exit_code = out.exit;
                j.changes = out.changes;
                let allow =
                    job.member_id == LEAD_ID && matches!(job.role.as_str(), "direct" | "plan");
                let assignments = (|| -> Result<Vec<(Member, String)>> {
                    ensure!(out.dispatch.len() <= 32, "单批派单最多 32 项");
                    ensure!(allow || out.dispatch.is_empty(), "总结阶段禁止继续派单");
                    let mut tasks = vec![];
                    for msg in &out.dispatch {
                        let (original, text) = address(msg, &out.roster)?;
                        let m = s
                            .team
                            .iter()
                            .find(|m| m.id == original.id)
                            .context("投递时的成员已不存在")?;
                        ensure!(m.id != LEAD_ID, "统筹不能向自己递归派单");
                        tasks.push((original.clone(), text));
                    }
                    Ok(tasks)
                })();
                match assignments {
                    Ok(tasks) => {
                        let spawned = !tasks.is_empty();
                        // Never put two parallel writers on the same branch.
                        // A linear CLI plan keeps its shared tree for handoff.
                        let split = job.edit
                            && (tasks.iter().any(|(m, _)| m.engine == Actor::Api)
                                || tasks.iter().any(|(a, _)| {
                                    tasks
                                        .iter()
                                        .any(|(b, _)| a.id != b.id && a.stage == b.stage)
                                }));
                        let grant = workspace::write_allowed(app, s, job);
                        for (m, text) in tasks {
                            let edit = grant
                                && (m.engine != Actor::Api
                                    || (job.api_write && s.room.policy.curl_write));
                            let id = s.job(
                                &m,
                                text,
                                "worker",
                                Some(job.id),
                                job.cycle,
                                edit,
                                if split { None } else { job.workspace.clone() },
                            );
                            let worker = s.get_mut(id)?;
                            worker.separate_tree = split;
                            worker.api_write = edit && job.api_write;
                        }
                        if spawned && job.cycle.is_none() {
                            let lead = s
                                .team
                                .iter()
                                .find(|m| m.id == job.member_id)
                                .unwrap()
                                .clone();
                            s.job(
                                &lead,
                                "汇总已派任务的结果、失败及未验证事项，向用户交付结论。".into(),
                                "summary",
                                Some(job.id),
                                None,
                                false,
                                None,
                            );
                        }
                        if spawned {
                            if let Some(c) = s.cycles.last_mut().filter(|c| Some(c.id) == job.cycle)
                            {
                                c.step = "work".into();
                            }
                        }
                    }
                    Err(e) => error = Some(e.to_string()),
                }
            }
            Ok(_) => {}
            Err(e) => {
                error = Some(clip(
                    &format!("{e:#}"),
                    if job.role == "studio_check" {
                        18000
                    } else {
                        2000
                    },
                ))
            }
        }
        let j = s.get_mut(job.id)?;
        j.pid = None;
        j.ended = Some(now());
        j.error = error.clone().unwrap_or_default();
        j.status = if cancelled {
            "cancelled"
        } else if error.is_some() {
            "failed"
        } else {
            "done"
        }
        .into();
        let status = j.status.clone();
        s.event(format!("任务 #{} · {}", job.id, status));
        if studio::managed(job) {
            studio::complete(s, job.id)?;
        } else {
            crate::room::complete(s, job.id);
        }
        if s.mode == "pausing" && !s.jobs.iter().any(|j| j.status == "running") {
            s.mode = "paused".into();
        }
        Ok(())
    })?;
    if studio::managed(job) {
        return Ok(());
    }
    if let Err(e) = crate::members::archive(app, job.id) {
        app.change(|s| {
            s.event(format!(
                "任务 #{} 已保存到数据库，成员目录写入失败：{e:#}",
                job.id
            ));
            Ok(())
        })?;
    }
    Ok(())
}
async fn execute(app: &App, job: &Job) -> Result<Outcome> {
    let work = async {
        if studio::managed(job) {
            studio::execute(app, job).await
        } else if app.sandbox {
            bail!("体验空间只支持内置任务")
        } else if job.member_id == LEAD_ID && job.role != "probe" && job.delivery.is_none() {
            coordinator::run(app, job).await
        } else {
            runner::run(app, job).await
        }
    };
    let timed = timeout(
        Duration::from_secs(app.config().task_timeout_secs.max(1)),
        work,
    );
    tokio::pin!(timed);
    loop {
        tokio::select! {
            result=&mut timed=>return result.context("任务超时")?,
            _=sleep(Duration::from_millis(250))=> {
                if app.state.lock().unwrap().get(job.id)?.cancel {
                    bail!("操作员请求停止");
                }
            }
        }
    }
}
pub async fn scheduler(app: App, dispatch: std::sync::Arc<tokio::sync::Mutex<()>>) {
    let mut workers = JoinSet::new();
    loop {
        // A switch holds this gate from the idle check until the old
        // scheduler exits. No new job can start between those two events.
        let next = {
            let _permit = dispatch.lock().await;
            queue::tick(&app)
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
                if app
                    .change(|s| {
                        s.mode = "paused".into();
                        s.event(&msg);
                        Ok(())
                    })
                    .is_err()
                {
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

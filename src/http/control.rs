//! Operator commands share project state and the same transactional update path.
use super::{ack, Fault, Reply};
use crate::{engine, model::*, online, projects::App, room, schedule, studio};
use anyhow::{ensure, Context};
use axum::{extract::State as Shared, routing::post, Json, Router};
use serde::Deserialize;
use serde_json::json;

pub(super) fn routes() -> Router<App> {
    Router::new()
        .route("/api/messages", post(send))
        .route("/api/control", post(control))
        .route("/api/schedule", post(save_hours))
        .route("/api/memory", post(memory))
}

#[derive(Deserialize)]
struct SendMsg {
    message: String,
    #[serde(default)]
    edit: Option<bool>,
}
async fn send(Shared(app): Shared<App>, Json(req): Json<SendMsg>) -> Reply {
    let id = app.change(|s| {
        let (m, text) = address(&req.message, &s.team)?;
        let m = m.clone();
        app.ready(&m)?;
        let edit = req
            .edit
            .unwrap_or(s.room.policy.permission == room::Permission::Worktree);
        ensure!(
            !edit || s.room.policy.permission != room::Permission::Read,
            "手动写入已禁止，请在系统设置修改权限"
        );
        let effective =
            edit && (m.engine != Actor::Api || m.id == LEAD_ID || s.room.policy.curl_write);
        let lookup = online::Source::Auto.resolve(&text);
        ensure!(
            lookup == online::Source::Off || s.room.policy.network,
            "请先开启联网检索权限"
        );
        let id = s.job(&m, text, "direct", None, None, effective, None);
        s.get_mut(id)?.lookup = lookup;
        Ok(id)
    })?;
    Ok(Json(json!({"id":id})))
}
#[derive(Deserialize)]
struct Action {
    action: String,
    id: Option<u64>,
}
async fn control(Shared(app): Shared<App>, Json(req): Json<Action>) -> Reply {
    app.change(|s| apply(&app, s, req))?;
    ack()
}

fn apply(app: &App, s: &mut State, req: Action) -> anyhow::Result<()> {
    match req.action.as_str() {
        "resume" => {
            ensure!(
                !s.jobs.iter().any(|j| j.status == "running" && j.cancel),
                "正在终止当前任务"
            );
            s.mode = "ready".into();
        }
        "pause" => {
            s.mode = if s.jobs.iter().any(|j| j.status == "running") {
                "pausing"
            } else {
                "paused"
            }
            .into()
        }
        "stop" => {
            s.mode = "stopped".into();
            studio::cancel_all(s);
            for j in &mut s.jobs {
                if j.status == "running" {
                    j.cancel = true;
                }
            }
        }
        "auto_on" => {
            ensure!(
                !s.jobs.iter().any(|j| j.status == "running" && j.cancel),
                "正在终止当前任务"
            );
            app.config().cycle_ready()?;
            let lead = s
                .team
                .iter()
                .find(|m| m.id == LEAD_ID)
                .context("缺少统筹成员")?;
            app.ready(lead)?;
            s.auto = true;
            s.mode = "ready".into();
        }
        "auto_off" => s.auto = false,
        "iteration" | "research" => {
            ensure!(s.mode == "ready", "请先恢复调度器");
            ensure!(
                req.action != "iteration"
                    || !s
                        .iteration_quiet_hours
                        .as_ref()
                        .is_some_and(schedule::QuietHours::active),
                "当前为每日非迭代时段，可在结束后启动迭代"
            );
            engine::new_cycle(s, app, &req.action)?;
        }
        "end_cycle" => {
            let id = s.current().context("当前没有周期")?.id;
            for j in s.jobs.iter_mut().filter(|j| j.cycle == Some(id)) {
                if j.status == "running" {
                    j.cancel = true;
                } else if j.status == "queued" {
                    j.status = "cancelled".into();
                    j.ended = Some(now());
                }
            }
            let c = s.cycles.last_mut().unwrap();
            c.ended = Some(now());
            c.status = "cancelled".into();
            s.auto = false;
            s.mode = "paused".into();
        }
        "retry" => retry(app, s, req.id.context("缺少任务 ID")?)?,
        _ => anyhow::bail!("未知控制操作"),
    }
    s.event(format!("操作员：{}", req.action));
    Ok(())
}
#[derive(Deserialize)]
struct ScheduleInput {
    hours: Option<schedule::QuietHours>,
}
async fn save_hours(Shared(app): Shared<App>, Json(input): Json<ScheduleInput>) -> Reply {
    if let Some(hours) = &input.hours {
        hours.validate()?;
    }
    app.change(|s| {
        s.iteration_quiet_hours = input.hours;
        s.event("已更新每日非迭代时段");
        Ok(())
    })?;
    ack()
}

#[derive(Deserialize)]
struct Note {
    text: String,
}
async fn memory(Shared(app): Shared<App>, Json(req): Json<Note>) -> Reply {
    let text = req.text.trim();
    if text.is_empty() || text.chars().count() > 12000 {
        return Err(Fault(anyhow::anyhow!("核心记忆需为 1–12000 字符")));
    }
    app.change(|s| {
        s.memory("core", text.into(), "操作员", None, None, "人工确认");
        s.event("核心记忆已保存新版本");
        Ok(())
    })?;
    ack()
}
fn retry(app: &App, s: &mut State, id: u64) -> anyhow::Result<()> {
    let old = s.get(id)?.clone();
    ensure!(
        !studio::managed(&old),
        "请在任务中心重试整个计划，以保留有效分支和依赖"
    );
    ensure!(
        matches!(old.status.as_str(), "failed" | "interrupted" | "cancelled"),
        "仅可重试失败或中断的任务"
    );
    if let Some(c) = old.cycle {
        ensure!(s.current().is_some_and(|v| v.id == c), "周期已经关闭");
    }
    let current = s
        .team
        .iter()
        .find(|m| m.id == old.member_id)
        .context("成员不存在")?;
    let m = Member {
        id: old.member_id.clone(),
        name: old.addressed_as.clone(),
        engine: current.engine,
        profile: current.profile.clone(),
        position: old.position.clone(),
        stage: old.stage,
    };
    ensure!(
        !old.edit
            || if old.cycle.is_some() {
                app.config().allow_cycle_edits
            } else {
                s.room.policy.permission != room::Permission::Read
            },
        "编辑权限已关闭，请核对系统设置"
    );
    ensure!(
        !old.edit
            || m.engine != Actor::Api
            || m.id == LEAD_ID && old.delivery.is_none()
            || old.api_write && s.room.policy.curl_write,
        "此任务没有 API 文件权限，请在授权后重新投递"
    );
    if old.edit && old.actor == m.engine {
        if let Some(path) = old.workspace.as_deref() {
            engine::check_worktree_path(app, std::path::Path::new(path))?;
        }
    }
    s.get_mut(id)?.status = "superseded".into();
    let new_id = s.job(
        &m,
        old.prompt,
        &old.role,
        old.parent,
        old.cycle,
        old.edit,
        old.workspace,
    );
    // A retry must run before any dependent summary or later sibling.
    let mut replacement = s.jobs.pop().unwrap();
    replacement.delivery = old.delivery;
    replacement.lookup = old.lookup;
    if old.api_read {
        ensure!(
            m.engine == Actor::Api && s.room.policy.curl_read,
            "API 读取权限已关闭或调用方式已更改，请重新投递"
        );
        replacement.api_read = true;
    }
    replacement.api_write = old.api_write && s.room.policy.curl_write;
    replacement.separate_tree = old.separate_tree;
    if old.actor != m.engine && old.edit {
        replacement.workspace = None;
        replacement.separate_tree = true;
    }
    let pos = s.jobs.iter().position(|j| j.id == id).unwrap() + 1;
    s.jobs.insert(pos, replacement);
    s.event(format!("任务 #{new_id} 重试 #{id}"));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn retry_checks_old_edit_checkout_before_replacing_a_task() -> anyhow::Result<()> {
        let tmp = tempfile::tempdir()?;
        let app = App::open_sandbox(tmp.path().to_owned())?;
        let old = tmp.path().join("old/worktrees/task-1");
        fs::create_dir_all(&old)?;
        fs::write(old.join("change.txt"), "unfinished")?;
        let mut state = app.snapshot();
        let member = state.team[1].clone();
        let id = state.job(
            &member,
            "edit".into(),
            "direct",
            None,
            None,
            true,
            Some(old.to_string_lossy().into_owned()),
        );
        state.get_mut(id)?.status = "failed".into();
        let error = retry(&app, &mut state, id).unwrap_err();
        assert!(format!("{error:#}").contains("工作树"), "{error:#}");
        assert_eq!(state.jobs.len(), 1);
        assert_eq!(state.get(id)?.status, "failed");
        assert_eq!(fs::read_to_string(old.join("change.txt"))?, "unfinished");

        let owned = app.data.join("worktrees/task-1");
        fs::create_dir_all(&owned)?;
        state.get_mut(id)?.workspace = Some(owned.to_string_lossy().into_owned());
        retry(&app, &mut state, id)?;
        assert_eq!(state.jobs.len(), 2);
        assert_eq!(state.get(id)?.status, "superseded");
        assert_eq!(state.jobs[1].status, "queued");
        assert_eq!(state.jobs[1].workspace, state.jobs[0].workspace);
        Ok(())
    }
}

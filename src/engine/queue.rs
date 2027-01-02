//! Choose runnable jobs, enforce quotas and advance iteration/research cycles.
use super::workspace::worktree_group;
use crate::{model::*, projects::App, studio};
use anyhow::{bail, ensure, Context, Result};

#[cfg(test)]
mod tests;

fn cycle_calls(s: &State, cycle: u64) -> u64 {
    s.jobs
        .iter()
        .filter(|j| j.cycle == Some(cycle) && j.started.is_some())
        .map(|j| 1 + u64::from(j.extra_calls))
        .sum()
}

// Tool requests share the same quotas as a first model call. Record the last
// confirmed usage even if the next step has to be refused.
pub(crate) fn reserve_api_step(app: &App, id: u64, previous: &Usage) -> Result<()> {
    let reason = app.change(|s| {
        let cfg = app.config();
        let j = s.get_mut(id)?;
        j.usage = previous.clone();
        let cycle = j.cycle;
        if s.day != now() / 86400 {
            s.day = now() / 86400;
            s.daily = 0;
        }
        let stop = if s.get(id)?.cancel || s.mode == "stopped" {
            Some("任务已停止")
        } else if cfg.max_calls_per_day.is_some_and(|n| s.daily >= n)
            || cycle.is_some_and(|c| {
                cfg.max_calls_per_cycle
                    .is_some_and(|n| cycle_calls(s, c) >= u64::from(n))
            })
        {
            Some("工具调用已达到派单上限")
        } else if let Some(cap) = cfg.daily_reported_usd_limit {
            let amount: Option<f64> = s
                .jobs
                .iter()
                .filter(|j| {
                    !studio::local(j)
                        && (j.id == id || j.started.is_some_and(|t| t / 86400 == s.day))
                })
                .map(|j| j.usage.usd)
                .sum();
            if amount.is_none_or(|v| v >= cap) {
                Some("费用待报告或达到当日上限")
            } else {
                None
            }
        } else {
            None
        };
        if let Some(msg) = stop {
            if s.mode != "stopped" {
                s.mode = "paused".into()
            }
            s.event(msg);
            return Ok(Some(msg));
        }
        s.daily = s.daily.saturating_add(1);
        let j = s.get_mut(id)?;
        j.extra_calls += 1;
        // An interrupted request has no confirmed price until its response arrives.
        j.usage.usd = None;
        Ok(None)
    })?;
    if let Some(reason) = reason {
        bail!("{reason}")
    }
    Ok(())
}

pub fn new_cycle(s: &mut State, app: &App, phase: &str) -> Result<()> {
    app.config().phase_ready(phase)?;
    ensure!(s.current().is_none(), "当前周期尚未结束");
    ensure!(matches!(phase, "iteration" | "research"), "无效阶段");
    let lead = s
        .team
        .iter()
        .find(|m| m.id == LEAD_ID)
        .context("缺少统筹成员")?
        .clone();
    app.ready(&lead)?;
    let id = s.id();
    s.cycles.push(Cycle {
        id,
        phase: phase.into(),
        started: now(),
        ended: None,
        status: "running".into(),
        step: "plan".into(),
        workspace: None,
    });
    let (role, prompt) = if phase == "iteration" {
        (
            "plan",
            format!(
                "依据项目状态为此目标制定可验收的任务并派单：{}",
                app.config().iteration_goal
            ),
        )
    } else {
        ("research", format!("接续最近的探索线索，整理本次信息检索来源、可信度和待查问题。范围：{:?}；关键词：{}", app.config().research_scope, app.config().research_query))
    };
    s.job(
        &lead,
        prompt,
        role,
        None,
        Some(id),
        phase == "iteration" && app.config().allow_cycle_edits,
        None,
    );
    s.event(format!("周期 #{id} 开始"));
    Ok(())
}
fn close_cycle(s: &mut State, app: &App, c: &Cycle) {
    let kind = if c.phase == "iteration" {
        "iteration"
    } else {
        "exploration"
    };
    let last = s
        .jobs
        .iter()
        .rev()
        .find(|j| j.cycle == Some(c.id) && j.status == "done")
        .cloned();
    if let Some(job) = last {
        s.memory(
            kind,
            job.output,
            "周期总结",
            Some(job.id),
            Some(c.id),
            "待人工核验",
        );
    }
    if let Some(cycle) = s.cycles.last_mut() {
        cycle.ended = Some(now());
        cycle.status = "done".into();
        cycle.step = "completed".into();
    }
    s.next_phase = if c.phase == "iteration" {
        "research"
    } else {
        "iteration"
    }
    .into();
    let wait = if c.phase == "iteration" {
        app.config().iteration_interval_secs
    } else {
        app.config().research_interval_secs
    };
    s.next_at = now().saturating_add(wait.unwrap_or(0));
    s.event(format!("周期 #{} 已归档", c.id));
}
fn next_job(s: &State, quiet: bool, limit: usize) -> Option<usize> {
    if limit == 0 {
        return None;
    }
    let mut running = Vec::new();
    let mut pending = Vec::new();
    // Retain original indices so a pick always points into State.jobs.
    // All later dependency checks only traverse active work.
    for (index, job) in s.jobs.iter().enumerate() {
        match job.status.as_str() {
            "running" => {
                running.push(job);
                if running.len() >= limit {
                    return None;
                }
            }
            "queued" => {}
            _ => continue,
        }
        pending.push((index, job));
    }
    let held = s
        .current()
        .filter(|c| quiet && c.phase == "iteration")
        .map(|c| c.id);
    pending
        .iter()
        .find(|(_, job)| {
            if job.status != "queued" || (held.is_some() && job.cycle == held) {
                return false;
            }
            if running.iter().any(|other| {
                other.member_id == job.member_id
                    || ((job.edit || other.edit)
                        && (worktree_group(job) == worktree_group(other)
                            || (job.workspace.is_some() && job.workspace == other.workspace)))
            }) {
                return false;
            }
            if pending
                .iter()
                .any(|(_, other)| crate::room::blocked(job, other))
            {
                return false;
            }
            if job.parent.is_none() {
                return true;
            }
            !pending.iter().any(|(_, other)| {
                other.parent == job.parent
                    && other.role == "worker"
                    && (job.role == "summary" || other.stage < job.stage)
            })
        })
        .map(|(index, _)| *index)
}

fn auto_due(s: &State, quiet: bool) -> bool {
    s.auto && s.current().is_none() && now() >= s.next_at && !(quiet && s.next_phase == "iteration")
}

pub(super) fn tick(app: &App) -> Result<Option<Job>> {
    if !app.sandbox {
        crate::room::tick(app)?;
    }
    // With a monetary ceiling, settle one call's reported cost before authorizing the next.
    let cfg = app.config();
    let limit = if cfg.daily_reported_usd_limit.is_some() {
        1
    } else {
        cfg.max_parallel_tasks
    };
    let due = |s: &State| {
        if s.mode != "ready" {
            return false;
        }
        let quiet = s.iteration_quiet_hours.as_ref().is_some_and(|h| h.active());
        let needs_bookkeeping = s.current().is_some_and(|c| {
            let mut jobs = s.jobs.iter().filter(|j| j.cycle == Some(c.id));
            jobs.clone()
                .all(|j| matches!(j.status.as_str(), "done" | "superseded"))
                || jobs.any(|j| matches!(j.status.as_str(), "failed" | "interrupted" | "cancelled"))
        });
        needs_bookkeeping || auto_due(s, quiet) || next_job(s, quiet, limit).is_some()
    };
    app.change_if(due, |s| {
        let quiet = s.iteration_quiet_hours.as_ref().is_some_and(|h| h.active());
        if let Some(c) = s.current().cloned() {
            let group: Vec<_> = s.jobs.iter().filter(|j| j.cycle == Some(c.id)).collect();
            if group
                .iter()
                .any(|j| matches!(j.status.as_str(), "failed" | "interrupted" | "cancelled"))
            {
                s.mode = "paused".into();
                s.event("周期任务未完成，请查看失败记录并重试或结束本周期");
                return Ok(None);
            }
            if group
                .iter()
                .all(|j| matches!(j.status.as_str(), "done" | "superseded"))
            {
                if c.phase == "iteration" && c.step != "review" {
                    let lead = s.team.iter().find(|m| m.id == LEAD_ID).unwrap().clone();
                    s.job(
                        &lead,
                        "审查本轮实际结果，列出验证证据、遗留问题和下一轮目标。".into(),
                        "review",
                        None,
                        Some(c.id),
                        false,
                        c.workspace.clone(),
                    );
                    s.cycles.last_mut().unwrap().step = "review".into();
                } else {
                    close_cycle(s, app, &c);
                }
            }
        }
        if let Some(index) = next_job(s, quiet, limit) {
            if s.day != now() / 86400 {
                s.day = now() / 86400;
                s.daily = 0;
            }
            let local = studio::local(&s.jobs[index]);
            if !local {
                if let Some(cap) = app.config().daily_reported_usd_limit {
                    let mut used = 0.0;
                    let mut unknown = false;
                    for job in s.jobs.iter().filter(|j| {
                        !studio::local(j) && j.started.is_some_and(|t| t / 86400 == s.day)
                    }) {
                        match job.usage.usd {
                            Some(v) => used += v,
                            None => unknown = true,
                        }
                    }
                    if unknown || used >= cap {
                        s.mode = "paused".into();
                        s.event(if unknown {
                            "前次费用待报告，已暂停后续调用"
                        } else {
                            "已达到当日费用阈值"
                        });
                        return Ok(None);
                    }
                }
                let c = s.jobs[index].cycle;
                let exhausted = app.config().max_calls_per_day.is_some_and(|n| s.daily >= n)
                    || (c.is_some()
                        && app
                            .config()
                            .max_calls_per_cycle
                            .is_some_and(|n| cycle_calls(s, c.unwrap()) >= u64::from(n)));
                if exhausted {
                    s.mode = "paused".into();
                    s.event("已达到派单次数上限，队列已暂停");
                    return Ok(None);
                }
                s.daily = s.daily.saturating_add(1);
            }
            let j = &mut s.jobs[index];
            j.started = Some(now());
            j.status = "running".into();
            let job = j.clone();
            studio::started(s, &job);
            s.event(format!("开始 #{} · {}", job.id, job.addressed_as));
            return Ok(Some(job));
        }
        if auto_due(s, quiet) {
            let phase = s.next_phase.clone();
            new_cycle(s, app, &phase)?;
        }
        Ok(None)
    })
    .map(Option::flatten)
}

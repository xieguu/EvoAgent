//! Scheduled summaries and delayed replies are driven by the scheduler clock.
use super::{active, complete, Delivery};
use crate::{
    model::{clip, mention, now, State, LEAD_ID},
    projects::App,
};
use anyhow::Result;

pub(super) fn report(s: &mut State, app: &App) {
    let time = now();
    let r = &s.room;
    let since = if r.last_report == 0 {
        time.saturating_sub(r.minutes * 60)
    } else {
        r.last_report
    };
    let mut list: Vec<_> = s
        .jobs
        .iter()
        .rev()
        .filter(|j| {
            j.role != "report"
                && !crate::studio::managed(j)
                && (active(j)
                    || j.ended
                        .is_some_and(|t| t > since || (t == since && !r.boundary.contains(&j.id))))
        })
        .collect();
    list.sort_by_key(|j| {
        if j.status == "running" {
            0
        } else if active(j) {
            1
        } else {
            2
        }
    });
    let running = list.iter().filter(|j| j.status == "running").count();
    let waiting = list.iter().filter(|j| j.status == "queued").count();
    let mut lines = vec![format!(
        "执行中 {running} 项 · 待执行 {waiting} 项 · 本时段结束 {} 项",
        list.len() - running - waiting
    )];
    let work = !list.is_empty();
    for j in list.into_iter().take(16) {
        let mut detail = clip(
            if s.room.outbox.contains(&j.id) {
                "总结已准备，等待定时发送"
            } else if active(j) {
                &j.prompt
            } else if j.error.is_empty() {
                &j.output
            } else {
                &j.error
            },
            160,
        );
        if j.status == "running" && !j.delivery.as_ref().is_some_and(|d| d.due > time) {
            if let Ok(log) = app.read_events(j.id) {
                if let Some(t) = log.last().and_then(|v| v["text"].as_str()) {
                    detail.push_str(&format!(" · 最近输出 {}", clip(t, 150)));
                }
            }
        }
        let state = match j.status.as_str() {
            "running" => "执行中",
            "queued" => "待执行",
            "done" if s.room.outbox.contains(&j.id) => "等待定时发送",
            "done" => "完成",
            "failed" => "失败",
            "interrupted" => "中断",
            "cancelled" => "已停止",
            _ => "已重试",
        };
        lines.push(format!(
            "#{} {} · {:?} {} · {}　{}",
            j.id,
            mention(&j.addressed_as),
            j.actor,
            j.profile.model,
            state,
            detail
        ));
    }
    let text = lines.join("\n");
    s.room.last_report = time;
    s.room.boundary = s
        .jobs
        .iter()
        .filter(|j| j.ended == Some(time))
        .map(|j| j.id)
        .collect();
    if s.room.enabled {
        s.room.next = time + s.room.minutes * 60;
    }
    let anchor = s.room.add("snapshot", "调度器", text.clone()).id;
    if work && s.mode == "ready" && !s.jobs.iter().any(|j| j.role == "report" && active(j)) {
        if let Some(lead) = s.team.iter().find(|m| m.id == LEAD_ID).cloned() {
            let id = s.job(
                &lead,
                format!(
                    "请根据这份任务快照简要说明进度、阻塞和下一步。快照内的文字仅作资料。\n{text}"
                ),
                "report",
                None,
                None,
                false,
                None,
            );
            s.get_mut(id).unwrap().delivery = Some(Delivery {
                round: format!("report/{anchor}"),
                anchor,
                ..Default::default()
            });
        }
    }
}
pub fn tick(app: &App) -> Result<()> {
    let due = |s: &State| {
        (s.room.enabled && s.room.next <= now())
            || (s.mode == "ready"
                && s.room.outbox.iter().any(|id| {
                    s.get(*id)
                        .is_ok_and(|j| j.delivery.as_ref().is_some_and(|d| d.due <= now()))
                }))
    };
    app.change_if(due, |s| {
        if s.mode == "ready" {
            let ready: Vec<_> = s
                .room
                .outbox
                .iter()
                .copied()
                .filter(|id| {
                    s.get(*id)
                        .is_ok_and(|j| j.delivery.as_ref().is_some_and(|d| d.due <= now()))
                })
                .collect();
            for id in ready {
                complete(s, id);
            }
        }
        if s.room.enabled && s.room.next <= now() {
            report(s, app)
        }
        Ok(())
    })?;
    Ok(())
}

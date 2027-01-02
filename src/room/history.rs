//! Page visible or hidden history and reconcile the old shared-room queue.
use super::{active, complete, Delivery, Item, Room, Schedule};
use crate::{model::State, projects::App};
use anyhow::{ensure, Context, Result};
use axum::{
    extract::{Query, State as Shared},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use serde_json::json;
use std::{fs, path::Path};

#[derive(Deserialize)]
pub struct View {
    revision: Option<String>,
    limit: Option<usize>,
    hidden: Option<bool>,
}
impl Room {
    fn page(&self, hidden: bool, limit: usize) -> (usize, Vec<&Item>) {
        if self.hidden.is_empty() {
            if hidden {
                return (0, Vec::new());
            }
            let total = self.items.len();
            return (
                total,
                self.items[total.saturating_sub(limit)..].iter().collect(),
            );
        }
        // Imported history can have gaps. Count actual matches, while retaining
        // only the last page instead of collecting the entire filtered history.
        let mut matches = self
            .items
            .iter()
            .rev()
            .filter(|item| self.hidden.contains(&item.id) == hidden);
        let mut page: Vec<_> = matches.by_ref().take(limit).collect();
        let total = page.len() + matches.count();
        page.reverse();
        (total, page)
    }
}

pub async fn get(Shared(app): Shared<App>, Query(q): Query<View>) -> Response {
    let s = app.state.lock().unwrap();
    let r = &s.room;
    let count = q.limit.unwrap_or(60).max(1);
    let hidden = q.hidden.unwrap_or(false);
    let token = format!("{}-{}-{}", s.revision, count, hidden);
    if q.revision.as_deref() == Some(&token) {
        return StatusCode::NO_CONTENT.into_response();
    }
    let (total, items) = r.page(hidden, count);
    let pending: Vec<_> = s
        .jobs
        .iter()
        .filter(|job| active(job) || r.outbox.contains(&job.id))
        .filter_map(|job| {
            let delivery = job.delivery.as_ref()?;
            Some(json!({
                "job": job.id,
                "kind": if job.role=="report" { "report" } else { "reply" },
                "member": job.member_id,
                "stage": job.stage,
                "canvas": delivery.canvas,
                "single": delivery.single,
                "mode": delivery.mode,
                "schedule": delivery.schedule,
                "round": delivery.round,
                "edit": job.edit,
                "status": if r.outbox.contains(&job.id) { "waiting" } else { job.status.as_str() },
                "due": delivery.due,
                "lookup": job.lookup,
                "pass": delivery.pass,
                "passes": delivery.passes,
            }))
        })
        .collect();
    Json(json!({
        "token": token,
        "items": items,
        "total": total,
        "hiddenCount": r.hidden.len(),
        "hidden": hidden,
        "lastId": r.serial,
        "enabled": r.enabled,
        "minutes": r.minutes,
        "next": r.next,
        "policy": r.policy,
        "pending": pending,
        "error": null,
    }))
    .into_response()
}

// Decode before publishing the legacy file. Import and startup must agree
// on both the owner and the complete shape of the old conversation.
#[derive(Deserialize)]
pub(crate) struct LegacyRoom {
    root: std::path::PathBuf,
    #[serde(flatten)]
    room: Room,
    queue: Option<Vec<LegacyPost>>,
}

#[derive(Deserialize)]
struct LegacyPost {
    member: String,
    topic: String,
    key: Option<String>,
    round: Option<String>,
    kind: Option<String>,
    sending: Option<bool>,
    job: Option<u64>,
}

pub(crate) fn parse_legacy(text: &str, root: &Path) -> Result<LegacyRoom> {
    let mut old: LegacyRoom = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .context("旧会话文件损坏，请先备份并检查 shared-room.json")?;
    ensure!(
        old.root == root || old.root.canonicalize().ok().as_deref() == Some(root),
        "旧会话 shared-room.json 与当前项目不一致"
    );
    old.room.serial = old
        .room
        .serial
        .max(old.room.items.iter().map(|i| i.id).max().unwrap_or(0));
    let queue = old.queue.as_deref().unwrap_or_default();
    // Reserve the round anchor and enough IDs to report every uncertain post.
    ensure!(
        old.room.serial < u64::MAX - queue.len() as u64,
        "shared-room.json 的消息编号超出范围，请核对 serial 和消息 id"
    );
    let mut markers = std::collections::HashSet::new();
    for post in queue {
        if let Some(key) = post.key.as_deref() {
            let kind = post.kind.as_deref().unwrap_or("reply");
            ensure!(
                markers.insert((&post.member, kind, key)),
                "shared-room.json 同一成员有重复投递标识，请核对 queue 中的 key、kind 和 member"
            );
        }
    }
    Ok(old)
}

// 0.6 used a separate C# queue. Preserve history, reconcile submitted jobs by
// ID/marker and hold ambiguous submissions instead of billing twice.
pub fn restore(s: &mut State, data: &Path, root: &Path) -> Result<()> {
    let file = data.join("shared-room.json");
    if !s.room.imported && file.try_exists()? {
        let old = parse_legacy(&fs::read_to_string(file)?, root)?;
        s.room = old.room;
        s.room.minutes = s.room.minutes.clamp(1, 1440);
        let anchor = s.room.serial + 1;
        for t in old.queue.into_iter().flatten() {
            let round = t
                .round
                .or_else(|| t.key.clone())
                .unwrap_or_else(|| "legacy".to_owned());
            let kind = t.kind.as_deref().unwrap_or("reply");
            let marker = t
                .key
                .map(|key| format!("[EvoAgent 共有会话 / {kind} / {key}]"));
            let role = if kind == "report" {
                "report"
            } else {
                "discussion"
            };
            let topic = t.topic;
            // Only an explicit unsent state allows a new job. A missing flag
            // or a nonzero job ID may refer to a request already billed.
            let unsent = t.sending == Some(false) && t.job.is_none_or(|id| id == 0);
            let index = s.jobs.iter().position(|j| {
                j.member_id == t.member
                    && (Some(j.id) == t.job
                        || marker.as_ref().is_some_and(|m| j.prompt.starts_with(m)))
            });
            let id = if let Some(i) = index {
                let j = &mut s.jobs[i];
                if j.status == "queued" {
                    j.prompt = topic;
                    j.role = role.into();
                    j.edit = false;
                }
                j.id
            } else if let Some(m) = s.team.iter().find(|m| unsent && m.id == t.member).cloned() {
                s.job(&m, topic, role, None, None, false, None)
            } else {
                s.room.add(
                    "error",
                    "调度器",
                    "旧会话的投递状态不确定，未自动重发。请核对原任务记录。".into(),
                );
                continue;
            };
            s.get_mut(id)?.delivery = Some(Delivery {
                round,
                anchor,
                schedule: Schedule::Serial,
                ..Default::default()
            });
        }
        s.event("已从 shared-room.json 导入会话记录与定时设置，旧文件保留");
    }
    s.room.imported = true;
    let recorded: std::collections::HashSet<u64> = s.room.items.iter().map(|i| i.job).collect();
    let ended: Vec<_> = s
        .jobs
        .iter()
        .filter(|j| {
            j.delivery.is_some()
                && j.ended.is_some()
                && j.status != "cancelled"
                && j.status != "superseded"
                && !recorded.contains(&j.id)
        })
        .map(|j| j.id)
        .collect();
    for id in ended {
        complete(s, id)
    }
    Ok(())
}

//! Validate and enqueue a complete room operation in a single state transaction.
use super::{reports::report, Delivery, Mode, Permission, Policy, Schedule};
use crate::{
    http::{Fault, Reply},
    model::*,
    online::Source,
    projects::App,
};
use anyhow::{ensure, Context, Result};
use axum::{extract::State as Shared, Json};
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
mod tests;

fn before_deadline(minutes: u64) -> u64 {
    if minutes == 0 {
        0
    } else {
        let elapsed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        elapsed.as_secs() + u64::from(elapsed.subsec_nanos() != 0) + minutes * 60
    }
}
// A structured delay wins over the convenience syntax in the user's text.
// Model responses are never parsed for a timer.
fn minutes_after(text: &str, manual: u64) -> Result<u64> {
    let mut n = manual;
    if n == 0 {
        let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        if compact.contains("不要定时") || compact.contains("取消定时") {
            return Ok(0);
        }
        for units in ["分钟后", "分钟以后", "分钟之后", "分后"] {
            if let Some((left, right)) = compact.split_once(units) {
                if ![
                    "总结", "发送", "发给", "发我", "再发", "汇报", "回复", "回我", "答复", "提醒",
                    "报告", "整理", "summary",
                ]
                .iter()
                .any(|verb| right.to_lowercase().contains(verb))
                {
                    continue;
                }
                let digits: String = left
                    .chars()
                    .rev()
                    .take_while(|c| c.is_ascii_digit())
                    .collect::<String>()
                    .chars()
                    .rev()
                    .collect();
                if !digits.is_empty() {
                    ensure!(
                        !left
                            .trim_end_matches(|ch: char| ch.is_ascii_digit())
                            .ends_with(['-', '.']),
                        "请指定整数分钟"
                    );
                    n = digits.parse().context("请使用 1–1440 分钟")?;
                    break;
                }
                let digit = |ch: char| {
                    "一二三四五六七八九"
                        .chars()
                        .position(|d| d == ch)
                        .map(|i| i as u64 + 1)
                        .or((ch == '两').then_some(2))
                };
                let chars: Vec<_> = left
                    .chars()
                    .rev()
                    .take_while(|ch| digit(*ch).is_some() || "十百千零".contains(*ch))
                    .collect();
                n = match chars.as_slice() {
                    [] => 0,
                    ['十'] => 10,
                    [a] => digit(*a).unwrap_or(0),
                    ['十', a] => digit(*a).unwrap_or(0) * 10,
                    [a, '十'] => 10 + digit(*a).unwrap_or(0),
                    [a, '十', b] if digit(*b).is_some() => {
                        10 * digit(*b).unwrap() + digit(*a).unwrap_or(0)
                    }
                    _ => anyhow::bail!("请使用阿拉伯数字指定分钟数"),
                };
                if n != 0 {
                    break;
                }
            }
        }
    }
    ensure!(n <= 1440, "总结时间最多 1440 分钟");
    Ok(n)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Stage {
    id: String,
    stage: u16,
}
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Command {
    request_id: String,
    text: String,
    target: String,
    mode: Option<Mode>,
    schedule: Option<Schedule>,
    edit: Option<bool>,
    enabled: Option<bool>,
    minutes: Option<u64>,
    policy: Option<Policy>,
    members: Option<Vec<String>>,
    stages: Vec<Stage>,
    read_files: bool,
    source: Option<Source>,
    delay_minutes: u64,
    passes: Option<u8>,
    answer_counts: Option<BTreeMap<String, u8>>,
    canvas: Option<crate::workflow::Canvas>,
    canvas_id: Option<String>,
    canvas_revision: Option<u64>,
    id: Option<u64>,
    through: Option<u64>,
    round: Option<String>,
}
fn enqueue(s: &mut State, c: Command) -> Result<()> {
    let msg = c.text.trim();
    ensure!(
        (1..=8000).contains(&msg.chars().count()),
        "消息须为 1–8000 字"
    );
    let p = &s.room.policy;
    let mode = c.mode.unwrap_or(p.mode);
    let schedule = if c.canvas_id.is_some() {
        Schedule::Staged
    } else {
        c.schedule.unwrap_or(p.schedule)
    };
    let edit = c
        .edit
        .unwrap_or(mode == Mode::Task && p.permission == Permission::Worktree);
    ensure!(
        !edit || mode == Mode::Task,
        "讨论模式不执行写入，请切换到任务模式"
    );
    ensure!(
        !edit || p.permission != Permission::Read,
        "系统设置已禁止手动写入"
    );
    let passes = c.passes.unwrap_or(1);
    ensure!((1..=4).contains(&passes), "讨论轮数应为 1–4");
    ensure!(
        passes == 1 || mode == Mode::Discussion,
        "任务不重复执行，请切换到讨论模式"
    );
    let minutes = minutes_after(msg, c.delay_minutes)?;
    let due = before_deadline(minutes);
    let lookup = c.source.unwrap_or(Source::Auto).resolve(msg);
    ensure!(
        lookup == Source::Off || p.network,
        "已禁用联网检索，请在系统设置开启权限，或将本轮联网设为关闭"
    );
    if let Some(ids) = &c.members {
        ensure!(
            c.target == "*"
                && !ids.is_empty()
                && ids.len() <= s.team.len()
                && ids.iter().collect::<BTreeSet<_>>().len() == ids.len()
                && ids.iter().all(|id| s.team.iter().any(|m| m.id == *id)),
            "节点成员选择已失效，请刷新后再运行"
        );
    }
    let mut team: Vec<_> = s
        .team
        .iter()
        .filter(|m| {
            (c.target == "*" || c.target == m.id)
                && c.members.as_ref().is_none_or(|ids| ids.contains(&m.id))
        })
        .cloned()
        .collect();
    ensure!(!team.is_empty(), "请选择当前项目成员");
    let graph = if let Some(id) = &c.canvas_id {
        ensure!(
            c.target == "*" && c.members.is_none() && c.answer_counts.is_none() && passes == 1,
            "画布请使用节点中的成员与回答次数"
        );
        let flow = s
            .workflows
            .iter()
            .find(|w| w.id == *id && Some(w.revision) == c.canvas_revision)
            .context("工作流已变更，请重新载入后再运行")?;
        Some(flow.plan(&team)?)
    } else {
        None
    };
    let explicit = c.answer_counts.is_some() || graph.is_some();
    let mut counts = c.answer_counts.unwrap_or_default();
    ensure!(
        counts.is_empty() || mode == Mode::Discussion,
        "任务不支持单独设置回答次数"
    );
    ensure!(
        counts
            .iter()
            .all(|(id, n)| *n <= 4 && team.iter().any(|m| m.id == *id)),
        "回答次数必须为 0–4，且只能指定收件人"
    );
    if let Some(steps) = &graph {
        team.retain(|m| steps.contains_key(&m.id));
        for m in &mut team {
            let step = &steps[&m.id];
            m.stage = step.stage;
            counts.insert(
                m.id.clone(),
                if mode == Mode::Task { 1 } else { step.count },
            );
        }
    }
    team.retain(|m| counts.get(&m.id) != Some(&0));
    ensure!(!team.is_empty(), "请至少让一位成员回答");
    let limit = |m: &Member| counts.get(&m.id).copied().unwrap_or(passes);
    let passes = team.iter().map(limit).max().unwrap_or(1);
    team.sort_by_key(|m| m.stage);
    // Explicit member quotas are hard caps. Optional automatic invitations
    // remain available to clients using the original uniform rounds setting.
    let invite = !explicit && mode == Mode::Discussion && p.followups && team.len() > 1;
    let curl = p.curl_write;
    ensure!(
        !c.read_files
            || (p.curl_read
                && mode == Mode::Task
                && !edit
                && team.iter().any(|m| m.engine == Actor::Api)),
        "请先开放 API 只读工具，并在只读任务中选择 API 成员"
    );
    let user = s.room.add("user", "我", msg.into());
    user.lookup = lookup;
    user.due = due;
    user.passes = passes;
    user.canvas = c.canvas_id.clone();
    user.audience = Some(if explicit {
        team.iter()
            .map(|m| format!("{} × {}", mention(&m.name), limit(m)))
            .collect::<Vec<_>>()
            .join("、")
    } else if c.members.is_some() {
        team.iter()
            .map(|m| mention(&m.name))
            .collect::<Vec<_>>()
            .join("、")
    } else if c.target == "*" {
        "全体成员".into()
    } else {
        mention(&team[0].name)
    });
    user.mode = Some(mode);
    user.schedule = Some(schedule);
    user.round = Some(c.request_id.clone());
    user.single = team.len() == 1;
    user.edit = edit && team.iter().any(|m| m.engine != Actor::Api || curl);
    let delivery = Delivery {
        round: c.request_id,
        mode,
        schedule,
        anchor: user.id,
        single: user.single,
        followup: false,
        allow_invite: invite,
        due,
        pass: 1,
        passes,
        canvas: c.canvas_id,
        upstream: None,
    };
    if due != 0 {
        let timer = s.room.add(
            "timer",
            "调度器",
            format!(
                "已为 {} 位成员安排总结。资料准备好后，将在约定时间分别发到这里。",
                team.len()
            ),
        );
        timer.round = Some(delivery.round.clone());
        timer.due = due;
    }
    for pass in 1..=passes {
        for m in &team {
            let total = limit(m);
            if pass > total {
                continue;
            }
            let step = graph.as_ref().and_then(|v| v.get(&m.id));
            let prompt = match step {
                Some(n) if !n.prompt.is_empty() => format!("{msg}\n\n本节点指令：{}", n.prompt),
                _ => msg.into(),
            };
            let write = edit && (m.engine != Actor::Api || curl);
            let id = s.job(
                m,
                prompt,
                if mode == Mode::Discussion {
                    "discussion"
                } else {
                    "room_task"
                },
                None,
                None,
                write,
                None,
            );
            let j = s.get_mut(id)?;
            j.delivery = Some(Delivery {
                pass,
                passes: total,
                upstream: step.map(|n| n.upstream.clone()),
                allow_invite: invite && pass == total,
                due: if pass == total { due } else { 0 },
                ..delivery.clone()
            });
            j.lookup = lookup;
            j.api_read = c.read_files && m.engine == Actor::Api;
        }
    }
    Ok(())
}
pub async fn command(
    Shared(app): Shared<App>,
    axum::extract::Path(op): axum::extract::Path<String>,
    Json(c): Json<Command>,
) -> Reply {
    let id = c.request_id.clone();
    if id.is_empty() || id.len() > 100 || id.contains('/') || id.chars().any(char::is_control) {
        return Err(Fault(anyhow::anyhow!("请求标识无效")));
    }
    let applied = app.change_if(
        |s| !s.room.requests.contains(&id),
        |s| {
            apply(&app, s, &op, c)?;
            s.room.requests.insert(id.clone());
            Ok(())
        },
    )?;
    if applied.is_some() && op == "order" {
        crate::members::sync_order(&app)?;
    }
    crate::http::ack()
}

fn apply(app: &App, s: &mut State, op: &str, c: Command) -> Result<()> {
    match op {
        "settings" => {
            let n = c.minutes.unwrap_or(s.room.minutes);
            ensure!((1..=1440).contains(&n), "汇报间隔须为 1–1440 分钟");
            let enabled = c.enabled.unwrap_or(s.room.enabled);
            if enabled != s.room.enabled || n != s.room.minutes {
                if enabled && !s.room.enabled {
                    s.room.last_report = now();
                    s.room.boundary.clear();
                }
                s.room.minutes = n;
                s.room.enabled = enabled;
                s.room.next = if enabled { now() + n * 60 } else { 0 };
            }
            if let Some(policy) = c.policy {
                s.room.policy = policy
            }
            s.event("已保存会话权限与自动化设置");
        }
        "message" => enqueue(s, c)?,
        "canvas" => crate::workflow::save(s, c.canvas.context("缺少画布")?)?,
        "remove-canvas" => crate::workflow::remove(
            s,
            &c.canvas_id.context("缺少工作流")?,
            c.canvas_revision.context("缺少版本")?,
        )?,
        "order" => {
            ensure!(
                c.stages.len() == s.team.len()
                    && c.stages
                        .iter()
                        .map(|v| &v.id)
                        .collect::<BTreeSet<_>>()
                        .len()
                        == s.team.len(),
                "团队发生变化，请刷新工作流"
            );
            for v in c.stages {
                ensure!((1..=999).contains(&v.stage), "顺序仅支持 1–999");
                s.team
                    .iter_mut()
                    .find(|m| m.id == v.id)
                    .context("工作流成员已失效")?
                    .stage = v.stage;
            }
            s.event("已保存节点工作流顺序");
        }
        "hide" | "restore" => {
            let hide = op == "hide";
            ensure!(c.id.is_some() ^ c.through.is_some(), "缺少记录范围");
            for item in &s.room.items {
                if Some(item.id) == c.id || c.through.is_some_and(|v| item.id <= v) {
                    if hide {
                        s.room.hidden.insert(item.id);
                    } else {
                        s.room.hidden.remove(&item.id);
                    }
                }
            }
        }
        "cancel" => {
            let round = c.round.context("缺少批次")?;
            let mut count = 0;
            for j in &mut s.jobs {
                if !j.delivery.as_ref().is_some_and(|d| d.round == round) {
                    continue;
                }
                if s.room.outbox.remove(&j.id) {
                    j.delivery.as_mut().unwrap().due = 0;
                    j.status = "cancelled".into();
                    j.error = "已取消定时发送，工作记录保留".into();
                } else if j.status == "queued" {
                    j.status = "cancelled".into();
                    j.ended = Some(now());
                    j.error = "批次已取消".into();
                } else if j.status == "running" {
                    j.cancel = true;
                } else {
                    continue;
                }
                count += 1;
            }
            ensure!(count > 0, "本批次已结束");
            let info = s.room.add(
                "error",
                "调度器",
                format!("已取消本批次的 {count} 项待执行或待发送任务。已完成的文件改动保留。"),
            );
            info.round = Some(round.clone());
            s.event(format!("已取消批次 {round}"));
        }
        "report" => report(s, app),
        _ => anyhow::bail!("未知会话操作"),
    }
    Ok(())
}

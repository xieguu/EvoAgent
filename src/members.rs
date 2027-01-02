//! Member settings and connection probes. Session exports live in folders.
mod folders;
use crate::{
    http::Reply,
    model::*,
    projects::{session, App},
};
use anyhow::{ensure, Context};
use axum::{extract::State as Shared, Json};
pub(crate) use folders::{archive, restore_folders, sync_order};
use serde::Deserialize;
use serde_json::json;

#[cfg(test)]
mod tests;

#[derive(Deserialize)]
pub struct Input {
    id: Option<String>,
    name: String,
    engine: Option<Actor>,
    position: Option<String>,
    stage: Option<u16>,
    profile: Option<Profile>,
    api_key: Option<String>,
    #[serde(default)]
    clear_key: bool,
}
#[derive(Deserialize)]
pub struct TestInput {
    id: String,
}

pub async fn save(Shared(app): Shared<App>, Json(req): Json<Input>) -> Reply {
    let _guard = app.folder_lock.lock().unwrap();
    let root = session::current(&app)?;
    let (m, old) = app.change_key(|s, key| {
        let id = req
            .id
            .clone()
            .unwrap_or_else(|| format!("member-{}", s.id()));
        let old = s.team.iter().find(|m| m.id == id).cloned();
        ensure!(req.id.is_none() || old.is_some(), "成员不存在");
        let name = req.name.trim();
        validate_name(name, &s.team, &id)?;
        let actor = req
            .engine
            .or_else(|| old.as_ref().map(|m| m.engine))
            .context("请选择调用方式")?;
        ensure!(actor != Actor::Lead, "请选择有效的调用方式");
        let title = req
            .position
            .as_deref()
            .or_else(|| old.as_ref().map(|m| m.position.as_str()))
            .unwrap_or("项目成员")
            .trim();
        let title = if title.is_empty() {
            "项目成员"
        } else {
            title
        };
        ensure!(
            title.chars().count() <= 80 && !title.chars().any(char::is_control),
            "职位须为 1–80 个字符"
        );
        let stage = req
            .stage
            .or_else(|| old.as_ref().map(|m| m.stage))
            .unwrap_or(1);
        ensure!((1..=999).contains(&stage), "执行顺序须为 1–999 的整数");
        let previous = old.as_ref().map(|m| &m.profile);
        let mut profile = req
            .profile
            .clone()
            .or_else(|| previous.cloned())
            .unwrap_or_default();
        profile.credential = None;
        if actor == Actor::Api {
            profile.entry.clear();
            let resolved = app.defaults.effective(&app.config(), actor, &profile);
            profile.credential = previous
                .filter(|p| {
                    !req.clear_key && crate::wire::same_service(&p.endpoint, &resolved.endpoint)
                })
                .and_then(|p| p.credential);
            // Pin stored keys to a concrete service even when the address was inherited.
            if profile.credential.is_some()
                || req.api_key.as_deref().is_some_and(|v| !v.trim().is_empty())
            {
                profile.endpoint = resolved.endpoint;
            }
        }
        profile.validate(actor)?;
        if let Some(token) = req
            .api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            ensure!(
                actor == Actor::Api && token.len() <= 8192 && !token.chars().any(char::is_control),
                "API 密钥无效"
            );
            validate_endpoint(&profile.endpoint)?;
            let reference = s.id();
            profile.credential = Some(reference);
            *key = Some((reference, token.to_owned()));
        }
        let m = Member {
            id: id.clone(),
            name: name.into(),
            position: title.into(),
            stage,
            engine: actor,
            profile,
        };
        folders::check_member(&root, &m, old.as_ref())?;
        if let Some(item) = s.team.iter_mut().find(|m| m.id == id) {
            *item = m.clone();
        } else {
            s.team.push(m.clone());
        }
        s.event(format!("已保存 @{name} 的职位和调用设置"));
        Ok((m, old))
    })?;
    let warning = folders::sync_member(&root, &m, old.as_ref())
        .err()
        .map(|e| format!("成员设置已保存，目录同步失败：{e:#}"));
    if let Some(msg) = &warning {
        app.change(|s| {
            s.event(msg);
            Ok(())
        })?;
    }
    Ok(Json(json!({"ok":true,"id":m.id,"folder_warning":warning})))
}

pub async fn probe(Shared(app): Shared<App>, Json(input): Json<TestInput>) -> Reply {
    let id = app.change(|s| {
        let m = s
            .team
            .iter()
            .find(|m| m.id == input.id)
            .context("成员不存在")?
            .clone();
        ensure!(
            !s.jobs.iter().any(|j| j.member_id == m.id
                && j.role == "probe"
                && matches!(j.status.as_str(), "queued" | "running")),
            "该成员已有进行中的响应测试"
        );
        Ok(s.job(
            &m,
            "这是一个连接测试。请只回复 EVO_OK。".into(),
            "probe",
            None,
            None,
            false,
            None,
        ))
    })?;
    Ok(Json(json!({"id":id})))
}

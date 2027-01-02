//! Assemble coordinator context, retrieve research evidence and decode assignments.
use super::{run_cli_at, Outcome};
use crate::{git, model::*, process, projects::App, prompts};
use anyhow::{ensure, Context, Result};
use serde::Deserialize;
use serde_json::{json, Value};
use std::path::PathBuf;

#[derive(Deserialize)]
struct Plan {
    reply: String,
    #[serde(default)]
    assignments: Vec<String>,
}
fn latest_context(s: &State) -> String {
    let mut parts = Vec::new();
    for (kind, n) in [("core", 1), ("iteration", 2), ("exploration", 2)] {
        for m in s.memories.iter().rev().filter(|m| m.kind == kind).take(n) {
            parts.push(format!(
                "[{} / {}] {}",
                kind,
                m.verification,
                clip(&m.text, 1800)
            ));
        }
    }
    parts.join("\n")
}
async fn github_sources(app: &App) -> Result<Vec<Value>> {
    let cfg = &app.config();
    let response = app
        .http
        .get("https://api.github.com/search/repositories")
        .query(&[
            ("q", cfg.research_query.as_str()),
            ("per_page", "4"),
            ("sort", "updated"),
        ])
        .send()
        .await?
        .error_for_status()?;
    let value: Value = response.json().await?;
    let items = value["items"].as_array().context("GitHub 未返回检索结果")?;
    let sources: Vec<Value> = items
        .iter()
        .map(|r| {
            json!({
                "title":r["full_name"],
                "owner":r["owner"]["login"],
                "url":r["html_url"],
                "description":r["description"],
                "updated":r["updated_at"],
                "type":"GitHub 仓库元数据",
                "verification":"未交叉验证"
            })
        })
        .collect();
    Ok(sources)
}

async fn research(app: &App, include_forum: bool) -> Result<(String, String)> {
    let (sources, errors, origin) = if include_forum {
        let cfg = app.config();
        let (github, forum) = tokio::join!(
            github_sources(app),
            crate::moltbook::search(app, &cfg.research_query)
        );
        let mut sources = Vec::new();
        let mut errors = Vec::new();
        let mut origins = Vec::new();
        for (name, result) in [("GitHub", github), ("Moltbook", forum)] {
            match result {
                Ok(items) => {
                    origins.push(name);
                    sources.extend(items);
                }
                Err(e) => errors.push(format!("{name}：{e}")),
            }
        }
        ensure!(!origins.is_empty(), "检索失败：{}", errors.join("；"));
        (sources, errors, origins.join(" + "))
    } else {
        (
            github_sources(app).await?,
            Vec::new(),
            "GitHub Search".into(),
        )
    };
    let evidence = json!({"query":app.config().research_query, "scope":app.config().research_scope,
        "retrieved":now(), "sources":sources, "errors":errors});
    Ok((serde_json::to_string_pretty(&evidence)?, origin))
}
pub(super) async fn run(app: &App, job: &Job) -> Result<Outcome> {
    process::ready(&app.config(), job.actor, &job.profile)?;
    let state = app.snapshot();
    let members: Vec<_> = state
        .team
        .iter()
        .filter(|m| m.id != LEAD_ID)
        .map(|m| {
            format!(
                "{}（职位：{}，执行顺序：{}，执行器：{:?}）",
                mention(&m.name),
                m.position,
                m.stage,
                m.engine
            )
        })
        .collect();
    let mut evidence = None;
    if job.role == "research" {
        let (sources, origin) = research(app, state.moltbook_research).await?;
        app.change(|s| {
            s.memory(
                "exploration",
                sources.clone(),
                &origin,
                Some(job.id),
                job.cycle,
                "原始元数据，未交叉验证",
            );
            Ok(())
        })?;
        evidence = Some(sources);
    }
    let workspace = job
        .workspace
        .as_ref()
        .map(PathBuf::from)
        .unwrap_or_else(|| app.root.clone());
    let git_status =
        git::context_excerpt(&workspace, &["status", "--short", "--branch"], 1400).await;
    let files = git::context_excerpt(&workspace, &["ls-files"], 2600).await;
    let diff = if matches!(job.role.as_str(), "summary" | "review") {
        git::context_excerpt(
            &workspace,
            &[
                "diff",
                "--no-ext-diff",
                "--no-textconv",
                "--unified=2",
                "HEAD",
                "--",
            ],
            9000,
        )
        .await
    } else {
        String::new()
    };
    let related: Vec<_> = state
        .jobs
        .iter()
        .filter(|j| {
            j.id != job.id
                && ((job.cycle.is_some() && j.cycle == job.cycle)
                    || (job.parent.is_some()
                        && (j.parent == job.parent || Some(j.id) == job.parent)))
        })
        .rev()
        .take(34)
        .map(|j| {
            json!({
                "task":j.id,
                "from":j.addressed_as, "assignment":clip(&j.prompt,1000), "exit_code":j.exit_code,
                "position":j.position, "stage":j.stage, "status":j.status,
                "result":clip(&j.output, 2400),
                "changes":clip(&j.changes, 1200), "workspace":j.workspace,
                "error":j.error
            })
        })
        .collect();
    let system = prompts::coordinator(job, &members.join("、"));
    if job.lookup != crate::online::Source::Off {
        evidence = Some(crate::online::collect(app, job).await?);
    }
    let payload = json!({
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
                "repository_status":git_status,
                "tracked_files":files,
                "tracked_diff_excerpt":diff,
                "prior_results":related,
                "sources":evidence,
                "can_edit_isolated_worktree":job.edit
            }))?
        }],
        "stream":false
    });
    let mut out = if job.actor == Actor::Api {
        let (text, usage) = crate::curl::chat(app, &job.profile, &payload["messages"]).await?;
        Outcome {
            text,
            usage,
            ..Default::default()
        }
    } else {
        let text = format!(
            "{}\n{}",
            system,
            payload["messages"][1]["content"].as_str().unwrap_or("")
        );
        let isolated = tempfile::tempdir()?;
        let root = if job.actor == Actor::Agy {
            isolated.path()
        } else {
            workspace.as_path()
        };
        run_cli_at(app, job, text, root, false).await?
    };
    out.roster = state.team.clone();
    let content = out.text.clone();
    let text = content
        .trim()
        .strip_prefix("```json")
        .unwrap_or(content.trim())
        .trim_end_matches("```")
        .trim();
    match serde_json::from_str::<Plan>(text) {
        Ok(plan) => {
            out.text = clip(&plan.reply, 24000);
            out.dispatch = plan.assignments;
        }
        Err(_) => {
            out.text = clip(&content, 24000);
        }
    }
    Ok(out)
}

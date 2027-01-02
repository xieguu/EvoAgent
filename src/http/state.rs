//! The public snapshot explicitly lists visible fields. Private room history
//! stays in the project and is only paged out by the room endpoint.
use super::{Fault, Reply};
use crate::{model::*, process, projects::App, schedule, studio, workflow};
use axum::{
    extract::{Path as RoutePath, Query, State as Shared},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

#[derive(Deserialize)]
pub(super) struct StateQuery {
    revision: Option<u64>,
}

#[derive(Serialize)]
struct Dashboard<'a> {
    sandbox: bool,
    available: Vec<String>,
    waiting: BTreeSet<u64>,
    state: PublicState,
    defaults: Value,
    project: &'a str,
    version: &'static str,
    root: &'a Path,
    session_dir: Option<PathBuf>,
    config_file: Option<&'a Path>,
    database_file: Option<PathBuf>,
    settings: Value,
}

#[derive(Serialize)]
struct PublicState {
    studio: Vec<studio::Run>,
    workflows: Vec<workflow::Canvas>,
    iteration_quiet_hours: Option<schedule::QuietHours>,
    moltbook_research: bool,
    revision: u64,
    team: Vec<Member>,
    mode: String,
    auto: bool,
    next_phase: String,
    next_at: u64,
    serial: u64,
    jobs: Vec<Job>,
    memories: Vec<Memory>,
    cycles: Vec<Cycle>,
    events: Vec<(u64, String)>,
    day: u64,
    daily: u32,
}

impl From<&State> for PublicState {
    fn from(s: &State) -> Self {
        let mut jobs = s.jobs.clone();
        for job in &mut jobs {
            if s.room.outbox.contains(&job.id) {
                job.output = String::new();
            }
        }
        let mut studio = s.studio.clone();
        for plan in &mut studio {
            plan.hide_connections();
        }
        Self {
            studio,
            jobs,
            workflows: s.workflows.clone(),
            iteration_quiet_hours: s.iteration_quiet_hours.clone(),
            moltbook_research: s.moltbook_research,
            revision: s.revision,
            team: s.team.clone(),
            mode: s.mode.clone(),
            auto: s.auto,
            next_phase: s.next_phase.clone(),
            next_at: s.next_at,
            serial: s.serial,
            memories: s.memories.clone(),
            cycles: s.cycles.clone(),
            events: s.events.clone(),
            day: s.day,
            daily: s.daily,
        }
    }
}

pub(super) async fn read(Shared(app): Shared<App>, Query(q): Query<StateQuery>) -> Response {
    // Compare the revision and capture the visible data in one critical section.
    // Probing local executables and serializing the HTTP body happen after it.
    let (state, waiting, policy) = {
        let saved = app.state.lock().unwrap();
        if q.revision == Some(saved.revision) {
            return StatusCode::NO_CONTENT.into_response();
        }
        (
            PublicState::from(&*saved),
            saved.room.outbox.clone(),
            saved.room.policy.clone(),
        )
    };
    let cfg = app.config();
    let lead = state.team.iter().find(|m| m.id == LEAD_ID);
    let settings = json!({
        "policy": policy,
        "endpoint": lead.map(|m| &m.profile.endpoint),
        "model": lead.map(|m| &m.profile.model),
        "codex_path": cfg.codex_path,
        "claude_path": cfg.claude_path,
        "codex": !app.sandbox && process::resolve(&cfg, Actor::Codex, &Profile::default()).is_ok(),
        "claude": !app.sandbox && process::resolve(&cfg, Actor::Claude, &Profile::default()).is_ok(),
        "lead_ready": !app.sandbox && lead.is_some_and(|m| app.ready(m).is_ok()),
        "iteration_interval_secs": cfg.iteration_interval_secs,
        "research_interval_secs": cfg.research_interval_secs,
        "research_scope": cfg.research_scope,
        "research_query": cfg.research_query,
        "iteration_goal": cfg.iteration_goal,
        "max_parallel_tasks": cfg.max_parallel_tasks,
        "cycle_cap": cfg.max_calls_per_cycle,
        "day_cap": cfg.max_calls_per_day,
        "timeout": cfg.task_timeout_secs,
        "cycle_edits": cfg.allow_cycle_edits,
        "daily_reported_usd_limit": cfg.daily_reported_usd_limit,
    });
    Json(Dashboard {
        sandbox: app.sandbox,
        available: studio::available(&app, &state.team),
        waiting,
        state,
        defaults: app.defaults.public(&cfg),
        project: &cfg.project_name,
        version: env!("CARGO_PKG_VERSION"),
        root: &app.root,
        session_dir: (!app.sandbox).then(|| app.session_dir()),
        config_file: (!app.sandbox).then_some(app.config_path.as_path()),
        database_file: (!app.sandbox).then(|| app.data.join("state.redb")),
        settings,
    })
    .into_response()
}

pub(super) async fn stream(Shared(app): Shared<App>, RoutePath(id): RoutePath<u64>) -> Reply {
    let exists = app.state.lock().unwrap().jobs.iter().any(|j| j.id == id);
    if !exists {
        return Err(Fault(anyhow::anyhow!("任务不存在")));
    }
    Ok(Json(json!({"events":app.read_events(id)?})))
}

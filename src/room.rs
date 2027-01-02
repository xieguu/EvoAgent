//! Room history, delivery requests and jobs share a project transaction.
//! Persisted identifiers link each conversation round to the scheduler.
mod commands;
mod delivery;
mod history;
mod reports;

use crate::{
    model::{now, Job},
    online::Source,
};
pub(crate) use commands::command;
pub(crate) use delivery::{blocked, complete, context, progress};
pub(crate) use history::{get, parse_legacy, restore};
pub(crate) use reports::tick;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

fn yes() -> bool {
    true
}
fn one() -> u8 {
    1
}
#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Discussion,
    Task,
}
#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Schedule {
    #[default]
    Staged,
    Parallel,
    Serial,
}
#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Permission {
    Read,
    #[default]
    Ask,
    Worktree,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Policy {
    pub mode: Mode,
    pub schedule: Schedule,
    pub permission: Permission,
    #[serde(default)]
    pub curl_read: bool,
    pub curl_write: bool,
    pub followups: bool,
    #[serde(default = "yes")]
    pub network: bool,
}
impl Default for Policy {
    fn default() -> Self {
        Self {
            mode: Mode::Discussion,
            schedule: Schedule::Staged,
            permission: Permission::Ask,
            curl_read: false,
            curl_write: false,
            followups: false,
            network: true,
        }
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Delivery {
    pub round: String,
    pub mode: Mode,
    pub schedule: Schedule,
    pub anchor: u64,
    pub single: bool,
    pub followup: bool,
    pub allow_invite: bool,
    pub due: u64,
    #[serde(default = "one")]
    pub pass: u8,
    #[serde(default = "one")]
    pub passes: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub upstream: Option<BTreeSet<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub canvas: Option<String>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    id: u64,
    time: u64,
    job: u64,
    kind: String,
    author: String,
    text: String,
    audience: Option<String>,
    single: bool,
    mode: Option<Mode>,
    schedule: Option<Schedule>,
    stage: Option<u16>,
    round: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    canvas: Option<String>,
    edit: bool,
    due: u64,
    pass: u8,
    passes: u8,
    lookup: Source,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Room {
    imported: bool,
    pub policy: Policy,
    enabled: bool,
    minutes: u64,
    next: u64,
    last_report: u64,
    boundary: Vec<u64>,
    serial: u64,
    items: Vec<Item>,
    requests: BTreeSet<String>,
    hidden: BTreeSet<u64>,
    pub(crate) outbox: BTreeSet<u64>,
}
impl Default for Room {
    fn default() -> Self {
        Self {
            imported: false,
            policy: Policy::default(),
            enabled: false,
            minutes: 5,
            next: 0,
            last_report: 0,
            boundary: vec![],
            serial: 0,
            items: vec![],
            requests: BTreeSet::new(),
            hidden: Default::default(),
            outbox: Default::default(),
        }
    }
}
impl Room {
    fn add(&mut self, kind: &str, author: &str, text: String) -> &mut Item {
        self.serial += 1;
        self.items.push(Item {
            id: self.serial,
            time: now(),
            kind: kind.into(),
            author: author.into(),
            text,
            ..Item::default()
        });
        self.items.last_mut().unwrap()
    }
}
fn active(j: &Job) -> bool {
    matches!(j.status.as_str(), "queued" | "running")
}

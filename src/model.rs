use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs()
}
pub fn clip(s: &str, n: usize) -> String { s.chars().take(n).collect() }
#[derive(Clone, Serialize, Deserialize)]
pub struct Config {
    pub project_name: String, pub project_root: String, pub api_endpoint: String, pub api_model: String,
    pub api_key_env: String, pub codex_path: String, pub claude_path: String,
    #[serde(default = "default_parallelism")] pub max_parallel_tasks: usize,
    #[serde(default)] pub moltbook: Option<crate::moltbook::Account>,
    pub iteration_interval_secs: Option<u64>, pub research_interval_secs: Option<u64>,
    pub research_scope: Option<String>, pub research_query: String, pub iteration_goal: String,
    pub max_calls_per_cycle: Option<u32>, pub max_calls_per_day: Option<u32>,
    pub task_timeout_secs: u64, pub allow_cycle_edits: bool,
    #[serde(default)] pub daily_reported_usd_limit: Option<f64>,
}
fn default_parallelism() -> usize { 4 }
impl Config {
    pub fn phase_ready(&self, phase:&str)->Result<()> {
        match phase {
            "iteration"=>ensure!(!self.iteration_goal.trim().is_empty(), "请先填写迭代目标"),
            "research"=>ensure!(matches!(self.research_scope.as_deref(), Some("project"|"open")) && !self.research_query.trim().is_empty(), "请填写探索范围与关键词"),
            _=>anyhow::bail!("无效的运行阶段"),
        }
        Ok(())
    }
    pub fn cycle_ready(&self) -> Result<()> {
        self.phase_ready("iteration")?; self.phase_ready("research")?;
        ensure!(self.iteration_interval_secs.is_some() && self.research_interval_secs.is_some(), "请确认两个阶段完成后的等待时间");
        ensure!(matches!(self.max_calls_per_cycle, Some(1..)) && matches!(self.max_calls_per_day, Some(1..)), "请填写每轮和每日的正整数派单上限");
        Ok(())
    }
}
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Actor { Lead, Codex, Claude, Agy, Api }
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Profile {
    pub entry: String, pub model: String, pub provider: String, pub effort: String,
    pub endpoint: String, pub protocol: Option<crate::wire::Wire>, pub credential: Option<u64>,
}
impl Profile {
    pub fn legacy(cfg: &Config) -> Self {
        Self { model: cfg.api_model.clone(), endpoint: cfg.api_endpoint.clone(), protocol:crate::wire::split(&cfg.api_endpoint).ok().and_then(|(_,w)|w), ..Self::default() }
    }
    pub fn validate(&self, actor: Actor) -> Result<()> {
        ensure!(self.entry != crate::simulator::ENTRY, "模拟入口仅允许任务中心内部调用");
        for v in [&self.model, &self.entry, &self.provider, &self.effort, &self.endpoint] {
            ensure!(v.len() <= 2048 && !v.chars().any(char::is_control), "配置项过长或包含控制字符");
        }
        for v in [&self.provider,&self.effort] {
            ensure!(v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c,'-'|'_'|'.')), "提供方和推理强度只能包含字母、数字、点、下划线或连字符");
        }
        if actor == Actor::Api && !self.endpoint.is_empty() { validate_endpoint(&self.endpoint)?; }
        Ok(())
    }
}
pub fn validate_endpoint(endpoint: &str) -> Result<()> {
    let url=reqwest::Url::parse(endpoint).context("请填写有效的 API 基础地址")?;
    let local=matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    ensure!(url.scheme()=="https" || (local && url.scheme()=="http"), "远程 API 须为 HTTPS");
    ensure!(url.host().is_some() && url.username().is_empty() && url.password().is_none() && url.query().is_none() && url.fragment().is_none(), "API 地址不能包含凭据、查询串或片段");
    Ok(())
}
pub const LEAD_ID: &str = "lead-1";
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Member {
    pub id: String, pub name: String, pub engine: Actor,
    #[serde(default)] pub profile: Profile,
    #[serde(default = "default_position")] pub position: String,
    #[serde(default = "first_stage")] pub stage: u16,
}
fn default_position() -> String { "项目成员".into() }
fn first_stage() -> u16 { 1 }

pub fn initial_team() -> Vec<Member> {
    [(LEAD_ID, "星野", Actor::Api), ("worker-1", "小羽", Actor::Codex), ("worker-2", "阿澈", Actor::Claude)]
    .into_iter().map(|(id, name, engine)| Member {
        id:id.into(),
        name:name.into(),
        position: match engine { Actor::Api | Actor::Lead => "项目统筹", Actor::Codex => "开发", _ => "审查" }.into(),
        profile:Profile::default(), stage: 1,
        engine
    }).collect()
}
pub fn validate_name(name: &str, team: &[Member], id: &str) -> Result<()> {
    ensure!(name == name.trim() && (1..=32).contains(&name.chars().count()), "名称须为 1–32 个字符，首尾不能有空格");
    ensure!(name.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '_' | '-' | '·')), "名称支持文字、数字、空格、下划线、中点及连字符");
    ensure!(!team.iter().any(|m|m.id != id && m.name.to_lowercase()==name.to_lowercase()), "已有同名成员");
    Ok(())
}
pub fn mention(name:&str) -> String {
    if name.contains(' ') { format!("@{{{name}}}") } else { format!("@{name}") }
}
pub fn address<'a>(s:&str, team:&'a [Member])->Result<(&'a Member, String)> {
    let s=s.trim().strip_prefix('@').context("请在消息开头 @成员名称")?;
    let (name, body)=if let Some(braced)=s.strip_prefix('{') {
        let (name, rest)=braced.split_once('}').context("含空格的名称须写作 @{名称 全称}")?;
        ensure!(rest.starts_with(char::is_whitespace), "名称后请留一个空格");(name, rest)
    } else { s.split_once(char::is_whitespace).context("名称后请填写任务内容")? };
    let m=team.iter().find(|m|m.name.to_lowercase()==name.to_lowercase()).context("没有这个成员名称，请查看团队名单")?;
    let body=body.trim();
    ensure!(!body.is_empty() && body.chars().count()<=8000, "任务内容须为 1–8000 字符");
    Ok((m, body.into()))
}
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Usage {
    pub input:Option<u64>,
    pub output:Option<u64>,
    pub cached:Option<u64>,
    pub reasoning:Option<u64>,
    pub usd:Option<f64>,
    pub model:Option<String>
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Job {
    pub id:u64,
    pub parent:Option<u64>,
    pub cycle:Option<u64>,
    pub actor:Actor,
    #[serde(default)] pub profile: Profile,
    pub member_id:String,
    pub addressed_as:String,
    #[serde(default = "default_position")] pub position: String,
    #[serde(default = "first_stage")] pub stage: u16,
    pub role:String,
    pub prompt:String,
    pub status:String,
    pub created:u64,
    pub started:Option<u64>,
    pub ended:Option<u64>,
    pub output:String,
    pub error:String,
    pub usage:Usage,
    pub edit:bool,
    pub workspace:Option<String>,
    pub cancel:bool,
    pub pid:Option<u32>,
    pub exit_code:Option<i32>,
    #[serde(default)] pub delivery:Option<crate::room::Delivery>,
    #[serde(default)] pub api_write:bool,
    #[serde(default)] pub api_read:bool,
    #[serde(default)] pub separate_tree:bool,
    #[serde(default)] pub extra_calls:u32,
    #[serde(default)] pub sources:Vec<serde_json::Value>,
    #[serde(default)] pub lookup:crate::online::Source,
    pub changes:String
}
#[derive(Clone, Serialize, Deserialize)]
pub struct Memory {
    pub id:u64,
    pub kind:String,
    pub text:String,
    pub time:u64,
    pub source:String,
    pub task:Option<u64>,
    pub cycle:Option<u64>,
    pub verification:String
}
#[derive(Clone,Serialize,Deserialize)]
pub struct Cycle {
    pub id:u64,
    pub phase:String,
    pub started:u64,
    pub ended:Option<u64>,
    pub status:String,
    pub step:String,
    pub workspace:Option<String>
}
#[derive(Clone,Serialize,Deserialize)]
pub struct State {
    #[serde(default)] pub studio:Vec<crate::studio::Run>,
    #[serde(default)] pub room:crate::room::Room,
    #[serde(default)] pub workflows:Vec<crate::workflow::Canvas>,
    #[serde(default)] pub iteration_quiet_hours: Option<crate::schedule::QuietHours>,
    #[serde(default)] pub moltbook_research: bool,
    #[serde(default)]pub revision:u64,
    pub team:Vec<Member>,
    pub mode:String,
    pub auto:bool,
    pub next_phase:String,
    pub next_at:u64,
    pub serial:u64,
    pub jobs:Vec<Job>,
    pub memories:Vec<Memory>,
    pub cycles:Vec<Cycle>,
    pub events:Vec<(u64, String)>,
    pub day:u64,
    pub daily:u32
}
impl Default for State {
    fn default()->Self {
        Self {
            room:Default::default(),
            workflows:vec![], studio:vec![],
            iteration_quiet_hours: None,
            moltbook_research: false,
            revision:0,
            team:initial_team(),
            mode:"ready".into(),
            auto:false,
            next_phase:"iteration".into(),
            next_at:0,
            serial:0,
            jobs:vec![],
            memories:vec![],
            cycles:vec![],
            events:vec![],
            day:now()/86400,
            daily:0
        }
    }
}
impl State {
    pub fn id(&mut self)->u64 {self.serial+=1;self.serial}
    pub fn event(&mut self, s:impl Into<String>) {
        self.events.push((now(), s.into()));
    }
    #[expect(clippy::too_many_arguments, reason = "The scheduler and legacy room share one job constructor")]
    pub fn job(&mut self, member:&Member, prompt:String, role:&str, parent:Option<u64>, cycle:Option<u64>, edit:bool, workspace:Option<String>)->u64 {
        let id=self.id();
        self.jobs.push(Job {
            id,
            parent,
            cycle,
            actor:member.engine, profile:member.profile.clone(),
            member_id:member.id.clone(),
            addressed_as:member.name.clone(),
            position:member.position.clone(),
            stage:member.stage,
            role:role.into(),
            prompt,
            status:"queued".into(),
            created:now(),
            started:None,
            ended:None,
            output:String::new(),
            error:String::new(),
            usage:Usage::default(),
            edit,
            workspace,
            cancel:false,
            pid:None,
            exit_code:None,
            delivery:None,api_read:false, api_write:edit && self.room.policy.curl_write,
            separate_tree:edit && member.engine==Actor::Api && member.id!=LEAD_ID,
            extra_calls:0, sources:vec![],lookup:crate::online::Source::Off, changes:String::new()
        });
        self.event(format!("已将任务 #{id} 投递给 @{}", member.name));
        id
    }
    pub fn memory(&mut self, kind:&str, text:String, source:&str, task:Option<u64>, cycle:Option<u64>, verification:&str) {
        let id=self.id();
        self.memories.push(Memory {
            id,
            kind:kind.into(),
            text,
            time:now(),
            source:source.into(),
            task,
            cycle,
            verification:verification.into()
        });
    }
    pub fn get(&self, id:u64)->Result<&Job> {
        self.jobs.iter().find(|j|j.id==id).context("任务不存在")
    }
    pub fn get_mut(&mut self, id:u64)->Result<&mut Job> {
        self.jobs.iter_mut().find(|j|j.id==id).context("任务不存在")
    }
    pub fn current(&self)->Option<&Cycle> {
        self.cycles.last().filter(|c|c.ended.is_none())
    }
    pub fn recover(&mut self) {
        crate::studio::recover(self);
        let mut interrupted=false;
        for j in &mut self.jobs {
            if j.status=="running" {
                j.status="interrupted".into();
                j.pid=None;
                j.ended=Some(now());
                j.error="上次运行中断，检查工作树和输出后可手动重试".into();
                interrupted=true;
            }
        }
        if interrupted || self.mode=="pausing" {
            self.mode="paused".into();
            self.event("恢复检查完成，已暂停派单");
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn resolves_names_never_engine_aliases() {
        let mut t=initial_team();
        assert!(address("@Codex 工作", &t).is_err());
        assert_eq!(address("@小羽　查资料 @阿澈", &t).unwrap().0.id, "worker-1");
        t[1].name="Paper Fox".into();
        assert!(address("@小羽 旧名", &t).is_err());
        assert_eq!(address("@{paper fox} 开始", &t).unwrap().0.id, "worker-1");
        assert!(address("@{paper fox}开始", &t).is_err());
        assert!(validate_name("星野", &t, "worker-1").is_err());
    }
    #[test]
    fn old_member_and_job_decode_with_the_same_defaults() -> Result<()> {
        let mut s = State::default();
        let member = s.team[1].clone();
        s.job(&member, "旧任务".into(), "direct", None, None, false, None);
        let mut old = serde_json::to_value(&s)?;
        for key in ["team", "jobs"] {
            for item in old[key].as_array_mut().unwrap() {
                let fields = item.as_object_mut().unwrap();
                fields.remove("position");
                fields.remove("stage");
            }
        }
        let restored: State = serde_json::from_value(old)?;
        assert_eq!(restored.team[1].position, "项目成员");
        assert_eq!(restored.jobs[0].position, restored.team[1].position);
        assert_eq!(restored.jobs[0].stage, 1);
        assert_eq!(restored.team[1].stage, 1);
        Ok(())
    }

    #[test] fn crash_preserves_identity_and_queue() {
        let mut s=State::default(); let worker=s.team[1].clone();
        let id=s.job(&worker, "a".into(), "direct", None, None, false, None);
        s.get_mut(id).unwrap().status="running".into();
        s.job(&worker, "b".into(), "direct", None, None, false, None);
        s.team[1].name="新名字".into(); s.recover();
        assert_eq!(s.mode, "paused"); assert_eq!(s.jobs[0].status, "interrupted");
        assert_eq!(s.jobs[1].status, "queued");
        assert_eq!(s.jobs[1].member_id, s.team[1].id);
        assert_eq!(s.jobs[1].addressed_as, "小羽");
    }
}

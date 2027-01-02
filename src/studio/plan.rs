//! Plans are local proposals. A model cannot grant permissions, choose command
//! lines or substitute a path. Only the four editable fields cross the wire.
use super::*;
use std::collections::HashSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Edit {
    id: String,
    member_id: String,
    instruction: String,
    depends_on: Vec<String>,
}

fn ready(app: &App, m: &Member) -> bool {
    if app.sandbox || app.ready(m).is_err() {
        return false;
    }
    if m.engine != Actor::Api {
        return true;
    }
    let cfg = app.config();
    let p = app.defaults.effective(&cfg, m.engine, &m.profile);
    // Never send data to the suggested public gateway just because curl exists.
    !crate::wire::same_service(&p.endpoint, crate::defaults::BASE)
        || p.credential.is_some()
        || app.defaults.key(&cfg, &p.endpoint).is_some()
}

pub fn available(app: &App, team: &[Member]) -> Vec<String> {
    team
        .iter()
        .filter(|m| ready(app, m))
        .map(|m| m.id.clone())
        .collect()
}

pub(super) fn demo_member(id: &str) -> Result<Member> {
    let (engine, name) = match id {
        "codex" => (Actor::Codex, "Codex"),
        "claude" => (Actor::Claude, "Claude"),
        "agy" => (Actor::Agy, "agy"),
        _ => bail!("请选择内置模拟成员"),
    };
    Ok(Member {
        id: format!("offline-{id}"),
        name: format!("{name} · 模拟"),
        engine,
        profile: Profile {
            entry: simulator::ENTRY.into(),
            model: "离线模拟".into(),
            ..Default::default()
        },
        position: "本地模拟".into(),
        stage: 1,
    })
}

impl Run {
    pub(super) fn propose(app: &App, s: &mut State, p: &Request) -> Result<Self> {
        let goal = p.goal.trim();
        ensure!(
            (1..=4000).contains(&goal.chars().count()),
            "请填写 1 至 4000 字的任务目标"
        );
        ensure!(p.demo || !app.sandbox, "体验空间只允许离线模拟");
        ensure!(!p.demo || !p.edit, "模拟任务不能申请项目写入权限");
        ensure!(p.demo || !p.repair_demo, "自动注入偏差只限模拟任务");
        ensure!(
            p.check == "diff" || p.edit && matches!(p.check.as_str(), "cargo" | "node"),
            "该任务不允许此项检查"
        );
        let ids = if p.demo {
            vec!["agy".into(), "codex".into(), "claude".into()]
        } else {
            available(app, &s.team)
        };
        ensure!(
            !ids.is_empty(),
            "暂无可用成员，请在系统设置中配置命令行工具或文本模型密钥"
        );
        let writers: Vec<_> = ids
            .iter()
            .filter(|id| {
                s.team
                    .iter()
                    .any(|m| m.id == **id && (m.engine != Actor::Api || s.room.policy.curl_write))
            })
            .cloned()
            .collect();
        ensure!(
            !p.edit || !writers.is_empty(),
            "请配置命令行成员，或单独授权 API 编辑工作树"
        );
        let mut tasks = vec![];
        let mut add = |kind: &str,
                       title: &str,
                       instruction: &str,
                       member_id: &str,
                       write: bool,
                       deps: &[&str]| {
            tasks.push(Task {
                id: kind.into(),
                kind: kind.into(),
                title: title.into(),
                instruction: instruction.into(),
                member_id: member_id.into(),
                write,
                depends_on: deps.iter().map(|v| v.to_string()).collect(),
                jobs: vec![],
                correction: String::new(),
                status: "pending".into(),
            });
        };
        if p.demo {
            add(
                "spec",
                "明确需求",
                "提取标题和分钟数，确定页面与参数文件的约定。",
                "agy",
                false,
                &[],
            );
            add(
                "design",
                "制作界面",
                "生成自适应计时器界面，包含主题切换和键盘操作。",
                "codex",
                false,
                &["spec"],
            );
            add(
                "logic",
                "准备参数",
                "按目标设置初始分钟数和标题，写入配置。",
                "claude",
                false,
                &["spec"],
            );
            add(
                "review",
                "复核成品",
                "核对界面模板、标题和分钟数，把差异提交给本机验收。",
                "agy",
                false,
                &["design", "logic"],
            );
        } else if p.edit {
            let tests = goal.contains("测试") || goal.to_ascii_lowercase().contains("test");
            add("spec","约定改动范围","明确可复现的验收条件、兼容要求和接口契约。指定两项互不重叠的文件范围，分别交给实现与测试成员。",&ids[0],false,&[]);
            add("design",if tests{"实现与修复"}else{"实现核心功能"},"按约定完成主功能及错误处理。只改实现文件，保留原有接口。说明涉及的文件、依据和剩余风险。",&writers[0],true,&["spec"]);
            add("logic","补充回归测试","依据同一契约补充测试，覆盖正常和失败路径。只修改测试或独立的验证样例文件，不改功能代码。",&writers[1%writers.len()],true,&["spec"]);
            add("review","审查合并结果","对照原始目标复核合并后的实现和测试，列出具体文件、未覆盖的条件和风险。将未实际运行的检查标明为待验证。",&ids[0],false,&["design","logic"]);
        } else if ids.len() == 1 || goal.chars().count() < 16 {
            add(
                "spec",
                "分析并答复",
                "直接完成目标，给出可复核的结果和必要的下一步。没有材料支持的结论标记为未知。",
                &ids[0],
                false,
                &[],
            );
        } else {
            add(
                "spec",
                "确定交付标准",
                "提炼约束和验收标准，区分事实、假设和缺失信息。",
                &ids[0],
                false,
                &[],
            );
            add(
                "design",
                "提出方案",
                "提出可独立执行的方案，写清前提、步骤和判断依据。",
                &ids[1],
                false,
                &["spec"],
            );
            add(
                "logic",
                "独立复核风险",
                "从失败条件与反例独立分析风险，给出可检验的替代建议。",
                &ids[2 % ids.len()],
                false,
                &["spec"],
            );
            add(
                "review",
                "形成最终答复",
                "对照目标整合两方意见，解决分歧，直接给出完整交付内容，列出剩余不确定项。",
                &ids[0],
                false,
                &["design", "logic"],
            );
        }
        Ok(Self {
            id: s.id(),
            goal: goal.into(),
            demo: p.demo,
            edit: p.edit,
            check: p.check.clone(),
            repair_demo: p.repair_demo,
            created: now(),
            status: "draft".into(),
            tasks,
            version: 1,
            ..Self::default()
        })
    }

    pub(super) fn update(&mut self, edits: Vec<Edit>, version: u64) -> Result<()> {
        ensure!(
            self.status == "draft" && self.version == version,
            "计划已改变或已经开始，请刷新查看"
        );
        ensure!(self.tasks.len() == edits.len(), "任务数量不符");
        let mut seen = HashSet::new();
        for e in edits {
            ensure!(seen.insert(e.id.clone()), "任务 ID 重复");
            let task = self
                .tasks
                .iter_mut()
                .find(|x| x.id == e.id)
                .context("未知任务 ID")?;
            ensure!(
                (1..=3000).contains(&e.instruction.trim().chars().count()),
                "分工指令应为 1 至 3000 字"
            );
            ensure!(
                !self.demo || task.depends_on == e.depends_on,
                "演示模板的文件依赖不可调整"
            );
            ensure!(
                e.depends_on.iter().collect::<HashSet<_>>().len() == e.depends_on.len(),
                "请移除重复依赖"
            );
            task.member_id = e.member_id;
            task.instruction = e.instruction.trim().into();
            task.depends_on = e.depends_on;
        }
        self.order()?;
        self.version += 1;
        Ok(())
    }

    pub(super) fn authorize(&mut self, app: &App, s: &State) -> Result<()> {
        ensure!(self.demo || !app.sandbox, "体验空间只允许离线模拟");
        ensure!(
            !self.edit || s.room.policy.permission != crate::room::Permission::Read,
            "编辑权限已关闭，请在系统设置中核对权限"
        );
        let mut members = vec![];
        for t in &self.tasks {
            if self.demo {
                demo_member(&t.member_id)?;
                continue;
            }
            let m = s
                .team
                .iter()
                .find(|m| m.id == t.member_id)
                .context("团队成员不存在")?;
            ensure!(ready(app, m), "{} 尚未配置可用的调用入口或密钥", m.name);
            ensure!(
                !t.write || self.edit && (m.engine != Actor::Api || s.room.policy.curl_write),
                "请先在系统设置中开启 API 编辑工作树权限"
            );
            let mut m = m.clone();
            m.profile = app.defaults.effective(&app.config(), m.engine, &m.profile);
            if !members.iter().any(|p: &Member| p.id == m.id) {
                members.push(m);
            }
        }
        // Freeze concrete connections for this dispatch. Downstream tasks do
        // not silently switch providers when another tab edits a member.
        if self.status != "draft" && !self.members.is_empty() {
            for old in &self.members {
                ensure!(
                    members.iter().any(|m| m.id == old.id
                        && m.engine == old.engine
                        && m.profile == old.profile),
                    "成员连接已调整，请创建新计划重新确认"
                );
            }
        }
        self.members = members;
        Ok(())
    }

    /// Stable topological order for both dispatch and patch replay.
    pub(super) fn order(&self) -> Result<Vec<usize>> {
        let mut order = vec![];
        let mut seen = HashSet::new();
        while order.len() < self.tasks.len() {
            let i = self
                .tasks
                .iter()
                .position(|t| {
                    !seen.contains(&t.id) && t.depends_on.iter().all(|d| seen.contains(d))
                })
                .context("依赖包含循环或不存在的任务，请重新设置")?;
            seen.insert(&self.tasks[i].id);
            order.push(i);
        }
        Ok(order)
    }
}

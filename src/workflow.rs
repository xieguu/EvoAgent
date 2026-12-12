//! Persist the editing layout separately from the execution plan. Jobs take
//! an immutable snapshot of their dependencies when a batch is enqueued.
use crate::model::{Member,State};
use anyhow::{ensure,Context,Result};
use serde::{Serialize,Deserialize};
use std::collections::{BTreeMap,BTreeSet};

#[derive(Clone,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Node {
    pub member: String,
    pub x: f64,
    pub y: f64,
    pub enabled: bool,
    pub count: u8,
    pub prompt: String,
}
#[derive(Clone,Serialize,Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Canvas {
    pub id: String,
    pub revision: u64,
    pub name: String,
    pub nodes: Vec<Node>,
    pub edges: Vec<[String;2]>,
}
#[derive(Default)]
pub struct Step {
    pub upstream: BTreeSet<String>,
    pub stage: u16,
    pub count: u8,
    pub prompt: String,
}
impl Canvas {
    pub fn plan(&self, team:&[Member]) -> Result<BTreeMap<String,Step>> {
        ensure!(!self.id.is_empty() && self.id.len()<=64 && self.id.bytes().all(|c|c.is_ascii_alphanumeric()||c==b'-'),"工作流编号无效");
        ensure!((1..=48).contains(&self.name.trim().chars().count()),"请填写 1–48 字的工作流名称");
        ensure!(self.nodes.len()<=team.len() && self.nodes.len()<=128,"节点数量超出范围");
        let mut incoming=BTreeMap::<String,BTreeSet<String>>::new();
        for n in &self.nodes {
            ensure!(team.iter().any(|m|m.id==n.member),"团队成员已变更，请刷新后重新选择");
            ensure!(n.prompt.chars().count()<=1000 && (1..=4).contains(&n.count),"节点指令最多 1000 字，回答次数为 1–4");
            ensure!(n.x.abs()<=1_000_000. && n.y.abs()<=1_000_000.,"请整理画布后保存");
            ensure!(incoming.insert(n.member.clone(),BTreeSet::new()).is_none(),"同一成员在画布中只能出现一次");
        }
        for [from,to] in &self.edges {
            ensure!(from!=to && incoming.contains_key(from),"连线起点无效");
            ensure!(incoming.get_mut(to).context("连线终点无效")?.insert(from.clone()),"请移除重复连线");
        }
        let mut steps=BTreeMap::<String,Step>::new();
        while steps.len()!=self.nodes.len() {
            let before=steps.len();
            for n in &self.nodes {
                let parents=&incoming[&n.member];
                if steps.contains_key(&n.member)||!parents.iter().all(|p|steps.contains_key(p)) {continue}
                let mut step=Step{count:if n.enabled {n.count} else {0},prompt:n.prompt.trim().into(),..Default::default()};
                for p in parents {
                    let parent=&steps[p];
                    step.stage=step.stage.max(parent.stage);
                    step.upstream.extend(parent.upstream.iter().cloned());
                    if parent.count>0 {step.upstream.insert(p.clone());}
                }
                if n.enabled {step.stage+=1;}
                steps.insert(n.member.clone(),step);
            }
            ensure!(steps.len()>before,"工作流不能形成环路，请断开回到上游的连线");
        }
        steps.retain(|_,v|v.count>0);
        Ok(steps)
    }
}
pub fn save(s:&mut State,mut canvas:Canvas)->Result<()> {
    canvas.name=canvas.name.trim().into();
    canvas.plan(&s.team)?;
    let existing=s.workflows.iter().position(|f|f.id==canvas.id);
    ensure!(s.workflows.iter().all(|v|v.name!=canvas.name||v.id==canvas.id),"已有同名工作流，请更换名称");
    ensure!(existing.map(|i|s.workflows[i].revision).unwrap_or(0)==canvas.revision,"工作流已在其他页面更改，请重新载入或另存为副本");
    canvas.revision+=1;
    s.event(format!("已保存工作流「{}」",canvas.name));
    if let Some(i)=existing {s.workflows[i]=canvas;}
    else {ensure!(s.workflows.len()<100,"项目已有 100 个工作流");s.workflows.push(canvas);}
    Ok(())
}
pub fn remove(s:&mut State,id:&str,revision:u64)->Result<()> {
    let i=s.workflows.iter().position(|f|f.id==id&&f.revision==revision).context("工作流已变动，请刷新后重试")?;
    let old=s.workflows.remove(i);
    s.event(format!("已删除工作流「{}」",old.name));
    Ok(())
}

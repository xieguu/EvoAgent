use crate::model::*;
use anyhow::{ensure,Context,Result};
use serde::Deserialize;
use serde_json::Value;
use std::{fs,io::Write};

#[derive(Deserialize,serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    pub project_name:String,codex_path:String,claude_path:String,max_parallel_tasks:usize,task_timeout_secs:u64,
    iteration_interval_secs:Option<u64>,research_interval_secs:Option<u64>,iteration_goal:String,research_query:String,research_scope:Option<String>,
    max_calls_per_cycle:Option<u32>,max_calls_per_day:Option<u32>,daily_reported_usd_limit:Option<f64>,allow_cycle_edits:bool,
}
pub fn prepare(app:&App,v:Settings)->Result<(Config,Value)> {
    ensure!(!v.project_name.trim().is_empty() && v.project_name.chars().count()<=120,"请输入项目名称（最多 120 字）");
    ensure!((1..=32).contains(&v.max_parallel_tasks) && v.task_timeout_secs>0 && v.task_timeout_secs<=86400,"并发须为 1–32，超时须为 1–86400 秒");
    ensure!(v.max_calls_per_day!=Some(0) && v.max_calls_per_cycle!=Some(0) && v.daily_reported_usd_limit.is_none_or(|x|x.is_finite() && x>0.0),"额度须为正数或留空");
    ensure!(matches!(v.research_scope.as_deref(),None|Some("project"|"open")),"探索范围无效");
    let text=fs::read_to_string(&app.config_path)?;
    let mut doc:Value=serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
    let obj=doc.as_object_mut().context("配置须为 JSON 对象")?;
    obj.extend(serde_json::to_value(v)?.as_object().unwrap().clone());
    let cfg:Config=serde_json::from_value(doc.clone())?;
    ensure!(cfg.project_root==app.config().project_root,"项目路径已经更改，请重新启动");
    Ok((cfg,doc))
}
pub fn update(app:&App,v:Settings)->Result<()> {
    let _guard=app.config_lock.lock().unwrap();
    let (cfg,doc)=prepare(app,v)?;
    let mut tmp=tempfile::NamedTempFile::new_in(app.config_path.parent().context("配置文件目录不存在")?)?;
    serde_json::to_writer_pretty(&mut tmp,&doc)?;writeln!(tmp)?;tmp.as_file().sync_all()?;
    let _folders=app.folder_lock.lock().unwrap();
    crate::members::session::rename_with_config(app,&cfg.project_name,|| {
        tmp.persist(&app.config_path)?;
        Ok(())
    })?;
    *app.live.write().unwrap()=std::sync::Arc::new(cfg);
    app.change(|s|{s.event("已更新项目运行设置"); Ok(())})
}

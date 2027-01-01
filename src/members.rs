use crate::{model::*, Reply};
use anyhow::{ensure,Context,Result};
use axum::{extract::State as Shared,Json};
use serde::Deserialize;
use serde_json::{json,Value};
use std::{fs,io::Write,path::{Path,PathBuf}};

pub(crate) mod session;
#[cfg(test)]
mod tests;

#[derive(Deserialize)]
pub struct Input {
    id:Option<String>, name:String, engine:Option<Actor>, position:Option<String>, stage:Option<u16>,
    profile:Option<Profile>, api_key:Option<String>, #[serde(default)] clear_key:bool,
}
#[derive(Deserialize)]
pub struct TestInput { id:String }

pub(crate) fn is_link(meta:&fs::Metadata)->bool {
    #[cfg(windows)] {use std::os::windows::fs::MetadataExt; meta.file_attributes() & 0x400 != 0}
    #[cfg(not(windows))] {meta.file_type().is_symlink()}
}

fn owner_id(dir:&Path)->Option<String> {
    let marker=dir.join("member.json");
    let meta=fs::symlink_metadata(&marker).ok()?;
    if !meta.is_file() || is_link(&meta) || meta.len()>65536 {return None;}
    let value:Value=serde_json::from_slice(&fs::read(marker).ok()?).ok()?;
    if value["format"]!="evo-member-v1" {return None;}
    value["member"]["id"].as_str().map(str::to_owned)
}
fn owned(root:&Path,m:&Member)->Result<Option<PathBuf>> {
    validate_name(&m.name,&[],&m.id)?;
    let dir=root.join(format!("@{}",m.name));
    let meta=match fs::symlink_metadata(&dir) {
        Ok(v)=>v, Err(e) if e.kind()==std::io::ErrorKind::NotFound=>return Ok(None), Err(e)=>return Err(e.into()),
    };
    ensure!(meta.is_dir() && !is_link(&meta),"成员目录是链接或文件：{}",dir.display());
    let valid=owner_id(&dir).as_deref()==Some(m.id.as_str());
    ensure!(valid,"同名目录已存在且不属于该成员：{}",dir.display());
    Ok(Some(dir))
}
pub(crate) fn write_json(dir:&Path,name:&str,doc:Value)->Result<()> {
    let mut tmp=tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer_pretty(&mut tmp,&doc)?;writeln!(tmp)?;tmp.as_file().sync_all()?;
    tmp.persist(dir.join(name))?;Ok(())
}
fn sync_member(root:&Path,m:&Member,prev:Option<&Member>)->Result<PathBuf> {
    let dest=root.join(format!("@{}",m.name));
    let current=owned(root,m)?;
    let mut source=None;
    if let Some(old)=prev.filter(|p|p.name!=m.name) { source=owned(root,old)?; }
    if source.is_none() && current.is_none() {
        // Also recover a committed rename after an interruption between the DB and directory updates.
        for item in fs::read_dir(root)? {
            let item=item?;
            if !item.file_name().to_string_lossy().starts_with('@') {continue;}
            let meta=fs::symlink_metadata(item.path())?;
            if meta.is_dir() && !is_link(&meta) && owner_id(&item.path()).as_deref()==Some(&m.id) {
                ensure!(source.is_none(),"同一成员对应多个目录，请检查");
                source=Some(item.path());
            }
        }
    }
    let mut public=m.clone();public.profile.credential=None;
    let doc=json!({"format":"evo-member-v1","coordinator":m.id==LEAD_ID,"member":public});
    if let Some(src)=source {
        if current.is_some() {ensure!(src.canonicalize()?==dest.canonicalize()?,"成员已有两个目录，请检查");}
        fs::rename(src,&dest).context("无法移动成员目录")?;
    } else if current.is_none() {
        let stage=tempfile::Builder::new().prefix(".evo-member-").tempdir_in(root)?;
        write_json(stage.path(),"member.json",doc)?;
        fs::rename(stage.path(),&dest).context("无法创建成员目录")?;
        return Ok(dest);
    }
    write_json(&dest,"member.json",doc)?;
    Ok(dest)
}
fn write_job(dir:&Path,j:&Job)->Result<()> {
    write_json(dir,&format!("task-{}.json",j.id),json!({
        "id":j.id,"parent":j.parent,"name":j.addressed_as,"position":j.position,"stage":j.stage,
        "workspace":j.workspace,"changes":j.changes,"edit":j.edit,"delivery":j.delivery,"extra_calls":j.extra_calls,
        "method":j.actor,"model":j.profile.model,"kind":j.role,"task":j.prompt,"status":j.status,
        "created":j.created,"started":j.started,"ended":j.ended,"reply":j.output,"error":j.error,"usage":j.usage
    }))
}
pub fn archive(app:&App,id:u64)->Result<()> {
    let _guard=app.folder_lock.lock().unwrap();
    let root=session::current(app)?;
    let s=app.state.lock().unwrap();
    let j=s.get(id)?;
    let m=s.team.iter().find(|m|m.id==j.member_id).context("成员不存在")?;
    let dir=owned(&root,m)?.context("成员目录不存在")?;
    write_job(&dir,j)
}
pub fn restore_folders(app:&App)->Result<()> {
    let _guard=app.folder_lock.lock().unwrap();
    let root=session::current(app)?;
    let snapshot=app.snapshot();
    for m in &snapshot.team {
        let result=(||->Result<()> {
            let dir=sync_member(&root,m,None)?;
            for j in snapshot.jobs.iter().filter(|j|j.member_id==m.id && j.ended.is_some() && !crate::studio::managed(j)) {
                if !dir.join(format!("task-{}.json",j.id)).is_file() { write_job(&dir,j)?; }
            }
            Ok(())
        })();
        if let Err(e)=result { let _=app.change(|s|{s.event(format!("成员目录 @{}：{e:#}",m.name));Ok(())}); }
    }
    Ok(())
}
pub async fn save(Shared(app):Shared<App>,Json(req):Json<Input>)->Reply {
    let _guard=app.folder_lock.lock().unwrap();
    let root=session::current(&app)?;
    let (m,old)=app.change_key(|s,key|{
        let id=req.id.clone().unwrap_or_else(||format!("member-{}",s.id()));
        let old=s.team.iter().find(|m|m.id==id).cloned();
        ensure!(req.id.is_none() || old.is_some(),"成员不存在");
        let name=req.name.trim(); validate_name(name,&s.team,&id)?;
        let actor=req.engine.or_else(||old.as_ref().map(|m|m.engine)).context("请选择调用方式")?;
        ensure!(actor!=Actor::Lead,"请选择有效的调用方式");
        let title=req.position.as_deref().or_else(||old.as_ref().map(|m|m.position.as_str())).unwrap_or("项目成员").trim();
        let title=if title.is_empty(){"项目成员"}else{title};
        ensure!(title.chars().count()<=80 && !title.chars().any(char::is_control),"职位须为 1–80 个字符");
        let stage=req.stage.or_else(||old.as_ref().map(|m|m.stage)).unwrap_or(1);
        ensure!((1..=999).contains(&stage),"执行顺序须为 1–999 的整数");
        let previous=old.as_ref().map(|m|&m.profile);
        let mut profile=req.profile.clone().or_else(||previous.cloned()).unwrap_or_default();
        profile.credential=None;
        if actor==Actor::Api {
            profile.entry.clear();
            let resolved=app.defaults.effective(&app.config(),actor,&profile);
            profile.credential=previous.filter(|p|!req.clear_key && crate::wire::same_service(&p.endpoint,&resolved.endpoint)).and_then(|p|p.credential);
            // Pin stored keys to a concrete service even when the address was inherited.
            if profile.credential.is_some() || req.api_key.as_deref().is_some_and(|v|!v.trim().is_empty()) {
                profile.endpoint=resolved.endpoint;
            }
        }
        profile.validate(actor)?;
        if let Some(token)=req.api_key.as_deref().map(str::trim).filter(|s|!s.is_empty()) {
            ensure!(actor==Actor::Api && token.len()<=8192 && !token.chars().any(char::is_control),"API 密钥无效");
            validate_endpoint(&profile.endpoint)?;
            let reference=s.id();profile.credential=Some(reference);*key=Some((reference,token.to_owned()));
        }
        let m=Member{id:id.clone(),name:name.into(),position:title.into(),stage,engine:actor,profile};
        owned(&root,&m)?;
        if let Some(old)=old.as_ref().filter(|p|p.name!=m.name) {owned(&root,old)?;}
        if let Some(item)=s.team.iter_mut().find(|m|m.id==id) {*item=m.clone();} else {s.team.push(m.clone());}
        s.event(format!("已保存 @{name} 的职位和调用设置")); Ok((m,old))
    })?;
    let warning=sync_member(&root,&m,old.as_ref()).err().map(|e|format!("成员设置已保存，目录同步失败：{e:#}"));
    if let Some(msg)=&warning {app.change(|s|{s.event(msg);Ok(())})?;}
    Ok(Json(json!({"ok":true,"id":m.id,"folder_warning":warning})))
}

pub async fn probe(Shared(app):Shared<App>, Json(input):Json<TestInput>)->Reply {
    let id=app.change(|s|{
        let m=s.team.iter().find(|m|m.id==input.id).context("成员不存在")?.clone();
        ensure!(!s.jobs.iter().any(|j|j.member_id==m.id && j.role=="probe" && matches!(j.status.as_str(),"queued"|"running")),"该成员已有进行中的响应测试");
        Ok(s.job(&m,"这是一个连接测试。请只回复 EVO_OK。".into(),"probe",None,None,false,None))
    })?;
    Ok(Json(json!({"id":id})))
}

pub fn sync_order(app:&App)->Result<()> {
    let _guard=app.folder_lock.lock().unwrap();
    let root=session::current(app)?;
    let team=app.state.lock().unwrap().team.clone();
    for m in team{
        if let Err(error)=sync_member(&root,&m,None){
            let _=app.change(|s|{s.event(format!("顺序已保存，@{} 目录同步失败：{error}",m.name));Ok(())});
        }
    }
    Ok(())
}

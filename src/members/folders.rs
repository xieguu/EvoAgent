//! Member exports belong to the current session. Hold folder_lock across
//! ownership checks and moves, and keep disk writes outside the state lock.
use crate::{
    model::{validate_name, Job, Member, LEAD_ID},
    projects::{
        files::{is_link, regular, write_json},
        session, App,
    },
};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
};

struct Folder {
    path: PathBuf,
    marker: Value,
}

fn read_marker(path: &Path) -> Result<Value> {
    let file = path.join("member.json");
    let meta = fs::symlink_metadata(&file)?;
    ensure!(
        meta.is_file() && !is_link(&meta) && meta.len() <= 65536,
        "成员标记文件无效"
    );
    let doc: Value = serde_json::from_slice(&fs::read(file)?)?;
    ensure!(doc["format"] == "evo-member-v1", "成员标记格式无效");
    Ok(doc)
}

fn owned(root: &Path, m: &Member) -> Result<Option<Folder>> {
    validate_name(&m.name, &[], &m.id)?;
    let path = root.join(format!("@{}", m.name));
    let meta = match fs::symlink_metadata(&path) {
        Ok(v) => v,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    ensure!(
        meta.is_dir() && !is_link(&meta),
        "成员目录是链接或文件：{}",
        path.display()
    );
    let marker =
        read_marker(&path).with_context(|| format!("无法确认成员目录归属：{}", path.display()))?;
    ensure!(
        marker["member"]["id"] == m.id,
        "同名目录已存在且不属于该成员：{}",
        path.display()
    );
    Ok(Some(Folder { path, marker }))
}

fn locate(root: &Path, m: &Member, prev: Option<&Member>) -> Result<Option<Folder>> {
    let current = owned(root, m)?;
    if let Some(old) = prev.filter(|p| p.name != m.name) {
        if let Some(source) = owned(root, old)? {
            if let Some(dest) = current {
                // A case-only rename can refer to the same directory on Windows.
                ensure!(
                    source.path.canonicalize()? == dest.path.canonicalize()?,
                    "成员已有两个目录，请检查"
                );
            }
            return Ok(Some(source));
        }
    }
    if current.is_some() {
        return Ok(current);
    }

    // Recover a committed rename interrupted before the directory move.
    let mut source = None;
    for item in fs::read_dir(root)? {
        let item = item?;
        if !item.file_name().to_string_lossy().starts_with('@') {
            continue;
        }
        let path = item.path();
        let meta = fs::symlink_metadata(&path)?;
        if !meta.is_dir() || is_link(&meta) {
            continue;
        }
        // Unrelated @ folders may contain arbitrary user files.
        let Ok(marker) = read_marker(&path) else {
            continue;
        };
        if marker["member"]["id"] == m.id {
            ensure!(source.is_none(), "同一成员对应多个目录，请检查");
            source = Some(Folder { path, marker });
        }
    }
    Ok(source)
}

pub(super) fn check_member(root: &Path, m: &Member, prev: Option<&Member>) -> Result<()> {
    locate(root, m, prev)?;
    Ok(())
}

pub(super) fn sync_member(root: &Path, m: &Member, prev: Option<&Member>) -> Result<PathBuf> {
    let dest = root.join(format!("@{}", m.name));
    let mut public = m.clone();
    public.profile.credential = None;
    let doc = json!({"format":"evo-member-v1","coordinator":m.id==LEAD_ID,"member":public});
    if let Some(source) = locate(root, m, prev)? {
        if source.path != dest {
            fs::rename(&source.path, &dest).context("无法移动成员目录")?;
        }
        if source.marker != doc {
            write_json(&dest, "member.json", doc)?;
        }
    } else {
        let stage = tempfile::Builder::new()
            .prefix(".evo-member-")
            .tempdir_in(root)?;
        write_json(stage.path(), "member.json", doc)?;
        fs::rename(stage.path(), &dest).context("无法创建成员目录")?;
    }
    Ok(dest)
}

fn task_document(j: &Job) -> Value {
    json!({
        "id":j.id,"parent":j.parent,"name":j.addressed_as,"position":j.position,"stage":j.stage,
        "workspace":j.workspace,"changes":j.changes,"edit":j.edit,"delivery":j.delivery,"extra_calls":j.extra_calls,
        "method":j.actor,"model":j.profile.model,"kind":j.role,"task":j.prompt,"status":j.status,
        "created":j.created,"started":j.started,"ended":j.ended,"reply":j.output,"error":j.error,"usage":j.usage
    })
}

pub fn archive(app: &App, id: u64) -> Result<()> {
    let _guard = app.folder_lock.lock().unwrap();
    let root = session::current(app)?;
    let (member, doc) = {
        let state = app.state.lock().unwrap();
        let job = state.get(id)?;
        let member = state
            .team
            .iter()
            .find(|m| m.id == job.member_id)
            .context("成员不存在")?;
        (member.clone(), task_document(job))
    };
    let folder = owned(&root, &member)?.context("成员目录不存在")?;
    write_json(&folder.path, &format!("task-{id}.json"), doc)
}

fn restore_member(app: &App, root: &Path, member: &Member, jobs: &[(usize, u64)]) -> Result<()> {
    let dir = sync_member(root, member, None)?;
    for &(index, id) in jobs {
        let name = format!("task-{id}.json");
        if regular(&dir.join(&name))? {
            continue;
        }
        let doc = {
            let state = app.state.lock().unwrap();
            let job = state
                .jobs
                .get(index)
                .filter(|job| job.id == id && job.member_id == member.id)
                .context("恢复成员记录时任务已变更")?;
            task_document(job)
        };
        write_json(&dir, &name, doc)?;
    }
    Ok(())
}

pub fn restore_folders(app: &App) -> Result<()> {
    let _guard = app.folder_lock.lock().unwrap();
    let root = session::current(app)?;
    // Restore runs before dispatch. Record both index and ID so a job is
    // rechecked before export without cloning conversations or task bodies.
    let (team, jobs) = {
        let state = app.state.lock().unwrap();
        let mut jobs: HashMap<_, Vec<_>> = state
            .team
            .iter()
            .map(|m| (m.id.clone(), Vec::new()))
            .collect();
        for (index, job) in state.jobs.iter().enumerate() {
            if job.ended.is_some() && !crate::studio::managed(job) {
                if let Some(items) = jobs.get_mut(&job.member_id) {
                    items.push((index, job.id));
                }
            }
        }
        (state.team.clone(), jobs)
    };
    for member in team {
        if let Err(error) = restore_member(app, &root, &member, &jobs[&member.id]) {
            app.change(|s| {
                s.event(format!("成员目录 @{}：{error:#}", member.name));
                Ok(())
            })?;
        }
    }
    Ok(())
}

pub fn sync_order(app: &App) -> Result<()> {
    let _guard = app.folder_lock.lock().unwrap();
    let root = session::current(app)?;
    let team = app.state.lock().unwrap().team.clone();
    for member in team {
        if let Err(error) = sync_member(&root, &member, None) {
            app.change(|s| {
                s.event(format!(
                    "顺序已保存，@{} 目录同步失败：{error:#}",
                    member.name
                ));
                Ok(())
            })?;
        }
    }
    Ok(())
}

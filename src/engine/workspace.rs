//! Decide which tasks share a checkout and validate ownership before any write.
use crate::{
    git::{self, Git, Worktree},
    model::{Actor, Job, State},
    projects::App,
};
use anyhow::{ensure, Context, Result};
use std::path::{Path, PathBuf};

pub(super) fn worktree_group(job: &Job) -> u64 {
    if job.separate_tree {
        job.id
    } else {
        job.cycle.or(job.parent).unwrap_or(job.id)
    }
}

pub(crate) fn check_worktree_path<'p>(app: &App, path: &'p Path) -> Result<&'p str> {
    let base = app.data.join("worktrees");
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .context("工作树名称异常")?;
    ensure!(
        name.starts_with("task-") && path.parent() == Some(base.as_path()),
        "工作树 {} 不属于当前会话，请先保留原有修改，再重新投递任务",
        path.display()
    );
    ensure!(
        path.is_dir() && base.canonicalize()? == base && path.canonicalize()? == path,
        "工作树 {} 已移动或路径异常，请核对原有修改后重新投递任务",
        path.display()
    );
    Ok(name)
}

async fn verify_tree(app: &App, path: &Path) -> Result<()> {
    let name = check_worktree_path(app, path)?;
    ensure!(
        git::text(path, &["branch", "--show-current"]).await?.trim() == format!("evo/{name}"),
        "工作树分支发生变化，请核对任务记录"
    );
    Ok(())
}
pub(super) async fn prepare_workspace(app: &App, job: &Job) -> Result<PathBuf> {
    if let Some(w) = &job.workspace {
        let p = PathBuf::from(w);
        ensure!(p.is_dir(), "工作树已移走，请检查任务记录");
        if job.edit {
            verify_tree(app, &p).await?;
        }
        return Ok(p);
    }
    if !job.edit {
        return Ok(app.root.clone());
    }
    let group = worktree_group(job);
    let base = app.data.join("worktrees");
    std::fs::create_dir_all(&base)?;
    ensure!(base.canonicalize()? == base, "工作树目录不能是链接");
    let path = base.join(format!("task-{group}"));
    let branch = format!("evo/task-{group}");
    if path.exists() {
        ensure!(
            git::text(&path, &["branch", "--show-current"])
                .await?
                .trim()
                == branch,
            "同名工作目录不属于预期分支"
        );
    } else {
        Git::new(&app.root)
            .add_worktree(&path, Worktree::Branch(&branch))
            .await
            .context("无法创建独立工作树。请确认 Git 已安装、项目已有一次提交，且数据目录可写")?;
    }
    verify_tree(app, &path).await?;
    app.change(|s| {
        let w = path.to_string_lossy().into_owned();
        s.get_mut(job.id)?.workspace = Some(w.clone());
        if job.separate_tree {
            return Ok(());
        }
        if let Some(id) = job.cycle {
            if let Some(c) = s.cycles.iter_mut().find(|c| c.id == id) {
                c.workspace = Some(w.clone());
            }
        }
        // Later read-only review jobs for the same plan see the actual worktree.
        for j in &mut s.jobs {
            if j.status == "queued"
                && !j.separate_tree
                && ((job.cycle.is_some() && j.cycle == job.cycle)
                    || (job.parent.is_some() && j.parent == job.parent))
            {
                j.workspace = Some(w.clone());
            }
        }
        Ok(())
    })?;
    Ok(path)
}
pub(super) fn write_allowed(app: &App, s: &State, job: &Job) -> bool {
    job.edit
        && !job.cancel
        && if job.cycle.is_some() {
            app.config().allow_cycle_edits
        } else {
            s.room.policy.permission != crate::room::Permission::Read
        }
}
pub(crate) fn check_api_write(app: &App, id: u64) -> Result<()> {
    let s = app.state.lock().unwrap();
    let j = s.get(id)?;
    ensure!(
        j.status == "running"
            && j.actor == Actor::Api
            && j.api_write
            && s.room.policy.curl_write
            && write_allowed(app, &s, j),
        "API 编辑权限已关闭或任务已停止"
    );
    Ok(())
}

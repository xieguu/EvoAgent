//! Session ownership and path checks for project data and member exports.
use super::{
    files::{is_link, write_json},
    App,
};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};

const MARKER: &str = ".evo-project.json";

pub(crate) fn path(config: &Path, name: &str) -> PathBuf {
    config.with_file_name("session").join(name)
}

pub(crate) fn validate_name(name: &str) -> Result<()> {
    ensure!(
        !name.trim().is_empty()
            && !name.ends_with(['.', ' '])
            && !name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
            && !name.chars().any(char::is_control),
        "项目名称必须是有效的单个文件夹名称，不能含路径分隔符或以点、空格结尾"
    );
    let stem = name
        .split('.')
        .next()
        .unwrap()
        .trim_end()
        .to_ascii_uppercase();
    let device = matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) || stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"))
        .is_some_and(|n| {
            matches!(
                n,
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
            )
        });
    ensure!(!device, "项目名称不能使用 Windows 保留设备名");
    Ok(())
}

pub(crate) fn directory(dir: &Path) -> Result<()> {
    let meta =
        fs::symlink_metadata(dir).with_context(|| format!("无法访问会话目录 {}", dir.display()))?;
    ensure!(
        meta.is_dir() && !is_link(&meta),
        "会话目录是链接或文件：{}",
        dir.display()
    );
    Ok(())
}

fn check_base(base: &Path, target: &Path) -> Result<()> {
    directory(base)?;
    let real = base.canonicalize()?;
    ensure!(
        !real.starts_with(target) && !target.starts_with(&real),
        "session 目录不能与目标项目重叠，请将 EvoAgent 配置放在目标项目外"
    );
    Ok(())
}

// Member IDs and job numbers restart in every project. A matching display name
// alone must not allow one project to overwrite another project's history.
pub(crate) fn owner(dir: &Path) -> Result<PathBuf> {
    directory(dir)?;
    let marker = dir.join(MARKER);
    let meta = fs::symlink_metadata(&marker)
        .with_context(|| format!("会话目录缺少项目标记，无法确认归属：{}", dir.display()))?;
    ensure!(
        meta.is_file() && !is_link(&meta) && meta.len() <= 256 * 1024,
        "会话项目标记无效"
    );
    let doc: Value = serde_json::from_slice(&fs::read(marker)?)?;
    let root = PathBuf::from(doc["root"].as_str().context("会话项目路径缺失")?);
    ensure!(
        doc["format"] == "evo-session-v1" && root.is_absolute(),
        "会话项目标记无效"
    );
    Ok(root)
}

fn check_owner(dir: &Path, target: &Path) -> Result<()> {
    ensure!(
        owner(dir)? == target,
        "同名会话目录已绑定其他项目，请更换项目名称或使用独立配置目录：{}",
        dir.display()
    );
    Ok(())
}

// Only directories created by EvoAgent participate in project selection.
pub(crate) fn entries(
    config: &Path,
    mut warn: impl FnMut(String),
) -> Result<Vec<(PathBuf, PathBuf)>> {
    let base = config.with_file_name("session");
    if !base.try_exists()? {
        return Ok(Vec::new());
    }
    directory(&base)?;
    let mut entries = Vec::new();
    for item in fs::read_dir(&base)? {
        let dir = item?.path();
        let meta = fs::symlink_metadata(&dir)?;
        if meta.is_dir() && !is_link(&meta) && dir.join(MARKER).try_exists()? {
            match owner(&dir) {
                Ok(root) => entries.push((dir, root)),
                Err(e) => warn(format!(
                    "无法识别会话目录 {}，请检查项目标记。{e:#}",
                    dir.display()
                )),
            }
        }
    }
    entries.sort();
    Ok(entries)
}

pub(crate) fn prepare(config: &Path, name: &str, target: &Path) -> Result<()> {
    prepare_with(config, name, target, |_| Ok(()))
}

// Publish new sessions only after all requested legacy data has been
// validated and copied. Never replace an existing member export directory.
pub(super) fn prepare_with(
    config: &Path,
    name: &str,
    target: &Path,
    initialize: impl FnOnce(&Path) -> Result<()>,
) -> Result<()> {
    validate_name(name)?;
    let home = config
        .parent()
        .context("配置文件目录不存在")?
        .canonicalize()?;
    ensure!(
        !home.starts_with(target),
        "EvoAgent 配置与 session 必须位于目标项目外"
    );
    let base = home.join("session");
    if !base.try_exists()? {
        fs::create_dir(&base).context("无法在 EvoAgent 配置旁创建 session 目录")?;
    }
    check_base(&base, target)?;
    let dir = base.join(name);
    if dir.try_exists()? {
        check_owner(&dir, target)?;
        initialize(&dir)?;
    } else {
        let stage = tempfile::Builder::new()
            .prefix(".evo-session-")
            .tempdir_in(&base)?;
        initialize(stage.path())?;
        write_json(
            stage.path(),
            MARKER,
            json!({"format":"evo-session-v1","root":target}),
        )?;
        fs::rename(stage.path(), &dir).context("无法创建项目会话目录")?;
    }
    check_owner(&dir, target)
}

// Recheck both levels under folder_lock in case a directory was replaced
// with a symlink or Windows junction while the service was running.
pub(crate) fn verify(dir: &Path, target: &Path) -> Result<()> {
    check_base(dir.parent().context("缺少 session 目录")?, target)?;
    check_owner(dir, target)
}

pub(crate) fn current(app: &App) -> Result<PathBuf> {
    ensure!(!app.sandbox, "离线演示不保存项目成员文件");
    let dir = app.session_dir();
    verify(&dir, &app.root)?;
    Ok(dir)
}

pub(crate) fn rename_target(app: &App, name: &str) -> Result<PathBuf> {
    validate_name(name)?;
    let old = current(app)?;
    let new = old.with_file_name(name);
    if new.try_exists()? {
        directory(&new)?;
        ensure!(
            old.canonicalize()? == new.canonicalize()?,
            "同名会话目录已存在：{}",
            new.display()
        );
    }
    Ok(new)
}

pub(crate) fn rename_with_config(
    app: &App,
    name: &str,
    persist: impl FnOnce() -> Result<()>,
) -> Result<()> {
    if name == app.config().project_name {
        return persist();
    }
    ensure!(!app.managed, "移动项目数据前需要关闭数据库");
    let old = app.session_dir();
    let new = rename_target(app, name)?;
    fs::rename(&old, &new).context("无法重命名项目会话目录")?;
    if let Err(error) = persist() {
        fs::rename(&new, &old)
            .with_context(|| format!("配置保存失败（{error:#}），还原会话目录也失败"))?;
        return Err(error);
    }
    Ok(())
}

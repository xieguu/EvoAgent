//! Import the old single-project store only after checking its recorded owner.
//! redb may repair a file while opening it. Never give redb the original file.
use crate::{
    members::{is_link, session},
    model::TABLE,
};
use anyhow::{ensure, Context, Result};
use redb::Database;
use serde_json::Value;
use std::{
    fs::{self, File},
    io::{self, Seek},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub(super) fn regular(path: &Path) -> Result<bool> {
    let meta = match fs::symlink_metadata(path) {
        Ok(meta) => meta,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err.into()),
    };
    ensure!(
        meta.is_file() && !is_link(&meta),
        "文件路径异常：{}",
        path.display()
    );
    Ok(true)
}

fn snapshot(source: &Path, dest: &mut File) -> Result<PathBuf> {
    io::copy(&mut File::open(source)?, dest)?;
    dest.rewind()?;
    let db = Database::builder().create_file(dest.try_clone()?)?;
    let tx = db.begin_read()?;
    let table = tx.open_table(TABLE)?;
    let root = table.get("root")?.context("旧数据库缺少项目路径")?;
    Ok(PathBuf::from(std::str::from_utf8(root.value())?))
}

pub(super) fn database_root(data: &Path) -> Result<Option<PathBuf>> {
    let file = data.join("state.redb");
    if !regular(&file)? {
        return Ok(None);
    }
    snapshot(&file, &mut tempfile::tempfile()?).map(Some)
}

pub(super) fn room_root(data: &Path) -> Result<Option<PathBuf>> {
    let file = data.join("shared-room.json");
    if !regular(&file)? {
        return Ok(None);
    }
    let text = fs::read_to_string(file)?;
    let doc: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
    let path = PathBuf::from(doc["root"].as_str().context("旧会话缺少项目路径")?);
    Ok(Some(path.canonicalize().unwrap_or(path)))
}

fn copy_file(source: &Path, dest: &Path) -> Result<()> {
    ensure!(regular(source)?, "旧文件不存在：{}", source.display());
    if !regular(dest)? {
        let mut tmp = NamedTempFile::new_in(dest.parent().unwrap())?;
        io::copy(&mut File::open(source)?, tmp.as_file_mut())?;
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(dest)?;
    }
    Ok(())
}

fn copy_folder(source: &Path, dest: &Path) -> Result<()> {
    if !source.try_exists()? {
        return Ok(());
    }
    session::directory(source)?;
    ensure!(
        !dest.starts_with(source.canonicalize()?),
        "旧数据与新项目目录不能嵌套"
    );
    if !dest.try_exists()? {
        fs::create_dir(dest)?;
    }
    session::directory(dest)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let next = dest.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_folder(&entry.path(), &next)?;
        } else {
            copy_file(&entry.path(), &next)?;
        }
    }
    Ok(())
}

pub(super) fn import(
    data: &Path,
    dir: &Path,
    root: &Path,
    database: bool,
    room: bool,
) -> Result<()> {
    if room {
        ensure!(
            room_root(data)?.as_deref() == Some(root),
            "旧会话路径已变更"
        );
        copy_file(
            &data.join("shared-room.json"),
            &dir.join("shared-room.json"),
        )?;
    }
    if database {
        let mut tmp = NamedTempFile::new_in(dir)?;
        let file = data.join("state.redb");
        ensure!(
            regular(&file)? && snapshot(&file, tmp.as_file_mut())? == root,
            "旧数据库路径已变更"
        );
        // Worktrees stay registered at their original paths. The database
        // holds their absolute addresses as well as the saved deliveries.
        for folder in ["logs", "images"] {
            copy_folder(&data.join(folder), &dir.join(folder))?;
        }
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(dir.join("state.redb"))?;
    }
    Ok(())
}

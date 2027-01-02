//! Import the old single-project store only after checking its recorded owner.
//! redb may repair a file while opening it. Never give redb the original file.
use super::{files::regular, session, TABLE};
use anyhow::{ensure, Context, Result};
use redb::Database;
use serde::Deserialize;
use std::{
    fs::{self, File},
    io::{self, Seek, Write},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

// A backup can be repaired or replaced between project selection attempts.
// Keep discovery local to one request and recheck each copy before publishing.
pub(super) struct Sources {
    pub database: Option<PathBuf>,
    pub room: Option<PathBuf>,
    pub warnings: Vec<String>,
}

impl Sources {
    pub fn inspect(data: &Path) -> Self {
        let mut warnings = Vec::new();
        let mut inspect = |name: &str, result: Result<Option<PathBuf>>| match result {
            Ok(root) => root,
            Err(err) => {
                warnings.push(format!(
                    "无法识别旧数据 {}，未导入：{err:#}",
                    data.join(name).display()
                ));
                None
            }
        };
        Self {
            database: inspect("state.redb", database_root(data)),
            room: inspect("shared-room.json", room_root(data)),
            warnings,
        }
    }
}

// Discovery must still identify the owner when its state cannot be decoded.
// Otherwise a damaged backup could look like a project with no data to import.
fn snapshot(source: &Path, dest: &mut File, importing: Option<&Path>) -> Result<PathBuf> {
    io::copy(&mut File::open(source)?, dest)?;
    dest.rewind()?;
    let db = Database::builder().create_file(dest.try_clone()?)?;
    let tx = db.begin_read()?;
    let table = tx.open_table(TABLE)?;
    let root = table.get("root")?.context("旧数据库缺少项目路径")?;
    let root = PathBuf::from(std::str::from_utf8(root.value())?);
    ensure!(root.is_absolute(), "旧数据库中的项目路径无效");
    if let Some(expected) = importing {
        ensure!(root == expected, "旧数据库路径已变更");
        let bytes = table
            .get("state")?
            .context("旧数据库 state.redb 缺少项目状态")?;
        super::app::decode_state(bytes.value())?;
    }
    Ok(root)
}

fn database_root(data: &Path) -> Result<Option<PathBuf>> {
    let file = data.join("state.redb");
    if !regular(&file)? {
        return Ok(None);
    }
    snapshot(&file, &mut tempfile::tempfile()?, None).map(Some)
}

fn room_root(data: &Path) -> Result<Option<PathBuf>> {
    let file = data.join("shared-room.json");
    if !regular(&file)? {
        return Ok(None);
    }
    let text = fs::read_to_string(file)?;
    #[derive(Deserialize)]
    struct Owner {
        root: PathBuf,
    }
    let Owner { root: path } = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
    ensure!(!path.as_os_str().is_empty(), "旧会话缺少项目路径");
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
    // Older versions could publish a directory before opening the DB. A
    // failed import may now be the only copy of a user's changes. Check a
    // temporary copy before letting redb create or repair anything in place.
    let staged_db = dir.join("state.redb");
    let staged_room = dir.join("shared-room.json");
    let incomplete = || {
        format!(
            "{} 有未完成的导入。请先备份，将该目录移到 session 外，核对旧数据后重试",
            dir.display()
        )
    };
    let has_db = regular(&staged_db)?;
    if has_db {
        snapshot(&staged_db, &mut tempfile::tempfile()?, Some(root)).with_context(incomplete)?;
    }
    let has_room = regular(&staged_room)?;
    if has_room {
        crate::room::parse_legacy(&fs::read_to_string(&staged_room)?, root)
            .with_context(incomplete)?;
    }
    if room {
        let source = data.join("shared-room.json");
        ensure!(regular(&source)?, "找不到旧会话 shared-room.json");
        let text = fs::read_to_string(&source)?;
        crate::room::parse_legacy(&text, root)?;
        if has_room {
            ensure!(
                fs::read(&staged_room)? == text.as_bytes(),
                "已暂存的 shared-room.json 与旧会话不一致。{}",
                incomplete()
            );
        } else {
            let mut tmp = NamedTempFile::new_in(dir)?;
            tmp.write_all(text.as_bytes())?;
            tmp.as_file().sync_all()?;
            tmp.persist_noclobber(&staged_room)?;
        }
    }
    if database && !has_db {
        let mut tmp = NamedTempFile::new_in(dir)?;
        let file = data.join("state.redb");
        ensure!(regular(&file)?, "找不到旧数据库 state.redb");
        snapshot(&file, tmp.as_file_mut(), Some(root))
            .with_context(|| format!("无法导入 {}，请检查旧数据库后重试", file.display()))?;
        // Worktrees stay registered at their original paths. The database
        // holds their absolute addresses as well as the saved deliveries.
        for folder in ["logs", "images"] {
            copy_folder(&data.join(folder), &dir.join(folder))?;
        }
        tmp.as_file().sync_all()?;
        tmp.persist_noclobber(staged_db)?;
    }
    Ok(())
}

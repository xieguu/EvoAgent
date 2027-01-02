//! Shared filesystem checks and atomic JSON writes for project and member data.
use anyhow::{ensure, Result};
use serde_json::Value;
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

pub(crate) fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {
        meta.file_type().is_symlink()
    }
}

pub(crate) fn regular(path: &Path) -> Result<bool> {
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

pub(super) fn stage_json(dir: &Path, doc: &Value) -> Result<tempfile::NamedTempFile> {
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer_pretty(&mut tmp, doc)?;
    writeln!(tmp)?;
    tmp.as_file().sync_all()?;
    Ok(tmp)
}

pub(crate) fn write_json(dir: &Path, name: &str, doc: Value) -> Result<()> {
    stage_json(dir, &doc)?.persist(dir.join(name))?;
    Ok(())
}

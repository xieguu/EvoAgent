//! A project is identified by its canonical working directory. Folder names
//! are for people, so renames and equal basenames never select another DB.
mod app;
mod config;
pub(crate) mod files;
mod legacy;
mod log;
pub(crate) mod session;
pub(crate) mod settings;
#[cfg(test)]
mod tests;

use crate::model::Config;
use anyhow::{ensure, Context, Result};
pub(crate) use app::{App, TABLE};
pub(crate) use config::open_project;
use config::{create_config, new_config, parse_config};
use serde_json::{json, Value};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub struct Catalog {
    config: PathBuf,
    pub data: PathBuf,
    external: bool,
}

fn document(file: &Path) -> Result<Value> {
    let text = fs::read_to_string(file)?;
    serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .with_context(|| format!("无法读取 {}", file.display()))
}

fn config_root(cfg: &Config) -> PathBuf {
    let path = PathBuf::from(&cfg.project_root);
    path.canonicalize().unwrap_or(path)
}

impl Catalog {
    pub fn new(config: PathBuf, data: PathBuf, external: bool) -> Result<Self> {
        let config = std::path::absolute(config)?;
        ensure!(config.file_name().is_some(), "请指定有效的配置文件路径");
        let data = std::path::absolute(data)?;
        Ok(Self {
            config,
            data,
            external,
        })
    }

    fn pointer(&self) -> PathBuf {
        let filename = self.config.file_name().unwrap().to_string_lossy();
        if filename == "config.json" {
            return self.config.with_file_name("session").join(".active.json");
        }
        self.config
            .with_file_name("session")
            .join(format!(".{filename}.active.json"))
    }

    fn original(&self) -> Result<Option<Config>> {
        if !files::regular(&self.config)? {
            return Ok(None);
        }
        parse_config(&fs::read_to_string(&self.config)?, &self.config).map(Some)
    }

    pub fn initial(&self) -> Result<Option<PathBuf>> {
        let pointer = self.pointer();
        if files::regular(&pointer)? {
            session::directory(pointer.parent().unwrap())?;
            let saved = document(&pointer)?;
            return Ok(Some(PathBuf::from(
                saved["root"].as_str().context("上次打开的项目路径无效")?,
            )));
        }
        Ok(self.original()?.as_ref().map(config_root))
    }

    pub fn remember(&self, app: &App) -> Result<()> {
        session::current(app)?;
        let pointer = self.pointer();
        files::write_json(
            pointer.parent().unwrap(),
            pointer.file_name().unwrap().to_str().unwrap(),
            json!({"root":app.root}),
        )
        .context("无法保存上次打开的项目")
    }

    pub fn known(&self, warnings: &mut Vec<String>) -> Result<Vec<Value>> {
        let mut items = Vec::new();
        let mut roots = std::collections::HashSet::new();
        let mut add = |root: &Path, name: Option<&str>, legacy: bool| {
            if roots.insert(root.to_owned()) {
                let name = name
                    .or_else(|| root.file_name()?.to_str())
                    .unwrap_or("项目");
                items.push(json!({"name":name, "root":root, "legacy":legacy}));
            }
        };
        let original = match self.original() {
            Ok(cfg) => cfg,
            Err(e) => {
                warnings.push(format!("读取旧配置失败。{e:#}"));
                None
            }
        };
        if let Some(cfg) = original.as_ref().filter(|_| self.external) {
            add(&config_root(cfg), Some(&cfg.project_name), false);
        }
        for (dir, root) in session::entries(&self.config, |message| warnings.push(message))? {
            add(&root, dir.file_name().and_then(|name| name.to_str()), false);
        }
        if let Some(cfg) = original {
            add(&config_root(&cfg), Some(&cfg.project_name), true);
        }
        let legacy = legacy::Sources::inspect(&self.data);
        warnings.extend_from_slice(&legacy.warnings);
        for root in legacy.database.as_ref().into_iter().chain(&legacy.room) {
            add(root, None, true);
        }
        Ok(items)
    }

    pub fn open(&self, requested: &Path) -> Result<App> {
        ensure!(
            requested.is_absolute() && requested.is_dir(),
            "请填写已存在的项目目录的完整路径"
        );
        let root = requested.canonicalize()?;
        // Paired environment overrides take precedence over managed sessions.
        // Otherwise defer all legacy I/O until we know a new import is needed.
        let original = std::cell::LazyCell::new(|| self.original());
        let legacy = std::cell::LazyCell::new(|| legacy::Sources::inspect(&self.data));
        let external_matches = self.external
            && original
                .as_ref()
                .is_ok_and(|cfg| cfg.as_ref().is_none_or(|cfg| config_root(cfg) == root));
        if external_matches
            && (legacy.database.as_ref() == Some(&root)
                || !self.data.join("state.redb").try_exists()?)
            && (legacy.room.as_ref() == Some(&root)
                || !self.data.join("shared-room.json").try_exists()?)
        {
            return open_project(&self.config, self.data.clone(), Some(requested));
        }

        let entries = session::entries(&self.config, |message| eprintln!("{message}"))?;
        let mut matching = entries.iter().filter(|(_, owner)| *owner == root);
        let existing = matching.next().map(|(dir, _)| dir);
        ensure!(
            matching.next().is_none(),
            "多个会话目录指向同一项目，请检查 session 目录"
        );
        if let Some(dir) = existing {
            if files::regular(&dir.join("config.json"))? {
                return Self::reopen(dir, &root);
            }
        }

        // Never replace an unreadable source with a blank imported project.
        let matching_config = original
            .as_ref()
            .map_err(|e| {
                anyhow::anyhow!("无法导入旧配置，请检查 {}。{e:#}", self.config.display())
            })?
            .as_ref()
            .is_some_and(|cfg| config_root(cfg) == root);
        let same_db = legacy.database.as_ref() == Some(&root);
        let same_room = legacy.room.as_ref() == Some(&root);
        if legacy.database.is_none()
            && self.data.join("state.redb").try_exists()?
            && (matching_config || same_room)
        {
            anyhow::bail!(
                "无法核对旧数据库，请检查 {}",
                self.data.join("state.redb").display()
            );
        }
        if legacy.room.is_none()
            && (matching_config || same_db)
            && self.data.join("shared-room.json").try_exists()?
        {
            anyhow::bail!(
                "无法核对旧会话，请检查 {}，修复后重试",
                self.data.join("shared-room.json").display()
            );
        }
        let mut doc = if matching_config {
            document(&self.config)?
        } else {
            serde_json::to_value(new_config(requested)?)?
        };
        let name = if let Some(dir) = existing {
            dir.file_name()
                .and_then(|n| n.to_str())
                .context("无效的项目文件夹名称")?
                .to_owned()
        } else {
            let stem = doc["project_name"].as_str().context("配置缺少项目名称")?;
            session::validate_name(stem)?;
            let mut name = stem.to_owned();
            let mut n = 1;
            while session::path(&self.config, &name).try_exists()? {
                let dir = session::path(&self.config, &name);
                // Do not silently skip unmarked folders, links or damaged markers.
                session::owner(&dir)?;
                n += 1;
                name = format!("{stem} ({n})");
            }
            name
        };
        doc["project_name"] = json!(name);
        let cfg: Config = serde_json::from_value(doc.clone())?;
        ensure!(config_root(&cfg) == root, "导入配置与目标项目路径不一致");
        session::prepare_with(&self.config, &name, &root, |dir| {
            legacy::import(&self.data, dir, &root, same_db, same_room)
        })?;
        let dir = session::path(&self.config, &name).canonicalize()?;
        let file = dir.join("config.json");
        App::open_session(cfg, dir, || {
            create_config(&file, &serde_json::to_vec_pretty(&doc)?)
        })
    }

    pub fn reopen(dir: &Path, root: &Path) -> Result<App> {
        ensure!(session::owner(dir)? == root, "会话目录与目标项目路径不一致");
        let file = dir.join("config.json");
        ensure!(files::regular(&file)?, "找不到项目配置");
        let cfg = parse_config(&fs::read_to_string(&file)?, &file)?;
        ensure!(
            config_root(&cfg) == root,
            "项目配置与会话目录的绑定路径不一致"
        );
        ensure!(
            files::regular(&dir.join("state.redb"))?,
            "找不到项目数据库，请检查 {}",
            dir.display()
        );
        App::open_session(cfg, dir.canonicalize()?, || Ok(()))
    }
}

//! Live project state. All state updates and changed model keys commit together.
use super::session;
use crate::model::{Actor, Config, Member, Profile, State};
use anyhow::{ensure, Context, Result};
use redb::{Database, ReadableTable, TableDefinition};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

pub(crate) const TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("evo_v1");
pub(super) fn decode_state(bytes: &[u8]) -> Result<State> {
    serde_json::from_slice(bytes).context("state.redb 的项目状态无法解析")
}

enum Storage {
    External,
    Session,
    Sandbox,
}
#[derive(Clone)]
pub struct App {
    pub sandbox: bool,
    pub managed: bool,
    pub defaults: Arc<crate::defaults::Defaults>,
    pub live: Arc<std::sync::RwLock<Arc<Config>>>,
    pub config_path: PathBuf,
    pub config_lock: Arc<Mutex<()>>,
    pub folder_lock: Arc<Mutex<()>>,
    pub state: Arc<Mutex<State>>,
    pub(crate) db: Arc<Database>,
    pub data: PathBuf,
    pub root: PathBuf,
    pub http: reqwest::Client,
}
impl App {
    pub fn open(cfg: Config, data: PathBuf, config_path: PathBuf) -> Result<Self> {
        Self::open_with_config(cfg, data, config_path, || Ok(()))
    }

    pub(super) fn open_with_config(
        cfg: Config,
        data: PathBuf,
        config_path: PathBuf,
        save_config: impl FnOnce() -> Result<()>,
    ) -> Result<Self> {
        Self::open_inner(cfg, data, config_path, Storage::External, save_config)
    }

    pub(super) fn open_session(
        cfg: Config,
        data: PathBuf,
        save_config: impl FnOnce() -> Result<()>,
    ) -> Result<Self> {
        Self::open_inner(
            cfg,
            data.clone(),
            data.join("config.json"),
            Storage::Session,
            save_config,
        )
    }

    pub fn session_dir(&self) -> PathBuf {
        if self.managed {
            self.data.clone()
        } else {
            session::path(&self.config_path, &self.config().project_name)
        }
    }

    pub fn open_sandbox(data: PathBuf) -> Result<Self> {
        let root = data.join("project");
        std::fs::create_dir_all(&root)?;
        let mut cfg: Config = serde_json::from_str(include_str!("../../config.example.json"))?;
        cfg.project_root = root.to_string_lossy().into_owned();
        cfg.project_name = "离线体验空间".into();
        Self::open_inner(
            cfg,
            data.join("data"),
            PathBuf::new(),
            Storage::Sandbox,
            || Ok(()),
        )
    }

    fn open_inner(
        cfg: Config,
        data: PathBuf,
        config_path: PathBuf,
        storage: Storage,
        save_config: impl FnOnce() -> Result<()>,
    ) -> Result<Self> {
        let sandbox = matches!(storage, Storage::Sandbox);
        let managed = matches!(storage, Storage::Session);
        ensure!(
            (1..=32).contains(&cfg.max_parallel_tasks),
            "max_parallel_tasks 须为 1–32 的整数"
        );
        ensure!(!cfg.project_root.trim().is_empty(), "请先设置项目目录");
        let root = Path::new(&cfg.project_root)
            .canonicalize()
            .context("项目目录不存在")?;
        ensure!(root.is_dir(), "项目路径不是目录");
        ensure!(
            cfg.daily_reported_usd_limit
                .is_none_or(|v| v.is_finite() && v > 0.0),
            "每日美元阈值应为正值或 null"
        );
        // Check the existing ancestor first so a rejected setup cannot leave
        // data/logs in the target, even when the data directory is new.
        let data = std::path::absolute(data)?;
        if managed {
            session::verify(&data, &root)?;
            if data.join("logs").try_exists()? {
                session::directory(&data.join("logs"))?;
            }
        }
        let parent = data
            .ancestors()
            .find(|path| path.exists())
            .context("无法访问运行数据目录")?;
        ensure!(
            !parent.canonicalize()?.starts_with(&root),
            "运行数据目录必须位于目标项目外，请设置 EVO_DATA_DIR"
        );
        std::fs::create_dir_all(&data)?;
        let data = data.canonicalize()?;
        ensure!(
            !data.starts_with(&root),
            "运行数据目录必须位于目标项目外，请设置 EVO_DATA_DIR"
        );
        std::fs::create_dir_all(data.join("logs"))?;
        let db = Database::create(data.join("state.redb"))?;
        let tx = db.begin_write()?;
        let mut state: State;
        let defaults = Arc::new(if sandbox {
            crate::defaults::Defaults::empty(PathBuf::new())
        } else {
            crate::defaults::Defaults::load()
        });
        {
            let mut table = tx.open_table(TABLE)?;
            let recorded = table.get("root")?.map(|v| v.value().to_vec());
            let path = root.to_string_lossy();
            if let Some(previous) = recorded {
                ensure!(
                    previous == path.as_bytes(),
                    "数据库 {} 属于其他项目，已停止打开以保护原有记录",
                    data.join("state.redb").display()
                );
            } else {
                table.insert("root", path.as_bytes())?;
            }
            state = match table.get("state")? {
                Some(v) => decode_state(v.value())?,
                None => {
                    let mut state = State::default();
                    state.team[0].profile = Profile::legacy(&cfg);
                    state
                }
            };
            for m in &mut state.team {
                if m.engine == Actor::Lead {
                    m.engine = Actor::Api;
                    m.profile = Profile::legacy(&cfg);
                }
            }
            for j in &mut state.jobs {
                if j.actor == Actor::Lead {
                    j.actor = Actor::Api;
                    j.profile = Profile::legacy(&cfg);
                }
                if j.status == "queued" && j.actor == Actor::Api && j.profile.protocol.is_none() {
                    j.profile = defaults.effective(&cfg, j.actor, &j.profile);
                }
            }
            state.recover();
            let before_import = state.serial;
            crate::room::restore(&mut state, &data, &root)?;
            for j in state.jobs.iter_mut().filter(|j| j.id > before_import) {
                j.profile = defaults.effective(&cfg, j.actor, &j.profile);
            }
            state.revision = state.revision.wrapping_add(1);
            table.insert("state", serde_json::to_vec(&state)?.as_slice())?;
        }
        // An invalid project or a failed config write must leave the existing DB binding intact.
        if matches!(storage, Storage::External) {
            session::prepare(&config_path, &cfg.project_name, &root)?;
        }
        save_config()?;
        tx.commit()?;
        Ok(Self {
            sandbox,
            managed,
            defaults,
            live: Arc::new(std::sync::RwLock::new(Arc::new(cfg))),
            config_path,
            config_lock: Arc::default(),
            folder_lock: Arc::default(),
            state: Arc::new(Mutex::new(state)),
            db: Arc::new(db),
            root,
            data,
            http: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .user_agent(concat!("EvoAgent/", env!("CARGO_PKG_VERSION")))
                .build()?,
        })
    }
    pub fn ready(&self, m: &Member) -> Result<()> {
        let cfg = self.config();
        crate::process::ready(
            &cfg,
            m.engine,
            &self.defaults.effective(&cfg, m.engine, &m.profile),
        )
    }
    pub fn config(&self) -> Arc<Config> {
        self.live.read().unwrap().clone()
    }
    pub fn credential(&self, id: u64) -> Result<String> {
        let tx = self.db.begin_read()?;
        let table = tx.open_table(TABLE)?;
        let key = format!("model_key_{id}");
        let row = table
            .get(key.as_str())?
            .context("API 密钥不存在，请在成员设置重新保存")?;
        Ok(String::from_utf8(row.value().to_vec())?)
    }
    pub fn snapshot(&self) -> State {
        self.state.lock().unwrap().clone()
    }
    pub fn change<T>(&self, f: impl FnOnce(&mut State) -> Result<T>) -> Result<T> {
        self.change_key(|s, _| f(s))
    }

    /// Check under the same lock as the commit. A skipped update never clones
    /// the history, opens a write transaction or invalidates the HTTP revision.
    pub fn change_if<T>(
        &self,
        should_change: impl FnOnce(&State) -> bool,
        update: impl FnOnce(&mut State) -> Result<T>,
    ) -> Result<Option<T>> {
        let mut current = self.state.lock().unwrap();
        if !should_change(&current) {
            return Ok(None);
        }
        self.commit(&mut current, |s, _| update(s)).map(Some)
    }

    pub fn change_key<T>(
        &self,
        f: impl FnOnce(&mut State, &mut Option<(u64, String)>) -> Result<T>,
    ) -> Result<T> {
        let mut current = self.state.lock().unwrap();
        self.commit(&mut current, f)
    }

    fn commit<T>(
        &self,
        current: &mut State,
        f: impl FnOnce(&mut State, &mut Option<(u64, String)>) -> Result<T>,
    ) -> Result<T> {
        let mut next = current.clone();
        let mut key = None;
        let val = f(&mut next, &mut key)?;
        if next.serial > current.serial {
            let cfg = self.config();
            for j in next
                .jobs
                .iter_mut()
                .filter(|j| j.id > current.serial && !crate::studio::local(j))
            {
                j.profile = self.defaults.effective(&cfg, j.actor, &j.profile);
            }
        }
        next.revision = next.revision.wrapping_add(1);
        let tx = self.db.begin_write()?;
        {
            let mut table = tx.open_table(TABLE)?;
            if let Some((id, value)) = key {
                table.insert(format!("model_key_{id}").as_str(), value.as_bytes())?;
            }
            table.insert("state", serde_json::to_vec(&next)?.as_slice())?;
        }
        tx.commit()?;
        *current = next;
        Ok(val)
    }
}
#[cfg(test)]
mod storage_tests {
    use super::*;

    #[test]
    fn migrates_old_coordinator_and_queued_task_to_configured_api() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let root = temp.path().join("project");
        std::fs::create_dir(&root)?;
        let data = temp.path().join("data");
        let file = temp.path().join("config.json");
        let mut cfg: Config = serde_json::from_str(include_str!("../../config.example.json"))?;
        cfg.project_root = root.to_string_lossy().into_owned();
        cfg.api_endpoint = "http://127.0.0.1:9000/v1/chat/completions".into();
        cfg.api_model = "existing-model".into();
        let app = App::open(cfg.clone(), data.clone(), file.clone())?;
        app.change(|s| {
            s.team[0].engine = Actor::Lead;
            s.team[0].profile = Profile::default();
            let lead = s.team[0].clone();
            s.job(
                &lead,
                "old message".into(),
                "direct",
                None,
                None,
                false,
                None,
            );
            Ok(())
        })?;
        drop(app);
        let restored = App::open(cfg.clone(), data, file)?.snapshot();
        assert_eq!(restored.team[0].engine, Actor::Api);
        assert_eq!(restored.jobs[0].status, "queued");
        assert_eq!(restored.jobs[0].profile, Profile::legacy(&cfg));
        Ok(())
    }

    #[test]
    fn failed_transactions_roll_back_and_saved_names_survive_reopen() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let scratch = temp.path();
        let root = scratch.join("project");
        std::fs::create_dir_all(&root)?;
        let mut cfg: Config = serde_json::from_str(include_str!("../../config.example.json"))?;
        cfg.project_root = root.to_string_lossy().into_owned();
        let path = scratch.join("data");
        let app = App::open(cfg.clone(), path.clone(), scratch.join("config.json"))?;
        let changed: Result<()> = app.change(|s| {
            s.team[0].name = "discarded".into();
            anyhow::bail!("intentional rollback")
        });
        assert!(changed.is_err());
        assert_eq!(app.snapshot().team[0].name, "星野");
        app.change(|s| {
            s.team[0].name = "北斗".into();
            s.memory("core", "first".into(), "operator", None, None, "confirmed");
            Ok(())
        })?;
        drop(app);
        let restored = App::open(cfg, path, scratch.join("config.json"))?;
        assert_eq!(restored.snapshot().team[0].name, "北斗");
        assert_eq!(restored.snapshot().memories[0].text, "first");
        Ok(())
    }
}

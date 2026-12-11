use crate::model::{App, Config};
use anyhow::{ensure, Context, Result};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

fn parse_config(text: &str, file: &Path) -> Result<Config> {
    serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .with_context(|| format!("请检查 {} 的 JSON 格式和配置项", file.display()))
}

pub fn open_project(file: &Path, data: PathBuf, requested_root: Option<&Path>) -> Result<App> {
    match fs::read_to_string(file) {
        Ok(text) => {
            let cfg = parse_config(&text, file)?;
            if let Some(requested) = requested_root {
                let requested = requested.canonicalize().context("指定的项目目录不存在")?;
                let bound = Path::new(&cfg.project_root).canonicalize()
                    .context("配置中绑定的项目目录不存在")?;
                ensure!(requested == bound, "{} 已绑定其他项目：{}", file.display(), cfg.project_root);
            }
            App::open(cfg, data, file.canonicalize()?)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let root = requested_root.context("请在启动网页中填写项目目录")?;
            ensure!(root.is_absolute() && root.is_dir(), "请填写已存在的项目目录的完整路径");
            let template = Path::new("config.example.json");
            let text = fs::read_to_string(template).context("无法读取 config.example.json，请完整解压项目包")?;
            let mut cfg = parse_config(&text, template)?;
            cfg.project_root = root.to_str().context("项目路径需要有效的 Unicode 字符")?.to_owned();
            cfg.project_name = root.file_name().unwrap_or(root.as_os_str()).to_string_lossy().into_owned();

            let file = std::path::absolute(file)?;
            let dir = file.parent().context("配置文件目录不存在")?;
            let mut tmp = tempfile::NamedTempFile::new_in(dir).context("无法在配置文件目录中写入")?;
            serde_json::to_writer_pretty(&mut tmp, &cfg)?;
            writeln!(tmp)?;
            tmp.as_file().sync_all()?;
            App::open_with_config(cfg, data, file.clone(), || {
                tmp.persist_noclobber(&file).with_context(|| format!("无法创建 {}", file.display()))?;
                Ok(())
            })
        }
        Err(e) => Err(e).with_context(|| format!("无法读取 {}", file.display())),
    }
}

#[cfg(windows)]
pub fn open_browser() {
    const URL: &str = "http://127.0.0.1:47831/";
    let explorer = std::env::var_os("SystemRoot").map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows")).join("explorer.exe");
    if let Err(e) = std::process::Command::new(explorer).arg(URL).spawn() {
        eprintln!("无法自动打开浏览器（{e}），请手动访问 {URL}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_launch_creates_config_and_restart_preserves_it() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("中文 & My Project!");
        fs::create_dir(&root)?;
        let file = dir.path().join("config.json");
        let data = dir.path().join("data");
        assert!(open_project(&file, data.clone(), None).is_err());
        assert!(open_project(&file, data.clone(), Some(&dir.path().join("missing"))).is_err());
        assert!(!file.exists());
        let app = open_project(&file, data.clone(), Some(&root))?;
        assert_eq!(app.config().project_name, "中文 & My Project!");
        drop(app);
        let saved = fs::read_to_string(&file)?;
        let app = open_project(&file, data.clone(), None)?;
        assert_eq!(app.root, root.canonicalize()?);
        drop(app);
        assert!(open_project(&file, data.clone(), Some(dir.path())).is_err());
        assert_eq!(fs::read_to_string(&file)?, saved);
        // Re-using an existing DB with another project must allow retry from the setup page.
        let other = dir.path().join("other");
        fs::create_dir(&other)?;
        let new_config = dir.path().join("new.json");
        assert!(open_project(&new_config, data.clone(), Some(&other)).is_err());
        assert!(!new_config.exists());
        open_project(&new_config, data, Some(&root))?;
        Ok(())
    }
}

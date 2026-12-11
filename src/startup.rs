use crate::model::Config;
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

pub fn load_config(file: &Path, launch: bool, requested_root: Option<&Path>) -> Result<Config> {
    match fs::read_to_string(file) {
        Ok(text) => {
            let cfg = parse_config(&text, file)?;
            if let Some(requested) = requested_root.filter(|_| launch) {
                let requested = requested.canonicalize().context("指定的项目目录不存在")?;
                let bound = Path::new(&cfg.project_root).canonicalize()
                    .context("配置中绑定的项目目录不存在")?;
                ensure!(requested == bound, "{} 已绑定其他项目：{}", file.display(), cfg.project_root);
            }
            Ok(cfg)
        }
        Err(e) if launch && e.kind() == io::ErrorKind::NotFound => {
            let root = match requested_root {
                Some(path) => path.to_owned(),
                None => prompt_for_root()?,
            };
            create_config(file, &root)
        }
        Err(e) => Err(e).with_context(|| format!("无法读取 {}，请运行 Start.bat 或检查配置路径", file.display())),
    }
}

fn prompt_for_root() -> Result<PathBuf> {
    print!("请输入要管理的项目目录（完整路径）：");
    io::stdout().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    let path = line.trim();
    let path = path.strip_prefix('"').and_then(|s| s.strip_suffix('"')).unwrap_or(path);
    ensure!(!path.is_empty(), "未输入项目目录");
    Ok(PathBuf::from(path))
}

fn create_config(file: &Path, root: &Path) -> Result<Config> {
    let root = std::path::absolute(root).context("无法解析项目路径")?;
    ensure!(root.is_dir(), "请选择已存在的项目目录：{}", root.display());
    let template = Path::new("config.example.json");
    let text = fs::read_to_string(template).context("无法读取 config.example.json")?;
    let mut cfg = parse_config(&text, template)?;
    cfg.project_root = root.to_str().context("项目路径需要有效的 Unicode 字符")?.to_owned();
    cfg.project_name = root.file_name().unwrap_or(root.as_os_str()).to_string_lossy().into_owned();

    let parent = file.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut tmp = tempfile::NamedTempFile::new_in(parent)
        .with_context(|| format!("无法在 {} 写入配置", parent.display()))?;
    serde_json::to_writer_pretty(&mut tmp, &cfg)?;
    writeln!(tmp)?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(file)
        .with_context(|| format!("无法创建 {}，请检查文件是否已存在以及目录写入权限", file.display()))?;
    println!("已创建 {}，绑定项目：{}", file.display(), root.display());
    Ok(cfg)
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
        assert!(load_config(&file, false, None).is_err());
        assert!(load_config(&file, true, Some(&dir.path().join("missing"))).is_err());
        assert!(!file.exists());

        let mut cfg = load_config(&file, true, Some(&root))?;
        assert_eq!(cfg.project_name, "中文 & My Project!");
        assert_eq!(Path::new(&cfg.project_root).canonicalize()?, root.canonicalize()?);
        cfg.project_name = "保留自定义名称".into();
        let saved = format!("\u{feff}{}", serde_json::to_string_pretty(&cfg)?);
        fs::write(&file, &saved)?;
        assert_eq!(load_config(&file, true, None)?.project_name, cfg.project_name);
        load_config(&file, true, Some(&root))?;
        assert!(load_config(&file, true, Some(dir.path())).is_err());
        assert_eq!(fs::read_to_string(&file)?, saved);
        Ok(())
    }
}

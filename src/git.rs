//! Git commands for project context, isolated tasks and Studio patch assembly.
use anyhow::{ensure, Context, Result};
use std::{
    env,
    path::Path,
    process::{Output, Stdio},
    time::Duration,
};
use tokio::io::{AsyncRead, AsyncReadExt};

pub(crate) enum Worktree<'a> {
    Detached(&'a str),
    Branch(&'a str),
}

pub(crate) async fn text(dir: &Path, args: &[&str]) -> Result<String> {
    let bytes = Git::new(dir).checked(args).await?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub(crate) async fn excerpt(dir: &Path, args: &[&str], chars: usize) -> Result<String> {
    let git = Git {
        preview: Some(chars),
        ..Git::new(dir)
    };
    Ok(String::from_utf8(git.checked(args).await?)?)
}

// Plain folders are supported. Show a failed Git query in the context so it
// cannot be mistaken for a clean checkout or an empty list of tracked files.
pub(crate) async fn context_excerpt(dir: &Path, args: &[&str], chars: usize) -> String {
    match excerpt(dir, args, chars).await {
        Ok(text) => text,
        Err(error) => format!("无法获取 Git 信息（{}）：{error:#}", args[0]),
    }
}

pub(crate) const LIMIT: usize = 8 * 1024 * 1024;

pub(crate) fn short(bytes: &[u8], n: usize) -> String {
    if bytes.len() <= n {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    format!("{}\n…（已截断）", String::from_utf8_lossy(&bytes[..n]))
}

pub(crate) fn git_path(path: &Path) -> Result<&str> {
    let s = path.to_str().context("Git 路径需要有效的 Unicode 字符")?;
    #[cfg(windows)]
    let s = s
        .strip_prefix(r"\\?\")
        .filter(|t| t.as_bytes().get(1) == Some(&b':'))
        .unwrap_or(s);
    Ok(s)
}

async fn bounded(reader: impl AsyncRead + Unpin, max: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .take((max + 1) as u64)
        .read_to_end(&mut bytes)
        .await?;
    ensure!(bytes.len() <= max, "Git 输出超过 {} KiB 上限", max / 1024);
    Ok(bytes)
}

async fn stdout_bytes(
    mut reader: impl AsyncRead + Unpin,
    preview: Option<usize>,
) -> Result<Vec<u8>> {
    let Some(chars) = preview else {
        return bounded(reader, LIMIT).await;
    };
    // Four bytes per Unicode scalar plus one byte to detect truncation.
    // Drain the rest to prevent Git from blocking on its stdout pipe.
    let mut bytes = Vec::new();
    (&mut reader)
        .take((4 * chars + 1) as u64)
        .read_to_end(&mut bytes)
        .await?;
    tokio::io::copy(&mut reader, &mut tokio::io::sink()).await?;
    let mut text = String::from_utf8_lossy(&bytes).into_owned();
    if let Some((end, _)) = text.char_indices().nth(chars) {
        text.truncate(end);
        text.push_str("\n…（已截断）");
    }
    Ok(text.into_bytes())
}

pub(crate) struct Git<'a> {
    dir: &'a Path,
    index: Option<&'a Path>,
    preview: Option<usize>,
}

impl<'a> Git<'a> {
    pub(crate) fn new(dir: &'a Path) -> Self {
        Self {
            dir,
            index: None,
            preview: None,
        }
    }

    pub(crate) fn with_index(self, index: &'a Path) -> Self {
        Self {
            index: Some(index),
            ..self
        }
    }

    // Both schedulers share the single active repository. A second worktree
    // add can inspect the first one's .git/worktrees entry before Git has
    // written commondir. Only registration needs serialization.
    pub(crate) async fn add_worktree(&self, dest: &Path, kind: Worktree<'_>) -> Result<()> {
        static REGISTRATION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
        let path = git_path(dest)?;
        let _writer = REGISTRATION.lock().await;
        match kind {
            Worktree::Detached(base) => {
                self.checked(&["worktree", "add", "--detach", path, base])
                    .await?
            }
            Worktree::Branch(branch) => {
                self.checked(&["worktree", "add", "-b", branch, path, "HEAD"])
                    .await?
            }
        };
        Ok(())
    }

    pub(crate) async fn run(&self, args: &[&str]) -> Result<Output> {
        // An inherited GIT_DIR / GIT_INDEX_FILE must never redirect a write.
        let dir = self.dir.canonicalize()?;
        let path = env::var_os("PATH").unwrap_or_default();
        let dirs: Vec<_> = env::split_paths(&path)
            .filter(|d| d.is_absolute() && !d.starts_with(&dir))
            .collect();
        let name = format!("git{}", env::consts::EXE_SUFFIX);
        let exe = dirs
            .iter()
            .map(|d| d.join(&name))
            .find(|f| f.is_file() && f.canonicalize().is_ok_and(|p| !p.starts_with(&dir)))
            .context("请先安装 Git，并将其加入 PATH")?;
        let mut cmd = tokio::process::Command::new(exe);
        cmd.current_dir(self.dir)
            .kill_on_drop(true)
            .env_clear()
            .env("PATH", env::join_paths(dirs)?);
        for key in [
            "SystemRoot",
            "USERPROFILE",
            "HOME",
            "TEMP",
            "TMP",
            "TMPDIR",
            "WINDIR",
            "COMSPEC",
        ] {
            if let Some(value) = env::var_os(key) {
                cmd.env(key, value);
            }
        }
        cmd.env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .args([
                "-c",
                "core.hooksPath=/dev/null",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.quotePath=false",
                "-c",
                "submodule.recurse=false",
                "-c",
                "core.autocrlf=false",
                "-c",
                "color.ui=false",
            ]);
        if let Some(index) = self.index {
            cmd.env("GIT_INDEX_FILE", git_path(index)?);
        }
        if self.preview.is_some() {
            cmd.env("GIT_OPTIONAL_LOCKS", "0");
        }
        let mut child = cmd
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("无法启动 Git，请检查 Git 安装及 PATH")?;
        let stdout = child.stdout.take().context("Git 标准输出不可用")?;
        let stderr = child.stderr.take().context("Git 错误输出不可用")?;
        tokio::time::timeout(Duration::from_secs(30), async {
            let (status, stdout, stderr) = tokio::try_join!(
                async { Ok::<_, anyhow::Error>(child.wait().await?) },
                stdout_bytes(stdout, self.preview),
                bounded(stderr, 128 * 1024)
            )?;
            Ok(Output {
                status,
                stdout,
                stderr,
            })
        })
        .await
        .context("Git 操作超过 30 秒")?
    }

    pub(crate) async fn checked(&self, args: &[&str]) -> Result<Vec<u8>> {
        let out = self.run(args).await?;
        ensure!(
            out.status.success(),
            "git {} 失败：{}{}",
            args[0],
            short(&out.stderr, 1500),
            short(&out.stdout, 500)
        );
        Ok(out.stdout)
    }

    pub(crate) async fn value(&self, args: &[&str]) -> Result<String> {
        Ok(String::from_utf8(self.checked(args).await?)?
            .trim_end_matches(['\r', '\n'])
            .to_string())
    }

    pub(crate) async fn guard(&self) -> Result<()> {
        let top = self
            .value(&["rev-parse", "--show-toplevel"])
            .await
            .context("请使用已有提交的 Git 项目")?;
        ensure!(
            Path::new(&top).canonicalize()? == self.dir.canonicalize()?,
            "请选择 Git 仓库的顶层目录"
        );
        let config = self
            .run(&[
                "config",
                "--name-only",
                "--get-regexp",
                r"^(filter\..*\.(smudge|clean|process)|merge\..*\.driver)$",
            ])
            .await?;
        ensure!(
            config.status.code() == Some(1),
            "项目配置了外部文件过滤器或合并驱动，请手工处理"
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn preview_drains_large_output_but_patches_still_require_every_byte() -> Result<()> {
        let mut bytes = "目录🌱".as_bytes().to_vec();
        bytes.resize(LIMIT + 1, b'x');
        let mut stream = bytes.as_slice();
        let head = stdout_bytes(&mut stream, Some(3)).await?;
        assert_eq!(String::from_utf8(head)?, "目录🌱\n…（已截断）");
        assert!(stream.is_empty());
        assert_eq!(
            stdout_bytes("🌱".as_bytes(), Some(1)).await?,
            "🌱".as_bytes()
        );
        assert!(stdout_bytes(bytes.as_slice(), None).await.is_err());
        Ok(())
    }

    #[tokio::test]
    async fn failed_git_queries_are_distinct_from_empty_repositories() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let args = &["ls-files"];
        let message = context_excerpt(tmp.path(), args, 120).await;
        assert!(
            message.contains("ls-files") && message.contains("无法获取"),
            "{message}"
        );
        Git::new(tmp.path()).checked(&["init", "-q"]).await?;
        assert_eq!(context_excerpt(tmp.path(), args, 120).await, "");
        Ok(())
    }
}

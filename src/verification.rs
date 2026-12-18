//! Explicit, user-approved tests. This constrains the launcher and its data,
//! not what a trusted project's tests can do with the current user's access.
use anyhow::{bail, ensure, Context, Result};
use std::{
    env,
    ffi::OsString,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncRead, AsyncReadExt},
    process::Command,
};

const TIMEOUT: Duration = Duration::from_secs(120);
const OUTPUT_LIMIT: usize = 4 * 1024 * 1024;
const SUMMARY_LIMIT: usize = 4500;

fn executable(tree: &Path, name: &str, paths: &std::ffi::OsStr) -> Result<(PathBuf, OsString)> {
    // Ignore '.', relative paths and entries that point back into the candidate.
    // Keep the original file name for rustup's cargo symlink.
    let dirs: Vec<_> = env::split_paths(paths)
        .filter(|d| {
            d.is_absolute() && d.is_dir() && d.canonicalize().is_ok_and(|p| !p.starts_with(tree))
        })
        .collect();
    let filename = format!("{}{}", name, env::consts::EXE_SUFFIX);
    let program = dirs
        .iter()
        .map(|d| d.join(&filename))
        .find(|f| f.is_file() && f.canonicalize().is_ok_and(|p| !p.starts_with(tree)))
        .with_context(|| format!("未在项目外的 PATH 目录找到 {filename}"))?;
    Ok((program, env::join_paths(dirs)?))
}

fn environment(cmd: &mut Command, path: OsString) {
    cmd.env_clear();
    for key in [
        "SystemRoot",
        "SystemDrive",
        "WINDIR",
        "COMSPEC",
        "PATHEXT",
        "ProgramData",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "USERPROFILE",
        "APPDATA",
        "LOCALAPPDATA",
        "HOME",
        "TEMP",
        "TMPDIR",
        "TMP",
        "CARGO_HOME",
        "RUSTUP_HOME",
    ] {
        if let Some(value) = env::var_os(key) {
            cmd.env(key, value);
        }
    }
    cmd.env("PATH", path)
        .env("NO_COLOR", "1")
        .env("CARGO_NET_OFFLINE", "true")
        .env("CARGO_TERM_COLOR", "never")
        .env("GIT_TERMINAL_PROMPT", "0");
}

fn redact(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let mut cleaned = String::new();
    let mut private = false;
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        if lower.contains("-----begin ") && lower.contains("private key") {
            private = true;
        }
        if private
            || [
                "api_key",
                "apikey",
                "api-key",
                "password",
                "token",
                "cookie",
                "authorization",
                "bearer ",
                "secret",
                "sk-",
                "ghp_",
                "github_pat_",
                "xoxb-",
                "akia",
                "://",
            ]
            .iter()
            .any(|p| lower.contains(p))
        {
            if lower.contains("-----end ") && lower.contains("private key") {
                private = false;
            }
            if !cleaned.ends_with("[敏感内容已隐藏]\n") {
                cleaned.push_str("[敏感内容已隐藏]\n");
            }
        } else {
            cleaned.extend(line.chars().filter(|c| !c.is_control() || *c == '\t'));
            cleaned.push('\n');
        }
    }
    cleaned.pop();
    if cleaned.len() <= SUMMARY_LIMIT {
        return cleaned;
    }
    // Most test runners put failures and totals at the end.
    let mut start = cleaned.len() - SUMMARY_LIMIT;
    while !cleaned.is_char_boundary(start) {
        start += 1;
    }
    format!("…（仅保留末尾输出）\n{}", &cleaned[start..])
}

async fn read(stream: impl AsyncRead + Unpin) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    stream
        .take(OUTPUT_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .await?;
    ensure!(
        bytes.len() <= OUTPUT_LIMIT,
        "单路测试输出超过 4 MiB，已终止"
    );
    Ok(bytes)
}

#[cfg(unix)]
struct Group(i32);
#[cfg(unix)]
impl Drop for Group {
    fn drop(&mut self) {
        // SAFETY: process_group(0) makes the child the leader of its own group.
        // Negative PID targets that group, including descendants holding pipes.
        #[cfg(target_os = "linux")]
        unsafe {
            libc::kill(-self.0, libc::SIGKILL);
        }
        #[cfg(not(target_os = "linux"))]
        unsafe {
            extern "C" {
                fn kill(pid: i32, sig: i32) -> i32;
            }
            kill(-self.0, 9);
        }
    }
}

async fn run(
    tree: &Path,
    program: PathBuf,
    path: OsString,
    args: &[&str],
) -> Result<(ExitStatus, Vec<u8>, Vec<u8>)> {
    #[cfg(windows)]
    let mut cmd = {
        let mut c = Command::new(env::current_exe()?);
        c.arg("--agent-host").stdin(Stdio::piped());
        c
    };
    #[cfg(unix)]
    let mut cmd = {
        let mut c = Command::new(program);
        c.args(args).process_group(0).stdin(Stdio::null());
        c
    };
    environment(&mut cmd, path);
    let mut child = cmd
        .current_dir(tree)
        .kill_on_drop(true)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("启动测试程序失败")?;
    let pid = child.id().context("启动测试进程失败")?;
    #[cfg(unix)]
    let _group = Group(i32::try_from(pid)?);
    #[cfg(windows)]
    let _group = crate::process::Tree::attach(pid).context("无法隔离测试进程")?;
    #[cfg(windows)]
    {
        use tokio::io::AsyncWriteExt;
        // The host waits until the job object has been attached before spawning.
        let request = crate::process::Launch {
            binary: program,
            args: args.iter().map(|a| a.to_string()).collect(),
            prompt: String::new(),
        };
        let mut input = child.stdin.take().context("缺少测试进程输入管道")?;
        input.write_all(&serde_json::to_vec(&request)?).await?;
    }
    let out = child.stdout.take().context("缺少测试输出管道")?;
    let err = child.stderr.take().context("缺少测试错误管道")?;
    tokio::try_join!(
        async { Ok::<_, anyhow::Error>(child.wait().await?) },
        read(out),
        read(err)
    )
}

pub async fn check(tree: &Path, kind: &str) -> Result<(String, bool)> {
    check_with_timeout(tree, kind, TIMEOUT).await
}

async fn check_with_timeout(tree: &Path, kind: &str, limit: Duration) -> Result<(String, bool)> {
    let args: &[&str] = match kind {
        "node" => &["--test"],
        "cargo" => &["test", "--locked", "--offline"],
        _ => bail!("未授权的测试类型"),
    };
    let tree = tree.canonicalize().context("候选目录不存在")?;
    ensure!(tree.is_dir(), "候选目录无效");
    let command = format!("{kind} {}", args.join(" "));
    let start = Instant::now();
    let paths = env::var_os("PATH").unwrap_or_default();
    let (program, path) = match executable(&tree, kind, &paths) {
        Ok(found) => found,
        Err(e) => return Ok((format!("{command} · 未执行 · {e}"), false)),
    };
    let result = tokio::time::timeout(limit, run(&tree, program, path, args)).await;
    let elapsed = start.elapsed().as_millis();
    let title = format!("{command} · {elapsed} ms");
    let (status, out, err) = match result {
        Err(_) => return Ok((format!("{title} · 超时，已停止测试"), false)),
        Ok(Err(e)) => return Ok((format!("{title} · 执行异常 · {e:#}"), false)),
        Ok(Ok(r)) => r,
    };
    let code = status
        .code()
        .map(|c| format!("退出码 {c}"))
        .unwrap_or_else(|| "异常终止".into());
    let stdout = redact(&out);
    let stderr = redact(&err);
    let mut report = format!("{title} · {code}");
    if !stdout.is_empty() {
        report.push_str(&format!("\nstdout\n{stdout}"));
    }
    if !stderr.is_empty() {
        report.push_str(&format!("\nstderr\n{stderr}"));
    }
    let tests = String::from_utf8_lossy(&out);
    let empty = match kind {
        "cargo" => {
            tests.contains("test result: ok.")
                && tests
                    .lines()
                    .filter(|l| l.contains("test result: ok."))
                    .all(|l| l.contains("ok. 0 passed"))
        }
        _ => tests
            .lines()
            .any(|line| matches!(line.trim(), "# pass 0" | "ℹ pass 0")),
    };
    if empty && status.success() {
        report.push_str("\n没有测试用例通过，无法确认验收");
    }
    Ok((report, status.success() && !empty))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_env_paths_and_redacts_logs() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let tree = dir.path().canonicalize()?;
        std::fs::write(
            tree.join(format!("node{}", env::consts::EXE_SUFFIX)),
            "fixture",
        )?;
        let path = env::join_paths([Path::new("."), tree.as_path()])?;
        assert!(executable(&tree, "node", &path).is_err());
        let text = redact(b"safe\nAuthorization: Bearer leaked\n-----BEGIN PRIVATE KEY-----\nleaked\n-----END PRIVATE KEY-----\nsafe2");
        assert!(!text.contains("leaked") && text.contains("safe2"));
        assert!(redact(&vec![b'x'; 12000]).len() <= SUMMARY_LIMIT + 60);
        Ok(())
    }

    #[tokio::test]
    async fn arbitrary_commands_rejected() -> Result<()> {
        let dir = tempfile::tempdir()?;
        assert!(check(dir.path(), "node --version").await.is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn offline_cargo_tests_require_a_passing_case() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let tree = dir.path().canonicalize()?;
        if executable(&tree, "cargo", &env::var_os("PATH").unwrap_or_default()).is_err() {
            return Ok(());
        }
        std::fs::create_dir(tree.join("src"))?;
        std::fs::write(
            tree.join("Cargo.toml"),
            "[package]\nname='fixture'\nversion='0.1.0'\nedition='2021'\n",
        )?;
        std::fs::write(
            tree.join("Cargo.lock"),
            "version = 3\n[[package]]\nname='fixture'\nversion='0.1.0'\n",
        )?;
        std::fs::write(tree.join("src/lib.rs"), "#[test] fn ok() {}\n")?;
        let (report, ok) = check(&tree, "cargo").await?;
        assert!(ok && report.contains("1 passed"), "{report}");
        std::fs::write(tree.join("src/lib.rs"), "")?;
        let (report, ok) = check(&tree, "cargo").await?;
        assert!(!ok && report.contains("没有测试用例通过"), "{report}");
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn node_pass_failure_and_timeout() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let tree = dir.path().canonicalize()?;
        if executable(&tree, "node", &env::var_os("PATH").unwrap_or_default()).is_err() {
            return Ok(());
        }
        let test = tree.join("task.test.cjs");
        std::fs::write(&test, "console.log('done');")?;
        let (report, ok) = check(&tree, "node").await?;
        assert!(ok && report.contains("退出码 0"), "{report}");
        std::fs::write(
            &test,
            "console.error('password=fixture-value');process.exit(1);",
        )?;
        let (report, ok) = check(&tree, "node").await?;
        assert!(!ok && !report.contains("fixture-value"), "{report}");
        std::fs::write(&test, "setInterval(()=>{},1000);")?;
        let (report, ok) = check_with_timeout(&tree, "node", Duration::from_millis(150)).await?;
        assert!(!ok && report.contains("超时"), "{report}");
        Ok(())
    }
}

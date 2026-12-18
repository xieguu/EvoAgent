//! Candidate assembly for Studio. All writes stay in detached worktrees and
//! adjacent run artifacts. In particular we never stage the user's main tree.
use anyhow::{ensure, Context, Result};
use std::{
    env, fs,
    io::{self, Write},
    path::{Component, Path, PathBuf},
    process::{Output, Stdio},
    time::Duration,
};
use tokio::io::{AsyncRead, AsyncReadExt};

const LIMIT: usize = 8 * 1024 * 1024;

fn short(bytes: &[u8], n: usize) -> String {
    if bytes.len() <= n {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    format!("{}\n…（已截断）", String::from_utf8_lossy(&bytes[..n]))
}

fn git_path(path: &Path) -> Result<&str> {
    let s = path.to_str().context("Git 路径需要有效的 Unicode 字符")?;
    #[cfg(windows)]
    let s = s
        .strip_prefix(r"\\?\")
        .filter(|t| t.as_bytes().get(1) == Some(&b':'))
        .unwrap_or(s);
    Ok(s)
}

fn valid_oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit())
}

async fn bounded(reader: impl AsyncRead + Unpin, max: usize) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    reader
        .take((max + 1) as u64)
        .read_to_end(&mut bytes)
        .await?;
    ensure!(bytes.len() <= max, "Git 输出过大，单个补丁上限为 8 MiB");
    Ok(bytes)
}

struct Git<'a> {
    dir: &'a Path,
    index: Option<&'a Path>,
}

impl<'a> Git<'a> {
    fn new(dir: &'a Path) -> Self {
        Self { dir, index: None }
    }

    async fn run(&self, args: &[&str]) -> Result<Output> {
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
                bounded(stdout, LIMIT),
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

    async fn checked(&self, args: &[&str]) -> Result<Vec<u8>> {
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

    async fn value(&self, args: &[&str]) -> Result<String> {
        Ok(String::from_utf8(self.checked(args).await?)?
            .trim_end_matches(['\r', '\n'])
            .to_string())
    }

    async fn guard(&self) -> Result<()> {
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

pub async fn baseline(root: &Path) -> Result<String> {
    let git = Git::new(root);
    git.guard().await?;
    let head = git
        .value(&["rev-parse", "--verify", "HEAD^{commit}"])
        .await
        .context("项目至少需要一次提交")?;
    ensure!(valid_oid(&head), "Git 基线无效");
    Ok(head)
}

fn sidecar(tree: &Path) -> Result<PathBuf> {
    let mut name = tree.file_name().context("缺少工作树名称")?.to_owned();
    name.push(".evo-base");
    Ok(tree.with_file_name(name))
}

fn save_new(file: &Path, bytes: &[u8]) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(file.parent().context("缺少输出目录")?)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(file)
        .context("无法保存成果，请确认运行目录可写且文件未被占用")?;
    Ok(())
}

fn ordinary(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    meta.is_file() || meta.is_dir()
}

pub async fn checkout(root: &Path, dest: &Path, base: &str, inputs: &[PathBuf]) -> Result<()> {
    ensure!(valid_oid(base), "无效基线提交");
    let repo = Git::new(root);
    repo.guard().await?;
    let absolute = std::path::absolute(dest)?;
    let parent = absolute.parent().context("缺少工作树父目录")?;
    let repo_path = root.canonicalize()?;
    let existing = parent
        .ancestors()
        .find(|p| p.exists())
        .context("无法访问工作树父目录")?;
    ensure!(
        !existing.canonicalize()?.starts_with(&repo_path),
        "请将运行数据目录设在项目之外"
    );
    fs::create_dir_all(parent)?;
    let parent = parent.canonicalize()?;
    ensure!(
        !parent.starts_with(&repo_path),
        "请将运行数据目录设在项目之外"
    );
    let tree = parent.join(absolute.file_name().context("缺少工作树名称")?);
    let meta = sidecar(&tree)?;
    ensure!(
        !tree.try_exists()? && !meta.try_exists()?,
        "工作树已存在，请发起新的运行"
    );
    repo.checked(&["worktree", "add", "--detach", git_path(&tree)?, base])
        .await?;
    let git = Git::new(&tree);
    for input in inputs {
        let m = fs::symlink_metadata(input).context("缺少前序补丁")?;
        ensure!(
            ordinary(&m) && m.is_file() && m.len() <= LIMIT as u64,
            "前序补丁异常或超过 8 MiB"
        );
        if m.len() == 0 {
            continue;
        }
        let path = input.canonicalize()?;
        git.checked(&[
            "apply",
            "--index",
            "--3way",
            "--whitespace=nowarn",
            "--",
            git_path(&path)?,
        ])
        .await
        .with_context(|| {
            format!(
                "集成补丁 {} 失败，可能存在冲突，已保留各方成果",
                input.display()
            )
        })?;
    }
    // Imported changes are staged but never committed. Later capture compares
    // the actual filesystem against this tree, even if a worker made commits.
    let before = git.value(&["write-tree"]).await?;
    let git_dir = git.value(&["rev-parse", "--absolute-git-dir"]).await?;
    save_new(&meta, format!("{base}\n{before}\n{git_dir}").as_bytes())
}

fn sensitive_name(part: &str) -> bool {
    let s = part.to_ascii_lowercase();
    matches!(
        s.as_str(),
        ".env"
            | ".aws"
            | ".ssh"
            | ".gnupg"
            | ".codex"
            | ".npmrc"
            | ".netrc"
            | ".pypirc"
            | "auth.json"
            | "kubeconfig"
            | "id_rsa"
            | "id_dsa"
            | "id_ecdsa"
            | "id_ed25519"
            | "config.local.json"
    ) || (s.starts_with(".env.") && !matches!(s.as_str(), ".env.example" | ".env.sample"))
        || [
            "credential",
            "secret",
            "api_key",
            "api-key",
            "password",
            "access_token",
        ]
        .iter()
        .any(|p| s.contains(p))
        || matches!(
            s.rsplit('.').next(),
            Some("pem" | "key" | "p12" | "pfx" | "ppk" | "jks" | "kdbx" | "gpg" | "redb")
        )
}

fn sensitive_data(bytes: &[u8]) -> bool {
    if bytes.contains(&0) {
        return false;
    }
    let text = String::from_utf8_lossy(bytes).to_ascii_lowercase();
    text.lines().any(|line| {
        let body = line.trim_start_matches([' ', '+', '-', '\t']);
        if body.starts_with("begin ") && body.trim_end().ends_with("private key-----") {
            return true;
        }
        let Some((key, value)) = body.split_once([':', '=']) else {
            return false;
        };
        let key = key.trim().trim_matches(['"', '\'']);
        let value = value.trim().trim_matches(['"', '\'', ',']);
        [
            "api_key",
            "api-key",
            "apikey",
            "access_token",
            "secret_access_key",
            "password",
            "client_secret",
            "authorization",
        ]
        .iter()
        .any(|name| key.ends_with(name))
            && value.len() >= 10
            && !value.starts_with('$')
            && value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || " +./_=-".contains(c))
    }) || text
        .split(|c: char| !c.is_ascii_alphanumeric() && !matches!(c, '-' | '_'))
        .any(|word| {
            word.len() >= 18
                && ["sk-", "github_pat_", "ghp_", "xoxb-", "akia"]
                    .iter()
                    .any(|s| word.starts_with(s))
        })
}

// Inspect paths before git add writes new blobs. Refuse rather than silently
// deliver a partial result. This is a guardrail, not a sandbox for untrusted CLIs.
fn inspect(tree: &Path, names: &[u8]) -> Result<()> {
    let mut total = 0;
    for raw in names.split(|&b| b == 0).filter(|name| !name.is_empty()) {
        let name = std::str::from_utf8(raw).context("文件名不是 UTF-8")?;
        let mut path = tree.to_owned();
        for part in Path::new(name).components() {
            let Component::Normal(part) = part else {
                anyhow::bail!("文件路径无效")
            };
            ensure!(
                !sensitive_name(&part.to_string_lossy()),
                "疑似私密文件，已停止导出：{name}"
            );
            path.push(part);
            let m = match fs::symlink_metadata(&path) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => break,
                other => other?,
            };
            ensure!(ordinary(&m), "不导出链接或特殊文件：{name}");
            if m.is_file() {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::MetadataExt;
                    ensure!(m.nlink() == 1, "不导出硬链接：{name}");
                }
                total += m.len();
                ensure!(
                    total <= 64 * 1024 * 1024,
                    "改动文件原始大小合计超过 64 MiB，请拆分任务"
                );
                ensure!(
                    !sensitive_data(&fs::read(&path)?),
                    "疑似密钥，已停止导出：{name}"
                );
            }
        }
    }
    Ok(())
}

async fn export(
    tree: &Path,
    expected: Option<&str>,
    patch: &Path,
) -> Result<(String, String, String)> {
    let tree = tree.canonicalize()?;
    let git = Git::new(&tree);
    let side = sidecar(&tree)?;
    let m = fs::symlink_metadata(&side)?;
    ensure!(
        ordinary(&m) && m.is_file() && m.len() < 64 * 1024,
        "工作树快照异常"
    );
    let meta = fs::read_to_string(side)?;
    let mut parts = meta.splitn(3, '\n');
    let base = parts.next().unwrap_or_default();
    let before = parts.next().unwrap_or_default();
    let dir = parts.next().context("工作树快照丢失")?;
    ensure!(
        valid_oid(base) && valid_oid(before) && expected.is_none_or(|e| e == base),
        "工作树基线不匹配"
    );
    git.guard().await?;
    ensure!(
        git.value(&["rev-parse", "--absolute-git-dir"]).await? == dir,
        "工作树身份已改变"
    );
    let from = if expected.is_some() { base } else { before };

    // A separate index includes committed, staged, unstaged and new files,
    // without altering what the worker or reviewer has staged.
    let tmp = tempfile::tempdir_in(tree.parent().context("工作树路径无效")?)?;
    let index = tmp.path().join("index");
    let scratch = Git {
        dir: &tree,
        index: Some(&index),
    };
    let staged = git.value(&["write-tree"]).await?;
    scratch.checked(&["read-tree", &staged]).await?;
    let mut paths = scratch
        .checked(&[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--name-only",
            "-z",
            from,
            "--",
        ])
        .await?;
    paths.extend(
        scratch
            .checked(&["ls-files", "--others", "--exclude-standard", "-z"])
            .await?,
    );
    inspect(&tree, &paths)?;
    scratch.checked(&["add", "-A", "--", "."]).await?;
    let after = scratch.value(&["write-tree"]).await?;
    let raw = git
        .checked(&[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--no-renames",
            "--raw",
            "-z",
            from,
            &after,
            "--",
        ])
        .await?;
    for record in raw.split(|&b| b == 0).step_by(2).filter(|r| !r.is_empty()) {
        let mode = record.split(|&b| b == b' ').nth(1);
        ensure!(
            matches!(mode, Some(b"000000" | b"100644" | b"100755")),
            "不导出链接、嵌套仓库或子模块"
        );
    }
    let data = git
        .checked(&[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--binary",
            "--full-index",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "-M",
            from,
            &after,
            "--",
        ])
        .await?;
    ensure!(!sensitive_data(&data), "补丁含疑似密钥，已停止导出");
    let stat = git
        .checked(&[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--stat=100",
            "-M",
            from,
            &after,
            "--",
        ])
        .await?;
    save_new(patch, &data)?;
    Ok((from.to_string(), after, short(&stat, 4000)))
}

pub async fn capture(tree: &Path, patch: &Path) -> Result<String> {
    let (_, _, stat) = export(tree, None, patch).await?;
    Ok(stat)
}

pub async fn verify(tree: &Path, base: &str, patch: &Path) -> Result<(String, bool)> {
    let (_, after, stat) = export(tree, Some(base), patch).await?;
    let git = Git::new(tree);
    let result = git
        .run(&[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "--check",
            base,
            &after,
            "--",
        ])
        .await?;
    ensure!(
        matches!(result.status.code(), Some(0 | 2)),
        "git diff --check 执行失败：{}",
        short(&result.stderr, 1000)
    );
    let changed = !stat.is_empty();
    let ok = changed && result.status.success();
    let check = if !changed {
        "无改动，无法交付"
    } else if ok {
        "通过"
    } else {
        "发现空白错误或冲突标记"
    };
    let preview = git
        .checked(&[
            "diff",
            "--no-ext-diff",
            "--no-textconv",
            "-M",
            base,
            &after,
            "--",
        ])
        .await?;
    let report = format!(
        "候选树 {after}\n基线 {base}\ngit diff --check · {check}（退出码 {}）\n{}{}\n{}",
        result.status.code().unwrap_or(-1),
        short(&result.stdout, 1600),
        stat,
        short(&preview, 12000)
    );
    Ok((report, ok))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn fixture() -> Result<(tempfile::TempDir, PathBuf, String)> {
        let data = tempfile::tempdir()?;
        let main = data.path().join("项目 root");
        fs::create_dir(&main)?;
        let git = Git::new(&main);
        git.checked(&["init", "-q"]).await?;
        git.checked(&["config", "user.name", "Test"]).await?;
        git.checked(&["config", "user.email", "test@example.invalid"])
            .await?;
        for file in ["a.txt", "old.txt", "del.txt"] {
            fs::write(main.join(file), format!("base {file}\n"))?;
        }
        git.checked(&["add", "."]).await?;
        git.checked(&["commit", "-qm", "base"]).await?;
        let base = baseline(&main).await?;
        Ok((data, main, base))
    }

    #[tokio::test]
    async fn captures_only_local_changes_and_replays_full_candidate() -> Result<()> {
        let (data, main, base) = fixture().await?;
        let file = |s: &str| data.path().join(s);
        let git = Git::new(&main);
        fs::write(main.join("a.txt"), "staged by user\n")?;
        git.checked(&["add", "a.txt"]).await?;
        fs::write(main.join("a.txt"), "local edit\n")?;
        let original_index = git.value(&["write-tree"]).await?;
        let a = file("成员 1");
        let b = file("worker b");
        let c = file("dependent");
        tokio::try_join!(
            checkout(&main, &a, &base, &[]),
            checkout(&main, &b, &base, &[])
        )?;
        fs::write(a.join("a.txt"), "commit\n")?;
        Git::new(&a).checked(&["commit", "-qam", "worker"]).await?;
        fs::rename(a.join("old.txt"), a.join("新名字.txt"))?;
        fs::remove_file(a.join("del.txt"))?;
        let bytes = [0, 0, 99, 0, 254];
        fs::write(b.join("data.bin"), bytes)?;
        let ap = file("a.patch");
        let bp = file("b.patch");
        let cp = file("c.patch");
        tokio::try_join!(capture(&a, &ap), capture(&b, &bp))?;
        checkout(&main, &c, &base, std::slice::from_ref(&ap)).await?;
        assert_eq!(fs::read(c.join("a.txt"))?, b"commit\n");
        fs::write(c.join("a.txt"), "second change\n")?;
        let stat = capture(&c, &cp).await?;
        assert!(stat.contains("a.txt") && !stat.contains("del.txt"));
        let candidate = file("candidate");
        checkout(&main, &candidate, &base, &[ap, bp, cp]).await?;
        let full = file("all.patch");
        let (report, ok) = verify(&candidate, &base, &full).await?;
        assert!(ok && report.contains("second change"), "{report}");
        let replay = file("replay");
        checkout(&main, &replay, &base, &[full]).await?;
        assert_eq!(fs::read(replay.join("a.txt"))?, b"second change\n");
        assert_eq!(fs::read(replay.join("新名字.txt"))?, b"base old.txt\n");
        assert_eq!(fs::read(replay.join("data.bin"))?, bytes);
        assert!(!replay.join("del.txt").exists());
        assert_eq!(git.value(&["write-tree"]).await?, original_index);
        assert_eq!(fs::read(main.join("a.txt"))?, b"local edit\n");
        assert_eq!(baseline(&main).await?, base);
        Ok(())
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn disables_hooks_and_rejects_links() -> Result<()> {
        use std::os::unix::fs::{symlink, PermissionsExt};
        let (data, main, base) = fixture().await?;
        let hook = main.join(".git/hooks/post-checkout");
        fs::create_dir_all(hook.parent().unwrap())?;
        fs::write(&hook, "#!/bin/sh\nexit 1\n")?;
        fs::set_permissions(&hook, fs::Permissions::from_mode(0o755))?;
        let tree = data.path().join("task");
        checkout(&main, &tree, &base, &[]).await?;
        symlink(main.join("a.txt"), tree.join("link.txt"))?;
        let patch = data.path().join("blocked.patch");
        assert!(capture(&tree, &patch).await.is_err() && !patch.exists());
        Ok(())
    }

    #[tokio::test]
    async fn conflicts_preserve_inputs_and_report_files() -> Result<()> {
        let (data, main, base) = fixture().await?;
        let mut patches = Vec::new();
        for name in ["left", "right"] {
            let path = data.path().join(name);
            checkout(&main, &path, &base, &[]).await?;
            fs::write(path.join("a.txt"), name)?;
            let patch = path.with_extension("patch");
            capture(&path, &patch).await?;
            patches.push(patch);
        }
        let error = checkout(&main, &data.path().join("merge"), &base, &patches)
            .await
            .unwrap_err();
        assert!(format!("{error:#}").contains("a.txt"), "{error:#}");
        assert!(patches.iter().all(|p| p.is_file()));
        assert_eq!(fs::read(main.join("a.txt"))?, b"base a.txt\n");
        Ok(())
    }

    #[tokio::test]
    async fn blocks_secrets_and_rejects_invalid_or_empty_delivery() -> Result<()> {
        let (data, main, base) = fixture().await?;
        let tree = data.path().join("task");
        let patch = data.path().join("candidate.patch");
        fs::create_dir(main.join("nested"))?;
        assert!(baseline(&main.join("nested")).await.is_err());
        assert!(checkout(&main, &main.join("forbidden/path"), &base, &[])
            .await
            .is_err());
        assert!(!main.join("forbidden").exists());
        assert!(checkout(&main, &tree, "--help", &[]).await.is_err());
        checkout(&main, &tree, &base, &[]).await?;
        assert!(checkout(&main, &tree, &base, &[]).await.is_err());
        assert!(
            !verify(&tree, &base, &data.path().join("empty.patch"))
                .await?
                .1
        );
        fs::write(tree.join(".env.local"), "example\n")?;
        assert!(capture(&tree, &patch).await.is_err() && !patch.exists());
        fs::remove_file(tree.join(".env.local"))?;
        fs::write(tree.join("notes"), format!("{}{}", "sk-", "a".repeat(25)))?;
        assert!(capture(&tree, &patch).await.is_err() && !patch.exists());
        fs::write(tree.join("notes"), "trailing whitespace  \n")?;
        assert!(verify(&tree, &"0".repeat(40), &patch).await.is_err());
        let (report, ok) = verify(&tree, &base, &patch).await?;
        assert!(!ok && report.contains("notes"), "{report}");
        Ok(())
    }
}

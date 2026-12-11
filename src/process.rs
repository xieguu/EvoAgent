// Every worker waits for a launch envelope. On Windows the parent assigns this
// waiting host to its kill-on-close job before the CLI can create descendants.
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{env, ffi::OsStr, io::{Read, Write}, path::{Path, PathBuf}, process::{Command, Stdio}};
use crate::model::{Actor, Config};

#[derive(Serialize, Deserialize)]
pub struct Launch {
    pub binary: PathBuf,
    pub args: Vec<String>,
    pub prompt: String
}

fn find_exe(name: &str) -> Option<PathBuf> {
    let paths=env::var_os("PATH")?;
    for dir in env::split_paths(&paths).filter(|d|d.is_absolute()) {
        let name=if cfg!(windows) { format!("{name}.exe") } else { name.into() };
        let file=dir.join(name);
        if file.is_file() {return Some(file)}
    }
    None
}
pub fn resolve(cfg: &Config, actor: Actor) -> Result<(PathBuf, Vec<String>)> {
    let (name, explicit, npm)=match actor {
        Actor::Codex=>("codex", &cfg.codex_path, "@openai/codex/bin/codex.js"),
        Actor::Claude=>("claude", &cfg.claude_path, "@anthropic-ai/claude-code/cli.js"),
        Actor::Lead=>bail!("统筹模型使用 HTTP 接口"),
    };
    let path=if explicit.trim().is_empty() {
        find_exe(name).or_else(|| {
            let paths=env::var_os("PATH")?;
            env::split_paths(&paths).filter(|p|p.is_absolute()).map(|p|p.join("node_modules").join(npm)).find(|p|p.is_file())
        }).with_context(||format!("未找到 {name}，请填写其 .exe 或官方 JS 入口绝对路径"))?
    } else {
        let p=PathBuf::from(explicit);
        ensure!(p.is_absolute() && p.is_file(), "CLI 路径须指向已有文件的绝对路径");p
    };
    let ext=path.extension().and_then(OsStr::to_str).unwrap_or("").to_lowercase();
    if matches!(ext.as_str(), "js"|"mjs"|"cjs") {
        return Ok((find_exe("node").context("JS 入口需要 node.exe")?, vec![path.to_string_lossy().into_owned()]));
    }
    ensure!(!cfg!(windows) || ext=="exe", "Windows 请选择 .exe 或官方 JS 入口");
    Ok((path, vec![]))
}
pub fn launch(cfg:&Config, actor:Actor, prompt:String, edit:bool)->Result<Launch> {
    let (binary, mut args)=resolve(cfg, actor)?;
    let tail=match actor {
        Actor::Codex=>vec!["exec", "--json", "--sandbox", if edit {
            "workspace-write"
        } else {
            "read-only"
        }, "--skip-git-repo-check", "-"],
        Actor::Claude=>vec!["-p", "--verbose", "--output-format", "stream-json", "--permission-mode", if edit {
            "acceptEdits"
        } else {
            "plan"
        }, "--tools", if edit {
            "Read,Glob,Grep,Edit,Write"
        } else {
            "Read,Glob,Grep"
        }],
        Actor::Lead=>bail!("无 CLI 入口"),
    };
    args.extend(tail.into_iter().map(String::from));Ok(Launch {binary, args, prompt})
}
pub fn host()->Result<i32> {
    let mut bytes=Vec::new();
    std::io::stdin().take(2_000_000).read_to_end(&mut bytes)?;
    let launch:Launch=serde_json::from_slice(&bytes)?;
    let mut child=Command::new(launch.binary).args(launch.args).stdin(Stdio::piped()).spawn()?;
    let result=child.stdin.take().context("无法连接输入管道")?.write_all(launch.prompt.as_bytes());
    if let Err(e)=result {
        let _=child.kill();
        let _=child.wait();
        return Err(e.into())
    }
    Ok(child.wait()?.code().unwrap_or(1))
}
#[cfg(windows)]
pub struct Tree(windows_sys::Win32::Foundation::HANDLE);
// The handle is owned exclusively and is only closed on Drop.
#[cfg(windows)] unsafe impl Send for Tree {}
#[cfg(windows)] unsafe impl Sync for Tree {}
#[cfg(windows)]
impl Tree {
    pub fn attach(pid:u32)->Result<Self> {
        use windows_sys::Win32::{Foundation::CloseHandle, System::{JobObjects::*, Threading::*}};
        unsafe {
            let h=CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if h.is_null() {return Err(std::io::Error::last_os_error().into())}
            let tree=Tree(h);
            let mut info:JOBOBJECT_EXTENDED_LIMIT_INFORMATION=std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if SetInformationJobObject(h, JobObjectExtendedLimitInformation, &info as *const _ as _, std::mem::size_of_val(&info) as u32)==0 {
                return Err(std::io::Error::last_os_error().into())
            }
            let proc=OpenProcess(PROCESS_SET_QUOTA|PROCESS_TERMINATE, 0, pid);
            if proc.is_null() {return Err(std::io::Error::last_os_error().into())}
            let ok=AssignProcessToJobObject(h, proc);
            let error=std::io::Error::last_os_error();CloseHandle(proc);
            if ok==0 {return Err(error.into())} Ok(tree)
        }
    }
}
#[cfg(windows)] impl Drop for Tree {fn drop(&mut self) {unsafe {windows_sys::Win32::Foundation::CloseHandle(self.0);}}}
#[cfg(not(windows))] pub struct Tree;
#[cfg(not(windows))] impl Tree {pub fn attach(_:u32)->Result<Self> {Ok(Self)}}

pub async fn git(root:&Path, args:&[&str])->Result<String> {
    let mut cmd=tokio::process::Command::new("git");
    let child=cmd.current_dir(root).env_remove("MOLTBOOK_API_KEY").env("GIT_TERMINAL_PROMPT", "0").args(args).kill_on_drop(true)
    .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let out=tokio::time::timeout(std::time::Duration::from_secs(30), child.wait_with_output()).await??;
    ensure!(out.status.success(), "Git: {}", String::from_utf8_lossy(&out.stderr));
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

// Every worker waits for a launch envelope. On Windows the parent assigns this
// waiting host to its kill-on-close job before the CLI can create descendants.
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use std::{env, ffi::OsStr, io::{Read, Write}, path::{Path, PathBuf}, process::{Command, Stdio}};
use crate::model::{Actor, Config, Profile};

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
pub fn resolve(cfg: &Config, actor: Actor, profile: &Profile) -> Result<(PathBuf, Vec<String>)> {
    let (name, fallback, npm) = match actor {
        Actor::Codex => ("codex", cfg.codex_path.as_str(), Some("@openai/codex/bin/codex.js")),
        Actor::Claude => ("claude", cfg.claude_path.as_str(), Some("@anthropic-ai/claude-code/cli.js")),
        Actor::Agy => ("agy", "", None),
        Actor::Api => ("curl", "", None),
        Actor::Lead => bail!("旧统筹配置尚未迁移"),
    };
    let explicit = if profile.entry.trim().is_empty() { fallback } else { profile.entry.trim().trim_matches('"') };
    let named = explicit.is_empty() || [name.to_string(),format!("{name}.cmd"),format!("{name}.exe")].iter().any(|n|n.eq_ignore_ascii_case(explicit));
    let npm_entry = |dir: &Path| npm.map(|n|dir.join("node_modules").join(n)).filter(|p|p.is_file());
    let resolve_shim = |p: &Path| -> Result<PathBuf> {
        ensure!(p.file_stem().and_then(OsStr::to_str).is_some_and(|n|n.eq_ignore_ascii_case(name)), "请选择对应工具的官方 .cmd 入口");
        let dir=p.parent().context("无效入口目录")?;
        let exe=dir.join(format!("{name}.exe"));
        if exe.is_file() { Ok(exe) } else { npm_entry(dir).context("此 .cmd 旁未找到官方入口，请填写实际 .exe 或 JS 路径") }
    };
    let path = if named {
        let dirs=env::var_os("PATH").unwrap_or_default();
        let shim=if explicit.to_lowercase().ends_with(".cmd") {
            env::split_paths(&dirs).filter(|p|p.is_absolute()).map(|p|p.join(format!("{name}.cmd"))).find(|p|p.is_file())
        } else { None };
        if let Some(p)=shim { resolve_shim(&p)? } else {
            find_exe(name).or_else(||env::split_paths(&dirs).filter(|p|p.is_absolute()).find_map(|p|npm_entry(&p)))
                .with_context(||format!("未找到 {name}，请在成员设置填写已安装程序的绝对路径"))?
        }
    } else {
        let p=PathBuf::from(explicit);
        ensure!(p.is_absolute() && p.is_file(), "调用入口须为已有文件的绝对路径");
        if p.extension().and_then(OsStr::to_str).is_some_and(|e|e.eq_ignore_ascii_case("cmd")) { resolve_shim(&p)? } else { p }
    };
    let ext=path.extension().and_then(OsStr::to_str).unwrap_or("").to_lowercase();
    if matches!(ext.as_str(), "js"|"mjs"|"cjs") {
        return Ok((find_exe("node").context("JS 入口需要 Node.js")?, vec![path.to_string_lossy().into_owned()]));
    }
    ensure!(!cfg!(windows) || ext=="exe", "请选择 .exe 或官方 JS 入口");
    Ok((path, vec![]))
}

pub fn ready(cfg: &Config, actor: Actor, profile: &Profile) -> Result<()> {
    profile.validate(actor)?;
    if actor==Actor::Api {
        crate::model::validate_endpoint(&profile.endpoint)?;
        ensure!(!profile.model.trim().is_empty(), "请在成员设置填写 API 模型");
    }
    resolve(cfg,actor,profile)?;
    Ok(())
}

pub fn launch(cfg:&Config, actor:Actor, profile:&Profile, mut prompt:String, edit:bool, conversation:bool)->Result<Launch> {
    let (binary, mut args)=if profile.entry == crate::simulator::ENTRY {
        let protocol = match actor {
            Actor::Codex => "codex", Actor::Claude => "claude", Actor::Agy => "agy",
            _ => bail!("此执行器不支持离线 CLI 演示"),
        };
        (env::current_exe()?,vec!["--simulate-cli".into(),protocol.into()])
    } else {
        resolve(cfg, actor, profile)?
    };
    match actor {
        Actor::Codex => {
            args.extend(["exec","--json","--sandbox",if edit {"workspace-write"} else {"read-only"},"--skip-git-repo-check"].map(String::from));
            if !profile.model.is_empty() { args.extend(["-m".into(),profile.model.clone()]); }
            for (key,val) in [("model_provider",&profile.provider),("model_reasoning_effort",&profile.effort)] {
                if !val.is_empty() { args.extend(["-c".into(),format!("{key}={}",serde_json::to_string(val)?)]); }
            }
            if conversation {args.push("--ephemeral".into());}
            args.push("-".into());
        }
        Actor::Claude => {
            args.extend(["-p","--verbose","--output-format","stream-json"].map(String::from));
            if conversation {
                args.extend(["--tools","","--disallowedTools","mcp__*"].map(String::from));
            } else {
                args.extend(["--permission-mode",if edit {"acceptEdits"} else {"plan"},
                    "--tools", if edit {"Read,Glob,Grep,Edit,Write"} else {"Read,Glob,Grep"},
                    "--disallowedTools","mcp__*"].map(String::from));
            }
            if !profile.model.is_empty() {args.extend(["--model".into(),profile.model.clone()]);}
        }
        Actor::Agy => {
            args.extend(["--sandbox","--input-format","stream-json","--output-format","stream-json"].map(String::from));
            if !profile.model.is_empty() {args.extend(["--model".into(),profile.model.clone()]);}
            prompt=serde_json::json!({"event":"user","message":{"content":prompt}}).to_string()+"\n";
        }
        _ => bail!("此调用方式不使用代理 CLI"),
    }
    Ok(Launch {binary,args,prompt})
}
pub fn host()->Result<i32> {
    let mut bytes=Vec::new();
    std::io::stdin().take(2_000_000).read_to_end(&mut bytes)?;
    let launch:Launch=serde_json::from_slice(&bytes)?;
    let mut child=Command::new(&launch.binary).args(launch.args).stdin(Stdio::piped()).spawn()
        .with_context(||format!("不能启动 {}",launch.binary.display()))?;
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
    let child=cmd.current_dir(root).env_remove("EVO_IMAGE_API_KEY").env_remove("MOLTBOOK_API_KEY").env_remove("BRAVE_SEARCH_API_KEY").env("GIT_TERMINAL_PROMPT", "0").args(args).kill_on_drop(true)
    .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let out=tokio::time::timeout(std::time::Duration::from_secs(30), child.wait_with_output()).await??;
    ensure!(out.status.success(), "Git: {}", String::from_utf8_lossy(&out.stderr));
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

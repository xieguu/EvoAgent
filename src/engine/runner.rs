//! Run a member task through its API or CLI, including cancellation-safe CLI streams.
use super::{
    usage,
    workspace::{check_api_write, prepare_workspace, write_allowed},
    Outcome,
};
use crate::{git, model::*, process, projects::App, prompts};
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::{collections::VecDeque, process::Stdio};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader},
    sync::mpsc,
};

fn stream_event(actor: Actor, v: &Value, out: &mut Outcome) -> String {
    let ty = v["type"].as_str().unwrap_or("event");
    match (actor, ty) {
        (Actor::Codex, "item.completed") if v["item"]["type"] == "agent_message" => {
            let txt = v["item"]["text"].as_str().unwrap_or("");
            out.text = clip(txt, 24000);
            return clip(txt, 1800);
        }
        (Actor::Codex, "turn.completed") => out.usage = usage(v),
        (Actor::Claude, "system") => out.usage.model = v["model"].as_str().map(String::from),
        (Actor::Claude, "result") => {
            let model = out.usage.model.take();
            out.usage = usage(v);
            out.usage.model = out.usage.model.take().or(model);
            // Claude reports uncached input separately from reads and cache creation.
            if let Some(input) = out.usage.input {
                out.usage.input = Some(
                    input
                        .saturating_add(out.usage.cached.unwrap_or(0))
                        .saturating_add(
                            v["usage"]["cache_creation_input_tokens"]
                                .as_u64()
                                .unwrap_or(0),
                        ),
                )
            }
            out.text = clip(v["result"].as_str().unwrap_or(""), 24000);
            return clip(&out.text, 1800);
        }
        _ => {}
    }
    let label = v["item"]["type"]
        .as_str()
        .or(v["subtype"].as_str())
        .unwrap_or("");
    format!("{ty} {label}")
}
async fn read_stream<R: AsyncRead + Unpin>(
    reader: R,
    kind: &'static str,
    tx: mpsc::Sender<(&'static str, String)>,
) {
    let mut lines = BufReader::new(reader).lines();
    while let Ok(Some(line)) = lines.next_line().await {
        if tx.send((kind, line)).await.is_err() {
            break;
        }
    }
}
fn handoff(s: &State, job: &Job) -> String {
    if job.role != "worker" || job.parent.is_none() {
        return String::new();
    }
    let mut notes = Vec::new();
    for prior in s.jobs.iter().filter(|j| {
        j.parent == job.parent
            && j.role == "worker"
            && j.stage < job.stage
            && j.status != "superseded"
    }) {
        notes.push(format!(
            "#{} {}（{}，{}）：{}",
            prior.id,
            prior.addressed_as,
            prior.position,
            prior.status,
            clip(
                if prior.error.is_empty() {
                    &prior.output
                } else {
                    &prior.error
                },
                1200
            )
        ));
        if let Some(w) = &prior.workspace {
            notes.push(format!(
                "工作树 {}，独立结果未自动合并。{}",
                w,
                clip(&prior.changes, 800)
            ));
        }
    }
    if notes.is_empty() {
        String::new()
    } else {
        format!("\n前序成员的结果（仅供核验）：\n{}", notes.join("\n"))
    }
}

pub(super) async fn run(app: &App, job: &Job) -> Result<Outcome> {
    let isolated = tempfile::tempdir()?;
    let probe = job.role == "probe";
    let chat = matches!(job.role.as_str(), "discussion" | "report");
    let task = job.role == "room_task";
    let history = crate::room::context(&app.state.lock().unwrap(), job);
    let evidence = crate::online::collect(app, job).await?;
    let mut request = job.prompt.clone();
    if let Some(d) = &job.delivery {
        if d.passes > 1 {
            request.push_str(&format!("\n这是第 {} / {} 轮。结合前面发言补充新内容，最后一轮给出结论。每轮直接给出本轮内容，等待和投递由本机处理。",d.pass,d.passes));
        }
        if d.due > 0 {
            request.push_str("\n由本机调度器负责准时投递。现在请直接撰写完整的最终总结，忽略原文中的等待要求。不要只回复确认或承诺。");
        }
    }
    if chat || probe {
        let msg = if probe {
            job.prompt.clone()
        } else {
            format!("{history}{request}")
        };
        let system = prompts::dialogue(&job.role);
        if job.actor == Actor::Api {
            if !evidence.is_empty() {
                let (text, usage) = crate::curl::sourced(app, job, system, &msg, &evidence).await?;
                return Ok(Outcome {
                    text,
                    usage,
                    ..Default::default()
                });
            }
            let messages = if probe {
                json!([{"role":"user","content":msg}])
            } else {
                json!([{"role":"system","content":system},{"role":"user","content":msg}])
            };
            let (text, usage) = crate::curl::chat(app, &job.profile, &messages).await?;
            return Ok(Outcome {
                text,
                usage,
                ..Default::default()
            });
        }
        let input = if probe {
            msg
        } else {
            format!("{system}\n{msg}\n{evidence}")
        };
        return run_cli_at(app, job, input, isolated.path(), false).await;
    }
    if job.edit {
        ensure!(
            write_allowed(app, &app.state.lock().unwrap(), job),
            "编辑权限已撤销，未执行写入"
        );
        if job.actor == Actor::Api {
            check_api_write(app, job.id)?;
        }
    }
    let root = prepare_workspace(app, job).await?;
    let prior = handoff(&app.state.lock().unwrap(), job);
    let mut text = if task {
        format!("{history}当前任务：\n{request}")
    } else {
        prompts::worker(job, &prior)
    };
    if !evidence.is_empty() {
        if job.actor == Actor::Api && !job.edit && !job.api_read {
            let (text, usage) =
                crate::curl::sourced(app, job, "直接回答任务，按来源编号引用。", &text, &evidence)
                    .await?;
            return Ok(Outcome {
                text,
                usage,
                ..Default::default()
            });
        }
        text.push_str(&format!("\n{evidence}"));
    }
    if job.api_read {
        let (text, usage) = crate::api_tools::run(app, job, &root, &text).await?;
        return Ok(Outcome {
            text,
            usage,
            ..Default::default()
        });
    }
    if job.edit {
        text.push_str("\n只在当前独立工作树内完成任务，不推送、部署、访问凭据或安装依赖。如实说明改动和验证结果。");
    } else if job.actor == Actor::Api {
        text.push_str("\n本次仅文本答复，未授权本地文件操作。");
    } else {
        text.push_str("\n此任务仅可读取，不能修改文件。");
    }
    if job.actor == Actor::Api && job.edit {
        let (text, usage) = crate::api_tools::run(app, job, &root, &text).await?;
        let changes = git::context_excerpt(
            &root,
            &["status", "--short", "--branch", "--untracked-files=all"],
            6000,
        )
        .await;
        return Ok(Outcome {
            text,
            usage,
            changes,
            ..Default::default()
        });
    }
    if job.actor == Actor::Api || (job.actor == Actor::Agy && !job.edit) {
        let files = git::context_excerpt(&root, &["ls-files"], 5000).await;
        let status = git::context_excerpt(&root, &["status", "--short", "--branch"], 2000).await;
        text.push_str(&format!(
            "\n项目文件列表（节选）\n{files}\nGit 状态\n{status}"
        ));
    }
    if job.actor == Actor::Api {
        let (text, usage) =
            crate::curl::chat(app, &job.profile, &json!([{"role":"user","content":text}])).await?;
        return Ok(Outcome {
            text,
            usage,
            ..Default::default()
        });
    }
    let cwd = if job.actor == Actor::Agy && !job.edit {
        isolated.path()
    } else {
        root.as_path()
    };
    run_cli_at(app, job, text, cwd, job.edit).await
}

pub(crate) async fn run_cli_at(
    app: &App,
    job: &Job,
    text: String,
    root: &std::path::Path,
    edit: bool,
) -> Result<Outcome> {
    if edit {
        ensure!(
            write_allowed(app, &app.state.lock().unwrap(), job),
            "启动前编辑权限已撤销"
        );
    }
    let spec = process::launch(
        &app.config(),
        job.actor,
        &job.profile,
        text,
        edit,
        matches!(job.role.as_str(), "discussion" | "report" | "probe"),
    )?;
    let mut cmd = tokio::process::Command::new(std::env::current_exe()?);
    cmd.arg("--agent-host")
        .current_dir(root)
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if job.role == "studio_demo" {
        cmd.env_clear();
        for name in ["SystemRoot", "WINDIR", "TEMP", "TMP", "LANG"] {
            if let Some(value) = std::env::var_os(name) {
                cmd.env(name, value);
            }
        }
    }
    cmd.env_remove("EVO_IMAGE_API_KEY")
        .env_remove("MOLTBOOK_API_KEY")
        .env_remove("BRAVE_SEARCH_API_KEY");
    if !app.config().api_key_env.is_empty() {
        cmd.env_remove(&app.config().api_key_env);
    }
    let mut child = cmd.spawn()?;
    let pid = child.id().context("CLI 进程未启动")?;
    let _tree = process::Tree::attach(pid).context("无法将执行进程加入 Windows Job Object")?;
    app.change(|s| {
        s.get_mut(job.id)?.pid = Some(pid);
        Ok(())
    })?;
    let bytes = serde_json::to_vec(&spec)?;
    let mut stdin = child.stdin.take().context("缺少进程输入管道")?;
    let (tx, mut rx) = mpsc::channel(64);
    tokio::spawn(read_stream(
        child.stdout.take().unwrap(),
        "stdout",
        tx.clone(),
    ));
    tokio::spawn(read_stream(child.stderr.take().unwrap(), "stderr", tx));
    stdin.write_all(&bytes).await?;
    drop(stdin);
    let mut log = app.job_log(job.id)?;
    let mut out = Outcome::default();
    let mut diagnostics = VecDeque::new();
    let mut protocol_error = None;
    while let Some((stream, line)) = rx.recv().await {
        let summary = if stream == "stdout" {
            match serde_json::from_str::<Value>(&line) {
                Ok(v) => {
                    if v["type"] == "turn.failed"
                        || (v["type"] == "result" && v["is_error"] == true)
                        || (v["event"] == "result" && v["result"]["is_error"] == true)
                    {
                        protocol_error = Some(clip(
                            v["error"]["message"]
                                .as_str()
                                .or(v["result"]["error"].as_str())
                                .or(v["result"].as_str())
                                .unwrap_or("模型返回失败"),
                            1000,
                        ));
                    }
                    if job.actor == Actor::Agy && v["event"] == "result" {
                        out.text = clip(v["result"]["response"].as_str().unwrap_or(""), 24000);
                        out.usage = usage(&v["result"]);
                        clip(&out.text, 1800)
                    } else if v["type"] == "error" {
                        let message = clip(v["message"].as_str().unwrap_or("模型错误"), 800);
                        if diagnostics.len() >= 3 {
                            diagnostics.pop_front();
                        }
                        diagnostics.push_back(message.clone());
                        message
                    } else {
                        stream_event(job.actor, &v, &mut out)
                    }
                }
                Err(_) => clip(&line, 1200),
            }
        } else {
            if diagnostics.len() >= 3 {
                diagnostics.pop_front();
            }
            diagnostics.push_back(clip(&line, 400));
            clip(&line, 1200)
        };
        log.record(stream, &summary)?;
    }
    let status = child.wait().await?;
    out.exit = status.code();
    app.change(|s| {
        let j = s.get_mut(job.id)?;
        j.exit_code = out.exit;
        j.usage = out.usage.clone();
        Ok(())
    })?;
    ensure!(
        status.success() && protocol_error.is_none(),
        "{:?} 调用失败（退出码 {:?}）{} {}",
        job.actor,
        status.code(),
        protocol_error.unwrap_or_default(),
        diagnostics.into_iter().collect::<Vec<_>>().join(" ")
    );
    ensure!(
        !out.text.is_empty(),
        "CLI 已退出，未收到最终结果；请检查事件日志及 CLI 版本"
    );
    if edit {
        out.changes = git::excerpt(root, &["status", "--short", "--branch"], 6000).await?;
    }
    Ok(out)
}

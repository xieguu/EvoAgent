//! Offline, deterministic CLI fixtures. Only the studio can opt in. The goal
//! supplies a display name and a duration, never paths, programs or source code.
use anyhow::{bail, ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::Path,
};

pub const ENTRY: &str = "evo-internal:demo";
const TEMPLATE: &str = include_str!("demo_timer.html");
const MAX_BYTES: u64 = 256 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Kind {
    Spec,
    Design,
    Logic,
    Review,
}

#[derive(Deserialize)]
struct Task {
    goal: String,
    kind: Kind,
    attempt: u32,
    #[serde(default)]
    repair_demo: bool,
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
struct Settings {
    title: String,
    minutes: u16,
}

fn requested(goal: &str) -> Settings {
    let title = [
        ('「', '」'),
        ('『', '』'),
        ('“', '”'),
        ('"', '"'),
        ('《', '》'),
    ]
    .iter()
    .find_map(|&(open, close)| {
        let text = goal.split_once(open)?.1.split_once(close)?.0.trim();
        (!text.is_empty()).then_some(text)
    })
    .unwrap_or("深空漫游")
    .chars()
    .filter(|c| !c.is_control())
    .take(36)
    .collect();
    let normalized: String = goal
        .chars()
        .map(|c| match c {
            '０'..='９' => (b'0' + (c as u32 - '０' as u32) as u8) as char,
            _ => c.to_ascii_lowercase(),
        })
        .collect();
    let minutes = ["分钟", "分鐘", "min"]
        .into_iter()
        .flat_map(|unit| normalized.match_indices(unit))
        .find_map(|(offset, _)| {
            let before = normalized[..offset].trim_end();
            let prefix = before.trim_end_matches(|c: char| c.is_ascii_digit());
            if prefix.ends_with(['-', '.']) {
                return None;
            }
            before[prefix.len()..].parse::<u16>().ok()
        })
        .filter(|n| (1..=180).contains(n))
        .unwrap_or(25);
    Settings { title, minutes }
}

// The parent assigns the child a fresh directory. create_new also rejects an
// existing symlink or hardlink without truncating its target.
fn create(dir: &Path, name: &str, contents: &str) -> Result<()> {
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(dir.join(name))
        .with_context(|| format!("无法新建演示文件 {name}，不会覆盖已有文件"))?;
    file.write_all(contents.as_bytes())?;
    Ok(())
}

fn read(dir: &Path, name: &str) -> Result<String> {
    let path = dir.join(name);
    let meta = fs::symlink_metadata(&path).with_context(|| format!("缺少演示文件 {name}"))?;
    ensure!(
        meta.is_file() && meta.len() <= MAX_BYTES,
        "演示文件 {name} 不是普通小文件"
    );
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    let meta = file.metadata()?;
    ensure!(meta.is_file(), "演示输入必须是普通文件");
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        ensure!(
            meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "拒绝读取重解析点"
        );
    }
    let mut text = String::new();
    file.take(MAX_BYTES + 1).read_to_string(&mut text)?;
    ensure!(text.len() as u64 <= MAX_BYTES, "演示文件过大");
    Ok(text)
}

// No model self-report counts as verification. Check both inputs against the
// original goal and our bundled template before inserting any text in HTML.
fn validate(dir: &Path, goal: &str) -> Result<Settings> {
    let html = read(dir, "index.html")?;
    ensure!(
        html == TEMPLATE,
        "index.html 与内置演示模板不一致，停止导出"
    );
    let config: Settings =
        serde_json::from_str(&read(dir, "settings.json")?).context("settings.json 格式无效")?;
    let expected = requested(goal);
    ensure!(
        config.title == expected.title,
        "settings.json 标题与目标不符"
    );
    ensure!(
        config.minutes == expected.minutes,
        "settings.json 时长错误，期望 {} 分钟，实际 {} 分钟。请修正 minutes 后重新验收。",
        expected.minutes,
        config.minutes
    );
    Ok(config)
}

pub fn assemble(dir: &Path, goal: &str) -> Result<(String, bool)> {
    let cfg = match validate(dir, goal) {
        Ok(cfg) => cfg,
        Err(error) => return Ok((format!("演示验收未通过 · {error:#}"), false)),
    };
    // The title placeholder occurs once, in an HTML text node. Replace last
    // so that a title containing template markers stays literal.
    let title = cfg
        .title
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    let output = TEMPLATE
        .replace("{{minutes}}", &cfg.minutes.to_string())
        .replace("{{title}}", &title);
    create(dir, "dist.html", &output)?;
    ensure!(read(dir, "dist.html")? == output, "dist.html 回读校验失败");
    Ok((format!(
        "演示验收通过 · index.html 与内置模板一致，settings.json 标题与 {} 分钟时长符合目标。已写入并回读 dist.html（{} 字节）。",
        cfg.minutes, output.len()
    ), true))
}

fn execute(dir: &Path, task: Task) -> Result<String> {
    let mut cfg = requested(&task.goal);
    let minutes = cfg.minutes;
    match task.kind {
        Kind::Spec => {
            let spec = format!(
                "离线演示 · {}\n单页专注计时器，初始时长 {minutes} 分钟。\n界面使用 index.html，参数来自 settings.json。\n验收时核对标题、分钟数与内置模板，输出独立的 dist.html。\n手动检查开始、暂停、重置、时长及主题切换。",
                cfg.title
            );
            create(dir, "spec.txt", &spec)?;
            Ok(format!("已写入 spec.txt。目标时长 {minutes} 分钟，界面与参数可并行准备。"))
        }
        Kind::Design => {
            create(dir, "index.html", TEMPLATE)?;
            Ok("已写入 index.html 专注计时器模板，含响应式界面、键盘操作和日夜主题。等待合入参数。".into())
        }
        Kind::Logic => {
            if task.repair_demo && task.attempt == 1 {
                cfg.minutes = minutes % 180 + 1;
            }
            create(dir, "settings.json", &serde_json::to_string_pretty(&cfg)?)?;
            Ok(format!("已写入 settings.json，初始时长 {} 分钟。", cfg.minutes))
        }
        Kind::Review => Ok(match validate(dir, &task.goal) {
            Ok(_) => format!("已读取 index.html 和 settings.json，模板匹配，标题与 {minutes} 分钟时长符合要求。请在浏览器中试用交互。"),
            Err(e) => format!("检查发现偏差 · {e:#}"),
        }),
    }
}

fn decode(protocol: &str, input: &str) -> Result<Task> {
    match protocol {
        "codex" | "claude" => Ok(serde_json::from_str(input)?),
        "agy" => {
            let envelope: Value = serde_json::from_str(input)?;
            ensure!(envelope["event"] == "user", "agy 演示输入事件无效");
            let prompt = envelope["message"]["content"]
                .as_str()
                .context("缺少 agy 演示输入")?;
            Ok(serde_json::from_str(prompt)?)
        }
        _ => bail!("不支持的模拟协议"),
    }
}

pub fn cli() -> Result<()> {
    let protocol = std::env::args().nth(2).context("缺少模拟协议")?;
    let mut input = String::new();
    std::io::stdin()
        .take(MAX_BYTES + 1)
        .read_to_string(&mut input)?;
    ensure!(input.len() as u64 <= MAX_BYTES, "模拟输入过长");
    let task = decode(&protocol, &input).context("模拟任务格式无效")?;
    let model = format!("offline-demo-{protocol}");
    let start = match protocol.as_str() {
        "codex" => json!({"type":"turn.started"}),
        "claude" => json!({"type":"system","subtype":"init","model":model}),
        _ => json!({"event":"start"}),
    };
    println!("{start}");
    // A brief, visible execution interval for the parallelism demonstration.
    std::thread::sleep(std::time::Duration::from_millis(650));
    let message = format!(
        "【离线模拟 · {protocol}】{}",
        execute(Path::new("."), task)?
    );
    let result = match protocol.as_str() {
        "codex" => {
            println!(
                "{}",
                json!({"type":"item.completed","item":{"type":"agent_message","text":message}})
            );
            json!({"type":"turn.completed","model":model,"total_cost_usd":0})
        }
        "claude" => {
            json!({"type":"result","result":message,"is_error":false,"model":model,"total_cost_usd":0})
        }
        _ => {
            json!({"event":"result","result":{"response":message,"is_error":false,"model":model,"total_cost_usd":0}})
        }
    };
    println!("{result}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    const GOAL: &str = "做一个名叫「星海」的 ４５ 分钟计时器";
    fn task(kind: Kind, attempt: u32) -> Task {
        Task {
            goal: GOAL.into(),
            kind,
            attempt,
            repair_demo: true,
        }
    }

    #[test]
    fn deliberate_failure_repair_and_review() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        execute(dir, task(Kind::Spec, 1))?;
        execute(dir, task(Kind::Design, 1))?;
        execute(dir, task(Kind::Logic, 1))?;
        let (msg, ok) = assemble(dir, GOAL)?;
        assert!(!ok && msg.contains("45 分钟") && msg.contains("46 分钟"));
        assert!(!dir.join("dist.html").exists());
        fs::remove_file(dir.join("settings.json"))?;
        execute(dir, task(Kind::Logic, 2))?;
        assert!(execute(dir, task(Kind::Review, 1))?.contains("符合要求"));
        assert!(assemble(dir, GOAL)?.1);
        let result = read(dir, "dist.html")?;
        assert!(result.contains("星海") && !result.contains("{{minutes}}"));
        assert!(assemble(dir, GOAL).is_err());
        Ok(())
    }

    #[test]
    fn agy_wrapper_and_escaped_display_name() -> Result<()> {
        let goal = "做一个「<img onerror=alert(1)>&{{minutes}}」计时器，5 min";
        let request = json!({"goal":goal,"kind":"logic","attempt":1});
        let input = json!({"event":"user","message":{"content":request.to_string()}});
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        execute(dir, decode("agy", &input.to_string())?)?;
        execute(dir, task(Kind::Design, 1))?;
        assert!(assemble(dir, goal)?.1);
        let result = read(dir, "dist.html")?;
        assert!(!result.contains("<img onerror="));
        assert!(result.contains("&lt;img onerror=alert(1)&gt;&amp;{{minutes}}"));
        assert_eq!(requested(goal).minutes, 5);
        Ok(())
    }

    #[test]
    fn invalid_or_modified_inputs_do_not_produce_download() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        execute(dir, task(Kind::Logic, 2))?;
        create(dir, "index.html", "<script>window.bad=true</script>")?;
        assert!(!assemble(dir, GOAL)?.1);
        assert!(!dir.join("dist.html").exists());
        assert!(execute(dir, task(Kind::Design, 1)).is_err());
        assert!(decode("unknown", "{}").is_err());
        assert_eq!(requested("番茄钟，0 分钟").minutes, 25);
        assert_eq!(requested("设置 180 分钟").minutes, 180);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn refuse_links_for_input_and_output() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        create(dir, "outside", "original")?;
        std::os::unix::fs::symlink("outside", dir.join("index.html"))?;
        assert!(read(dir, "index.html").is_err());
        assert!(execute(dir, task(Kind::Design, 1)).is_err());
        assert_eq!(read(dir, "outside")?, "original");
        Ok(())
    }
}

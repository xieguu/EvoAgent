//! One JSON line format for CLI streams, online tools and task history.
use super::App;
use crate::model::now;
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::PathBuf,
};

const TAIL_BYTES: u64 = 48_000;

pub(crate) struct JobLog(File);

impl JobLog {
    pub fn record(&mut self, stream: &str, text: &str) -> Result<()> {
        writeln!(
            self.0,
            "{}",
            json!({"time":now(), "stream":stream, "text":text})
        )?;
        Ok(())
    }
}

impl App {
    fn log_path(&self, id: u64) -> PathBuf {
        self.data.join("logs").join(format!("{id}.jsonl"))
    }

    pub fn job_log(&self, id: u64) -> Result<JobLog> {
        Ok(JobLog(
            OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.log_path(id))?,
        ))
    }

    pub fn log_tool(&self, id: u64, stream: &str, text: &str) {
        if let Err(err) = self
            .job_log(id)
            .and_then(|mut log| log.record(stream, text))
        {
            eprintln!("任务 #{id} 的工具日志写入失败：{err:#}");
        }
    }

    pub fn read_events(&self, id: u64) -> Result<Vec<Value>> {
        let mut file = match File::open(self.log_path(id)) {
            Ok(file) => file,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(err) => return Err(err).context("打开日志失败"),
        };
        let size = file.metadata().context("读取文件状态失败")?.len();
        file.seek(SeekFrom::Start(size.saturating_sub(TAIL_BYTES)))
            .context("日志定位失败")?;
        let mut bytes = Vec::new();
        file.take(TAIL_BYTES)
            .read_to_end(&mut bytes)
            .context("读取日志失败")?;
        // At either end of the window there can be a partial JSON line.
        Ok(bytes
            .split(|byte| *byte == b'\n')
            .filter_map(|line| serde_json::from_slice(line).ok())
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_tail_joins_tool_and_cli_events_and_ignores_partial_lines() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let app = App::open_sandbox(temp.path().to_owned())?;
        assert!(app.read_events(1)?.is_empty());
        let mut log = app.job_log(1)?;
        log.record("stdout", &"大".repeat(20_000))?;
        log.record("stderr", "结束")?;
        app.log_tool(1, "tool", "检索");
        write!(log.0, "{{")?;
        let tail = app.read_events(1)?;
        assert_eq!(tail.len(), 2);
        assert_eq!(tail[0]["text"], "结束");
        assert_eq!(tail[1]["stream"], "tool");
        assert_eq!(tail[1]["text"], "检索");
        Ok(())
    }
}

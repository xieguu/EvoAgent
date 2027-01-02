//! Resolve launch options and start the local listeners.
use crate::{
    http::{self, WebHost},
    projects::Catalog,
};
use anyhow::{Context, Result};
use std::{env, path::PathBuf, sync::Arc};

pub(crate) async fn serve(launch: bool) -> Result<()> {
    let config = env::var_os("EVO_CONFIG")
        .map(PathBuf::from)
        .unwrap_or_else(|| "config.json".into());
    let root = env::var_os("EVO_START_ROOT")
        .filter(|_| launch)
        .map(std::path::absolute)
        .transpose()?;
    let data = env::var_os("EVO_DATA_DIR")
        .map(PathBuf::from)
        .or_else(|| env::var_os("LOCALAPPDATA").map(|s| PathBuf::from(s).join("EvoAgent")))
        .unwrap_or_else(|| "evo-data".into());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:47831")
        .await
        .context("端口 47831 已被占用。如果 EvoAgent 已经启动，请打开 http://127.0.0.1:47831/")?;
    let room_listener = if launch {
        Some(
            tokio::net::TcpListener::bind("127.0.0.1:47832")
                .await
                .context("端口 47832 已被占用，请先关闭其他 EvoAgent 启动窗口")?,
        )
    } else {
        None
    };
    let external = env::var_os("EVO_CONFIG").is_some() && env::var_os("EVO_DATA_DIR").is_some();
    let host = Arc::new(WebHost::new(Catalog::new(config, data, external)?));
    host.initialize(root, launch).await?;
    let router = http::routes(host);
    println!("EvoAgent  http://127.0.0.1:47831");
    #[cfg(windows)]
    if launch && env::var_os("EVO_START_BROWSER").is_some_and(|flag| !flag.is_empty()) {
        open_browser();
    }
    if let Some(secondary) = room_listener {
        println!("EvoAgent  http://127.0.0.1:47832/");
        tokio::try_join!(
            async { axum::serve(listener, router.clone()).await },
            async { axum::serve(secondary, router.clone()).await }
        )?;
    } else {
        axum::serve(listener, router).await?;
    }
    Ok(())
}
#[cfg(windows)]
pub fn open_browser() {
    const URL: &str = "http://127.0.0.1:47832/";
    let explorer = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("explorer.exe");
    if let Err(e) = std::process::Command::new(explorer).arg(URL).spawn() {
        eprintln!("无法自动打开浏览器（{e}），请手动访问 {URL}");
    }
}

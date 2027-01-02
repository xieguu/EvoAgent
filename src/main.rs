mod api_tools;
mod codex_config;
mod curl;
mod defaults;
mod engine;
mod git;
mod http;
mod images;
mod integration;
mod members;
mod model;
mod moltbook;
mod online;
mod process;
mod projects;
mod prompts;
mod room;
mod schedule;
mod simulator;
mod startup;
mod studio;
mod system;
mod verification;
mod wire;
mod workflow;

use std::env;

fn main() {
    let argument = env::args_os().nth(1);
    if matches!(
        argument.as_deref().and_then(std::ffi::OsStr::to_str),
        Some("--version" | "-V")
    ) {
        println!("EvoAgent {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if argument.as_deref() == Some(std::ffi::OsStr::new("--agent-host")) {
        std::process::exit(match process::host() {
            Ok(n) => n,
            Err(e) => {
                eprintln!("{e:#}");
                1
            }
        });
    }
    if argument.as_deref() == Some(std::ffi::OsStr::new("--simulate-cli")) {
        if let Err(e) = simulator::cli() {
            eprintln!("{e:#}");
            std::process::exit(1);
        }
        return;
    }
    let launch = argument.as_deref() == Some(std::ffi::OsStr::new("--launch"));
    let result = tokio::runtime::Runtime::new()
        .map_err(anyhow::Error::from)
        .and_then(|runtime| runtime.block_on(startup::serve(launch)));
    if let Err(e) = result {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}

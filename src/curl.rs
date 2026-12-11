use crate::{engine::usage, model::*};
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use crate::wire::{self,Wire};
use std::process::Stdio;
use tokio::io::{AsyncReadExt,AsyncWriteExt};

pub async fn chat(app:&App, profile:&Profile, messages:&Value) -> Result<(String, Usage)> {
    let cfg=app.config();
    crate::process::ready(&cfg,Actor::Api,profile)?;
    let (binary,_)=crate::process::resolve(&cfg,Actor::Api,&Profile::default())?;
    let key=if let Some(id)=profile.credential {
        Some(app.credential(id)?)
    } else { app.defaults.key(&cfg,&profile.endpoint) };
    let protocol=profile.protocol.or(wire::split(&profile.endpoint)?.1).unwrap_or(Wire::Chat);
    let url=wire::endpoint(&profile.endpoint,protocol)?;
    let payload=protocol.payload(&profile.model,messages)?.to_string();
    // Use curl's stdin config channel so the bearer token and task text stay off the process command line.
    fn quoted(value:&str)->String {format!("\"{}\"",value.replace('\\',"\\\\").replace('"',"\\\""))}
    let mut input=format!("url = {}\nheader = \"Content-Type: application/json\"\ndata-binary = {}\n",quoted(&url),quoted(&payload));
    if protocol==Wire::Anthropic {input.push_str("header = \"anthropic-version: 2023-06-01\"\n");}
    if let Some(k)=key.as_deref().filter(|k|!k.is_empty()) {
        ensure!(!k.chars().any(char::is_control),"API 密钥含无效字符");
        input.push_str(&format!("header = {}\n",quoted(&if protocol==Wire::Anthropic {format!("x-api-key: {k}")}else{format!("Authorization: Bearer {k}")})));
    }
    let mut cmd=tokio::process::Command::new(binary);
    cmd.args(["--disable","--silent","--show-error","--proto","=https,http","--max-time",&cfg.task_timeout_secs.to_string(),
        "--write-out","\n%{http_code}","--config","-"]).kill_on_drop(true).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child=cmd.spawn().context("无法启动 curl")?;
    let mut stdin=child.stdin.take().unwrap();
    let mut stdout=child.stdout.take().unwrap().take(2_000_001);
    let mut stderr=child.stderr.take().unwrap().take(16_385);
    let mut body=Vec::new(); let mut err=Vec::new();
    tokio::try_join!(async {stdin.write_all(input.as_bytes()).await?;drop(stdin);Ok(())},
        async {
            stdout.read_to_end(&mut body).await?;
            if body.len()>2_000_000 { return Err(std::io::Error::other("API 响应过大")); }
            Ok(())
        },async {
            stderr.read_to_end(&mut err).await?;
            if err.len()>16_384 { return Err(std::io::Error::other("curl 诊断信息过大")); }
            Ok(())
        })?;
    let status=child.wait().await?;
    let clean=|s:&str| match key.as_deref().filter(|k|!k.is_empty()) {Some(k)=>clip(&s.replace(k,"[已隐藏]"),600),None=>clip(s,600)};
    ensure!(status.success(),"curl 退出 {:?}：{}",status.code(),clean(&String::from_utf8_lossy(&err)));
    let body=std::str::from_utf8(&body)?;
    let (raw,code)=body.rsplit_once('\n').context("curl 没有返回 HTTP 状态")?;
    let data:Value=serde_json::from_str(raw).with_context(||format!("HTTP {code}，接口未返回 JSON，请核对地址"))?;
    ensure!(code.starts_with('2'),"HTTP {code}：{}",clean(data["error"]["message"].as_str().unwrap_or("请检查接口和鉴权")));
    let text=protocol.text(&data)?;
    let mut stats=usage(&data);stats.model.get_or_insert_with(||profile.model.clone());
    if protocol==Wire::Anthropic {if let Some(n)=stats.input{
        stats.input=Some(n.saturating_add(stats.cached.unwrap_or(0)).saturating_add(data["usage"]["cache_creation_input_tokens"].as_u64().unwrap_or(0)));
    }}
    let reply=match key.as_deref().filter(|k|!k.is_empty()) {Some(k)=>text.replace(k,"[已隐藏]"),None=>text};
    Ok((clip(&reply,24000),stats))
}

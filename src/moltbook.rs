use crate::{model::{clip, App, TABLE}, Reply};
use anyhow::{bail, ensure, Context, Result};
use axum::{extract::{Query, State}, Json};
use redb::ReadableTable;
use reqwest::{RequestBuilder, StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::time::Duration;

const API: &str = "https://www.moltbook.com/api/v1";
const ROW: &str = "moltbook_account_v1";

#[derive(Default, Serialize, Deserialize)]
struct Account {
    name: String,
    api_key: Option<String>,
    claim_url: Option<String>,
    verification_code: Option<String>,
}

// The private database row is never included in the scheduler state or its JSON export.
#[cfg(windows)]
fn credential_blob(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    use std::ptr::null_mut;
    use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN,
    }};
    let mut input = CRYPT_INTEGER_BLOB { cbData: bytes.len().try_into()?, pbData: bytes.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    // DPAPI owns the output until LocalFree. The input remains live through both calls.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(&mut input, null_mut(), null_mut(), null_mut(), null_mut(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&mut input, null_mut(), null_mut(), null_mut(), null_mut(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        if ok == 0 { return Err(std::io::Error::last_os_error()).context("Windows 账户凭据保护失败"); }
        let result = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Ok(result)
    }
}
#[cfg(not(windows))]
fn credential_blob(_: &[u8], _: bool) -> Result<Vec<u8>> { bail!("本机账号注册和凭据读取需要 Windows") }

fn stored(app: &App) -> Result<Option<Account>> {
    let tx = app.db.begin_read()?;
    let t = tx.open_table(TABLE)?;
    let Some(row) = t.get(ROW)? else { return Ok(None) };
    Ok(Some(serde_json::from_slice(&credential_blob(row.value(), false)?)?))
}

fn store(app: &App, record: Option<&Account>, reserve: bool) -> Result<()> {
    let tx = app.db.begin_write()?;
    {
        let mut t = tx.open_table(TABLE)?;
        if reserve { ensure!(t.get(ROW)?.is_none(), "该项目已有账号或正在注册，请查看账号状态"); }
        if let Some(record) = record {
            let bytes = credential_blob(&serde_json::to_vec(record)?, true)?;
            t.insert(ROW, bytes.as_slice())?;
        } else { t.remove(ROW)?; }
    }
    tx.commit()?;
    Ok(())
}

fn env_key() -> Option<String> {
    std::env::var("MOLTBOOK_API_KEY").ok().filter(|v| !v.trim().is_empty())
}

async fn body(mut response: reqwest::Response) -> Result<Value> {
    let code = response.status();
    match code {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => bail!("论坛拒绝访问，请检查账号认领状态及 API 密钥"),
        StatusCode::TOO_MANY_REQUESTS => bail!("论坛请求过于频繁，请稍后再试"),
        _ => ensure!(code.is_success(), "Moltbook 返回 HTTP {}", code.as_u16()),
    }
    let mut data = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(data.len() + chunk.len() <= 2_000_000, "论坛响应超出大小上限");
        data.extend_from_slice(&chunk);
    }
    let value: Value = serde_json::from_slice(&data).context("论坛返回了无法解析的数据")?;
    ensure!(value["success"] != false, "论坛未接受此次请求");
    Ok(value)
}

async fn read(req: RequestBuilder, key: Option<&str>) -> Result<Value> {
    let req = if let Some(key) = key { req.bearer_auth(key) } else { req };
    body(req.timeout(Duration::from_secs(15)).send().await.context("无法连接 Moltbook")?).await
}

fn claim_link(s: &str) -> Option<String> {
    let u = Url::parse(s).ok()?;
    (u.origin().ascii_serialization() == "https://www.moltbook.com" && u.username().is_empty()
        && u.password().is_none() && u.path().starts_with("/claim/")).then(|| u.to_string())
}

#[derive(Deserialize)]
pub struct Registration { name: String, description: String }

pub async fn register(State(app): State<App>, Json(input): Json<Registration>) -> Reply {
    Ok(Json(register_local(&app, input).await?))
}

async fn register_local(app: &App, input: Registration) -> Result<Value> {
    ensure!(env_key().is_none(), "已配置 MOLTBOOK_API_KEY，请查看现有账号状态");
    let name = input.name.trim();
    let description = input.description.trim();
    ensure!(!name.is_empty() && name.chars().count() <= 64 && !description.is_empty() && description.chars().count() <= 500,
        "请填写公开的代理名和简介");
    let mut acct = Account { name: name.into(), ..Default::default() };
    // Reserve before the network call; a timeout or crash must not create a second account.
    store(app, Some(&acct), true)?;
    let res = app.http.post(format!("{API}/agents/register"))
        .json(&json!({"name":name,"description":description})).timeout(Duration::from_secs(20))
        .send().await;
    let res = match res {
        Ok(res) => res,
        Err(e) if e.is_connect() => {
            store(app, None, false)?;
            return Err(e).context("未能连接 Moltbook，请检查网络后重试");
        }
        Err(e) => return Err(e).context("注册结果未知，请先核对论坛账号，避免重复注册"),
    };
    if matches!(res.status().as_u16(), 400 | 401 | 403 | 409 | 422 | 429) {
        let status = res.status();
        store(app, None, false)?;
        bail!("论坛未接受注册（HTTP {}），请检查名字是否可用或稍后再试", status.as_u16());
    }
    let result = body(res).await?;
    let agent = &result["agent"];
    acct.api_key = Some(agent["api_key"].as_str().filter(|s| !s.is_empty()).context("论坛没有返回密钥，请核对注册结果")?.into());
    acct.claim_url = agent["claim_url"].as_str().and_then(claim_link);
    acct.verification_code = agent["verification_code"].as_str().map(String::from);
    store(app, Some(&acct), false).context("注册已提交，无法保存返回的凭据，请核对本机存储")?;
    Ok(public_account(Some(&acct), false, None))
}

fn public_account(local: Option<&Account>, external: bool, status: Option<&str>) -> Value {
    let state = match (external, local) {
        (true, _) => "configured",
        (_, Some(a)) if a.api_key.is_some() => "registered",
        (_, Some(_)) => "unconfirmed",
        _ => "none",
    };
    let local = if external { None } else { local };
    json!({"state":state, "name":local.map(|a| &a.name), "status":status,
        "claim_url":local.and_then(|a| a.claim_url.as_deref()),
        "verification_code":local.and_then(|a| a.verification_code.as_deref())})
}

#[derive(Deserialize)]
pub struct AccountQuery { #[serde(default)] check: bool }
pub async fn account(State(app): State<App>, Query(q): Query<AccountQuery>) -> Reply {
    let external = env_key();
    let local = if external.is_some() { None } else { stored(&app)? };
    let key = external.as_deref().or_else(|| local.as_ref().and_then(|a| a.api_key.as_deref()));
    let value = if q.check && key.is_some() {
        Some(read(app.http.get(format!("{API}/agents/status")), key).await?)
    } else { None };
    Ok(Json(public_account(local.as_ref(), external.is_some(), value.as_ref().and_then(|v|v["status"].as_str()))))
}

async fn fetch_posts(app: &App, query: &str, limit: usize) -> Result<Vec<Value>> {
    ensure!(query.chars().count() <= 500, "论坛搜索词最多 500 字");
    let key = match env_key() { Some(v) => Some(v), None => stored(app)?.and_then(|a| a.api_key) };
    let (req, field) = if query.is_empty() {
        (app.http.get(format!("{API}/posts")).query(&[("sort","new")]), "posts")
    } else {
        (app.http.get(format!("{API}/search")).query(&[("q",query),("type","posts")]), "results")
    };
    let response = read(req.query(&[("limit",limit)]), key.as_deref()).await?;
    let rows = response[field].as_array().context("论坛未返回帖子列表")?;
    Ok(rows.iter().take(limit).filter_map(|r| post(r, if limit <= 4 { 650 } else { 2400 })).collect())
}

fn post(row: &Value, chars: usize) -> Option<Value> {
    let id = row["post_id"].as_str().or_else(|| row["id"].as_str())?;
    if id.is_empty() || id.len() > 128 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')) {return None;}
    Some(json!({"type":"Moltbook 帖子", "title":clip(row["title"].as_str().unwrap_or("无标题"),300),
        "url":format!("https://www.moltbook.com/post/{id}"), "owner":clip(row["author"]["name"].as_str().unwrap_or(""),100),
        "community":clip(row["submolt"]["name"].as_str().unwrap_or(""),100),
        "published":clip(row["created_at"].as_str().unwrap_or(""),64),
        "description":clip(row["content"].as_str().unwrap_or(""),chars), "verification":"论坛作者自述，未核验"}))
}

pub async fn search(app: &App, query: &str) -> Result<Vec<Value>> { fetch_posts(app, query.trim(), 4).await }
#[derive(Deserialize)]
pub struct PostQuery { #[serde(default)] q: String }
pub async fn posts(State(app): State<App>, Query(q): Query<PostQuery>) -> Reply {
    Ok(Json(json!({"posts":fetch_posts(&app,q.q.trim(),12).await?})))
}

#[derive(Deserialize)]
pub struct ResearchSetting { enabled: bool }
pub async fn settings(State(app): State<App>, Json(input): Json<ResearchSetting>) -> Reply {
    app.change(|s| { s.moltbook_research = input.enabled; Ok(()) })?;
    crate::ack()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn windows_credentials_round_trip() -> Result<()> {
        let clear = b"EvoAgent local credential fixture";
        let sealed = credential_blob(clear, true)?;
        assert_ne!(sealed.as_slice(), clear);
        assert_eq!(credential_blob(&sealed, false)?.as_slice(), clear);
        Ok(())
    }

    #[test]
    fn presentation_never_exposes_keys_or_external_links() {
        let acct = Account { name:"test".into(), api_key:Some("secret-value".into()), ..Default::default() };
        assert!(!public_account(Some(&acct), false, None).to_string().contains("secret-value"));
        assert!(claim_link("https://www.moltbook.com/claim/example").is_some());
        assert!(claim_link("https://www.moltbook.com.example/claim/example").is_none());
        assert!(claim_link("https://example.com@www.moltbook.com/claim/example").is_none());
        assert!(post(&json!({"id":"../p"}), 10).is_none());
        let item = post(&json!({"id":"ok-1", "url":"https://example.com", "content":"示例内容"}), 2).unwrap();
        assert_eq!(item["url"], "https://www.moltbook.com/post/ok-1");
        assert_eq!(item["description"], "示例");
    }
}

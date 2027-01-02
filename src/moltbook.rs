use crate::{model::clip, projects::{App, TABLE}, http::Reply};
use anyhow::{bail, ensure, Context, Result};
use axum::{extract::{Query, State}, Json};
use reqwest::{RequestBuilder, StatusCode, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{fs, io::Write, path::Path, time::Duration};

const API: &str = "https://www.moltbook.com/api/v1";
const ROW: &str = "moltbook_account_v1";

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    name: String,
    api_key: Option<String>,
    claim_url: Option<String>,
    verification_code: Option<String>,
}

impl Account {
    fn key(&self) -> Option<&str> {
        self.api_key.as_deref().map(str::trim).filter(|s| !s.is_empty())
    }
}

// Only used to import the previous version's private redb row.
#[cfg(windows)]
fn decode_legacy(bytes: &[u8]) -> Result<Account> {
    use std::ptr::null_mut;
    use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::{
        CryptUnprotectData, CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN,
    }};
    let input = CRYPT_INTEGER_BLOB { cbData: bytes.len().try_into()?, pbData: bytes.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    unsafe {
        if CryptUnprotectData(&input, null_mut(), null_mut(), null_mut(), null_mut(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) == 0 {
            return Err(std::io::Error::last_os_error()).context("请使用原 Windows 用户迁移旧账号，或在配置中填写已有密钥");
        }
        let account = serde_json::from_slice(std::slice::from_raw_parts(out.pbData, out.cbData as usize));
        LocalFree(out.pbData.cast());
        Ok(account?)
    }
}
#[cfg(not(windows))]
fn decode_legacy(_: &[u8]) -> Result<Account> { bail!("请使用原 Windows 用户迁移旧账号，或在配置中填写已有密钥") }

fn document(path: &Path) -> Result<Value> {
    let text = fs::read_to_string(path).context("读取当前项目配置失败")?;
    let doc: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).context("无法解析当前项目配置")?;
    ensure!(doc.is_object(), "项目配置须为 JSON 对象");
    Ok(doc)
}

fn configured(doc: &Value) -> Result<Option<Account>> {
    let local: Option<Account> = serde_json::from_value(doc["moltbook"].clone())
        .map_err(|_| anyhow::anyhow!("请检查配置文件中的 moltbook 账号字段"))?;
    Ok(local.filter(|a| !a.name.is_empty() || a.key().is_some() || a.claim_url.is_some() || a.verification_code.is_some()))
}

fn write_account(path: &Path, mut doc: Value, account: Option<&Account>) -> Result<()> {
    doc["moltbook"] = serde_json::to_value(account)?;
    let dir = path.parent().context("配置文件目录不存在")?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer_pretty(&mut tmp, &doc)?;
    writeln!(tmp)?;
    tmp.as_file().sync_all()?;
    tmp.persist(path).context("无法替换项目配置文件")?;
    Ok(())
}

fn import_account(app: &App, doc: Value) -> Result<Option<Account>> {
    let local = configured(&doc)?;
    let tx = app.db.begin_read()?;
    let t = tx.open_table(TABLE)?;
    let Some(row) = t.get(ROW)? else { return Ok(local) };
    let legacy = match decode_legacy(row.value()) {
        Ok(account) => account,
        Err(_) if local.is_some() => return Ok(local),
        Err(e) => return Err(e),
    };
    match &local {
        Some(current) if current != &legacy => return Ok(local),
        None => write_account(&app.config_path, doc, Some(&legacy))?,
        _ => {}
    }
    // After a crash between the file replacement and this commit, the next import is idempotent.
    let tx = app.db.begin_write()?;
    { tx.open_table(TABLE)?.remove(ROW)?; }
    tx.commit()?;
    Ok(Some(legacy))
}

pub fn migrate_legacy(app: &App) -> Result<()> {
    let _guard = app.config_lock.lock().unwrap();
    import_account(app, document(&app.config_path)?)?;
    Ok(())
}

fn stored(app: &App) -> Result<Option<Account>> {
    let _guard = app.config_lock.lock().unwrap();
    let doc = document(&app.config_path)?;
    if let Some(local) = configured(&doc)? { return Ok(Some(local)); }
    import_account(app, doc)
}

fn update_account(app: &App, expected: Option<&Account>, next: Option<&Account>) -> Result<()> {
    let _guard = app.config_lock.lock().unwrap();
    let doc = document(&app.config_path)?;
    let current = configured(&doc)?;
    ensure!(current.as_ref() == expected, "账号配置已更改或正在注册，请查看账号状态");
    if expected.is_none() {
        ensure!(import_account(app, doc.clone())?.is_none(), "该项目已有 Moltbook 账号");
    }
    write_account(&app.config_path, doc, next)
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
    if env_key().is_some() { return Err(anyhow::anyhow!("已配置 MOLTBOOK_API_KEY，请查看现有账号状态").into()); }
    Ok(Json(register_at(&app, input, &format!("{API}/agents/register")).await?))
}


async fn register_at(app: &App, input: Registration, url: &str) -> Result<Value> {
    let name = input.name.trim();
    let description = input.description.trim();
    ensure!(!name.is_empty() && name.chars().count() <= 64 && !description.is_empty() && description.chars().count() <= 500,
        "请填写公开的代理名和简介");
    let pending = Account { name: name.into(), ..Default::default() };
    // Reserve before the network call; a timeout or crash must not create a second account.
    update_account(app, None, Some(&pending))?;
    let mut acct = pending.clone();
    let res = app.http.post(url)
        .json(&json!({"name":name,"description":description})).timeout(Duration::from_secs(20))
        .send().await;
    let res = match res {
        Ok(res) => res,
        Err(e) if e.is_connect() => {
            update_account(app, Some(&pending), None)?;
            return Err(e).context("未能连接 Moltbook，请检查网络后重试");
        }
        Err(e) => return Err(e).context("注册结果未知，请先核对论坛账号，避免重复注册"),
    };
    if matches!(res.status().as_u16(), 400 | 401 | 403 | 409 | 422 | 429) {
        let status = res.status();
        update_account(app, Some(&pending), None)?;
        bail!("论坛未接受注册（HTTP {}），请检查名字是否可用或稍后再试", status.as_u16());
    }
    let result = body(res).await?;
    let agent = &result["agent"];
    acct.api_key = Some(agent["api_key"].as_str().filter(|s| !s.is_empty()).context("论坛没有返回密钥，请核对注册结果")?.into());
    acct.claim_url = agent["claim_url"].as_str().and_then(claim_link);
    acct.verification_code = agent["verification_code"].as_str().map(String::from);
    update_account(app, Some(&pending), Some(&acct)).context("注册已提交，无法保存返回的凭据，请核对本机存储")?;
    Ok(public_account(Some(&acct), false, None))
}

fn public_account(local: Option<&Account>, external: bool, status: Option<&str>) -> Value {
    let state = match (external, local) {
        (true, _) => "configured",
        (_, Some(a)) if a.key().is_some() && a.name.is_empty() => "configured",
        (_, Some(a)) if a.key().is_some() => "registered",
        (_, Some(_)) => "unconfirmed",
        _ => "none",
    };
    let local = if external { None } else { local };
    json!({"state":state, "name":local.map(|a| &a.name), "status":status,
        "claim_url":local.and_then(|a| a.claim_url.as_deref()).and_then(claim_link),
        "verification_code":local.and_then(|a| a.verification_code.as_deref())})
}

#[derive(Deserialize)]
pub struct AccountQuery { #[serde(default)] check: bool }
pub async fn account(State(app): State<App>, Query(q): Query<AccountQuery>) -> Reply {
    let local = stored(&app)?;
    let file_key = local.as_ref().and_then(Account::key);
    let external = if file_key.is_none() { env_key() } else { None };
    let key = file_key.or(external.as_deref());
    let value = if q.check && key.is_some() {
        Some(read(app.http.get(format!("{API}/agents/status")), key).await?)
    } else { None };
    Ok(Json(public_account(local.as_ref(), external.is_some(), value.as_ref().and_then(|v|v["status"].as_str()))))
}

async fn fetch_posts(app: &App, query: &str, limit: usize) -> Result<Vec<Value>> {
    ensure!(query.chars().count() <= 500, "论坛搜索词最多 500 字");
    let local = stored(app)?;
    let key = local.as_ref().and_then(Account::key).map(String::from).or_else(env_key);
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
    crate::http::ack()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Result<(tempfile::TempDir, App)> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().join("project");
        fs::create_dir(&root)?;
        let file = dir.path().join("custom.json");
        let mut doc: Value = serde_json::from_str(include_str!("../config.example.json"))?;
        doc["project_root"] = json!(root);
        doc["unrelated_setting"] = json!({"keep":true});
        fs::write(&file, format!("\u{feff}{}", serde_json::to_string(&doc)?))?;
        let app = App::open(serde_json::from_value(doc)?, dir.path().join("data"), file)?;
        Ok((dir, app))
    }

    #[tokio::test]
    async fn registration_writes_plain_config_once_and_survives_restart() -> Result<()> {
        use axum::{routing::post, Router};
        use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
        let (dir, app) = fixture()?;
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        let router = Router::new().route("/", post(move || async move {
            seen.fetch_add(1, Ordering::SeqCst);
            Json(json!({"agent":{"api_key":"test-key","claim_url":"https://www.moltbook.com/claim/test","verification_code":"abc"}}))
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}/", listener.local_addr()?);
        let server = tokio::spawn(async move { axum::serve(listener, router).await });
        let input = || Registration { name:"fixture".into(), description:"local test".into() };
        let (first, second) = tokio::join!(register_at(&app,input(),&url), register_at(&app,input(),&url));
        server.abort();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_ne!(first.is_ok(), second.is_ok());
        let public = first.or(second)?;
        assert_eq!(public["state"], "registered");
        assert!(!public.to_string().contains("test-key"));
        let doc = document(&app.config_path)?;
        assert_eq!(doc["moltbook"]["api_key"], "test-key");
        assert_eq!(doc["moltbook"]["verification_code"], "abc");
        assert_eq!(doc["unrelated_setting"]["keep"], true);
        let data = app.data.clone();
        drop(app);
        let restored = App::open(serde_json::from_value(doc)?, data, dir.path().join("custom.json"))?;
        assert_eq!(stored(&restored)?.unwrap().claim_url.as_deref(), Some("https://www.moltbook.com/claim/test"));
        assert!(restored.db.begin_read()?.open_table(TABLE)?.get(ROW)?.is_none());
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn legacy_account_is_imported_before_removing_database_row() -> Result<()> {
        use std::ptr::{null, null_mut};
        use windows_sys::Win32::{Foundation::LocalFree, Security::Cryptography::{
            CryptProtectData, CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN,
        }};
        let (_dir, app) = fixture()?;
        let mut data = serde_json::to_vec(&json!({"name":"legacy","api_key":"old-key","verification_code":"old-code"}))?;
        let input = CRYPT_INTEGER_BLOB { cbData:data.len().try_into()?, pbData:data.as_mut_ptr() };
        let mut out = CRYPT_INTEGER_BLOB { cbData:0,pbData:null_mut() };
        let bytes = unsafe {
            ensure!(CryptProtectData(&input, null(), null(), null_mut(), null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) != 0, "fixture DPAPI");
            let sealed = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            LocalFree(out.pbData.cast());
            sealed
        };
        let tx = app.db.begin_write()?;
        { tx.open_table(TABLE)?.insert(ROW, bytes.as_slice())?; }
        tx.commit()?;
        migrate_legacy(&app)?;
        migrate_legacy(&app)?;
        assert_eq!(document(&app.config_path)?["moltbook"]["api_key"], "old-key");
        assert!(app.db.begin_read()?.open_table(TABLE)?.get(ROW)?.is_none());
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

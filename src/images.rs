//! Interactive, explicitly authorized image requests. The task scheduler and
//! language-model credentials play no part in image generation.
use crate::{projects::App, http::{Fault, Reply}};
use anyhow::{anyhow, bail, ensure, Context, Result};
use axum::{
    extract::{Path as Route, State},
    http::header,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::sync::Semaphore;

const ENDPOINT: &str = "https://dsh.xiemaike.cc.cd/gpt2api/v1";
const MODEL: &str = "gpt-image-2.6";
const MAX_IMAGE: usize = 32 * 1024 * 1024;
const MAX_JSON: usize = 48 * 1024 * 1024;
static SLOT: Semaphore = Semaphore::const_new(1);

pub fn routes() -> Router<App> {
    Router::new()
        .route("/api/images", get(list).post(create))
        .route("/api/images/{id}", get(image))
}

// Never serialize the input or include upstream bodies, URLs or credentials
// in errors. A signed download URL may itself contain sensitive information.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    mode: String,
    request_id: String,
    prompt: String,
    #[serde(default)]
    key: String,
    #[serde(default)]
    endpoint: String,
    #[serde(default)]
    model: String,
    #[serde(default)]
    confirm: bool,
}

#[derive(Deserialize, Serialize)]
struct Record {
    id: String,
    mode: String,
    model: String,
    prompt: String,
    created_ms: u64,
    ext: String,
    bytes: usize,
}

fn env_key() -> Option<String> {
    std::env::var("EVO_IMAGE_API_KEY")
        .ok()
        .filter(|s| !s.trim().is_empty())
}

fn valid_id(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

fn checked(path: &Path, dir: bool, max: u64) -> Result<()> {
    let m = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        ensure!(m.file_attributes() & 0x400 == 0, "图片路径不能包含重解析点");
    }
    ensure!(
        if dir {
            m.is_dir()
        } else {
            m.is_file() && m.len() <= max
        },
        "图片保存路径或文件异常"
    );
    Ok(())
}

fn folder(app: &App) -> Result<PathBuf> {
    let dir = app.data.join("images");
    if !dir.try_exists()? {
        fs::create_dir_all(&dir)?;
    }
    checked(&dir, true, 0)?;
    Ok(dir)
}

fn record(root: &Path, id: &str) -> Result<Record> {
    ensure!(valid_id(id), "无效图片编号");
    let dir = root.join(id);
    checked(&dir, true, 0)?;
    let file = dir.join("info.json");
    checked(&file, false, 65536)?;
    let r: Record = serde_json::from_slice(&fs::read(file)?)?;
    ensure!(
        r.id == id && mime(&r.ext).is_some() && r.bytes <= MAX_IMAGE,
        "图片索引不正确"
    );
    Ok(r)
}

fn original(dir: &Path, r: &Record) -> PathBuf {
    dir.join(format!("original.{}", r.ext))
}

fn persist(dir: &Path, r: &Record, data: &[u8]) -> Result<()> {
    let mut f = fs::File::create_new(original(dir, r))?;
    f.write_all(data)?;
    f.sync_all()?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    serde_json::to_writer(&mut tmp, r)?;
    tmp.as_file().sync_all()?;
    tmp.persist_noclobber(dir.join("info.json"))?;
    Ok(())
}

async fn list(State(app): State<App>) -> Reply {
    let rows = tokio::task::spawn_blocking(move || -> Result<Vec<Record>> {
        let root = folder(&app)?;
        let mut rows: Vec<_> = fs::read_dir(&root)?
            .flatten()
            .filter_map(|d| record(&root, d.file_name().to_str()?).ok())
            .collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.created_ms));
        rows.truncate(60);
        Ok(rows)
    })
    .await
    .context("图片历史读取中断")??;
    Ok(Json(
        json!({"items":rows,"endpoint":ENDPOINT,"model":MODEL,"has_env":env_key().is_some()}),
    ))
}

fn mime(ext: &str) -> Option<&'static str> {
    match ext {
        "png" => Some("image/png"),
        "jpg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        "svg" => Some("image/svg+xml"),
        _ => None,
    }
}

async fn image(State(app): State<App>, Route(id): Route<String>) -> Result<Response, Fault> {
    let (r, data) = tokio::task::spawn_blocking(move || -> Result<(Record, Vec<u8>)> {
        let root = folder(&app)?;
        let r = record(&root, &id)?;
        let path = original(&root.join(&id), &r);
        checked(&path, false, MAX_IMAGE as u64)?;
        let data = fs::read(path)?;
        ensure!(data.len() == r.bytes, "图片文件大小已变化");
        if r.mode == "demo" {
            ensure!(
                r.ext == "svg" && data == poster(&r.prompt),
                "模拟图已被修改"
            );
        } else {
            ensure!(r.mode == "api" && r.ext == raster(&data)?, "图片格式异常");
        }
        Ok((r, data))
    })
    .await
    .context("读取图片中断")?
    .map_err(|_| anyhow!("图片不存在、损坏或已被修改"))?;
    let mime = mime(&r.ext).context("图片格式错误")?;
    Ok((
        [
            (header::CONTENT_TYPE, mime),
            (
                header::CONTENT_DISPOSITION,
                &format!("attachment; filename=\"EvoAgent-{}.{}\"", r.id, r.ext),
            ),
        ],
        data,
    )
        .into_response())
}

fn api_config(input: &Input) -> Result<(Url, String)> {
    ensure!(input.confirm, "请确认本次生成将调用真实服务，可能产生费用");
    let mut base = input.endpoint.trim().trim_end_matches('/');
    if base.is_empty() {
        base = ENDPOINT;
    }
    base = base.strip_suffix("/images/generations").unwrap_or(base);
    crate::model::validate_endpoint(base)
        .map_err(|_| anyhow!("地址须为 HTTPS 或本机 HTTP，不包含凭据、参数或锚点"))?;
    let url =
        Url::parse(&format!("{base}/images/generations")).context("请检查图片 API 基础地址")?;
    let key = if input.key.trim().is_empty() && base == ENDPOINT {
        env_key().unwrap_or_default()
    } else {
        input.key.clone()
    };
    let key = key.trim();
    ensure!(
        !key.is_empty() && key.len() <= 4096 && key.bytes().all(|b| b.is_ascii_graphic()),
        "请填写有效的图片 API 密钥"
    );
    ensure!(
        !input.prompt.contains(key) && !input.model.contains(key),
        "提示词或模型名中不能包含密钥"
    );
    Ok((url, key.into()))
}

async fn create(State(app): State<App>, Json(mut input): Json<Input>) -> Reply {
    let _permit = SLOT
        .try_acquire()
        .context("图片服务正在生成，请稍候再提交")?;
    input.prompt = input.prompt.trim().to_owned();
    input.model = input.model.trim().to_owned();
    if input.model.is_empty() {
        input.model = MODEL.into();
    }
    let config = (|| -> Result<_> {
        ensure!(valid_id(&input.request_id), "图片请求需要独立的 UUID");
        ensure!(
            (1..=4000).contains(&input.prompt.chars().count()),
            "提示词长度须为 1 至 4000 字"
        );
        ensure!(
            input.model.len() <= 160 && !input.model.chars().any(char::is_control),
            "请检查图片模型名称"
        );
        match input.mode.as_str() {
            "api" => Ok(Some(api_config(&input)?)),
            "demo" => {
                ensure!(input.key.is_empty(), "模拟模式不接受密钥");
                Ok(None)
            }
            _ => bail!("未知图片模式"),
        }
    })()?;
    // Reserve the request ID before any billable action. A lost response must
    // never resend a paid request, even after a restart.
    let dir = folder(&app)?.join(&input.request_id);
    fs::create_dir(&dir).context("该请求已受理或目录不可写，已阻止重复提交")?;
    let (bytes, ext) = if let Some((url, key)) = config {
        let data = tokio::time::timeout(
            Duration::from_secs(240),
            generate(&app.http, url, &key, &input.model, &input.prompt),
        )
        .await
        .context("图片生成超过 240 秒，可能已计费，请先检查服务记录")??;
        let kind = raster(&data)?;
        (data, kind)
    } else {
        input.model = "本机模拟".into();
        (poster(&input.prompt), "svg")
    };
    let r = Record {
        id: input.request_id,
        mode: input.mode,
        model: input.model,
        prompt: input.prompt,
        created_ms: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64,
        ext: ext.into(),
        bytes: bytes.len(),
    };
    let r = tokio::task::spawn_blocking(move || {
        persist(&dir, &r, &bytes).context("已生成，但本机保存失败，请检查空间和写入权限")?;
        Ok::<_, anyhow::Error>(r)
    })
    .await
    .context("保存图片中断")??;
    Ok(Json(json!(r)))
}

async fn bounded(mut response: reqwest::Response, limit: usize) -> Result<Vec<u8>> {
    let status = response.status();
    if !status.is_success() {
        let note = match status.as_u16() {
            300..=399 => "已拒绝重定向，请填写最终服务地址",
            401 | 403 => "请核对密钥和使用权限",
            429 => "请检查额度或稍后再试",
            _ => "请核对图片服务地址与模型",
        };
        bail!("HTTP {}，{note}", status.as_u16());
    }
    ensure!(
        response.content_length().is_none_or(|n| n <= limit as u64),
        "图片响应过大"
    );
    let mut data = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| anyhow!("读取图片服务响应失败"))?
    {
        ensure!(data.len() + chunk.len() <= limit, "图片响应过大");
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}

async fn generate(
    http: &Client,
    url: Url,
    key: &str,
    model: &str,
    prompt: &str,
) -> Result<Vec<u8>> {
    let response = http
        .post(url.clone())
        .bearer_auth(key)
        .json(&json!({"model":model,"prompt":prompt,"n":1}))
        .send()
        .await
        .map_err(|_| anyhow!("无法连接图片服务，未自动重试"))?;
    let body = bounded(response, MAX_JSON).await?;
    let response: Value =
        serde_json::from_slice(&body).map_err(|_| anyhow!("图片服务未返回 JSON"))?;
    drop(body);
    let entry = &response["data"][0];
    if let Some(b64) = entry["b64_json"].as_str().filter(|s| !s.is_empty()) {
        return decode(b64);
    }
    let link = entry["url"]
        .as_str()
        .context("未收到 data[0].b64_json 或 data[0].url")?;
    let target = url.join(link).map_err(|_| anyhow!("图片下载地址无效"))?;
    ensure!(
        target.origin() == url.origin()
            && target.username().is_empty()
            && target.password().is_none(),
        "已阻止跨来源或含凭据的图片地址，请让服务返回 b64_json 或同源 URL"
    );
    // The shared client is configured with redirect::Policy::none(). Do not
    // copy the generation request's Authorization header to the file URL.
    let response = http
        .get(target)
        .send()
        .await
        .map_err(|_| anyhow!("无法连接同源下载地址"))?;
    bounded(response, MAX_IMAGE).await
}

fn decode(data: &str) -> Result<Vec<u8>> {
    // Standard RFC 4648 Base64, with optional final padding and whitespace.
    let data = match data.split_once(',') {
        Some((header, data))
            if header.starts_with("data:image/") && header.ends_with(";base64") =>
        {
            data
        }
        _ => data,
    };
    let mut result = Vec::with_capacity((data.len() / 4 * 3).min(MAX_IMAGE));
    let (mut bits, mut num, mut padding) = (0u8, 0u16, 0usize);
    for c in data.bytes().filter(|b| !b.is_ascii_whitespace()) {
        if c == b'=' {
            padding += 1;
            continue;
        }
        ensure!(padding == 0, "Base64 填充无效");
        let d = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => bail!("图片 Base64 字符无效"),
        };
        num = (num << 6) | u16::from(d);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            ensure!(result.len() < MAX_IMAGE, "图片超过 32 MiB");
            result.push((num >> bits) as u8);
            num &= (1 << bits) - 1;
        }
    }
    ensure!(
        bits != 6 && num == 0 && (padding == 0 || padding == usize::from(bits / 2)),
        "图片 Base64 数据不完整"
    );
    Ok(result)
}

fn raster(data: &[u8]) -> Result<&'static str> {
    // Accept raster formats only. Never expose HTML/SVG from an API as a local image.
    if data.len() >= 45
        && data.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
        && data.ends_with(b"\0\0\0\0IEND\xae\x42\x60\x82")
    {
        return Ok("png");
    }
    if data.len() > 16 && data.starts_with(b"\xff\xd8\xff") && data.ends_with(b"\xff\xd9") {
        return Ok("jpg");
    }
    if data.len() >= 20
        && data.starts_with(b"RIFF")
        && data.get(8..12) == Some(b"WEBP")
        && matches!(data.get(12..16), Some(b"VP8 " | b"VP8L" | b"VP8X"))
        && u32::from_le_bytes(data[4..8].try_into()?) as usize + 8 == data.len()
    {
        return Ok("webp");
    }
    bail!("结果不是完整的 PNG、JPEG 或 WebP 图片")
}

// The demo is a deterministic vector layout. Only integers derived from the
// prompt are interpolated, never the original text, URLs or executable markup.
fn poster(prompt: &str) -> Vec<u8> {
    let seed = prompt.bytes().fold(2166136261u32, |n, b| {
        (n ^ u32::from(b)).wrapping_mul(16777619)
    });
    let hue = seed % 360;
    let alt = (hue + 68) % 360;
    let x = 570 + seed % 310;
    let y = 205 + (seed >> 9) % 130;
    format!(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 1200 800" width="1200" height="800">
<defs><linearGradient id="sky" x2="0" y2="1"><stop stop-color="#111331"/><stop offset=".64" stop-color="hsl({hue},70%,52%)"/><stop offset="1" stop-color="#fdd8bd"/></linearGradient>
<linearGradient id="sun" x2="0" y2="1"><stop stop-color="#ffffdd"/><stop offset="1" stop-color="hsl({alt},84%,78%)"/></linearGradient>
<pattern id="s" width="186" height="147" patternUnits="userSpaceOnUse"><circle cx="15" cy="5" r="2" fill="white"/><circle cx="88" cy="89" r="1.5" fill="white"/><circle cx="168" cy="39" r="1" fill="white"/></pattern></defs>
<rect width="1200" height="800" fill="url(#sky)"/><rect width="1200" height="420" opacity=".48" fill="url(#s)"/>
<g transform="translate({x} {y})"><circle r="150" fill="url(#sun)"/><circle r="166" stroke="#ffffff70" stroke-width="2" fill="none"/>
<ellipse rx="278" ry="62" transform="rotate(-23)" fill="none" stroke="#fff3e2" stroke-width="4"/></g>
<path fill="hsl({hue},44%,37%)" d="M0 395L142 305 340 482 515 384 690 451 843 365 901 407 1160 287 1200 320V800H0Z"/>
<path fill="#282252" d="M0 377L245 506 312 490 534 567 734 481 866 519 1200 373V800H0Z"/>
<path fill="#121530" d="M0 450L170 501 309 556 458 618 681 645 770 630 900 585 1200 460V800H0Z"/>
<g fill="#fcfcff" font-family="sans-serif"><text x="68" y="88" font-size="25" letter-spacing="7">EVO / STUDIO</text>
<text x="68" y="695" font-size="53" font-weight="bold">离线模拟</text><text x="70" y="747" font-size="23" letter-spacing="4">LOCAL PREVIEW  ·  {seed:08X}</text></g></svg>"##).into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn base64_lengths_and_invalid_padding() {
        for (text, b64) in [
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("中文", "5Lit5paH"),
        ] {
            assert_eq!(decode(b64).unwrap(), text.as_bytes());
            assert_eq!(decode(b64.trim_end_matches('=')).unwrap(), text.as_bytes());
        }
        for v in ["abc=e", "Zg=", "Zg===", "A", "Ab==", "?"] {
            assert!(decode(v).is_err());
        }
        assert_eq!(decode("data:image/png;base64,\n/w==").unwrap(), vec![255]);
        assert!(raster(b"<svg onload='alert(1)'/>").is_err());
    }
    #[test]
    fn demo_template_only_interpolates_numbers() {
        let p = "<script>alert('x')</script>";
        let data = poster(p);
        assert_eq!(poster(p), data);
        assert_ne!(poster("fresh"), data);
        assert!(!String::from_utf8(data).unwrap().contains(p));
    }
}

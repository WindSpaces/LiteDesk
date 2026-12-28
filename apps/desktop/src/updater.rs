use anyhow::{anyhow, Context, Result};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, RootCertStore};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context as TaskContext, Poll};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::TlsConnector;
use url::Url;

const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

enum HttpStream {
    Plain(TcpStream),
    Tls(Box<tokio_rustls::client::TlsStream<TcpStream>>),
}

impl AsyncRead for HttpStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut TaskContext<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            HttpStream::Plain(s) => Pin::new(s).poll_read(cx, buf),
            HttpStream::Tls(s) => Pin::new(s).poll_read(cx, buf),
        }
    }
}

impl HttpStream {
    async fn write_all_flush(&mut self, data: &[u8]) -> std::io::Result<()> {
        match self {
            HttpStream::Plain(s) => {
                s.write_all(data).await?;
                s.flush().await
            }
            HttpStream::Tls(s) => {
                s.write_all(data).await?;
                s.flush().await
            }
        }
    }
}

struct HttpResponseHead {
    status: u16,
    headers: HashMap<String, String>,
    initial_body: Vec<u8>,
    stream: HttpStream,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RemotePcUpdateMeta {
    #[serde(default)]
    available: bool,
    #[serde(default)]
    version_code: i64,
    #[serde(default)]
    version_name: String,
    #[serde(default)]
    file_name: String,
    #[serde(default)]
    size_bytes: u64,
    #[serde(default)]
    sha256: String,
    #[serde(default)]
    changelog: String,
    #[serde(default)]
    published_at: i64,
    #[serde(default)]
    download_path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PcUpdateCheckResult {
    pub current_version: String,
    pub available: bool,
    pub has_update: bool,
    pub version_code: i64,
    pub version_name: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub changelog: String,
    pub published_at: i64,
    pub download_path: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PcUpdateProgressEvent {
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub percent: u8,
}

pub fn current_app_version() -> String {
    APP_VERSION.to_string()
}

pub fn parse_semver(ver: &str) -> Option<(u64, u64, u64)> {
    let trimmed = ver.trim().trim_start_matches(['v', 'V']);
    let main = trimmed.split(['-', '+']).next()?;
    let mut parts = main.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer_version(remote: &str, current: &str) -> bool {
    match (parse_semver(remote), parse_semver(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

fn sanitize_installer_filename(raw: Option<&str>) -> String {
    let candidate = raw.unwrap_or("").trim();
    if !candidate.is_empty()
        && !candidate.contains('/')
        && !candidate.contains('\\')
        && !candidate.contains("..")
    {
        if let Some(name) = Path::new(candidate).file_name().and_then(|s| s.to_str()) {
            if name == candidate && name.to_ascii_lowercase().ends_with(".exe") {
                return name.to_string();
            }
        }
    }
    "LiteDesk-update-setup.exe".to_string()
}

fn updates_dir() -> PathBuf {
    std::env::temp_dir().join("LiteDeskUpdates")
}

fn build_endpoint_url(base_url: &str, path: &str) -> Result<String> {
    let trimmed = base_url.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Err(anyhow!("更新服务器地址不能为空"));
    }
    let normalized = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else {
        format!("http://{}", trimmed)
    };
    let parsed = Url::parse(&normalized).with_context(|| format!("无效的更新服务器地址: {}", trimmed))?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err(anyhow!("更新服务器地址仅支持 http:// 或 https://"));
    }
    let clean_path = if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{}", path)
    };
    Ok(format!("{}{}", normalized, clean_path))
}

async fn open_http_get(
    url_str: &str,
    bearer_token: Option<&str>,
    connect_timeout: Duration,
) -> Result<HttpResponseHead> {
    let mut current_url = url_str.to_string();
    for _ in 0..4 {
        let parsed = Url::parse(&current_url)
            .with_context(|| format!("无效的请求地址: {}", current_url))?;
        let scheme = parsed.scheme();
        let host = parsed
            .host_str()
            .ok_or_else(|| anyhow!("URL 缺少主机名: {}", current_url))?
            .to_string();
        let port = parsed
            .port_or_known_default()
            .ok_or_else(|| anyhow!("无法确定端口: {}", current_url))?;
        let addr = format!("{}:{}", host, port);

        let tcp = tokio::time::timeout(connect_timeout, TcpStream::connect(&addr))
            .await
            .map_err(|_| anyhow!("连接更新服务器 {} 超时", addr))?
            .with_context(|| format!("无法连接更新服务器 {}", addr))?;

        let mut stream = if scheme == "https" {
            let mut roots = RootCertStore::empty();
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            let cfg = ClientConfig::builder()
                .with_root_certificates(roots)
                .with_no_client_auth();
            let connector = TlsConnector::from(Arc::new(cfg));
            let server_name = ServerName::try_from(host.clone())
                .map_err(|_| anyhow!("无效的 TLS 主机名: {}", host))?;
            let tls = tokio::time::timeout(connect_timeout, connector.connect(server_name, tcp))
                .await
                .map_err(|_| anyhow!("HTTPS 握手超时"))?
                .context("HTTPS 握手失败")?;
            HttpStream::Tls(Box::new(tls))
        } else if scheme == "http" {
            HttpStream::Plain(tcp)
        } else {
            return Err(anyhow!("不支持的协议: {}", scheme));
        };

        let path_and_query = match parsed.query() {
            Some(q) => format!("{}?{}", parsed.path(), q),
            None => parsed.path().to_string(),
        };
        let host_header = match parsed.port() {
            Some(p) => format!("{}:{}", host, p),
            None => host.clone(),
        };

        let mut req = format!(
            "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: LiteDesk-PC/{}\r\nAccept: */*\r\nConnection: close\r\n",
            path_and_query, host_header, APP_VERSION
        );
        if let Some(tok) = bearer_token.filter(|s| !s.trim().is_empty()) {
            req.push_str(&format!("Authorization: Bearer {}\r\n", tok.trim()));
        }
        req.push_str("\r\n");

        stream
            .write_all_flush(req.as_bytes())
            .await
            .context("发送更新请求失败")?;

        // Read response headers up to \r\n\r\n (cap at 64 KiB)
        let mut buf = Vec::with_capacity(4096);
        let mut tmp = [0u8; 4096];
        let header_end = loop {
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos;
            }
            if buf.len() > 65536 {
                return Err(anyhow!("服务端响应头过大"));
            }
            let n = tokio::time::timeout(connect_timeout, stream.read(&mut tmp))
                .await
                .map_err(|_| anyhow!("等待更新服务器响应超时"))?
                .context("读取更新服务器响应失败")?;
            if n == 0 {
                return Err(anyhow!("更新服务器提前关闭连接"));
            }
            buf.extend_from_slice(&tmp[..n]);
        };

        let header_str = String::from_utf8_lossy(&buf[..header_end]);
        let mut lines = header_str.split("\r\n");
        let status_line = lines
            .next()
            .ok_or_else(|| anyhow!("无效的 HTTP 响应状态行"))?;
        let status: u16 = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| anyhow!("无法解析 HTTP 状态码: {}", status_line))?;

        let mut headers = HashMap::new();
        for line in lines {
            if let Some((k, v)) = line.split_once(':') {
                headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
            }
        }

        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            if let Some(loc) = headers.get("location") {
                let next_url = parsed
                    .join(loc)
                    .map(|u| u.to_string())
                    .unwrap_or_else(|_| loc.clone());
                current_url = next_url;
                continue;
            }
        }

        let initial_body = buf[header_end + 4..].to_vec();
        return Ok(HttpResponseHead {
            status,
            headers,
            initial_body,
            stream,
        });
    }
    Err(anyhow!("更新请求重定向次数过多"))
}

async fn read_all_body(mut head: HttpResponseHead, max_bytes: usize) -> Result<Vec<u8>> {
    let mut raw = head.initial_body;
    let is_chunked = head
        .headers
        .get("transfer-encoding")
        .map(|v| v.to_ascii_lowercase().contains("chunked"))
        .unwrap_or(false);
    let content_length = head
        .headers
        .get("content-length")
        .and_then(|v| v.parse::<usize>().ok());

    let mut tmp = [0u8; 8192];
    loop {
        if !is_chunked {
            if let Some(cl) = content_length {
                if raw.len() >= cl {
                    raw.truncate(cl);
                    break;
                }
            }
        }
        let n = tokio::time::timeout(Duration::from_secs(15), head.stream.read(&mut tmp))
            .await
            .map_err(|_| anyhow!("读取更新响应超时"))?
            .context("读取更新响应失败")?;
        if n == 0 {
            break;
        }
        if raw.len() + n > max_bytes {
            return Err(anyhow!("更新响应内容超过上限"));
        }
        raw.extend_from_slice(&tmp[..n]);
    }

    if is_chunked {
        decode_chunked(&raw)
    } else {
        Ok(raw)
    }
}

fn decode_chunked(input: &[u8]) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut idx = 0usize;
    while idx < input.len() {
        let crlf = input[idx..]
            .windows(2)
            .position(|w| w == b"\r\n")
            .ok_or_else(|| anyhow!("Chunked 编码格式错误"))?;
        let size_str = std::str::from_utf8(&input[idx..idx + crlf])
            .context("无效的 chunk 长度")?
            .split(';')
            .next()
            .unwrap_or("")
            .trim();
        let chunk_len = usize::from_str_radix(size_str, 16)
            .with_context(|| format!("解析 chunk 长度失败: {}", size_str))?;
        idx += crlf + 2;
        if chunk_len == 0 {
            break;
        }
        if idx + chunk_len > input.len() {
            return Err(anyhow!("Chunked 数据不完整"));
        }
        out.extend_from_slice(&input[idx..idx + chunk_len]);
        idx += chunk_len;
        if idx + 2 <= input.len() && &input[idx..idx + 2] == b"\r\n" {
            idx += 2;
        }
    }
    Ok(out)
}

pub async fn check_pc_update(
    update_base_url: &str,
    server_token: Option<&str>,
) -> Result<PcUpdateCheckResult> {
    let url = build_endpoint_url(update_base_url, "/api/litedesk-pc/latest")?;
    let head = open_http_get(&url, server_token, Duration::from_secs(10)).await?;
    let status = head.status;
    let body = read_all_body(head, 512 * 1024).await?;

    if status == 401 {
        return Err(anyhow!("更新认证失败（HTTP 401）：请检查私有服务器 Token 是否正确"));
    }
    if status < 200 || status >= 300 {
        let detail = String::from_utf8_lossy(&body);
        return Err(anyhow!("检查更新失败（HTTP {}）：{}", status, detail.trim()));
    }

    let meta: RemotePcUpdateMeta =
        serde_json::from_slice(&body).context("解析云端更新信息失败")?;

    let has_update = meta.available && is_newer_version(&meta.version_name, APP_VERSION);
    let download_path = if meta.download_path.trim().is_empty() {
        "/api/litedesk-pc/download".to_string()
    } else {
        meta.download_path
    };

    Ok(PcUpdateCheckResult {
        current_version: APP_VERSION.to_string(),
        available: meta.available,
        has_update,
        version_code: meta.version_code,
        version_name: meta.version_name,
        file_name: meta.file_name,
        size_bytes: meta.size_bytes,
        sha256: meta.sha256.trim().to_ascii_uppercase(),
        changelog: meta.changelog,
        published_at: meta.published_at,
        download_path,
    })
}

pub async fn download_pc_update(
    app: &AppHandle,
    update_base_url: &str,
    server_token: Option<&str>,
    download_path: Option<&str>,
    expected_sha256: Option<&str>,
    file_name: Option<&str>,
) -> Result<String> {
    let rel_path = download_path
        .map(str::trim)
        .filter(|s| !s.is_empty() && s.starts_with('/'))
        .unwrap_or("/api/litedesk-pc/download");
    let url = build_endpoint_url(update_base_url, rel_path)?;
    let mut head = open_http_get(&url, server_token, Duration::from_secs(15)).await?;

    if head.status == 401 {
        return Err(anyhow!("下载认证失败（HTTP 401）：请检查私有服务器 Token"));
    }
    if head.status < 200 || head.status >= 300 {
        return Err(anyhow!("下载安装包失败（HTTP {}）", head.status));
    }

    let total_bytes = head
        .headers
        .get("content-length")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    let header_sha = head
        .headers
        .get("x-file-sha256")
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| s.len() == 64);
    let expected_sha = expected_sha256
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| s.len() == 64)
        .or(header_sha);

    let dir = updates_dir();
    tokio::fs::create_dir_all(&dir)
        .await
        .context("创建更新缓存目录失败")?;

    let safe_name = sanitize_installer_filename(file_name);
    let final_path = dir.join(&safe_name);
    let part_path = dir.join(format!("{}.part", safe_name));
    let _ = tokio::fs::remove_file(&part_path).await;

    let mut file = tokio::fs::File::create(&part_path)
        .await
        .context("创建临时安装包文件失败")?;
    let mut hasher = Sha256::new();
    let mut downloaded: u64 = 0;
    let mut last_emit = Instant::now() - Duration::from_secs(1);

    let emit_progress = |app: &AppHandle, dl: u64, total: u64| {
        let pct = if total > 0 {
            ((dl.saturating_mul(100)) / total).min(100) as u8
        } else {
            0
        };
        let _ = app.emit(
            "pc-update-progress",
            PcUpdateProgressEvent {
                downloaded_bytes: dl,
                total_bytes: total,
                percent: pct,
            },
        );
    };

    let write_result: Result<()> = async {
        if !head.initial_body.is_empty() {
            let chunk = if total_bytes > 0 {
                let remaining = total_bytes.saturating_sub(downloaded) as usize;
                let take = remaining.min(head.initial_body.len());
                &head.initial_body[..take]
            } else {
                &head.initial_body[..]
            };
            if !chunk.is_empty() {
                file.write_all(chunk).await.context("写入安装包数据失败")?;
                hasher.update(chunk);
                downloaded += chunk.len() as u64;
                emit_progress(app, downloaded, total_bytes);
                last_emit = Instant::now();
            }
        }

        let mut buf = vec![0u8; 65536];
        loop {
            if total_bytes > 0 && downloaded >= total_bytes {
                break;
            }
            let n = tokio::time::timeout(Duration::from_secs(30), head.stream.read(&mut buf))
                .await
                .map_err(|_| anyhow!("下载安装包超时，请检查网络连接"))?
                .context("读取安装包数据流失败")?;
            if n == 0 {
                break;
            }
            let take = if total_bytes > 0 {
                (total_bytes - downloaded).min(n as u64) as usize
            } else {
                n
            };
            let slice = &buf[..take];
            file.write_all(slice).await.context("写入安装包数据失败")?;
            hasher.update(slice);
            downloaded += take as u64;

            if last_emit.elapsed() >= Duration::from_millis(90) || (total_bytes > 0 && downloaded >= total_bytes) {
                emit_progress(app, downloaded, total_bytes);
                last_emit = Instant::now();
            }
        }

        file.flush().await.context("刷盘临时文件失败")?;
        drop(file);

        if downloaded == 0 {
            return Err(anyhow!("下载的安装包为空"));
        }
        if total_bytes > 0 && downloaded != total_bytes {
            return Err(anyhow!(
                "安装包下载不完整（已下载 {} / {} 字节）",
                downloaded,
                total_bytes
            ));
        }

        let actual_sha = hex::encode_upper(hasher.finalize());
        if let Some(exp) = &expected_sha {
            if &actual_sha != exp {
                return Err(anyhow!(
                    "安装包 SHA-256 校验失败，已自动丢弃（期望 {}...，实际 {}...）",
                    &exp[..12.min(exp.len())],
                    &actual_sha[..12.min(actual_sha.len())]
                ));
            }
        }

        emit_progress(app, downloaded, if total_bytes > 0 { total_bytes } else { downloaded });
        Ok(())
    }
    .await;

    if let Err(e) = write_result {
        let _ = tokio::fs::remove_file(&part_path).await;
        return Err(e);
    }

    let _ = tokio::fs::remove_file(&final_path).await;
    tokio::fs::rename(&part_path, &final_path)
        .await
        .context("保存安装包文件失败")?;

    Ok(final_path.to_string_lossy().to_string())
}

pub fn launch_pc_installer(app: AppHandle, installer_path: &str) -> Result<()> {
    let dir = updates_dir();
    let canonical_dir = std::fs::canonicalize(&dir)
        .with_context(|| format!("更新目录不存在: {}", dir.display()))?;
    let target = std::fs::canonicalize(installer_path)
        .with_context(|| format!("安装包不存在: {}", installer_path))?;

    if !target.starts_with(&canonical_dir) {
        return Err(anyhow!("拒绝启动非更新缓存目录内的文件"));
    }
    let is_exe = target
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.eq_ignore_ascii_case("exe"))
        .unwrap_or(false);
    if !is_exe || !target.is_file() {
        return Err(anyhow!("无效的安装包文件"));
    }

    std::process::Command::new(&target)
        .spawn()
        .with_context(|| format!("启动安装向导失败: {}", target.display()))?;

    // Release LiteDesk binary lock shortly after launching NSIS setup so in-place upgrade succeeds cleanly.
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(450)).await;
        app.exit(0);
    });

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_works() {
        assert!(is_newer_version("2.7.0", "2.6.0"));
        assert!(is_newer_version("v2.10.0", "2.9.9"));
        assert!(is_newer_version("3.0.0", "2.99.99"));
        assert!(!is_newer_version("2.7.0", "2.7.0"));
        assert!(!is_newer_version("2.6.9", "2.7.0"));
        assert!(!is_newer_version("invalid", "2.7.0"));
    }

    #[test]
    fn filename_sanitization_blocks_traversal() {
        assert_eq!(
            sanitize_installer_filename(Some("LiteDesk-v2.7.0-win-x64-setup.exe")),
            "LiteDesk-v2.7.0-win-x64-setup.exe"
        );
        assert_eq!(
            sanitize_installer_filename(Some("../evil.exe")),
            "LiteDesk-update-setup.exe"
        );
        assert_eq!(
            sanitize_installer_filename(Some("script.bat")),
            "LiteDesk-update-setup.exe"
        );
    }

    #[test]
    fn chunked_decoding_works() {
        let raw = b"5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        assert_eq!(decode_chunked(raw).unwrap(), b"hello world");
    }
}

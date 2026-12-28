use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;
#[cfg(target_os = "windows")]
use std::process::{Command, Stdio};

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x08000000;

pub fn litedesk_data_dir() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local).join("LiteDesk");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home).join(".litedesk");
    }
    std::env::temp_dir().join("LiteDesk")
}

pub fn deep_link_inbox_dir() -> PathBuf {
    litedesk_data_dir().join("deep-link-inbox")
}

pub fn client_pid_file() -> PathBuf {
    litedesk_data_dir().join("client-ui.pid")
}

pub fn extract_deep_link_from_args<I, S>(args: I) -> Option<String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    for raw in args.into_iter().skip(1) {
        let s = raw.as_ref().trim().trim_matches('"');
        let low = s.to_ascii_lowercase();
        if low.starts_with("litedesk://")
            || (low.starts_with("https://") && low.contains("/invite"))
        {
            return Some(s.to_string());
        }
    }
    None
}

pub fn drop_deep_link_to_inbox(dir: &Path, uri: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp = dir.join(format!("{}.tmp", ts));
    let dst = dir.join(format!("{}.uri", ts));
    std::fs::write(&tmp, uri.as_bytes())?;
    std::fs::rename(&tmp, &dst)?;
    Ok(())
}

pub fn drain_deep_link_inbox(dir: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|s| s.to_str()) == Some("uri"))
        .collect();
    files.sort();
    let mut uris = Vec::new();
    for f in files {
        if let Ok(raw) = std::fs::read_to_string(&f) {
            let trimmed = raw.trim().to_string();
            if !trimmed.is_empty() {
                uris.push(trimmed);
            }
        }
        let _ = std::fs::remove_file(&f);
    }
    uris
}

#[cfg(target_os = "windows")]
fn is_client_pid_alive(pid: u32) -> bool {
    if pid == 0 || pid == std::process::id() {
        return false;
    }
    let mut cmd = Command::new("tasklist");
    cmd.args(["/FI", &format!("PID eq {}", pid), "/NH"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW);
    if let Ok(out) = cmd.output() {
        let text = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
        return text.contains(&pid.to_string()) && text.contains("litedesk");
    }
    false
}

#[cfg(not(target_os = "windows"))]
fn is_client_pid_alive(_pid: u32) -> bool {
    false
}

/// If another LiteDesk UI process is already running and this invocation received a `litedesk://`
/// URI (e.g. from Windows Toast notification click or browser/WeChat link click), forward the URI
/// to the existing instance and return `true` so this secondary process can exit immediately.
pub fn try_forward_to_running_instance(uri: &str) -> bool {
    let pid_path = client_pid_file();
    if let Ok(raw) = std::fs::read_to_string(&pid_path) {
        if let Ok(existing_pid) = raw.trim().parse::<u32>() {
            if is_client_pid_alive(existing_pid) {
                if drop_deep_link_to_inbox(&deep_link_inbox_dir(), uri).is_ok() {
                    return true;
                }
            }
        }
    }
    false
}

pub fn write_current_client_pid() {
    let path = client_pid_file();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&path, std::process::id().to_string());
}

pub fn clear_current_client_pid() {
    let path = client_pid_file();
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if raw.trim().parse::<u32>().ok() == Some(std::process::id()) {
            let _ = std::fs::remove_file(&path);
        }
    }
}

/// LINK-01 #3 & NOTIFY-01 #3: Registers per-user `litedesk://` URL protocol handler in HKCU
/// (zero UAC required) pointing to the current `litedesk-client.exe`.
#[cfg(target_os = "windows")]
pub fn register_litedesk_url_protocol() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let exe_str = exe.to_string_lossy().to_string();
    let open_cmd = format!("\"{}\" \"%1\"", exe_str);

    let run_reg = |args: &[&str]| {
        let mut cmd = Command::new("reg");
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW);
        let _ = cmd.status();
    };

    run_reg(&[
        "add",
        r"HKCU\Software\Classes\litedesk",
        "/ve",
        "/d",
        "URL:LiteDesk Remote Control Protocol",
        "/f",
    ]);
    run_reg(&[
        "add",
        r"HKCU\Software\Classes\litedesk",
        "/v",
        "URL Protocol",
        "/d",
        "",
        "/f",
    ]);
    run_reg(&[
        "add",
        r"HKCU\Software\Classes\litedesk\DefaultIcon",
        "/ve",
        "/d",
        &format!("\"{}\",0", exe_str),
        "/f",
    ]);
    run_reg(&[
        "add",
        r"HKCU\Software\Classes\litedesk\shell\open\command",
        "/ve",
        "/d",
        &open_cmd,
        "/f",
    ]);
}

#[cfg(not(target_os = "windows"))]
pub fn register_litedesk_url_protocol() {}

pub fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

pub fn format_auth_source_label(auth_method: &str, invite_label: Option<&str>) -> String {
    match auth_method.to_ascii_lowercase().as_str() {
        "invite" => match invite_label.map(str::trim).filter(|s| !s.is_empty()) {
            Some(lbl) => format!("临时邀请：{}", lbl),
            None => "临时邀请".to_string(),
        },
        "trusted_device" => "可信设备".to_string(),
        _ => "密码连接".to_string(),
    }
}

pub fn build_approval_toast_xml(
    session_id: &str,
    client_name: &str,
    auth_method: &str,
    invite_label: Option<&str>,
) -> String {
    let source = format_auth_source_label(auth_method, invite_label);
    let launch_uri = format!("litedesk://approval?sid={}", xml_escape(session_id));
    let title = xml_escape("🔔 LiteDesk 收到远程连接请求");
    let body = xml_escape(&format!(
        "来自「{}」（{}）· 请打开并确认授权范围（未确认前不传输画面）",
        client_name, source
    ));
    let btn_label = xml_escape("打开并确认");
    format!(
        concat!(
            "<toast launch=\"{launch}\" activationType=\"protocol\" scenario=\"reminder\">",
            "<visual><binding template=\"ToastGeneric\">",
            "<text>{title}</text>",
            "<text>{body}</text>",
            "</binding></visual>",
            "<actions>",
            "<action content=\"{btn}\" arguments=\"{launch}\" activationType=\"protocol\"/>",
            "</actions>",
            "</toast>"
        ),
        launch = launch_uri,
        title = title,
        body = body,
        btn = btn_label
    )
}

/// NOTIFY-01 #1, #2, #3: Fires a native Windows Toast notification asynchronously.
/// Clicking the notification or its "打开并确认" button opens `litedesk://approval?sid=<session_id>`.
/// NEVER includes any direct control-grant button inside the notification!
#[cfg(target_os = "windows")]
pub fn show_approval_toast_async(
    session_id: String,
    client_name: String,
    auth_method: String,
    invite_label: Option<String>,
) {
    std::thread::Builder::new()
        .name("litedesk-toast".to_string())
        .spawn(move || {
            let xml = build_approval_toast_xml(
                &session_id,
                &client_name,
                &auth_method,
                invite_label.as_deref(),
            );
            let b64_xml = base64_encode(xml.as_bytes());
            let ps_script = format!(
                concat!(
                    "[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null; ",
                    "[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null; ",
                    "$xmlStr = [System.Text.Encoding]::UTF8.GetString([System.Convert]::FromBase64String('{b64}')); ",
                    "$doc = New-Object Windows.Data.Xml.Dom.XmlDocument; ",
                    "$doc.LoadXml($xmlStr); ",
                    "$toast = New-Object Windows.UI.Notifications.ToastNotification $doc; ",
                    "$appId = '{{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}}\\WindowsPowerShell\\v1.0\\powershell.exe'; ",
                    "[Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier($appId).Show($toast)"
                ),
                b64 = b64_xml
            );
            let mut cmd = Command::new("powershell.exe");
            cmd.args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &ps_script])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(CREATE_NO_WINDOW);
            let _ = cmd.status();
        })
        .ok();
}

#[cfg(not(target_os = "windows"))]
pub fn show_approval_toast_async(
    _session_id: String,
    _client_name: String,
    _auth_method: String,
    _invite_label: Option<String>,
) {
}

#[cfg(target_os = "windows")]
fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(((input.len() + 2) / 3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_deep_link_recognizes_custom_scheme_and_https_invite() {
        let args1 = vec!["litedesk-client.exe", "litedesk://invite?d=pc-1&i=inv_a.b"];
        assert_eq!(
            extract_deep_link_from_args(args1).as_deref(),
            Some("litedesk://invite?d=pc-1&i=inv_a.b")
        );
        let args2 = vec!["litedesk-client.exe", "litedesk://approval?sid=s123"];
        assert_eq!(
            extract_deep_link_from_args(args2).as_deref(),
            Some("litedesk://approval?sid=s123")
        );
        let args3 = vec!["litedesk-client.exe", "--minimized"];
        assert!(extract_deep_link_from_args(args3).is_none());
    }

    #[test]
    fn toast_xml_escapes_content_and_never_grants_control_directly() {
        let xml = build_approval_toast_xml(
            "sid-1&2",
            "Alice <Phone>",
            "invite",
            Some("协作排查"),
        );
        assert!(xml.contains("litedesk://approval?sid=sid-1&amp;2"));
        assert!(xml.contains("Alice &lt;Phone&gt;"));
        assert!(xml.contains("临时邀请：协作排查"));
        assert!(xml.contains("打开并确认"));
        assert!(!xml.contains("允许控制"));
    }

    #[test]
    fn deep_link_inbox_roundtrip_drains_once() {
        let dir = std::env::temp_dir().join(format!(
            "litedesk_inbox_test_{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        drop_deep_link_to_inbox(&dir, "litedesk://invite?d=pc-1&i=inv_x.y").unwrap();
        let drained = drain_deep_link_inbox(&dir);
        assert_eq!(drained, vec!["litedesk://invite?d=pc-1&i=inv_x.y"]);
        assert!(drain_deep_link_inbox(&dir).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

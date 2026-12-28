use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadConflictCheck {
    pub exists: bool,
    pub existing_size: u64,
    pub suggested_name: String,
    pub target_dir: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BeginDownloadResult {
    pub saved_name: String,
    pub target_path: String,
    pub existing_part_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FinishedDownloadResult {
    pub saved_name: String,
    pub saved_path: String,
    pub total_bytes: u64,
    pub sha256: String,
}

struct OpenClientDownload {
    file: File,
    part_path: PathBuf,
    final_path: PathBuf,
    saved_name: String,
    allow_overwrite: bool,
}

#[derive(Clone, Default)]
pub struct ClientDownloadManager {
    active: Arc<Mutex<HashMap<String, OpenClientDownload>>>,
}

pub fn default_client_download_dir() -> PathBuf {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        return PathBuf::from(profile)
            .join("Downloads")
            .join("LiteDeskDownloads");
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home)
            .join("Downloads")
            .join("LiteDeskDownloads");
    }
    PathBuf::from("LiteDeskDownloads")
}

pub fn sanitize_filename(raw: &str) -> Result<String> {
    let trimmed = raw.trim().trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return Err(anyhow!("文件名不能为空或非法"));
    }
    if trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains(':')
        || trimmed.contains('\0')
        || trimmed.contains('*')
        || trimmed.contains('?')
        || trimmed.contains('"')
        || trimmed.contains('<')
        || trimmed.contains('>')
        || trimmed.contains('|')
        || trimmed.chars().any(|c| c.is_control())
    {
        return Err(anyhow!("文件名包含非法字符"));
    }
    Ok(trimmed.to_string())
}

pub fn suggest_non_conflicting_name(dir: &Path, clean_name: &str) -> String {
    if !dir.join(clean_name).exists() {
        return clean_name.to_string();
    }
    let p = Path::new(clean_name);
    let stem = p
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(clean_name);
    let ext = p.extension().and_then(|s| s.to_str());
    for i in 1..=9999 {
        let cand = match ext {
            Some(e) if !e.is_empty() => format!("{stem} ({i}).{e}"),
            _ => format!("{stem} ({i})"),
        };
        if !dir.join(&cand).exists() {
            return cand;
        }
    }
    format!("{stem}_copy")
}

fn decode_base64(input: &str) -> Result<Vec<u8>> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity((bytes.len() * 3) / 4);
    let mut buf = 0u32;
    let mut bits = 0u8;
    for &b in bytes {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\r' | b'\n' | b' ' | b'\t' => continue,
            _ => return Err(anyhow!("无效 Base64 字符")),
        };
        buf = (buf << 6) | (val as u32);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

impl ClientDownloadManager {
    pub fn check_conflict(&self, file_name: &str) -> Result<DownloadConflictCheck> {
        let clean = sanitize_filename(file_name)?;
        let dir = default_client_download_dir();
        let target = dir.join(&clean);
        let exists = target.exists();
        let existing_size = if exists {
            std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0)
        } else {
            0
        };
        let suggested_name = suggest_non_conflicting_name(&dir, &clean);
        Ok(DownloadConflictCheck {
            exists,
            existing_size,
            suggested_name,
            target_dir: dir.to_string_lossy().to_string(),
        })
    }

    pub fn begin_download(
        &self,
        transfer_id: String,
        file_name: String,
        conflict_policy: &str,
        resume_offset: u64,
    ) -> Result<BeginDownloadResult> {
        let clean = sanitize_filename(&file_name)?;
        let dir = default_client_download_dir();
        std::fs::create_dir_all(&dir).context("创建本机下载目录失败")?;

        let (saved_name, allow_overwrite) = if dir.join(&clean).exists() {
            match conflict_policy {
                "overwrite" => (clean.clone(), true),
                "auto_rename" => (suggest_non_conflicting_name(&dir, &clean), false),
                _ => return Err(anyhow!("目标目录已存在同名文件，请先选择保留两者或覆盖")),
            }
        } else {
            (clean.clone(), false)
        };

        let final_path = dir.join(&saved_name);
        let part_path = dir.join(format!(".{saved_name}.litedesk.part"));
        let existing_part = std::fs::metadata(&part_path).map(|m| m.len()).unwrap_or(0);
        let start_at = if resume_offset > 0 && existing_part > 0 {
            existing_part.min(resume_offset)
        } else {
            0
        };

        let mut file = if start_at > 0 {
            let mut f = OpenOptions::new().create(true).write(true).open(&part_path)?;
            f.set_len(start_at)?;
            f.seek(SeekFrom::Start(start_at))?;
            f
        } else {
            OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&part_path)?
        };
        let _ = file.flush();

        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        guard.insert(
            transfer_id,
            OpenClientDownload {
                file,
                part_path,
                final_path: final_path.clone(),
                saved_name: saved_name.clone(),
                allow_overwrite,
            },
        );

        Ok(BeginDownloadResult {
            saved_name,
            target_path: final_path.to_string_lossy().to_string(),
            existing_part_bytes: start_at,
        })
    }

    pub fn write_chunk(&self, transfer_id: &str, offset: u64, data_b64: &str) -> Result<u64> {
        let bytes = decode_base64(data_b64)?;
        let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
        let dl = guard
            .get_mut(transfer_id)
            .ok_or_else(|| anyhow!("下载任务句柄未打开"))?;
        dl.file.seek(SeekFrom::Start(offset))?;
        dl.file.write_all(&bytes)?;
        Ok(offset + bytes.len() as u64)
    }

    pub fn finish_download(
        &self,
        transfer_id: &str,
        expected_sha256: Option<String>,
    ) -> Result<FinishedDownloadResult> {
        let mut dl = {
            let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .remove(transfer_id)
                .ok_or_else(|| anyhow!("下载任务不存在"))?
        };
        dl.file.flush()?;
        drop(dl.file);

        let mut f = File::open(&dl.part_path)?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        let mut total_bytes = 0u64;
        loop {
            let n = f.read(&mut buf)?;
            if n == 0 {
                break;
            }
            total_bytes += n as u64;
            hasher.update(&buf[..n]);
        }
        drop(f);
        let actual_sha = hex::encode(hasher.finalize());

        if let Some(exp) = expected_sha256.filter(|s| !s.trim().is_empty()) {
            if !exp.eq_ignore_ascii_case(&actual_sha) {
                let _ = std::fs::remove_file(&dl.part_path);
                return Err(anyhow!("下载文件校验失败（SHA-256 不一致），请重新下载"));
            }
        }

        let mut final_path = dl.final_path;
        let mut saved_name = dl.saved_name;
        if final_path.exists() {
            if dl.allow_overwrite {
                let _ = std::fs::remove_file(&final_path);
            } else if let Some(parent) = final_path.parent() {
                saved_name = suggest_non_conflicting_name(parent, &saved_name);
                final_path = parent.join(&saved_name);
            }
        }
        std::fs::rename(&dl.part_path, &final_path).context("保存已下载文件失败")?;

        Ok(FinishedDownloadResult {
            saved_name,
            saved_path: final_path.to_string_lossy().to_string(),
            total_bytes,
            sha256: actual_sha,
        })
    }

    pub fn abort_download(&self, transfer_id: &str, delete_part: bool) {
        let dl = {
            let mut guard = self.active.lock().unwrap_or_else(|e| e.into_inner());
            guard.remove(transfer_id)
        };
        if let Some(mut d) = dl {
            let _ = d.file.flush();
            drop(d.file);
            if delete_part {
                let _ = std::fs::remove_file(&d.part_path);
            }
        }
    }
}

pub fn open_folder_in_os(path: &str) -> Result<()> {
    let p = if path.trim().is_empty() {
        default_client_download_dir()
    } else {
        PathBuf::from(path)
    };
    std::fs::create_dir_all(&p)?;
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe").arg(&p).spawn()?;
    }
    Ok(())
}

#[cfg(target_os = "windows")]
pub fn pick_folder_native(title: &str) -> Option<String> {
    use std::ffi::{c_void, OsString};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    #[repr(C)]
    struct BrowseInfoW {
        hwnd_owner: *mut c_void,
        pidl_root: *const c_void,
        psz_display_name: *mut u16,
        lpsz_title: *const u16,
        ul_flags: u32,
        lpfn: *const c_void,
        l_param: isize,
        i_image: i32,
    }

    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> i32;
        fn CoUninitialize();
        fn CoTaskMemFree(pv: *mut c_void);
    }

    #[link(name = "shell32")]
    extern "system" {
        fn SHBrowseForFolderW(lpbi: *mut BrowseInfoW) -> *mut c_void;
        fn SHGetPathFromIDListW(pidl: *const c_void, psz_path: *mut u16) -> i32;
    }

    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const BIF_RETURNONLYFSDIRS: u32 = 0x0001;
    const BIF_NEWDIALOGSTYLE: u32 = 0x0040;

    let title_w: Vec<u16> = std::ffi::OsStr::new(title)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut display_buf = vec![0u16; 260];

    unsafe {
        let hr = CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED);
        let mut bi = BrowseInfoW {
            hwnd_owner: std::ptr::null_mut(),
            pidl_root: std::ptr::null(),
            psz_display_name: display_buf.as_mut_ptr(),
            lpsz_title: title_w.as_ptr(),
            ul_flags: BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE,
            lpfn: std::ptr::null(),
            l_param: 0,
            i_image: 0,
        };
        let pidl = SHBrowseForFolderW(&mut bi);
        let result = if !pidl.is_null() {
            let mut path_buf = vec![0u16; 4096];
            let ok = SHGetPathFromIDListW(pidl, path_buf.as_mut_ptr());
            CoTaskMemFree(pidl);
            if ok != 0 {
                let len = path_buf.iter().position(|&c| c == 0).unwrap_or(0);
                let s = OsString::from_wide(&path_buf[..len])
                    .to_string_lossy()
                    .to_string();
                if s.trim().is_empty() {
                    None
                } else {
                    Some(s)
                }
            } else {
                None
            }
        } else {
            None
        };
        if hr >= 0 {
            CoUninitialize();
        }
        result
    }
}

#[cfg(not(target_os = "windows"))]
pub fn pick_folder_native(_title: &str) -> Option<String> {
    None
}

#[cfg(target_os = "windows")]
pub fn pick_files_native(title: &str) -> Vec<String> {
    use std::ffi::{c_void, OsString};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};

    #[repr(C)]
    struct OpenFileNameW {
        l_struct_size: u32,
        hwnd_owner: *mut c_void,
        h_instance: *mut c_void,
        lpstr_filter: *const u16,
        lpstr_custom_filter: *mut u16,
        n_max_cust_filter: u32,
        n_filter_index: u32,
        lpstr_file: *mut u16,
        n_max_file: u32,
        lpstr_file_title: *mut u16,
        n_max_file_title: u32,
        lpstr_initial_dir: *const u16,
        lpstr_title: *const u16,
        flags: u32,
        n_file_offset: u16,
        n_file_extension: u16,
        lpstr_def_ext: *const u16,
        l_cust_data: isize,
        lpfn_hook: *const c_void,
        lp_template_name: *const u16,
        pv_reserved: *mut c_void,
        dw_reserved: u32,
        flags_ex: u32,
    }

    #[link(name = "comdlg32")]
    extern "system" {
        fn GetOpenFileNameW(lpofn: *mut OpenFileNameW) -> i32;
    }

    const OFN_ALLOWMULTISELECT: u32 = 0x00000200;
    const OFN_FILEMUSTEXIST: u32 = 0x00001000;
    const OFN_NOCHANGEDIR: u32 = 0x00000008;
    const OFN_EXPLORER: u32 = 0x00080000;

    let filter: Vec<u16> = "所有文件 (*.*)\0*.*\0\0".encode_utf16().collect();
    let title_w: Vec<u16> = std::ffi::OsStr::new(title)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let mut file_buf = vec![0u16; 65536];

    let mut ofn = OpenFileNameW {
        l_struct_size: std::mem::size_of::<OpenFileNameW>() as u32,
        hwnd_owner: std::ptr::null_mut(),
        h_instance: std::ptr::null_mut(),
        lpstr_filter: filter.as_ptr(),
        lpstr_custom_filter: std::ptr::null_mut(),
        n_max_cust_filter: 0,
        n_filter_index: 1,
        lpstr_file: file_buf.as_mut_ptr(),
        n_max_file: file_buf.len() as u32,
        lpstr_file_title: std::ptr::null_mut(),
        n_max_file_title: 0,
        lpstr_initial_dir: std::ptr::null(),
        lpstr_title: title_w.as_ptr(),
        flags: OFN_ALLOWMULTISELECT | OFN_FILEMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER,
        n_file_offset: 0,
        n_file_extension: 0,
        lpstr_def_ext: std::ptr::null(),
        l_cust_data: 0,
        lpfn_hook: std::ptr::null(),
        lp_template_name: std::ptr::null(),
        pv_reserved: std::ptr::null_mut(),
        dw_reserved: 0,
        flags_ex: 0,
    };

    let ok = unsafe { GetOpenFileNameW(&mut ofn) };
    if ok == 0 {
        return Vec::new();
    }

    let mut parts: Vec<String> = Vec::new();
    let mut start = 0usize;
    while start < file_buf.len() {
        let end = file_buf[start..]
            .iter()
            .position(|&c| c == 0)
            .map(|p| start + p)
            .unwrap_or(file_buf.len());
        if end == start {
            break;
        }
        let s = OsString::from_wide(&file_buf[start..end])
            .to_string_lossy()
            .to_string();
        parts.push(s);
        start = end + 1;
    }

    if parts.len() <= 1 {
        parts
    } else {
        let dir = PathBuf::from(&parts[0]);
        parts[1..]
            .iter()
            .map(|name| dir.join(name).to_string_lossy().to_string())
            .collect()
    }
}

#[cfg(not(target_os = "windows"))]
pub fn pick_files_native(_title: &str) -> Vec<String> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_download_manager_chunked_roundtrip_and_conflict() {
        let mgr = ClientDownloadManager::default();
        let test_name = format!("litedesk_test_dl_{}.txt", std::process::id());
        let tid = "ft_unit_1".to_string();
        let began = mgr
            .begin_download(tid.clone(), test_name.clone(), "auto_rename", 0)
            .expect("begin download");
        // "Hello LiteDesk!" in base64 = "SGVsbG8gTGl0ZURlc2sh"
        let written = mgr
            .write_chunk(&tid, 0, "SGVsbG8gTGl0ZURlc2sh")
            .expect("write chunk");
        assert_eq!(written, 15);
        let finished = mgr.finish_download(&tid, None).expect("finish");
        assert_eq!(finished.total_bytes, 15);
        assert_eq!(
            std::fs::read_to_string(&finished.saved_path).unwrap(),
            "Hello LiteDesk!"
        );

        let check = mgr.check_conflict(&began.saved_name).expect("check");
        assert!(check.exists);
        assert_ne!(check.suggested_name, began.saved_name);

        let _ = std::fs::remove_file(&finished.saved_path);
    }
}

use anyhow::{anyhow, Result};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageSecurityInfo {
    pub backend: String,
    pub label: String,
    pub is_os_secure: bool,
}

pub fn storage_security_info() -> StorageSecurityInfo {
    #[cfg(target_os = "windows")]
    {
        StorageSecurityInfo {
            backend: "windows_credential_manager".to_string(),
            label: "Windows 凭据管理器（系统安全存储）".to_string(),
            is_os_secure: true,
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        StorageSecurityInfo {
            backend: "session_only".to_string(),
            label: "仅本次会话（未启用系统安全存储）".to_string(),
            is_os_secure: false,
        }
    }
}

fn target_name(key: &str) -> Result<String> {
    let clean: String = key
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.'))
        .take(120)
        .collect();
    if clean.is_empty() {
        return Err(anyhow!("无效的凭据键名"));
    }
    Ok(format!("LiteDesk:{}", clean))
}

#[cfg(target_os = "windows")]
mod win_cred {
    use super::target_name;
    use anyhow::{anyhow, Result};
    use std::ffi::{c_void, OsStr};
    use std::os::windows::ffi::OsStrExt;

    const CRED_TYPE_GENERIC: u32 = 1;
    const CRED_PERSIST_LOCAL_MACHINE: u32 = 2;

    #[repr(C)]
    struct FileTime {
        dw_low_date_time: u32,
        dw_high_date_time: u32,
    }

    #[repr(C)]
    struct CredentialW {
        flags: u32,
        cred_type: u32,
        target_name: *mut u16,
        comment: *mut u16,
        last_written: FileTime,
        credential_blob_size: u32,
        credential_blob: *mut u8,
        persist: u32,
        attribute_count: u32,
        attributes: *mut c_void,
        target_alias: *mut u16,
        user_name: *mut u16,
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn CredWriteW(credential: *const CredentialW, flags: u32) -> i32;
        fn CredReadW(
            target_name: *const u16,
            cred_type: u32,
            flags: u32,
            credential: *mut *mut CredentialW,
        ) -> i32;
        fn CredDeleteW(target_name: *const u16, cred_type: u32, flags: u32) -> i32;
        fn CredFree(buffer: *mut c_void);
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    pub fn save_secret(key: &str, value: &str) -> Result<()> {
        let target = target_name(key)?;
        let mut target_w = to_wide_null(&target);
        let mut user_w = to_wide_null("LiteDesk");
        let mut blob = value.as_bytes().to_vec();
        if blob.len() > 2560 {
            return Err(anyhow!("凭据内容超出 Windows 凭据管理器限制"));
        }

        let cred = CredentialW {
            flags: 0,
            cred_type: CRED_TYPE_GENERIC,
            target_name: target_w.as_mut_ptr(),
            comment: std::ptr::null_mut(),
            last_written: FileTime {
                dw_low_date_time: 0,
                dw_high_date_time: 0,
            },
            credential_blob_size: blob.len() as u32,
            credential_blob: if blob.is_empty() {
                std::ptr::null_mut()
            } else {
                blob.as_mut_ptr()
            },
            persist: CRED_PERSIST_LOCAL_MACHINE,
            attribute_count: 0,
            attributes: std::ptr::null_mut(),
            target_alias: std::ptr::null_mut(),
            user_name: user_w.as_mut_ptr(),
        };

        let ok = unsafe { CredWriteW(&cred, 0) };
        if ok == 0 {
            return Err(anyhow!(
                "写入 Windows 凭据管理器失败: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(())
    }

    pub fn load_secret(key: &str) -> Result<Option<String>> {
        let target = target_name(key)?;
        let target_w = to_wide_null(&target);
        let mut ptr: *mut CredentialW = std::ptr::null_mut();
        let ok = unsafe { CredReadW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) };
        if ok == 0 || ptr.is_null() {
            return Ok(None);
        }
        let result = unsafe {
            let cred = &*ptr;
            if cred.credential_blob.is_null() || cred.credential_blob_size == 0 {
                Ok(Some(String::new()))
            } else {
                let slice = std::slice::from_raw_parts(
                    cred.credential_blob,
                    cred.credential_blob_size as usize,
                );
                Ok(Some(String::from_utf8_lossy(slice).into_owned()))
            }
        };
        unsafe {
            CredFree(ptr as *mut c_void);
        }
        result
    }

    pub fn delete_secret(key: &str) -> Result<()> {
        let target = target_name(key)?;
        let target_w = to_wide_null(&target);
        unsafe {
            let _ = CredDeleteW(target_w.as_ptr(), CRED_TYPE_GENERIC, 0);
        }
        Ok(())
    }
}

pub fn save_secret(key: &str, value: &str) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        win_cred::save_secret(key, value)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (key, value);
        Err(anyhow!("当前平台未启用系统凭据存储"))
    }
}

pub fn load_secret(key: &str) -> Result<Option<String>> {
    #[cfg(target_os = "windows")]
    {
        win_cred::load_secret(key)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = key;
        Ok(None)
    }
}

pub fn delete_secret(key: &str) -> Result<()> {
    #[cfg(target_os = "windows")]
    {
        win_cred::delete_secret(key)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = key;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_credential_manager_roundtrip() {
        let key = "unit_test_roundtrip_v31";
        let secret = "td_test123.SecretTokenValueXYZ";
        save_secret(key, secret).unwrap();
        let loaded = load_secret(key).unwrap();
        assert_eq!(loaded.as_deref(), Some(secret));
        delete_secret(key).unwrap();
        let after_del = load_secret(key).unwrap();
        assert_eq!(after_del, None);
    }
}

use std::sync::atomic::{AtomicBool, Ordering};

/// Tracks whether the Windows host is currently attached to a Secure Desktop (e.g. UAC / Winlogon).
static IS_SECURE_DESKTOP: AtomicBool = AtomicBool::new(false);

pub fn is_secure_desktop() -> bool {
    IS_SECURE_DESKTOP.load(Ordering::Relaxed)
}

#[cfg(windows)]
pub mod win {
    use super::IS_SECURE_DESKTOP;
    use anyhow::{anyhow, Result};
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::sync::atomic::Ordering;
    use tracing::debug;
    use windows::Win32::Foundation::{GENERIC_ALL, HANDLE};
    use windows::Win32::System::StationsAndDesktops::{
        CloseDesktop, GetThreadDesktop, GetUserObjectInformationW, OpenInputDesktop,
        SetThreadDesktop, DESKTOP_ACCESS_FLAGS, DESKTOP_CONTROL_FLAGS, HDESK, UOI_NAME,
    };
    use windows::Win32::System::Threading::GetCurrentThreadId;

    const DESKTOP_FALLBACK_RIGHTS: u32 = 0x0001 | 0x0002 | 0x0040 | 0x0080 | 0x0100;

    fn desktop_name(hdesk: HDESK) -> Option<String> {
        let mut buf = [0u16; 128];
        let mut needed = 0u32;
        let ok = unsafe {
            GetUserObjectInformationW(
                HANDLE(hdesk.0),
                UOI_NAME,
                Some(buf.as_mut_ptr() as _),
                (buf.len() * 2) as u32,
                Some(&mut needed),
            )
        };
        if ok.is_err() {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(OsString::from_wide(&buf[..len]).to_string_lossy().into_owned())
    }

    /// Switches the calling thread to whichever Windows desktop currently receives user input
    /// (Default user desktop, UAC Secure Desktop / Winlogon, or ScreenSaver).
    /// Returns `Ok(true)` if a desktop switch occurred, `Ok(false)` if already on the active desktop.
    pub fn sync_thread_to_input_desktop() -> Result<bool> {
        let input_desk = unsafe {
            OpenInputDesktop(
                DESKTOP_CONTROL_FLAGS(0),
                false,
                DESKTOP_ACCESS_FLAGS(GENERIC_ALL.0),
            )
            .or_else(|_| {
                OpenInputDesktop(
                    DESKTOP_CONTROL_FLAGS(0),
                    false,
                    DESKTOP_ACCESS_FLAGS(DESKTOP_FALLBACK_RIGHTS),
                )
            })
                .map_err(|e| anyhow!("OpenInputDesktop failed: {}", e))?
        };

        let target_name = desktop_name(input_desk).unwrap_or_default();
        let secure = !target_name.is_empty() && !target_name.eq_ignore_ascii_case("Default");
        IS_SECURE_DESKTOP.store(secure, Ordering::Relaxed);

        let cur_desk = unsafe { GetThreadDesktop(GetCurrentThreadId()) }.ok();
        let cur_name = cur_desk.and_then(desktop_name).unwrap_or_default();

        if !target_name.is_empty() && cur_name.eq_ignore_ascii_case(&target_name) {
            let _ = unsafe { CloseDesktop(input_desk) };
            return Ok(false);
        }

        let res = unsafe { SetThreadDesktop(input_desk) };
        let _ = unsafe { CloseDesktop(input_desk) };

        match res {
            Ok(()) => {
                debug!(from = %cur_name, to = %target_name, secure, "Switched thread desktop");
                Ok(true)
            }
            Err(e) => Err(anyhow!(
                "SetThreadDesktop('{}' -> '{}') failed: {}",
                cur_name,
                target_name,
                e
            )),
        }
    }
}

#[cfg(not(windows))]
pub mod win {
    use anyhow::Result;
    pub fn sync_thread_to_input_desktop() -> Result<bool> {
        Ok(false)
    }
}

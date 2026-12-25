use anyhow::Result;
use clap::{Parser, Subcommand};
use std::path::PathBuf;

#[derive(Debug, Parser)]
#[command(
    name = "litedesk-service",
    about = "LiteDesk Windows LocalSystem Service (enables UAC Secure Desktop & Lock Screen remote control)"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Install and start LiteDesk as a Windows LocalSystem service (requires Administrator).
    Install {
        /// Path to litedesk-host.toml (defaults to sibling of executable).
        #[arg(short, long)]
        config: Option<PathBuf>,
    },
    /// Stop and remove the LiteDesk Windows service (requires Administrator).
    Uninstall,
    /// Run inside Windows Service Control Manager (do not invoke manually).
    Run {
        #[arg(short, long)]
        config: Option<PathBuf>,
    },
}

fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "litedesk_service=info".into()),
        )
        .init();

    let cli = Cli::parse();
    #[cfg(windows)]
    {
        win_svc::dispatch(cli.command)
    }
    #[cfg(not(windows))]
    {
        let _ = cli;
        anyhow::bail!("litedesk-service is Windows-only");
    }
}

#[cfg(windows)]
mod win_svc {
    use super::Command;
    use anyhow::{anyhow, Context, Result};
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::OnceLock;
    use std::time::Duration;
    use tracing::{error, info, warn};
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
    use windows::Win32::Security::{
        DuplicateTokenEx, SecurityIdentification, SetTokenInformation, TokenPrimary,
        TokenSessionId, TOKEN_ALL_ACCESS,
    };
    use windows::Win32::System::RemoteDesktop::WTSGetActiveConsoleSessionId;
    use windows::Win32::System::Services::{
        CloseServiceHandle, ControlService, CreateServiceW, DeleteService, OpenSCManagerW,
        OpenServiceW, RegisterServiceCtrlHandlerExW, SetServiceStatus, StartServiceCtrlDispatcherW,
        StartServiceW, SC_MANAGER_ALL_ACCESS, SERVICE_ACCEPT_SESSIONCHANGE,
        SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP, SERVICE_ALL_ACCESS,
        SERVICE_AUTO_START, SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_SESSIONCHANGE,
        SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP, SERVICE_ERROR_NORMAL, SERVICE_RUNNING,
        SERVICE_START_PENDING, SERVICE_STATUS, SERVICE_STATUS_HANDLE, SERVICE_STOPPED,
        SERVICE_STOP_PENDING, SERVICE_TABLE_ENTRYW, SERVICE_WIN32_OWN_PROCESS,
    };
    use windows::Win32::System::Threading::{
        CreateProcessAsUserW, GetCurrentProcess, OpenProcessToken, TerminateProcess,
        WaitForSingleObject, CREATE_NO_WINDOW, PROCESS_INFORMATION, STARTUPINFOW,
    };

    const SERVICE_NAME: &str = "LiteDeskService";
    const DISPLAY_NAME: &str = "LiteDesk Remote Control Service";

    static STOP_FLAG: AtomicBool = AtomicBool::new(false);
    static SESSION_CHANGED: AtomicBool = AtomicBool::new(false);
    static CONFIG_PATH: OnceLock<PathBuf> = OnceLock::new();
    static STATUS_HANDLE: OnceLock<usize> = OnceLock::new();

    fn to_wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    pub fn dispatch(cmd: Command) -> Result<()> {
        match cmd {
            Command::Install { config } => install_service(config),
            Command::Uninstall => uninstall_service(),
            Command::Run { config } => {
                let exe = std::env::current_exe()?;
                let default_cfg = exe
                    .parent()
                    .unwrap_or_else(|| Path::new("."))
                    .join("litedesk-host.toml");
                let _ = CONFIG_PATH.set(config.unwrap_or(default_cfg));
                run_service_dispatcher()
            }
        }
    }

    fn install_service(config: Option<PathBuf>) -> Result<()> {
        let exe = std::env::current_exe().context("failed finding current exe path")?;
        let cfg_path = config.unwrap_or_else(|| {
            exe.parent()
                .unwrap_or_else(|| Path::new("."))
                .join("litedesk-host.toml")
        });

        let bin_cmd = format!(
            "\"{}\" run --config \"{}\"",
            exe.display(),
            cfg_path.display()
        );
        let svc_name_w = to_wide(OsStr::new(SERVICE_NAME));
        let disp_name_w = to_wide(OsStr::new(DISPLAY_NAME));
        let bin_cmd_w = to_wide(OsStr::new(&bin_cmd));

        unsafe {
            let scm = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ALL_ACCESS)
                .context("OpenSCManagerW failed (please run as Administrator)")?;

            let svc = CreateServiceW(
                scm,
                PCWSTR(svc_name_w.as_ptr()),
                PCWSTR(disp_name_w.as_ptr()),
                SERVICE_ALL_ACCESS,
                SERVICE_WIN32_OWN_PROCESS,
                SERVICE_AUTO_START,
                SERVICE_ERROR_NORMAL,
                PCWSTR(bin_cmd_w.as_ptr()),
                PCWSTR::null(),
                None,
                PCWSTR::null(),
                PCWSTR::null(), // LocalSystem
                PCWSTR::null(),
            )
            .context("CreateServiceW failed (service may already exist; run uninstall first)")?;

            let start_res = StartServiceW(svc, None);
            let _ = CloseServiceHandle(svc);
            let _ = CloseServiceHandle(scm);

            if let Err(e) = start_res {
                warn!(error = %e, "Service installed, but failed immediate start");
            }
        }

        info!(
            service = SERVICE_NAME,
            config = %cfg_path.display(),
            "LiteDesk Windows service installed & started (LocalSystem UAC support active)"
        );
        Ok(())
    }

    fn uninstall_service() -> Result<()> {
        let svc_name_w = to_wide(OsStr::new(SERVICE_NAME));
        unsafe {
            let scm = OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_ALL_ACCESS)
                .context("OpenSCManagerW failed (please run as Administrator)")?;
            let svc = OpenServiceW(scm, PCWSTR(svc_name_w.as_ptr()), SERVICE_ALL_ACCESS)
                .context("OpenServiceW failed (service not installed?)")?;

            let mut status = SERVICE_STATUS::default();
            let _ = ControlService(svc, SERVICE_CONTROL_STOP, &mut status);
            std::thread::sleep(Duration::from_millis(800));
            DeleteService(svc).context("DeleteService failed")?;

            let _ = CloseServiceHandle(svc);
            let _ = CloseServiceHandle(scm);
        }
        info!(service = SERVICE_NAME, "LiteDesk Windows service removed");
        Ok(())
    }

    fn run_service_dispatcher() -> Result<()> {
        let mut name_w = to_wide(OsStr::new(SERVICE_NAME));
        let table = [
            SERVICE_TABLE_ENTRYW {
                lpServiceName: PWSTR(name_w.as_mut_ptr()),
                lpServiceProc: Some(service_main),
            },
            SERVICE_TABLE_ENTRYW {
                lpServiceName: PWSTR::null(),
                lpServiceProc: None,
            },
        ];
        unsafe {
            StartServiceCtrlDispatcherW(table.as_ptr())
                .context("StartServiceCtrlDispatcherW failed")?;
        }
        Ok(())
    }

    unsafe extern "system" fn service_ctrl_handler(
        control: u32,
        _event_type: u32,
        _event_data: *mut core::ffi::c_void,
        _context: *mut core::ffi::c_void,
    ) -> u32 {
        match control {
            SERVICE_CONTROL_STOP | SERVICE_CONTROL_SHUTDOWN => {
                STOP_FLAG.store(true, Ordering::SeqCst);
                report_status(SERVICE_STOP_PENDING, 0, 5000);
                0
            }
            SERVICE_CONTROL_SESSIONCHANGE => {
                SESSION_CHANGED.store(true, Ordering::SeqCst);
                0
            }
            SERVICE_CONTROL_INTERROGATE => 0,
            _ => 120, // ERROR_CALL_NOT_IMPLEMENTED
        }
    }

    fn report_status(current_state: windows::Win32::System::Services::SERVICE_STATUS_CURRENT_STATE, exit_code: u32, wait_hint: u32) {
        if let Some(&raw) = STATUS_HANDLE.get() {
            let handle = SERVICE_STATUS_HANDLE(raw as _);
            let controls_accepted = if current_state == SERVICE_RUNNING {
                SERVICE_ACCEPT_STOP | SERVICE_ACCEPT_SHUTDOWN | SERVICE_ACCEPT_SESSIONCHANGE
            } else {
                0
            };
            let status = SERVICE_STATUS {
                dwServiceType: SERVICE_WIN32_OWN_PROCESS,
                dwCurrentState: current_state,
                dwControlsAccepted: controls_accepted,
                dwWin32ExitCode: exit_code,
                dwServiceSpecificExitCode: 0,
                dwCheckPoint: 0,
                dwWaitHint: wait_hint,
            };
            unsafe {
                let _ = SetServiceStatus(handle, &status);
            }
        }
    }

    unsafe extern "system" fn service_main(_argc: u32, _argv: *mut PWSTR) {
        let name_w = to_wide(OsStr::new(SERVICE_NAME));
        let Ok(handle) = RegisterServiceCtrlHandlerExW(
            PCWSTR(name_w.as_ptr()),
            Some(service_ctrl_handler),
            None,
        ) else {
            return;
        };
        let _ = STATUS_HANDLE.set(handle.0 as usize);
        report_status(SERVICE_START_PENDING, 0, 3000);
        report_status(SERVICE_RUNNING, 0, 0);

        supervisor_loop();

        report_status(SERVICE_STOPPED, 0, 0);
    }

    struct ActiveChild {
        process: HANDLE,
        session_id: u32,
    }

    impl ActiveChild {
        fn is_alive(&self) -> bool {
            unsafe { WaitForSingleObject(self.process, 0) != WAIT_OBJECT_0 }
        }

        fn terminate_and_close(self) {
            unsafe {
                let _ = TerminateProcess(self.process, 0);
                let _ = WaitForSingleObject(self.process, 2000);
                let _ = CloseHandle(self.process);
            }
        }
    }

    fn supervisor_loop() {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .unwrap_or_else(|| PathBuf::from("."));
        let host_exe = exe_dir.join("litedesk-host.exe");
        let cfg_path = CONFIG_PATH
            .get()
            .cloned()
            .unwrap_or_else(|| exe_dir.join("litedesk-host.toml"));

        let mut child: Option<ActiveChild> = None;

        while !STOP_FLAG.load(Ordering::SeqCst) {
            let active_session = unsafe { WTSGetActiveConsoleSessionId() };
            let session_changed = SESSION_CHANGED.swap(false, Ordering::SeqCst);

            let need_respawn = match &child {
                None => true,
                Some(c) => !c.is_alive() || session_changed || c.session_id != active_session,
            };

            if need_respawn {
                if let Some(old) = child.take() {
                    old.terminate_and_close();
                }

                if active_session != 0xFFFF_FFFF && host_exe.exists() {
                    match spawn_host_in_session(&host_exe, &cfg_path, active_session) {
                        Ok(proc_handle) => {
                            info!(session = active_session, "Spawned litedesk-host as SYSTEM in active session");
                            child = Some(ActiveChild {
                                process: proc_handle,
                                session_id: active_session,
                            });
                        }
                        Err(e) => {
                            error!(session = active_session, error = %e, "Failed spawning litedesk-host in session");
                        }
                    }
                }
            }

            std::thread::sleep(Duration::from_secs(1));
        }

        if let Some(old) = child.take() {
            old.terminate_and_close();
        }
    }

    /// Spawns `litedesk-host.exe` in `session_id` using a duplicated LocalSystem token.
    /// Running as SYSTEM in the interactive user session bypasses UIPI (allowing input to Administrator windows)
    /// and permits `OpenInputDesktop`/`SetThreadDesktop` on UAC Secure Desktop and Lock Screen.
    fn spawn_host_in_session(host_exe: &Path, cfg_path: &Path, session_id: u32) -> Result<HANDLE> {
        unsafe {
            let mut sys_token = HANDLE::default();
            OpenProcessToken(GetCurrentProcess(), TOKEN_ALL_ACCESS, &mut sys_token)
                .context("OpenProcessToken failed")?;

            let mut dup_token = HANDLE::default();
            let dup_res = DuplicateTokenEx(
                sys_token,
                TOKEN_ALL_ACCESS,
                None,
                SecurityIdentification,
                TokenPrimary,
                &mut dup_token,
            );
            let _ = CloseHandle(sys_token);
            dup_res.context("DuplicateTokenEx failed")?;

            let sid = session_id;
            let set_res = SetTokenInformation(
                dup_token,
                TokenSessionId,
                &sid as *const u32 as *const core::ffi::c_void,
                std::mem::size_of::<u32>() as u32,
            );
            if let Err(e) = set_res {
                let _ = CloseHandle(dup_token);
                return Err(anyhow!("SetTokenInformation(TokenSessionId) failed: {}", e));
            }

            let mut desktop_w = to_wide(OsStr::new("winsta0\\default"));
            let mut cmdline_w = to_wide(OsStr::new(&format!(
                "\"{}\" --config \"{}\"",
                host_exe.display(),
                cfg_path.display()
            )));
            let workdir_w = host_exe.parent().map(|p| to_wide(p.as_os_str()));

            let si = STARTUPINFOW {
                cb: std::mem::size_of::<STARTUPINFOW>() as u32,
                lpDesktop: PWSTR(desktop_w.as_mut_ptr()),
                ..Default::default()
            };
            let mut pi = PROCESS_INFORMATION::default();

            let create_res = CreateProcessAsUserW(
                dup_token,
                PCWSTR::null(),
                PWSTR(cmdline_w.as_mut_ptr()),
                None,
                None,
                false,
                CREATE_NO_WINDOW,
                None,
                workdir_w
                    .as_ref()
                    .map(|w| PCWSTR(w.as_ptr()))
                    .unwrap_or(PCWSTR::null()),
                &si,
                &mut pi,
            );
            let _ = CloseHandle(dup_token);
            create_res.context("CreateProcessAsUserW failed")?;

            let _ = CloseHandle(pi.hThread);
            Ok(pi.hProcess)
        }
    }
}

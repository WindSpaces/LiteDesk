mod cred_store;
mod host_manager;
mod input_capture;
mod native_files;
mod os_notify;
mod tls;
mod updater;

use futures_util::{SinkExt, StreamExt};
use litedesk_protocol::{
    ClientPlatform, SessionPermissions, SessionRole, SignalMessage, PROTOCOL_VERSION,
};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use tauri::{AppHandle, Emitter, Manager, State};
use tokio::sync::{mpsc, Mutex};
use tokio_tungstenite::tungstenite::Message;

struct SignalingConn {
    tx: mpsc::UnboundedSender<SignalMessage>,
    abort_handle: tokio::task::AbortHandle,
}

#[derive(Default)]
struct AppState {
    conn: Arc<Mutex<Option<SignalingConn>>>,
    host: host_manager::HostManager,
    input_capture: input_capture::InputCaptureManager,
    downloads: native_files::ClientDownloadManager,
    pending_deep_link: Arc<StdMutex<Option<String>>>,
    allow_exit: Arc<AtomicBool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DeepLinkEvent {
    uri: String,
}

#[tauri::command]
fn take_pending_deep_link(state: State<'_, AppState>) -> Option<String> {
    state
        .pending_deep_link
        .lock()
        .ok()
        .and_then(|mut g| g.take())
}

#[tauri::command]
fn show_main_window(app: AppHandle) {
    restore_and_focus_main_window(&app);
}

#[cfg(not(target_os = "android"))]
pub(crate) fn restore_and_focus_main_window(app: &AppHandle) {
    if let Some(win) = app.get_webview_window("main") {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
}

#[cfg(target_os = "android")]
pub(crate) fn restore_and_focus_main_window(_app: &AppHandle) {}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConnectParams {
    server_url: String,
    device_id: String,
    #[serde(default)]
    password: String,
    client_name: String,
    server_token: Option<String>,
    cert_fingerprint: Option<String>,
    insecure_tls: bool,
    #[serde(default)]
    invite_token: Option<String>,
    #[serde(default)]
    trust_token: Option<String>,
    #[serde(default)]
    resume_token: Option<String>,
    #[serde(default)]
    client_device_id: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct SignalClosedEvent {
    reason: String,
}

fn current_platform() -> ClientPlatform {
    #[cfg(target_os = "android")]
    {
        ClientPlatform::Android
    }
    #[cfg(target_os = "windows")]
    {
        ClientPlatform::Windows
    }
    #[cfg(target_os = "macos")]
    {
        ClientPlatform::Macos
    }
    #[cfg(all(
        not(target_os = "android"),
        not(target_os = "windows"),
        not(target_os = "macos")
    ))]
    {
        ClientPlatform::Linux
    }
}

#[tauri::command]
fn get_platform() -> ClientPlatform {
    current_platform()
}

#[tauri::command]
fn get_app_version() -> String {
    updater::current_app_version()
}

#[tauri::command]
async fn check_pc_update(
    update_base_url: String,
    server_token: Option<String>,
) -> Result<updater::PcUpdateCheckResult, String> {
    updater::check_pc_update(&update_base_url, server_token.as_deref())
        .await
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
async fn download_pc_update(
    app: AppHandle,
    update_base_url: String,
    server_token: Option<String>,
    download_path: Option<String>,
    expected_sha256: Option<String>,
    file_name: Option<String>,
) -> Result<String, String> {
    updater::download_pc_update(
        &app,
        &update_base_url,
        server_token.as_deref(),
        download_path.as_deref(),
        expected_sha256.as_deref(),
        file_name.as_deref(),
    )
    .await
    .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
async fn install_pc_update(app: AppHandle, installer_path: String) -> Result<(), String> {
    updater::launch_pc_installer(app, &installer_path).map_err(|e| format!("{:#}", e))
}

#[tauri::command]
fn get_host_config(state: State<'_, AppState>) -> Result<host_manager::HostUiConfig, String> {
    state.host.load_or_init_config().map_err(|e| format!("{:#}", e))
}

#[tauri::command]
fn save_host_config(
    state: State<'_, AppState>,
    config: host_manager::HostUiConfig,
) -> Result<host_manager::HostUiConfig, String> {
    state.host.save_config(config).map_err(|e| format!("{:#}", e))
}

#[tauri::command]
fn get_host_status(
    app: AppHandle,
    state: State<'_, AppState>,
) -> host_manager::HostStatusSnapshot {
    state.host.status(&app)
}

#[tauri::command]
fn start_host(
    app: AppHandle,
    state: State<'_, AppState>,
    config: host_manager::HostUiConfig,
) -> Result<host_manager::HostStatusSnapshot, String> {
    state.host.start_host(&app, config).map_err(|e| format!("{:#}", e))
}

#[tauri::command]
fn stop_host(
    app: AppHandle,
    state: State<'_, AppState>,
) -> host_manager::HostStatusSnapshot {
    state.host.stop_host(&app)
}

#[tauri::command]
fn generate_host_password() -> String {
    host_manager::generate_readable_password(10)
}

#[tauri::command]
fn set_host_input_policy(
    app: AppHandle,
    state: State<'_, AppState>,
    disable_remote_mouse: bool,
    disable_remote_keyboard: bool,
    allow_multi_client: Option<bool>,
    max_clients: Option<u8>,
    require_approval: Option<bool>,
    multi_controller_collab: Option<bool>,
    resume_window_secs: Option<u64>,
) -> Result<host_manager::HostStatusSnapshot, String> {
    state
        .host
        .set_input_policy(
            &app,
            disable_remote_mouse,
            disable_remote_keyboard,
            allow_multi_client,
            max_clients,
            require_approval,
            multi_controller_collab,
            resume_window_secs,
        )
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
fn approve_host_session(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    role: SessionRole,
    permissions: SessionPermissions,
    trust_device: Option<bool>,
    unattended_allowed: Option<bool>,
) -> Result<host_manager::HostStatusSnapshot, String> {
    state
        .host
        .approve_session(
            &app,
            session_id,
            role,
            permissions,
            trust_device.unwrap_or(false),
            unattended_allowed.unwrap_or(false),
        )
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
fn create_host_invite(
    app: AppHandle,
    state: State<'_, AppState>,
    label: String,
    role: SessionRole,
    permissions: SessionPermissions,
    ttl_secs: u64,
    single_use: bool,
) -> Result<host_manager::HostStatusSnapshot, String> {
    state
        .host
        .create_invite(&app, label, role, permissions, ttl_secs, single_use)
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
fn revoke_host_invite(
    app: AppHandle,
    state: State<'_, AppState>,
    invite_id: String,
) -> Result<host_manager::HostStatusSnapshot, String> {
    state
        .host
        .revoke_invite(&app, invite_id)
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
fn trust_active_host_session(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
) -> Result<host_manager::HostStatusSnapshot, String> {
    state
        .host
        .trust_active_session(&app, session_id)
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
fn rename_trusted_device(
    app: AppHandle,
    state: State<'_, AppState>,
    device_key_id: String,
    name: String,
) -> Result<host_manager::HostStatusSnapshot, String> {
    state
        .host
        .rename_trusted_device(&app, device_key_id, name)
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
fn update_trusted_device_policy(
    app: AppHandle,
    state: State<'_, AppState>,
    device_key_id: String,
    role: SessionRole,
    permissions: SessionPermissions,
    unattended_allowed: bool,
) -> Result<host_manager::HostStatusSnapshot, String> {
    state
        .host
        .update_trusted_device_policy(&app, device_key_id, role, permissions, unattended_allowed)
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
fn remove_trusted_device(
    app: AppHandle,
    state: State<'_, AppState>,
    device_key_id: String,
) -> Result<host_manager::HostStatusSnapshot, String> {
    state
        .host
        .remove_trusted_device(&app, device_key_id)
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
fn get_storage_security_info() -> cred_store::StorageSecurityInfo {
    cred_store::storage_security_info()
}

#[tauri::command]
fn save_secure_secret(key: String, value: String) -> Result<(), String> {
    cred_store::save_secret(&key, &value).map_err(|e| format!("{:#}", e))
}

#[tauri::command]
fn load_secure_secret(key: String) -> Result<Option<String>, String> {
    cred_store::load_secret(&key).map_err(|e| format!("{:#}", e))
}

#[tauri::command]
fn delete_secure_secret(key: String) -> Result<(), String> {
    cred_store::delete_secret(&key).map_err(|e| format!("{:#}", e))
}

#[tauri::command]
fn reject_host_session(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    reason: Option<String>,
) -> Result<host_manager::HostStatusSnapshot, String> {
    state
        .host
        .reject_session(&app, session_id, reason)
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
fn update_host_session_permissions(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
    role: SessionRole,
    permissions: SessionPermissions,
) -> Result<host_manager::HostStatusSnapshot, String> {
    state
        .host
        .update_session_permissions(&app, session_id, role, permissions)
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
fn deny_host_control_request(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
) -> Result<host_manager::HostStatusSnapshot, String> {
    state
        .host
        .deny_control_request(&app, session_id)
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
fn kick_host_session(
    app: AppHandle,
    state: State<'_, AppState>,
    session_id: String,
) -> Result<host_manager::HostStatusSnapshot, String> {
    state
        .host
        .kick_session(&app, session_id)
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
fn kick_all_host_sessions(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<host_manager::HostStatusSnapshot, String> {
    state
        .host
        .kick_all_sessions(&app, None)
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
fn set_host_input_paused(
    app: AppHandle,
    state: State<'_, AppState>,
    paused: bool,
) -> Result<host_manager::HostStatusSnapshot, String> {
    state
        .host
        .set_input_paused(&app, paused)
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
async fn connect_signaling(
    app: AppHandle,
    state: State<'_, AppState>,
    params: ConnectParams,
) -> Result<(), String> {
    // Close any previous signaling socket first.
    {
        let mut guard = state.conn.lock().await;
        if let Some(prev) = guard.take() {
            prev.abort_handle.abort();
        }
    }

    let ws = tls::connect_ws(
        &params.server_url,
        params.cert_fingerprint.as_deref(),
        params.insecure_tls,
    )
    .await
    .map_err(|e| format!("{:#}", e))?;

    let (mut ws_sink, mut ws_rx) = ws.split();
    let (tx, mut rx) = mpsc::unbounded_channel::<SignalMessage>();

    tx.send(SignalMessage::ClientConnect {
        protocol_version: PROTOCOL_VERSION,
        device_id: params.device_id,
        password: params.password,
        client_name: params.client_name,
        client_platform: current_platform(),
        server_token: params.server_token.filter(|s| !s.trim().is_empty()),
        invite_token: params.invite_token.filter(|s| !s.trim().is_empty()),
        trust_token: params.trust_token.filter(|s| !s.trim().is_empty()),
        resume_token: params.resume_token.filter(|s| !s.trim().is_empty()),
        client_device_id: params.client_device_id.filter(|s| !s.trim().is_empty()),
    })
    .map_err(|e| e.to_string())?;

    let app_clone = app.clone();
    let conn_ref = Arc::clone(&state.conn);

    let join = tokio::spawn(async move {
        let writer = tokio::spawn(async move {
            while let Some(msg) = rx.recv().await {
                if let Ok(json) = serde_json::to_string(&msg) {
                    if ws_sink.send(Message::Text(json.into())).await.is_err() {
                        break;
                    }
                }
            }
        });

        let mut close_reason = "closed".to_string();
        while let Some(frame) = ws_rx.next().await {
            match frame {
                Ok(Message::Text(text)) => {
                    if let Ok(msg) = serde_json::from_str::<SignalMessage>(&text) {
                        let _ = app_clone.emit("signal-message", &msg);
                    }
                }
                Ok(Message::Close(_)) => {
                    close_reason = "server_closed".to_string();
                    break;
                }
                Ok(_) => {}
                Err(e) => {
                    close_reason = format!("read_error: {}", e);
                    break;
                }
            }
        }

        writer.abort();
        let mut guard = conn_ref.lock().await;
        *guard = None;
        let _ = app_clone.emit(
            "signal-closed",
            SignalClosedEvent {
                reason: close_reason,
            },
        );
    });

    let mut guard = state.conn.lock().await;
    *guard = Some(SignalingConn {
        tx,
        abort_handle: join.abort_handle(),
    });
    Ok(())
}

#[tauri::command]
async fn send_signal(state: State<'_, AppState>, msg: SignalMessage) -> Result<(), String> {
    let guard = state.conn.lock().await;
    let Some(conn) = guard.as_ref() else {
        return Err("信令连接未建立".to_string());
    };
    conn.tx.send(msg).map_err(|e| e.to_string())
}

#[tauri::command]
async fn disconnect_signaling(state: State<'_, AppState>) -> Result<(), String> {
    let mut guard = state.conn.lock().await;
    if let Some(prev) = guard.take() {
        prev.abort_handle.abort();
    }
    Ok(())
}

#[tauri::command]
async fn set_fullscreen(app: AppHandle, fullscreen: bool) -> Result<(), String> {
    #[cfg(not(target_os = "android"))]
    {
        if let Some(win) = app.get_webview_window("main") {
            win.set_fullscreen(fullscreen).map_err(|e| e.to_string())?;
        }
    }
    #[cfg(target_os = "android")]
    {
        let _ = (app, fullscreen);
    }
    Ok(())
}

#[tauri::command]
fn set_pc_input_capture(
    app: AppHandle,
    state: State<'_, AppState>,
    capture_system_keys: bool,
    lock_cursor: bool,
) -> Result<(), String> {
    state
        .input_capture
        .set_capture(&app, capture_system_keys, lock_cursor)
}

#[tauri::command]
async fn update_host_file_scope(
    app: AppHandle,
    state: State<'_, AppState>,
    receive_dir: String,
    shared_paths: Vec<String>,
) -> Result<host_manager::HostStatusSnapshot, String> {
    state
        .host
        .update_file_scope(&app, receive_dir, shared_paths)
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
async fn clear_host_session_history(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<host_manager::HostStatusSnapshot, String> {
    state
        .host
        .clear_session_history(&app)
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
async fn pick_native_folder(title: Option<String>) -> Result<Option<String>, String> {
    let title_str = title.unwrap_or_else(|| "选择文件夹".to_string());
    tokio::task::spawn_blocking(move || native_files::pick_folder_native(&title_str))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn pick_native_files(title: Option<String>) -> Result<Vec<String>, String> {
    let title_str = title.unwrap_or_else(|| "选择要共享的文件".to_string());
    tokio::task::spawn_blocking(move || native_files::pick_files_native(&title_str))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn open_local_folder(path: Option<String>) -> Result<(), String> {
    let p = path.unwrap_or_default();
    tokio::task::spawn_blocking(move || native_files::open_folder_in_os(&p))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
async fn check_client_download_conflict(
    state: State<'_, AppState>,
    file_name: String,
) -> Result<native_files::DownloadConflictCheck, String> {
    state
        .downloads
        .check_conflict(&file_name)
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
async fn begin_client_download(
    state: State<'_, AppState>,
    transfer_id: String,
    file_name: String,
    conflict_policy: String,
    resume_offset: Option<u64>,
) -> Result<native_files::BeginDownloadResult, String> {
    state
        .downloads
        .begin_download(
            transfer_id,
            file_name,
            &conflict_policy,
            resume_offset.unwrap_or(0),
        )
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
async fn write_client_download_chunk(
    state: State<'_, AppState>,
    transfer_id: String,
    offset: u64,
    data_b64: String,
) -> Result<u64, String> {
    state
        .downloads
        .write_chunk(&transfer_id, offset, &data_b64)
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
async fn finish_client_download(
    state: State<'_, AppState>,
    transfer_id: String,
    expected_sha256: Option<String>,
) -> Result<native_files::FinishedDownloadResult, String> {
    state
        .downloads
        .finish_download(&transfer_id, expected_sha256)
        .map_err(|e| format!("{:#}", e))
}

#[tauri::command]
async fn abort_client_download(
    state: State<'_, AppState>,
    transfer_id: String,
    delete_part: bool,
) -> Result<(), String> {
    state.downloads.abort_download(&transfer_id, delete_part);
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = rustls::crypto::ring::default_provider().install_default();

    // LINK-01 #3 & NOTIFY-01 #3: Forward deep-links (`litedesk://invite?...` / `litedesk://approval?sid=...`)
    // to an already-running LiteDesk desktop window when present, avoiding duplicate instances.
    let initial_deep_link = os_notify::extract_deep_link_from_args(std::env::args());
    if let Some(ref uri) = initial_deep_link {
        if os_notify::try_forward_to_running_instance(uri) {
            return;
        }
    }

    os_notify::write_current_client_pid();
    os_notify::register_litedesk_url_protocol();

    let app_state = AppState::default();
    if let Some(uri) = initial_deep_link {
        if let Ok(mut g) = app_state.pending_deep_link.lock() {
            *g = Some(uri);
        }
    }
    let host_for_setup = app_state.host.clone();
    let host_for_close = app_state.host.clone();
    let host_for_exit = app_state.host.clone();
    let capture_for_window = app_state.input_capture.clone();
    let capture_for_exit = app_state.input_capture.clone();
    let allow_exit_for_close = Arc::clone(&app_state.allow_exit);
    let allow_exit_for_tray = Arc::clone(&app_state.allow_exit);
    let pending_dl_for_setup = Arc::clone(&app_state.pending_deep_link);

    let app = tauri::Builder::default()
        .manage(app_state)
        .setup(move |app| {
            host_for_setup.start_background_watchers(app.handle().clone());

            // Poll deep-link inbox so secondary protocol launches focus the running window immediately.
            {
                let app_dl = app.handle().clone();
                let pending_dl = Arc::clone(&pending_dl_for_setup);
                let inbox_dir = os_notify::deep_link_inbox_dir();
                std::thread::Builder::new()
                    .name("litedesk-deeplink-watch".to_string())
                    .spawn(move || loop {
                        std::thread::sleep(std::time::Duration::from_millis(150));
                        let uris = os_notify::drain_deep_link_inbox(&inbox_dir);
                        for uri in uris {
                            restore_and_focus_main_window(&app_dl);
                            if let Ok(mut g) = pending_dl.lock() {
                                *g = Some(uri.clone());
                            }
                            let _ = app_dl.emit("deep-link-received", DeepLinkEvent { uri });
                        }
                    })
                    .ok();
            }

            // NOTIFY-01 #1, #3, #6: Native desktop system tray with status tooltip & instant open/stop controls.
            #[cfg(not(target_os = "android"))]
            {
                use tauri::menu::{Menu, MenuItem};
                use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

                if let (Ok(open_item), Ok(stop_all_item), Ok(quit_item)) = (
                    MenuItem::with_id(app, "tray_open", "打开 LiteDesk（查看请求与共享）", true, None::<&str>),
                    MenuItem::with_id(app, "tray_stop_all", "🛑 停止全部远程连接", true, None::<&str>),
                    MenuItem::with_id(app, "tray_quit", "退出 LiteDesk", true, None::<&str>),
                ) {
                    if let Ok(menu) = Menu::with_items(app, &[&open_item, &stop_all_item, &quit_item]) {
                        let host_tray_menu = host_for_setup.clone();
                        let host_tray_click = host_for_setup.clone();
                        let allow_exit_tray = Arc::clone(&allow_exit_for_tray);
                        let mut builder = TrayIconBuilder::with_id("litedesk-tray")
                            .menu(&menu)
                            .tooltip("LiteDesk 远程控制")
                            .show_menu_on_left_click(false)
                            .on_menu_event(move |app_h, event| match event.id.as_ref() {
                                "tray_open" => {
                                    restore_and_focus_main_window(app_h);
                                    if let Some(sid) = host_tray_menu.latest_pending_session_id() {
                                        let _ = app_h.emit("host-focus-approval", sid);
                                    }
                                }
                                "tray_stop_all" => {
                                    let _ = host_tray_menu.kick_all_sessions(
                                        app_h,
                                        Some("host_stopped_all".to_string()),
                                    );
                                }
                                "tray_quit" => {
                                    allow_exit_tray.store(true, Ordering::Release);
                                    app_h.exit(0);
                                }
                                _ => {}
                            })
                            .on_tray_icon_event(move |tray, event| {
                                if let TrayIconEvent::Click {
                                    button: MouseButton::Left,
                                    button_state: MouseButtonState::Up,
                                    ..
                                } = event
                                {
                                    let app_h = tray.app_handle();
                                    restore_and_focus_main_window(app_h);
                                    if let Some(sid) = host_tray_click.latest_pending_session_id() {
                                        let _ = app_h.emit("host-focus-approval", sid);
                                    }
                                }
                            });
                        if let Some(icon) = app.default_window_icon() {
                            builder = builder.icon(icon.clone());
                        }
                        let _ = builder.build(app);
                    }
                }
            }
            Ok(())
        })
        .on_window_event(move |window, event| {
            #[cfg(not(target_os = "android"))]
            match event {
                tauri::WindowEvent::Focused(focused) => {
                    capture_for_window.on_window_focus_changed(*focused);
                }
                tauri::WindowEvent::CloseRequested { api, .. } => {
                    capture_for_window.on_window_focus_changed(false);
                    if !allow_exit_for_close.load(Ordering::Acquire)
                        && host_for_close.should_minimize_to_tray()
                    {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                }
                tauri::WindowEvent::Destroyed => {
                    capture_for_window.shutdown();
                }
                _ => {}
            }
            #[cfg(target_os = "android")]
            let _ = (window, event);
        })
        .invoke_handler(tauri::generate_handler![
            get_platform,
            get_app_version,
            take_pending_deep_link,
            show_main_window,
            check_pc_update,
            download_pc_update,
            install_pc_update,
            get_host_config,
            save_host_config,
            get_host_status,
            start_host,
            stop_host,
            generate_host_password,
            set_host_input_policy,
            approve_host_session,
            reject_host_session,
            update_host_session_permissions,
            deny_host_control_request,
            kick_host_session,
            kick_all_host_sessions,
            set_host_input_paused,
            create_host_invite,
            revoke_host_invite,
            trust_active_host_session,
            rename_trusted_device,
            update_trusted_device_policy,
            remove_trusted_device,
            update_host_file_scope,
            clear_host_session_history,
            pick_native_folder,
            pick_native_files,
            open_local_folder,
            check_client_download_conflict,
            begin_client_download,
            write_client_download_chunk,
            finish_client_download,
            abort_client_download,
            get_storage_security_info,
            save_secure_secret,
            load_secure_secret,
            delete_secure_secret,
            connect_signaling,
            send_signal,
            disconnect_signaling,
            set_fullscreen,
            set_pc_input_capture,
        ])
        .build(tauri::generate_context!())
        .expect("error while building LiteDesk Tauri application");

    app.run(move |_handle, event| {
        if let tauri::RunEvent::Exit = event {
            capture_for_exit.shutdown();
            os_notify::clear_current_client_pid();
            host_for_exit.on_app_exit();
        }
    });
}

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::Arc;

use browser_core::{
    is_win_i686_binary, serve_local_api, AppState, CreateProfileInput, Database, ExtensionEntry,
    GeoIpInfo, ProfileRecord, ProfileView, ProxyConfig, StartProfileResult, UpdateProfileInput,
    DEFAULT_API_ADDR,
};
use serde_json::Value;
use tauri::{Manager, RunEvent, State};

type CmdResult<T> = Result<T, String>;

fn err_str(e: impl std::fmt::Display) -> String {
    e.to_string()
}

#[tauri::command]
async fn list_profiles(state: State<'_, AppState>, query: Option<String>) -> CmdResult<Vec<ProfileView>> {
    state
        .list_profiles_with_status(query.as_deref())
        .await
        .map_err(err_str)
}

#[tauri::command]
fn create_profile(state: State<'_, AppState>, input: CreateProfileInput) -> CmdResult<ProfileRecord> {
    state.create_profile(input).map_err(err_str)
}

#[tauri::command]
fn update_profile(
    state: State<'_, AppState>,
    id: String,
    input: UpdateProfileInput,
) -> CmdResult<ProfileRecord> {
    state.update_profile(&id, input).map_err(err_str)
}

#[tauri::command]
fn clone_profile(state: State<'_, AppState>, id: String) -> CmdResult<ProfileRecord> {
    state.clone_profile(&id).map_err(err_str)
}

#[tauri::command]
async fn delete_profile(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.delete_profile(&id).await.map_err(err_str)
}

#[tauri::command]
async fn start_profile(state: State<'_, AppState>, id: String) -> CmdResult<StartProfileResult> {
    state.start_profile(&id).await.map_err(err_str)
}

#[tauri::command]
async fn stop_profile(state: State<'_, AppState>, id: String) -> CmdResult<()> {
    state.stop_profile(&id).await.map_err(err_str)
}

#[tauri::command]
async fn test_proxy(state: State<'_, AppState>, proxy: ProxyConfig) -> CmdResult<GeoIpInfo> {
    state.test_proxy(&proxy).await.map_err(err_str)
}

#[tauri::command]
fn get_profile_config(state: State<'_, AppState>, id: String) -> CmdResult<Value> {
    state.get_profile_config(&id).map_err(err_str)
}

#[tauri::command]
fn update_profile_config(state: State<'_, AppState>, id: String, config: Value) -> CmdResult<()> {
    state.update_profile_config(&id, &config).map_err(err_str)
}

#[tauri::command]
fn import_cookies(state: State<'_, AppState>, id: String, cookies: Value) -> CmdResult<usize> {
    state.import_cookies(&id, &cookies).map_err(err_str)
}

#[tauri::command]
fn export_cookies(state: State<'_, AppState>, id: String) -> CmdResult<Value> {
    state.export_cookies(&id).map_err(err_str)
}

#[tauri::command]
fn list_extensions(state: State<'_, AppState>, id: String) -> CmdResult<Vec<ExtensionEntry>> {
    state.list_extensions(&id).map_err(err_str)
}

#[tauri::command]
fn install_extension(
    state: State<'_, AppState>,
    id: String,
    source_path: String,
) -> CmdResult<ExtensionEntry> {
    state
        .install_extension(&id, &PathBuf::from(source_path))
        .map_err(err_str)
}

#[tauri::command]
fn get_settings(state: State<'_, AppState>) -> CmdResult<Value> {
    let bin = state.browser_binary();
    Ok(serde_json::json!({
        "browser_binary": bin.display().to_string(),
        "binary_exists": bin.is_file(),
        "is_i686_warning": is_win_i686_binary(&bin),
        "profiles_dir": state.profiles_dir.display().to_string(),
        "api_bind_addr": state.api_bind_addr,
    }))
}

#[tauri::command]
fn set_browser_binary(state: State<'_, AppState>, path: String) -> CmdResult<()> {
    state.set_browser_binary(&path).map_err(err_str)
}

fn is_dir_writable(dir: &std::path::Path) -> bool {
    let probe = dir.join(".write_probe.tmp");
    match std::fs::write(&probe, b"ok") {
        Ok(()) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn resolve_app_base_dir() -> PathBuf {
    // 1. In `cargo tauri dev` (cwd = src-tauri), always use the workspace root so file watcher
    //    never restarts the app when Firefox writes cache/cookie files.
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if cwd.file_name().and_then(|n| n.to_str()) == Some("src-tauri") {
        if let Some(parent) = cwd.parent() {
            if parent.join("Cargo.toml").is_file() {
                return parent.to_path_buf();
            }
        }
    }

    // 2. For portable `.exe` next to data.db / camoufox / Cargo.toml, use the exe's directory
    //    (works even when launched from a shortcut or another working directory).
    if let Ok(exe_path) = std::env::current_exe() {
        if let Some(exe_dir) = exe_path.parent() {
            let looks_portable = exe_dir.join("data.db").is_file()
                || exe_dir.join("profiles").is_dir()
                || exe_dir.join("Cargo.toml").is_file();
            if looks_portable && is_dir_writable(exe_dir) {
                return exe_dir.to_path_buf();
            }
            // If installed under a writable folder (e.g. portable copy), keep data beside exe;
            // otherwise (e.g. Program Files) fall back to %LOCALAPPDATA%\IsolatedBrowserManager.
            let under_program_files = exe_dir
                .to_string_lossy()
                .to_ascii_lowercase()
                .contains("program files");
            if !under_program_files && is_dir_writable(exe_dir) {
                return exe_dir.to_path_buf();
            }
        }
    }

    // 3. Fallback for MSI/NSIS installs under Program Files
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let dir = PathBuf::from(local_app_data).join("IsolatedBrowserManager");
        let _ = std::fs::create_dir_all(&dir);
        return dir;
    }

    cwd
}

fn detect_default_camoufox(base_dir: &PathBuf) -> PathBuf {
    let candidates = [
        base_dir.join("camoufox").join("camoufox.exe"),
        base_dir.parent().map(|p| p.join("camoufox").join("camoufox.exe")).unwrap_or_default(),
    ];
    for c in &candidates {
        if c.is_file() {
            return c.clone();
        }
    }
    // Prefer any x86_64 folder over i686 if present next to base_dir or its parent
    let mut search_roots = vec![base_dir.clone()];
    if let Some(p) = base_dir.parent() {
        search_roots.push(p.to_path_buf());
    }
    let mut fallback: Option<PathBuf> = None;
    for root in search_roots {
        if let Ok(entries) = std::fs::read_dir(&root) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                    if name.starts_with("camoufox") {
                        let exe = p.join("camoufox.exe");
                        if exe.is_file() {
                            if name.contains("x86_64") {
                                return exe;
                            }
                            if fallback.is_none() {
                                fallback = Some(exe);
                            }
                        }
                    }
                }
            }
        }
    }
    fallback.unwrap_or_else(|| base_dir.join("camoufox").join("camoufox.exe"))
}

fn main() {
    let base_dir = resolve_app_base_dir();
    let db_path = base_dir.join("data.db");
    let profiles_dir = base_dir.join("profiles");
    let default_camoufox = detect_default_camoufox(&base_dir);

    let db = Arc::new(Database::open(&db_path).expect("failed to open SQLite data.db"));
    let app_state = AppState::new(
        db,
        profiles_dir,
        default_camoufox,
        DEFAULT_API_ADDR.to_string(),
    )
    .expect("failed to initialize AppState");

    let api_state = app_state.clone();
    let app = tauri::Builder::default()
        .manage(app_state)
        .setup(move |_app| {
            let state_for_api = api_state.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(err) = serve_local_api(state_for_api, DEFAULT_API_ADDR).await {
                    eprintln!("[local-api] server error on {DEFAULT_API_ADDR}: {err}");
                }
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_profiles,
            create_profile,
            update_profile,
            clone_profile,
            delete_profile,
            start_profile,
            stop_profile,
            test_proxy,
            get_profile_config,
            update_profile_config,
            import_cookies,
            export_cookies,
            list_extensions,
            install_extension,
            get_settings,
            set_browser_binary,
        ])
        .build(tauri::generate_context!())
        .expect("error while building Tauri application");

    // Graceful shutdown: stop all running browser processes (Job Objects) & local proxy forwarders
    app.run(|handle, event| {
        if matches!(event, RunEvent::ExitRequested { .. } | RunEvent::Exit) {
            let state = handle.state::<AppState>().inner().clone();
            tauri::async_runtime::block_on(async move {
                state.shutdown_all().await;
            });
        }
    });
}

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Map, Value};
use tokio::process::{Child, Command};

use crate::error::{CoreError, CoreResult};
use crate::hardening::{generate_user_js, write_user_js};
use crate::job_object::JobObject;
use crate::models::{GeoInfo, LocalProxyEndpoint, ProfileConfig, ProxyConfig};
use crate::proxy_checker::verify_proxy;
use crate::proxy_forwarder::ProxyForwarder;

/// Maximum length per `CAMOU_CONFIG_<N>` environment variable chunk on Windows.
pub const CAMOU_CONFIG_CHUNK_LEN: usize = 2000;

pub struct LaunchOptions {
    pub browser_binary: PathBuf,
    pub profile_dir: PathBuf,
    pub config: ProfileConfig,
    /// Optional upstream proxy to verify before launch (pre-launch kill-switch).
    pub upstream_proxy: Option<ProxyConfig>,
    /// Optional loopback/auth-free proxy endpoint written into `user.js`.
    pub local_proxy: Option<LocalProxyEndpoint>,
    /// Timeout for pre-launch proxy verification.
    pub proxy_timeout: Duration,
    /// Optional environment variable name used by a custom Firefox build for its JSON config path.
    pub config_env_var: Option<String>,
}

pub struct RunningProfile {
    pub profile_id: uuid::Uuid,
    pub pid: u32,
    pub resolved_geo: Option<GeoInfo>,
    pub user_js_path: PathBuf,
    child: Child,
    job: JobObject,
    forwarder: Option<ProxyForwarder>,
}

impl RunningProfile {
    /// Returns the local loopback proxy port if a forwarder is attached.
    pub fn local_proxy_port(&self) -> Option<u16> {
        self.forwarder.as_ref().map(|f| f.port())
    }

    /// Terminates the entire browser process tree cleanly via Windows Job Object,
    /// waits for the root process to exit so SQLite cookies/storage locks are released,
    /// and shuts down the local proxy forwarder (if running).
    pub async fn stop(mut self) -> CoreResult<()> {
        let _ = self.job.terminate(0);
        let _ = self.child.kill().await;
        let _ = self.child.wait().await;
        if let Some(fwd) = self.forwarder.take() {
            fwd.stop().await;
        }
        Ok(())
    }

    pub fn try_wait(&mut self) -> CoreResult<Option<std::process::ExitStatus>> {
        Ok(self.child.try_wait()?)
    }

    /// Returns true if any process in the browser's Windows Job Object is still alive.
    /// Correctly stays true even after Firefox/Camoufox's launcher stub exits with code 0.
    pub fn is_alive(&mut self) -> bool {
        if let Ok(active) = self.job.active_processes() {
            return active > 0;
        }
        matches!(self.child.try_wait(), Ok(None))
    }
}

/// Splits a UTF-8 string into chunks of at most `max_chars` characters so environment
/// variables stay well below Windows command/environment size limits.
pub fn split_env_chunks(value: &str, max_chars: usize) -> Vec<String> {
    if max_chars == 0 || value.is_empty() {
        return Vec::new();
    }
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut count = 0usize;
    for ch in value.chars() {
        if count >= max_chars {
            chunks.push(current);
            current = String::new();
            count = 0;
        }
        current.push(ch);
        count += 1;
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

/// Converts our structured `profile_config.json` (or already-flat Camoufox config JSON)
/// into the flat property map defined in Camoufox's `properties.json`.
pub fn merge_camou_config(
    static_config_json: &Value,
    geo: Option<&GeoInfo>,
    _humanize: bool,
) -> Value {
    let mut map = Map::new();

    if let Some(obj) = static_config_json.as_object() {
        // 1. Copy any already-flat Camoufox property keys directly
        for (k, v) in obj {
            if k.contains('.') || k.contains(':') {
                map.insert(k.clone(), v.clone());
            }
        }

        // 2. Map our structured `ProfileConfig` schema into Camoufox `properties.json` keys
        if let Some(ua) = obj.get("user_agent").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
            map.insert("navigator.userAgent".into(), Value::String(ua.to_string()));
            map.insert("headers.User-Agent".into(), Value::String(ua.to_string()));
            map.insert("navigator.platform".into(), Value::String("Win32".into()));
            map.insert(
                "navigator.oscpu".into(),
                Value::String("Windows NT 10.0; Win64; x64".into()),
            );
        }

        if let Some(screen) = obj.get("screen").and_then(|v| v.as_object()) {
            if let Some(v) = screen.get("width") {
                map.insert("screen.width".into(), v.clone());
            }
            if let Some(v) = screen.get("height") {
                map.insert("screen.height".into(), v.clone());
            }
            if let Some(v) = screen.get("avail_width") {
                map.insert("screen.availWidth".into(), v.clone());
            }
            if let Some(v) = screen.get("avail_height") {
                map.insert("screen.availHeight".into(), v.clone());
            }
            if let Some(v) = screen.get("color_depth") {
                map.insert("screen.colorDepth".into(), v.clone());
                map.insert("screen.pixelDepth".into(), v.clone());
            }
            if let Some(v) = screen.get("device_pixel_ratio") {
                map.insert("window.devicePixelRatio".into(), v.clone());
            }
        }

        if let Some(hw) = obj.get("hardware").and_then(|v| v.as_object()) {
            if let Some(v) = hw.get("hardware_concurrency") {
                map.insert("navigator.hardwareConcurrency".into(), v.clone());
            }
        }

        if let Some(gfx) = obj.get("graphics").and_then(|v| v.as_object()) {
            if let Some(v) = gfx.get("webgl_vendor").filter(|x| x.as_str().map(|s| !s.is_empty()).unwrap_or(false)) {
                map.insert("webGl:vendor".into(), v.clone());
            }
            if let Some(v) = gfx.get("webgl_renderer").filter(|x| x.as_str().map(|s| !s.is_empty()).unwrap_or(false)) {
                map.insert("webGl:renderer".into(), v.clone());
            }
        }

        if let Some(loc) = obj.get("locale").and_then(|v| v.as_object()) {
            if let Some(tz) = loc.get("timezone").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                map.insert("timezone".into(), Value::String(tz.to_string()));
            }
            if let Some(lang) = loc.get("accept_language").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
                map.insert("headers.Accept-Language".into(), Value::String(lang.to_string()));
                if let Some(first) = lang.split(',').next() {
                    let primary = first.split(';').next().unwrap_or(first).trim();
                    if !primary.is_empty() {
                        map.insert("navigator.language".into(), Value::String(primary.to_string()));
                        if let Some((l, r)) = primary.split_once('-') {
                            map.insert("locale:language".into(), Value::String(l.to_string()));
                            map.insert("locale:region".into(), Value::String(r.to_string()));
                        }
                    }
                }
            }
            if let Some(geo_obj) = loc.get("geolocation").and_then(|v| v.as_object()) {
                if let Some(v) = geo_obj.get("latitude") {
                    map.insert("geolocation:latitude".into(), v.clone());
                }
                if let Some(v) = geo_obj.get("longitude") {
                    map.insert("geolocation:longitude".into(), v.clone());
                }
                if let Some(v) = geo_obj.get("accuracy_meters") {
                    map.insert("geolocation:accuracy".into(), v.clone());
                }
            }
        }
    }

    // 3. Dynamic proxy-resolved Geo overrides take precedence
    if let Some(g) = geo {
        map.insert("timezone".into(), Value::String(g.timezone.clone()));
        map.insert("geolocation:latitude".into(), serde_json::json!(g.latitude));
        map.insert("geolocation:longitude".into(), serde_json::json!(g.longitude));
        map.insert("webrtc:ipv4".into(), Value::String(g.ip.clone()));
        map.insert("headers.Accept-Language".into(), Value::String(g.accept_language.clone()));
        if let Some(first) = g.accept_language.split(',').next() {
            let primary = first.split(';').next().unwrap_or(first).trim();
            if !primary.is_empty() {
                map.insert("navigator.language".into(), Value::String(primary.to_string()));
                if let Some((l, r)) = primary.split_once('-') {
                    map.insert("locale:language".into(), Value::String(l.to_string()));
                    map.insert("locale:region".into(), Value::String(r.to_string()));
                }
            }
        }
    }

    // Note: `humanize` was removed in Camoufox 159.0-beta.35+, so we intentionally
    // avoid passing removed keys that newer Camoufox builds reject/ignore.
    Value::Object(map)
}

/// Checks whether a browser binary path looks like the 32-bit `win.i686` build.
pub fn is_win_i686_binary(path: &Path) -> bool {
    path.to_string_lossy().to_ascii_lowercase().contains("win.i686")
}

/// Launches Camoufox with:
/// - `user.js` generated via `generate_user_js` (preferring `local_proxy_port` if active).
/// - Merged static + dynamic JSON config split into `CAMOU_CONFIG_1`, `CAMOU_CONFIG_2`, ... (<= 2000 chars each).
/// - `-profile <profile_dir> -no-remote` and `TZ` synced from `geo` (or static config fallback).
/// - Attached Windows Job Object (`KILL_ON_JOB_CLOSE`) and optional `ProxyForwarder` lifecycle handle.
#[allow(clippy::too_many_arguments)]
pub async fn launch_camoufox(
    camoufox_exe: &Path,
    profile_dir: &Path,
    static_config_json: &Value,
    geo: Option<&GeoInfo>,
    humanize: bool,
    local_proxy_port: Option<u16>,
    proxy_cfg: Option<&ProxyConfig>,
    forwarder: Option<ProxyForwarder>,
) -> CoreResult<RunningProfile> {
    if !camoufox_exe.is_file() {
        return Err(CoreError::BinaryNotFound(camoufox_exe.display().to_string()));
    }

    let user_js_path = generate_user_js(profile_dir, local_proxy_port, proxy_cfg, geo)?;

    let merged = merge_camou_config(static_config_json, geo, humanize);
    let merged_str = serde_json::to_string(&merged)?;
    let chunks = split_env_chunks(&merged_str, CAMOU_CONFIG_CHUNK_LEN);

    let tz = geo
        .map(|g| g.timezone.as_str())
        .or_else(|| merged.get("timezone").and_then(|v| v.as_str()))
        .unwrap_or("UTC");

    // Remove stale lock files if previous launch crashed
    let _ = fs::remove_file(profile_dir.join("parent.lock"));
    let _ = fs::remove_file(profile_dir.join(".startup-incomplete"));

    let mut cmd = Command::new(camoufox_exe);
    if let Some(parent) = camoufox_exe.parent() {
        cmd.current_dir(parent);
    }
    cmd.arg("-profile")
        .arg(profile_dir)
        .arg("-no-remote")
        .env("MOZ_CRASHREPORTER_DISABLE", "1")
        .env("MOZ_NO_REMOTE", "1")
        .env("MOZ_DISABLE_LAUNCHER", "1")
        .env("TZ", tz)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    if let Some(port) = static_config_json
        .get("remote_debug_port")
        .and_then(|v| v.as_u64())
        .filter(|&p| p > 0 && p <= 65535)
    {
        cmd.arg(format!("--remote-debugging-port={port}"));
    }

    for (idx, chunk) in chunks.iter().enumerate() {
        cmd.env(format!("CAMOU_CONFIG_{}", idx + 1), chunk);
    }

    let mut child = cmd.spawn()?;
    let pid = child.id().unwrap_or(0);

    let job = JobObject::new()?;
    if pid != 0 {
        if let Err(err) = job.assign_pid(pid) {
            let _ = child.kill().await;
            return Err(err);
        }
    }

    // Startup health check: check live processes inside the Windows Job Object
    // (NOT just child.try_wait(), because Firefox/Camoufox launcher stubs exit with 0
    // right after spawning the real browser process tree inside the same Job).
    tokio::time::sleep(Duration::from_millis(1800)).await;
    let active = job.active_processes().unwrap_or(0);
    if active == 0 {
        if let Ok(Some(status)) = child.try_wait() {
            if let Some(fwd) = forwarder {
                fwd.stop().await;
            }
            let code_hex = status
                .code()
                .map(|c| format!("{c} (0x{:08X})", c as u32))
                .unwrap_or_else(|| "unknown".into());
            let arch_hint = if is_win_i686_binary(camoufox_exe) {
                " Bạn đang dùng bản 32-bit (win.i686) — hãy tải bản 64-bit camoufox-*-win.x86_64.zip để chạy ổn định trên Windows 64-bit."
            } else {
                ""
            };
            return Err(CoreError::JobObject(format!(
                "Trình duyệt đã thoát ngay khi khởi chạy (mã thoát: {code_hex}).{arch_hint}"
            )));
        }
    }

    let profile_id = static_config_json
        .get("profile_id")
        .and_then(|v| v.as_str())
        .and_then(|s| uuid::Uuid::parse_str(s).ok())
        .unwrap_or_else(uuid::Uuid::nil);

    Ok(RunningProfile {
        profile_id,
        pid,
        resolved_geo: geo.cloned(),
        user_js_path,
        child,
        job,
        forwarder,
    })
}

/// Persists `profile_config.json` once if missing, or reads the existing static config.
pub fn ensure_profile_config(profile_dir: &Path, initial: &ProfileConfig) -> CoreResult<ProfileConfig> {
    fs::create_dir_all(profile_dir)?;
    let cfg_path = profile_dir.join("profile_config.json");
    if cfg_path.exists() {
        let raw = fs::read_to_string(&cfg_path)?;
        return Ok(serde_json::from_str(&raw)?);
    }
    let tmp = profile_dir.join("profile_config.json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(initial)?)?;
    fs::rename(&tmp, &cfg_path)?;
    Ok(initial.clone())
}

/// Launches an isolated Firefox/Camoufox instance for the given profile:
/// 1. Validates browser binary exists.
/// 2. Runs pre-launch proxy verification (kill-switch) when `upstream_proxy` is set.
/// 3. Persists static `profile_config.json` and writes hardened `user.js`.
/// 4. Spawns `-profile <dir> -no-remote` with clean environment variables.
/// 5. Assigns the spawned PID to a Windows Job Object (`KILL_ON_JOB_CLOSE`).
pub async fn launch_profile(opts: LaunchOptions) -> CoreResult<RunningProfile> {
    if !opts.browser_binary.is_file() {
        return Err(CoreError::BinaryNotFound(
            opts.browser_binary.display().to_string(),
        ));
    }

    // 1. Pre-launch proxy kill-switch + Geo/Timezone/Locale lookup
    let resolved_geo = match &opts.upstream_proxy {
        Some(proxy_cfg) => Some(verify_proxy(proxy_cfg, opts.proxy_timeout).await?),
        None => None,
    };

    // 2. Ensure static profile config & hardened user.js
    let static_cfg = ensure_profile_config(&opts.profile_dir, &opts.config)?;
    let user_js_path = write_user_js(
        &opts.profile_dir,
        &static_cfg,
        opts.local_proxy.as_ref(),
        resolved_geo.as_ref(),
    )?;

    // 3. Build isolated launch command
    let mut cmd = Command::new(&opts.browser_binary);
    cmd.arg("-profile")
        .arg(&opts.profile_dir)
        .arg("-no-remote")
        .env("MOZ_CRASHREPORTER_DISABLE", "1")
        .env("MOZ_NO_REMOTE", "1")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    // Sync timezone from resolved proxy or static profile config
    let tz = resolved_geo
        .as_ref()
        .map(|g| g.timezone.as_str())
        .unwrap_or(static_cfg.locale.timezone.as_str());
    cmd.env("TZ", tz);

    if let Some(env_key) = &opts.config_env_var {
        let cfg_path = opts.profile_dir.join("profile_config.json");
        cmd.env(env_key, cfg_path);
    }

    if let Some(port) = static_cfg.remote_debug_port {
        cmd.arg(format!("--remote-debugging-port={port}"));
    }

    let mut child = cmd.spawn()?;
    let pid = child.id().unwrap_or(0);

    // 4. Attach to Windows Job Object so no child process lingers after Stop / app exit
    let job = JobObject::new()?;
    if pid != 0 {
        if let Err(err) = job.assign_pid(pid) {
            let _ = child.kill().await;
            return Err(err);
        }
    }

    Ok(RunningProfile {
        profile_id: static_cfg.profile_id,
        pid,
        resolved_geo,
        user_js_path,
        child,
        job,
        forwarder: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_long_config_into_2000_char_chunks() {
        let payload = "a".repeat(4505);
        let chunks = split_env_chunks(&payload, CAMOU_CONFIG_CHUNK_LEN);
        assert_eq!(chunks.len(), 3);
        assert_eq!(chunks[0].len(), 2000);
        assert_eq!(chunks[1].len(), 2000);
        assert_eq!(chunks[2].len(), 505);
        assert_eq!(chunks.concat(), payload);
    }

    #[test]
    fn merges_geo_and_humanize_fields() {
        let base = serde_json::json!({
            "navigator.hardwareConcurrency": 8,
            "screen.width": 1920
        });
        let geo = GeoInfo {
            ip: "198.51.100.42".into(),
            country_code: "US".into(),
            timezone: "America/New_York".into(),
            accept_language: "en-US,en;q=0.9".into(),
            latitude: 40.7128,
            longitude: -74.0060,
        };
        let merged = merge_camou_config(&base, Some(&geo), true);
        assert_eq!(merged["timezone"], "America/New_York");
        assert_eq!(merged["webrtc:ipv4"], "198.51.100.42");
        assert_eq!(merged["geolocation:latitude"], 40.7128);
        assert_eq!(merged["geolocation:longitude"], -74.0060);
        assert_eq!(merged["navigator.hardwareConcurrency"], 8);
        assert_eq!(merged["screen.width"], 1920);
        assert!(merged.get("humanize").is_none());
    }

    #[test]
    fn maps_nested_profile_config_to_camoufox_properties() {
        let nested = serde_json::json!({
            "user_agent": "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:159.0) Gecko/20100101 Firefox/159.0",
            "screen": { "width": 1600, "height": 900, "avail_width": 1600, "avail_height": 860, "color_depth": 24, "device_pixel_ratio": 1.0 },
            "hardware": { "hardware_concurrency": 12 },
            "graphics": { "webgl_vendor": "Google Inc. (NVIDIA)", "webgl_renderer": "ANGLE (NVIDIA, GTX 1660, D3D11)" },
            "locale": { "timezone": "Asia/Ho_Chi_Minh", "accept_language": "vi-VN,vi;q=0.9", "geolocation": { "latitude": 10.8, "longitude": 106.6, "accuracy_meters": 50 } }
        });
        let flat = merge_camou_config(&nested, None, false);
        assert_eq!(flat["navigator.hardwareConcurrency"], 12);
        assert_eq!(flat["screen.width"], 1600);
        assert_eq!(flat["webGl:vendor"], "Google Inc. (NVIDIA)");
        assert_eq!(flat["locale:language"], "vi");
        assert_eq!(flat["locale:region"], "VN");
        assert_eq!(flat["geolocation:accuracy"], 50);
    }
}

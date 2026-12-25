use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::Mutex;

use crate::db::{profile_dir_for, CreateProfileInput, Database, ProfileRecord, UpdateProfileInput};
use crate::error::{CoreError, CoreResult};
use crate::launcher::{launch_camoufox, RunningProfile};
use crate::models::ProxyConfig;
use crate::proxy_checker::{verify_proxy_and_get_geo, GeoIpInfo};
use crate::proxy_forwarder::start_proxy_forwarder;

const SETTING_BROWSER_BINARY: &str = "browser_binary";

#[derive(Debug, Clone, Serialize)]
pub struct ProfileView {
    #[serde(flatten)]
    pub record: ProfileRecord,
    pub status: String,
    pub pid: Option<u32>,
    pub local_proxy_port: Option<u16>,
    pub resolved_ip: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct StartProfileResult {
    pub id: String,
    pub status: String,
    pub pid: u32,
    pub local_proxy_port: Option<u16>,
    pub resolved_ip: Option<String>,
    pub country_code: Option<String>,
    pub timezone: Option<String>,
    pub user_js_path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExtensionEntry {
    pub filename: String,
    pub size_bytes: u64,
}

/// Shared application state coordinating SQLite metadata, active browser processes,
/// local proxy forwarders, and graceful shutdown.
#[derive(Clone)]
pub struct AppState {
    pub db: Arc<Database>,
    pub profiles_dir: PathBuf,
    pub api_bind_addr: String,
    default_browser_binary: PathBuf,
    running: Arc<Mutex<HashMap<String, RunningProfile>>>,
}

impl AppState {
    pub fn new(
        db: Arc<Database>,
        profiles_dir: PathBuf,
        default_browser_binary: PathBuf,
        api_bind_addr: String,
    ) -> CoreResult<Self> {
        fs::create_dir_all(&profiles_dir)?;
        Ok(Self {
            db,
            profiles_dir,
            api_bind_addr,
            default_browser_binary,
            running: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub fn browser_binary(&self) -> PathBuf {
        self.db
            .get_setting(SETTING_BROWSER_BINARY)
            .ok()
            .flatten()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| self.default_browser_binary.clone())
    }

    pub fn set_browser_binary(&self, path: &str) -> CoreResult<()> {
        self.db.set_setting(SETTING_BROWSER_BINARY, path.trim())
    }

    /// Removes entries whose browser Job Object no longer has any active process.
    async fn prune_exited(&self) {
        let mut map = self.running.lock().await;
        let exited: Vec<String> = map
            .iter_mut()
            .filter_map(|(id, rp)| if rp.is_alive() { None } else { Some(id.clone()) })
            .collect();
        for id in exited {
            if let Some(rp) = map.remove(&id) {
                let _ = rp.stop().await;
            }
        }
    }

    pub async fn list_profiles_with_status(&self, query: Option<&str>) -> CoreResult<Vec<ProfileView>> {
        self.prune_exited().await;
        let records = self.db.list_profiles(query)?;
        let map = self.running.lock().await;
        Ok(records
            .into_iter()
            .map(|rec| {
                if let Some(rp) = map.get(&rec.id) {
                    ProfileView {
                        status: "running".into(),
                        pid: Some(rp.pid),
                        local_proxy_port: rp.local_proxy_port(),
                        resolved_ip: rp.resolved_geo.as_ref().map(|g| g.ip.clone()),
                        record: rec,
                    }
                } else {
                    ProfileView {
                        status: "stopped".into(),
                        pid: None,
                        local_proxy_port: None,
                        resolved_ip: None,
                        record: rec,
                    }
                }
            })
            .collect())
    }

    pub fn create_profile(&self, input: CreateProfileInput) -> CoreResult<ProfileRecord> {
        self.db.create_profile(&self.profiles_dir, input)
    }

    pub fn update_profile(&self, id: &str, input: UpdateProfileInput) -> CoreResult<ProfileRecord> {
        self.db.update_profile(id, input)
    }

    pub fn clone_profile(&self, id: &str) -> CoreResult<ProfileRecord> {
        self.db.clone_profile(&self.profiles_dir, id)
    }

    pub async fn delete_profile(&self, id: &str) -> CoreResult<()> {
        if self.running.lock().await.contains_key(id) {
            self.stop_profile(id).await?;
        }
        self.db.delete_profile(&self.profiles_dir, id)
    }

    pub async fn test_proxy(&self, proxy: &ProxyConfig) -> CoreResult<GeoIpInfo> {
        verify_proxy_and_get_geo(proxy).await
    }

    /// Executes the full safe launch sequence:
    /// 1. Prevent duplicate launch (avoids SQLite Cookie DB lock).
    /// 2. Pre-launch Proxy Kill-Switch (`verify_proxy_and_get_geo`).
    /// 3. Start local loopback `ProxyForwarder` if proxy is set.
    /// 4. Load static `profile_config.json`.
    /// 5. Generate `user.js`, merge config & launch Camoufox inside Windows Job Object.
    pub async fn start_profile(&self, id: &str) -> CoreResult<StartProfileResult> {
        self.prune_exited().await;

        {
            let map = self.running.lock().await;
            if map.contains_key(id) {
                return Err(CoreError::AlreadyRunning(format!(
                    "Profile '{id}' đang chạy — không thể mở trùng."
                )));
            }
        }

        let rec = self.db.get_profile(id)?;
        let exe = self.browser_binary();
        if !exe.is_file() {
            return Err(CoreError::BinaryNotFound(format!(
                "Không tìm thấy file thực thi trình duyệt: {}. Hãy cấu hình đường dẫn camoufox.exe trong Settings.",
                exe.display()
            )));
        }

        // 2. Kill-Switch proxy verification
        let geo = match &rec.proxy {
            Some(proxy_cfg) => match verify_proxy_and_get_geo(proxy_cfg).await {
                Ok(g) => {
                    let _ = self.db.set_country_code(id, &g.country_code);
                    Some(g)
                }
                Err(err) => {
                    return Err(CoreError::ProxyCheck(format!(
                        "{err} — Đã hủy mở trình duyệt để bảo vệ IP."
                    )));
                }
            },
            None => None,
        };

        // 3. Start local proxy forwarder when upstream proxy exists
        let forwarder = match &rec.proxy {
            Some(proxy_cfg) => Some(start_proxy_forwarder(proxy_cfg.clone()).await?),
            None => None,
        };
        let local_port = forwarder.as_ref().map(|f| f.port());

        // 4. Load static profile_config.json
        let profile_dir = profile_dir_for(&self.profiles_dir, id);
        let cfg_path = profile_dir.join("profile_config.json");
        let static_json: Value = if cfg_path.is_file() {
            let raw = fs::read_to_string(&cfg_path)?;
            serde_json::from_str(&raw)?
        } else {
            serde_json::json!({ "profile_id": id })
        };

        // 5. Launch inside Windows Job Object
        let running = launch_camoufox(
            &exe,
            &profile_dir,
            &static_json,
            geo.as_ref(),
            rec.humanize,
            local_port,
            rec.proxy.as_ref(),
            forwarder,
        )
        .await?;

        let result = StartProfileResult {
            id: id.to_string(),
            status: "running".into(),
            pid: running.pid,
            local_proxy_port: running.local_proxy_port(),
            resolved_ip: geo.as_ref().map(|g| g.ip.clone()),
            country_code: geo.as_ref().map(|g| g.country_code.clone()),
            timezone: geo.as_ref().map(|g| g.timezone.clone()),
            user_js_path: running.user_js_path.display().to_string(),
        };

        let mut map = self.running.lock().await;
        map.insert(id.to_string(), running);
        let _ = self
            .db
            .mark_launched(id, geo.as_ref().map(|g| g.country_code.as_str()));

        Ok(result)
    }

    pub async fn stop_profile(&self, id: &str) -> CoreResult<()> {
        let maybe_running = {
            let mut map = self.running.lock().await;
            map.remove(id)
        };
        match maybe_running {
            Some(rp) => rp.stop().await,
            None => Ok(()),
        }
    }

    /// Graceful shutdown: stops every running profile (terminating Job Objects & forwarders).
    pub async fn shutdown_all(&self) {
        let drained: Vec<RunningProfile> = {
            let mut map = self.running.lock().await;
            map.drain().map(|(_, rp)| rp).collect()
        };
        for rp in drained {
            let _ = rp.stop().await;
        }
    }

    pub fn get_profile_config(&self, id: &str) -> CoreResult<Value> {
        let _ = self.db.get_profile(id)?;
        let cfg_path = profile_dir_for(&self.profiles_dir, id).join("profile_config.json");
        if !cfg_path.is_file() {
            return Err(CoreError::NotFound("profile_config.json".into()));
        }
        let raw = fs::read_to_string(&cfg_path)?;
        Ok(serde_json::from_str(&raw)?)
    }

    pub fn update_profile_config(&self, id: &str, config: &Value) -> CoreResult<()> {
        let _ = self.db.get_profile(id)?;
        if !config.is_object() {
            return Err(CoreError::BadRequest(
                "profile_config.json phải là JSON object".into(),
            ));
        }
        let dir = profile_dir_for(&self.profiles_dir, id);
        fs::create_dir_all(&dir)?;
        let cfg_path = dir.join("profile_config.json");
        let tmp = dir.join("profile_config.json.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(config)?)?;
        fs::rename(&tmp, &cfg_path)?;
        Ok(())
    }

    pub fn import_cookies(&self, id: &str, cookies_json: &Value) -> CoreResult<usize> {
        let _ = self.db.get_profile(id)?;
        let count = match cookies_json {
            Value::Array(items) => items.len(),
            Value::Object(_) => 1,
            _ => {
                return Err(CoreError::BadRequest(
                    "Cookie JSON phải là mảng (array) hoặc object".into(),
                ));
            }
        };
        let dir = profile_dir_for(&self.profiles_dir, id);
        fs::create_dir_all(&dir)?;
        let target = dir.join("cookies.json");
        let tmp = dir.join("cookies.json.tmp");
        fs::write(&tmp, serde_json::to_vec_pretty(cookies_json)?)?;
        fs::rename(&tmp, &target)?;
        Ok(count)
    }

    pub fn export_cookies(&self, id: &str) -> CoreResult<Value> {
        let _ = self.db.get_profile(id)?;
        let path = profile_dir_for(&self.profiles_dir, id).join("cookies.json");
        if !path.is_file() {
            return Ok(Value::Array(Vec::new()));
        }
        let raw = fs::read_to_string(&path)?;
        Ok(serde_json::from_str(&raw)?)
    }

    pub fn list_extensions(&self, id: &str) -> CoreResult<Vec<ExtensionEntry>> {
        let _ = self.db.get_profile(id)?;
        let ext_dir = profile_dir_for(&self.profiles_dir, id).join("extensions");
        if !ext_dir.is_dir() {
            return Ok(Vec::new());
        }
        let mut items = Vec::new();
        for entry in fs::read_dir(&ext_dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_file() {
                let is_xpi = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.eq_ignore_ascii_case("xpi"))
                    .unwrap_or(false);
                if is_xpi {
                    let meta = fs::metadata(&path)?;
                    let filename = path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or_default()
                        .to_string();
                    items.push(ExtensionEntry {
                        filename,
                        size_bytes: meta.len(),
                    });
                }
            }
        }
        items.sort_by(|a, b| a.filename.cmp(&b.filename));
        Ok(items)
    }

    pub fn install_extension(&self, id: &str, source_xpi_path: &Path) -> CoreResult<ExtensionEntry> {
        let _ = self.db.get_profile(id)?;
        if !source_xpi_path.is_file() {
            return Err(CoreError::NotFound(format!(
                "Không tìm thấy file extension: {}",
                source_xpi_path.display()
            )));
        }
        let is_xpi = source_xpi_path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("xpi"))
            .unwrap_or(false);
        if !is_xpi {
            return Err(CoreError::BadRequest(
                "Chỉ hỗ trợ cài đặt file extension định dạng .xpi".into(),
            ));
        }

        let filename = source_xpi_path
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| CoreError::BadRequest("Tên file extension không hợp lệ".into()))?
            .to_string();

        let ext_dir = profile_dir_for(&self.profiles_dir, id).join("extensions");
        fs::create_dir_all(&ext_dir)?;
        let dest = ext_dir.join(&filename);
        let bytes = fs::copy(source_xpi_path, &dest)?;
        Ok(ExtensionEntry {
            filename,
            size_bytes: bytes,
        })
    }
}

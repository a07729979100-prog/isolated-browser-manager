use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::error::{CoreError, CoreResult};
use crate::models::{
    GeolocationConfig, GraphicsConfig, HardwareConfig, LocaleConfig, NetworkPolicy, ProfileConfig,
    ProxyConfig, ScreenConfig,
};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileRecord {
    pub id: String,
    pub name: String,
    pub proxy: Option<ProxyConfig>,
    pub tags: Vec<String>,
    pub notes: String,
    pub country_code: Option<String>,
    pub humanize: bool,
    pub created_at: String,
    pub last_used: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CreateProfileInput {
    pub name: String,
    pub proxy: Option<ProxyConfig>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub humanize: bool,
    #[serde(default)]
    pub config: Option<serde_json::Value>,
    #[serde(default)]
    pub cookies: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct UpdateProfileInput {
    pub name: String,
    pub proxy: Option<ProxyConfig>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub humanize: bool,
}

/// Thread-safe SQLite database wrapper storing profile metadata and app settings.
pub struct Database {
    conn: Mutex<Connection>,
}

impl Database {
    pub fn open(db_path: &Path) -> CoreResult<Self> {
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        let conn = Connection::open(db_path)
            .map_err(|e| CoreError::Database(format!("open {}: {e}", db_path.display())))?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.migrate()?;
        Ok(db)
    }

    pub fn open_in_memory() -> CoreResult<Self> {
        let conn = Connection::open_in_memory()
            .map_err(|e| CoreError::Database(format!("open in-memory: {e}")))?;
        let db = Self {
            conn: Mutex::new(conn),
        };
        db.migrate()?;
        Ok(db)
    }

    fn migrate(&self) -> CoreResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Database("mutex poisoned".into()))?;
        conn.execute_batch(
            r#"
            PRAGMA journal_mode = WAL;
            PRAGMA foreign_keys = ON;

            CREATE TABLE IF NOT EXISTS profiles (
                id           TEXT PRIMARY KEY,
                name         TEXT NOT NULL,
                proxy_json   TEXT,
                tags         TEXT NOT NULL DEFAULT '',
                notes        TEXT NOT NULL DEFAULT '',
                country_code TEXT,
                humanize     INTEGER NOT NULL DEFAULT 0,
                created_at   TEXT NOT NULL,
                last_used    TEXT
            );

            CREATE TABLE IF NOT EXISTS app_settings (
                key   TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );
            "#,
        )
        .map_err(|e| CoreError::Database(format!("migration failed: {e}")))?;
        Ok(())
    }

    pub fn get_setting(&self, key: &str) -> CoreResult<Option<String>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Database("mutex poisoned".into()))?;
        conn.query_row(
            "SELECT value FROM app_settings WHERE key = ?1",
            params![key],
            |row| row.get(0),
        )
        .optional()
        .map_err(|e| CoreError::Database(e.to_string()))
    }

    pub fn set_setting(&self, key: &str, value: &str) -> CoreResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Database("mutex poisoned".into()))?;
        conn.execute(
            "INSERT INTO app_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )
        .map_err(|e| CoreError::Database(e.to_string()))?;
        Ok(())
    }

    pub fn create_profile(
        &self,
        profiles_dir: &Path,
        input: CreateProfileInput,
    ) -> CoreResult<ProfileRecord> {
        let name = input.name.trim().to_string();
        if name.is_empty() {
            return Err(CoreError::BadRequest("Tên profile không được để trống".into()));
        }

        let id = Uuid::new_v4();
        let id_str = id.to_string();
        let created_at = utc_now_iso();
        let tags = normalize_tags(&input.tags);
        let tags_csv = tags.join(",");
        let proxy_json = serialize_proxy(&input.proxy)?;

        // Persist static Windows profile_config.json exactly once on creation
        if let Some(custom_cfg) = &input.config {
            if custom_cfg.is_object() {
                let dir = profile_dir_for(profiles_dir, &id_str);
                fs::create_dir_all(&dir)?;
                let mut obj = custom_cfg.clone();
                if let Some(map) = obj.as_object_mut() {
                    map.insert("schema_version".into(), serde_json::json!(1));
                    map.insert("profile_id".into(), serde_json::json!(id_str));
                    map.insert("created_at".into(), serde_json::json!(created_at));
                    map.insert("humanize".into(), serde_json::json!(input.humanize));
                }
                let cfg_path = dir.join("profile_config.json");
                let tmp = dir.join("profile_config.json.tmp");
                fs::write(&tmp, serde_json::to_vec_pretty(&obj)?)?;
                fs::rename(&tmp, &cfg_path)?;
            } else {
                write_initial_profile_config(profiles_dir, id, &created_at, input.humanize)?;
            }
        } else {
            write_initial_profile_config(profiles_dir, id, &created_at, input.humanize)?;
        }

        // Persist initial cookies if supplied during profile creation
        if let Some(cookies) = &input.cookies {
            if cookies.is_array() || cookies.is_object() {
                let dir = profile_dir_for(profiles_dir, &id_str);
                fs::create_dir_all(&dir)?;
                let cookie_path = dir.join("cookies.json");
                let tmp = dir.join("cookies.json.tmp");
                fs::write(&tmp, serde_json::to_vec_pretty(cookies)?)?;
                fs::rename(&tmp, &cookie_path)?;
            }
        }

        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Database("mutex poisoned".into()))?;
        conn.execute(
            "INSERT INTO profiles (id, name, proxy_json, tags, notes, country_code, humanize, created_at, last_used)
             VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7, NULL)",
            params![
                id_str,
                name,
                proxy_json,
                tags_csv,
                input.notes.trim(),
                if input.humanize { 1 } else { 0 },
                created_at
            ],
        )
        .map_err(|e| CoreError::Database(format!("insert profile: {e}")))?;

        Ok(ProfileRecord {
            id: id_str,
            name,
            proxy: input.proxy,
            tags,
            notes: input.notes.trim().to_string(),
            country_code: None,
            humanize: input.humanize,
            created_at,
            last_used: None,
        })
    }

    pub fn get_profile(&self, id: &str) -> CoreResult<ProfileRecord> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Database("mutex poisoned".into()))?;
        conn.query_row(
            "SELECT id, name, proxy_json, tags, notes, country_code, humanize, created_at, last_used
             FROM profiles WHERE id = ?1",
            params![id],
            row_to_profile,
        )
        .optional()
        .map_err(|e| CoreError::Database(e.to_string()))?
        .ok_or_else(|| CoreError::NotFound(id.to_string()))
    }

    pub fn list_profiles(&self, query: Option<&str>) -> CoreResult<Vec<ProfileRecord>> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Database("mutex poisoned".into()))?;

        let mut stmt = conn
            .prepare(
                "SELECT id, name, proxy_json, tags, notes, country_code, humanize, created_at, last_used
                 FROM profiles
                 ORDER BY COALESCE(last_used, created_at) DESC, created_at DESC",
            )
            .map_err(|e| CoreError::Database(e.to_string()))?;

        let rows = stmt
            .query_map([], row_to_profile)
            .map_err(|e| CoreError::Database(e.to_string()))?;

        let q_lower = query
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty());

        let mut result = Vec::new();
        for row in rows {
            let rec = row.map_err(|e| CoreError::Database(e.to_string()))?;
            if let Some(q) = &q_lower {
                let matches_name = rec.name.to_ascii_lowercase().contains(q);
                let matches_notes = rec.notes.to_ascii_lowercase().contains(q);
                let matches_tag = rec.tags.iter().any(|t| t.to_ascii_lowercase().contains(q));
                let matches_host = rec
                    .proxy
                    .as_ref()
                    .map(|p| p.host.to_ascii_lowercase().contains(q))
                    .unwrap_or(false);
                if !(matches_name || matches_notes || matches_tag || matches_host) {
                    continue;
                }
            }
            result.push(rec);
        }
        Ok(result)
    }

    pub fn update_profile(&self, id: &str, input: UpdateProfileInput) -> CoreResult<ProfileRecord> {
        let name = input.name.trim().to_string();
        if name.is_empty() {
            return Err(CoreError::BadRequest("Tên profile không được để trống".into()));
        }
        let tags = normalize_tags(&input.tags);
        let tags_csv = tags.join(",");
        let proxy_json = serialize_proxy(&input.proxy)?;

        let affected = {
            let conn = self
                .conn
                .lock()
                .map_err(|_| CoreError::Database("mutex poisoned".into()))?;
            conn.execute(
                "UPDATE profiles
                 SET name = ?1, proxy_json = ?2, tags = ?3, notes = ?4, humanize = ?5
                 WHERE id = ?6",
                params![
                    name,
                    proxy_json,
                    tags_csv,
                    input.notes.trim(),
                    if input.humanize { 1 } else { 0 },
                    id
                ],
            )
            .map_err(|e| CoreError::Database(format!("update profile: {e}")))?
        };
        if affected == 0 {
            return Err(CoreError::NotFound(id.to_string()));
        }
        self.get_profile(id)
    }

    pub fn clone_profile(&self, profiles_dir: &Path, id: &str) -> CoreResult<ProfileRecord> {
        let src = self.get_profile(id)?;
        let input = CreateProfileInput {
            name: format!("{} (Copy)", src.name),
            proxy: src.proxy,
            tags: src.tags,
            notes: src.notes,
            humanize: src.humanize,
            config: None,
            cookies: None,
        };
        self.create_profile(profiles_dir, input)
    }

    pub fn delete_profile(&self, profiles_dir: &Path, id: &str) -> CoreResult<()> {
        let affected = {
            let conn = self
                .conn
                .lock()
                .map_err(|_| CoreError::Database("mutex poisoned".into()))?;
            conn.execute("DELETE FROM profiles WHERE id = ?1", params![id])
                .map_err(|e| CoreError::Database(format!("delete profile: {e}")))?
        };
        if affected == 0 {
            return Err(CoreError::NotFound(id.to_string()));
        }

        let dir = profile_dir_for(profiles_dir, id);
        if dir.exists() {
            let _ = fs::remove_dir_all(&dir);
        }
        Ok(())
    }

    pub fn mark_launched(&self, id: &str, country_code: Option<&str>) -> CoreResult<()> {
        let now = utc_now_iso();
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Database("mutex poisoned".into()))?;
        conn.execute(
            "UPDATE profiles SET last_used = ?1, country_code = COALESCE(?2, country_code) WHERE id = ?3",
            params![now, country_code, id],
        )
        .map_err(|e| CoreError::Database(e.to_string()))?;
        Ok(())
    }

    pub fn set_country_code(&self, id: &str, country_code: &str) -> CoreResult<()> {
        let conn = self
            .conn
            .lock()
            .map_err(|_| CoreError::Database("mutex poisoned".into()))?;
        conn.execute(
            "UPDATE profiles SET country_code = ?1 WHERE id = ?2",
            params![country_code, id],
        )
        .map_err(|e| CoreError::Database(e.to_string()))?;
        Ok(())
    }
}

pub fn profile_dir_for(profiles_dir: &Path, id: &str) -> PathBuf {
    profiles_dir.join(id)
}

/// Generates a consistent static Windows `profile_config.json` once for a new profile.
pub fn write_initial_profile_config(
    profiles_dir: &Path,
    profile_id: Uuid,
    created_at: &str,
    humanize: bool,
) -> CoreResult<PathBuf> {
    let dir = profile_dir_for(profiles_dir, &profile_id.to_string());
    fs::create_dir_all(&dir)?;
    let cfg_path = dir.join("profile_config.json");
    if cfg_path.exists() {
        return Ok(cfg_path);
    }

    // Deterministic Windows environment presets keyed by UUID bytes (fixed once per profile)
    let b = profile_id.as_bytes();
    let presets = [
        (1920u32, 1080u32, 1040u32, 8u32, 16u32, "ANGLE (Intel, Intel(R) UHD Graphics 630 Direct3D11 vs_5_0 ps_5_0, D3D11)"),
        (1920, 1080, 1040, 12, 16, "ANGLE (NVIDIA, NVIDIA GeForce GTX 1660 Direct3D11 vs_5_0 ps_5_0, D3D11)"),
        (1600, 900, 860, 8, 8, "ANGLE (Intel, Intel(R) Iris(R) Xe Graphics Direct3D11 vs_5_0 ps_5_0, D3D11)"),
        (1536, 864, 824, 6, 8, "ANGLE (AMD, AMD Radeon(TM) Graphics Direct3D11 vs_5_0 ps_5_0, D3D11)"),
        (1366, 768, 728, 4, 8, "ANGLE (Intel, Intel(R) HD Graphics 620 Direct3D11 vs_5_0 ps_5_0, D3D11)"),
    ];
    let (w, h, ah, cores, mem, renderer) = presets[(b[0] as usize) % presets.len()];

    let vendor = if renderer.contains("NVIDIA") {
        "Google Inc. (NVIDIA)"
    } else if renderer.contains("AMD") {
        "Google Inc. (AMD)"
    } else {
        "Google Inc. (Intel)"
    };

    let cfg = ProfileConfig {
        schema_version: 1,
        profile_id,
        created_at: created_at.to_string(),
        user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:135.0) Gecko/20100101 Firefox/135.0".into(),
        screen: ScreenConfig {
            width: w,
            height: h,
            avail_width: w,
            avail_height: ah,
            color_depth: 24,
            device_pixel_ratio: 1.0,
        },
        hardware: HardwareConfig {
            hardware_concurrency: cores,
            device_memory_gb: mem,
        },
        graphics: GraphicsConfig {
            webgl_vendor: vendor.into(),
            webgl_renderer: renderer.into(),
        },
        locale: LocaleConfig {
            timezone: "Asia/Ho_Chi_Minh".into(),
            accept_language: "vi-VN,vi;q=0.9,en-US;q=0.8,en;q=0.7".into(),
            geolocation: GeolocationConfig {
                latitude: 10.8231,
                longitude: 106.6297,
                accuracy_meters: 100,
            },
        },
        network: NetworkPolicy {
            block_on_proxy_failure: true,
            remote_dns: true,
            webrtc_proxy_only: true,
            disable_telemetry: true,
        },
        remote_debug_port: None,
        humanize,
    };

    let tmp = dir.join("profile_config.json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(&cfg)?)?;
    fs::rename(&tmp, &cfg_path)?;
    Ok(cfg_path)
}

fn row_to_profile(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProfileRecord> {
    let id: String = row.get(0)?;
    let name: String = row.get(1)?;
    let proxy_json: Option<String> = row.get(2)?;
    let tags_csv: String = row.get(3)?;
    let notes: String = row.get(4)?;
    let country_code: Option<String> = row.get(5)?;
    let humanize_int: i64 = row.get(6)?;
    let created_at: String = row.get(7)?;
    let last_used: Option<String> = row.get(8)?;

    let proxy: Option<ProxyConfig> = proxy_json
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .and_then(|s| serde_json::from_str(s).ok());

    let tags: Vec<String> = tags_csv
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();

    Ok(ProfileRecord {
        id,
        name,
        proxy,
        tags,
        notes,
        country_code,
        humanize: humanize_int != 0,
        created_at,
        last_used,
    })
}

fn serialize_proxy(proxy: &Option<ProxyConfig>) -> CoreResult<Option<String>> {
    match proxy {
        Some(p) if !p.host.trim().is_empty() && p.port > 0 => Ok(Some(serde_json::to_string(p)?)),
        Some(_) => Err(CoreError::InvalidProxy(
            "Host và Port của Proxy phải hợp lệ".into(),
        )),
        None => Ok(None),
    }
}

fn normalize_tags(tags: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for raw in tags {
        for part in raw.split(',') {
            let t = part.trim().to_string();
            if !t.is_empty() && !out.iter().any(|x: &String| x.eq_ignore_ascii_case(&t)) {
                out.push(t);
            }
        }
    }
    out
}

pub fn utc_now_iso() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Civil date conversion from Unix days (Howard Hinnant algorithm)
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let min = (rem % 3_600) / 60;
    let sec = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };

    format!("{y:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ProxyProtocol;

    #[test]
    fn crud_and_tag_filter_work() {
        let dir = std::env::temp_dir().join(format!("browser_core_db_{}", Uuid::new_v4()));
        let db = Database::open_in_memory().unwrap();

        let created = db
            .create_profile(
                &dir,
                CreateProfileInput {
                    name: "QA Profile VN".into(),
                    proxy: Some(ProxyConfig {
                        protocol: ProxyProtocol::Socks5,
                        host: "127.0.0.1".into(),
                        port: 1080,
                        username: Some("u".into()),
                        password: Some("p".into()),
                    }),
                    tags: vec!["qa".into(), "vn, staging".into()],
                    notes: "test note".into(),
                    humanize: true,
                    config: None,
                    cookies: None,
                },
            )
            .unwrap();

        assert!(dir.join(&created.id).join("profile_config.json").is_file());
        assert_eq!(created.tags, vec!["qa", "vn", "staging"]);

        let filtered = db.list_profiles(Some("staging")).unwrap();
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].id, created.id);

        let updated = db
            .update_profile(
                &created.id,
                UpdateProfileInput {
                    name: "QA Profile US".into(),
                    proxy: None,
                    tags: vec!["us".into()],
                    notes: "updated".into(),
                    humanize: false,
                },
            )
            .unwrap();
        assert_eq!(updated.name, "QA Profile US");
        assert!(!updated.humanize);

        let cloned = db.clone_profile(&dir, &created.id).unwrap();
        assert_ne!(cloned.id, created.id);
        assert!(dir.join(&cloned.id).join("profile_config.json").is_file());

        db.delete_profile(&dir, &created.id).unwrap();
        assert!(!dir.join(&created.id).exists());
        assert!(db.get_profile(&created.id).is_err());

        let _ = fs::remove_dir_all(&dir);
    }
}

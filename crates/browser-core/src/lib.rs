pub mod api;
pub mod db;
pub mod error;
pub mod hardening;
pub mod job_object;
pub mod launcher;
pub mod manager;
pub mod models;
pub mod proxy_checker;
pub mod proxy_forwarder;

pub use api::{build_router, serve_local_api, DEFAULT_API_ADDR};
pub use db::{CreateProfileInput, Database, ProfileRecord, UpdateProfileInput};
pub use error::{CoreError, CoreResult};
pub use hardening::{generate_user_js, render_user_js, write_user_js};
pub use job_object::JobObject;
pub use launcher::{
    ensure_profile_config, is_win_i686_binary, launch_camoufox, launch_profile,
    merge_camou_config, split_env_chunks, LaunchOptions, RunningProfile, CAMOU_CONFIG_CHUNK_LEN,
};
pub use manager::{AppState, ExtensionEntry, ProfileView, StartProfileResult};
pub use models::*;
pub use proxy_checker::{
    build_reqwest_proxy, country_to_accept_language, verify_proxy, verify_proxy_and_get_geo,
    GeoIpInfo, DEFAULT_PROXY_CHECK_TIMEOUT,
};
pub use proxy_forwarder::{start_proxy_forwarder, ProxyForwarder};

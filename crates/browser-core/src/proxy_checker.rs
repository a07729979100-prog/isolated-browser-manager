use std::time::Duration;

use reqwest::{Client, Proxy};
use serde::Deserialize;

use crate::error::{CoreError, CoreResult};
use crate::models::{GeoInfo, ProxyConfig};

/// Alias matching the Phase 2 API name `GeoIpInfo`.
pub type GeoIpInfo = GeoInfo;

/// Default timeout for pre-launch proxy verification (10 seconds).
pub const DEFAULT_PROXY_CHECK_TIMEOUT: Duration = Duration::from_secs(10);

const GEO_ENDPOINT: &str = "http://ip-api.com/json/?fields=status,message,query,countryCode,timezone,lat,lon";

#[derive(Debug, Deserialize)]
struct IpApiResponse {
    status: String,
    message: Option<String>,
    query: Option<String>,
    #[serde(rename = "countryCode")]
    country_code: Option<String>,
    timezone: Option<String>,
    lat: Option<f64>,
    lon: Option<f64>,
}

/// Maps ISO 3166-1 alpha-2 country code to a sensible default Accept-Language header.
pub fn country_to_accept_language(country_code: &str) -> String {
    match country_code.to_ascii_uppercase().as_str() {
        "VN" => "vi-VN,vi;q=0.9,en-US;q=0.8,en;q=0.7",
        "US" => "en-US,en;q=0.9",
        "GB" => "en-GB,en;q=0.9",
        "JP" => "ja-JP,ja;q=0.9,en-US;q=0.8,en;q=0.7",
        "KR" => "ko-KR,ko;q=0.9,en-US;q=0.8,en;q=0.7",
        "SG" => "en-SG,en;q=0.9,zh-SG;q=0.8",
        "DE" => "de-DE,de;q=0.9,en-US;q=0.8,en;q=0.7",
        "FR" => "fr-FR,fr;q=0.9,en-US;q=0.8,en;q=0.7",
        "NL" => "nl-NL,nl;q=0.9,en-US;q=0.8,en;q=0.7",
        "CA" => "en-CA,en;q=0.9,fr-CA;q=0.8",
        "AU" => "en-AU,en;q=0.9",
        _ => "en-US,en;q=0.9",
    }
    .to_string()
}

/// Builds a reqwest::Proxy from `ProxyConfig`, validating host/port and attaching optional credentials.
pub fn build_reqwest_proxy(cfg: &ProxyConfig) -> CoreResult<Proxy> {
    if cfg.host.trim().is_empty() {
        return Err(CoreError::InvalidProxy("proxy host cannot be empty".into()));
    }
    if cfg.port == 0 {
        return Err(CoreError::InvalidProxy("proxy port must be 1..=65535".into()));
    }

    let url = format!("{}://{}:{}", cfg.protocol.as_scheme(), cfg.host.trim(), cfg.port);
    let mut proxy = Proxy::all(&url)
        .map_err(|e| CoreError::InvalidProxy(format!("invalid proxy URL '{url}': {e}")))?;

    if let (Some(user), Some(pass)) = (&cfg.username, &cfg.password) {
        if !user.is_empty() {
            proxy = proxy.basic_auth(user, pass);
        }
    }
    Ok(proxy)
}

/// Pre-launch verification (kill-switch):
/// Routes a probe through the configured proxy and returns the resolved IP, timezone,
/// coordinates, and matched Accept-Language header. Any error, timeout, or invalid response
/// aborts the launch.
pub async fn verify_proxy(cfg: &ProxyConfig, timeout: Duration) -> CoreResult<GeoInfo> {
    let proxy = build_reqwest_proxy(cfg)?;
    let client = Client::builder()
        .proxy(proxy)
        .timeout(timeout)
        .connect_timeout(timeout)
        .build()
        .map_err(|e| CoreError::ProxyCheck(format!("failed to build HTTP client: {e}")))?;

    let resp = client
        .get(GEO_ENDPOINT)
        .send()
        .await
        .map_err(|e| CoreError::ProxyCheck(format!("proxy request failed: {e}")))?;

    if !resp.status().is_success() {
        return Err(CoreError::ProxyCheck(format!(
            "geo lookup returned HTTP {}",
            resp.status()
        )));
    }

    let body: IpApiResponse = resp
        .json()
        .await
        .map_err(|e| CoreError::ProxyCheck(format!("invalid geo JSON: {e}")))?;

    if body.status != "success" {
        return Err(CoreError::ProxyCheck(
            body.message.unwrap_or_else(|| "geo lookup failed".into()),
        ));
    }

    let ip = body
        .query
        .filter(|s| !s.is_empty())
        .ok_or_else(|| CoreError::ProxyCheck("missing resolved IP".into()))?;
    let country_code = body.country_code.unwrap_or_else(|| "US".into());
    let timezone = body.timezone.unwrap_or_else(|| "UTC".into());
    let latitude = body.lat.unwrap_or(0.0);
    let longitude = body.lon.unwrap_or(0.0);

    Ok(GeoInfo {
        ip,
        accept_language: country_to_accept_language(&country_code),
        country_code,
        timezone,
        latitude,
        longitude,
    })
}

/// Convenience wrapper with the default 10-second timeout for pre-launch verification.
pub async fn verify_proxy_and_get_geo(cfg: &ProxyConfig) -> CoreResult<GeoIpInfo> {
    verify_proxy(cfg, DEFAULT_PROXY_CHECK_TIMEOUT).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::ProxyProtocol;

    #[test]
    fn maps_country_languages() {
        assert!(country_to_accept_language("vn").starts_with("vi-VN"));
        assert!(country_to_accept_language("US").starts_with("en-US"));
        assert!(country_to_accept_language("ZZ").starts_with("en-US"));
    }

    #[test]
    fn rejects_empty_host_or_zero_port() {
        let bad_host = ProxyConfig {
            protocol: ProxyProtocol::Socks5,
            host: "  ".into(),
            port: 1080,
            username: None,
            password: None,
        };
        assert!(build_reqwest_proxy(&bad_host).is_err());

        let bad_port = ProxyConfig {
            protocol: ProxyProtocol::Http,
            host: "127.0.0.1".into(),
            port: 0,
            username: None,
            password: None,
        };
        assert!(build_reqwest_proxy(&bad_port).is_err());
    }

    #[test]
    fn accepts_authenticated_socks5_proxy() {
        let cfg = ProxyConfig {
            protocol: ProxyProtocol::Socks5,
            host: "198.51.100.10".into(),
            port: 1080,
            username: Some("qa_user".into()),
            password: Some("qa_pass".into()),
        };
        assert!(build_reqwest_proxy(&cfg).is_ok());
    }
}

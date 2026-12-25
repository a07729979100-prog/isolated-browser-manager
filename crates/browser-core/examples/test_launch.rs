//! CLI smoke test for Phase 2 Core Engine:
//!   1. Verify proxy (pre-launch kill-switch) & resolve GeoIpInfo.
//!   2. Start local loopback proxy forwarder (if proxy is configured).
//!   3. Generate hardened `user.js`.
//!   4. Launch Camoufox inside a Windows Job Object (unless `--dry-run`).
//!   5. Hold briefly and stop cleanly (releasing browser processes + forwarder).
//!
//! Example usage:
//!   cargo run --example test_launch -- --dry-run
//!   cargo run --example test_launch -- --proxy socks5://user:pass@host:1080 --exe C:\camoufox\camoufox.exe --humanize

use std::path::PathBuf;
use std::time::Duration;

use browser_core::{
    generate_user_js, launch_camoufox, start_proxy_forwarder, verify_proxy_and_get_geo, GeoIpInfo,
    ProxyConfig, ProxyProtocol,
};
use serde_json::json;
use url::Url;

fn parse_proxy_url(raw: &str) -> Result<ProxyConfig, String> {
    let parsed = Url::parse(raw).map_err(|e| format!("invalid proxy URL '{raw}': {e}"))?;
    let protocol = match parsed.scheme() {
        "http" => ProxyProtocol::Http,
        "https" => ProxyProtocol::Https,
        "socks5" | "socks5h" => ProxyProtocol::Socks5,
        other => return Err(format!("unsupported proxy scheme: {other}")),
    };
    let host = parsed
        .host_str()
        .ok_or_else(|| "proxy URL missing host".to_string())?
        .to_string();
    let port = parsed
        .port()
        .ok_or_else(|| "proxy URL missing explicit port".to_string())?;
    let username = if parsed.username().is_empty() {
        None
    } else {
        Some(parsed.username().to_string())
    };
    let password = parsed.password().map(|p| p.to_string());

    Ok(ProxyConfig {
        protocol,
        host,
        port,
        username,
        password,
    })
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let mut exe_path: Option<PathBuf> = None;
    let mut profile_dir = std::env::temp_dir().join("isolated-browser-demo-profile");
    let mut proxy_raw: Option<String> = None;
    let mut humanize = false;
    let mut dry_run = false;
    let mut hold_secs: u64 = 5;

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--exe" if i + 1 < args.len() => {
                exe_path = Some(PathBuf::from(&args[i + 1]));
                i += 2;
            }
            "--profile-dir" if i + 1 < args.len() => {
                profile_dir = PathBuf::from(&args[i + 1]);
                i += 2;
            }
            "--proxy" if i + 1 < args.len() => {
                proxy_raw = Some(args[i + 1].clone());
                i += 2;
            }
            "--hold-secs" if i + 1 < args.len() => {
                hold_secs = args[i + 1].parse()?;
                i += 2;
            }
            "--humanize" => {
                humanize = true;
                i += 1;
            }
            "--dry-run" => {
                dry_run = true;
                i += 1;
            }
            other => {
                eprintln!("Unknown argument: {other}");
                std::process::exit(2);
            }
        }
    }

    // 1. Pre-launch proxy verification (Kill-Switch)
    let (proxy_cfg, geo): (Option<ProxyConfig>, Option<GeoIpInfo>) = if let Some(raw) = proxy_raw {
        let cfg = parse_proxy_url(&raw)?;
        println!("[1/4] Verifying proxy {}:{} ...", cfg.host, cfg.port);
        let geo = verify_proxy_and_get_geo(&cfg).await?;
        println!(
            "      OK -> ip={}, country={}, tz={}, lang={}",
            geo.ip, geo.country_code, geo.timezone, geo.accept_language
        );
        (Some(cfg), Some(geo))
    } else {
        println!("[1/4] No --proxy specified; using sample GeoIpInfo for local test.");
        (
            None,
            Some(GeoIpInfo {
                ip: "127.0.0.1".into(),
                country_code: "VN".into(),
                timezone: "Asia/Ho_Chi_Minh".into(),
                accept_language: "vi-VN,vi;q=0.9,en-US;q=0.8,en;q=0.7".into(),
                latitude: 10.8231,
                longitude: 106.6297,
            }),
        )
    };

    // 2. Start local loopback forwarder when upstream proxy is configured
    let forwarder = match &proxy_cfg {
        Some(cfg) => {
            let fwd = start_proxy_forwarder(cfg.clone()).await?;
            println!("[2/4] Local proxy forwarder listening on {}", fwd.local_addr());
            Some(fwd)
        }
        None => {
            println!("[2/4] No local proxy forwarder needed.");
            None
        }
    };
    let local_port = forwarder.as_ref().map(|f| f.port());

    // 3. Generate hardened user.js
    let user_js_path = generate_user_js(&profile_dir, local_port, proxy_cfg.as_ref(), geo.as_ref())?;
    println!("[3/4] Generated {}", user_js_path.display());

    if dry_run {
        println!("[4/4] --dry-run enabled: skipping browser launch.");
        if let Some(fwd) = forwarder {
            fwd.stop().await;
        }
        return Ok(());
    }

    let camoufox_exe = exe_path.ok_or("missing --exe <path-to-camoufox.exe> (or pass --dry-run)")?;
    let static_cfg = json!({
        "navigator.hardwareConcurrency": 8,
        "screen.width": 1920,
        "screen.height": 1080
    });

    // 4. Launch Camoufox inside Windows Job Object
    let running = launch_camoufox(
        &camoufox_exe,
        &profile_dir,
        &static_cfg,
        geo.as_ref(),
        humanize,
        local_port,
        proxy_cfg.as_ref(),
        forwarder,
    )
    .await?;
    println!(
        "[4/4] Launched PID={} (hold {}s before clean stop) ...",
        running.pid, hold_secs
    );

    tokio::time::sleep(Duration::from_secs(hold_secs)).await;
    running.stop().await?;
    println!("Stopped cleanly (Job Object + proxy forwarder released).");
    Ok(())
}

# Isolated Multi-Profile Browser Manager

Ứng dụng quản lý đa hồ sơ trình duyệt cô lập chạy **100% Local trên Windows**, viết bằng **Rust + Tauri v2 + SQLite (`rusqlite`) + `axum`**, sử dụng nhân **Firefox/Camoufox (`win.x86_64`)** phục vụ kiểm thử đa môi trường (QA) và cô lập phiên làm việc.

## Kiến trúc
- **`crates/browser-core/`** — Thư viện Rust lõi:
  - `proxy_checker.rs` — Pre-launch Kill-Switch (kiểm tra Proxy HTTP/HTTPS/SOCKS5, timeout 10s, lấy IP/Timezone/Geolocation/`Accept-Language`).
  - `proxy_forwarder.rs` — Local loopback forwarder (`127.0.0.1:0`) xử lý xác thực ngầm HTTP `Proxy-Authorization` & SOCKS5 RFC 1929.
  - `hardening.rs` — Sinh file `user.js` bảo vệ quyền riêng tư (`socks_remote_dns`, WebRTC proxy-only + mDNS obfuscation, tắt Telemetry/Pocket/Sync/Auto-Update/Captive Portal).
  - `job_object.rs` — RAII Windows Job Object (`KILL_ON_JOB_CLOSE` + `QueryInformationJobObject`) dọn sạch toàn bộ tiến trình con khi đóng profile/ứng dụng.
  - `launcher.rs` — Ánh xạ `profile_config.json` sang `CAMOU_CONFIG_*` (chia nhỏ ≤ 2000 ký tự), kiểm tra sức khỏe tiến trình khi mở.
  - `db.rs` — SQLite CRUD (`data.db`) + tạo `profile_config.json` tĩnh một lần khi tạo profile.
  - `manager.rs` — `AppState` quản lý tiến trình đang chạy, chặn mở trùng, Cookie JSON, Extension `.xpi`, và Graceful Shutdown.
  - `api.rs` — Local REST API (`axum`) chỉ lắng nghe nội bộ `127.0.0.1:5050`.
- **`src-tauri/`** — Backend Tauri v2 và cấu hình đóng gói Windows (`.exe`, `.msi`, `-setup.exe`).
- **`ui/`** — Giao diện Desktop thuần HTML/CSS/JS (không cần bundler, chạy offline).

## Yêu cầu
- Windows 10/11 **64-bit**
- Rust toolchain (`cargo`, `rustc`) và `tauri-cli` (`cargo install tauri-cli --version "^2"`)
- Bản **64-bit** Camoufox (`camoufox-159.0-beta.43-win.x86_64.zip` — không dùng bản `win.i686` 32-bit vì lỗi `0x80000003` trong `xul.dll` trên Windows 64-bit).

## Chạy & đóng gói
```powershell
# Kiểm thử unit test thư viện lõi
cargo test -p browser-core

# Chạy chế độ phát triển
cargo tauri dev

# Đóng gói bản Release (.exe + .msi + -setup.exe)
cargo tauri build
```

## Local REST API (`127.0.0.1:5050`)
- `GET  /api/health`
- `GET  /api/profiles` (hỗ trợ `?q=...`)
- `POST /api/profiles/{id}/start`
- `POST /api/profiles/{id}/stop`
- `POST /api/profiles/{id}/cookies/import`
- `GET  /api/profiles/{id}/cookies/export`

## Bảo mật dữ liệu
`.gitignore` đã loại trừ `data.db*`, `profiles/`, `target/`, `camoufox*/`, `*.zip`, `*.exe`, `*.msi` để không vô tình đẩy Cookie, thông tin Proxy hay file nhị phân lên kho mã nguồn.
# isolated-browser-manager

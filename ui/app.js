// Isolated Multi-Profile Browser Manager — Frontend Controller (Tauri v2)
const invoke = window.__TAURI__?.core?.invoke;

const WINDOWS_PRESETS = [
  {
    user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:159.0) Gecko/20100101 Firefox/159.0",
    width: 1920, height: 1080, avail_width: 1920, avail_height: 1040, color_depth: 24, dpr: 1.0,
    cores: 8, ram: 16,
    vendor: "Google Inc. (Intel)",
    renderer: "ANGLE (Intel, Intel(R) UHD Graphics 630 Direct3D11 vs_5_0 ps_5_0, D3D11)",
  },
  {
    user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:159.0) Gecko/20100101 Firefox/159.0",
    width: 1920, height: 1080, avail_width: 1920, avail_height: 1040, color_depth: 24, dpr: 1.0,
    cores: 12, ram: 16,
    vendor: "Google Inc. (NVIDIA)",
    renderer: "ANGLE (NVIDIA, NVIDIA GeForce GTX 1660 Direct3D11 vs_5_0 ps_5_0, D3D11)",
  },
  {
    user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:159.0) Gecko/20100101 Firefox/159.0",
    width: 1600, height: 900, avail_width: 1600, avail_height: 860, color_depth: 24, dpr: 1.0,
    cores: 8, ram: 8,
    vendor: "Google Inc. (Intel)",
    renderer: "ANGLE (Intel, Intel(R) Iris(R) Xe Graphics Direct3D11 vs_5_0 ps_5_0, D3D11)",
  },
  {
    user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:159.0) Gecko/20100101 Firefox/159.0",
    width: 1536, height: 864, avail_width: 1536, avail_height: 824, color_depth: 24, dpr: 1.25,
    cores: 6, ram: 8,
    vendor: "Google Inc. (AMD)",
    renderer: "ANGLE (AMD, AMD Radeon(TM) Graphics Direct3D11 vs_5_0 ps_5_0, D3D11)",
  },
  {
    user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:159.0) Gecko/20100101 Firefox/159.0",
    width: 1366, height: 768, avail_width: 1366, avail_height: 728, color_depth: 24, dpr: 1.0,
    cores: 4, ram: 8,
    vendor: "Google Inc. (Intel)",
    renderer: "ANGLE (Intel, Intel(R) HD Graphics 620 Direct3D11 vs_5_0 ps_5_0, D3D11)",
  },
  {
    user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:159.0) Gecko/20100101 Firefox/159.0",
    width: 2560, height: 1440, avail_width: 2560, avail_height: 1400, color_depth: 24, dpr: 1.0,
    cores: 16, ram: 32,
    vendor: "Google Inc. (NVIDIA)",
    renderer: "ANGLE (NVIDIA, NVIDIA GeForce RTX 3060 Direct3D11 vs_5_0 ps_5_0, D3D11)",
  },
];

const state = {
  profiles: [],
  editingId: null,
  editingMeta: null,
  searchTimer: null,
};

const $ = (id) => document.getElementById(id);

function showToast(message, type = "success", duration = 4500) {
  const container = $("toast-container");
  const el = document.createElement("div");
  el.className = `toast ${type}`;
  el.textContent = message;
  container.appendChild(el);
  setTimeout(() => el.remove(), duration);
}

function escapeHtml(str) {
  return String(str ?? "")
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

function formatBytes(bytes) {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

function applyPresetToConfigForm(index) {
  const p = WINDOWS_PRESETS[index] || WINDOWS_PRESETS[0];
  $("cfg-preset").value = String(index);
  $("cfg-ua").value = p.user_agent;
  $("cfg-screen-w").value = p.width;
  $("cfg-screen-h").value = p.height;
  $("cfg-avail-w").value = p.avail_width;
  $("cfg-avail-h").value = p.avail_height;
  $("cfg-color-depth").value = String(p.color_depth);
  $("cfg-dpr").value = String(p.dpr);
  $("cfg-cores").value = String(p.cores);
  $("cfg-ram").value = String(p.ram);
  $("cfg-webgl-vendor").value = p.vendor;
  $("cfg-webgl-renderer").value = p.renderer;
  syncJsonFromConfigForm();
}

function fillConfigForm(cfg) {
  const def = WINDOWS_PRESETS[0];
  $("cfg-ua").value = cfg?.user_agent || def.user_agent;
  $("cfg-screen-w").value = cfg?.screen?.width ?? def.width;
  $("cfg-screen-h").value = cfg?.screen?.height ?? def.height;
  $("cfg-avail-w").value = cfg?.screen?.avail_width ?? def.avail_width;
  $("cfg-avail-h").value = cfg?.screen?.avail_height ?? def.avail_height;
  $("cfg-color-depth").value = String(cfg?.screen?.color_depth ?? def.color_depth);
  $("cfg-dpr").value = String(cfg?.screen?.device_pixel_ratio ?? def.dpr);
  $("cfg-cores").value = String(cfg?.hardware?.hardware_concurrency ?? def.cores);
  $("cfg-ram").value = String(cfg?.hardware?.device_memory_gb ?? def.ram);
  $("cfg-webgl-vendor").value = cfg?.graphics?.webgl_vendor || def.vendor;
  $("cfg-webgl-renderer").value = cfg?.graphics?.webgl_renderer || def.renderer;
  $("cfg-timezone").value = cfg?.locale?.timezone || "Asia/Ho_Chi_Minh";
  $("cfg-accept-lang").value = cfg?.locale?.accept_language || "vi-VN,vi;q=0.9,en-US;q=0.8,en;q=0.7";
  $("cfg-lat").value = cfg?.locale?.geolocation?.latitude ?? 10.8231;
  $("cfg-lon").value = cfg?.locale?.geolocation?.longitude ?? 106.6297;
  $("cfg-accuracy").value = cfg?.locale?.geolocation?.accuracy_meters ?? 100;
  $("cfg-net-block").checked = cfg?.network?.block_on_proxy_failure ?? true;
  $("cfg-net-rdns").checked = cfg?.network?.remote_dns ?? true;
  $("cfg-net-webrtc").checked = cfg?.network?.webrtc_proxy_only ?? true;
  $("cfg-net-tel").checked = cfg?.network?.disable_telemetry ?? true;
  $("cfg-debug-port").value = cfg?.remote_debug_port ?? "";
  syncJsonFromConfigForm();
}

function readConfigFromForm() {
  const portRaw = $("cfg-debug-port").value.trim();
  const debugPort = portRaw ? parseInt(portRaw, 10) : null;
  return {
    schema_version: 1,
    profile_id: state.editingMeta?.profile_id || "00000000-0000-0000-0000-000000000000",
    created_at: state.editingMeta?.created_at || new Date().toISOString(),
    user_agent: $("cfg-ua").value.trim() || WINDOWS_PRESETS[0].user_agent,
    screen: {
      width: parseInt($("cfg-screen-w").value, 10) || 1920,
      height: parseInt($("cfg-screen-h").value, 10) || 1080,
      avail_width: parseInt($("cfg-avail-w").value, 10) || 1920,
      avail_height: parseInt($("cfg-avail-h").value, 10) || 1040,
      color_depth: parseInt($("cfg-color-depth").value, 10) || 24,
      device_pixel_ratio: parseFloat($("cfg-dpr").value) || 1.0,
    },
    hardware: {
      hardware_concurrency: parseInt($("cfg-cores").value, 10) || 8,
      device_memory_gb: parseInt($("cfg-ram").value, 10) || 16,
    },
    graphics: {
      webgl_vendor: $("cfg-webgl-vendor").value.trim(),
      webgl_renderer: $("cfg-webgl-renderer").value.trim(),
    },
    locale: {
      timezone: $("cfg-timezone").value.trim() || "Asia/Ho_Chi_Minh",
      accept_language: $("cfg-accept-lang").value.trim() || "vi-VN,vi;q=0.9,en-US;q=0.8,en;q=0.7",
      geolocation: {
        latitude: parseFloat($("cfg-lat").value) || 10.8231,
        longitude: parseFloat($("cfg-lon").value) || 106.6297,
        accuracy_meters: parseInt($("cfg-accuracy").value, 10) || 100,
      },
    },
    network: {
      block_on_proxy_failure: $("cfg-net-block").checked,
      remote_dns: $("cfg-net-rdns").checked,
      webrtc_proxy_only: $("cfg-net-webrtc").checked,
      disable_telemetry: $("cfg-net-tel").checked,
    },
    remote_debug_port: debugPort && debugPort >= 1024 && debugPort <= 65535 ? debugPort : null,
    humanize: $("pf-humanize").checked,
  };
}

function syncJsonFromConfigForm() {
  $("pf-config-json").value = JSON.stringify(readConfigFromForm(), null, 2);
}

function readProxyFromForm() {
  const protocol = $("pf-proxy-protocol").value;
  if (protocol === "none") return null;
  const host = $("pf-proxy-host").value.trim();
  const port = parseInt($("pf-proxy-port").value, 10);
  const username = $("pf-proxy-user").value.trim() || null;
  const password = $("pf-proxy-pass").value || null;
  if (!host || !port || port < 1 || port > 65535) {
    throw new Error("Vui lòng nhập Host và Port hợp lệ (1-65535).");
  }
  return { protocol, host, port, username, password };
}

function fillProxyForm(proxy) {
  if (!proxy) {
    $("pf-proxy-protocol").value = "none";
    $("pf-proxy-host").value = "";
    $("pf-proxy-port").value = "";
    $("pf-proxy-user").value = "";
    $("pf-proxy-pass").value = "";
    return;
  }
  $("pf-proxy-protocol").value = proxy.protocol || "socks5";
  $("pf-proxy-host").value = proxy.host || "";
  $("pf-proxy-port").value = proxy.port || "";
  $("pf-proxy-user").value = proxy.username || "";
  $("pf-proxy-pass").value = proxy.password || "";
}

async function refreshProfiles() {
  if (!invoke) {
    $("profiles-tbody").innerHTML =
      `<tr><td colspan="6" class="empty-cell">Chạy ứng dụng qua Tauri v2 (<code>cargo tauri dev</code>) để kết nối backend Rust.</td></tr>`;
    return;
  }
  try {
    const query = $("search-input").value.trim() || null;
    state.profiles = await invoke("list_profiles", { query });
    renderProfiles();
  } catch (err) {
    showToast(`Không tải được danh sách profile: ${err}`, "error");
  }
}

function renderProfiles() {
  const tbody = $("profiles-tbody");
  const runningCount = state.profiles.filter((p) => p.status === "running").length;
  $("summary-count").textContent = `${state.profiles.length} profiles • ${runningCount} đang chạy`;

  if (state.profiles.length === 0) {
    tbody.innerHTML =
      `<tr><td colspan="6" class="empty-cell">Chưa có profile nào. Nhấn <strong>+ New Profile</strong> để bắt đầu.</td></tr>`;
    return;
  }

  tbody.innerHTML = state.profiles
    .map((p) => {
      const isRunning = p.status === "running";
      const badge = isRunning
        ? `<span class="badge badge-running">● Đang chạy${p.pid ? ` (${p.pid})` : ""}</span>`
        : `<span class="badge badge-stopped">○ Đã dừng</span>`;

      const proxyText = p.proxy
        ? `<div>${escapeHtml(p.proxy.protocol.toUpperCase())} ${escapeHtml(p.proxy.host)}:${p.proxy.port}</div>
           <div class="profile-id">${p.country_code ? `Quốc gia: ${escapeHtml(p.country_code)}` : "Chưa xác minh"}${p.local_proxy_port ? ` • fwd:${p.local_proxy_port}` : ""}</div>`
        : `<span class="muted">Direct</span>`;

      const tagsHtml = (p.tags || [])
        .map((t) => `<span class="tag">${escapeHtml(t)}</span>`)
        .join("");

      return `
        <tr>
          <td>
            <div class="profile-name">${escapeHtml(p.name)}</div>
            <div class="profile-id">${escapeHtml(p.id.slice(0, 8))}…${p.humanize ? " • humanize" : ""}</div>
          </td>
          <td>${badge}</td>
          <td>${proxyText}</td>
          <td>${tagsHtml || `<span class="muted">—</span>`}</td>
          <td class="notes-cell" title="${escapeHtml(p.notes)}">${escapeHtml(p.notes || "—")}</td>
          <td>
            <div class="actions-cell">
              ${
                isRunning
                  ? `<button class="btn btn-stop btn-sm" data-action="stop" data-id="${escapeHtml(p.id)}">Stop</button>`
                  : `<button class="btn btn-start btn-sm" data-action="start" data-id="${escapeHtml(p.id)}">Start</button>`
              }
              <button class="btn-icon" title="Chỉnh sửa" data-action="edit" data-id="${escapeHtml(p.id)}">✎</button>
              <button class="btn-icon" title="Nhân bản" data-action="clone" data-id="${escapeHtml(p.id)}">⧉</button>
              <button class="btn-icon danger" title="Xóa" data-action="delete" data-id="${escapeHtml(p.id)}">🗑</button>
            </div>
          </td>
        </tr>`;
    })
    .join("");
}

async function checkLocalApi() {
  const pill = $("api-status");
  const text = $("api-status-text");
  try {
    const res = await fetch("http://127.0.0.1:5050/api/health", { cache: "no-store" });
    if (res.ok) {
      pill.classList.add("api-online");
      pill.classList.remove("api-offline");
      text.textContent = "API 127.0.0.1:5050 • ON";
      return;
    }
  } catch (_) {}
  pill.classList.remove("api-online");
  pill.classList.add("api-offline");
  text.textContent = "API 127.0.0.1:5050 • OFF";
}

async function loadSettings() {
  if (!invoke) return;
  try {
    const s = await invoke("get_settings");
    $("set-binary-path").value = s.browser_binary || "";
    $("binary-path-label").textContent = `camoufox.exe: ${s.browser_binary || "chưa cấu hình"}`;
    $("set-dirs-info").textContent = `Thư mục profiles: ${s.profiles_dir} • Local API: ${s.api_bind_addr}`;

    const banner = $("arch-warning-banner");
    const bannerText = $("arch-warning-text");
    const setWarn = $("settings-arch-warning");

    if (!s.binary_exists) {
      const msg = "Không tìm thấy camoufox.exe. Hãy mở ⚙ Settings để trỏ tới file camoufox.exe.";
      bannerText.textContent = msg;
      banner.classList.remove("hidden");
      setWarn.textContent = msg;
      setWarn.classList.remove("hidden");
    } else if (s.is_i686_warning) {
      const msg =
        "Phát hiện bản 32-bit (win.i686) của Camoufox 159.0-beta.43 — bản này bị crash 0x80000003 trong xul.dll trên Windows 64-bit. Hãy tải bản 64-bit camoufox-159.0-beta.43-win.x86_64.zip và cập nhật lại trong ⚙ Settings.";
      bannerText.textContent = msg;
      banner.classList.remove("hidden");
      setWarn.textContent = msg;
      setWarn.classList.remove("hidden");
    } else {
      banner.classList.add("hidden");
      setWarn.classList.add("hidden");
    }
  } catch (_) {}
}

function switchTab(tabId) {
  document.querySelectorAll(".tab").forEach((t) => {
    t.classList.toggle("active", t.dataset.tab === tabId);
  });
  document.querySelectorAll(".tab-pane").forEach((p) => {
    p.classList.toggle("active", p.id === tabId);
  });
}

function openModal(id) {
  $(id).classList.remove("hidden");
}

function closeModal(id) {
  $(id).classList.add("hidden");
}

async function openProfileModal(profile = null) {
  state.editingId = profile ? profile.id : null;
  state.editingMeta = null;
  $("profile-modal-title").textContent = profile ? `Sửa Profile: ${profile.name}` : "Tạo Profile Mới";
  $("pf-name").value = profile ? profile.name : "";
  $("pf-tags").value = profile ? (profile.tags || []).join(", ") : "";
  $("pf-notes").value = profile ? profile.notes || "" : "";
  $("pf-humanize").checked = profile ? Boolean(profile.humanize) : false;
  fillProxyForm(profile ? profile.proxy : null);

  const testBox = $("proxy-test-result");
  testBox.classList.add("hidden");
  testBox.textContent = "";

  // Config & Cookies tabs are ALWAYS enabled (both Create & Edit)
  $("tab-btn-config").disabled = false;
  $("tab-btn-cookies").disabled = false;
  $("tab-btn-extensions").disabled = !profile;
  $("btn-save-config").disabled = !profile;
  $("cookies-mode-note").textContent = profile
    ? "Nhấn 'Lưu Cookie JSON' để ghi trực tiếp vào cookies.json của profile."
    : "Cookie dán hoặc chọn file ở đây sẽ được lưu tự động ngay khi bạn nhấn 'Lưu Profile'.";

  switchTab("tab-general");
  openModal("profile-modal");

  if (profile && invoke) {
    try {
      const cfg = await invoke("get_profile_config", { id: profile.id });
      state.editingMeta = { profile_id: cfg.profile_id, created_at: cfg.created_at };
      fillConfigForm(cfg);
    } catch (_) {
      fillConfigForm(null);
    }
    try {
      const cookies = await invoke("export_cookies", { id: profile.id });
      $("pf-cookies-json").value = JSON.stringify(cookies, null, 2);
    } catch (_) {
      $("pf-cookies-json").value = "[]";
    }
    await refreshExtensions(profile.id);
  } else {
    const randIdx = Math.floor(Math.random() * WINDOWS_PRESETS.length);
    applyPresetToConfigForm(randIdx);
    fillConfigForm(readConfigFromForm());
    $("pf-cookies-json").value = "";
    $("pf-ext-list").innerHTML = `<li class="muted">Lưu profile trước để cài đặt extension .xpi.</li>`;
  }
}

async function refreshExtensions(profileId) {
  const list = $("pf-ext-list");
  try {
    const items = await invoke("list_extensions", { id: profileId });
    if (!items || items.length === 0) {
      list.innerHTML = `<li class="muted">Chưa có extension nào.</li>`;
      return;
    }
    list.innerHTML = items
      .map(
        (ext) =>
          `<li><span>${escapeHtml(ext.filename)}</span><span class="muted">${formatBytes(ext.size_bytes)}</span></li>`
      )
      .join("");
  } catch (err) {
    list.innerHTML = `<li class="muted">Lỗi đọc danh sách: ${escapeHtml(err)}</li>`;
  }
}

async function saveProfile() {
  const name = $("pf-name").value.trim();
  if (!name) {
    showToast("Vui lòng nhập Tên Profile.", "warn");
    switchTab("tab-general");
    return;
  }
  let proxy = null;
  try {
    proxy = readProxyFromForm();
  } catch (err) {
    showToast(err.message, "warn");
    switchTab("tab-general");
    return;
  }

  let configObj;
  try {
    configObj = readConfigFromForm();
  } catch (err) {
    showToast(`Cấu hình Windows chưa hợp lệ: ${err.message}`, "warn");
    return;
  }

  let cookiesObj = null;
  const cookiesRaw = $("pf-cookies-json").value.trim();
  if (!state.editingId && cookiesRaw) {
    try {
      cookiesObj = JSON.parse(cookiesRaw);
    } catch (err) {
      showToast(`Cookie JSON không hợp lệ: ${err.message}`, "warn");
      switchTab("tab-cookies");
      return;
    }
  }

  const tags = $("pf-tags")
    .value.split(",")
    .map((t) => t.trim())
    .filter(Boolean);
  const notes = $("pf-notes").value.trim();
  const humanize = $("pf-humanize").checked;

  try {
    if (state.editingId) {
      await invoke("update_profile", {
        id: state.editingId,
        input: { name, proxy, tags, notes, humanize },
      });
      await invoke("update_profile_config", { id: state.editingId, config: configObj });
      showToast(`Đã cập nhật profile "${name}" và cấu hình Windows.`);
    } else {
      await invoke("create_profile", {
        input: { name, proxy, tags, notes, humanize, config: configObj, cookies: cookiesObj },
      });
      showToast(`Đã tạo profile "${name}" với cấu hình Windows đã chọn.`);
    }
    closeModal("profile-modal");
    await refreshProfiles();
  } catch (err) {
    showToast(`Lưu profile thất bại: ${err}`, "error");
  }
}

async function handleTableAction(e) {
  const btn = e.target.closest("[data-action]");
  if (!btn) return;
  const { action, id } = btn.dataset;
  const profile = state.profiles.find((p) => p.id === id);

  if (action === "start") {
    btn.disabled = true;
    btn.textContent = "...";
    try {
      const res = await invoke("start_profile", { id });
      showToast(
        `Đã mở "${profile?.name || id}" (PID ${res.pid}${res.resolved_ip ? ` • IP ${res.resolved_ip} / ${res.country_code}` : ""}).`,
        "success",
        5000
      );
    } catch (err) {
      showToast(String(err), "error", 8500);
    } finally {
      await refreshProfiles();
    }
  } else if (action === "stop") {
    btn.disabled = true;
    btn.textContent = "...";
    try {
      await invoke("stop_profile", { id });
      showToast(`Đã đóng sạch "${profile?.name || id}" (Job Object + Forwarder).`);
    } catch (err) {
      showToast(`Lỗi dừng profile: ${err}`, "error");
    } finally {
      await refreshProfiles();
    }
  } else if (action === "edit" && profile) {
    await openProfileModal(profile);
  } else if (action === "clone") {
    try {
      await invoke("clone_profile", { id });
      showToast(`Đã nhân bản profile "${profile?.name || id}".`);
      await refreshProfiles();
    } catch (err) {
      showToast(`Nhân bản thất bại: ${err}`, "error");
    }
  } else if (action === "delete") {
    if (!confirm(`Xóa profile "${profile?.name || id}" và toàn bộ thư mục dữ liệu cục bộ?`)) {
      return;
    }
    try {
      await invoke("delete_profile", { id });
      showToast("Đã xóa profile và dọn sạch thư mục.");
      await refreshProfiles();
    } catch (err) {
      showToast(`Xóa thất bại: ${err}`, "error");
    }
  }
}

document.addEventListener("DOMContentLoaded", () => {
  $("btn-new-profile").addEventListener("click", () => openProfileModal(null));
  $("btn-save-profile").addEventListener("click", saveProfile);
  $("profiles-tbody").addEventListener("click", handleTableAction);

  $("cfg-preset").addEventListener("change", (e) => {
    applyPresetToConfigForm(parseInt(e.target.value, 10));
  });
  $("btn-random-preset").addEventListener("click", () => {
    const idx = Math.floor(Math.random() * WINDOWS_PRESETS.length);
    applyPresetToConfigForm(idx);
    showToast("Đã tạo cấu hình Windows ngẫu nhiên.", "success", 2200);
  });

  // Live sync structured form -> raw JSON
  [
    "cfg-ua", "cfg-screen-w", "cfg-screen-h", "cfg-avail-w", "cfg-avail-h",
    "cfg-color-depth", "cfg-dpr", "cfg-cores", "cfg-ram", "cfg-debug-port",
    "cfg-webgl-vendor", "cfg-webgl-renderer", "cfg-timezone", "cfg-accept-lang",
    "cfg-lat", "cfg-lon", "cfg-accuracy", "cfg-net-block", "cfg-net-rdns",
    "cfg-net-webrtc", "cfg-net-tel", "pf-humanize",
  ].forEach((id) => {
    $(id).addEventListener("input", syncJsonFromConfigForm);
    $(id).addEventListener("change", syncJsonFromConfigForm);
  });

  $("btn-sync-from-json").addEventListener("click", () => {
    try {
      const parsed = JSON.parse($("pf-config-json").value);
      fillConfigForm(parsed);
      showToast("Đã áp dụng JSON vào form.");
    } catch (err) {
      showToast(`JSON không hợp lệ: ${err.message}`, "error");
    }
  });

  $("btn-settings").addEventListener("click", async () => {
    await loadSettings();
    openModal("settings-modal");
  });

  $("btn-save-settings").addEventListener("click", async () => {
    const path = $("set-binary-path").value.trim();
    try {
      await invoke("set_browser_binary", { path });
      await loadSettings();
      closeModal("settings-modal");
      showToast("Đã lưu đường dẫn camoufox.exe.");
    } catch (err) {
      showToast(`Không lưu được cấu hình: ${err}`, "error");
    }
  });

  $("search-input").addEventListener("input", () => {
    clearTimeout(state.searchTimer);
    state.searchTimer = setTimeout(refreshProfiles, 180);
  });

  document.querySelectorAll("[data-close]").forEach((btn) => {
    btn.addEventListener("click", () => closeModal(btn.dataset.close));
  });

  document.querySelectorAll(".tab").forEach((tab) => {
    tab.addEventListener("click", () => {
      if (!tab.disabled) switchTab(tab.dataset.tab);
    });
  });

  $("btn-test-proxy").addEventListener("click", async () => {
    const box = $("proxy-test-result");
    let proxy;
    try {
      proxy = readProxyFromForm();
      if (!proxy) {
        box.className = "test-result err";
        box.textContent = "Hãy chọn Protocol (HTTP/HTTPS/SOCKS5) trước khi kiểm tra.";
        box.classList.remove("hidden");
        return;
      }
    } catch (err) {
      box.className = "test-result err";
      box.textContent = err.message;
      box.classList.remove("hidden");
      return;
    }
    box.className = "test-result";
    box.textContent = "Đang kiểm tra kết nối Proxy...";
    box.classList.remove("hidden");
    try {
      const geo = await invoke("test_proxy", { proxy });
      box.className = "test-result ok";
      box.textContent = `✓ Proxy sống — IP: ${geo.ip} | Quốc gia: ${geo.country_code} | Timezone: ${geo.timezone} | Lang: ${geo.accept_language}`;
      // Auto-fill locale fields on the Config tab so user sees what matches the proxy
      $("cfg-timezone").value = geo.timezone;
      $("cfg-accept-lang").value = geo.accept_language;
      $("cfg-lat").value = geo.latitude;
      $("cfg-lon").value = geo.longitude;
      syncJsonFromConfigForm();
    } catch (err) {
      box.className = "test-result err";
      box.textContent = `✕ Kill-Switch chặn: ${err}`;
    }
  });

  $("btn-save-config").addEventListener("click", async () => {
    if (!state.editingId) return;
    try {
      const parsed = JSON.parse($("pf-config-json").value);
      await invoke("update_profile_config", { id: state.editingId, config: parsed });
      fillConfigForm(parsed);
      showToast("Đã lưu profile_config.json.");
    } catch (err) {
      showToast(`JSON không hợp lệ hoặc lỗi lưu: ${err}`, "error");
    }
  });

  $("btn-import-cookies").addEventListener("click", async () => {
    if (!state.editingId) {
      showToast("Cookie sẽ được lưu khi bạn nhấn 'Lưu Profile'.", "warn");
      return;
    }
    try {
      const cookies = JSON.parse($("pf-cookies-json").value);
      const count = await invoke("import_cookies", { id: state.editingId, cookies });
      showToast(`Đã nhập ${count} cookie(s) vào profile.`);
    } catch (err) {
      showToast(`Lỗi nhập Cookie JSON: ${err}`, "error");
    }
  });

  $("btn-export-cookies").addEventListener("click", async () => {
    if (!state.editingId) {
      showToast("Chưa có cookie đã lưu để xuất.", "warn");
      return;
    }
    try {
      const cookies = await invoke("export_cookies", { id: state.editingId });
      const text = JSON.stringify(cookies, null, 2);
      $("pf-cookies-json").value = text;
      const blob = new Blob([text], { type: "application/json" });
      const url = URL.createObjectURL(blob);
      const a = document.createElement("a");
      a.href = url;
      a.download = `cookies-${state.editingId.slice(0, 8)}.json`;
      a.click();
      URL.revokeObjectURL(url);
      showToast("Đã xuất file Cookie JSON.");
    } catch (err) {
      showToast(`Lỗi xuất Cookie: ${err}`, "error");
    }
  });

  $("pf-cookies-file").addEventListener("change", async (e) => {
    const file = e.target.files?.[0];
    if (!file) return;
    $("pf-cookies-json").value = await file.text();
    e.target.value = "";
  });

  $("btn-install-ext").addEventListener("click", async () => {
    if (!state.editingId) return;
    const sourcePath = $("pf-ext-path").value.trim();
    if (!sourcePath) {
      showToast("Nhập đường dẫn file .xpi cục bộ.", "warn");
      return;
    }
    try {
      const ext = await invoke("install_extension", { id: state.editingId, sourcePath });
      $("pf-ext-path").value = "";
      showToast(`Đã cài extension ${ext.filename} (${formatBytes(ext.size_bytes)}).`);
      await refreshExtensions(state.editingId);
    } catch (err) {
      showToast(`Cài extension thất bại: ${err}`, "error");
    }
  });

  refreshProfiles();
  loadSettings();
  checkLocalApi();
  setInterval(checkLocalApi, 5000);
});

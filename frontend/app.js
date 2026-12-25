const { invoke } = window.__TAURI__.core;

const state = {
  steamDir: null,
  steamRunning: false,
  accounts: [],
  accountsError: null,
  savedIdleGames: [],
  runningIdle: [],
  libraryGames: [],
  libraryLoaded: false,
  libraryNote: null,
  editingRemarkSteamId: null,
  // Achievements modal state
  achAppId: null,
  achAppName: "",
  achItems: [],
  achCheckedMap: new Map(),
  // Cloud modal state
  cloudAppId: null,
  cloudAppName: "",
  cloudSnapshot: null,
};

function $(id) {
  return document.getElementById(id);
}

function escapeHtml(str) {
  return String(str ?? "")
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function showToast(msg, type = "info") {
  const el = document.createElement("div");
  el.className = `toast ${type}`;
  el.textContent = msg;
  $("toastContainer").appendChild(el);
  setTimeout(() => el.remove(), 3800);
}

function formatDuration(startedAtSec) {
  const elapsed = Math.max(0, Math.floor(Date.now() / 1000) - startedAtSec);
  const h = String(Math.floor(elapsed / 3600)).padStart(2, "0");
  const m = String(Math.floor((elapsed % 3600) / 60)).padStart(2, "0");
  const s = String(elapsed % 60).padStart(2, "0");
  return `${h}:${m}:${s}`;
}

function formatTimestamp(ts) {
  if (!ts) return "未知";
  const d = new Date(ts * 1000);
  const pad = (n) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function formatBytes(bytes) {
  if (!bytes || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB"];
  let i = 0;
  let v = bytes;
  while (v >= 1024 && i < units.length - 1) {
    v /= 1024;
    i++;
  }
  return `${v.toFixed(i === 0 ? 0 : 1)} ${units[i]}`;
}

async function refreshStatus() {
  try {
    const data = await invoke("get_status");
    state.steamDir = data.steam_dir;
    state.steamRunning = data.steam_running;
    state.accounts = data.accounts || [];
    state.accountsError = data.accounts_error;
    state.savedIdleGames = data.saved_idle_games || [];
    state.runningIdle = data.running_idle || [];
    renderAll();
  } catch (err) {
    showToast(`刷新失败: ${err}`, "error");
  }
}

async function loadLibrary() {
  $("btnLoadLibrary").disabled = true;
  $("btnLoadLibrary").textContent = "扫描中…";
  try {
    const res = await invoke("get_library_games");
    state.libraryGames = res.games || [];
    state.libraryNote = res.note;
    state.libraryLoaded = true;
    renderTopbar();
    renderLibrary();
  } catch (err) {
    showToast(`扫描游戏库失败: ${err}`, "error");
  } finally {
    $("btnLoadLibrary").disabled = false;
    $("btnLoadLibrary").textContent = "↻ 扫描游戏库";
  }
}

function renderTopbar() {
  const pill = $("steamStatusPill");
  const text = $("steamStatusText");
  pill.className = `status-pill ${state.steamRunning ? "online" : "offline"}`;
  text.textContent = state.steamRunning ? "Steam 运行中" : "Steam 未运行";

  $("steamDirLabel").textContent = state.steamDir ? "已配置 Steam" : "设置 Steam 路径";
  $("btnSteamDir").title = state.steamDir || "点击手动设置 Steam 目录";

  $("accountCountBadge").textContent = String(state.accounts.length);
  $("libraryCountBadge").textContent = String(state.libraryGames.length);
  $("idleRunningBadge").textContent = String(state.runningIdle.length);
}

function renderAccounts() {
  const errEl = $("accountsError");
  const grid = $("accountsGrid");

  if (state.accountsError) {
    errEl.textContent = state.accountsError;
    errEl.classList.remove("hidden");
  } else {
    errEl.classList.add("hidden");
  }

  if (state.accounts.length === 0) {
    grid.innerHTML = `<div class="empty-state">暂无已保存的 Steam 账号记录。</div>`;
    return;
  }

  grid.innerHTML = state.accounts
    .map((acc) => {
      const display = acc.remark || acc.persona_name || acc.account_name;
      const avatarHtml = acc.avatar_data_url
        ? `<img class="avatar" src="${acc.avatar_data_url}" alt="" />`
        : `<div class="avatar">${escapeHtml(display.charAt(0).toUpperCase())}</div>`;
      const recentBadge = acc.most_recent ? `<span class="tag tag-recent">最近登录</span>` : "";
      const subParts = [acc.account_name];
      if (acc.remark && acc.persona_name && acc.remark !== acc.persona_name) {
        subParts.push(acc.persona_name);
      }
      subParts.push(formatTimestamp(acc.timestamp));

      return `
        <div class="account-card ${acc.most_recent ? "recent" : ""}">
          <div class="account-top">
            ${avatarHtml}
            <div class="account-meta">
              <div class="account-name-row">
                <span class="account-display" title="${escapeHtml(display)}">${escapeHtml(display)}</span>
                ${recentBadge}
              </div>
              <div class="account-sub" title="${escapeHtml(subParts.join(" · "))}">${escapeHtml(subParts.join(" · "))}</div>
            </div>
          </div>
          <div class="account-actions">
            <button class="btn btn-primary btn-sm" data-action="switch" data-account="${escapeHtml(acc.account_name)}">
              ⚡ 切换账号
            </button>
            <button class="btn btn-secondary btn-sm" data-action="shortcut"
              data-steam-id="${escapeHtml(acc.steam_id)}"
              data-account="${escapeHtml(acc.account_name)}"
              data-display="${escapeHtml(display)}">
              🖥 桌面快捷方式
            </button>
            <button class="btn btn-ghost btn-sm" data-action="remark"
              data-steam-id="${escapeHtml(acc.steam_id)}"
              data-account="${escapeHtml(acc.account_name)}"
              data-remark="${escapeHtml(acc.remark)}">
              ✎ 备注
            </button>
            <button class="btn btn-ghost btn-sm" data-action="delete"
              data-steam-id="${escapeHtml(acc.steam_id)}"
              data-account="${escapeHtml(acc.account_name)}" title="从本地记录移除">
              🗑
            </button>
          </div>
        </div>
      `;
    })
    .join("");
}

function renderLibrary() {
  const noteEl = $("libraryNote");
  const grid = $("libraryGrid");

  if (state.libraryNote) {
    noteEl.textContent = state.libraryNote;
    noteEl.classList.remove("hidden");
  } else {
    noteEl.classList.add("hidden");
  }

  if (!state.libraryLoaded) {
    grid.innerHTML = `<div class="empty-state">点击右上角「扫描游戏库」加载账号已拥有游戏（支持成就解锁、云存档管理、本地存档备份与一键挂机）。</div>`;
    return;
  }

  const kw = ($("inputSearchLibrary").value || "").trim().toLowerCase();
  const onlyInstalled = $("chkOnlyInstalled").checked;
  const onlyCloud = $("chkOnlyCloud").checked;
  const savedSet = new Set(state.savedIdleGames.map((g) => g.app_id));

  const filtered = state.libraryGames.filter((g) => {
    if (onlyInstalled && !g.installed) return false;
    if (onlyCloud && !g.has_cloud) return false;
    if (kw && !g.name.toLowerCase().includes(kw) && !String(g.app_id).includes(kw)) return false;
    return true;
  });

  if (filtered.length === 0) {
    grid.innerHTML = `<div class="empty-state">没有匹配的游戏。</div>`;
    return;
  }

  // Cap DOM render to first 200 matches to stay instantaneous even on 3000+ game libraries
  const visible = filtered.slice(0, 200);
  const extraHint =
    filtered.length > 200
      ? `<div class="empty-state">当前匹配 ${filtered.length} 款游戏，已显示前 200 款，请输入关键词进一步筛选。</div>`
      : "";

  grid.innerHTML =
    visible
      .map((g) => {
        const added = savedSet.has(g.app_id);
        return `
          <div class="game-card">
            <div>
              <div class="game-header">
                <span class="game-title" title="${escapeHtml(g.name)}">${escapeHtml(g.name)}</span>
                <div style="display:flex;gap:4px;flex-shrink:0">
                  ${g.installed ? `<span class="tag tag-installed">已安装</span>` : `<span class="tag">未安装</span>`}
                  ${g.has_cloud ? `<span class="tag tag-cloud">云存档</span>` : ""}
                </div>
              </div>
              <div class="game-meta">AppID: ${g.app_id}</div>
            </div>
            <div class="game-actions">
              <button class="btn ${added ? "btn-ghost" : "btn-secondary"} btn-sm"
                data-lib-action="add-idle" data-appid="${g.app_id}" data-name="${escapeHtml(g.name)}" ${added ? "disabled" : ""}>
                ${added ? "已加挂机" : "＋ 挂机"}
              </button>
              <button class="btn btn-secondary btn-sm" data-lib-action="achievements" data-appid="${g.app_id}" data-name="${escapeHtml(g.name)}">
                🏆 成就
              </button>
              <button class="btn btn-secondary btn-sm" data-lib-action="cloud" data-appid="${g.app_id}" data-name="${escapeHtml(g.name)}">
                ☁ 云存档
              </button>
              <button class="btn btn-ghost btn-sm" data-lib-action="backup" data-appid="${g.app_id}" data-install="${escapeHtml(g.install_path || "")}">
                💾 备份存档
              </button>
              ${
                g.installed
                  ? `<button class="btn btn-ghost btn-sm" data-lib-action="launch" data-appid="${g.app_id}" title="启动游戏">▶</button>`
                  : ""
              }
            </div>
          </div>
        `;
      })
      .join("") + extraHint;
}

function renderIdleList() {
  const runningMap = new Map(state.runningIdle.map((r) => [r.app_id, r]));
  $("idleCountText").textContent = `(运行中 ${state.runningIdle.length} / 已保存 ${state.savedIdleGames.length})`;

  const list = $("idleList");
  if (state.savedIdleGames.length === 0) {
    list.innerHTML = `<div class="empty-state">尚未添加挂机游戏。可在上方输入 AppID 添加，或在「游戏库」中一键加入。</div>`;
    return;
  }

  list.innerHTML = state.savedIdleGames
    .map((g) => {
      const running = runningMap.get(g.app_id);
      const timerHtml = running
        ? `<span class="idle-timer" data-started="${running.started_at}">● ${formatDuration(running.started_at)}</span>`
        : "";
      return `
        <div class="idle-row ${running ? "running" : ""}">
          <div class="idle-info">
            <div class="idle-title">${escapeHtml(g.name)} ${timerHtml}</div>
            <div class="idle-sub">AppID: ${g.app_id}</div>
          </div>
          <div class="idle-controls">
            ${
              running
                ? `<button class="btn btn-danger btn-sm" data-idle-action="stop" data-appid="${g.app_id}">■ 停止</button>`
                : `<button class="btn btn-primary btn-sm" data-idle-action="start" data-appid="${g.app_id}" data-name="${escapeHtml(g.name)}">▶ 开始挂机</button>`
            }
            <button class="btn btn-ghost btn-sm" data-idle-action="remove" data-appid="${g.app_id}" title="移除">✕</button>
          </div>
        </div>
      `;
    })
    .join("");
}

function renderAll() {
  renderTopbar();
  renderAccounts();
  renderLibrary();
  renderIdleList();
}

// --- Achievements Modal ---
async function openAchievementsModal(appId, appName) {
  state.achAppId = appId;
  state.achAppName = appName || `App ${appId}`;
  state.achItems = [];
  state.achCheckedMap = new Map();
  $("achModalTitle").textContent = `🏆 成就管理 — ${state.achAppName}`;
  $("achModalSub").textContent = `AppID: ${appId} · 加载中…`;
  $("inputSearchAch").value = "";
  $("achList").innerHTML = `<div class="empty-state">正在连接 Steam 读取成就列表…</div>`;
  $("modalAchievements").classList.remove("hidden");

  try {
    const items = await invoke("get_achievements", { appId });
    state.achItems = items || [];
    state.achItems.forEach((a) => state.achCheckedMap.set(a.id, a.unlocked));
    renderAchievementsList();
  } catch (err) {
    $("achModalSub").textContent = `加载失败`;
    $("achList").innerHTML = `<div class="alert">${escapeHtml(String(err))}</div>`;
  }
}

function renderAchievementsList() {
  const kw = ($("inputSearchAch").value || "").trim().toLowerCase();
  const unlockedCount = state.achItems.filter((a) => state.achCheckedMap.get(a.id)).length;
  $("achModalSub").textContent = `AppID: ${state.achAppId} · 已勾选 ${unlockedCount} / ${state.achItems.length}`;

  const filtered = state.achItems.filter(
    (a) =>
      !kw ||
      a.name.toLowerCase().includes(kw) ||
      a.description.toLowerCase().includes(kw) ||
      a.id.toLowerCase().includes(kw)
  );

  if (filtered.length === 0) {
    $("achList").innerHTML = `<div class="empty-state">该游戏没有可显示的成就（或无匹配结果）。</div>`;
    return;
  }

  $("achList").innerHTML = filtered
    .map((a) => {
      const checked = !!state.achCheckedMap.get(a.id);
      return `
        <label class="ach-row ${checked ? "unlocked" : ""}">
          <div class="ach-left">
            <input type="checkbox" data-ach-id="${escapeHtml(a.id)}" ${checked ? "checked" : ""} ${a.protected ? "disabled" : ""} />
            <div style="min-width:0">
              <div class="ach-name">
                ${escapeHtml(a.name)}
                ${a.protected ? `<span class="tag tag-protected">受保护</span>` : ""}
              </div>
              <div class="ach-desc">${escapeHtml(a.description || a.id)}</div>
            </div>
          </div>
          <div class="ach-meta">${a.unlocked && a.unlock_time ? formatTimestamp(a.unlock_time) : checked ? "待解锁" : "未解锁"}</div>
        </label>
      `;
    })
    .join("");
}

// --- Cloud Saves Modal ---
async function openCloudModal(appId, appName) {
  state.cloudAppId = appId;
  state.cloudAppName = appName || `App ${appId}`;
  state.cloudSnapshot = null;
  $("cloudModalTitle").textContent = `☁ Steam 云存档 — ${state.cloudAppName}`;
  $("cloudModalSub").textContent = `AppID: ${appId} · 加载中…`;
  $("cloudList").innerHTML = `<div class="empty-state">正在连接 Steam 读取云存档…</div>`;
  $("modalCloud").classList.remove("hidden");
  await refreshCloudModal();
}

async function refreshCloudModal() {
  if (!state.cloudAppId) return;
  try {
    const snap = await invoke("get_cloud_files", { appId: state.cloudAppId });
    state.cloudSnapshot = snap;
    const used = Math.max(0, (snap.total_bytes || 0) - (snap.available_bytes || 0));
    $("cloudModalSub").textContent = `AppID: ${state.cloudAppId} · 云同步: ${snap.app_enabled ? "已开启" : "未开启"} · 配额: ${formatBytes(used)} / ${formatBytes(snap.total_bytes)} · 共 ${snap.files.length} 个文件`;
    renderCloudList();
  } catch (err) {
    $("cloudModalSub").textContent = `加载失败`;
    $("cloudList").innerHTML = `<div class="alert">${escapeHtml(String(err))}</div>`;
  }
}

function renderCloudList() {
  const snap = state.cloudSnapshot;
  if (!snap || !snap.files || snap.files.length === 0) {
    $("cloudList").innerHTML = `<div class="empty-state">当前游戏暂无 Steam 云存档文件。</div>`;
    return;
  }
  $("cloudList").innerHTML = snap.files
    .map(
      (f) => `
      <div class="cloud-row">
        <div class="cloud-left">
          <div class="cloud-name">${escapeHtml(f.name)}</div>
          <div class="cloud-sub">${formatBytes(f.size)} · 更新于 ${formatTimestamp(f.timestamp)} · ${f.persisted ? "已同步云端" : "仅本地缓存"}</div>
        </div>
        <div class="cloud-actions">
          <button class="btn btn-secondary btn-sm" data-cloud-action="download" data-file="${escapeHtml(f.name)}">⬇ 导出</button>
          <button class="btn btn-danger btn-sm" data-cloud-action="delete" data-file="${escapeHtml(f.name)}">🗑 删除</button>
        </div>
      </div>
    `
    )
    .join("");
}

// Live tick for running idle timers
setInterval(() => {
  document.querySelectorAll(".idle-timer[data-started]").forEach((el) => {
    const started = Number(el.dataset.started);
    if (started > 0) el.textContent = `● ${formatDuration(started)}`;
  });
}, 1000);

// Tab switching
document.querySelectorAll(".tab").forEach((tab) => {
  tab.addEventListener("click", () => {
    document.querySelectorAll(".tab").forEach((t) => t.classList.remove("active"));
    document.querySelectorAll(".panel").forEach((p) => p.classList.remove("active"));
    tab.classList.add("active");
    $(`panel-${tab.dataset.tab}`).classList.add("active");
    if (tab.dataset.tab === "library" && !state.libraryLoaded && state.steamDir) {
      loadLibrary();
    }
  });
});

// Topbar events
$("btnRefresh").addEventListener("click", refreshStatus);
$("btnDataDir").addEventListener("click", async () => {
  try {
    await invoke("open_app_data_dir");
  } catch (err) {
    showToast(String(err), "error");
  }
});

$("btnSteamDir").addEventListener("click", () => {
  $("inputSteamDir").value = state.steamDir || "";
  $("modalSteamDir").classList.remove("hidden");
  $("inputSteamDir").focus();
});
$("btnCancelSteamDir").addEventListener("click", () => $("modalSteamDir").classList.add("hidden"));
$("btnSaveSteamDir").addEventListener("click", async () => {
  try {
    const saved = await invoke("set_steam_dir", { path: $("inputSteamDir").value.trim() });
    $("modalSteamDir").classList.add("hidden");
    showToast(`Steam 路径已保存: ${saved}`, "success");
    state.libraryLoaded = false;
    await refreshStatus();
  } catch (err) {
    showToast(String(err), "error");
  }
});

// Account events
$("btnNewAccount").addEventListener("click", async () => {
  try {
    await invoke("login_new_steam_account");
    showToast("已清除自动登录并重启 Steam", "success");
    setTimeout(refreshStatus, 2000);
  } catch (err) {
    showToast(String(err), "error");
  }
});

$("accountsGrid").addEventListener("click", async (e) => {
  const btn = e.target.closest("button[data-action]");
  if (!btn) return;
  const action = btn.dataset.action;

  if (action === "switch") {
    btn.disabled = true;
    try {
      await invoke("switch_steam_account", { accountName: btn.dataset.account });
      showToast(`已平滑关闭 Steam 并切换至 ${btn.dataset.account}`, "success");
      setTimeout(refreshStatus, 2500);
    } catch (err) {
      showToast(String(err), "error");
    } finally {
      btn.disabled = false;
    }
  } else if (action === "shortcut") {
    try {
      const path = await invoke("create_account_shortcut", {
        steamId: btn.dataset.steamId,
        accountName: btn.dataset.account,
        displayName: btn.dataset.display,
      });
      showToast(`已创建桌面快捷方式: ${path}`, "success");
    } catch (err) {
      showToast(String(err), "error");
    }
  } else if (action === "remark") {
    state.editingRemarkSteamId = btn.dataset.steamId;
    $("remarkTargetDesc").textContent = `账号: ${btn.dataset.account} (${btn.dataset.steamId})`;
    $("inputRemark").value = btn.dataset.remark || "";
    $("modalRemark").classList.remove("hidden");
    $("inputRemark").focus();
  } else if (action === "delete") {
    if (!confirm(`确定从本地 loginusers.vdf 移除账号「${btn.dataset.account}」吗？`)) return;
    try {
      await invoke("delete_steam_account", { steamId: btn.dataset.steamId });
      showToast("已移除本地账号记录", "success");
      await refreshStatus();
    } catch (err) {
      showToast(String(err), "error");
    }
  }
});

$("btnCancelRemark").addEventListener("click", () => $("modalRemark").classList.add("hidden"));
$("btnSaveRemark").addEventListener("click", async () => {
  if (!state.editingRemarkSteamId) return;
  try {
    await invoke("set_account_remark", {
      steamId: state.editingRemarkSteamId,
      remark: $("inputRemark").value,
    });
    $("modalRemark").classList.add("hidden");
    showToast("备注已更新", "success");
    await refreshStatus();
  } catch (err) {
    showToast(String(err), "error");
  }
});

// Library events
$("btnLoadLibrary").addEventListener("click", loadLibrary);
$("inputSearchLibrary").addEventListener("input", renderLibrary);
$("chkOnlyInstalled").addEventListener("change", renderLibrary);
$("chkOnlyCloud").addEventListener("change", renderLibrary);

$("btnQuickAch").addEventListener("click", () => {
  const id = parseInt($("inputQuickAppId").value, 10);
  if (!id || id <= 0) return showToast("请先输入有效 AppID", "error");
  openAchievementsModal(id, `App ${id}`);
});
$("btnQuickCloud").addEventListener("click", () => {
  const id = parseInt($("inputQuickAppId").value, 10);
  if (!id || id <= 0) return showToast("请先输入有效 AppID", "error");
  openCloudModal(id, `App ${id}`);
});

$("libraryGrid").addEventListener("click", async (e) => {
  const btn = e.target.closest("button[data-lib-action]");
  if (!btn) return;
  const action = btn.dataset.libAction;
  const appId = Number(btn.dataset.appid);
  const name = btn.dataset.name || `App ${appId}`;

  if (action === "add-idle") {
    try {
      state.savedIdleGames = await invoke("add_idle_game", { appId, name });
      renderLibrary();
      renderIdleList();
      showToast(`已将 ${name} 加入挂机列表`, "success");
    } catch (err) {
      showToast(String(err), "error");
    }
  } else if (action === "achievements") {
    openAchievementsModal(appId, name);
  } else if (action === "cloud") {
    openCloudModal(appId, name);
  } else if (action === "backup") {
    btn.disabled = true;
    try {
      const res = await invoke("backup_local_saves", {
        appId,
        installPath: btn.dataset.install || null,
      });
      showToast(`已备份 ${res.files_copied} 个文件 (${formatBytes(res.total_bytes)})`, "success");
      await invoke("open_folder", { path: res.backup_dir });
    } catch (err) {
      showToast(String(err), "error");
    } finally {
      btn.disabled = false;
    }
  } else if (action === "launch") {
    try {
      await invoke("launch_steam_game", { appId });
    } catch (err) {
      showToast(String(err), "error");
    }
  }
});

// Achievements modal events
$("btnCloseAch").addEventListener("click", () => $("modalAchievements").classList.add("hidden"));
$("inputSearchAch").addEventListener("input", renderAchievementsList);
$("achList").addEventListener("change", (e) => {
  const cb = e.target.closest("input[data-ach-id]");
  if (!cb) return;
  state.achCheckedMap.set(cb.dataset.achId, cb.checked);
  renderAchievementsList();
});
$("btnAchSelectAll").addEventListener("click", () => {
  state.achItems.forEach((a) => {
    if (!a.protected) state.achCheckedMap.set(a.id, true);
  });
  renderAchievementsList();
});
$("btnAchClearAll").addEventListener("click", () => {
  state.achItems.forEach((a) => {
    if (!a.protected) state.achCheckedMap.set(a.id, false);
  });
  renderAchievementsList();
});
$("btnAchSave").addEventListener("click", async () => {
  const unlock = [];
  const lock = [];
  for (const a of state.achItems) {
    if (a.protected) continue;
    const desired = !!state.achCheckedMap.get(a.id);
    if (desired && !a.unlocked) unlock.push(a.id);
    else if (!desired && a.unlocked) lock.push(a.id);
  }
  if (unlock.length === 0 && lock.length === 0) {
    return showToast("没有任何成就状态变更");
  }
  $("btnAchSave").disabled = true;
  try {
    await invoke("apply_achievements", { appId: state.achAppId, unlock, lock });
    showToast(`成就已提交：解锁 ${unlock.length} 项，反解锁 ${lock.length} 项`, "success");
    await openAchievementsModal(state.achAppId, state.achAppName);
  } catch (err) {
    showToast(String(err), "error");
  } finally {
    $("btnAchSave").disabled = false;
  }
});

// Cloud modal events
$("btnCloseCloud").addEventListener("click", () => $("modalCloud").classList.add("hidden"));
$("btnCloudRefresh").addEventListener("click", refreshCloudModal);
$("btnCloudUpload").addEventListener("click", async () => {
  const fileName = $("inputCloudRemoteName").value.trim();
  const srcPath = $("inputCloudLocalPath").value.trim().replace(/^"|"$/g, "");
  if (!fileName || !srcPath) return showToast("请填写云端文件名和本地文件路径", "error");
  try {
    await invoke("upload_cloud_file", { appId: state.cloudAppId, fileName, srcPath });
    showToast(`已上传至云端: ${fileName}`, "success");
    await refreshCloudModal();
  } catch (err) {
    showToast(String(err), "error");
  }
});
$("cloudList").addEventListener("click", async (e) => {
  const btn = e.target.closest("button[data-cloud-action]");
  if (!btn) return;
  const action = btn.dataset.cloudAction;
  const fileName = btn.dataset.file;

  if (action === "download") {
    try {
      const savedPath = await invoke("download_cloud_file", { appId: state.cloudAppId, fileName });
      showToast(`已导出到: ${savedPath}`, "success");
      await invoke("open_folder", { path: savedPath });
    } catch (err) {
      showToast(String(err), "error");
    }
  } else if (action === "delete") {
    if (!confirm(`确定删除云端文件「${fileName}」吗？此操作不可恢复。`)) return;
    try {
      await invoke("delete_cloud_file", { appId: state.cloudAppId, fileName });
      showToast(`已删除云存档: ${fileName}`, "success");
      await refreshCloudModal();
    } catch (err) {
      showToast(String(err), "error");
    }
  }
});

// Idle events
$("btnAddIdle").addEventListener("click", async () => {
  const appId = parseInt($("inputAppId").value, 10);
  const name = $("inputAppName").value.trim();
  if (!appId || appId <= 0) return showToast("请输入有效的数字 AppID", "error");
  try {
    state.savedIdleGames = await invoke("add_idle_game", { appId, name });
    $("inputAppId").value = "";
    $("inputAppName").value = "";
    renderIdleList();
    renderLibrary();
    showToast(`已添加 AppID ${appId}`, "success");
  } catch (err) {
    showToast(String(err), "error");
  }
});

$("idleList").addEventListener("click", async (e) => {
  const btn = e.target.closest("button[data-idle-action]");
  if (!btn) return;
  const action = btn.dataset.idleAction;
  const appId = Number(btn.dataset.appid);

  if (action === "start") {
    btn.disabled = true;
    try {
      state.runningIdle = await invoke("start_idle_game", { appId, name: btn.dataset.name });
      renderTopbar();
      renderIdleList();
      showToast(`开始挂机 AppID ${appId}`, "success");
    } catch (err) {
      showToast(String(err), "error");
      btn.disabled = false;
    }
  } else if (action === "stop") {
    state.runningIdle = await invoke("stop_idle_game", { appId });
    renderTopbar();
    renderIdleList();
  } else if (action === "remove") {
    try {
      state.savedIdleGames = await invoke("remove_idle_game", { appId });
      await refreshStatus();
    } catch (err) {
      showToast(String(err), "error");
    }
  }
});

$("btnStartAll").addEventListener("click", async () => {
  const runningIds = new Set(state.runningIdle.map((r) => r.app_id));
  let started = 0;
  for (const g of state.savedIdleGames) {
    if (runningIds.has(g.app_id)) continue;
    try {
      state.runningIdle = await invoke("start_idle_game", { appId: g.app_id, name: g.name });
      started++;
    } catch (err) {
      showToast(`AppID ${g.app_id} 启动失败: ${err}`, "error");
      break;
    }
  }
  renderTopbar();
  renderIdleList();
  if (started > 0) showToast(`已启动 ${started} 个挂机游戏`, "success");
});

$("btnStopAll").addEventListener("click", async () => {
  state.runningIdle = await invoke("stop_all_idle_games");
  renderTopbar();
  renderIdleList();
  showToast("已停止全部挂机进程", "success");
});

// Initial load
refreshStatus();

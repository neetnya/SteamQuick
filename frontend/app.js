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
  libraryFilter: "all",
  editingRemarkSteamId: null,
  achAppId: null,
  achAppName: "",
  achItems: [],
  achCheckedMap: new Map(),
  cloudAppId: null,
  cloudAppName: "",
  cloudSnapshot: null,
};

const POSTER_GRADIENTS = [
  ["#2563eb", "#1e3a8a"],
  ["#0891b2", "#164e63"],
  ["#4f46e5", "#312e81"],
  ["#0d9488", "#134e4a"],
  ["#ea580c", "#7c2d12"],
  ["#7c3aed", "#4c1d95"],
  ["#db2777", "#831843"],
  ["#475569", "#1e293b"],
];

const CLOUD_ICON_SVG = `<span class="cloud-icon" title="支持 Steam 云存档" aria-label="支持 Steam 云存档"><svg viewBox="0 0 20 20" width="13" height="13" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M5.5 15h9.2a3.3 3.3 0 0 0 .5-6.56A4.7 4.7 0 0 0 6.1 7.2 3.6 3.6 0 0 0 5.5 15Z"/></svg></span>`;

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

// --- Modal helpers with strict scroll isolation ---
function syncModalScrollLock() {
  const anyOpen = document.querySelector(".modal-backdrop:not(.hidden)") !== null;
  document.body.classList.toggle("modal-open", anyOpen);
}

function openModal(id) {
  hideContextMenu();
  $(id).classList.remove("hidden");
  syncModalScrollLock();
}

function closeModal(id) {
  $(id).classList.add("hidden");
  syncModalScrollLock();
}

// Block wheel scroll chaining on all modal backdrops
document.querySelectorAll(".modal-backdrop").forEach((backdrop) => {
  backdrop.addEventListener(
    "wheel",
    (e) => {
      const scroller = e.target.closest(".modal-scroll-list");
      if (!scroller) {
        e.preventDefault();
        return;
      }
      const atTop = scroller.scrollTop <= 0 && e.deltaY < 0;
      const atBottom =
        scroller.scrollTop + scroller.clientHeight >= scroller.scrollHeight - 1 && e.deltaY > 0;
      if (atTop || atBottom || scroller.scrollHeight <= scroller.clientHeight) {
        e.preventDefault();
      }
    },
    { passive: false }
  );

  backdrop.addEventListener("mousedown", (e) => {
    if (e.target === backdrop) {
      closeModal(backdrop.id);
    }
  });
});

// --- Floating Context Menu ---
const ctxMenu = $("contextMenu");

function hideContextMenu() {
  ctxMenu.classList.add("hidden");
  ctxMenu.innerHTML = "";
}

function showContextMenu(x, y, items) {
  ctxMenu.innerHTML = "";
  for (const item of items) {
    if (item.sep) {
      const sep = document.createElement("div");
      sep.className = "context-sep";
      ctxMenu.appendChild(sep);
      continue;
    }
    const btn = document.createElement("button");
    btn.className = `context-item${item.danger ? " danger" : ""}`;
    btn.textContent = item.label;
    btn.disabled = !!item.disabled;
    btn.addEventListener("click", async () => {
      hideContextMenu();
      if (item.onClick) await item.onClick();
    });
    ctxMenu.appendChild(btn);
  }
  ctxMenu.classList.remove("hidden");
  const rect = ctxMenu.getBoundingClientRect();
  const clampedX = Math.min(x, window.innerWidth - rect.width - 10);
  const clampedY = Math.min(y, window.innerHeight - rect.height - 10);
  ctxMenu.style.left = `${Math.max(8, clampedX)}px`;
  ctxMenu.style.top = `${Math.max(8, clampedY)}px`;
}

document.addEventListener("mousedown", (e) => {
  if (!ctxMenu.classList.contains("hidden") && !e.target.closest("#contextMenu")) {
    hideContextMenu();
  }
});
window.addEventListener("blur", hideContextMenu);
window.addEventListener("resize", hideContextMenu);
document.querySelector(".content").addEventListener("scroll", hideContextMenu);

// --- Data loading ---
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
    $("btnLoadLibrary").textContent = "扫描游戏库";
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

// --- C# Vertical Account Cards ---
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
    grid.innerHTML = `<div class="empty-state">暂无账号记录</div>`;
    return;
  }

  grid.innerHTML = state.accounts
    .map((acc) => {
      const display = acc.remark || acc.persona_name || acc.account_name;
      const mediaHtml = acc.avatar_data_url
        ? `<img src="${acc.avatar_data_url}" alt="" />`
        : `<div class="account-avatar-fallback">${escapeHtml(display.charAt(0).toUpperCase())}</div>`;
      const recentHtml = acc.most_recent ? `<span class="pill-recent">最近登录</span>` : "";
      const subLogin =
        acc.remark && acc.persona_name && acc.remark !== acc.persona_name
          ? `${acc.account_name} (${acc.persona_name})`
          : acc.account_name;

      return `
        <div class="account-card ${acc.most_recent ? "recent" : ""}"
             data-steam-id="${escapeHtml(acc.steam_id)}">
          <div class="account-media">
            ${mediaHtml}
            <div class="card-status-tl">${recentHtml}</div>
          </div>
          <div class="account-body">
            <div class="account-title" title="${escapeHtml(display)}">${escapeHtml(display)}</div>
            <div class="account-login" title="${escapeHtml(subLogin)}">${escapeHtml(subLogin)}</div>
            <div class="account-time">${formatTimestamp(acc.timestamp)}</div>
          </div>
        </div>
      `;
    })
    .join("");
}

function openAccountMenu(acc, x, y) {
  const display = acc.remark || acc.persona_name || acc.account_name;
  showContextMenu(x, y, [
    {
      label: "切换此账号",
      onClick: async () => {
        try {
          await invoke("switch_steam_account", { accountName: acc.account_name });
          showToast(`已平滑关闭 Steam 并切换至 ${display}`, "success");
          setTimeout(refreshStatus, 2000);
        } catch (err) {
          showToast(String(err), "error");
        }
      },
    },
    {
      label: "发送到桌面快捷方式",
      onClick: async () => {
        try {
          const path = await invoke("create_account_shortcut", {
            steamId: acc.steam_id,
            accountName: acc.account_name,
            displayName: display,
          });
          showToast(`已创建桌面快捷方式: ${path}`, "success");
        } catch (err) {
          showToast(String(err), "error");
        }
      },
    },
    {
      label: "编辑备注",
      onClick: () => {
        state.editingRemarkSteamId = acc.steam_id;
        $("remarkTargetDesc").textContent = `账号: ${acc.account_name} (${acc.steam_id})`;
        $("inputRemark").value = acc.remark || "";
        openModal("modalRemark");
        $("inputRemark").focus();
      },
    },
    { sep: true },
    {
      label: "删除本地记录",
      danger: true,
      onClick: async () => {
        if (!confirm(`确定从本地 loginusers.vdf 移除账号「${display}」吗？`)) return;
        try {
          await invoke("delete_steam_account", { steamId: acc.steam_id });
          showToast("已移除本地账号记录", "success");
          await refreshStatus();
        } catch (err) {
          showToast(String(err), "error");
        }
      },
    },
  ]);
}

function buildPosterHtml(appId, name, localCoverUrl) {
  const [c1, c2] = POSTER_GRADIENTS[appId % POSTER_GRADIENTS.length];
  const src =
    localCoverUrl ||
    `https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/${appId}/library_600x900.jpg`;
  return `
    <div class="game-poster-fallback" style="background:linear-gradient(155deg,${c1},${c2})">${escapeHtml(name)}</div>
    <img src="${escapeHtml(src)}" alt="" loading="lazy"
         style="position:absolute;inset:0;width:100%;height:100%;object-fit:cover"
         onerror="this.style.display='none'" />
  `;
}

// --- C# Vertical Poster Game Cards ---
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
    grid.innerHTML = `<div class="empty-state">暂无游戏数据</div>`;
    return;
  }

  const kw = ($("inputSearchLibrary").value || "").trim().toLowerCase();
  const onlyInstalled = state.libraryFilter === "installed";

  const filtered = state.libraryGames.filter((g) => {
    if (onlyInstalled && !g.installed) return false;
    if (kw && !g.name.toLowerCase().includes(kw) && !String(g.app_id).includes(kw)) return false;
    return true;
  });

  if (filtered.length === 0) {
    grid.innerHTML = `<div class="empty-state">无匹配结果</div>`;
    return;
  }

  const visible = filtered.slice(0, 200);
  const extraHint =
    filtered.length > 200
      ? `<div class="empty-state">已显示前 200 / ${filtered.length} 项</div>`
      : "";

  grid.innerHTML =
    visible
      .map((g) => {
        const posterHtml = buildPosterHtml(g.app_id, g.name, g.cover_data_url);
        return `
          <div class="game-card" data-appid="${g.app_id}">
            <div class="game-poster">
              ${posterHtml}
              <div class="card-status-tl">
                <span class="pill-appid">${g.app_id}</span>
              </div>
            </div>
            <div class="game-body">
              <div class="game-title" title="${escapeHtml(g.name)}">${escapeHtml(g.name)}</div>
              <div class="game-sub-row">
                <span class="game-sub-status ${g.installed ? "ready" : ""}">${g.installed ? "本地就绪" : "未安装"}</span>
                <span class="game-sub-right">
                  ${g.has_cloud ? CLOUD_ICON_SVG : ""}
                  <span>${g.app_type === "application" ? "软件" : "游戏"}</span>
                </span>
              </div>
            </div>
          </div>
        `;
      })
      .join("") + extraHint;
}

function openGameMenu(game, x, y) {
  const alreadyIdle = state.savedIdleGames.some((g) => g.app_id === game.app_id);
  const items = [];
  if (game.installed) {
    items.push({
      label: "启动游戏",
      onClick: async () => {
        try {
          await invoke("launch_steam_game", { appId: game.app_id });
        } catch (err) {
          showToast(String(err), "error");
        }
      },
    });
  }
  items.push({
    label: alreadyIdle ? "已在挂机列表" : "加入挂机列表",
    disabled: alreadyIdle,
    onClick: async () => {
      try {
        state.savedIdleGames = await invoke("add_idle_game", {
          appId: game.app_id,
          name: game.name,
        });
        renderIdleList();
        showToast(`已将 ${game.name} 加入挂机列表`, "success");
      } catch (err) {
        showToast(String(err), "error");
      }
    },
  });
  items.push({ sep: true });
  items.push({
    label: "成就管理",
    onClick: () => openAchievementsModal(game.app_id, game.name),
  });
  items.push({
    label: "Steam 云存档管理",
    onClick: () => openCloudModal(game.app_id, game.name),
  });
  items.push({
    label: "一键备份本地存档",
    onClick: async () => {
      try {
        const res = await invoke("backup_local_saves", {
          appId: game.app_id,
          installPath: game.install_path || null,
        });
        showToast(`已备份 ${res.files_copied} 个文件 (${formatBytes(res.total_bytes)})`, "success");
        await invoke("open_folder", { path: res.backup_dir });
      } catch (err) {
        showToast(String(err), "error");
      }
    },
  });
  if (game.installed && game.install_path) {
    items.push({ sep: true });
    items.push({
      label: "打开安装目录",
      onClick: async () => {
        try {
          await invoke("open_folder", { path: game.install_path });
        } catch (err) {
          showToast(String(err), "error");
        }
      },
    });
  }
  showContextMenu(x, y, items);
}

function openIdleMenu(game, running, x, y) {
  showContextMenu(x, y, [
    running
      ? {
          label: "停止挂机",
          onClick: async () => {
            state.runningIdle = await invoke("stop_idle_game", { appId: game.app_id });
            renderTopbar();
            renderIdleList();
          },
        }
      : {
          label: "开始挂机",
          onClick: async () => {
            try {
              state.runningIdle = await invoke("start_idle_game", {
                appId: game.app_id,
                name: game.name,
              });
              renderTopbar();
              renderIdleList();
              showToast(`开始挂机 AppID ${game.app_id}`, "success");
            } catch (err) {
              showToast(String(err), "error");
            }
          },
        },
    { sep: true },
    {
      label: "从挂机列表移除",
      danger: true,
      onClick: async () => {
        try {
          state.savedIdleGames = await invoke("remove_idle_game", { appId: game.app_id });
          await refreshStatus();
        } catch (err) {
          showToast(String(err), "error");
        }
      },
    },
  ]);
}

// --- Idle Poster Cards (matching Library style) ---
function renderIdleList() {
  const runningMap = new Map(state.runningIdle.map((r) => [r.app_id, r]));
  const libCoverMap = new Map(state.libraryGames.map((g) => [g.app_id, g.cover_data_url]));
  $("idleCountText").textContent = `(运行中 ${state.runningIdle.length} / 已保存 ${state.savedIdleGames.length})`;

  const list = $("idleList");
  if (state.savedIdleGames.length === 0) {
    list.innerHTML = `<div class="empty-state">暂无挂机游戏</div>`;
    return;
  }

  list.innerHTML = state.savedIdleGames
    .map((g) => {
      const running = runningMap.get(g.app_id);
      const cover = g.cover_data_url || libCoverMap.get(g.app_id) || null;
      const posterHtml = buildPosterHtml(g.app_id, g.name, cover);
      return `
        <div class="idle-card ${running ? "running" : ""}" data-appid="${g.app_id}">
          <div class="game-poster">
            ${posterHtml}
            <div class="card-status-tl">
              <span class="pill-appid">${g.app_id}</span>
            </div>
            <div class="game-poster-bottom">
              ${
                running
                  ? `<span class="poster-chip running idle-timer" data-started="${running.started_at}">● ${formatDuration(running.started_at)}</span>`
                  : `<span class="poster-chip">待机</span>`
              }
            </div>
          </div>
          <div class="game-body">
            <div class="game-title" title="${escapeHtml(g.name)}">${escapeHtml(g.name)}</div>
            ${
              running
                ? `<button class="btn btn-danger btn-sm idle-card-action" data-idle-action="stop" data-appid="${g.app_id}">停止挂机</button>`
                : `<button class="btn btn-primary btn-sm idle-card-action" data-idle-action="start" data-appid="${g.app_id}" data-name="${escapeHtml(g.name)}">开始挂机</button>`
            }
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
  $("achModalTitle").textContent = `成就管理 — ${state.achAppName}`;
  $("achModalSub").textContent = `AppID: ${appId} · 加载中…`;
  $("inputSearchAch").value = "";
  $("achList").innerHTML = `<div class="empty-state">正在连接 Steam 读取成就列表…</div>`;
  openModal("modalAchievements");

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
    $("achList").innerHTML = `<div class="empty-state">暂无成就</div>`;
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
                ${a.protected ? `<span class="tag-protected">受保护</span>` : ""}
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
  $("cloudModalTitle").textContent = `Steam 云存档 — ${state.cloudAppName}`;
  $("cloudModalSub").textContent = `AppID: ${appId} · 加载中…`;
  $("cloudList").innerHTML = `<div class="empty-state">正在连接 Steam 读取云存档…</div>`;
  openModal("modalCloud");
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
    $("cloudList").innerHTML = `<div class="empty-state">暂无云存档</div>`;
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
          <button class="btn btn-secondary btn-sm" data-cloud-action="download" data-file="${escapeHtml(f.name)}">导出</button>
          <button class="btn btn-danger btn-sm" data-cloud-action="delete" data-file="${escapeHtml(f.name)}">删除</button>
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
    hideContextMenu();
    document.querySelectorAll(".tab").forEach((t) => t.classList.remove("active"));
    document.querySelectorAll(".panel").forEach((p) => p.classList.remove("active"));
    tab.classList.add("active");
    $(`panel-${tab.dataset.tab}`).classList.add("active");
    if (tab.dataset.tab === "library" && !state.libraryLoaded && state.steamDir) {
      loadLibrary();
    }
  });
});

// Topbar events & silent auto-refresh when returning to window
let lastAutoRefreshAt = 0;
function scheduleSilentRefresh() {
  const now = Date.now();
  if (now - lastAutoRefreshAt < 1500) return;
  lastAutoRefreshAt = now;
  refreshStatus();
}
window.addEventListener("focus", scheduleSilentRefresh);
document.addEventListener("visibilitychange", () => {
  if (!document.hidden) scheduleSilentRefresh();
});

$("btnDataDir").addEventListener("click", async () => {
  try {
    await invoke("open_app_data_dir");
  } catch (err) {
    showToast(String(err), "error");
  }
});

$("btnSteamDir").addEventListener("click", () => {
  $("inputSteamDir").value = state.steamDir || "";
  openModal("modalSteamDir");
  $("inputSteamDir").focus();
});
$("btnCancelSteamDir").addEventListener("click", () => closeModal("modalSteamDir"));
$("btnSaveSteamDir").addEventListener("click", async () => {
  try {
    const saved = await invoke("set_steam_dir", { path: $("inputSteamDir").value.trim() });
    closeModal("modalSteamDir");
    showToast(`Steam 路径已保存: ${saved}`, "success");
    state.libraryLoaded = false;
    await refreshStatus();
  } catch (err) {
    showToast(String(err), "error");
  }
});

// Global right-click handling: disable native WebView/browser context menu everywhere except inputs
document.addEventListener("contextmenu", (e) => {
  if (e.target.closest("input, textarea")) return;
  e.preventDefault();

  const accCard = e.target.closest(".account-card[data-steam-id]");
  if (accCard) {
    const acc = state.accounts.find((a) => a.steam_id === accCard.dataset.steamId);
    if (acc) openAccountMenu(acc, e.clientX, e.clientY);
    return;
  }

  const gameCard = e.target.closest(".game-card[data-appid]");
  if (gameCard) {
    const game = state.libraryGames.find((g) => g.app_id === Number(gameCard.dataset.appid));
    if (game) openGameMenu(game, e.clientX, e.clientY);
    return;
  }

  const idleCard = e.target.closest(".idle-card[data-appid]");
  if (idleCard) {
    const appId = Number(idleCard.dataset.appid);
    const game = state.savedIdleGames.find((g) => g.app_id === appId);
    if (game) {
      const running = state.runningIdle.find((r) => r.app_id === appId);
      openIdleMenu(game, running, e.clientX, e.clientY);
    }
    return;
  }

  hideContextMenu();
});

// Account card events (double-click to switch; right-click handled globally)
$("accountsGrid").addEventListener("dblclick", async (e) => {
  const card = e.target.closest(".account-card[data-steam-id]");
  if (!card) return;
  const acc = state.accounts.find((a) => a.steam_id === card.dataset.steamId);
  if (!acc) return;
  const display = acc.remark || acc.persona_name || acc.account_name;
  try {
    await invoke("switch_steam_account", { accountName: acc.account_name });
    showToast(`已平滑关闭 Steam 并切换至 ${display}`, "success");
    setTimeout(refreshStatus, 2000);
  } catch (err) {
    showToast(String(err), "error");
  }
});

$("btnCancelRemark").addEventListener("click", () => closeModal("modalRemark"));
$("btnSaveRemark").addEventListener("click", async () => {
  if (!state.editingRemarkSteamId) return;
  try {
    await invoke("set_account_remark", {
      steamId: state.editingRemarkSteamId,
      remark: $("inputRemark").value,
    });
    closeModal("modalRemark");
    showToast("备注已更新", "success");
    await refreshStatus();
  } catch (err) {
    showToast(String(err), "error");
  }
});

// Library card events (right-click opens menu; double-click launches installed game)
$("btnLoadLibrary").addEventListener("click", loadLibrary);
$("inputSearchLibrary").addEventListener("input", renderLibrary);
$("libraryFilter").addEventListener("click", (e) => {
  const btn = e.target.closest("button[data-filter]");
  if (!btn) return;
  state.libraryFilter = btn.dataset.filter;
  $("libraryFilter").querySelectorAll(".seg-btn").forEach((b) => {
    b.classList.toggle("active", b === btn);
  });
  renderLibrary();
});

$("libraryGrid").addEventListener("dblclick", async (e) => {
  const card = e.target.closest(".game-card[data-appid]");
  if (!card) return;
  const game = state.libraryGames.find((g) => g.app_id === Number(card.dataset.appid));
  if (game && game.installed) {
    try {
      await invoke("launch_steam_game", { appId: game.app_id });
    } catch (err) {
      showToast(String(err), "error");
    }
  }
});

// Achievements modal events
$("btnCloseAch").addEventListener("click", () => closeModal("modalAchievements"));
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
$("btnCloseCloud").addEventListener("click", () => closeModal("modalCloud"));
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

const { invoke } = window.__TAURI__.core;

const state = {
  steamDir: null,
  steamRunning: false,
  accounts: [],
  accountsError: null,
  savedIdleGames: [],
  runningIdle: [],
  libraryGames: [],
  libraryFiltered: [],
  libraryRenderedCount: 0,
  libraryLoaded: false,
  libraryNote: null,
  libraryFilter: "installed",
  avatarVersion: 1,
  avatarSyncInFlight: false,
  lastAvatarSyncAt: 0,
  editingRemarkSteamId: null,
  achAppId: null,
  achAppName: "",
  achItems: [],
  achCheckedMap: new Map(),
  achRequestSeq: 0,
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

const MEDIA_ORIGIN = `${window.location.protocol}//steammedia.localhost`;

function coverUrl(appId) {
  return `${MEDIA_ORIGIN}/cover/${appId}`;
}

function avatarUrl(steamId) {
  return `${MEDIA_ORIGIN}/avatar/${encodeURIComponent(steamId)}?v=${state.avatarVersion}`;
}

// Capture image load errors globally: step through CDN fallbacks, then hide
document.addEventListener(
  "error",
  (e) => {
    const img = e.target;
    if (!(img instanceof HTMLImageElement)) return;
    if (img.dataset.fallback) {
      const next = img.dataset.fallback;
      delete img.dataset.fallback;
      img.src = next;
    } else if (img.dataset.fallback2) {
      const next = img.dataset.fallback2;
      delete img.dataset.fallback2;
      img.src = next;
    } else if (img.dataset.fallback3) {
      const next = img.dataset.fallback3;
      delete img.dataset.fallback3;
      img.src = next;
    } else if (img.classList.contains("poster-img") || img.classList.contains("account-avatar-img")) {
      img.style.display = "none";
    }
  },
  true
);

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
  if (id === "modalAchievements") {
    state.achRequestSeq++;
  }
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
async function syncAnimatedAvatars() {
  if (state.avatarSyncInFlight || state.accounts.length === 0) return;
  const now = Date.now();
  if (now - state.lastAvatarSyncAt < 5 * 60 * 1000) return;
  state.avatarSyncInFlight = true;
  state.lastAvatarSyncAt = now;
  try {
    const steamIds = state.accounts.map((a) => a.steam_id);
    const updated = await invoke("sync_animated_avatars", { steamIds });
    if (Array.isArray(updated) && updated.length > 0) {
      state.avatarVersion++;
      await refreshStatus();
    }
  } catch {
    // Silent fallback to local static avatars when offline or blocked
  } finally {
    state.avatarSyncInFlight = false;
  }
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
    syncAnimatedAvatars();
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
      const initial = [...display][0]?.toUpperCase() || "?";
      const mediaHtml = acc.has_avatar
        ? acc.avatar_is_video
          ? `<div class="account-avatar-fallback">${escapeHtml(initial)}</div>
             <video class="account-avatar-img" src="${avatarUrl(acc.steam_id)}" autoplay loop muted playsinline></video>`
          : `<div class="account-avatar-fallback">${escapeHtml(initial)}</div>
             <img class="account-avatar-img" src="${avatarUrl(acc.steam_id)}" alt="" loading="lazy" />`
        : `<div class="account-avatar-fallback">${escapeHtml(initial)}</div>`;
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

function buildPosterHtml(appId, name, coverPath) {
  const [c1, c2] = POSTER_GRADIENTS[appId % POSTER_GRADIENTS.length];
  const baseCdn = `https://shared.fastly.steamstatic.com/store_item_assets/steam/apps/${appId}`;
  const legacyVertical = `${baseCdn}/library_600x900.jpg`;
  const legacyHeader = `${baseCdn}/header.jpg`;
  let fbAttrs = "";
  if (coverPath) {
    const cleanPath = String(coverPath).replace(/^\/+/, "");
    const hashedUrl = `${baseCdn}/${cleanPath}`;
    fbAttrs = `data-fallback="${escapeHtml(hashedUrl)}" data-fallback2="${escapeHtml(legacyVertical)}" data-fallback3="${escapeHtml(legacyHeader)}"`;
  } else {
    fbAttrs = `data-fallback="${escapeHtml(legacyVertical)}" data-fallback2="${escapeHtml(legacyHeader)}"`;
  }
  return `
    <div class="game-poster-fallback" style="background:linear-gradient(155deg,${c1},${c2})">${escapeHtml(name)}</div>
    <img class="poster-img" src="${coverUrl(appId)}" ${fbAttrs} alt="" loading="lazy" />
  `;
}

const LIBRARY_BATCH_SIZE = 120;
let libraryObserver = null;

function renderGameCardHtml(g) {
  const posterHtml = buildPosterHtml(g.app_id, g.name, g.cover_path);
  const typeLabel = g.app_type === "application" ? "软件" : g.app_type === "demo" ? "试玩" : "游戏";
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
            <span>${typeLabel}</span>
          </span>
        </div>
      </div>
    </div>
  `;
}

function appendLibraryBatch() {
  const grid = $("libraryGrid");
  const sentinel = grid.querySelector(".library-sentinel");
  if (!sentinel) return;
  const start = state.libraryRenderedCount;
  const end = Math.min(start + LIBRARY_BATCH_SIZE, state.libraryFiltered.length);
  if (start >= end) {
    sentinel.remove();
    return;
  }
  const chunkHtml = state.libraryFiltered.slice(start, end).map(renderGameCardHtml).join("");
  sentinel.insertAdjacentHTML("beforebegin", chunkHtml);
  state.libraryRenderedCount = end;
  if (end >= state.libraryFiltered.length) {
    sentinel.remove();
    if (libraryObserver) {
      libraryObserver.disconnect();
      libraryObserver = null;
    }
  }
}

function updateLibraryFilterCounts() {
  const total = state.libraryGames.length;
  const installed = state.libraryGames.filter((g) => g.installed).length;
  const btnInst = $("libraryFilter").querySelector('button[data-filter="installed"]');
  const btnAll = $("libraryFilter").querySelector('button[data-filter="all"]');
  if (btnInst) btnInst.textContent = state.libraryLoaded ? `已安装 (${installed})` : "已安装";
  if (btnAll) btnAll.textContent = state.libraryLoaded ? `全部 (${total})` : "全部";
}

// --- C# Vertical Poster Game Cards ---
function renderLibrary() {
  const noteEl = $("libraryNote");
  const grid = $("libraryGrid");

  if (libraryObserver) {
    libraryObserver.disconnect();
    libraryObserver = null;
  }

  updateLibraryFilterCounts();

  if (state.libraryNote) {
    noteEl.textContent = state.libraryNote;
    noteEl.classList.remove("hidden");
  } else {
    noteEl.classList.add("hidden");
  }

  if (!state.libraryLoaded) {
    state.libraryFiltered = [];
    state.libraryRenderedCount = 0;
    grid.innerHTML = `<div class="empty-state">暂无游戏数据</div>`;
    return;
  }

  const kw = ($("inputSearchLibrary").value || "").trim().toLowerCase();
  const onlyInstalled = state.libraryFilter === "installed";

  const filtered = state.libraryGames.filter((g) => {
    if (onlyInstalled && !g.installed) return false;
    if (kw) {
      const matchName = g.name.toLowerCase().includes(kw);
      const matchEn = g.english_name ? g.english_name.toLowerCase().includes(kw) : false;
      const matchId = String(g.app_id).includes(kw);
      if (!matchName && !matchEn && !matchId) return false;
    }
    return true;
  });

  state.libraryFiltered = filtered;

  if (filtered.length === 0) {
    state.libraryRenderedCount = 0;
    grid.innerHTML = `<div class="empty-state">无匹配结果</div>`;
    return;
  }

  const initialCount = Math.min(LIBRARY_BATCH_SIZE, filtered.length);
  state.libraryRenderedCount = initialCount;
  const hasMore = initialCount < filtered.length;

  grid.innerHTML =
    filtered.slice(0, initialCount).map(renderGameCardHtml).join("") +
    (hasMore ? `<div class="library-sentinel" style="grid-column:1/-1;height:1px;"></div>` : "");

  if (hasMore) {
    const sentinel = grid.querySelector(".library-sentinel");
    const scroller = document.querySelector(".content");
    if (sentinel) {
      libraryObserver = new IntersectionObserver(
        (entries) => {
          if (entries.some((e) => e.isIntersecting)) {
            appendLibraryBatch();
          }
        },
        { root: scroller, rootMargin: "500px 0px" }
      );
      libraryObserver.observe(sentinel);
    }
  }
}

function openGameMenu(game, x, y) {
  const alreadyIdle = state.savedIdleGames.some((g) => g.app_id === game.app_id);
  const items = [];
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
            try {
              state.runningIdle = await invoke("stop_idle_game", { appId: game.app_id });
              renderTopbar();
              renderIdleList();
            } catch (err) {
              showToast(String(err), "error");
            }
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
  $("idleCountText").textContent = `(运行中 ${state.runningIdle.length} / 已保存 ${state.savedIdleGames.length})`;

  const list = $("idleList");
  if (state.savedIdleGames.length === 0) {
    list.innerHTML = `<div class="empty-state">暂无挂机游戏</div>`;
    return;
  }

  const coverMap = new Map(state.libraryGames.map((g) => [g.app_id, g.cover_path]));
  list.innerHTML = state.savedIdleGames
    .map((g) => {
      const running = runningMap.get(g.app_id);
      const posterHtml = buildPosterHtml(g.app_id, g.name, coverMap.get(g.app_id));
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
  if (!state.libraryLoaded) {
    renderLibrary();
  }
  renderIdleList();
}

// --- Achievements Modal ---
function formatAchMeta(a, checked) {
  if (a.unlocked && !checked) return "待反解锁";
  if (!a.unlocked && checked) return "待解锁";
  if (a.unlocked) return a.unlock_time ? formatTimestamp(a.unlock_time) : "已解锁";
  return "未解锁";
}

function updateAchSummary() {
  const unlockedCount = state.achItems.filter((a) => state.achCheckedMap.get(a.id)).length;
  $("achModalSub").textContent = `AppID: ${state.achAppId} · 已勾选 ${unlockedCount} / ${state.achItems.length}`;
}

async function openAchievementsModal(appId, appName) {
  const reqSeq = ++state.achRequestSeq;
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
    if (reqSeq !== state.achRequestSeq || state.achAppId !== appId) return;
    state.achItems = items || [];
    state.achItems.forEach((a) => state.achCheckedMap.set(a.id, a.unlocked));
    renderAchievementsList();
  } catch (err) {
    if (reqSeq !== state.achRequestSeq || state.achAppId !== appId) return;
    $("achModalSub").textContent = `加载失败`;
    $("achList").innerHTML = `<div class="alert">${escapeHtml(String(err))}</div>`;
  }
}

function renderAchievementsList() {
  const kw = ($("inputSearchAch").value || "").trim().toLowerCase();
  updateAchSummary();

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
          <div class="ach-meta">${formatAchMeta(a, checked)}</div>
        </label>
      `;
    })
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

// Library events (right-click on cards handled globally)
$("btnLoadLibrary").addEventListener("click", loadLibrary);
let librarySearchTimer = null;
$("inputSearchLibrary").addEventListener("input", () => {
  clearTimeout(librarySearchTimer);
  librarySearchTimer = setTimeout(() => {
    document.querySelector(".content").scrollTop = 0;
    renderLibrary();
  }, 150);
});
$("libraryFilter").addEventListener("click", (e) => {
  const btn = e.target.closest("button[data-filter]");
  if (!btn) return;
  state.libraryFilter = btn.dataset.filter;
  $("libraryFilter").querySelectorAll(".seg-btn").forEach((b) => {
    b.classList.toggle("active", b === btn);
  });
  document.querySelector(".content").scrollTop = 0;
  renderLibrary();
});

// Achievements modal events
$("btnCloseAch").addEventListener("click", () => closeModal("modalAchievements"));
$("inputSearchAch").addEventListener("input", renderAchievementsList);
$("achList").addEventListener("change", (e) => {
  const cb = e.target.closest("input[data-ach-id]");
  if (!cb) return;
  const achId = cb.dataset.achId;
  state.achCheckedMap.set(achId, cb.checked);
  const row = cb.closest(".ach-row");
  if (row) {
    row.classList.toggle("unlocked", cb.checked);
    const meta = row.querySelector(".ach-meta");
    const item = state.achItems.find((a) => a.id === achId);
    if (meta && item) {
      meta.textContent = formatAchMeta(item, cb.checked);
    }
  }
  updateAchSummary();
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
    btn.disabled = true;
    try {
      state.runningIdle = await invoke("stop_idle_game", { appId });
      renderTopbar();
      renderIdleList();
    } catch (err) {
      showToast(String(err), "error");
      btn.disabled = false;
    }
  } else if (action === "remove") {
    btn.disabled = true;
    try {
      state.savedIdleGames = await invoke("remove_idle_game", { appId });
      await refreshStatus();
    } catch (err) {
      showToast(String(err), "error");
      btn.disabled = false;
    }
  }
});

$("btnStartAll").addEventListener("click", async () => {
  const btn = $("btnStartAll");
  btn.disabled = true;
  const runningIds = new Set(state.runningIdle.map((r) => r.app_id));
  let started = 0;
  let failed = 0;
  let lastErr = "";
  try {
    for (const g of state.savedIdleGames) {
      if (runningIds.has(g.app_id)) continue;
      try {
        state.runningIdle = await invoke("start_idle_game", { appId: g.app_id, name: g.name });
        started++;
      } catch (err) {
        failed++;
        lastErr = String(err);
        if (lastErr.includes("Steam 未运行") || lastErr.includes("上限")) {
          break;
        }
      }
    }
    renderTopbar();
    renderIdleList();
    if (started > 0 && failed === 0) {
      showToast(`已启动 ${started} 个挂机游戏`, "success");
    } else if (started > 0 && failed > 0) {
      showToast(`已启动 ${started} 个，失败 ${failed} 个（${lastErr}）`, "info");
    } else if (failed > 0) {
      showToast(`启动失败: ${lastErr}`, "error");
    }
  } finally {
    btn.disabled = false;
  }
});

$("btnStopAll").addEventListener("click", async () => {
  const btn = $("btnStopAll");
  btn.disabled = true;
  try {
    state.runningIdle = await invoke("stop_all_idle_games");
    renderTopbar();
    renderIdleList();
    showToast("已停止全部挂机进程", "success");
  } catch (err) {
    showToast(String(err), "error");
  } finally {
    btn.disabled = false;
  }
});

// Initial load
refreshStatus();

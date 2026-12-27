'use strict';

// 渲染层：高信息密度布局——总览副行承载今日/7日，卡片右上角今日，模型名二级显示。

const TOOLS = [
  { key: 'claude', name: 'Claude Code', accent: '#D97757' },
  { key: 'codex', name: 'Codex', accent: '#10A37F' },
  { key: 'pi', name: 'Pi', accent: '#5EBDCF' },
  { key: 'grok', name: 'Grok Build', accent: '#9B8CFF' },
  { key: 'teleagent', name: 'TeleAgent', accent: '#4D6BFE' },
  { key: 'qwenwork', name: '千问办公', accent: '#5B7CFA' },
  { key: 'raccoon', name: '商汤小浣熊', accent: '#FF7A45' },
];

// 网络层采集（trproxy 写入 proxy_usage.jsonl）的 provider 展示名与强调色。
// 卡片按需追加：只有快照里该 provider 有用量（或此前已出现过）时才显示，避免 17 个供应商常驻占满窗口。
const NETWORK_PROVIDERS = {
  anthropic: { name: 'Anthropic', accent: '#D97757' },
  openai: { name: 'OpenAI', accent: '#10A37F' },
  codex: { name: 'Codex', accent: '#10A37F' },
  gemini: { name: 'Gemini', accent: '#4285F4' },
  'vertex-gemini': { name: 'Vertex Gemini', accent: '#4285F4' },
  deepseek: { name: 'DeepSeek', accent: '#4D6BFE' },
  moonshot: { name: 'Moonshot', accent: '#7C6CF6' },
  zhipu: { name: '智谱 GLM', accent: '#2F6BFF' },
  dashscope: { name: '通义千问', accent: '#615CED' },
  siliconflow: { name: '硅基流动', accent: '#8B5CF6' },
  openrouter: { name: 'OpenRouter', accent: '#6B7280' },
  groq: { name: 'Groq', accent: '#F55036' },
  mistral: { name: 'Mistral', accent: '#FF7000' },
  xai: { name: 'xAI', accent: '#9B8CFF' },
  'volcengine-ark': { name: '火山方舟', accent: '#2F7CF6' },
  'baidu-qianfan': { name: '百度千帆', accent: '#3B82F6' },
  minimax: { name: 'MiniMax', accent: '#E85D75' },
  workbuddy: { name: 'WorkBuddy', accent: '#F59E0B' },
  wb: { name: 'WB', accent: '#F59E0B' },
  xingchiapi: { name: 'Xingchi API', accent: '#06B6D4' },
};
const NETWORK_ORDER = Object.keys(NETWORK_PROVIDERS);

const refs = {};
const prev = {};
let prevGrand = { tokens: 0, cost: 0 };
let muted = localStorage.getItem('tr_muted') === '1';

function escHtml(value) {
  return String(value).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
}

function tidyModel(m, stripProvider) {
  let s = m;
  // 网络记录里的模型名形如 `<provider>/<原始模型>`，展示时去掉第一段前缀；
  // 原始模型自身可能仍带斜杠（如 OpenRouter），只剥一段。
  if (stripProvider) s = s.replace(/^[^/]+\//, '');
  s = s.replace(/^claude-/, '');
  s = s.replace(/^grok-([\d.]+).*/, 'grok-$1');
  return s;
}

function pickMainModel(models, stripProvider) {
  const entries = Object.entries(models || {});
  if (entries.length === 0) return '';
  entries.sort((a, b) => b[1].total - a[1].total);
  const main = tidyModel(entries[0][0], stripProvider);
  return entries.length > 1 ? `${main} +${entries.length - 1}` : main;
}

function networkTool(key) {
  const raw = key.startsWith('provider:') ? key.slice('provider:'.length) : key;
  const known = NETWORK_PROVIDERS[raw];
  const fallback = raw ? raw.charAt(0).toUpperCase() + raw.slice(1) : '未知';
  return { key, name: known ? known.name : fallback, accent: known ? known.accent : '#8B93A7', network: true };
}

function createToolCard(t) {
  const wrap = document.getElementById('cards');
  const card = document.createElement('div');
  card.className = 'card';
  card.dataset.key = t.key;
  card.style.setProperty('--accent', t.accent);
  const nameHtml = t.network
    ? `${escHtml(t.name)}<span class="net-tag">网络</span>`
    : escHtml(t.name);
  card.innerHTML = `
    <div class="card-glow"></div>
    <div class="card-head">
      <span class="tool-dot"></span>
      <div class="tool-meta">
        <span class="tool-name">${nameHtml}</span>
        <span class="tool-model">—</span>
      </div>
      <span class="tool-today">今日 +0</span>
    </div>
    <div class="card-main">
      <div class="metric"><span class="num tokens">0</span><span class="unit">tok</span></div>
      <span class="num cost">$0</span>
    </div>
    <div class="bar"><div class="bar-fill"></div></div>
    <div class="stat-chips">
      <span class="chip">入 <b class="chip-in-val">0</b></span>
      <span class="chip">出 <b class="chip-out-val">0</b></span>
      <span class="chip">存 <b class="chip-cache-val">0</b></span>
    </div>
    <div class="bubble-layer"></div>`;
  if (t.network) card.title = 'trproxy 网络层采集（proxy_usage.jsonl）';
  wrap.appendChild(card);
  refs[t.key] = {
    card,
    tokens: card.querySelector('.tokens'),
    cost: card.querySelector('.cost'),
    model: card.querySelector('.tool-model'),
    today: card.querySelector('.tool-today'),
    bar: card.querySelector('.bar-fill'),
    chipIn: card.querySelector('.chip-in-val'),
    chipOut: card.querySelector('.chip-out-val'),
    chipCache: card.querySelector('.chip-cache-val'),
    chips: card.querySelector('.stat-chips'),
    chipCacheWrap: card.querySelector('.chip-cache-val').parentElement,
    bubbles: card.querySelector('.bubble-layer'),
  };
  prev[t.key] = { tokens: 0, cost: 0 };
}

function buildCards() {
  for (const t of TOOLS) createToolCard(t);
  refs.grandTokens = document.getElementById('grandTokens');
  refs.grandCost = document.getElementById('grandCost');
  refs.grandTokensSub = document.getElementById('grandTokensSub');
  refs.grandCostSub = document.getElementById('grandCostSub');
  refs.periodBars = document.getElementById('periodBars');
  refs.updatedAt = document.getElementById('updatedAt');
}

function handleData(payload) {
  const { snapshot, delta, isFirst } = payload;
  const grandTotal = snapshot.grand.total || 0;
  let anyIncrease = false;

  // 只显示当前有记录的卡片：快照中 total > 0 才保留，用量归零/无记录的卡片移除。
  const liveTools = snapshot.tools || {};
  const activeKeys = new Set(
    Object.keys(liveTools).filter((key) => liveTools[key] && liveTools[key].total > 0)
  );

  for (const key of Object.keys(refs)) {
    if (refs[key] && refs[key].card && !activeKeys.has(key)) {
      refs[key].card.remove();
      delete refs[key];
      delete prev[key];
    }
  }

  const orderOf = (key) => {
    const raw = key.slice('provider:'.length);
    const idx = NETWORK_ORDER.indexOf(raw);
    return idx === -1 ? NETWORK_ORDER.length : idx;
  };
  const sortedNetwork = [...activeKeys].filter((k) => k.startsWith('provider:')).sort((a, b) => {
    const d = orderOf(a) - orderOf(b);
    return d !== 0 ? d : a.localeCompare(b);
  });

  // 卡片顺序：本地来源在前，网络 provider 在后；按需创建缺失的卡片
  const allTools = [];
  for (const t of TOOLS) {
    if (activeKeys.has(t.key)) allTools.push(t);
  }
  for (const key of sortedNetwork) {
    allTools.push(networkTool(key));
  }
  for (const t of allTools) {
    if (!refs[t.key]) createToolCard(t);
  }

  // 动态增删后保持 DOM 顺序与上面一致（只有顺序变化时才动 DOM）
  const wrap = document.getElementById('cards');
  const domKeys = [...wrap.children].map((el) => el.dataset.key).join(',');
  if (domKeys !== allTools.map((t) => t.key).join(',')) {
    for (const t of allTools) wrap.appendChild(refs[t.key].card);
  }

  for (const t of allTools) {
    const d = liveTools[t.key];
    const r = refs[t.key];
    const tokens = d ? d.total : 0;
    const cost = d ? d.cost : 0;

    animateValue(r.tokens, prev[t.key].tokens, tokens, 900, formatCompact);
    animateValue(r.cost, prev[t.key].cost, cost, 900, formatMoney);

    const modelLabel = d ? pickMainModel(d.models, !!t.network) : '';
    r.model.textContent = modelLabel || '—';
    r.model.title = modelLabel || '';

    const pct = grandTotal > 0 ? (tokens / grandTotal) * 100 : 0;
    r.bar.style.width = pct.toFixed(1) + '%';

    if (d && tokens > 0) {
      const cache = d.tokens.cacheWrite + d.tokens.cacheRead;
      r.chipIn.textContent = formatCompact(d.tokens.input);
      r.chipOut.textContent = formatCompact(d.tokens.output);
      r.chipCache.textContent = formatCompact(cache);
      // 缓存为零时不占芯片位，避免窄卡片无意义换行
      r.chipCacheWrap.hidden = cache === 0;
      r.chips.hidden = false;
      r.today.textContent = `今日 +${formatCompact(d.today.total)}`;
      r.today.title = '';
    }

    const dt = delta.tools[t.key] ? delta.tools[t.key].tokenDelta : 0;
    if (!isFirst && dt > 0) {
      spawnBubble(r.bubbles, '+' + formatCompact(dt), t.accent);
      pulse(r.card);
      anyIncrease = true;
    }

    prev[t.key] = { tokens, cost };
  }

  animateValue(refs.grandTokens, prevGrand.tokens, grandTotal, 900, formatCompact);
  animateValue(refs.grandCost, prevGrand.cost, snapshot.grand.cost || 0, 900, formatMoney);
  prevGrand = { tokens: grandTotal, cost: snapshot.grand.cost || 0 };

  updatePeriod(snapshot);
  updateEmptyBanner(snapshot);

  const time = new Date(snapshot.generatedAt).toLocaleTimeString('zh-CN', {
    hour: '2-digit',
    minute: '2-digit',
    second: '2-digit',
  });
  refs.updatedAt.textContent = time;

  if (anyIncrease && !muted && document.visibilityState !== 'hidden') playCashRegister();
  // 内容高度可能变化：立即收紧窗口（读 scrollHeight 会强制同步布局，无需等下一帧）
  if (window.api && window.api.fitContent) window.api.fitContent();
}

function updateEmptyBanner(snapshot) {
  const banner = document.getElementById('emptyBanner');
  const title = document.getElementById('emptyTitle');
  const body = document.getElementById('emptyBody');
  if (!banner || !title || !body) return;

  const sources = snapshot.sources;
  const quiet = !snapshot.grand || !snapshot.grand.total;
  if (!sources || !quiet) {
    banner.hidden = true;
    return;
  }

  banner.hidden = false;
  title.textContent = sources.allQuiet ? '暂无用量数据' : '数据不完整';
  // 单行摘要，避免大段空白占位
  const issues = Object.values(sources.tools || {})
    .filter((t) => t.status !== 'ok')
    .map((t) => `${t.label}:${t.status === 'missing' ? '无目录' : t.status === 'empty' ? '无会话' : '异常'}`)
    .join(' · ');
      body.textContent = issues || sources.banner || '请先使用 Claude / Codex / Pi / Grok / TeleAgent / 千问办公 / 商汤小浣熊 产生本地会话，或通过 trproxy 采集模型调用';
}

function updatePeriod(snapshot) {
  const period = snapshot.period || {};
  const today = period.today || { total: 0 };
  const last7 = period.last7 || { total: 0 };
  const todayCost = period.todayCost || 0;
  const last7Cost = period.last7Cost || 0;

  if (refs.grandTokensSub) {
    refs.grandTokensSub.textContent = `今日 ${formatCompact(today.total || 0)} · 7日 ${formatCompact(
      last7.total || 0
    )}`;
  }
  if (refs.grandCostSub) {
    refs.grandCostSub.textContent = `今日 ${formatMoney(todayCost)} · 7日 ${formatMoney(
      last7Cost
    )}`;
  }

  if (!refs.periodBars) return;
  const days = period.days || [];
  const max = Math.max(1, ...days.map((d) => d.total || 0));
  const todayKey = period.todayKey;
  refs.periodBars.innerHTML = '';
  for (const d of days) {
    const bar = document.createElement('div');
    bar.className = 'period-bar';
    const total = d.total || 0;
    if (total <= 0) {
      bar.classList.add('is-empty');
    } else {
      // 平方根缩放保留高峰差异，也让低值日期在紧凑图中可辨。
      bar.style.height = Math.max(12, Math.round(Math.sqrt(total / max) * 100)) + '%';
    }
    if (d.date === todayKey) bar.classList.add('is-today');
    const md = (d.date || '').slice(5);
    bar.title = `${md}: ${formatCompact(total)} · ${formatMoney(d.cost || 0)}`;
    refs.periodBars.appendChild(bar);
  }
}

function bindControls() {
  document.getElementById('btnClose').addEventListener('click', () => {
    if (window.api.hide) window.api.hide();
    else window.api.quit();
  });
  document.getElementById('btnRefresh').addEventListener('click', () => window.api.refreshNow());

  // 清空卡片并从现在开始重新记录：两段式确认，避免误触；本地会话日志不会被删除。
  const btnReset = document.getElementById('btnReset');
  if (btnReset && window.api.resetBaseline) {
    let resetArmed = false;
    let resetTimer = null;
    const disarmReset = () => {
      resetArmed = false;
      btnReset.classList.remove('armed');
      btnReset.textContent = '↺';
      btnReset.title = '清空卡片，从现在开始记录';
      if (resetTimer) {
        clearTimeout(resetTimer);
        resetTimer = null;
      }
    };
    btnReset.addEventListener('click', () => {
      if (!resetArmed) {
        resetArmed = true;
        btnReset.classList.add('armed');
        btnReset.textContent = '✓';
        btnReset.title = '再点一次确认：清空卡片，从现在开始记录';
        resetTimer = setTimeout(disarmReset, 3000);
        return;
      }
      disarmReset();
      btnReset.disabled = true;
      btnReset.title = '正在清空…';
      window.api
        .resetBaseline()
        .then(() => {
          btnReset.title = '已清空，从现在开始记录';
          if (window.api.refreshNow) window.api.refreshNow();
        })
        .catch((e) => {
          btnReset.title = '清空失败：' + e;
          console.warn('[tr] resetBaseline:', e);
        })
        .finally(() => {
          btnReset.disabled = false;
        });
    });
  }

  let compact = false;
  const btnMin = document.getElementById('btnMin');
  const applyCompactUi = (on) => {
    compact = !!on;
    document.body.classList.toggle('compact', compact);
    // HUD 模式下整条都可拖拽（按钮仍会阻断拖拽）；展开时恢复由标题栏负责拖拽
    const app = document.getElementById('app');
    if (app) {
      if (compact) app.setAttribute('data-tauri-drag-region', 'deep');
      else app.removeAttribute('data-tauri-drag-region');
    }
    // HUD 用纯透明窗口 + CSS 圆角胶囊；展开态恢复系统亚克力
    if (window.api && window.api.setBackdrop) window.api.setBackdrop(compact);
    btnMin.textContent = compact ? '▢' : '▁';
    btnMin.title = compact ? '展开' : '折叠';
  };
  btnMin.addEventListener('click', () => {
    applyCompactUi(!compact);
    window.api.setCompact(compact);
    // 类切换后立即收紧窗口：scrollHeight 读取自带同步布局，延时只会造成可感知卡顿
    if (window.api && window.api.fitContent) window.api.fitContent();
  });
  if (window.api.onPrefs) {
    window.api.onPrefs((p) => {
      if (p) {
        const wantCompact = !!p.compact;
        // 启动与托盘切换都以偏好为准：HUD 清理亚克力，展开恢复亚克力
        if (window.api && window.api.setBackdrop) window.api.setBackdrop(wantCompact);
        // 托盘「展开/折叠」等外部变更会走到这里；本地已切换时不重复应用
        if (wantCompact !== compact) {
          applyCompactUi(wantCompact);
          if (window.api && window.api.fitContent) window.api.fitContent();
        } else if (wantCompact) {
          // 启动时已是 HUD：立即按内容尺寸收窄窗口
          if (window.api && window.api.fitContent) window.api.fitContent();
        }
      }
      if (p && p.version) {
        const el = document.getElementById('appVersion');
        if (el) el.textContent = 'v' + p.version;
      }
    });
  }
  if (window.api.getVersion) {
    window.api.getVersion().then((v) => {
      const el = document.getElementById('appVersion');
      if (el && v) el.textContent = 'v' + v;
    });
  }

  let pinned = true;
  const btnPin = document.getElementById('btnPin');
  btnPin.classList.add('pinned');
  btnPin.addEventListener('click', () => {
    pinned = !pinned;
    btnPin.classList.toggle('pinned', pinned);
    window.api.togglePin(pinned);
  });

  const btnMute = document.getElementById('btnMute');
  const refreshMute = () => {
    btnMute.textContent = muted ? '🔇' : '🔊';
    btnMute.classList.toggle('muted', muted);
    btnMute.title = muted ? '音效已关' : '音效已开';
  };
  refreshMute();
  btnMute.addEventListener('click', () => {
    muted = !muted;
    localStorage.setItem('tr_muted', muted ? '1' : '0');
    refreshMute();
    if (!muted) playCashRegister();
  });


  // 窗口拖拽：data-tauri-drag-region（Tauri 内置）处理实际拖拽
  // pointerdown → 停掉轮询(setInterval)、设 dragging 类
  // pointerup   → 恢复轮询、refresh、清 dragging 类

  let dragTimer = null;
  const titlebar = document.querySelector('.titlebar');
  if (titlebar) {
    titlebar.addEventListener('pointerdown', (e) => {
      if (e.target.closest('.win-controls')) return;
      document.body.classList.add('dragging');
      // 完全停掉 setInterval 定时器（不让 Chromium 在拖拽中处理任何定时回调）
      if (window.api && window.api.stopPolling) window.api.stopPolling();
      // 兜底 3 秒
      if (dragTimer) clearTimeout(dragTimer);
      dragTimer = setTimeout(() => {
        document.body.classList.remove('dragging');
        dragTimer = null;
        if (window.api && window.api.startPolling) window.api.startPolling();
        if (window.api && window.api.refreshNow) window.api.refreshNow();
      }, 3000);
    });
  }
  document.addEventListener('pointerup', () => {
    if (!document.body.classList.contains('dragging')) return;
    document.body.classList.remove('dragging');
    if (dragTimer) {
      clearTimeout(dragTimer);
      dragTimer = null;
    }
    // 恢复轮询 + 立即刷新
    if (window.api && window.api.startPolling) {
      window.api.startPolling();
      window.api.refreshNow();
    } else if (window.api && window.api.refreshNow) {
      window.api.refreshNow();
    }
  });
  // 重要：不要监听 pointerleave，拖拽时鼠标离开窗口会误移除 dragging
  // 注意：不要监听 pointerleave，拖拽时鼠标离开窗口会误移除
}
buildCards();
bindControls();
window.api.onSnapshot(handleData);

// 启动后 10 秒自动检查更新（点击版本号可随时手动触发）
setTimeout(() => {
  if (window.api && window.api.startUpdate) {
    window.api.startUpdate().catch((e) => console.warn('[tr] 自动检查更新失败:', e));
  }
}, 10000);

// ─── 更新指示器 ─────────────────────────────────

let updateInfo = null;
let updateState = 'idle'; // idle | checking | available | downloading | ready
const versionEl = document.getElementById('appVersion');

window.api.onUpdateAvailable((info) => {
  updateInfo = info;
  // 只要还没开始下载/重启，就显示金色可点击
  if (updateState === 'idle' || updateState === 'checking' || updateState === 'available') {
    updateState = 'available';
    versionEl.classList.add('has-update');
    versionEl.title = `点击更新至 v${info.latestVersion}`;
    versionEl.textContent = 'v' + info.latestVersion;
    if (window.api.fitContent) window.api.fitContent();
  }
});

window.api.onUpdateProgress((data) => {
  if (data.status === 'downloading') {
    updateState = 'downloading';
    versionEl.classList.remove('has-update');
    versionEl.textContent = data.percent > 0 ? `${data.percent}%` : '↓';
    versionEl.title = `正在下载 v${data.latestVersion}…`;
  } else if (data.status === 'ready') {
    updateState = 'ready';
    versionEl.textContent = '↻重启';
    versionEl.title = `v${data.latestVersion} 已就绪，点击重启`;
    versionEl.classList.add('has-update');
  }
});

versionEl.addEventListener('click', async () => {
  if (updateState === 'ready') {
    // 已下载完成，点击重启
    if (window.api.applyUpdate) window.api.applyUpdate();
    return;
  }
  if (updateState === 'downloading') return; // 下载中，无视第二次点击

  if (updateInfo) {
    // 已有更新信息 → 开始下载（进度由 update-download-progress 事件驱动）
    if (window.api.applyUpdate) window.api.applyUpdate();
    return;
  }

  // 尚无更新信息 → 手动触发检查；有更新时由 update-available 事件切换 UI
  if (updateState === 'checking' || !window.api.startUpdate) return;
  updateState = 'checking';
  const restore = versionEl.textContent;
  versionEl.title = '检查中…';
  try {
    const latest = await window.api.startUpdate();
    if (updateState !== 'checking') return; // 事件已接管（available）
    updateState = 'idle';
    if (!latest) {
      versionEl.title = '已是最新版本';
      versionEl.textContent = '已最新';
      setTimeout(() => {
        if (updateState === 'idle') versionEl.textContent = restore;
      }, 2000);
    }
  } catch (e) {
    updateState = 'idle';
    versionEl.title = '检查失败：' + e;
    versionEl.textContent = '检查失败';
    setTimeout(() => {
      if (updateState === 'idle') versionEl.textContent = restore;
    }, 2500);
  }
});

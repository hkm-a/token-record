// Tauri v2 桥接层：暴露与 Electron preload 相同的 window.api 接口
// 依赖 withGlobalTauri: true → window.__TAURI__ 可用
(function () {
  'use strict';
  if (!window.__TAURI__) return;

  const invoke = window.__TAURI__.core.invoke;
  const listen = window.__TAURI__.event.listen;
  const getCurrentWindow = window.__TAURI__.window.getCurrentWindow;
  const PhysicalSize = window.__TAURI__.window.PhysicalSize;
  const appWindow = getCurrentWindow();

  // ── 轮询（快照） ─────────────────────────────────
  let lastSnapshot = null;
  let pollTimer = null;
  let onDataCallback = null;
  // 展开 / 折叠两种宽度：折叠态只有两个数字，窗口收窄成小胶囊
  const WIDTH_EXPANDED = 420;
  const WIDTH_COMPACT = 236;
  // fitContent 最近一次应用的目标尺寸（0 表示尚未应用/需要重试）
  let lastFitW = 0;
  let lastFitH = 0;

  const feed = () => {
    if (document.body.classList.contains('dragging')) return;
    invoke('get_snapshot')
      .then((data) => {
        if (lastSnapshot && data.snapshot.generatedAt === lastSnapshot.snapshot.generatedAt) return;
        if (lastSnapshot && data.snapshot.grand.total === lastSnapshot.snapshot.grand.total) {
          data.isFirst = false;
        }
        lastSnapshot = data;
        if (onDataCallback) onDataCallback(data);
      })
      .catch((e) => console.warn('[tr] snapshot:', e));
  };

  function startPolling() {
    if (pollTimer) return;
    feed();
    pollTimer = setInterval(feed, 2000);
  }
  function stopPolling() {
    if (pollTimer) {
      clearInterval(pollTimer);
      pollTimer = null;
    }
  }

  // ── API ──────────────────────────────────────────
  window.api = {

    onSnapshot: (callback) => {
      onDataCallback = callback;
      startPolling();
      listen('refresh-now', () => feed());
      return () => {
        stopPolling();
        onDataCallback = null;
      };
    },

    onPrefs: (callback) => {
      invoke('get_prefs').then(callback);
      listen('prefs-changed', () => invoke('get_prefs').then(callback));
    },

    onUpdateAvailable: (callback) => {
      listen('update-available', (e) => callback(e.payload));
    },

    onUpdateProgress: (callback) => {
      listen('update-download-progress', (e) => callback(e.payload));
    },

    hide: () => { appWindow.hide(); },
    quit: () => { invoke('quit_app'); },

    refreshNow: () => { feed(); },

    // 清空卡片并从现在开始重新记录：后端写入基线扣减（不删本地日志）
    resetBaseline: () => invoke('reset_baseline'),

    togglePin: (pinned) => { appWindow.setAlwaysOnTop(pinned); },
    // 只让后端改 compact 字段，避免前端构造整份 prefs 时覆盖版本号或其它偏好
    setCompact: (compact) => invoke('set_compact', { compact }).catch((e) => console.warn('[tr] setCompact:', e)),
    // HUD 关闭系统亚克力（避免矩形底纹），展开时恢复
    setBackdrop: (hud) => invoke('set_backdrop', { hud }).catch((e) => console.warn('[tr] setBackdrop:', e)),

    // 窗口高度贴合内容。约束：
    // - 尺寸用 PhysicalSize 直接给物理像素，并按 WebView 的 devicePixelRatio 换算：
    //   普通对象会被序列化成 {"undefined":…} 导致静默失效；LogicalSize 依赖 Tauri 窗口
    //   scale_factor，在部分会话里与 WebView 的 DPR 不一致（实测 DPR 1.44 vs 窗口 1.0，
    //   内容被挤窄并裁剪），用 DPR 换算可保证 CSS 视口始终是 420×targetH。
    // - 高度未变化时零窗口操作；此前每 tick 连发 6 次窗口调用
    //   （setResizable/setMinSize/setSize/setMaxSize…）造成周期性卡顿，
    //   且展开时被上次残留的 maxSize 钳制。窗口保持 resizable:false，
    //   程序化 setSize 不受该状态限制，无需任何 min/max 锁定。
    // - 立即执行：读 scrollHeight 自带强制同步布局，任何延时都会
    //   变成折叠/展开时可感知的窗口滞后。
    fitContent: async () => {
      if (document.body.classList.contains('dragging')) return;
      const compact = document.body.classList.contains('compact');
      let targetW = WIDTH_EXPANDED;
      if (compact) {
        // HUD 宽度跟随单行内容（width: max-content），再夹在合理范围内
        const app = document.getElementById('app');
        const natural = app ? Math.ceil(app.getBoundingClientRect().width) : WIDTH_COMPACT;
        targetW = Math.min(Math.max(natural || WIDTH_COMPACT, 96), 320);
      }
      const h = document.body.scrollHeight;
      if (h <= 24) return; // 布局尚未就绪，跳过
      const targetH = h;
      if (Math.abs(targetW - lastFitW) <= 1 && Math.abs(targetH - lastFitH) <= 1) return;
      lastFitW = targetW; // 先记账，避免相邻两次调用重复 resize
      lastFitH = targetH;
      try {
        const dpr = window.devicePixelRatio || 1;
        await appWindow.setSize(new PhysicalSize(Math.round(targetW * dpr), Math.round(targetH * dpr)));
        // 与 CSS #app 的圆角保持一致（HUD 13px / 展开 18px），按 DPR 换算成物理像素，
        // 让窗口区域也是圆角，系统亚克力与阴影不会从圆角外露出矩形。
        const radius = Math.round((compact ? 13 : 18) * dpr);
        await invoke('force_window_resize', { radius });
      } catch (e) {
        lastFitW = 0; // 失败允许下次重试
        lastFitH = 0;
        console.warn('[tr] fitContent:', e);
      }
    },

    getVersion: () => invoke('get_version'),
    getPrefs: () => invoke('get_prefs'),

    startPolling,
    stopPolling,

    // 检查更新：返回 Promise<string|null>（有更新时返回最新版本号并同时
    // 触发 update-available 事件；无更新返回 null；失败时 reject）
    startUpdate: () => invoke('check_update'),
    applyUpdate: () => { invoke('apply_update'); },
  };
})();

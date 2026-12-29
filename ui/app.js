(function () {
  'use strict';

  const CLIENT_META = {
    claude: {
      label: 'Claude',
      color: '#d97757',
      bg: '#fdf1ec',
      svg: '<path fill="#d97757" fill-rule="evenodd" d="M4.709 15.955l4.72-2.647.08-.23-.08-.128H9.2l-.79-.048-2.698-.073-2.339-.097-2.266-.122-.571-.121L0 11.784l.055-.352.48-.321.686.06 1.52.103 2.278.158 1.652.097 2.449.255h.389l.055-.157-.134-.098-.103-.097-2.358-1.596-2.552-1.688-1.336-.972-.724-.491-.364-.462-.158-1.008.656-.722.881.06.225.061.893.686 1.908 1.476 2.491 1.833.365.304.145-.103.019-.073-.164-.274-1.355-2.446-1.446-2.49-.644-1.032-.17-.619a2.97 2.97 0 01-.104-.729L6.283.134 6.696 0l.996.134.42.364.62 1.414 1.002 2.229 1.555 3.03.456.898.243.832.091.255h.158V9.01l.128-1.706.237-2.095.23-2.695.08-.76.376-.91.747-.492.584.28.48.685-.067.444-.286 1.851-.559 2.903-.364 1.942h.212l.243-.242.985-1.306 1.652-2.064.73-.82.85-.904.547-.431h1.033l.76 1.129-.34 1.166-1.064 1.347-.881 1.142-1.264 1.7-.79 1.36.073.11.188-.02 2.856-.606 1.543-.28 1.841-.315.833.388.091.395-.328.807-1.969.486-2.309.462-3.439.813-.042.03.049.061 1.549.146.662.036h1.622l3.02.225.79.522.474.638-.079.485-1.215.62-1.64-.389-3.829-.91-1.312-.329h-.182v.11l1.093 1.068 2.006 1.81 2.509 2.33.127.578-.322.455-.34-.049-2.205-1.657-.851-.747-1.926-1.62h-.128v.17l.444.649 2.345 3.521.122 1.08-.17.353-.608.213-.668-.122-1.374-1.925-1.415-2.167-1.143-1.943-.14.08-.674 7.254-.316.37-.729.28-.607-.461-.322-.747.322-1.476.389-1.924.315-1.53.286-1.9.17-.632-.012-.042-.14.018-1.434 1.967-2.18 2.945-1.726 1.845-.414.164-.717-.37.067-.662.401-.589 2.388-3.036 1.44-1.882.93-1.086-.006-.158h-.055L4.132 18.56l-1.13.146-.487-.456.061-.746.231-.243 1.908-1.312-.006.006z"/>'
    },
    codex: {
      label: 'Codex',
      color: '#111827',
      bg: '#f1f3f6',
      svg: '<path fill="#111827" fill-rule="evenodd" d="M9.205 8.658v-2.26c0-.19.072-.333.238-.428l4.543-2.616c.619-.357 1.356-.523 2.117-.523 2.854 0 4.662 2.212 4.662 4.566 0 .167 0 .357-.024.547l-4.71-2.759a.797.797 0 00-.856 0l-5.97 3.473zm10.609 8.8V12.06c0-.333-.143-.57-.429-.737l-5.97-3.473 1.95-1.118a.433.433 0 01.476 0l4.543 2.617c1.309.76 2.189 2.378 2.189 3.948 0 1.808-1.07 3.473-2.76 4.163zM7.802 12.703l-1.95-1.142c-.167-.095-.239-.238-.239-.428V5.899c0-2.545 1.95-4.472 4.591-4.472 1 0 1.927.333 2.712.928L8.23 5.067c-.285.166-.428.404-.428.737v6.898zM12 15.128l-2.795-1.57v-3.33L12 8.658l2.795 1.57v3.33L12 15.128zm1.796 7.23c-1 0-1.927-.332-2.712-.927l4.686-2.712c.285-.166.428-.404.428-.737v-6.898l1.974 1.142c.167.095.238.238.238.428v5.233c0 2.545-1.974 4.472-4.614 4.472zm-5.637-5.303l-4.544-2.617c-1.308-.761-2.188-2.378-2.188-3.948A4.482 4.482 0 014.21 6.327v5.423c0 .333.143.571.428.738l5.947 3.449-1.95 1.118a.432.432 0 01-.476 0zm-.262 3.9c-2.688 0-4.662-2.021-4.662-4.519 0-.19.024-.38.047-.57l4.686 2.71c.286.167.571.167.856 0l5.97-3.448v2.26c0 .19-.07.333-.237.428l-4.543 2.616c-.619.357-1.356.523-2.117.523zm5.899 2.83a5.947 5.947 0 005.827-4.756C22.287 18.339 24 15.84 24 13.296c0-1.665-.713-3.282-1.998-4.448.119-.5.19-.999.19-1.498 0-3.401-2.759-5.947-5.946-5.947-.642 0-1.26.095-1.88.31A5.962 5.962 0 0010.205 0a5.947 5.947 0 00-5.827 4.757C1.713 5.447 0 7.945 0 10.49c0 1.666.713 3.283 1.998 4.448-.119.5-.19 1-.19 1.499 0 3.401 2.759 5.946 5.946 5.946.642 0 1.26-.095 1.88-.309a5.96 5.96 0 004.162 1.713z"/>'
    },
    dsh: {
      label: 'DSH',
      color: '#4d6bfe',
      bg: '#eef2ff',
      svg: '<path fill="#4d6bfe" fill-rule="evenodd" d="M23.748 4.482c-.254-.124-.364.113-.512.234-.051.039-.094.09-.137.136-.372.397-.806.657-1.373.626-.829-.046-1.537.214-2.163.848-.133-.782-.575-1.248-1.247-1.548-.352-.156-.708-.311-.955-.65-.172-.241-.219-.51-.305-.774-.055-.16-.11-.323-.293-.35-.2-.031-.278.136-.356.276-.313.572-.434 1.202-.422 1.84.027 1.436.633 2.58 1.838 3.393.137.093.172.187.129.323-.082.28-.18.552-.266.833-.055.179-.137.217-.329.14a5.526 5.526 0 01-1.736-1.18c-.857-.828-1.631-1.742-2.597-2.458a11.365 11.365 0 00-.689-.471c-.985-.957.13-1.743.388-1.836.27-.098.093-.432-.779-.428-.872.004-1.67.295-2.687.684a3.055 3.055 0 01-.465.137 9.597 9.597 0 00-2.883-.102c-1.885.21-3.39 1.102-4.497 2.623C.082 8.606-.231 10.684.152 12.85c.403 2.284 1.569 4.175 3.36 5.653 1.858 1.533 3.997 2.284 6.438 2.14 1.482-.085 3.133-.284 4.994-1.86.47.234.962.327 1.78.397.63.059 1.236-.03 1.705-.128.735-.156.684-.837.419-.961-2.155-1.004-1.682-.595-2.113-.926 1.096-1.296 2.746-2.642 3.392-7.003.05-.347.007-.565 0-.845-.004-.17.035-.237.23-.256a4.173 4.173 0 001.545-.475c1.396-.763 1.96-2.015 2.093-3.517.02-.23-.004-.467-.247-.588zM11.581 18c-2.089-1.642-3.102-2.183-3.52-2.16-.392.024-.321.471-.235.763.09.288.207.486.371.739.114.167.192.416-.113.603-.673.416-1.842-.14-1.897-.167-1.361-.802-2.5-1.86-3.301-3.307-.774-1.393-1.224-2.887-1.298-4.482-.02-.386.093-.522.477-.592a4.696 4.696 0 011.529-.039c2.132.312 3.946 1.265 5.468 2.774.868.86 1.525 1.887 2.202 2.891.72 1.066 1.494 2.082 2.48 2.914.348.292.625.514.891.677-.802.09-2.14.11-3.054-.614zm1-6.44a.306.306 0 01.415-.287.302.302 0 01.2.288.306.306 0 01-.31.307.303.303 0 01-.304-.308zm3.11 1.596c-.2.081-.399.151-.59.16a1.245 1.245 0 01-.798-.254c-.274-.23-.47-.358-.552-.758a1.73 1.73 0 01.016-.588c.07-.327-.008-.537-.239-.727-.187-.156-.426-.199-.688-.199a.559.559 0 01-.254-.078c-.11-.054-.2-.19-.114-.358.028-.054.16-.186.192-.21.356-.202.767-.136 1.146.016.352.144.618.408 1.001.782.391.451.462.576.685.914.176.265.336.537.445.848.067.195-.019.354-.25.452z"/>'
    },
    zcode: {
      label: 'ZCode',
      color: '#1e293b',
      bg: '#f1f5f9',
      svg: '<path fill="#1e293b" fill-rule="evenodd" d="M12.105 2L9.927 4.953H.653L2.83 2h9.276zM23.254 19.048L21.078 22h-9.242l2.174-2.952h9.244zM24 2L9.264 22H0L14.736 2H24z"/>'
    },
    antigravity: {
      label: 'Antigravity',
      color: '#3186ff',
      bg: '#eef4ff',
      svg: '<g clip-path="url(#agClip)"><rect width="24" height="24" fill="#3186ff"/><rect width="24" height="24" fill="url(#agGreen)"/><rect width="24" height="24" fill="url(#agYellow)"/><rect width="24" height="24" fill="url(#agRed)"/></g>'
    }
  };

  const VIEW_TITLE = {
    overview: '概览',
    sessions: '会话',
    projects: '项目',
    limits: '额度',
    taskbar: '任务栏',
    peripherals: '外设'
  };

  // Same shapes as assets/device_*.png, which the taskbar strip draws.
  const PERIPHERAL_ICON = {
    keyboard: '<path fill="currentColor" fill-rule="evenodd" d="M4 4.5h16a3 3 0 0 1 3 3v9a3 3 0 0 1-3 3H4a3 3 0 0 1-3-3v-9a3 3 0 0 1 3-3zM4 8v2.6h2.5V8zM8.5 8v2.6H11V8zM13 8v2.6h2.5V8zM17.5 8v2.6H20V8zM6.5 13.5V16h11v-2.5z"/>',
    mouse: '<path fill="currentColor" fill-rule="evenodd" d="M12 1.5a6.8 6.8 0 0 1 6.8 6.8v7.4a6.8 6.8 0 0 1-13.6 0V8.3A6.8 6.8 0 0 1 12 1.5zM12 4.8a1.4 1.4 0 0 0-1.4 1.4v3.6a1.4 1.4 0 0 0 2.8 0V6.2A1.4 1.4 0 0 0 12 4.8z"/>'
  };

  const PERIPHERAL_LINK = {
    wireless: { text: '2.4G', cls: 'src-badge' },
    bluetooth: { text: '蓝牙', cls: 'src-badge' },
    asleep: { text: '休眠', cls: 'src-badge muted', note: '唤醒后更新' },
    wired: { text: '插线', cls: 'src-badge', note: '拔线后更新' },
    absent: { text: '未连接', cls: 'src-badge muted', note: '连上后更新' }
  };

  const SOURCE_LABEL = {
    oauth: '官方接口',
    cli: '本地 CLI',
    rpc: '本地 CLI',
    local: '会话快照',
    error: '异常'
  };

  const state = {
    view: 'overview',
    period: 'today',
    trendMetric: 'tokens',
    breakdownMode: 'clients',
    clientFilter: 'all',
    search: '',
    sort: 'recent',
    page: 1,
    pageSize: 50,
    includeSubagents: false,
    expandedKey: null,
    childrenCache: {},
    usdToCny: 7.2,
    overview: null,
    limits: [],
    status: null,
    tray: null,
    taskbarConfig: null,
    update: null,
    peripheralTimer: null,
    verFeedbackTimer: null,
    reqSeq: 0
  };

  function el(id) {
    return document.getElementById(id);
  }

  function esc(str) {
    return String(str ?? '')
      .replaceAll('&', '&amp;')
      .replaceAll('<', '&lt;')
      .replaceAll('>', '&gt;')
      .replaceAll('"', '&quot;')
      .replaceAll("'", '&#39;');
  }

  function clientInfo(key) {
    return CLIENT_META[key] || { label: key, color: '#5b6d80', svg: '<circle cx="12" cy="12" r="5" fill="currentColor"/>' };
  }

  function toolBadge(key, mini) {
    const info = clientInfo(key);
    const sz = mini ? 15 : 16;
    const bgStyle = mini ? '' : `style="background:${info.bg || '#f4f6fa'};border-color:transparent"`;
    return `<span class="brand-dot ${mini ? 'mini' : ''}" ${bgStyle}><svg width="${sz}" height="${sz}" viewBox="0 0 24 24" aria-hidden="true">${info.svg}</svg></span>`;
  }

  function toolPill(key) {
    const info = clientInfo(key);
    return `<span class="tool-pill">${toolBadge(key, true)}<span>${esc(info.label)}</span></span>`;
  }

  function fmtTokens(n) {
    const v = Number(n || 0);
    if (v >= 1e9) return (v / 1e9).toFixed(2) + 'B';
    if (v >= 1e6) return (v / 1e6).toFixed(2) + 'M';
    if (v >= 1e3) return (v / 1e3).toFixed(1) + 'K';
    return String(Math.round(v));
  }

  function fmtCny(usd) {
    const cny = Number(usd || 0) * state.usdToCny;
    if (cny >= 1000) return '¥' + Math.round(cny).toLocaleString('en-US');
    if (cny >= 100) return '¥' + cny.toFixed(1);
    return '¥' + cny.toFixed(2);
  }

  function fmtUsd(usd) {
    const v = Number(usd || 0);
    if (v >= 1000) return '$' + Math.round(v).toLocaleString('en-US');
    if (v >= 100) return '$' + v.toFixed(1);
    return '$' + v.toFixed(2);
  }

  function fmtCount(n) {
    return Number(n || 0).toLocaleString('en-US');
  }

  function fmtRelative(ms) {
    const t = Number(ms || 0);
    if (!t) return '暂无';
    const diff = Date.now() - t;
    if (diff < 60000) return '刚刚';
    if (diff < 3600000) return Math.floor(diff / 60000) + ' 分钟前';
    if (diff < 86400000) return Math.floor(diff / 3600000) + ' 小时前';
    const d = new Date(t);
    const mm = String(d.getMonth() + 1).padStart(2, '0');
    const dd = String(d.getDate()).padStart(2, '0');
    return mm + '-' + dd;
  }

  function fmtCountdown(resetMs) {
    if (!resetMs) return '';
    const diff = Number(resetMs) - Date.now();
    if (diff <= 0) return '即将重置';
    const mins = Math.floor(diff / 60000);
    const hrs = Math.floor(mins / 60);
    const days = Math.floor(hrs / 24);
    if (days >= 1) return days + ' 天 ' + (hrs % 24) + ' 小时后重置';
    if (hrs >= 1) return hrs + ' 小时 ' + (mins % 60) + ' 分钟后重置';
    return mins + ' 分钟后重置';
  }

  function meterTone(provider, remPct) {
    if (remPct < 15) return 'danger';
    if (remPct < 40) return 'warn';
    return 'brand-' + provider;
  }

  async function apiGet(url) {
    let r = await fetch(url, { cache: 'no-store' });
    if (r.status >= 500) {
      await new Promise(resolve => setTimeout(resolve, 150));
      r = await fetch(url, { cache: 'no-store' });
    }
    if (!r.ok) throw new Error('HTTP ' + r.status);
    return r.json();
  }

  async function apiPost(url, body) {
    const opts = { method: 'POST', cache: 'no-store' };
    if (body !== undefined) {
      opts.headers = { 'Content-Type': 'application/json' };
      opts.body = JSON.stringify(body);
    }
    const r = await fetch(url, opts);
    if (!r.ok) throw new Error('HTTP ' + r.status);
    return r.json();
  }

  function showTip(evt, html) {
    const tip = el('chartTip');
    tip.innerHTML = html;
    tip.hidden = false;
    const pad = 14;
    const x = Math.min(window.innerWidth - tip.offsetWidth - 12, evt.clientX + pad);
    const y = Math.min(window.innerHeight - tip.offsetHeight - 12, evt.clientY + pad);
    tip.style.left = Math.max(8, x) + 'px';
    tip.style.top = Math.max(8, y) + 'px';
  }

  function hideTip() {
    el('chartTip').hidden = true;
  }

  function syncPlatformUi(platform) {
    const isMac = platform === 'macos' || document.documentElement.classList.contains('platform-macos');
    document.documentElement.classList.toggle('platform-macos', isMac);
    if (!isMac) return;
    VIEW_TITLE.taskbar = '菜单栏';
    const navLbl = document.querySelector('.nav-btn[data-view="taskbar"] span');
    if (navLbl) navLbl.textContent = '菜单栏';
    if (state.view === 'taskbar') el('stageTitle').textContent = '菜单栏';
    if (el('tbPreviewDesc')) el('tbPreviewDesc').textContent = '改动会立即同步到屏幕顶部菜单栏，点开菜单可唤出主窗口或快速刷新';
    if (el('tbItemsDesc')) el('tbItemsDesc').textContent = '按勾选顺序显示在顶部菜单栏，去掉不用的项会自动收窄显示长度';
    if (el('tbLayoutHeading')) el('tbLayoutHeading').textContent = '统计口径';
  }

  function updateStatusStrip() {
    const strip = el('statusStrip');
    const st = state.status;
    if (st && st.platform) syncPlatformUi(st.platform);
    // The ledger's sync time would read as the time of the battery levels.
    if (state.view === 'peripherals') {
      strip.textContent = '';
      return;
    }
    const ov = state.overview;
    if (st && st.scanning) {
      strip.textContent = '正在后台增量扫描本地记录…';
      return;
    }
    if (st && st.last_error) {
      strip.textContent = '上次扫描提示：' + st.last_error;
      return;
    }
    const parts = [];
    if (ov && ov.last_scan_ms) parts.push('上次同步 ' + fmtRelative(ov.last_scan_ms));
    if (ov && ov.last_scan_duration_ms != null) parts.push('耗时 ' + (ov.last_scan_duration_ms / 1000).toFixed(2) + ' 秒');
    if (st && st.last_stats) {
      parts.push('跳过未变动 ' + fmtCount(st.last_stats.files_skipped) + ' / ' + fmtCount(st.last_stats.files_total) + ' 份');
    } else if (ov && ov.last_scan_files != null) {
      parts.push('共 ' + fmtCount(ov.last_scan_files) + ' 份本地记录');
    }
    strip.textContent = parts.length ? parts.join(' · ') : '只读本地账本，不改动任何原文件。';
  }

  function renderHero(ov) {
    const sp = ov.speed || {};
    let speedMain = '暂无';
    let speedSub = '无带首字耗时样本';
    if (sp.mode === 'pure' && sp.pure_tok_s != null) {
      speedMain = Math.round(sp.pure_tok_s) + ' tok/s';
      const e2e = sp.e2e_tok_s != null ? '含首字 ' + Math.round(sp.e2e_tok_s) : '';
      const ratio = sp.ttft_ratio != null ? '等首字 ' + Math.round(sp.ttft_ratio * 100) + '%' : '';
      speedSub = [e2e, ratio].filter(Boolean).join(' · ');
    } else if (sp.mode === 'e2e' && sp.e2e_tok_s != null) {
      speedMain = Math.round(sp.e2e_tok_s) + ' tok/s';
      speedSub = '含首字等待';
    }

    const hit = Number(ov.cache_hit_pct || 0);
    const periodLabel = state.period === 'today' ? '今日总用量' : (state.period === 'month' ? '本月总用量' : '累计总用量');

    el('heroGrid').innerHTML = [
      `<div class="hero-main">
        <div class="hero-eyebrow">
          <span>${periodLabel}</span>
          <span class="hero-chip">${esc(fmtCount(ov.session_count))} 会话 · ${esc(fmtCount(ov.call_count))} 次</span>
        </div>
        <div class="hero-big">${esc(fmtTokens(ov.total_tokens))}</div>
        <div class="hero-sub">输入 ${esc(fmtTokens(ov.input_tokens))} · 缓存 ${esc(fmtTokens(ov.cache_read_tokens))} · 输出 ${esc(fmtTokens(ov.output_tokens))}</div>
      </div>`,
      `<div class="stat-tile">
        <div class="stat-label">估算花销</div>
        <div class="stat-value">${esc(fmtCny(ov.cost_usd))}</div>
        <div class="stat-sub">折合 ${esc(fmtUsd(ov.cost_usd))}</div>
      </div>`,
      `<div class="stat-tile">
        <div class="stat-label">缓存命中率</div>
        <div class="stat-value">${hit.toFixed(1)}%</div>
        <div class="kpi-bar"><i style="width:${Math.min(100, Math.max(0, hit)).toFixed(1)}%"></i></div>
        <div class="stat-sub">写入缓存 ${esc(fmtTokens(ov.cache_write_tokens))}</div>
      </div>`,
      `<div class="stat-tile">
        <div class="stat-label">纯吐字速度</div>
        <div class="stat-value ok">${esc(speedMain)}</div>
        <div class="stat-sub">${esc(speedSub)}</div>
      </div>`
    ].join('');
  }

  function compactWinLabelHtml(label) {
    const raw = String(label || '');
    const sep = raw.lastIndexOf(' · ');
    if (sep === -1) return `<span class="win-name">${esc(raw)}</span>`;
    const head = raw.slice(0, sep).replace(/\s+models\b/gi, '').replace(/\s+and\s+/gi, '/').trim();
    const period = raw.slice(sep);
    return `<span class="win-name">${esc(head)}</span><span class="win-period">${esc(period)}</span>`;
  }

  function renderQuotaStrip(items) {
    const order = ['claude', 'codex', 'antigravity'];
    const byKey = new Map(items.map(p => [p.provider, p]));
    el('quotaStrip').innerHTML = order.map(key => {
      const p = byKey.get(key);
      const info = clientInfo(key);
      const head = `<div class="provider-id">${toolBadge(key, false)}<span>${esc(info.label)}</span></div>`;
      if (!p) {
        return `<div class="quota-card">
          <div class="quota-top">${head}<span class="src-badge muted">等待中</span></div>
          <p class="quota-msg">正在拉取…</p>
        </div>`;
      }
      const badgeCls = p.status === 'unavailable'
        ? 'src-badge muted'
        : (p.status !== 'ok' ? 'src-badge err' : (p.source === 'local' ? 'src-badge local' : 'src-badge'));
      const badgeTxt = p.status === 'unavailable'
        ? '未登录'
        : (p.status !== 'ok' ? '异常' : (SOURCE_LABEL[p.source] || p.source));
      const top = `<div class="quota-top">${head}<span class="${badgeCls}">${esc(badgeTxt)}</span></div>`;
      if (p.status !== 'ok' || !p.windows || !p.windows.length) {
        return `<div class="quota-card">${top}<p class="quota-msg">${esc(p.message || '暂无可用额度')}</p></div>`;
      }
      const wins = p.windows.slice(0, 4).map(w => {
        const rem = Number(w.remaining_pct || 0);
        const tone = meterTone(key, rem);
        const pctCls = tone === 'danger' ? 'win-pct danger' : (tone === 'warn' ? 'win-pct warn' : 'win-pct');
        const width = Math.max(0, Math.min(100, rem)).toFixed(1);
        return `<div class="win-row">
          <div class="win-line">
            <span class="win-label" title="${esc(w.label)}">${compactWinLabelHtml(w.label)}</span>
            <span class="${pctCls}">剩 ${rem.toFixed(0)}%</span>
          </div>
          <div class="meter ${tone}"><i style="width:${width}%"></i></div>
        </div>`;
      }).join('');
      return `<div class="quota-card">${top}<div class="quota-windows">${wins}</div></div>`;
    }).join('');
  }

  function renderHeatmap(days) {
    const wrap = el('heatmapWrap');
    if (!days || !days.length) {
      wrap.innerHTML = '<div class="empty-cell">暂无活跃记录</div>';
      el('streakStrip').innerHTML = '';
      return;
    }
    const startPad = new Date(days[0].day + 'T00:00:00').getDay();
    const cell = 15;
    const gap = 3;
    const pitch = cell + gap;
    const leftPad = 30;
    const topPad = 21;
    const weeks = Math.ceil((startPad + days.length) / 7);
    const gridWidth = weeks * pitch - gap;
    const gridHeight = 7 * pitch - gap;
    const width = leftPad + gridWidth + 5;
    const height = topPad + gridHeight + 2;
    const palette = ['#edf1f5', '#dbe8f3', '#bed6ed', '#9bbfe3', '#78a5d4', '#5688c1', '#3869a6'];
    const activeSorted = days.map(d => Number(d.total_tokens || 0)).filter(v => v > 0).sort((a, b) => a - b);
    const cuts = [.16, .33, .5, .67, .84].map(q =>
      activeSorted.length ? activeSorted[Math.min(activeSorted.length - 1, Math.floor(q * activeSorted.length))] : 0
    );
    const rects = [];
    const months = [];
    let activeDays = 0;
    let bestDay = null;
    let curRun = 0;
    let longestRun = 0;
    days.forEach((d, i) => {
      const index = startPad + i;
      const col = Math.floor(index / 7);
      const row = index % 7;
      const x = leftPad + col * pitch;
      const y = topPad + row * pitch;
      const tok = Number(d.total_tokens || 0);
      let level = 0;
      if (tok > 0) {
        activeDays++;
        curRun++;
        longestRun = Math.max(longestRun, curRun);
        if (!bestDay || tok > Number(bestDay.total_tokens)) bestDay = d;
        level = 1;
        for (let k = 0; k < cuts.length; k++) {
          if (tok > cuts[k]) level = k + 2;
        }
      } else {
        curRun = 0;
      }
      const monthKey = d.day.slice(0, 7);
      if (!months.length || months[months.length - 1].key !== monthKey) {
        months.push({ key: monthKey, x, month: Number(d.day.slice(5, 7)) });
      }
      rects.push(`<rect x="${x}" y="${y}" width="${cell}" height="${cell}" rx="4" fill="${palette[level]}" data-day="${esc(d.day)}" data-tok="${tok}" data-cost="${Number(d.cost_usd || 0)}" data-calls="${Number(d.call_count || 0)}" class="heat-cell" />`);
    });
    const monthLabels = months.slice(-12).map(m => {
      const x = Math.min(m.x, width - 38);
      return `<text x="${x}" y="15" font-size="14">${m.month}月</text>`;
    }).join('');
    const weekLabels = [
      { row: 1, text: '一' },
      { row: 3, text: '三' },
      { row: 5, text: '五' }
    ].map(w => `<text x="6" y="${topPad + w.row * pitch + 12}" font-size="14">${w.text}</text>`).join('');
    wrap.innerHTML = `<svg width="${width}" height="${height}" viewBox="0 0 ${width} ${height}" role="img" aria-label="全年活跃热力图">
      ${monthLabels}
      ${weekLabels}
      ${rects.join('')}
    </svg>`;
    el('streakStrip').innerHTML = [
      `<div class="streak-box"><span>全年活跃天数</span><strong>${activeDays} 天</strong></div>`,
      `<div class="streak-box"><span>当前连续活跃</span><strong>${curRun} 天</strong></div>`,
      `<div class="streak-box"><span>最长连续活跃</span><strong>${longestRun} 天</strong></div>`,
      `<div class="streak-box"><span>单日峰值（${bestDay ? esc(bestDay.day.slice(5)) : '—'}）</span><strong>${bestDay ? esc(fmtTokens(bestDay.total_tokens)) : '—'}</strong></div>`
    ].join('');
    wrap.querySelectorAll('.heat-cell').forEach(node => {
      node.addEventListener('mousemove', evt => {
        const d = node.getAttribute('data-day');
        const tok = Number(node.getAttribute('data-tok'));
        const cost = Number(node.getAttribute('data-cost'));
        const calls = Number(node.getAttribute('data-calls'));
        showTip(evt, `${esc(d)}<br>${esc(fmtTokens(tok))} tokens · ${esc(fmtCny(cost))} · ${fmtCount(calls)} 次`);
      });
      node.addEventListener('mouseleave', hideTip);
    });
  }

  function renderDailyChart(days) {
    const wrap = el('dailyChartWrap');
    const isCost = state.trendMetric === 'cost';
    const vals = (days || []).map(d => isCost ? Number(d.cost_usd || 0) : Number(d.total_tokens || 0));
    const total = vals.reduce((a, b) => a + b, 0);
    el('daily30Meta').textContent = '合计 ' + (isCost ? fmtCny(total) : fmtTokens(total));
    if (!days || !days.length) {
      wrap.innerHTML = '<div class="empty-cell">暂无走势数据</div>';
      return;
    }
    const peakVal = Math.max(...vals);
    const peakIndex = peakVal > 0 ? vals.indexOf(peakVal) : -1;
    const maxVal = Math.max(isCost ? 0.01 : 1, peakVal);
    const plotLeft = 21;
    const plotRight = 95;
    const plotTop = 7;
    const plotBottom = 85;
    const plotHeight = plotBottom - plotTop;
    const step = (plotRight - plotLeft) / days.length;
    const barWidth = Math.min(5, step * .72);
    const grid = [0, .5, 1].map(f => {
      const y = plotBottom - plotHeight * f;
      const label = isCost ? fmtCny(maxVal * f) : fmtTokens(maxVal * f);
      return `<line x1="${plotLeft}%" y1="${y}%" x2="${plotRight}%" y2="${y}%" stroke="#e6ebf2" stroke-dasharray="${f === 0 ? 'none' : '3 4'}" />
        <text x="19%" y="${y}%" dy="4" text-anchor="end" font-size="14">${esc(label)}</text>`;
    }).join('');
    const bars = days.map((d, i) => {
      const value = vals[i];
      const height = value > 0 ? Math.max(1.5, value / maxVal * plotHeight) : 0;
      const center = plotLeft + (i + .5) * step;
      const x = center - barWidth / 2;
      const y = plotBottom - height;
      const fill = i === peakIndex ? 'url(#dailyPeakFill)' : 'url(#dailyBarFill)';
      const showDate = i === 0 || i === days.length - 1 || (days.length >= 20 && i === 14);
      const label = showDate
        ? `<text x="${center}%" y="97%" text-anchor="middle" font-size="14">${esc(d.day.slice(5))}</text>`
        : '';
      return `<rect x="${x}%" y="${y}%" width="${barWidth}%" height="${height}%" rx="3" fill="${fill}" data-day="${esc(d.day)}" data-tok="${Number(d.total_tokens || 0)}" data-cost="${Number(d.cost_usd || 0)}" data-calls="${Number(d.call_count || 0)}" class="bar-cell" />${label}`;
    }).join('');
    wrap.innerHTML = `<svg width="100%" height="100%" role="img" aria-label="近 30 天${isCost ? '花销' : '用量'}走势">
      <defs>
        <linearGradient id="dailyBarFill" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stop-color="#729ad8" />
          <stop offset="100%" stop-color="#c3d6ef" />
        </linearGradient>
        <linearGradient id="dailyPeakFill" x1="0" y1="0" x2="0" y2="1">
          <stop offset="0%" stop-color="#285ba8" />
          <stop offset="100%" stop-color="#7b9fd8" />
        </linearGradient>
      </defs>
      ${grid}
      ${bars}
    </svg>`;
    wrap.querySelectorAll('.bar-cell').forEach(node => {
      node.addEventListener('mousemove', evt => {
        const d = node.getAttribute('data-day');
        const tok = Number(node.getAttribute('data-tok'));
        const cost = Number(node.getAttribute('data-cost'));
        const calls = Number(node.getAttribute('data-calls'));
        showTip(evt, `${esc(d)}<br>${esc(fmtTokens(tok))} tokens · ${esc(fmtCny(cost))} · ${fmtCount(calls)} 次`);
      });
      node.addEventListener('mouseleave', hideTip);
    });
  }

  function renderBreakdown(ov) {
    const mode = state.breakdownMode;
    el('breakdownTitle').textContent = mode === 'clients' ? '工具构成' : '模型构成';
    const rows = mode === 'clients' ? (ov.clients || []) : (ov.models || []);
    const wrap = el('breakdownWrap');
    if (!rows.length) {
      wrap.innerHTML = '<div class="empty-cell">当前时间范围暂无记录</div>';
      return;
    }
    const maxTok = Math.max(1, ...rows.map(r => Number(r.total_tokens || 0)));
    const body = rows.slice(0, 5).map(r => {
      const pct = Math.max(3, Math.round((Number(r.total_tokens || 0) / maxTok) * 100));
      const barColor = mode === 'clients' ? clientInfo(r.client).color : '#2c5cc5';
      const labelCell = mode === 'clients'
        ? toolPill(r.client)
        : `<span class="cell-model" title="${esc(r.model)}">${esc(r.model)}</span>`;
      const sp = r.speed || {};
      const spTxt = sp.mode === 'pure' && sp.pure_tok_s != null
        ? `<span class="speed-pure">${Math.round(sp.pure_tok_s)} tok/s</span>`
        : '<span class="speed-none">—</span>';
      return `<tr>
        <td>${labelCell}</td>
        <td><div class="share-bar"><i style="width:${pct}%;background:${barColor}"></i></div></td>
        <td class="num">${esc(fmtTokens(r.total_tokens))}</td>
        <td class="num">${esc(fmtCny(r.cost_usd))}</td>
        <td class="num">${spTxt}</td>
      </tr>`;
    }).join('');

    wrap.innerHTML = `<div class="table-wrap"><table class="data-table">
      <thead><tr><th>${mode === 'clients' ? '工具' : '模型'}</th><th>占比</th><th class="num">Token</th><th class="num">花费</th><th class="num">纯吐字</th></tr></thead>
      <tbody>${body}</tbody>
    </table></div>`;
  }

  function renderSpeedCell(sp) {
    if (!sp) return '<span class="speed-none">暂无测速</span>';
    if (sp.mode === 'pure' && sp.pure_tok_s != null) {
      return `<span class="speed-pure">${Math.round(sp.pure_tok_s)} tok/s</span>`;
    }
    if (sp.mode === 'e2e' && sp.e2e_tok_s != null) {
      return `<span class="speed-none">含首字 ${Math.round(sp.e2e_tok_s)}</span>`;
    }
    return '<span class="speed-none">暂无测速</span>';
  }

  function renderCacheCell(pct) {
    if (pct == null || Number.isNaN(Number(pct))) return '<span class="speed-none">—</span>';
    const v = Number(pct);
    const txt = v.toFixed(1) + '%';
    if (v >= 75) return `<span class="cache-high">${txt}</span>`;
    if (v < 40) return `<span class="cache-low">${txt}</span>`;
    return `<span>${txt}</span>`;
  }

  function renderSessions(data) {
    const tbody = el('sessionsBody');
    if (!data.items || !data.items.length) {
      tbody.innerHTML = '<tr><td colspan="9" class="empty-cell">没有匹配的会话记录</td></tr>';
      el('sessionsPager').innerHTML = '';
      return;
    }
    const rows = [];
    for (const s of data.items) {
      const key = s.client + ':' + s.session_id;
      const expanded = state.expandedKey === key;
      const subTag = s.subagent_count > 0
        ? `<span class="sub-badge">+${s.subagent_count} 子</span>`
        : (s.is_subagent ? `<span class="sub-badge role">子会话${s.agent_role ? ' · ' + esc(s.agent_role) : ''}</span>` : '');
      rows.push(`<tr class="sess-row" data-key="${esc(key)}" data-client="${esc(s.client)}" data-sid="${esc(s.session_id)}" data-subs="${s.subagent_count || 0}">
        <td>${toolPill(s.client)}</td>
        <td class="cell-title" title="${esc(s.title)}"><div class="title-cell-inner"><span class="title-text">${esc(s.title)}</span>${subTag}</div></td>
        <td class="cell-proj" title="${esc(s.project_label || '未归类')}">${esc(s.project_label || '未归类')}</td>
        <td class="cell-model" title="${esc(s.model)}">${esc(s.model)}</td>
        <td class="num">${esc(fmtTokens(s.total_tokens))}</td>
        <td class="num">${renderCacheCell(s.cache_hit_pct)}</td>
        <td class="num">${esc(fmtCny(s.cost_usd))}</td>
        <td class="num">${renderSpeedCell(s.speed)}</td>
        <td class="num">${esc(fmtRelative(s.last_used_at_ms))}</td>
      </tr>`);
      if (expanded) {
        const sp = s.speed || {};
        const pureTxt = sp.pure_tok_s != null ? Math.round(sp.pure_tok_s) + ' tok/s' : '无单次测速';
        const e2eTxt = sp.e2e_tok_s != null ? Math.round(sp.e2e_tok_s) + ' tok/s' : '无';
        const ttftTxt = sp.avg_ttft_ms != null
          ? (sp.avg_ttft_ms / 1000).toFixed(2) + ' 秒（占 ' + Math.round((sp.ttft_ratio || 0) * 100) + '%）'
          : '未记录首字耗时';
        let childBlock = '';
        if (s.subagent_count > 0) {
          const cached = state.childrenCache[key];
          if (!cached) {
            childBlock = `<div class="children-box"><div class="children-title">正在读取 ${s.subagent_count} 个子会话…</div></div>`;
          } else if (cached.length) {
            const cRows = cached.map(ch => `<tr>
              <td><span class="sub-badge role">${esc(ch.agent_role || '子会话')}</span></td>
              <td class="cell-title" title="${esc(ch.title)}">${esc(ch.title)}</td>
              <td class="cell-model" title="${esc(ch.model)}">${esc(ch.model)}</td>
              <td class="num">${esc(fmtTokens(ch.total_tokens))}</td>
              <td class="num">${renderCacheCell(ch.cache_hit_pct)}</td>
              <td class="num">${esc(fmtCny(ch.cost_usd))}</td>
              <td class="num">${renderSpeedCell(ch.speed)}</td>
            </tr>`).join('');
            childBlock = `<div class="children-box">
              <div class="children-title">已合并计入的 ${cached.length} 个子会话</div>
              <table class="child-table"><tbody>${cRows}</tbody></table>
            </div>`;
          }
        }
        rows.push(`<tr class="detail-row"><td colspan="9">
          <div class="detail-grid">
            <div class="detail-item"><span>纯吐字速度（扣首字）</span><strong>${esc(pureTxt)}</strong></div>
            <div class="detail-item"><span>含首字速度（端到端）</span><strong>${esc(e2eTxt)}</strong></div>
            <div class="detail-item"><span>平均等首字时间</span><strong>${esc(ttftTxt)}</strong></div>
            <div class="detail-item"><span>有效测速覆盖</span><strong>${sp.stream_samples || 0} / ${s.call_count} 次调用</strong></div>
            <div class="detail-item"><span>新输入（不含缓存）</span><strong>${esc(fmtTokens(s.input_tokens))}</strong></div>
            <div class="detail-item"><span>缓存读取</span><strong>${esc(fmtTokens(s.cache_read_tokens))}</strong></div>
            <div class="detail-item"><span>缓存写入</span><strong>${esc(fmtTokens(s.cache_write_tokens))}</strong></div>
            <div class="detail-item"><span>输出（含思考）</span><strong>${esc(fmtTokens(s.output_tokens))}</strong></div>
          </div>
          ${childBlock}
        </td></tr>`);
      }
    }
    tbody.innerHTML = rows.join('');
    tbody.querySelectorAll('.sess-row').forEach(tr => {
      tr.addEventListener('click', async () => {
        const k = tr.getAttribute('data-key');
        const subs = Number(tr.getAttribute('data-subs') || 0);
        if (state.expandedKey === k) {
          state.expandedKey = null;
          renderSessions(data);
          return;
        }
        state.expandedKey = k;
        renderSessions(data);
        if (subs > 0 && !state.childrenCache[k]) {
          const client = tr.getAttribute('data-client');
          const sid = tr.getAttribute('data-sid');
          const qs = new URLSearchParams({ client, session_id: sid, period: state.period });
          const res = await apiGet('/api/session/children?' + qs.toString()).catch(() => ({ items: [] }));
          state.childrenCache[k] = res.items || [];
          if (state.expandedKey === k) renderSessions(data);
        }
      });
    });

    const totalPages = Math.max(1, Math.ceil(data.total / data.page_size));
    el('sessionsPager').innerHTML = `
      <span>共 ${fmtCount(data.total)} 个会话 · 第 ${data.page} / ${totalPages} 页（点击行展开明细）</span>
      <div class="pager-btns">
        <button type="button" class="side-act auto" id="prevPageBtn" ${data.page <= 1 ? 'disabled' : ''}>上一页</button>
        <button type="button" class="side-act auto" id="nextPageBtn" ${data.page >= totalPages ? 'disabled' : ''}>下一页</button>
      </div>`;
    const prevBtn = el('prevPageBtn');
    const nextBtn = el('nextPageBtn');
    if (prevBtn) prevBtn.addEventListener('click', () => { state.page = Math.max(1, state.page - 1); loadSessions(); });
    if (nextBtn) nextBtn.addEventListener('click', () => { state.page = Math.min(totalPages, state.page + 1); loadSessions(); });
  }

  function renderProjects(items) {
    const body = el('projectsBody');
    el('projectsMeta').textContent = '共 ' + items.length + ' 个项目文件夹';
    if (!items.length) {
      body.innerHTML = '<tr><td colspan="7" class="empty-cell">当前时间范围暂无项目数据</td></tr>';
      return;
    }
    const maxTok = Math.max(1, ...items.map(x => Number(x.total_tokens || 0)));
    body.innerHTML = items.map(p => {
      const pct = Math.max(3, Math.round((Number(p.total_tokens || 0) / maxTok) * 100));
      const tags = (p.clients || []).map(c => toolPill(c)).join('');
      return `<tr>
        <td class="cell-title" title="${esc(p.project_label)}"><strong>${esc(p.project_label)}</strong></td>
        <td><div class="client-tags">${tags}</div></td>
        <td class="num">${fmtCount(p.session_count)}</td>
        <td class="num">${esc(fmtTokens(p.total_tokens))}</td>
        <td><div class="share-bar"><i style="width:${pct}%"></i></div></td>
        <td class="num">${esc(fmtCny(p.cost_usd))}</td>
        <td class="num">${renderSpeedCell(p.speed)}</td>
      </tr>`;
    }).join('');
  }

  function renderLimitsDetail(items) {
    const baseOrder = ['claude', 'codex', 'antigravity'];
    const byKey = new Map(items.map(x => [x.provider, x]));
    const order = baseOrder.slice().sort((a, b) => {
      const pa = byKey.get(a);
      const pb = byKey.get(b);
      const oka = pa && pa.status === 'ok' && pa.windows && pa.windows.length ? 0 : 1;
      const okb = pb && pb.status === 'ok' && pb.windows && pb.windows.length ? 0 : 1;
      if (oka !== okb) return oka - okb;
      return baseOrder.indexOf(a) - baseOrder.indexOf(b);
    });
    el('limitsDetailGrid').innerHTML = order.map(key => {
      const p = byKey.get(key);
      const info = clientInfo(key);
      const head = `<div class="provider-id">${toolBadge(key, false)}<span>${esc(info.label)}</span></div>`;
      if (!p) {
        return `<div class="limit-detail-card is-compact">
          <div class="quota-top">${head}<div class="limit-head-right"><span class="limit-inline-msg">暂未拉取到额度记录</span><span class="src-badge muted">等待中</span></div></div>
        </div>`;
      }
      const badgeCls = p.status === 'unavailable'
        ? 'src-badge muted'
        : (p.status !== 'ok' ? 'src-badge err' : (p.source === 'local' ? 'src-badge local' : 'src-badge'));
      const badgeTxt = p.status === 'unavailable'
        ? '未登录'
        : (p.status !== 'ok' ? '异常' : (SOURCE_LABEL[p.source] || p.source));
      const updated = '更新于 ' + fmtRelative(p.updated_at_ms);
      if (p.status !== 'ok' || !p.windows || !p.windows.length) {
        return `<div class="limit-detail-card is-compact">
          <div class="quota-top">
            <div class="limit-compact-left">${head}<span class="limit-inline-msg">${esc(p.message || '暂无可用额度')}</span></div>
            <div class="limit-head-right"><span class="limit-time">${esc(updated)}</span><span class="${badgeCls}">${esc(badgeTxt)}</span></div>
          </div>
        </div>`;
      }
      const wins = p.windows.map(w => {
        const rem = Number(w.remaining_pct || 0);
        const tone = meterTone(key, rem);
        const pctCls = tone === 'danger' ? 'win-pct danger' : (tone === 'warn' ? 'win-pct warn' : 'win-pct');
        const cd = fmtCountdown(w.reset_at_ms);
        return `<div class="limit-win-tile">
          <div class="win-line"><span class="win-label">${esc(w.label)}</span><span class="${pctCls}">剩 ${rem.toFixed(1)}%</span></div>
          <div class="meter ${tone}"><i style="width:${Math.max(0, Math.min(100, rem)).toFixed(1)}%"></i></div>
          <div class="limit-reset">${esc(cd || '已用 ' + Number(w.used_pct || 0).toFixed(1) + '%')}</div>
        </div>`;
      }).join('');
      const gridCls = p.windows.length === 1 ? 'limit-windows-grid single' : 'limit-windows-grid';
      const note = p.message ? `<p class="limit-reset">${esc(p.message)}</p>` : '';
      return `<div class="limit-detail-card">
        <div class="quota-top">${head}<div class="limit-head-right"><span class="limit-time">${esc(updated)}</span><span class="${badgeCls}">${esc(badgeTxt)}</span></div></div>
        <div class="${gridCls}">${wins}</div>
        ${note}
      </div>`;
    }).join('');
  }

  function renderPeripherals(items) {
    el('peripheralGrid').innerHTML = items.length ? items.map(p => {
      const known = p.pct != null;
      const pct = Math.max(0, Math.min(100, Number(p.pct || 0)));
      const tone = meterTone('battery', pct);
      const pctCls = !known || tone.startsWith('brand') ? 'win-pct' : 'win-pct ' + tone;
      const link = PERIPHERAL_LINK[p.link] || PERIPHERAL_LINK.absent;
      const updated = known ? `<span class="limit-time">更新于 ${esc(fmtRelative(p.updated_at_ms))}</span>` : '';
      const note = p.charging ? '正在充电' : (link.note || (p.kind === 'keyboard' ? '打字时更新' : '自动更新'));
      return `<div class="limit-detail-card">
        <div class="quota-top">
          <div class="provider-id"><span class="brand-dot"><svg width="18" height="18" viewBox="0 0 24 24" aria-hidden="true">${PERIPHERAL_ICON[p.kind] || ''}</svg></span><span>${esc(p.name)}</span></div>
          <div class="limit-head-right">${updated}<span class="${link.cls}">${esc(link.text)}</span></div>
        </div>
        <div class="limit-windows-grid single"><div class="limit-win-tile">
          <div class="win-line"><span class="win-label">剩余电量</span><span class="${pctCls}">${known ? pct + '%' : '—'}</span></div>
          <div class="meter ${known ? tone : ''}"><i style="width:${pct}%"></i></div>
          <div class="limit-reset">${esc(note)}</div>
        </div></div>
      </div>`;
    }).join('') : '<div class="limit-detail-card is-compact"><div class="quota-top"><span class="limit-inline-msg">没有检测到支持的键盘或鼠标</span></div></div>';
  }

  async function loadPeripherals(fresh) {
    const data = await apiGet('/api/peripherals' + (fresh ? '?fresh=1' : ''));
    if (state.view === 'peripherals') renderPeripherals(data.items || []);
  }

  async function loadOverview() {
    const seq = ++state.reqSeq;
    const [status, ov, lim, tray] = await Promise.all([
      apiGet('/api/status'),
      apiGet('/api/overview?period=' + encodeURIComponent(state.period)),
      apiGet('/api/limits'),
      apiGet('/api/tray')
    ]);
    if (seq !== state.reqSeq) return;
    state.status = status;
    state.usdToCny = Number(status.usd_to_cny || 7.2);
    state.overview = ov;
    state.limits = lim.items || [];
    state.tray = tray;
    updateStatusStrip();
    renderHero(ov);
    renderQuotaStrip(state.limits);
    renderDailyChart(ov.daily30 || []);
    renderBreakdown(ov);
    renderHeatmap(ov.heatmap || []);
    renderLimitsDetail(state.limits);
  }

  async function loadSessions() {
    const seq = ++state.reqSeq;
    const qs = new URLSearchParams({
      period: state.period,
      client: state.clientFilter,
      q: state.search,
      sort: state.sort,
      page: String(state.page),
      page_size: String(state.pageSize),
      include_subagents: state.includeSubagents ? '1' : '0'
    });
    const data = await apiGet('/api/sessions?' + qs.toString());
    if (seq !== state.reqSeq) return;
    renderSessions(data);
  }

  async function loadProjects() {
    const seq = ++state.reqSeq;
    const data = await apiGet('/api/projects?period=' + encodeURIComponent(state.period));
    if (seq !== state.reqSeq) return;
    renderProjects(data.items || []);
  }

  async function loadLimits() {
    const lim = await apiGet('/api/limits');
    state.limits = lim.items || [];
    renderQuotaStrip(state.limits);
    renderLimitsDetail(state.limits);
  }

  function renderTaskbarPanel() {
    const cfg = state.taskbarConfig;
    if (!cfg) return;
    const isMac = (state.status && state.status.platform === 'macos') ||
      document.documentElement.classList.contains('platform-macos');
    const dockOn = state.status ? Boolean(state.status.dock_visible) : true;
    const enBtn = el('tbEnabledBtn');
    const dkBtn = el('tbDockBtn');
    enBtn.classList.toggle('active', Boolean(cfg.enabled));
    enBtn.textContent = isMac
      ? (cfg.enabled ? '菜单栏文字：开' : '菜单栏文字：关')
      : (cfg.enabled ? '任务栏小条：开' : '任务栏小条：关');
    dkBtn.classList.toggle('active', dockOn);
    dkBtn.textContent = dockOn ? '边缘条：开' : '边缘条：关';

    document.querySelectorAll('.tb-check').forEach(btn => {
      const k = btn.getAttribute('data-key');
      const checked = Boolean(cfg[k]);
      btn.classList.toggle('active', checked);
      btn.setAttribute('aria-pressed', String(checked));
    });
    document.querySelectorAll('#tbQuotaWindowTabs .seg-btn').forEach(btn => {
      btn.classList.toggle('active', btn.getAttribute('data-qwin') === (cfg.quota_window || 'weekly'));
    });
    document.querySelectorAll('#tbStyleTabs .seg-btn').forEach(btn => {
      btn.classList.toggle('active', btn.getAttribute('data-style') === cfg.style);
    });
    document.querySelectorAll('#tbAnchorTabs .seg-btn').forEach(btn => {
      btn.classList.toggle('active', btn.getAttribute('data-anchor') === cfg.anchor);
    });
    el('tbOffsetRange').value = String(cfg.offset_x || 0);
    el('tbOffsetVal').textContent = (cfg.offset_x || 0) + ' px';
    document.querySelectorAll('#tbThemeChips .tb-theme-btn').forEach(btn => {
      btn.classList.toggle('active', btn.getAttribute('data-theme') === cfg.theme);
    });
    el('tbTextColor').value = cfg.text_color || '#eef2f8';
    el('tbAccentColor').value = cfg.accent_color || '#7ea5ff';
    document.querySelectorAll('#tbFontTabs .seg-btn').forEach(btn => {
      btn.classList.toggle('active', btn.getAttribute('data-font') === cfg.font_scale);
    });

    // Live preview inside settings card
    const preview = el('tbPreviewWidget');
    preview.classList.toggle('off', !cfg.enabled);
    const tray = state.tray || {};
    const limMap = new Map((tray.limits || state.limits || []).map(p => [p.provider, p]));
    const qMode = cfg.quota_window || 'weekly';
    const pickRem = key => {
      const p = limMap.get(key);
      if (!p || p.status !== 'ok' || !p.windows || !p.windows.length) return null;
      const scoped = (() => {
        if (key === 'antigravity') {
          const gemini = p.windows.filter(w => /gemini/i.test(String(w.label || '')));
          if (gemini.length) return gemini;
        }
        if (key === 'claude') {
          const shared = p.windows.filter(w => !String(w.label || '').includes(' · '));
          if (shared.length) return shared;
        }
        return p.windows;
      })();
      const minOf = arr => {
        const vals = arr.map(w => Number(w.remaining_pct)).filter(Number.isFinite);
        return vals.length ? Math.max(0, Math.min(100, ...vals)) : null;
      };
      let v = null;
      if (qMode === 'five_hour') v = minOf(scoped.filter(w => /5\s*小时|5h|session/i.test(String(w.label || ''))));
      else if (qMode !== 'min') v = minOf(scoped.filter(w => /7\s*天|weekly|7d/i.test(String(w.label || ''))));
      return v !== null ? v : minOf(scoped);
    };
    const items = [];
    if (cfg.show_claude) items.push({ type: 'q', key: 'claude', short: 'Claude', pct: pickRem('claude'), col: '#d97757' });
    if (cfg.show_codex) items.push({ type: 'q', key: 'codex', short: 'Codex', pct: pickRem('codex'), col: '#e2e8f0' });
    if (cfg.show_antigravity) items.push({ type: 'q', key: 'antigravity', short: 'Agy', pct: pickRem('antigravity'), col: '#5c9bff' });
    if (cfg.show_today_cost) items.push({ type: 's', label: '今日', value: fmtCny(tray.today_cost_usd || 0) });
    if (cfg.show_today_tokens) items.push({ type: 's', label: '用量', value: fmtTokens(tray.today_tokens || 0) });
    if (cfg.show_speed) {
      const spd = tray.today_pure_tok_s != null ? Math.round(tray.today_pure_tok_s) + 't/s' : '—';
      items.push({ type: 's', label: '吐字', value: spd });
    }
    const batteries = [['show_keyboard', 'keyboard', '键盘'], ['show_mouse', 'mouse', '鼠标']].filter(([key]) => cfg[key]).map(([, kind, label]) => {
      const dev = (tray.peripherals || []).find(p => p.kind === kind);
      return { type: 'q', key: kind, short: label, pct: dev && dev.pct != null ? dev.pct : null, col: '#5fbe96', svg: PERIPHERAL_ICON[kind] };
    });

    const themeColors = {
      brand: { lbl: '#b6c0d0', val: '#eef2f8', col2: '#94b6ff' },
      neon: { lbl: '#44cef5', val: '#68e0ff', col2: '#a49cff' },
      mono: { lbl: '#c6ceda', val: '#f6f9fd', col2: '#e2e8f2' },
      warm: { lbl: '#e8c28a', val: '#fce0ae', col2: '#f4ac80' },
      custom: { lbl: cfg.text_color || '#eef2f8', val: cfg.accent_color || '#7ea5ff', col2: cfg.accent_color || '#7ea5ff' }
    };
    const pal = themeColors[cfg.theme] || themeColors.brand;

    const stripHtml = items => {
      if (cfg.style === 'compact') {
        const cols = [];
        for (let i = 0; i < items.length; i += 2) cols.push(items.slice(i, i + 2));
        return `<div class="tb-pv-cols">${cols.map((col, ci) => {
          const lc = ci % 2 === 1 ? pal.col2 : pal.lbl;
          return `<div class="tb-pv-col">${col.map(it => {
            const lbl = it.type === 'q' ? it.short : it.label;
            const val = it.type === 'q' ? (it.pct === null ? '—' : Math.round(it.pct) + '%') : it.value;
            const vc = it.type === 'q' && it.pct !== null && it.pct < 40
              ? (it.pct < 15 ? '#ff8c86' : '#f5cc86')
              : (ci % 2 === 1 ? pal.col2 : pal.val);
            const ic = it.type === 'q'
              ? `<span class="tb-pv-ic ${it.key === 'codex' ? 'inv' : ''}" style="color:${it.col}"><svg width="12" height="12" viewBox="0 0 24 24" aria-hidden="true">${it.svg || clientInfo(it.key).svg}</svg></span>`
              : '';
            return `<div class="tb-pv-line"><span class="tb-pv-lbl" style="color:${lc}">${ic}${esc(lbl)}</span><strong style="color:${vc}">${esc(val)}</strong></div>`;
          }).join('')}</div>`;
        }).join('')}</div>`;
      }
      return items.map(it => {
        if (it.type === 'q') {
          const low = it.pct !== null && it.pct < 40;
          const ringCol = it.pct === null ? '#4a5568' : (low ? (it.pct < 15 ? '#f0807c' : '#e0b36e') : (cfg.theme === 'brand' ? it.col : pal.val));
          const txtCol = it.pct === null ? '#808a98' : (low ? (it.pct < 15 ? '#ffa8a2' : '#f2ce92') : pal.val);
          const pctTxt = it.pct === null ? '—' : Math.round(it.pct) + '%';
          return `<span class="tb-pv-ring"><span class="tb-pv-dot" style="color:${ringCol}"><svg width="11" height="11" viewBox="0 0 24 24" aria-hidden="true">${it.svg || clientInfo(it.key).svg}</svg></span><span style="color:${txtCol}">${esc(pctTxt)}</span></span>`;
        }
        return `<span class="tb-pv-stat"><span style="color:${pal.lbl}">${esc(it.label)}</span><strong style="color:${pal.val}">${esc(it.value)}</strong></span>`;
      }).join('');
    };

    if (isMac) {
      const parts = items.map(it => {
        if (it.type === 'q') return `${it.short} ${it.pct === null ? '—' : Math.round(it.pct) + '%'}`;
        return it.value;
      });
      const txt = cfg.enabled && parts.length ? parts.join(' · ') : '';
      preview.innerHTML = `<span class="tb-mac-bar"><img src="/icon.png" alt="" />${txt ? `<span>${esc(txt)}</span>` : ''}</span>`;
    } else {
      preview.innerHTML = stripHtml(items);
      el('tbPreviewBattery').hidden = !batteries.length;
      el('tbPreviewBattery').innerHTML = stripHtml(batteries);
    }
  }

  async function saveTaskbarConfig(patch) {
    state.taskbarConfig = Object.assign({}, state.taskbarConfig || {}, patch);
    renderTaskbarPanel();
    const saved = await apiPost('/api/taskbar/config', patch);
    state.taskbarConfig = saved;
    renderTaskbarPanel();
  }

  window.__syncTaskbarConfig = () => {
    if (state.view === 'taskbar') loadTaskbar();
  };

  function renderUpdateStatus(u, fromManualCheck) {
    if (!u) return;
    state.update = u;
    const verBtn = el('versionCheckBtn');
    const banner = el('updateBanner');
    const title = el('updateTitle');
    const notes = el('updateNotes');
    const applyBtn = el('updateApplyBtn');
    const notesBtn = el('updateNotesBtn');
    const ignoreBtn = el('updateIgnoreBtn');

    const curVer = 'v' + (u.current_version || '0.1.0');
    const isIgnored = u.status === 'available' && u.ignored_version && u.ignored_version === u.latest_version;
    const showBanner =
      (u.status === 'available' && !isIgnored) ||
      u.status === 'downloading' ||
      u.status === 'applying' ||
      u.status === 'restarting' ||
      u.status === 'error';

    if (verBtn) {
      verBtn.classList.toggle('has-update', u.status === 'available');
      if (u.status === 'checking') {
        verBtn.textContent = '检查中…';
      } else if (u.status === 'available' && u.latest_version) {
        verBtn.textContent = '新版本 v' + u.latest_version;
      } else if (fromManualCheck && u.status === 'up_to_date') {
        verBtn.textContent = '已是最新 ' + curVer;
        clearTimeout(state.verFeedbackTimer);
        state.verFeedbackTimer = setTimeout(() => {
          if (state.update && state.update.status === 'up_to_date') verBtn.textContent = curVer;
        }, 2600);
      } else {
        verBtn.textContent = curVer;
      }
    }

    if (!banner) return;
    banner.hidden = !showBanner;
    if (!showBanner) return;

    banner.classList.toggle('error', u.status === 'error');
    const latest = u.latest_version ? 'v' + u.latest_version : '';
    if (u.status === 'error') {
      title.textContent = '更新失败';
      notes.textContent = u.message || '请稍后重试或前往发布页下载';
      applyBtn.disabled = false;
      applyBtn.textContent = u.download_url && u.can_self_update ? '重试更新' : '重试检查';
      notesBtn.hidden = !u.release_url;
      ignoreBtn.hidden = false;
      return;
    }

    title.textContent = '发现新版本 ' + latest;
    notes.textContent = u.release_notes || '包含性能优化与问题修复，更新不丢失本地数据';
    notesBtn.hidden = !u.release_url;

    if (u.status === 'downloading') {
      applyBtn.disabled = true;
      applyBtn.textContent = '正在下载并校验…';
      ignoreBtn.hidden = true;
    } else if (u.status === 'applying') {
      applyBtn.disabled = true;
      applyBtn.textContent = '正在替换程序…';
      ignoreBtn.hidden = true;
    } else if (u.status === 'restarting') {
      applyBtn.disabled = true;
      applyBtn.textContent = '正在重启新版…';
      ignoreBtn.hidden = true;
    } else {
      applyBtn.disabled = false;
      applyBtn.textContent = u.can_self_update ? '立即更新' : '前往下载页';
      ignoreBtn.hidden = false;
    }
  }

  async function loadUpdateStatus(fromManual) {
    const u = await apiGet('/api/update/status').catch(() => null);
    if (u) renderUpdateStatus(u, fromManual);
  }

  window.__syncUpdateStatus = () => {
    loadUpdateStatus(false);
  };

  async function loadTaskbar() {
    const [cfg, tray, status] = await Promise.all([
      apiGet('/api/taskbar/config'),
      apiGet('/api/tray'),
      apiGet('/api/status')
    ]);
    state.taskbarConfig = cfg;
    state.tray = tray;
    state.status = status;
    renderTaskbarPanel();
  }

  async function loadCurrentView() {
    try {
      if (state.view === 'overview') await loadOverview();
      else if (state.view === 'sessions') await loadSessions();
      else if (state.view === 'projects') await loadProjects();
      else if (state.view === 'limits') await loadLimits();
      else if (state.view === 'taskbar') await loadTaskbar();
      else if (state.view === 'peripherals') await loadPeripherals(true);
    } catch (e) {
      el('statusStrip').textContent = '读取本地服务失败：' + e.message;
    }
  }

  function switchView(name) {
    state.view = name;
    el('stageTitle').textContent = VIEW_TITLE[name] || '概览';
    el('periodTabs').hidden = name === 'limits' || name === 'taskbar' || name === 'peripherals';
    updateStatusStrip();
    clearInterval(state.peripheralTimer);
    if (name === 'peripherals') state.peripheralTimer = setInterval(() => loadPeripherals(false).catch(() => {}), 5000);
    document.querySelectorAll('.nav-btn').forEach(b => b.classList.toggle('active', b.getAttribute('data-view') === name));
    document.querySelectorAll('.view').forEach(v => v.classList.toggle('active', v.id === 'view-' + name));
    loadCurrentView();
  }

  async function triggerLimitsRefresh() {
    const btn = el('refreshLimitsBtn');
    btn.disabled = true;
    btn.textContent = '刷新中…';
    try {
      await apiPost('/api/limits/refresh');
      for (let i = 0; i < 40; i++) {
        await new Promise(r => setTimeout(r, 500));
        const lim = await apiGet('/api/limits');
        state.limits = lim.items || [];
        renderQuotaStrip(state.limits);
        renderLimitsDetail(state.limits);
        if (!lim.refreshing) break;
      }
    } finally {
      btn.disabled = false;
      btn.textContent = '立即刷新额度';
    }
  }

  document.querySelectorAll('.nav-btn').forEach(btn => {
    btn.addEventListener('click', () => switchView(btn.getAttribute('data-view')));
  });

  document.querySelectorAll('#periodTabs .seg-btn').forEach(btn => {
    btn.addEventListener('click', () => {
      state.period = btn.getAttribute('data-period');
      state.page = 1;
      document.querySelectorAll('#periodTabs .seg-btn').forEach(b => b.classList.toggle('active', b === btn));
      loadCurrentView();
    });
  });

  document.querySelectorAll('#trendMetricTabs .seg-btn').forEach(btn => {
    btn.addEventListener('click', () => {
      state.trendMetric = btn.getAttribute('data-metric');
      document.querySelectorAll('#trendMetricTabs .seg-btn').forEach(b => b.classList.toggle('active', b === btn));
      if (state.overview) renderDailyChart(state.overview.daily30 || []);
    });
  });

  document.querySelectorAll('#breakdownTabs .seg-btn').forEach(btn => {
    btn.addEventListener('click', () => {
      state.breakdownMode = btn.getAttribute('data-mode');
      document.querySelectorAll('#breakdownTabs .seg-btn').forEach(b => b.classList.toggle('active', b === btn));
      if (state.overview) renderBreakdown(state.overview);
    });
  });

  document.querySelectorAll('#clientChips .chip').forEach(btn => {
    const c = btn.getAttribute('data-client');
    if (c && c !== 'all') {
      const label = btn.textContent.trim();
      btn.innerHTML = `${toolBadge(c, true)}<span>${esc(label)}</span>`;
    }
    btn.addEventListener('click', () => {
      state.clientFilter = c;
      state.page = 1;
      document.querySelectorAll('#clientChips .chip').forEach(b => b.classList.toggle('active', b === btn));
      loadSessions();
    });
  });

  let searchTimer = null;
  el('sessionSearch').addEventListener('input', evt => {
    clearTimeout(searchTimer);
    const val = evt.target.value;
    searchTimer = setTimeout(() => {
      state.search = val;
      state.page = 1;
      loadSessions();
    }, 200);
  });

  el('sessionSort').addEventListener('change', evt => {
    state.sort = evt.target.value;
    state.page = 1;
    loadSessions();
  });

  el('subagentToggle').addEventListener('click', () => {
    state.includeSubagents = !state.includeSubagents;
    state.page = 1;
    state.expandedKey = null;
    const btn = el('subagentToggle');
    btn.classList.toggle('active', state.includeSubagents);
    btn.textContent = state.includeSubagents ? '含子会话' : '仅主会话';
    loadSessions();
  });

  el('gotoLimitsBtn').addEventListener('click', () => switchView('limits'));
  el('refreshLimitsBtn').addEventListener('click', triggerLimitsRefresh);

  el('tbEnabledBtn').addEventListener('click', () => {
    if (!state.taskbarConfig) return;
    saveTaskbarConfig({ enabled: !state.taskbarConfig.enabled });
  });
  el('tbDockBtn').addEventListener('click', async () => {
    await apiPost('/api/dock/toggle');
    await loadTaskbar();
  });
  document.querySelectorAll('.tb-check').forEach(btn => {
    btn.addEventListener('click', () => {
      if (!state.taskbarConfig) return;
      const k = btn.getAttribute('data-key');
      saveTaskbarConfig({ [k]: !state.taskbarConfig[k] });
    });
  });
  document.querySelectorAll('#tbQuotaWindowTabs .seg-btn').forEach(btn => {
    btn.addEventListener('click', () => saveTaskbarConfig({ quota_window: btn.getAttribute('data-qwin') }));
  });
  document.querySelectorAll('#tbStyleTabs .seg-btn').forEach(btn => {
    btn.addEventListener('click', () => saveTaskbarConfig({ style: btn.getAttribute('data-style') }));
  });
  document.querySelectorAll('#tbAnchorTabs .seg-btn').forEach(btn => {
    btn.addEventListener('click', () => {
      const anchor = btn.getAttribute('data-anchor');
      saveTaskbarConfig(anchor === 'custom' ? { anchor } : { anchor, offset_x: 0, custom_x: null });
    });
  });
  let offsetTimer = null;
  el('tbOffsetRange').addEventListener('input', evt => {
    const val = Number(evt.target.value || 0);
    el('tbOffsetVal').textContent = val + ' px';
    clearTimeout(offsetTimer);
    offsetTimer = setTimeout(() => saveTaskbarConfig({ offset_x: val }), 60);
  });
  el('tbResetBatteryBtn').addEventListener('click', () => saveTaskbarConfig({ battery_x: null }));
  el('tbResetPosBtn').addEventListener('click', () => saveTaskbarConfig({ anchor: 'right', offset_x: 0, custom_x: null }));
  document.querySelectorAll('#tbThemeChips .tb-theme-btn').forEach(btn => {
    btn.addEventListener('click', () => saveTaskbarConfig({ theme: btn.getAttribute('data-theme') }));
  });
  el('tbTextColor').addEventListener('input', evt => saveTaskbarConfig({ theme: 'custom', text_color: evt.target.value }));
  el('tbAccentColor').addEventListener('input', evt => saveTaskbarConfig({ theme: 'custom', accent_color: evt.target.value }));
  document.querySelectorAll('#tbFontTabs .seg-btn').forEach(btn => {
    btn.addEventListener('click', () => saveTaskbarConfig({ font_scale: btn.getAttribute('data-font') }));
  });

  if (el('versionCheckBtn')) {
    el('versionCheckBtn').addEventListener('click', async () => {
      const res = await apiPost('/api/update/check').catch(() => null);
      if (res && res.update) renderUpdateStatus(res.update, true);
      for (let i = 0; i < 20; i++) {
        await new Promise(r => setTimeout(r, 400));
        const u = await apiGet('/api/update/status').catch(() => null);
        if (!u) break;
        renderUpdateStatus(u, true);
        if (u.status !== 'checking') break;
      }
    });
  }
  if (el('updateApplyBtn')) {
    el('updateApplyBtn').addEventListener('click', async () => {
      const u = state.update;
      if (!u) return;
      if (u.status === 'error' && (!u.download_url || !u.can_self_update)) {
        const res = await apiPost('/api/update/check').catch(() => null);
        if (res && res.update) renderUpdateStatus(res.update, true);
        return;
      }
      if (!u.can_self_update) {
        await apiPost('/api/update/open').catch(() => {});
        return;
      }
      const res = await apiPost('/api/update/apply').catch(() => null);
      if (res && res.update) renderUpdateStatus(res.update, false);
    });
  }
  if (el('updateNotesBtn')) {
    el('updateNotesBtn').addEventListener('click', () => {
      apiPost('/api/update/open').catch(() => {});
    });
  }
  if (el('updateIgnoreBtn')) {
    el('updateIgnoreBtn').addEventListener('click', async () => {
      const u = await apiPost('/api/update/ignore').catch(() => null);
      if (u) renderUpdateStatus(u, false);
      else if (el('updateBanner')) el('updateBanner').hidden = true;
    });
  }

  const postWinIpc = msg => {
    if (window.ipc && typeof window.ipc.postMessage === 'function') {
      window.ipc.postMessage(msg);
    }
  };
  const topResize = el('winTopResize');
  if (topResize) {
    topResize.addEventListener('mousedown', evt => {
      if (evt.button === 0) {
        evt.preventDefault();
        postWinIpc('win_resize_n');
      }
    });
  }
  document.querySelectorAll('[data-win-drag]').forEach(zone => {
    zone.addEventListener('mousedown', evt => {
      if (evt.button !== 0) return;
      if (evt.target.closest('button, input, select, a, .seg-group, .chip-group, .win-controls')) return;
      evt.preventDefault();
      if (evt.detail === 2) {
        postWinIpc('win_max');
      } else {
        postWinIpc('win_drag');
      }
    });
  });
  if (el('winMinBtn')) el('winMinBtn').addEventListener('click', () => postWinIpc('win_min'));
  if (el('winMaxBtn')) el('winMaxBtn').addEventListener('click', () => postWinIpc('win_max'));
  if (el('winCloseBtn')) el('winCloseBtn').addEventListener('click', () => postWinIpc('win_close'));

  loadUpdateStatus(false);
  loadOverview().then(() => {
    if (state.status && state.status.scanning) {
      const poll = setInterval(async () => {
        const st = await apiGet('/api/status').catch(() => null);
        if (!st) return;
        state.status = st;
        if (!st.scanning) {
          clearInterval(poll);
          loadCurrentView();
        } else {
          updateStatusStrip();
        }
      }, 1500);
    }
  });
})();

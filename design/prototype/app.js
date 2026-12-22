/*
 * PSMate 设计稿的交互。
 * 全是前端模拟：状态只在内存里，刷新就回到初始示例。不会读写磁盘，也不会碰任何真实进程。
 */
(function () {
  'use strict';

  const $ = (s, r = document) => r.querySelector(s);
  const $$ = (s, r = document) => Array.from(r.querySelectorAll(s));
  const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));

  const L = window.SEED.LAUNCHERS;
  const RT = window.SEED.RUNTIMES;
  const CATS = window.SEED.CATS;
  const screenEl = $('#screen');

  /* ---------- 图标（16 格线稿） ---------- */
  const P = 'fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"';
  const ICONS = {
    app: '<g fill="currentColor"><rect x="2.4" y="7.2" width="2.7" height="6.4" rx="1"/><rect x="6.65" y="3.2" width="2.7" height="10.4" rx="1"/><rect x="10.9" y="5.4" width="2.7" height="8.2" rx="1"/></g>',
    search: `<g ${P}><circle cx="7" cy="7" r="4.2"/><path d="M10.2 10.2 13.6 13.6"/></g>`,
    chevLeft: `<g ${P}><path d="M9.8 4 5.8 8l4 4"/></g>`,
    more: '<g fill="currentColor"><circle cx="3.3" cy="8" r="1.35"/><circle cx="8" cy="8" r="1.35"/><circle cx="12.7" cy="8" r="1.35"/></g>',
    logs: `<g ${P}><path d="M3 4.2h10M3 8h10M3 11.8h6"/></g>`,
    restart: `<g ${P}><path d="M13 8a5 5 0 1 1-1.5-3.6"/><path d="M11.8 1.7v2.9H8.9"/></g>`,
    stop: '<rect x="4" y="4" width="8" height="8" rx="1.6" fill="currentColor"/>',
    play: '<path d="M5.6 3.6v8.8L12.6 8z" fill="currentColor"/>',
    close: `<g ${P}><path d="M4.2 4.2l7.6 7.6M11.8 4.2l-7.6 7.6"/></g>`,
    expand: `<g ${P}><path d="M9.6 3.2h3.2v3.2M12.8 3.2 9.2 6.8M6.4 12.8H3.2V9.6M3.2 12.8l3.6-3.6"/></g>`,
    warn: `<g ${P}><path d="M8 2.4 14.1 13.2H1.9z"/><path d="M8 6.6v3M8 11.4v.2"/></g>`,
    updown: `<g ${P}><path d="M5 6.3 8 3.3l3 3M5 9.7l3 3 3-3"/></g>`,
    copy: `<g ${P}><rect x="5.6" y="5.6" width="7.4" height="7.4" rx="1.6"/><path d="M10.4 5.6V4a1.6 1.6 0 0 0-1.6-1.6H4A1.6 1.6 0 0 0 2.4 4v4.8A1.6 1.6 0 0 0 4 10.4h1.6"/></g>`,
    external: `<g ${P}><path d="M6.6 3.4H4.2A1.8 1.8 0 0 0 2.4 5.2v6.6a1.8 1.8 0 0 0 1.8 1.8h6.6a1.8 1.8 0 0 0 1.8-1.8V9.4"/><path d="M9.6 2.4h4v4M13.4 2.6 7.8 8.2"/></g>`,
    terminal: `<g ${P}><rect x="1.8" y="2.8" width="12.4" height="10.4" rx="1.8"/><path d="M4.6 6.2 7 8.5l-2.4 2.3M8.6 11h2.8"/></g>`,
    folder: `<g ${P}><path d="M2 5.2a1.4 1.4 0 0 1 1.4-1.4h2.6l1.4 1.6h5.2A1.4 1.4 0 0 1 14 6.8v5.4a1.4 1.4 0 0 1-1.4 1.4H3.4A1.4 1.4 0 0 1 2 12.2z"/></g>`,
    tag: `<g ${P}><path d="M2.4 7.6V3.6a1.2 1.2 0 0 1 1.2-1.2h4L14 8.6l-5.2 5.2z"/><circle cx="5.6" cy="5.6" r=".9" fill="currentColor"/></g>`,
    ignore: `<g ${P}><path d="M2.5 8s2.2-3.8 5.5-3.8S13.5 8 13.5 8s-2.2 3.8-5.5 3.8S2.5 8 2.5 8z"/><circle cx="8" cy="8" r="1.7"/><path d="M3.2 12.8 12.8 3.2"/></g>`,
    pencil: `<g ${P}><path d="M9.8 3.2l3 3L6.2 12.8H3.2v-3z"/><path d="M8.6 4.4l3 3"/></g>`,
    check: `<g ${P}><path d="M3.4 8.4l3 3 6.2-6.8"/></g>`,
    bell: `<g ${P}><path d="M8 2.2a3.6 3.6 0 0 0-3.6 3.6v2.6L3.2 11h9.6l-1.2-2.6V5.8A3.6 3.6 0 0 0 8 2.2z"/><path d="M6.6 13a1.5 1.5 0 0 0 2.8 0"/></g>`,
    trash: `<g ${P}><path d="M3 4.6h10M6.4 4.6V3.2h3.2v1.4M4.4 4.6l.6 8.2h6l.6-8.2"/></g>`,
    wifi: `<g ${P}><path d="M2.2 6.3a8.8 8.8 0 0 1 11.6 0M4.6 9a5.4 5.4 0 0 1 6.8 0"/></g><circle cx="8" cy="11.9" r="1.15" fill="currentColor"/>`,
    battery: `<g ${P}><rect x="1.4" y="5" width="11.4" height="6" rx="1.7"/><path d="M13.9 7.3v1.4"/></g><rect x="3" y="6.6" width="7.4" height="2.8" rx=".7" fill="currentColor"/>`,
    cc: `<g ${P}><rect x="1.8" y="2.6" width="12.4" height="4.6" rx="2.3"/><rect x="1.8" y="8.8" width="12.4" height="4.6" rx="2.3"/></g><circle cx="4.5" cy="4.9" r="1.35" fill="currentColor"/><circle cx="11.5" cy="11.1" r="1.35" fill="currentColor"/>`,
  };
  const ic = (n) => `<svg class="ic" viewBox="0 0 16 16" aria-hidden="true">${ICONS[n]}</svg>`;

  /* ---------- 状态 ---------- */
  let S;
  let canvas, toastTimer, notifTimer, prevCount = null, renaming = null;

  function freshState() {
    const seed = window.SEED.build();
    return {
      groups: seed.groups, services: seed.services, logs: seed.logs,
      filter: 'recent', q: '', catFilter: null, groupFilter: null,
      sel: new Set(['park-admin']), key: 'park-admin',
      drawer: true, follow: true, unseen: 0, level: 'all', logq: '',
      popover: true, sheet: null, notif: null, ignored: [], ruleApp: 'zcode',
      settings: { login: true, notify: true, menu: 'both' },
      order: [], animateDrawer: false, discovered: false, newGroupName: '',
    };
  }

  /* ---------- 小工具 ---------- */
  const svc = (id) => S.services.find((s) => s.id === id);
  const grp = (id) => S.groups.find((g) => g.id === id);
  const running = (s) => s.status === 'running' || s.status === 'starting';
  const catOf = (s) => s.catManual || s.cat;
  const selected = () => S.services.filter((s) => S.sel.has(s.id));
  const fmtMB = (mb) => (mb >= 1000 ? (mb / 1000).toFixed(1) + ' GB' : Math.round(mb) + ' MB');
  const two = (n) => String(n).padStart(2, '0');
  const sameDay = (a, b) => a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();

  // 名字开头就是项目名的（比如 hotline-admin 属于 hotline-aicc），不再重复显示项目名。
  // 例外：别的项目里还有同名服务（比如两个项目都有个 web），那就都把项目名亮出来，免得分不清。
  function projectLabel(s) {
    if (!s.project) return '';
    const head = s.project.split(/[-_.]/).find((p) => p.length >= 3) || s.project;
    const clash = S.services.some((o) => o !== s && o.name === s.name && o.project !== s.project);
    return !clash && s.name.toLowerCase().startsWith(head.toLowerCase()) ? '' : s.project;
  }

  function rel(t) {
    const d = Date.now() - t;
    if (d < 15000) return '刚刚';
    if (d < 60000) return Math.floor(d / 1000) + ' 秒前';
    if (d < 3600000) return Math.floor(d / 60000) + ' 分钟前';
    if (d < 12 * 3600000) return Math.floor(d / 3600000) + ' 小时前';
    const dt = new Date(t);
    const hm = two(dt.getHours()) + ':' + two(dt.getMinutes());
    if (sameDay(dt, new Date())) return '今天 ' + hm;
    if (sameDay(dt, new Date(Date.now() - 86400000))) return '昨天 ' + hm;
    return dt.getMonth() + 1 + '月' + dt.getDate() + '日';
  }
  const clock = (t) => { const d = new Date(t); return two(d.getHours()) + ':' + two(d.getMinutes()) + ':' + two(d.getSeconds()) + '.' + String(d.getMilliseconds()).padStart(3, '0'); };

  function pushLog(id, lv, msg) {
    const arr = (S.logs[id] = S.logs[id] || []);
    arr.push({ t: Date.now(), lv, msg });
    if (arr.length > 300) arr.splice(0, arr.length - 300);
  }

  function toast(msg) {
    const win = $('#win');
    $('.toast', win)?.remove();
    const el = document.createElement('div');
    el.className = 'toast';
    el.textContent = msg;
    win.appendChild(el);
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => el.remove(), 2400);
  }

  function copy(text, msg) {
    const done = () => toast(msg);
    if (navigator.clipboard && window.isSecureContext) {
      navigator.clipboard.writeText(text).then(done, () => fallbackCopy(text, done));
    } else fallbackCopy(text, done);
  }
  function fallbackCopy(text, done) {
    const ta = document.createElement('textarea');
    ta.value = text; ta.style.position = 'fixed'; ta.style.opacity = '0';
    document.body.appendChild(ta); ta.select();
    try { document.execCommand('copy'); } catch (e) { /* 原型里复制失败就算了 */ }
    ta.remove(); done();
  }

  /* ---------- 渲染：菜单栏 ---------- */
  function renderMenubar() {
    const run = S.services.filter(running);
    const mem = run.reduce((n, s) => n + s.mem, 0);
    const warn = run.some((s) => (s.warnings || []).length);
    const bump = prevCount !== null && prevCount !== run.length;
    prevCount = run.length;
    const wd = ['周日', '周一', '周二', '周三', '周四', '周五', '周六'];
    const d = new Date();
    $('#menubar').innerHTML = `
      <span class="mb-item mb-app">PSMate</span>
      <span class="mb-item">文件</span><span class="mb-item">编辑</span><span class="mb-item">显示</span><span class="mb-item">窗口</span><span class="mb-item">帮助</span>
      <span class="mb-right">
        <button class="mb-status ${S.popover ? 'is-open' : ''} ${warn ? 'is-warn' : ''} ${bump ? 'bump' : ''}" data-action="toggle-popover" title="PSMate：在跑 ${run.length} 个，共 ${fmtMB(mem)}">
          ${ic('app')}<span>${run.length}</span><span>${fmtMB(mem)}</span><i class="mb-warn"></i>
        </button>
        <span class="mb-glyph">${ic('wifi')}</span><span class="mb-glyph">${ic('battery')}</span><span class="mb-glyph">${ic('cc')}</span>
        <span class="mb-clock">${d.getMonth() + 1}月${d.getDate()}日 ${wd[d.getDay()]} ${two(d.getHours())}:${two(d.getMinutes())}</span>
      </span>`;
  }

  /* ---------- 渲染：菜单栏弹窗 ---------- */
  function rowPopover(s) {
    const proj = projectLabel(s);
    return `<div class="p-row" data-id="${s.id}" data-action="p-select">
      <i class="p-dot ${s.status === 'starting' ? 'start' : ''}" title="${s.status === 'starting' ? '启动中' : '运行中'}"></i>
      <span class="p-name"><span class="p-text">${esc(s.name)}</span>${proj ? `<span class="p-proj">${esc(proj)}</span>` : ''}${s.orphan ? '<span class="chip chip-warn">孤儿</span>' : ''}</span>
      <span class="p-port">${s.port ?? ''}${s.status === 'starting' ? '…' : ''}</span>
      <span class="p-mem">${fmtMB(s.mem)}</span>
      <button class="icon-btn p-stop" data-action="stop" data-id="${s.id}" title="停止">${ic('stop')}</button>
    </div>`;
  }
  function renderPopover() {
    const el = $('#popover');
    if (!S.popover) { el.hidden = true; return; }
    el.hidden = false;
    const run = S.services.filter(running).sort((a, b) => b.startedAt - a.startedAt);
    const mem = run.reduce((n, s) => n + s.mem, 0);
    const orphans = run.filter((s) => s.orphan);
    const oMem = orphans.reduce((n, s) => n + s.mem, 0);
    el.innerHTML = `<i class="pop-arrow"></i>
      <header class="p-head">
        <b>${run.length} 个在跑</b><span>共 ${fmtMB(mem)}</span>
        <span class="spacer"></span>
        <button class="icon-btn" data-action="open-window" title="展开主窗口">${ic('expand')}</button>
      </header>
      <div class="p-list">${run.length ? run.map(rowPopover).join('') : '<div class="list-empty">没有在跑的服务</div>'}</div>
      <footer class="p-foot">
        ${orphans.length
          ? `<b>${orphans.length} 个孤儿</b><span>可回收 ${fmtMB(oMem)}</span><button class="btn-mini" data-action="cleanup" title="启动它的会话已经结束，没人管了">${ic('trash')}回收</button>`
          : '<span>没有残留进程</span>'}
        <span class="spacer"></span>
        <button class="link" data-action="sheet-ai">AI 接入</button>
        <button class="link" data-action="sheet-settings">设置</button>
      </footer>`;
  }

  /* ---------- 渲染：主窗口 ---------- */
  function visibleServices() {
    const q = S.q.trim().toLowerCase();
    return S.services.filter((s) => {
      if (S.ignored.includes(s.id)) return false;
      if (S.filter === 'running' && !running(s)) return false;
      // “已停止”里留着启动中的：点了启动那一行不会立刻消失，等真跑起来再挪走
      if (S.filter === 'stopped' && s.status === 'running') return false;
      if (S.catFilter && catOf(s) !== S.catFilter) return false;
      if (S.groupFilter !== null && (s.group || '') !== S.groupFilter) return false;
      if (!q) return true;
      const g = s.group ? grp(s.group) : null;
      const hay = [s.name, s.project, s.port, s.runtimeLabel, s.via, L[s.launcher].name, g && g.name, s.cmd, CATS[catOf(s)]].join(' ').toLowerCase();
      return hay.includes(q);
    }).sort((a, b) => b.startedAt - a.startedAt); // 按启动时间从新到旧平铺，停了的自然沉底
  }

  function portHtml(s) {
    if (!s.port) return '';
    if (s.status === 'running') return `<button class="port" data-action="copy-port" data-id="${s.id}" title="复制端口 ${s.port}">${s.port}</button>`;
    return `<span class="port is-wait" title="${s.status === 'starting' ? '等端口就绪' : '常用端口'} ${s.port}">${s.port}</span>`;
  }

  function row(s) {
    const l = L[s.launcher];
    const isRun = running(s);
    const keyRow = S.key === s.id && S.sel.has(s.id);
    const inSel = S.sel.has(s.id);
    const dot = s.status === 'starting' ? 'start' : s.status === 'failed' ? 'err' : s.status === 'running' ? '' : 'off';
    const dotTip = { running: '运行中', starting: '启动中', failed: '异常退出', stopped: '已停止' }[s.status];
    const proj = projectLabel(s);
    const g = s.group ? grp(s.group) : null;
    const when = s.status === 'starting'
      ? `<span data-rel="${s.startedAt}" data-kind="starting">启动中，已 ${Math.round((Date.now() - s.startedAt) / 1000)} 秒</span>`
      : isRun
        ? `<span>启动于 <span data-rel="${s.startedAt}">${rel(s.startedAt)}</span></span>`
        : `<span data-rel="${s.stoppedAt}">${rel(s.stoppedAt)}</span> ${s.status === 'failed' ? '异常退出' : '停止'}`;
    const logTitle = { svc: '查看日志（由 psmate 托管）', file: '查看日志', docker: '查看日志（docker logs）', none: '拿不到日志：输出在原来的窗口里' }[s.logSource];
    return `<div class="row ${isRun ? 'is-running' : 'is-stopped'} ${keyRow ? 'is-key' : ''} ${inSel && !keyRow ? 'is-selected' : ''} ${s.mem > 1500 ? 'is-heavy' : ''}" data-id="${s.id}" data-action="select">
      <span class="tile tile-${s.runtime}"><b>${RT[s.runtime].mono}</b><i class="dot ${dot}" title="${esc(dotTip)}"></i></span>
      <div class="r-main">
        <div class="l1">
          <span class="name" data-action="rename" title="${keyRow && S.sel.size === 1 ? '点一下重命名' : '选中后再点名字可以重命名'}">${esc(s.name)}</span>
          ${proj ? `<span class="proj" title="项目目录 ${esc(s.project)}">${esc(proj)}</span>` : ''}
          ${portHtml(s)}
          ${s.isNew ? '<span class="tag-new">新发现</span>' : ''}
          ${g ? `<button class="gtag" data-action="gtag" data-value="${s.group}" title="只看「${esc(g.name)}」这个分组">${esc(g.name)}</button>` : ''}
          ${(s.warnings || []).map((w) => `<span class="chip chip-${w.kind}" title="${esc(w.tip)}">${w.kind === 'warn' ? ic('warn') : ''}${esc(w.text)}</span>`).join('')}
        </div>
        <div class="l2">
          <span>${esc(s.runtimeLabel)}</span>
          <span class="src"><i style="--c:${l.color}"></i>${esc(s.via || l.name)}</span>
          <span>${when}</span>
        </div>
      </div>
      <div class="r-metric"><b>${isRun ? fmtMB(s.mem) : '—'}</b><i class="bar"><u style="width:${isRun ? Math.max(5, Math.round((s.mem / 2200) * 100)) : 0}%"></u></i></div>
      <div class="r-acts">
        <button class="icon-btn" data-action="logs" data-id="${s.id}" title="${logTitle}" ${s.logSource === 'none' ? 'disabled' : ''}>${ic('logs')}</button>
        ${isRun
          ? `<button class="icon-btn" data-action="restart" data-id="${s.id}" title="${s.restartable ? '重启' : '找不到启动命令，没法重启'}" ${s.restartable ? '' : 'disabled'}>${ic('restart')}</button>
             <button class="icon-btn" data-action="stop" data-id="${s.id}" title="停止">${ic('stop')}</button>`
          : `<button class="icon-btn" data-action="start" data-id="${s.id}" title="${s.restartable ? '启动' : '找不到启动命令，没法启动'}" ${s.restartable ? '' : 'disabled'}>${ic('play')}</button>`}
      </div>
    </div>`;
  }

  function renderList() {
    const vis = visibleServices();
    S.order = vis.map((s) => s.id);
    if (!vis.length) {
      const msg = S.services.length - S.ignored.length
        ? '<b>没有匹配的服务</b>换个筛选条件，或者清空搜索'
        : '<b>还没有发现任何服务</b>用 AI 或终端启动一个 Java、Node、Python 服务，它会自己出现在这里';
      return `<div class="list-empty">${msg}</div>`;
    }
    return vis.map(row).join('');
  }

  function filteredLogs(s) {
    let lines = S.logs[s.id] || [];
    if (S.level !== 'all') lines = lines.filter((l) => l.lv === S.level);
    const q = S.logq.trim().toLowerCase();
    if (q) lines = lines.filter((l) => l.msg.toLowerCase().includes(q));
    return lines.slice(-200);
  }
  const logline = (l) => `<div class="logline ${l.lv === 'ERROR' ? 'is-ERROR' : ''}"><time>${clock(l.t)}</time><b class="lv lv-${l.lv}">${l.lv}</b><span>${esc(l.msg)}</span></div>`;
  function renderLogBody() {
    const s = svc(S.key);
    const body = $('#logbody');
    if (!s || !body) return;
    let html, foot;
    if (s.logSource === 'none') {
      const why = s.launcher === 'idea' ? '它是 IDEA 直接启动的，输出留在 IDEA 的控制台里。' : '它是终端里直接启动的，输出留在原来那个终端窗口里。';
      html = `<div class="d-empty"><b>拿不到这个服务的日志</b><span>${why}</span><span>下次让 AI 用 <code>psmate run</code> 包一下，日志就会出现在这里。</span><button class="btn" data-action="sheet-ai">怎么接入</button></div>`;
      foot = '<span>只能看状态和停止</span>';
    } else if (!running(s)) {
      const lines = filteredLogs(s);
      html = lines.length
        ? `<div class="d-empty d-note">这个服务没在跑，下面是它上次的最后几行。</div>` + lines.map(logline).join('')
        : '<div class="d-empty"><b>没在跑，没有日志</b><span>启动之后日志会出现在这里。</span></div>';
      foot = `<span>${s.status === 'failed' ? '异常退出' : '已停止'}${lines.length ? '，显示上次的日志' : ''}</span>`;
    } else {
      const lines = filteredLogs(s);
      html = lines.length ? lines.map(logline).join('') : '<div class="d-empty"><span>等日志出来…</span></div>';
      foot = `<span>${lines.length} 行</span><span class="spacer"></span>${S.follow ? '跟随中，有新日志会自动滚到底' : S.unseen ? `已暂停，有 ${S.unseen} 条新日志` : '已暂停'}`;
    }
    body.innerHTML = html;
    const f = $('.d-foot');
    if (f) f.innerHTML = foot;
    if (running(s) && S.follow) body.scrollTop = body.scrollHeight;
  }

  function renderDrawer() {
    const s = svc(S.key);
    if (!s || !S.drawer) return '<section class="drawer"></section>';
    const dot = s.status === 'starting' ? 'start' : s.status === 'failed' ? 'err' : s.status === 'running' ? '' : 'off';
    const src = { svc: '日志由 psmate 托管', file: '来自 ' + s.logFile, docker: '来自 docker logs', none: '' }[s.logSource];
    return `<section class="drawer is-open">
      <header class="d-head">
        <span class="d-title"><i class="dot ${dot}"></i>${esc(s.name)}${projectLabel(s) ? `<span class="d-proj">${esc(projectLabel(s))}</span>` : ''}</span>
        <span class="d-src">${src}</span>
        <span class="spacer"></span>
        ${s.logSource === 'none' ? '' : `
        <div class="seg">${[['all', '全部'], ['WARN', '警告'], ['ERROR', '错误']].map(([k, t]) => `<button class="seg-btn ${S.level === k ? 'is-on' : ''}" data-action="level" data-value="${k}">${t}</button>`).join('')}</div>
        <label class="search search-mini">${ic('search')}<input id="logq" placeholder="筛选日志" value="${esc(S.logq)}" aria-label="筛选日志"></label>
        <button class="btn-mini ${S.follow ? 'is-on' : ''}" data-action="follow" title="暂停或继续跟随最新日志">${S.follow ? '跟随中' : '已暂停'}</button>
        <button class="btn-mini" data-action="copy-logs" ${!(S.logs[s.id] || []).length ? 'disabled' : ''}>复制</button>`}
        <button class="icon-btn" data-action="close-drawer" title="收起日志">${ic('close')}</button>
      </header>
      <div class="d-body" id="logbody"></div>
      <footer class="d-foot"></footer>
    </section>`;
  }

  function renderSheet() {
    if (!S.sheet) return '';
    if (S.sheet === 'ai') {
      const RULE = '## 本地服务\n- 启动后端、前端、模型服务这类长驻进程时，用 psmate 包一层再执行，例如：psmate run -- npm run dev\n- 启动前先执行 psmate ls 看是不是已经在跑，不要重复启动、避免端口冲突\n- 停止用 psmate stop <名称>，看日志用 psmate logs <名称> --tail 50';
      const CMD = 'psmate run -- npm run dev\npsmate run -- java -jar app.jar --spring.profiles.active=local\npsmate ls --json\npsmate logs billing-api --tail 50';
      const apps = [['zcode', 'ZCode', '~/.zcode/AGENTS.md'], ['codex', 'Codex', '~/.codex/AGENTS.md'], ['claude', 'Claude Code', '~/.claude/CLAUDE.md']];
      const path = apps.find((a) => a[0] === S.ruleApp)[2];
      return `<div class="sheet-layer" data-action="sheet-bg"><div class="sheet" role="dialog" aria-label="AI 接入">
        <h2>让 AI 通过 PSMate 启动服务</h2>
        <p class="sub">可选。不接入也能自动发现、启停、看状态。接入后 AI 起的服务日志完整、能重启，还会标出是哪个 AI 起的。</p>
        <ol class="steps">
          <li><b>装命令行工具</b>
            <div class="codebox">brew install psmate<button class="icon-btn" data-action="copy-text" data-text="brew install psmate" title="复制">${ic('copy')}</button></div>
          </li>
          <li><b>把这段规则加到 AI 的全局规则里，只加一次</b>
            <div class="seg">${apps.map(([k, n]) => `<button class="seg-btn ${S.ruleApp === k ? 'is-on' : ''}" data-action="rule-app" data-value="${k}">${n}</button>`).join('')}</div>
            <div class="codebox">写到 ${esc(path)}\n\n${esc(RULE)}<button class="icon-btn" data-action="copy-text" data-text="${esc(RULE)}" title="复制规则">${ic('copy')}</button></div>
          </li>
          <li><b>以后照常让 AI 启动服务</b>，它会把原来的命令换成 <code>psmate run -- 原命令</code>，你不用每次提醒。</li>
        </ol>
        <h3>AI 会用到的命令</h3>
        <div class="codebox">${esc(CMD)}<button class="icon-btn" data-action="copy-text" data-text="${esc(CMD)}" title="复制">${ic('copy')}</button></div>
        <div class="sheet-foot"><button class="btn is-primary" data-action="close-sheet">好</button></div>
      </div></div>`;
    }
    if (S.sheet === 'new-group') {
      const n = selected().length;
      return `<div class="sheet-layer" data-action="sheet-bg"><div class="sheet sheet-narrow" role="dialog" aria-label="新建分组">
        <h2>新建分组</h2>
        <p class="sub">把选中的 ${n} 个服务放进一个新分组。分组只是一个筛选标签，不影响服务本身。</p>
        <input id="newg" class="text-input" placeholder="分组名字，比如：语音模型" value="${esc(S.newGroupName)}" aria-label="分组名字" autocomplete="off">
        <div class="sheet-foot"><button class="btn" data-action="close-sheet">取消</button><button class="btn is-primary" data-action="create-group">创建</button></div>
      </div></div>`;
    }
    if (S.sheet === 'groups') {
      const count = (id) => S.services.filter((s) => s.group === id).length;
      return `<div class="sheet-layer" data-action="sheet-bg"><div class="sheet sheet-narrow" role="dialog" aria-label="管理分组">
        <h2>管理分组</h2>
        <p class="sub">点名字可以改。删掉分组只是去掉这个标签，服务还在。</p>
        ${S.groups.length
          ? S.groups.map((g) => `<div class="g-row"><span class="g-name2" data-action="group-rename" data-id="${g.id}" title="点一下改名">${esc(g.name)}</span><span class="g-count">${count(g.id)} 个服务</span><button class="icon-btn" data-action="group-delete" data-id="${g.id}" title="删除分组">${ic('trash')}</button></div>`).join('')
          : '<p class="sub">还没有分组。右键服务，选“移到分组 → 新建分组”。</p>'}
        <div class="sheet-foot"><button class="btn is-primary" data-action="close-sheet">好</button></div>
      </div></div>`;
    }
    const sw = (key, title, sub) => `<div class="setting"><div>${title}<span>${sub}</span></div><button class="switch ${S.settings[key] ? 'is-on' : ''}" data-action="switch" data-value="${key}" role="switch" aria-checked="${!!S.settings[key]}" aria-label="${title}"></button></div>`;
    return `<div class="sheet-layer" data-action="sheet-bg"><div class="sheet sheet-narrow" role="dialog" aria-label="设置">
      <h2>设置</h2>
      <p class="sub">自动发现一直开着，不需要配置。这里只有几个顺手的选择。</p>
      ${sw('login', '登录时启动', '菜单栏里随时能看')}
      ${sw('notify', '发现新服务时通知', 'AI 起了一个新服务会弹一条')}
      <div class="setting"><div>菜单栏显示<span>数量、内存，或者都显示</span></div>
        <button class="popup" data-action="menu-menu">${{ both: '数量和内存', count: '只显示数量', mem: '只显示内存' }[S.settings.menu]}${ic('updown')}</button></div>
      <div class="setting"><div>日志保留<span>超过天数的日志自动清掉</span></div><button class="popup" data-action="menu-retention">7 天${ic('updown')}</button></div>
      <div class="sheet-foot"><button class="btn is-primary" data-action="close-sheet">好</button></div>
    </div></div>`;
  }

  function renderStatus() {
    const run = S.services.filter(running);
    const n = S.sel.size;
    const keys = n > 1
      ? '<span><kbd>空格</kbd>停止或启动选中的</span><span><kbd>Esc</kbd>取消选择</span>'
      : '<span><kbd>↑</kbd><kbd>↓</kbd>选择</span><span><kbd>⌘</kbd><kbd>A</kbd>全选</span><span><kbd>↵</kbd>日志</span><span><kbd>空格</kbd>启停</span><span><kbd>⌘</kbd><kbd>K</kbd>搜索</span>';
    return `<span>${run.length} 个在跑，共 ${fmtMB(run.reduce((a, s) => a + s.mem, 0))}${n > 1 ? `，已选 ${n} 个` : ''}</span>
      <span class="spacer"></span>
      <span class="keys">${keys}</span>`;
  }

  function renderWindow() {
    const prevList = $('#list');
    const st = prevList ? prevList.scrollTop : 0;
    const ae = document.activeElement;
    const refocus = ae && (ae.id === 'q' || ae.id === 'logq' || ae.id === 'newg') ? ae.id : null;
    const run = S.services.filter(running).length;
    const total = S.services.length - S.ignored.length;
    const catLabel = S.catFilter ? CATS[S.catFilter] : '分类';
    const gLabel = S.groupFilter === null ? '分组' : S.groupFilter === '' ? '未分组' : grp(S.groupFilter).name;
    const el = $('#win');
    // 提示条挂在窗口里，重画前先摘下来，画完再放回去，不然“先提示再重画”的提示一闪就没
    const toastEl = $('.toast', el);
    el.innerHTML = `
      <div class="toolbar">
        <div class="lights"><i class="close"></i><i class="min"></i><i class="zoom"></i></div>
        <div class="seg">
          <button class="seg-btn ${S.filter === 'recent' ? 'is-on' : ''}" data-action="filter" data-value="recent">最近 <small>${total}</small></button>
          <button class="seg-btn ${S.filter === 'running' ? 'is-on' : ''}" data-action="filter" data-value="running">运行中 <small>${run}</small></button>
          <button class="seg-btn ${S.filter === 'stopped' ? 'is-on' : ''}" data-action="filter" data-value="stopped">已停止 <small>${total - run}</small></button>
        </div>
        <button class="popup ${S.catFilter ? 'is-active' : ''}" data-action="cat-menu" title="按分类筛选">${esc(catLabel)}${ic('updown')}</button>
        <button class="popup ${S.groupFilter !== null ? 'is-active' : ''}" data-action="group-menu" title="按分组筛选">${esc(gLabel)}${ic('updown')}</button>
        <span class="spacer"></span>
        <label class="search">${ic('search')}<input id="q" placeholder="搜索名称、端口、项目" value="${esc(S.q)}" aria-label="搜索服务" autocomplete="off"></label>
        <button class="icon-btn" data-action="more" title="更多">${ic('more')}</button>
      </div>
      <div class="list" id="list">${renderList()}</div>
      ${renderDrawer()}
      <footer class="statusbar">${renderStatus()}</footer>
      ${renderSheet()}`;
    if (toastEl) el.appendChild(toastEl);
    if (st) $('#list').scrollTop = st;
    renderLogBody();
    if (S.animateDrawer) {
      const d = $('.drawer', el);
      d.style.height = '0px';
      void d.offsetHeight;
      d.style.height = '';
      S.animateDrawer = false;
    }
    if (refocus) { const i = $('#' + refocus); if (i) { i.focus(); i.setSelectionRange(i.value.length, i.value.length); } }
  }

  function renderNotif() {
    const el = $('#notif');
    if (!S.notif) { el.hidden = true; return; }
    const s = svc(S.notif);
    if (!s) { S.notif = null; el.hidden = true; return; }
    el.hidden = false;
    el.dataset.action = 'notif';
    el.dataset.id = s.id;
    el.innerHTML = `<div class="n-icon">${ic('bell')}</div><div><b>PSMate</b><span>${esc(L[s.launcher].name)} 启动了 ${esc(s.name)}${projectLabel(s) ? '（' + esc(projectLabel(s)) + '）' : ''}，${esc(s.runtimeLabel)}，端口 ${s.port}</span></div>`;
    clearTimeout(notifTimer);
    notifTimer = setTimeout(() => { S.notif = null; renderNotif(); }, 7000);
  }

  function renderAll() { renderMenubar(); renderPopover(); renderWindow(); renderNotif(); }

  /* ---------- 选择 ---------- */
  function resetLogFilters() { S.follow = true; S.unseen = 0; S.level = 'all'; S.logq = ''; }

  function clickRow(id, e) {
    if (e.metaKey || e.ctrlKey) {
      if (S.sel.has(id)) S.sel.delete(id); else S.sel.add(id);
      S.key = id;
    } else if (e.shiftKey && S.key && S.order.includes(S.key) && S.order.includes(id)) {
      const a = S.order.indexOf(S.key), b = S.order.indexOf(id);
      S.sel = new Set(S.order.slice(Math.min(a, b), Math.max(a, b) + 1));
    } else {
      if (S.key !== id || S.sel.size !== 1) resetLogFilters();
      S.sel = new Set([id]);
      S.key = id;
    }
    renderWindow();
  }

  function selectOnly(id, openDrawer) {
    if (!svc(id)) return;
    if (S.key !== id) resetLogFilters();
    S.sel = new Set([id]);
    S.key = id;
    if (openDrawer && !S.drawer) { S.drawer = true; S.animateDrawer = true; }
    renderWindow();
    const r = $(`.row[data-id="${id}"]`);
    if (r) r.scrollIntoView({ block: 'nearest' });
  }

  /* ---------- 启停 ---------- */
  function stopMany(list, msg) {
    if (!list.length) return;
    list.forEach((s) => {
      s.status = 'stopped';
      s.stoppedAt = Date.now();
      s.orphan = false;
      s.isNew = false;
      s.warnings = (s.warnings || []).filter((w) => w.k !== 'orphan');
    });
    toast(msg);
    renderAll();
  }
  const stopService = (id) => { const s = svc(id); if (s && running(s)) stopMany([s], `已停止 ${s.name}`); };

  function scheduleReady(s) {
    setTimeout(() => {
      if (s.status !== 'starting') return;
      s.status = 'running';
      s.mem = s.baseMem;
      pushLog(s.id, 'INFO', RT[s.runtime].ready);
      renderAll();
    }, 7000 + Math.random() * 2500);
  }

  function startService(id, quiet) {
    const s = svc(id);
    if (!s || running(s)) return;
    if (!s.restartable) { if (!quiet) toast(`找不到 ${s.name} 的启动命令，没法启动`); return; }
    s.status = 'starting';
    s.startedAt = Date.now();
    s.stoppedAt = 0;
    s.mem = Math.max(40, Math.round(s.baseMem * 0.25));
    s.orphan = false;
    s.isNew = false;
    s.warnings = [];
    pushLog(id, 'INFO', '$ psmate run -- ' + s.cmd);
    scheduleReady(s);
    if (!quiet) renderAll();
  }

  function restartService(id) {
    const s = svc(id);
    if (!s || !s.restartable) return;
    s.status = 'starting';
    s.startedAt = Date.now();
    s.mem = Math.max(40, Math.round(s.baseMem * 0.25));
    s.orphan = false;
    s.isNew = false;
    s.warnings = [];
    pushLog(id, 'INFO', '$ psmate run -- ' + s.cmd);
    toast(`正在重启 ${s.name}`);
    scheduleReady(s);
    renderAll();
  }

  // 空格：选中的里有在跑的就停掉在跑的，都没有就启动
  function spaceAction() {
    const sel = selected();
    if (!sel.length) return;
    const run = sel.filter(running);
    if (run.length) { stopMany(run, run.length > 1 ? `已停止 ${run.length} 个` : `已停止 ${run[0].name}`); return; }
    const can = sel.filter((s) => s.restartable);
    if (!can.length) { toast(`找不到 ${sel[0].name} 的启动命令，没法启动`); return; }
    can.forEach((s, i) => setTimeout(() => startService(s.id, true), i * 350));
    toast(can.length > 1 ? `正在启动 ${can.length} 个` : `正在启动 ${can[0].name}`);
    renderAll();
  }

  function cleanup() {
    const orphans = S.services.filter((s) => running(s) && s.orphan);
    if (!orphans.length) return;
    const mem = orphans.reduce((n, s) => n + s.mem, 0);
    stopMany(orphans, `已回收 ${orphans.length} 个，释放 ${fmtMB(mem)}`);
  }

  function discover() {
    if (S.discovered) return;
    S.discovered = true;
    const s = {
      id: 'gen-pdf', name: 'gen-pdf', project: 'portal-backend', cat: 'backend', runtime: 'node', runtimeLabel: 'Node.js 22',
      port: 4321, pid: 33921, launcher: 'codex',
      startedAt: Date.now(), status: 'running', mem: 64, baseMem: 64, cpu: 1.1,
      restartable: true, logSource: 'svc', cmd: 'node server.mjs', isNew: true, warnings: [], group: null,
    };
    S.services.push(s);
    S.logs[s.id] = [
      { t: Date.now() - 1600, lv: 'INFO', msg: '$ psmate run -- node server.mjs' },
      { t: Date.now() - 700, lv: 'INFO', msg: 'server listening on http://127.0.0.1:4321' },
    ];
    if (!S.popover) S.notif = s.id;
    renderAll();
    setTimeout(() => { s.isNew = false; renderWindow(); }, 9000);
  }

  /* ---------- 行内改名（服务名、分组名） ---------- */
  function inlineEdit(target, value, commit) {
    const born = Date.now();
    const input = document.createElement('input');
    input.className = 'name-input';
    input.value = value;
    input.setAttribute('aria-label', '新名字');
    target.replaceWith(input);
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      renaming = null;
      commit(input.value.trim());
    };
    input.addEventListener('keydown', (e) => {
      e.stopPropagation();
      if (e.key === 'Enter') { e.preventDefault(); finish(); }
      if (e.key === 'Escape') { e.preventDefault(); done = true; renaming = null; renderAll(); }
    });
    input.addEventListener('blur', () => {
      // 刚打开时焦点可能被点击动作本身抢走（落到 body 上），这种不算真的失焦
      if (Date.now() - born < 400 && document.activeElement === document.body) { setTimeout(() => input.focus(), 0); return; }
      finish();
    });
    input.addEventListener('click', (e) => e.stopPropagation());
    renaming = target;
    setTimeout(() => { input.focus(); input.select(); }, 0);
  }
  function startRename(id) {
    const nameEl = $(`.row[data-id="${id}"] .name`);
    if (!nameEl) return;
    const s = svc(id);
    inlineEdit(nameEl, s.name, (v) => {
      if (v && v !== s.name) { s.name = v; toast('已改名为 ' + v); }
      renderAll();
    });
  }
  function startGroupRename(id) {
    const el = $(`.g-name2[data-id="${id}"]`);
    const g = grp(id);
    if (!el || !g) return;
    inlineEdit(el, g.name, (v) => {
      if (v && v !== g.name) { g.name = v; toast('分组已改名为 ' + v); }
      renderAll();
    });
  }

  /* ---------- 菜单（⋯、两个下拉、右键） ---------- */
  // opts.compact：短选项的下拉按内容收窄；opts.align === 'right'：菜单右边缘贴着按钮（⋯ 这种靠右的小按钮用）
  function openMenu(items, x, y, opts = {}) {
    const m = $('#menu');
    m.classList.toggle('is-compact', !!opts.compact);
    m.innerHTML = items.map((it) => it.sep
      ? '<div class="menu-sep"></div>'
      : `<button class="menu-item ${it.disabled ? 'is-disabled' : ''} ${it.checked ? 'is-checked' : ''}" ${it.disabled ? 'disabled' : ''} data-action="${it.action}" ${it.id ? `data-id="${it.id}"` : ''} ${it.value !== undefined ? `data-value="${esc(it.value)}"` : ''}>
          <span class="hold">${it.icon ? ic(it.icon) : it.checked ? ic('check') : ''}</span>${esc(it.label)}${it.sub ? `<span class="sub">${esc(it.sub)}</span>` : ''}${it.kbd ? `<kbd>${esc(it.kbd)}</kbd>` : ''}</button>`).join('');
    m.hidden = false;
    const W = VIEW.W, H = VIEW.H;
    // 先挪到角落量出实际尺寸，再按对齐方式定位
    m.style.left = '0px'; m.style.top = '0px';
    const w = m.offsetWidth, h = m.offsetHeight;
    const left = opts.align === 'right' ? x - w : x;
    m.style.left = Math.max(8, Math.min(left, W - w - 8)) + 'px';
    m.style.top = Math.max(8, Math.min(y, H - h - 8)) + 'px';
    m.dataset.x = m.style.left;
    m.dataset.y = m.style.top;
  }
  function openMenuAtEl(items, el, opts = {}) {
    const r = el.getBoundingClientRect();
    const sr = canvas.getBoundingClientRect();
    const k = sr.width / VIEW.W;
    const edge = opts.align === 'right' ? r.right : r.left;
    openMenu(items, (edge - sr.left) / k, (r.bottom - sr.top) / k + 4, opts);
  }
  function reopen(items) { openMenu(items, parseFloat($('#menu').dataset.x) || 60, parseFloat($('#menu').dataset.y) || 80); }
  function closeMenu() { $('#menu').hidden = true; }

  function menuMore() {
    const n = S.services.filter((s) => running(s) && s.orphan).length;
    return [
      { label: 'AI 接入…', icon: 'bell', action: 'sheet-ai' },
      { label: '设置…', action: 'sheet-settings' },
      { sep: true },
      { label: n ? `回收 ${n} 个孤儿进程` : '没有孤儿进程', icon: 'trash', action: 'cleanup', disabled: !n },
    ];
  }
  const alive = (s) => !S.ignored.includes(s.id);
  function menuCats() {
    const n = (k) => S.services.filter((s) => alive(s) && catOf(s) === k).length;
    return [{ label: '全部分类', checked: !S.catFilter, action: 'cat-filter', value: '' }, { sep: true }]
      .concat(Object.keys(CATS).map((k) => ({ label: CATS[k], sub: String(n(k)), checked: S.catFilter === k, action: 'cat-filter', value: k })));
  }
  function menuGroups() {
    const n = (f) => S.services.filter((s) => alive(s) && f(s)).length;
    const items = [{ label: '全部分组', checked: S.groupFilter === null, action: 'group-filter', value: '__all__' }, { sep: true },
      { label: '未分组', sub: String(n((s) => !s.group)), checked: S.groupFilter === '', action: 'group-filter', value: '' }];
    if (S.groups.length) {
      items.push({ sep: true });
      S.groups.forEach((g) => items.push({ label: g.name, sub: String(n((s) => s.group === g.id)), checked: S.groupFilter === g.id, action: 'group-filter', value: g.id }));
    }
    items.push({ sep: true }, { label: '新建分组…', icon: 'pencil', action: 'new-group' }, { label: '管理分组…', action: 'manage-groups', disabled: !S.groups.length });
    return items;
  }
  function menuRow() {
    const ids = [...S.sel];
    const s = svc(S.key);
    const many = ids.length > 1;
    const all = (f) => ids.every((i) => f(svc(i)));
    const any = (f) => ids.some((i) => f(svc(i)));
    const runCount = ids.filter((i) => running(svc(i))).length;
    return [
      { label: '日志', icon: 'logs', action: 'logs', id: s.id, kbd: '↵', disabled: many || s.logSource === 'none' },
      { label: '重命名…', icon: 'pencil', action: 'rename', id: s.id, disabled: many },
      { label: many ? `把 ${ids.length} 个移到分组` : '移到分组', icon: 'folder', action: 'move-menu', sub: '▸' },
      { label: many ? `把这 ${ids.length} 个设为` : '分类', icon: 'tag', action: 'cat-menu-row', sub: all((x) => catOf(x) === catOf(s)) ? CATS[catOf(s)] : '各不相同' },
      { sep: true },
      { label: '复制启动命令', icon: 'copy', action: 'copy-cmd', id: s.id, disabled: many || !s.cmd },
      { label: '复制端口', icon: 'copy', action: 'copy-port', id: s.id, disabled: many || !s.port },
      { label: '在浏览器中打开', icon: 'external', action: 'open-url', id: s.id, disabled: many || !(s.status === 'running' && s.port) },
      { sep: true },
      { label: '在 Finder 中显示项目目录', icon: 'folder', action: 'reveal', disabled: !ids.some((i) => svc(i).project) },
      { label: '在终端里看日志', icon: 'terminal', action: 'tail', id: s.id, disabled: many || s.logSource === 'none' },
      { sep: true },
      { label: many ? `忽略这 ${ids.length} 个` : '忽略这个服务', icon: 'ignore', action: 'ignore' },
      runCount
        ? { label: many ? `停止其中 ${runCount} 个在跑的` : '停止', icon: 'stop', action: 'stop-sel', kbd: '空格' }
        : { label: many ? `启动这 ${ids.length} 个` : '启动', icon: 'play', action: 'start-sel', kbd: '空格', disabled: !any((x) => x.restartable) },
    ];
  }
  function menuMove() {
    const sel = selected();
    return [{ label: '返回', icon: 'chevLeft', action: 'context' }, { sep: true },
      { label: '移出分组', checked: sel.every((s) => !s.group), action: 'move', value: '' }]
      .concat(S.groups.map((g) => ({ label: g.name, checked: sel.length > 0 && sel.every((s) => s.group === g.id), action: 'move', value: g.id })))
      .concat([{ sep: true }, { label: '新建分组…', icon: 'pencil', action: 'new-group' }]);
  }
  function menuCatSet() {
    const sel = selected();
    return [{ label: '返回', icon: 'chevLeft', action: 'context' }, { sep: true }]
      .concat(Object.keys(CATS).map((k) => ({ label: CATS[k], checked: sel.length > 0 && sel.every((s) => catOf(s) === k), action: 'cat-set', value: k })))
      .concat([{ sep: true }, { label: '恢复自动识别', action: 'cat-auto', disabled: !sel.some((s) => s.catManual) }]);
  }

  /* ---------- 事件 ---------- */
  function bindEvents() {
    document.addEventListener('click', (e) => {
      const t = e.target.closest('[data-action]');
      if (!t) {
        if (e.target.closest('#list')) { S.sel.clear(); renderWindow(); } // 点空白处取消选择
        return;
      }
      const act = t.dataset.action;
      const id = t.dataset.id;
      const s = id ? svc(id) : svc(S.key);
      switch (act) {
        case 'toggle-popover': S.popover = !S.popover; if (S.popover) S.notif = null; renderMenubar(); renderPopover(); renderNotif(); break;
        case 'open-window': S.popover = false; renderMenubar(); renderPopover(); break;
        case 'p-select': S.popover = false; S.notif = null; selectOnly(id, true); renderMenubar(); renderPopover(); renderNotif(); break;
        case 'notif': { const nid = S.notif; S.notif = null; selectOnly(nid, true); renderNotif(); break; }
        case 'appearance':
          document.documentElement.dataset.appearance = t.dataset.value;
          $$('.seg-stage .seg-btn').forEach((b) => b.classList.toggle('is-on', b === t));
          break;
        case 'simulate': discover(); break;
        case 'reset': location.reload(); break;

        case 'select': if (!renaming) clickRow(id, e); break;
        case 'rename': { const rid = id || (t.closest('.row') || {}).dataset?.id; closeMenu(); if (!rid) break; if (S.key === rid && S.sel.size === 1) startRename(rid); else selectOnly(rid, S.drawer); break; }
        case 'gtag': S.groupFilter = S.groupFilter === t.dataset.value ? null : t.dataset.value; renderWindow(); break;
        case 'filter': S.filter = t.dataset.value; renderWindow(); break;
        case 'cat-menu': openMenuAtEl(menuCats(), t, { compact: true }); break;
        case 'group-menu': openMenuAtEl(menuGroups(), t, { compact: true }); break;
        case 'cat-filter': S.catFilter = t.dataset.value || null; closeMenu(); renderWindow(); break;
        case 'group-filter': S.groupFilter = t.dataset.value === '__all__' ? null : t.dataset.value; closeMenu(); renderWindow(); break;
        case 'more': openMenuAtEl(menuMore(), t, { align: 'right' }); break;
        case 'context': closeMenu(); reopen(menuRow()); break;
        case 'move-menu': closeMenu(); reopen(menuMove()); break;
        case 'cat-menu-row': closeMenu(); reopen(menuCatSet()); break;
        case 'move': {
          const v = t.dataset.value;
          const sel = selected();
          sel.forEach((x) => { x.group = v || null; });
          closeMenu();
          const what = sel.length > 1 ? `${sel.length} 个服务` : (sel[0] ? sel[0].name : '');
          toast(v ? `已把 ${what} 放进「${grp(v).name}」` : `已把 ${what} 移出分组`);
          renderAll();
          break;
        }
        case 'cat-set': { const k = t.dataset.value; selected().forEach((x) => { x.catManual = k; }); closeMenu(); toast(`分类已改为「${CATS[k]}」，以后都按这个算`); renderAll(); break; }
        case 'cat-auto': selected().forEach((x) => { delete x.catManual; }); closeMenu(); toast('已恢复自动识别'); renderAll(); break;
        case 'new-group': closeMenu(); S.newGroupName = ''; S.sheet = 'new-group'; renderWindow(); setTimeout(() => $('#newg')?.focus(), 0); break;
        case 'create-group': createGroup(); break;
        case 'manage-groups': closeMenu(); S.sheet = 'groups'; renderWindow(); break;
        case 'group-rename': startGroupRename(id); break;
        case 'group-delete': { const g = grp(id); if (g) { S.services.forEach((x) => { if (x.group === id) x.group = null; }); S.groups = S.groups.filter((x) => x.id !== id); if (S.groupFilter === id) S.groupFilter = null; toast(`已删除分组「${g.name}」，服务都还在`); } renderAll(); break; }

        case 'logs': selectOnly(id, true); break;
        case 'close-drawer': S.drawer = false; renderWindow(); break;
        case 'stop': stopService(id); break;
        case 'start': startService(id); renderAll(); break;
        case 'restart': restartService(id); break;
        case 'stop-sel': case 'start-sel': closeMenu(); spaceAction(); break;

        case 'copy-port': copy(String(s.port), `端口 ${s.port} 已复制`); break;
        case 'copy-cmd': copy(s.cmd, '启动命令已复制'); break;
        case 'open-url': toast(`已在浏览器打开 http://localhost:${s.port}`); break;
        case 'reveal': { const dirs = [...new Set(selected().map((x) => x.project).filter(Boolean))]; if (dirs.length) toast(`已在 Finder 中打开 ${dirs.length > 1 ? dirs.length + ' 个项目目录' : dirs[0]}`); break; }
        case 'tail': toast(`已在终端打开 tail -f ${s.logFile || s.name + '.log'}`); break;
        case 'ignore': { const sel = selected(); sel.forEach((x) => S.ignored.push(x.id)); S.sel.clear(); toast(sel.length > 1 ? `已忽略 ${sel.length} 个服务，可以在设置里恢复` : `已忽略 ${sel[0].name}，可以在设置里恢复`); renderAll(); break; }
        case 'level': S.level = t.dataset.value; renderWindow(); break;
        case 'follow': S.follow = !S.follow; if (S.follow) S.unseen = 0; renderWindow(); break;
        case 'copy-logs': copy(filteredLogs(s).map((l) => `${clock(l.t)} ${l.lv.padEnd(5)} ${l.msg}`).join('\n'), '日志已复制'); break;
        case 'cleanup': cleanup(); break;
        case 'sheet-ai': S.popover = false; S.sheet = 'ai'; renderMenubar(); renderPopover(); renderWindow(); break;
        case 'sheet-settings': S.popover = false; S.sheet = 'settings'; renderMenubar(); renderPopover(); renderWindow(); break;
        case 'close-sheet': S.sheet = null; renderWindow(); break;
        case 'sheet-bg': if (e.target === t) { S.sheet = null; renderWindow(); } break;
        case 'copy-text': copy(t.dataset.text, '已复制'); break;
        case 'rule-app': S.ruleApp = t.dataset.value; renderWindow(); break;
        case 'switch': { S.settings[t.dataset.value] = !S.settings[t.dataset.value]; t.classList.toggle('is-on'); t.setAttribute('aria-checked', String(S.settings[t.dataset.value])); break; }
        case 'menu-menu': openMenuAtEl([['both', '数量和内存'], ['count', '只显示数量'], ['mem', '只显示内存']].map(([k, n]) => ({ label: n, checked: S.settings.menu === k, action: 'set-menu', value: k })), t, { compact: true }); break;
        case 'set-menu': S.settings.menu = t.dataset.value; closeMenu(); renderWindow(); break;
        case 'menu-retention': openMenuAtEl([3, 7, 14, 30].map((n) => ({ label: n + ' 天', checked: n === 7, action: 'noop' })), t, { compact: true }); break;
        case 'noop': closeMenu(); break;
      }
    });

    // 新建分组：输入框里回车 = 创建
    document.addEventListener('keydown', (e) => {
      if (e.target && e.target.id === 'newg') {
        e.stopPropagation();
        if (e.key === 'Enter') { e.preventDefault(); createGroup(); }
        if (e.key === 'Escape') { e.preventDefault(); S.sheet = null; renderWindow(); }
      }
    });

    function createGroup() {
      const name = ($('#newg')?.value || S.newGroupName || '').trim();
      if (!name) { toast('先给分组起个名字'); $('#newg')?.focus(); return; }
      const ids = [...S.sel];
      const g = { id: 'g' + Date.now(), name };
      S.groups.push(g);
      S.services.forEach((x) => { if (ids.includes(x.id)) x.group = g.id; });
      S.sheet = null;
      toast(`已新建分组「${name}」，放进了 ${ids.length} 个服务`);
      renderAll();
    }

    // 关闭菜单：点空白处
    document.addEventListener('pointerdown', (e) => {
      const m = $('#menu');
      if (!m.hidden && !m.contains(e.target) && !e.target.closest('[data-action="cat-menu"],[data-action="group-menu"],[data-action="more"],[data-action="menu-menu"],[data-action="menu-retention"]')) closeMenu();
    });

    // 搜索、日志筛选：只重画列表，不重画输入框
    document.addEventListener('input', (e) => {
      if (e.target.id === 'q') { S.q = e.target.value; $('#list').innerHTML = renderList(); }
      if (e.target.id === 'logq') { S.logq = e.target.value; renderLogBody(); }
      if (e.target.id === 'newg') S.newGroupName = e.target.value;
    });

    // 右键：这一行在选区里就按多选处理，否则只选它
    $('#win').addEventListener('contextmenu', (e) => {
      const r = e.target.closest('.row');
      if (!r) return;
      e.preventDefault();
      const id = r.dataset.id;
      if (!S.sel.has(id)) { resetLogFilters(); S.sel = new Set([id]); S.key = id; renderWindow(); }
      const sr = canvas.getBoundingClientRect();
      const k = sr.width / VIEW.W;
      openMenu(menuRow(), (e.clientX - sr.left) / k, (e.clientY - sr.top) / k);
    });

    // 双击名字重命名
    $('#win').addEventListener('dblclick', (e) => {
      const n = e.target.closest('.name');
      if (n) startRename(n.closest('.row').dataset.id);
    });

    // 键盘
    document.addEventListener('keydown', (e) => {
      const m = $('#menu');
      const cmd = e.metaKey || e.ctrlKey;
      if (e.key === 'Escape') {
        if (!m.hidden) return closeMenu();
        if (S.sheet) { S.sheet = null; return renderWindow(); }
        if (S.notif) { S.notif = null; return renderNotif(); }
        // 多选是临时状态，Esc 先把它取消，再去关别的
        if (S.sel.size > 1) { S.sel = new Set([S.key]); return renderWindow(); }
        if (S.popover) { S.popover = false; renderMenubar(); return renderPopover(); }
        if (document.activeElement && document.activeElement.tagName === 'INPUT') return document.activeElement.blur();
        if (S.drawer) { S.drawer = false; return renderWindow(); }
        if (S.sel.size) { S.sel.clear(); return renderWindow(); }
        return;
      }
      const inInput = document.activeElement && document.activeElement.tagName === 'INPUT';
      if (cmd && e.key.toLowerCase() === 'k') { e.preventDefault(); const q = $('#q'); if (q) { q.focus(); q.select(); } return; }
      if (inInput || S.sheet) return;
      if (cmd && e.key.toLowerCase() === 'a') { e.preventDefault(); S.sel = new Set(S.order); renderWindow(); return; }
      if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
        if (!S.order.length) return;
        e.preventDefault();
        const i = S.order.indexOf(S.key);
        const next = S.order[e.key === 'ArrowDown' ? Math.min(S.order.length - 1, i + 1) : Math.max(0, i - 1)];
        if (e.shiftKey && S.key) { S.sel.add(next); } else { if (S.key !== next) resetLogFilters(); S.sel = new Set([next]); }
        S.key = next;
        renderWindow();
        $(`.row[data-id="${next}"]`)?.scrollIntoView({ block: 'nearest' });
        return;
      }
      if (e.key === 'Enter') {
        e.preventDefault();
        if (S.sel.size !== 1) return;
        if (svc(S.key)) { S.drawer = !S.drawer; S.animateDrawer = S.drawer; renderWindow(); }
        return;
      }
      if (e.key === ' ') { e.preventDefault(); spaceAction(); }
    });
  }

  /* ---------- 缩放：桌面场景整体等比缩到容器宽度 ---------- */
  const VIEW = { W: 1280, H: 700 };
  function fit() {
    const wrap = $('#screenWrap');
    const narrow = wrap.clientWidth < 1150;
    const W = narrow ? 880 : 1280, H = 700;
    const k = Math.min(1, wrap.clientWidth / W);
    VIEW.W = W; VIEW.H = H;
    canvas.classList.toggle('is-narrow', narrow);
    canvas.style.width = W + 'px';
    canvas.style.height = H + 'px';
    canvas.style.transform = `scale(${k})`;
    screenEl.style.width = Math.round(W * k) + 'px';
    screenEl.style.height = Math.round(H * k) + 'px';
    return narrow;
  }

  /* ---------- 启动 ---------- */
  function startTimers() {
    // 相对时间、"启动中 N 秒"
    setInterval(() => {
      $$('[data-rel]').forEach((el) => {
        const t = +el.dataset.rel;
        el.textContent = el.dataset.kind === 'starting' ? `启动中，已 ${Math.round((Date.now() - t) / 1000)} 秒` : rel(t);
      });
    }, 1000);
    // 给选中的在跑服务追加日志
    setInterval(() => {
      const s = svc(S.key);
      if (!s || !S.drawer || !running(s) || s.logSource === 'none') return;
      const pool = RT[s.runtime].tick;
      if (!pool) return;
      pushLog(s.id, 'INFO', pool[Math.floor(Math.random() * pool.length)]);
      if (S.follow) renderLogBody();
      else { S.unseen++; const f = $('.d-foot'); if (f) f.innerHTML = `<span class="spacer"></span>已暂停，有 ${S.unseen} 条新日志`; }
    }, 1700);
    // 开场 12 秒后演示一次自动发现（正在输入或弹层打开时就先不打扰）
    const tryDiscover = () => {
      const busy = document.activeElement && document.activeElement.tagName === 'INPUT';
      if (busy || S.sheet || !$('#menu').hidden) { setTimeout(tryDiscover, 3000); return; }
      discover();
    };
    setTimeout(tryDiscover, 12000);
  }

  function init() {
    // 把桌面场景里的东西装进一个固定尺寸的画布，缩放只作用在画布上，外层不会撑宽页面
    canvas = document.createElement('div');
    canvas.className = 'screen-canvas';
    while (screenEl.firstChild) canvas.appendChild(screenEl.firstChild);
    screenEl.appendChild(canvas);
    S = freshState();
    S.popover = !fit();
    window.addEventListener('resize', fit);
    renderAll();
    bindEvents();
    startTimers();
    S.services.filter((s) => s.status === 'starting').forEach(scheduleReady);
    // “新发现”标记 10 秒后消失
    setTimeout(() => { S.services.forEach((s) => { s.isNew = false; }); renderWindow(); }, 10000);
  }

  init();
})();

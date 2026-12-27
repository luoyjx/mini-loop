'use strict';

// One page simulates a single owner's session. No API, credentials or storage.
const $ = selector => document.querySelector(selector);
const html = text => String(text).replace(/[&<>"']/g, c =>
  ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]);
const demoStart = Date.UTC(2026, 11, 28, 9, 41);
let started, cards, watches, events, policy, views, nextWatchId;
const devices = ['mac', 'phone'];
const destinations = {
  today: ['今日', 'sun'], later: ['稍后提醒', 'clock'], drafts: ['草稿箱', 'pen'],
  outbox: ['本地发件箱', 'send'], watches: ['观察项', 'radar'],
  history: ['活动记录', 'activity'], settings: ['设置', 'gear'], search: ['搜索', 'search'],
  card: ['建议详情'], review: ['草稿详情'], watch: ['观察详情'], add: ['添加观察项'],
  policy: ['研判设置'], snooze: ['稍后提醒'], disable: ['停用观察项'], remove: ['删除观察项'],
};
const status = {
  open: '待处理', later: '稍后提醒', pending: '待审阅', approved: '已批准',
  rejected: '已拒绝', dismissed: '已忽略',
};
function reset() {
  started = Date.now();
  nextWatchId = 6;
  policy = { version: 0, paused: false, limit: 6, minutes: 15, quiet: false, start: 22, end: 7 };
  views = Object.fromEntries(devices.map(id => [id, [{ page: 'today' }]]));
  watches = [
    { id: 1, title: '客户交付', topic: 'external.delivery', text: '客户调整交付日期或范围时，提醒我确认变更。' },
    { id: 2, title: '夜间备份', topic: 'external.backup', text: '宽限结束前仍未收到有效上报时提醒我。', evidence: '02:00 UTC 截止，宽限 10 分钟。最低 2,048 字节，最近一次上报为 0 字节。' },
    { id: 3, title: '发布流程', topic: 'workflow.failed', text: '发布工作流执行失败或验证未通过时提醒我。' },
    { id: 4, title: '任务就绪', topic: 'task.ready', text: '依赖解除后，仅在有任务需要我接手时提醒。' },
    { id: 5, title: '草稿待审', topic: 'draft.waiting', text: '有等待审阅超过 24 小时的草稿时提醒我。' },
  ].map(w => ({ ...w, enabled: true }));
  cards = [
    { id: 1, source: 1, time: '09:32', icon: 'mail', color: 'blue', title: '客户希望延期交付',
      summary: '周五交付拟推迟两天，回复已拟好。',
      reason: '客户提出的新日期落在周日。交付安排还没变更，建议先确认双方是否方便。',
      draft: '收到，您希望把本周五的交付顺延两天，调整到周日。请问周日方便验收吗？我会先和团队确认排期，再回复您。' },
    { id: 2, source: 2, time: '08:45', icon: 'database', color: 'orange', title: '夜间备份上报未达标',
      summary: '宽限期已过，最近一次上报为 0 字节。',
      reason: '截至 02:10 UTC，仍未收到合格的备份上报。备份本身可能已完成，请先核对上报服务和实际文件。' },
    { id: 3, source: 3, time: '08:16', icon: 'workflow', color: 'purple', title: '发布流程验证未通过',
      summary: '发布前请复核第 241 次运行的记录。',
      reason: '本次验证未通过。仅凭状态无法定位原因，建议核对验证记录后再安排发布。',
      draft: '这次发布验证没有通过。请先核对第 241 次运行的记录，再确认是否需要重新构建。' },
    { id: 4, source: 4, time: '昨天', icon: 'pen', color: 'blue', title: '确认新版首页走查时间',
      summary: '设计走查已就绪', draft: '新版首页已准备好走查。明天下午三点方便一起过一遍吗？', state: 'pending' },
  ].map(c => ({ state: 'open', ...c, watch: watches.find(w => w.id === c.source) }));
  events = [
    { time: '09:32', title: '客户交付 · 2 条信号合并为 1 条建议', icon: 'done' },
    { time: '09:05', title: '任务就绪 · 无需提醒', icon: 'moon' },
    { time: '08:45', title: '夜间备份 · 生成 1 条建议', icon: 'done' },
    { time: '08:16', title: '发布流程 · 生成 1 条建议', icon: 'done' },
    { time: '02:10', title: '夜间备份 · 未收到合格上报', icon: 'clock' },
  ];
}
const now = () => demoStart + Date.now() - started;
const clock = dt => new Date(dt).toISOString().slice(11, 16);
const dayStart = dt => dt - dt % 86400000;
function reminderTime(due) {
  const day = dayStart(due) - dayStart(now());
  if (due <= now()) return '恢复研判后';
  return (day ? '明天 ' : '今天 ') + clock(due);
}
const current = id => views[id].at(-1);
const matching = state => cards.filter(c => c.state === state);
const actionable = card => card?.state === 'open' || card?.state === 'later';
const active = () => watches.filter(w => w.enabled).length;
function record(title, name = 'done') {
  events.unshift({ title, time: clock(now()), icon: name });
}
function button(action, content, cls = '', label = '') {
  return `<button type="button" data-action="${action}" class="${cls}"
    ${label ? `aria-label="${label}" title="${label}"` : ''}>${content}</button>`;
}
function round(action, name, label) {
  return button(action, icon(name), 'round', label);
}
function badge(n) {
  return n ? `<span class="count">${n}</span>` : '';
}
function nav(id, page) {
  const phone = id === 'phone';
  const [name, symbol] = destinations[page];
  const count = { today: matching('open').length, drafts: matching('pending').length,
    later: matching('later').length }[page];
  const mobileName = { later: '稍后', drafts: '草稿', settings: '我的', watches: '观察' };
  const root = views[id][0].page;
  const isActive = root === page || (phone && root === 'outbox' && page === 'drafts');
  return `<button data-action="nav:${page}" ${isActive ? 'aria-current="page"' : ''}>
    ${icon(phone && page === 'settings' ? 'user' : symbol, phone ? 24 : 19)}
    <span>${phone ? mobileName[page] || name : name}</span>
    ${phone && page === 'today' ? '' : badge(count)}</button>`;
}
function observer() {
  const text = policy.paused ? '已暂停研判' : active() ? '观察中' : '暂无观察';
  return `<span class="status ${policy.paused || !active() ? 'idle' : ''}">${text}</span>`;
}
function sidebar() {
  return `<aside>
    <div class="traffic"><span aria-hidden="true"></span>${round('collapse', 'sidebar', '收起侧栏')}</div>
    ${button('nav:search', icon('search', 17) + '搜索' + '<kbd>⌘ K</kbd>', 'searchbar')}
    <nav aria-label="主导航">${['today', 'later', 'drafts', 'outbox'].map(p => nav('mac', p)).join('')}
      <h3>管理</h3>${nav('mac', 'watches')}${nav('mac', 'history')}</nav>
    <div class="side-end">
      ${button('pause', observer() + icon(policy.paused ? 'play' : 'pause', 15), 'pause', policy.paused ? '恢复研判' : '暂停研判')}
      ${button('nav:settings', '<span class="avatar"></span>林远' + icon('gear', 19), 'profile', '设置')}
    </div></aside>`;
}
function phoneBar() {
  return `<div class="system" aria-hidden="true"><b>${clock(now())}</b><span class="island"></span>
    <svg viewBox="0 0 76 14" width="74" fill="currentColor">
      <rect x="0" y="9" width="3.4" height="4" rx="1"/><rect x="5" y="6.5" width="3.4" height="6.5" rx="1"/>
      <rect x="10" y="4" width="3.4" height="9" rx="1"/><rect x="15" y="1" width="3.4" height="12" rx="1"/>
      <path d="M24 4q9-8 18 0l-2.2 2.2q-6.8-6-13.6 0ZM27.4 7.5q5.6-5 11.2 0l-2.1 2.1q-3.5-3-7 0ZM30.7 10.8q2.3-2.1 4.6 0L33 13.4Z"/>
      <rect x="48" y="1" width="24" height="12" rx="3.5" fill="none" stroke="currentColor" opacity=".48"/>
      <rect x="50" y="3" width="20" height="8" rx="2"/><path d="M73.5 4.5q4 2.5 0 5Z"/>
    </svg></div>`;
}
function empty(title, detail = '') {
  return `<div class="empty">${icon('done', 34)}<h3>${title}</h3>${detail}</div>`;
}
function tile(c) {
  return `<span class="tile ${c.color}">${icon(c.icon, 23)}</span>`;
}
function cardRow(c, search = false) {
  const review = ['pending', 'approved', 'rejected'].includes(c.state);
  let line = review ? c.draft : c.summary;
  if (c.state === 'later') line = reminderTime(c.due) + ' 再提醒';
  return button(`open:${review ? 'review' : 'card'}:${c.id}`,
    `${tile(c)}<span class="copy"><strong>${c.title}</strong><small>${line}</small></span>
    <time>${search ? status[c.state] : c.time}</time>${icon('next', 15)}`, 'row');
}
function list(rows, blank, search = false) {
  return rows.length ? `<div class="group">${rows.map(c => cardRow(c, search)).join('')}</div>` : empty(blank);
}
function timeline(entries) {
  return `<div class="events">${entries.map(e => `<div class="event">
    <span class="${e.icon}">${icon(e.icon, 17)}</span><span>${html(e.title)}</span><time>${e.time}</time></div>`).join('')}</div>`;
}
function heading(name, end = '') {
  return `<div class="heading"><h2>${name}</h2>${end}</div>`;
}
function home(id, view) {
  const all = matching('open');
  const items = view.filter ? all.filter(c => Boolean(c.draft) === (view.filter === 'draft')) : all;
  const filter = `<label class="link filter ${view.filter ? 'selected' : ''}">
    ${icon('filter', 17)}${{draft:'附带回复', alert:'仅提醒'}[view.filter] || '筛选'}
    <select aria-label="筛选建议" name="filter">
      <option value="">全部建议</option>
      <option value="draft" ${view.filter === 'draft' ? 'selected' : ''}>附带回复</option>
      <option value="alert" ${view.filter === 'alert' ? 'selected' : ''}>仅提醒</option>
    </select>
  </label>`;
  const pending = matching('pending').length;
  const date = new Date(now());
  const greeting = date.getUTCHours() < 12 ? '早上好' : date.getUTCHours() < 18 ? '下午好' : '晚上好';
  return `<div class="hero">
    <div class="hero-tools">${round('open:search', 'search', '搜索建议与观察项')}
      ${round('open:add', 'plus', '添加观察项')}</div>
    <div class="date">${date.getUTCMonth() + 1} 月 ${date.getUTCDate()} 日<span>星期${"日一二三四五六"[date.getUTCDay()]}</span></div>
    <h1>${greeting}，林远</h1>
    <p>${all.length ? `有 <b>${all.length}</b> 件事需要你关注` : '暂时没有新建议'}${pending ? `，<b>${pending}</b> 份草稿待审` : ''}</p>
  </div>
  <div class="content">
    ${heading('待处理' + badge(items.length), filter)}
    ${!all.length && !active() ? empty('还没有启用的观察项', button('nav:watches', '管理观察项', 'link'))
      : list(items, view.filter ? '没有符合筛选条件的建议' : '处理完了，享受今天吧')}
    ${heading('最近动态', button('open:history', '查看全部' + icon('next', 14), 'link'))}
    ${timeline(events.slice(0, 2))}
  </div>`;
}

function section(name, text) {
  return `<section class="detail"><h3>${name}</h3><p>${text}</p></section>`;
}
function actions(...buttons) {
  return `<div class="actions">${buttons.join('')}</div>`;
}
function itemDetail(c, page) {
  const waiting = actionable(c);
  const review = c.state === 'pending' && page === 'review';
  const showCard = waiting || c.state === 'dismissed';
  const watch = watches.includes(c.watch)
    ? button('open:watch:' + c.source, html(c.watch.title) + icon('next', 14), 'link') : '原观察项已删除';
  return `<div class="lead">${tile(c)}<h2>${c.title}</h2></div>
    <div class="meta">${watch} · ${c.time} · ${c.state === 'later' ? reminderTime(c.due) + ' 再提醒' : status[c.state]}</div>
    ${showCard ? `<p>${c.summary}</p>` + section('为什么现在提醒', c.reason) : ''}
    ${c.watch.evidence ? section('上报记录', c.watch.evidence) : ''}
    ${c.draft ? section(showCard ? '建议回复' : '草稿正文', c.draft) : ''}
    ${!showCard ? `<p class="hint">${icon('shield', 18)}${c.state === 'approved'
      ? '已加入本地发件箱，没有对外发送。' : c.state === 'rejected' ? '草稿已拒绝，未加入发件箱。' : '批准后仅加入本地发件箱，不会对外发送。'}</p>` : ''}
    ${waiting ? actions(button('dismiss', '忽略', 'secondary'), button('open:snooze:' + c.id, '稍后提醒', c.draft ? 'secondary' : 'primary'),
      c.draft ? button('draft', '转为草稿', 'primary') : '') : ''}
    ${c.state === 'pending' && !review ? actions(button('open:review:' + c.id, '查看待审草稿', 'primary')) : ''}
    ${review ? actions(button('reject', '拒绝', 'secondary'), button('approve', '批准加入本地发件箱', 'primary')) : ''}`;
}
function jump(action, name, symbol, detail = '') {
  return button(action, `${icon(symbol)}<span class="copy"><strong>${name}</strong>
    ${detail ? `<small>${detail}</small>` : ''}</span>${icon('next', 16)}`, 'row jump');
}
function watchList(rows) {
  return `<div class="group">${rows.map(w => jump('open:watch:' + w.id, html(w.title), 'radar',
    (w.enabled ? (w.evidence ? '已到期' : '已启用') : '已停用') + ' · ' + html(w.topic))).join('')}</div>`;
}
function watchDetail(w) {
  return `<div class="lead">${icon('radar', 26)}<h2>${html(w.title)}</h2></div>
    <p class="meta">${w.enabled ? '已启用' : '已停用'} · ${html(w.topic)}</p>
    ${section('何时提醒', html(w.text))}
    ${w.evidence ? section('一次性检查已结束', w.evidence + ' 本次上报未达标。') : ''}
    ${actions(button('open:remove:' + w.id, '删除', 'secondary danger'), w.enabled
      ? button('open:disable:' + w.id, '停用观察项', 'secondary') : button('enable', '启用观察项', 'primary'))}`;
}
function watchForm() {
  return `<form data-form="add">
    <label>观察名称<input required maxlength="30" name="title" placeholder="例如，周报交付"></label>
    <label>信号主题<select name="source">
      <option value="custom">外部上报</option>
      <option value="background.failed">后台作业失败</option>
      <option value="task.ready">任务就绪</option>
      <option value="workflow.failed">工作流失败</option>
      <option value="draft.waiting">草稿待审超过 24 小时</option>
    </select></label>
    <label>外部主题<input name="topic" required maxlength="64" placeholder="external.weekly"></label>
    <label>何时提醒<textarea required name="text" rows="3" maxlength="1024" placeholder="例如，周报交付时间改变时提醒我"></textarea></label>
    <p class="hint">每个主题限一项。本页只演示添加订阅，不会接收外部信号。</p>
    <p role="alert"></p><button class="primary">添加观察项</button>
  </form>`;
}
function switches() {
  return `<div class="group">
    ${button('pause', `${icon('eye')}<span class="copy"><strong>主动研判</strong>
      <small>暂停期间保留新信号</small></span><span class="toggle ${policy.paused ? '' : 'on'}"></span>`, 'row jump',
      policy.paused ? '恢复研判' : '暂停研判')}
    ${jump('open:policy', '研判设置', 'moon', `近 24 小时已用 4 / ${policy.limit} 批 · 间隔 ${policy.minutes} 分钟`)}
  </div>`;
}
function hours(name, selected) {
  return `<select name="${name}">${Array.from({length: 24}, (_, n) =>
    `<option value="${n}" ${n === selected ? 'selected' : ''}>${String(n).padStart(2, '0')}:00</option>`).join('')}</select>`;
}
function policyForm() {
  return `<form data-form="policy" data-version="${policy.version}">
    <label>滚动 24 小时研判上限（批）<input name="limit" type="number" required min="1" max="24" value="${policy.limit}"></label>
    <label>两次研判最短间隔（分钟）<input name="minutes" type="number" required min="0" max="1440" value="${policy.minutes}"></label>
    <label class="inline"><input type="checkbox" name="quiet" ${policy.quiet ? 'checked' : ''}>启用静默时段</label>
    <div class="times" ${policy.quiet ? '' : 'hidden'}>
      <label>开始（UTC）${hours('start', policy.start)}</label><label>结束（UTC）${hours('end', policy.end)}</label>
    </div>
    <p class="hint">允许跨午夜。静默期间继续接收信号，新的研判和稍后提醒将推迟。</p>
    <p role="alert"></p><button class="primary">保存设置</button>
  </form>`;
}
function searchResults(query) {
  const term = query.trim().toLowerCase();
  if (!term) return '';
  const found = cards.filter(c => [c.title, c.summary, c.draft].join(' ').toLowerCase().includes(term));
  const sources = watches.filter(w => [w.title, w.topic, w.text].join(' ').toLowerCase().includes(term));
  return (found.length ? heading('建议与草稿') + list(found, '', true) : '') +
    (sources.length ? heading('观察项') + watchList(sources) : '') || empty('没有匹配的内容');
}
function pageBody(id, view) {
  const { page, key } = view;
  const c = cards.find(c => c.id === key);
  const w = watches.find(w => w.id === key);
  switch (page) {
    case 'search':
      return `<input type="search" aria-label="搜索" placeholder="搜索建议、草稿或观察项" value="${html(view.query || '')}">
        <div class="results">${searchResults(view.query || '')}</div>`;
    case 'later':
      return list(matching('later'), '暂无稍后提醒');
    case 'drafts':
      return heading('待审阅') + list(matching('pending'), '没有待审草稿') +
        (matching('rejected').length ? heading('已拒绝') + list(matching('rejected')) : '') +
        jump('open:outbox', '本地发件箱', 'send');
    case 'outbox':
      return '<p class="hint">已批准的内容仅在本地可见，没有对外发送。</p>' + list(matching('approved'), '发件箱为空');
    case 'card': case 'review': return itemDetail(c, page);
    case 'snooze':
      return `<h2>${c.title}</h2><p>选择再次提醒的时间</p><div class="group">
        ${jump('delay:15', '15 分钟后', 'clock') + jump('delay:60', '1 小时后', 'clock') + jump('delay:day', '明天上午 9 点', 'calendar')}
      </div><p class="hint">暂停和静默期间会顺延。本页使用演示时钟（UTC）。</p>`;
    case 'history':
      return heading('最近 24 小时') + timeline(events) +
        (matching('dismissed').length ? heading('已忽略') + list(matching('dismissed')) : '');
    case 'settings':
      return `<div class="lead"><span class="avatar"></span><h2>林远</h2>${observer()}</div>
        ${switches()}<div class="group">${jump('open:outbox', '本地发件箱', 'send') + jump('open:history', '活动记录', 'activity')}</div>
        <p class="hint">Proactive · 本地原型，演示时间使用 UTC。</p>`;
    case 'watches':
      return heading(`已启用 ${active()} 项`, button('open:add', icon('plus', 17) + '添加观察项', 'link')) +
        (watches.length ? watchList(watches) : empty('从添加第一个观察项开始')) + switches();
    case 'watch': return w ? watchDetail(w) : empty('该观察项已删除');
    case 'disable': case 'remove':
      return w ? `<h2>${html(w.title)}</h2><p>将清空此主题的排队信号并取消正在进行的研判。已生成的建议和草稿会保留。</p>
        ${actions(button('back', '取消', 'secondary'), button(page, page === 'remove' ? '确认删除' : '确认停用', 'primary danger'))}`
        : empty('该观察项已删除');
    case 'add': return watchForm();
    case 'policy': return policyForm();
  }
}
function render(id, focus = false) {
  const device = $('#' + id);
  const phone = id === 'phone';
  const view = current(id);
  const root = views[id].length === 1;
  const today = view.page === 'today';
  const title = view.page === 'settings' && phone ? '我的' : destinations[view.page][0];
  const back = !root || view.page === 'search';
  const main = today ? home(id, view) : `<header class="page-title">
    ${back ? round('back', 'back', '返回') : ''}<h1>${title}</h1></header>
    <div class="content">${pageBody(id, view)}</div>`;
  const tabs = phone && root ? `<nav class="tabs" aria-label="iPhone 导航">
    ${['today', 'later', 'watches', 'drafts', 'settings'].map(p => nav(id, p)).join('')}</nav>` : '';
  device.innerHTML = `<div class="screen ${today ? 'home' : ''}">
    ${phone ? phoneBar() : sidebar() + round('collapse', 'sidebar', '展开侧栏')}
    <div class="panel" tabindex="-1">${main}</div>${tabs}
    <div class="toast" role="status"></div></div>`;
  const panel = device.querySelector('.panel');
  panel.scrollTop = view.scroll || 0;
  if (focus) (panel.querySelector('input[type=search]') || panel).focus({preventScroll:true});
}
function notify(id, text) {
  const toast = $('#' + id + ' .toast');
  toast.textContent = text;
  setTimeout(() => toast.textContent = '', 2500);
}
function navigate(id, page, key, replace = false) {
  if (replace) views[id] = [];
  else current(id).scroll = $('#' + id + ' .panel').scrollTop;
  views[id].push({ page, key });
  render(id, true);
}
function back(id) {
  if (views[id].length > 1) views[id].pop();
  else if (current(id).page === 'search') views[id] = [{page:'today'}];
  render(id, true);
}
// Preserve an unfinished form or search on the other screen.
function refreshOther(id) {
  const other = id === 'mac' ? 'phone' : 'mac';
  // Search can cover a snooze picker. Drop stale pickers even below the top page.
  views[other] = views[other].filter(v =>
    v.page !== 'snooze' || actionable(cards.find(c => c.id === v.key)));
  const view = current(other);
  if (['add', 'policy', 'search'].includes(view.page)) {
    if (other === 'mac') $('#mac aside').outerHTML = sidebar();
    if (view.page === 'search') $('#' + other + ' .results').innerHTML = searchResults(view.query || '');
    return;
  }
  view.scroll = $('#' + other + ' .panel').scrollTop;
  render(other);
}
function finish(id, page, message) {
  navigate(id, page, null, true);
  refreshOther(id);
  notify(id, message);
}

function handle(id, action) {
  const [command, value, key] = action.split(':');
  const view = current(id);
  const card = cards.find(c => c.id === view.key);
  const watch = watches.find(w => w.id === view.key);
  if (['dismiss', 'draft', 'delay'].includes(command) && !actionable(card)) return back(id);
  if (['approve', 'reject'].includes(command) && card?.state !== 'pending') return back(id);
  switch (command) {
    case 'nav': return navigate(id, value, null, true);
    case 'open': return navigate(id, value, Number(key));
    case 'back': return back(id);
    case 'collapse': return $('#mac').classList.toggle('collapsed');
    case 'pause':
      policy.paused = !policy.paused;
      record(policy.paused ? '暂停研判' : '恢复研判', policy.paused ? 'pause' : 'play');
      devices.forEach(d => {
        if (!['policy', 'add', 'search'].includes(current(d).page)) render(d);
        else if (d === 'mac') $('#mac aside').outerHTML = sidebar();
      });
      notify(id, policy.paused ? '研判已暂停，继续接收信号' : '已恢复研判');
      return;
    case 'delay': {
      const tomorrow = value === 'day';
      card.due = tomorrow ? dayStart(now()) + 33 * 3600000 : now() + Number(value) * 60000;
      card.state = 'later';
      record(card.watch.title + ' · 已推迟提醒', 'clock');
      return finish(id, 'later', reminderTime(card.due) + ' 再提醒');
    }
    case 'dismiss':
      card.state = 'dismissed';
      record(card.watch.title + ' · 已忽略建议');
      return finish(id, 'today', '已忽略这条建议');
    case 'draft':
      card.state = 'pending';
      record(card.watch.title + ' · 已转为草稿', 'pen');
      return finish(id, 'drafts', '已加入草稿箱，等待审阅');
    case 'approve':
      card.state = 'approved';
      record(card.watch.title + ' · 已批准草稿');
      return finish(id, 'outbox', '已加入本地发件箱');
    case 'reject':
      card.state = 'rejected';
      record(card.watch.title + ' · 已拒绝草稿');
      return finish(id, 'drafts', '已拒绝，未加入发件箱');
    case 'enable': case 'disable': case 'remove': {
      if (command === 'remove') watches = watches.filter(w => w !== watch);
      else watch.enabled = command === 'enable';
      const verb = { enable: '启用', disable: '停用', remove: '删除' }[command];
      record(watch.title + ' · 已' + verb + '观察项', 'radar');
      return finish(id, 'watches', '已' + verb + '观察项');
    }
  }
}
function submit(id, form) {
  const data = Object.fromEntries(new FormData(form));
  const fail = message => form.querySelector('[role=alert]').textContent = message;
  if (form.dataset.form === 'policy') {
    if (Number(form.dataset.version) !== policy.version) {
      return fail('另一端已更新设置。请返回并重新打开研判设置，再确认你的修改。');
    }
    if (data.quiet && data.start === data.end) return fail('静默开始和结束时间需要不同。');
    policy = { version: policy.version + 1, paused: policy.paused, minutes: Number(data.minutes), limit: Number(data.limit),
      quiet: Boolean(data.quiet), start: Number(data.start), end: Number(data.end) };
    record('研判设置已更新', 'gear');
    back(id);
    refreshOther(id);
    return notify(id, '已保存研判设置');
  }
  const title = data.title.trim(), text = data.text.trim();
  const topic = data.source === 'custom' ? data.topic.trim() : data.source;
  if (!title || !text) return fail('请填写观察名称和提醒条件。');
  if (data.source === 'custom' && !/^external\.[a-z0-9][a-z0-9_.-]{0,54}$/.test(topic)) {
    return fail('请填写 external. 开头的主题，后接小写字母或数字，可含点、短横线和下划线。');
  }
  if (new TextEncoder().encode(text).length > 1024) return fail('提醒条件不能超过 1024 字节。');
  if (watches.some(w => w.topic === topic)) return fail('已存在相同主题的观察项。');
  if (watches.length >= 16) return fail('已达到 16 个观察项上限。');
  watches.unshift({ id: nextWatchId++, title, text, topic, enabled: true });
  record(title + ' · 已添加观察项', 'radar');
  finish(id, 'watches', '已添加观察项');
}
for (const id of devices) {
  const device = $('#' + id);
  device.addEventListener('click', e => {
    const button = e.target.closest('[data-action]');
    if (button) handle(id, button.dataset.action);
  });
  device.addEventListener('input', e => {
    if (e.target.type === 'search') {
      current(id).query = e.target.value;
      device.querySelector('.results').innerHTML = searchResults(e.target.value);
    }
  });
  device.addEventListener('change', e => {
    if (e.target.name === 'filter') {
      current(id).filter = e.target.value;
      render(id);
      device.querySelector('[name=filter]').focus({ preventScroll: true });
    }
    if (e.target.name === 'source') {
      const input = e.target.form.elements.topic;
      input.disabled = input.parentElement.hidden = e.target.value !== 'custom';
    }
    if (e.target.name === 'quiet') e.target.form.querySelector('.times').hidden = !e.target.checked;
  });
  device.addEventListener('submit', e => { e.preventDefault(); submit(id, e.target); });
}
setInterval(() => {
  const time = now();
  $('#phone .system b').textContent = clock(time);
  const hour = new Date(time).getUTCHours();
  const quiet = policy.start < policy.end ? hour >= policy.start && hour < policy.end
    : hour >= policy.start || hour < policy.end;
  if (policy.paused || (policy.quiet && quiet)) return;
  const due = matching('later').filter(c => time >= c.due);
  if (due.length) {
    for (const c of due) {
      c.state = 'open';
      record(c.watch.title + ' · 再次提醒', 'bell');
    }
    devices.forEach(refreshOther);
  }
}, 10000);

// The preview stage scales both independent windows together. At phone widths
// the iOS content uses the real viewport and leaves out the simulated hardware.
let mode;
function layout() {
  const w = innerWidth, h = innerHeight;
  const chosen = mode || (w < 720 ? 'phone' : w < 1080 ? 'mac' : 'both');
  const compact = w < 600 && chosen === 'phone';
  document.body.dataset.mode = chosen;
  document.body.classList.toggle('compact', compact);
  document.querySelectorAll('.modes button').forEach(b =>
    b.setAttribute('aria-pressed', b.dataset.mode === chosen));
  const both = chosen === 'both';
  const width = both ? 1368 : chosen === 'phone' ? 380 : 1060;
  const height = chosen === 'mac' ? 730 : 790;
  const x = (w - (w < 900 ? 32 : 80)) / width;
  const y = (h - (h < 770 ? 126 : 154)) / height;
  const scale = compact ? 1 : Math.max(both ? .74 : chosen === 'phone' ? .8 : .62, Math.min(x, y, 1.18));
  $('#pair').style.zoom = scale;
  $('#stage').style.overflow = !compact && (x < scale || y < scale) ? 'auto' : 'visible';
  if (!compact && x > scale) {
    const extra = (w - 90) / scale - width;
    $('#pair').style.setProperty('--extra', Math.max(0, Math.min(165, extra)) + 'px');
  } else $('#pair').style.setProperty('--extra', '0px');
}
function previews() {
  reset();
  devices.forEach(id => render(id));
  $('#mac').classList.remove('collapsed');
}
const info = $('#info');
$('#about').onclick = () => {
  $('#info-body').replaceChildren($('#guide').content.cloneNode(true));
  info.showModal();
};
$('#reset').onclick = () => {
  $('#info-body').innerHTML = `<h2 id="info-title">重置演示？</h2>
    <p>本页的操作将被清除，两个设备都会恢复到初始状态。</p>
    <div class="actions"><button class="secondary">取消</button><button class="primary">重置</button></div>`;
  info.querySelector('.secondary').onclick = () => info.close();
  info.querySelector('.primary').onclick = () => { previews(); info.close(); };
  info.showModal();
};
info.querySelector('.close').onclick = () => info.close();
info.onclick = e => { if (e.target === info) info.close(); };
$('#theme').onclick = () => {
  const dark = document.body.classList.toggle('dark');
  $('#theme').innerHTML = icon(dark ? 'sun' : 'moon');
  $('#theme').setAttribute('aria-pressed', dark);
};
document.querySelectorAll('.modes button').forEach(b => b.onclick = () => {
  mode = b.dataset.mode;
  layout();
  $('#stage').scrollTo(0, 0);
});
window.addEventListener('resize', layout);
document.addEventListener('keydown', e => {
  if (info.open) return;
  const id = e.target.closest('.device')?.id || (document.body.dataset.mode === 'phone' ? 'phone' : 'mac');
  if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k') {
    e.preventDefault();
    if (current(id).page !== 'search') navigate(id, 'search');
    else $('#' + id + ' input[type=search]').focus();
  }
  if (e.key === 'Escape' && (views[id].length > 1 || current(id).page === 'search')) back(id);
});
previews();
layout();

'use strict';

// The demo clock runs at wall-clock speed. "推进演示" can jump to a wake-up.
// Times are displayed in a fixed simulated calendar, independent of the host zone.
const DAY = 86400000, HOUR = DAY / 24;
const start = Date.UTC(2027, 2, 19, 9, 41);
const trip = Date.UTC(2027, 3, 2);
const meetingAt = Date.UTC(2027, 2, 22, 15);
const phoneApp = globalThis.document?.body?.dataset.app === 'phone';
const key = phoneApp ? 'mini-loop:proactive:milo-phone-v1' : 'mini-loop:proactive:milo-v2';
const dateOf = t => new Date(t);
const day = t => Math.floor(t / DAY) * DAY;
const shortTime = t => dateOf(t).toISOString().slice(11, 16);
const stamp = t => `${dateOf(t).getUTCMonth()+1} 月 ${dateOf(t).getUTCDate()} 日`;
const money = n => '¥' + n.toLocaleString('en-US');
const slot = (at, hour) => day(at) + hour * HOUR + (at - day(at) >= hour * HOUR ? DAY : 0);
const now = () => state.at + Math.max(Date.now() - state.saved, 0);
const get = id => state.tasks.find(t => t.id === id);
const active = () => state.tasks.filter(t => !t.paused && !t.done);
const when = t => {
  const offset = (day(t) - day(now())) / DAY;
  return ({'-1':'昨天', '0':'今天', '1':'明天'}[offset] || stamp(t)) + ' ' + shortTime(t);
};
let persistent = true, lastSaved;
let state = restore();

function newSession() {
  const flight = {
    id:'fare', title:'东京机票追踪', symbol:'plane', color:'sky', limit:2000,
    goal:'4 月 2 日出发，4 月 6 日返回。上海往返东京，仅查直飞，比较含税往返价。',
    created:start - 6 * DAY, next:slot(start,20), prices:[], log:[], best:1860
  };
  const prices = [2460,2380,2420,2290,2330,2260,2350,2320,2160,2210,2170,2100,1860];
  for (const [i, price] of prices.entries()) {
    const at = flight.created + Math.floor(i / 2)*DAY + (i%2 ? 10*HOUR+19*60000 : 0);
    flight.prices.push({at,price});
    flight.log.unshift({at, text: i === prices.length-1 ? '低于提醒价，已更新待选行程' : `直飞最低 ${money(price)}，未达到提醒条件`, quiet: i !== prices.length-1});
  }
  flight.log.push({at:flight.created, text:'开始追踪上海往返东京的直飞航班'});
  const meeting = {
    id:'meeting', title:'设计评审准备', symbol:'calendar', color:'lilac',
    goal:'周一下午 3 点评审新版首页，会前帮我整理分歧和需要拍板的事。', created:start-DAY,
    next:meetingAt - HOUR, log:[{at:day(start)+9*HOUR, text:'已对照两版设计稿，整理出 2 个待定问题'}]
  };
  const brief = {
    id:'brief', title:'AI 产品晨报', symbol:'news', color:'mint', hour:8,
    goal:'整理值得关注的 AI 产品变化，更新到晨报。', created:start-9*DAY,
    next:slot(start,8), log:[{at:day(start)+8*HOUR, text:'今天的晨报已整理到成果库'}]
  };
  return {
    at:start, saved:Date.now(), serial:4, focus:'fare', tasks:[flight,meeting,brief],
    messages:[
      {task:'fare', at:flight.created, user:true, text:'帮我盯一下 4 月 2 日到 6 日上海往返东京的机票，直飞含税低于 2,000 元就告诉我。'},
      {task:'fare', at:start, kind:'fare', price:1860, limit:2000, proactive:true,
        text:'盯了 6 天，东京直飞终于降到 1,860 元了！比昨晚便宜 240 元，去程是你喜欢的上午航班。'}
    ],
    docs:[{id:'trip',task:'fare',title:'东京往返 · 待选行程',at:start,price:1860},
      {id:'agenda',task:'meeting',title:'首页设计评审提纲',at:day(start)+9*HOUR},
      {id:'daily',task:'brief',title:'AI 产品晨报',at:day(start)+8*HOUR}],
    memories:['坐飞机尽量选上午出发、晚上回程。','旅行时每天最多安排两个主要景点。','晨报里优先关注 AI 助理和设计工具。'],
    outbox:[], muted:false, dark:false
  };
}

function restore() {
  try {
    lastSaved = localStorage.getItem(key);
    const saved = JSON.parse(lastSaved);
    if (saved?.tasks?.some(t => t.id === saved.focus)) return saved;
  } catch { persistent = false; }
  return newSession();
}
// Refresh stale preview tabs rather than writing their older snapshot back.
function syncTab() {
  if (!persistent) return false;
  try {
    const stored = localStorage.getItem(key);
    if (stored === lastSaved) return false;
    state = restore();
    queueMicrotask(() => window.dispatchEvent(new Event('session-restored')));
    return true;
  } catch { persistent = false; return false; }
}
function save() {
  if (syncTab()) return;
  try {
    const next = JSON.stringify(state);
    if (next !== lastSaved) localStorage.setItem(key, next);
    lastSaved = next;
    persistent = true;
  } catch { persistent = false; }
}
function log(t, text, quiet = false, at = now()) {
  t.log.unshift({at, text, quiet});
  t.log.length = Math.min(t.log.length, 120);
}
function say(t, text, extra = {}) {
  state.messages.push({task:t.id, at:now(), text, ...extra});
}
function updateDoc(id, props) {
  const doc = state.docs.find(d => d.id === id);
  if (doc) Object.assign(doc, props);
  else state.docs.push({id, ...props});
}
function rule(t) {
  if (t.id === 'fare') return `每天 09:41 和 20:00 查询，低于 ${money(t.limit)} 后只提醒更低价。`;
  if (t.id === 'meeting') return '会前一小时确认议程，等你决定是否保留草稿。';
  return `每天 ${String(t.hour).padStart(2,'0')}:00 检查${t.id === 'brief' ? '并更新晨报' : '你补充的线索'}。`;
}
function nextRun(t, at) {
  if (t.id === 'fare') return Math.min(slot(at, 9+41/60), slot(at, 20), trip);
  return slot(at,t.hour ?? 14);
}
function changeLimit(t, n) {
  if (n === t.limit || t.done) return;
  t.limit = n;
  t.best = null;
  log(t, '提醒价已改为低于 ' + money(n));
  say(t, `好，以后只在含税直飞往返低于 ${money(n)} 时告诉你。${t.paused ? '任务仍处于暂停状态。' : '下次检查在' + when(t.next) + '。'}`);
}
function setPaused(t, pause) {
  if (t.done || Boolean(t.paused) === pause) return;
  t.paused = pause;
  if (!pause && !t.waiting && t.next <= now()) t.next = now();
  log(t, pause ? '按你的要求暂停跟进' : '已恢复原来的跟进条件');
}
function finish(t, result) {
  t.done = true;
  t.paused = false;
  t.next = null;
  t.waiting = false;
  log(t,result);
}
function propose(t, text, extra, at) {
  if (state.muted || t.muted) return false;
  say(t,text,{at, proactive:true, ...extra});
  return true;
}
function checkFare(t, at) {
  const samples = [1930, 1660, 1680, 1590, 1870, 1730, 1620, 1550];
  const price = samples[(t.prices.length - 13) % samples.length];
  t.prices.push({at,price});
  const hit = price < t.limit && (!t.best || price < t.best);
  if (!hit) {
    log(t, `直飞最低 ${money(price)}，${price < t.limit ? '没有更低价' : '未低于 ' + money(t.limit)}`, true, at);
    return;
  }
  t.best = price;
  updateDoc('trip',{at,price});
  const posted = propose(t, `东京往返降到了 ${money(price)}，低于你设的 ${money(t.limit)}。我已把新价格放进待选行程。`,
    {kind:'fare',price,limit:t.limit}, at);
  log(t, `发现 ${money(price)} 的直飞往返，已更新待选行程`, !posted, at);
}

// One due check per task per wake. After a long absence we never invent
// intermediate prices or replay every missed reminder.
function check(t, at, manual = false) {
  if (t.paused || t.done || t.waiting) return;
  if (t.id === 'fare' && at >= trip) {
    finish(t,'已到出发日，停止查价');
    return;
  }
  t.next = nextRun(t, at);
  if (t.id === 'fare') return checkFare(t, at);
  if (t.id === 'meeting') {
    if (at >= meetingAt) {
      finish(t,'会议时间已过，保留原提纲供回顾');
      return;
    }
    t.waiting = true;
    t.next = null;
    const posted = propose(t, '评审提纲整理好了。首页方案还差一个决定，想先讨论信息层级，还是先定视觉方向？', {kind:'choice'}, at);
    log(t,'已准备好提纲，等你确定先讨论什么', !posted, at);
    return;
  }
  if (t.id === 'brief') {
    const daily = state.docs.find(d=>d.id==='daily');
    if (manual && day(daily.at) === day(at)) return log(t,'晨报今天已更新，无新材料',true,at);
    updateDoc('daily',{at});
    const posted = propose(t, '晨报已更新。我选了一条值得细看的设计变化，放在了摘要最前面。',{kind:'daily'},at);
    log(t,'已整理晨报，更新至成果库', !posted, at);
    return;
  }
  if (t.clue) {
    const posted = propose(t, `「${t.title}」有了新线索。${t.clue}。还需要继续跟进吗？`,{kind:'clue'},at);
    log(t, '已记下新线索 · ' + t.clue, !posted, at);
    t.clue = '';
  } else log(t,'没有新的本地线索，继续等待',true,at);
}
function wake(at = now(), jump = false) {
  if (jump) {
    state.at = at;
    state.saved = Date.now();
  }
  const meeting = get('meeting');
  const expired = !meeting.done && meeting.waiting && at >= meetingAt;
  if (expired) {
    delete meeting.draft;
    finish(meeting,'已过开会时间，待处理请求已失效，提纲仍可回顾');
    propose(meeting,'这场评审已经开始，我撤下了待确认的问题。提纲仍在成果库。',{},at);
  }
  const due = active().filter(t => t.next && t.next <= at).sort((a,b) => a.next-b.next);
  for (const t of due) check(t,at);
  if (expired) due.push(meeting);
  if (jump || due.length) save();
  return due;
}
function startTask(goal,hour,title,proposal) {
  const t = {
    id:'task'+state.serial++, title:title || goal.slice(0,18), goal, hour, created:now(),
    next:slot(now(),hour),log:[],symbol:'flag',color:'peach'
  };
  state.tasks.push(t);
  log(t,'已确认长期跟进，等待本地线索');
  if (proposal && state.messages[proposal-1]?.text === goal) {
    state.messages[proposal-1].task = t.id;
    state.messages[proposal].task = t.id;
  } else {
    say(t,goal,{user:true});
  }
  say(t,`我会每天 ${shortTime(t.next)} 查看「${t.title}」的新线索。原型只检查你在任务中补充的内容，没有新线索就不打扰你。`,{kind:'custom'});
  return t;
}
function makeDraft(t, choice) {
  if (!t.waiting || t.done || t.draft) return;
  t.draft = '大家好，今天的首页评审先讨论' + choice + '，再核对待定项。请大家准备好各自的方案和理由。';
  say(t, '先讨论' + choice, {user:true});
  say(t, '开场说明拟好了，等你审阅。',{kind:'draft'});
  log(t, '已按你的回答生成待审草稿');
}
function reviewDraft(t, approve) {
  if (!t.draft || t.done) return;
  if (approve) state.outbox.push(t.draft);
  const result = approve ? '草稿已加入本地发件箱，没有对外发送。' : '已放弃这份草稿，评审提纲仍在成果库。';
  finish(t,result);
  say(t,result);
}
wake();
save();

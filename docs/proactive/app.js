'use strict';

const $ = s => document.querySelector(s);
const esc = value => String(value).replace(/[<>&"']/g, x => ({
  '<':'&lt;','>':'&gt;','&':'&amp;','"':'&quot;',"'":'&#39;'
})[x]);
const sheet = $('#sheet');
const side = phoneApp ? {phone:{}} : {mac:{},phone:{}};
const sections = {
  chat:['chat','主对话'], tasks:['layers','跟进任务'], files:['folder','成果库'], memories:['memory','记忆'],
  activity:['activity','活动记录']
};
let mode, hiddenNav = false, hiddenRail = false, toastTimer, modalDevice;
const milo = '<img src="milo.webp" class="milo" alt="Milo">';
const title = t => esc(t.title);
function running(t) {
  if (t.done) return '已结束';
  if (t.paused) return '已暂停';
  if (t.waiting) return t.draft ? '等你审阅' : '等你回答';
  return t.muted || state.muted ? '静默跟进' : '跟进中';
}
const btn = (act, label, cls='') => `<button type="button" data-act="${act}" class="${cls}">${label}</button>`;
const tool = (act,pic,name) => `<button type="button" class="tool" data-act="${act}" aria-label="${name}" title="${name}">${icon(pic)}</button>`;
const sign = t => `<span class="sign ${t.color}">${icon(t.symbol)}</span>`;
const small = text => `<small>${text}</small>`;
const actions = (...buttons) => `<div class="actions">${buttons.join('')}</div>`;
const caption = (text,extra='') => `<div class="caption"><h3>${text}</h3>${extra}</div>`;
const tag = t => `<span class="tag ${t.paused || t.done ? 'off' : t.waiting ? 'needs' : ''}">${running(t)}</span>`;
function toast(message) {
  clearTimeout(toastTimer);
  $('#toast').textContent = message;
  toastTimer = setTimeout(() => $('#toast').textContent = '',3400);
}
function row(act, label, text, mark='', end=icon('next',16)) {
  return btn(act,`${mark}<span class="rowtext"><b>${label}</b>${small(text)}</span>${end}`,'row');
}
function sidebar(id) {
  const s = side[id];
  const mobile = id === 'phone';
  return `<aside class="sidebar">
    <div class="controls">${mobile ? '<b>Proactive</b>' : '<i class="traffic"></i>'}
    ${phoneApp ? tool('guide','help','使用指南') : ''}
    ${tool('nav',mobile?'close':'sidebar',mobile?'关闭菜单':'收起侧栏')}</div>
    ${btn('page:activity', `${milo}<strong>Milo</strong>
      <small><i class="dot"></i>${active().length ? '正在跟进 '+active().length+' 件事' : '随时待命'} ${icon('next',13)}</small>`,'identity')}
    <nav>${Object.entries(sections).map(([key,[symbol,label]]) =>
      btn('page:'+key,icon(symbol,19)+label + (key==='tasks'?`<span class="badge">${active().length}</span>`:''),
        s.page === key && !s.thread ? 'selected' : '')).join('')}</nav>
    <div class="threads">
      ${caption('进行中',tool('new','plus','新建跟进任务'))}
      ${state.tasks.filter(t=>!t.done).map(t=>btn('thread:'+t.id,icon(t.symbol,17) +
        `<span>${title(t)}</span>${t.paused ? icon('pause',12) : t.waiting ? '<i class="notice"></i>' : ''}`,
        s.thread===t.id?'selected':'')).join('') || small('暂无进行中的任务')}
    </div>
    ${btn('settings','<span class="person">林</span>林远'+icon('gear',18),'profile')}
  </aside>`;
}
function statusBar() {
  return `<div class="status-bar" aria-hidden="true"><b>${shortTime(now())}</b>
    <svg width="67" height="14" viewBox="0 0 68 14" fill="currentColor">
      <path d="M0 9h3v4H0zM5 7h3v6H5zM10 4h3v9h-3zM15 1h3v12h-3zM22 4Q30-3 38 4l-2 2q-6-5-12 0zm3 3q5-4 10 0l-2 2q-3-2.3-6 0zm3 3q2-2 4 0l-2 3Z"/>
      <rect x="42" y="1" width="23" height="12" rx="3" fill="none" stroke="currentColor" opacity=".55"/>
      <rect x="44" y="3" width="19" height="8" rx="1.5"/><path d="M66 5q4 2 0 5Z"/>
    </svg></div>`;
}
function deviceBar(id,s,t) {
  const mobile=id==='phone';
  return `<header class="toolbar">
    ${mobile || hiddenNav ? tool('nav','sidebar','展开菜单') : ''}
    ${s.thread ? tool('page:chat','back','回到主对话') : ''}
    ${mobile && !s.thread && s.page==='chat' ? btn('page:activity', milo + `<span><b>Milo</b>${small('<i class="dot"></i>'+ (active().length?'跟进 '+active().length+' 件事':'随时待命'))}</span>`,'compact-name')
      : `<h2>${s.thread ? title(t) : sections[s.page][1]}</h2>`}
    <div class="tools">${tool('search','search','搜索')}
    ${s.page==='chat' ? tool('rail','panel','跟进详情') : phoneApp ? tool('simulate','skip','推进演示') : ''}
    </div>
  </header>`;
}
function fareCard(m, index) {
  return `<article class="fare">
    <button type="button" data-act="flight:${index}" class="cover">
      <strong>上海 ${icon('switch',24)} 东京</strong>
      <span>4 月 2 日 — 4 月 6 日  ·  直飞往返</span>
    </button>
    <div class="fare-price">
      <div><div class="rate"><b>${money(m.price)}</b><small> / 人</small></div>
      <span>${icon('price',15)} 低于预算 ${money(m.limit-m.price)}</span></div>
      ${btn('flight:'+index,'查看航班 '+icon('forward',16),'primary')}
    </div></article>`;
}
function options(m, index, t) {
  if (m.kind==='fare') {
    const last = state.messages.findLast(x=>x.task==='fare' && x.kind==='fare') === m;
    const live = last && !t.done && !t.paused && m.limit===t.limit && t.prices.at(-1).price===m.price;
    return fareCard(m,index) + (live ?
      `<div class="choices">${btn('plan','帮我排个行程') + btn('lower','等到 '+money(Math.max(100,m.limit-300))+' 再说') + btn('compare','看看价格走势')}</div>` :
      btn('detail:fare','当时的报价 · 查看最新进展 '+icon('next',13),'meta-link'));
  }
  if (m.kind==='choice' && t.waiting && !t.draft && !t.paused) {
    return actions(btn('answer:信息层级','信息层级','primary'),btn('answer:视觉方向','视觉方向','plain'));
  }
  if (m.kind==='draft') return row('detail:meeting','评审开场说明',t.done?'查看结果':'审阅草稿',icon('pen'));
  if (m.kind==='daily') return row('doc:daily','打开晨报','查看最新一期',icon('news'));
  if (m.kind==='trip') return row('doc:trip','东京五日行程','打开行程和最新票价',icon('plane'));
  if (m.kind==='custom' || m.kind==='clue') return row('detail:'+t.id,title(t),esc(t.log[0].text),sign(t));
  if (m.kind==='suggest' && !m.responded) {
    return actions(btn('suggest:'+index,'确认跟进','primary'),btn('decline:'+index,'暂时不用','plain'));
  }
  return '';
}
function conversation(s) {
  const t = get(s.thread || s.focus);
  const messages = state.messages.map((m,i)=>({m,i})).filter(({m})=>!s.thread || m.task===s.thread);
  let prev;
  const chat = messages.map(({m,i})=>{
    const target = get(m.task);
    const time = !prev || m.at - prev.at > HOUR*3 || day(prev.at)!==day(m.at)
      ? `<div class="date">${when(m.at)}</div>` : '';
    prev=m;
    if (m.user) return time + `<div class="user"><p>${esc(m.text)}</p>${options(m,i,target)}</div>`;
    return `${time}<article class="message">
      ${btn('page:activity',milo,'by')}
      <div><div class="author">Milo
        ${m.proactive ? `<span class="update">${icon('spark',13)} 主动更新</span>` : ''}
        ${btn('detail:'+target.id, title(target)+icon('next',12),'source')}</div>
        <p>${esc(m.text)}</p>${options(m,i,target)}
      </div>
    </article>`;
  }).join('');
  if (s.thread && !messages.length) return `<article class="message">${milo}<div>
    <div class="author">Milo</div><p>${esc(t.goal)}</p><p>${esc(t.log[0].text)}。</p>
    ${row('doc:'+(t.id==='brief'?'daily':'agenda'),t.id==='brief'?'打开晨报':'查看评审提纲',running(t),sign(t))}</div></article>`;
  return chat;
}
function composer(s,id) {
  const draft=phoneApp ? phoneDrafts[s.thread || 'main'] : s.input;
  return `<form class="compose">
    ${tool('add','plus','添加任务或记忆')}
    <textarea aria-label="给 Milo 发消息" maxlength="640" rows="1"
      placeholder="${s.thread?'在这件事上继续聊…':id==='phone'?'给 Milo 发消息…':'给 Milo 发消息，或交代一件事…'}">${esc(draft||'')}</textarea>
    <button class="submit" title="发送" aria-label="发送">${icon('arrow')}</button>
  </form>`;
}
function graph(t, uid) {
  const data = t.prices.slice(-14);
  const values = data.map(n=>n.price);
  const diff = values.at(-1)-values[0];
  const low = Math.min(...values)-60, range = Math.max(...values)-low+60;
  const xy=values.map((v,i)=>[5+i*248/(data.length-1),80-(v-low)*76/range]);
  const line=xy.map(([x,y],i)=>i?`L${x} ${y}`:`M${x} ${y}`).join(' ');
  const [x,y]=xy.at(-1);
  const ref = `tint${uid}`;
  return `<div class="chart">
    <div>票价走势 <strong>${icon('price',16)} ${diff>0?'+':'−'}${money(Math.abs(diff))}</strong></div>
    <svg role="img" aria-label="最近票价从${money(values[0])}变为${money(values.at(-1))}" viewBox="0 0 258 86" preserveAspectRatio="none">
      <defs><linearGradient id="${ref}" x2="0" y2="1"><stop stop-color="currentColor" stop-opacity=".22"/><stop offset="1" stop-color="currentColor" stop-opacity=".01"/></linearGradient></defs>
      <path stroke="var(--line)" stroke-dasharray="3 4" d="M5 22h248M5 51h248M5 80h248" />
      <path d="${line}V84H5Z" fill="url(#${ref})"/>
      <path d="${line}" stroke="currentColor" stroke-width="2" stroke-linejoin="round" fill="none"/>
      <circle cx="${x}" cy="${y}" r="5" fill="currentColor" stroke="var(--surface)" stroke-width="2"/>
    </svg>
    <div class="axis">${small(stamp(data[0].at))}${small(stamp(data.at(-1).at))}</div>
  </div>`;
}
function timeline(t, entries=t.log) {
  return `<ol class="timeline">${entries.map((e,i)=>`<li class="${e.quiet?'quiet':''}">
    <span>${!i && !e.quiet ? icon('spark',14) : e.quiet ? icon('moon',13) : icon('check',13)}</span>
    <div><time>${when(e.at)}</time><p>${esc(e.text)}</p></div>
  </li>`).join('')}</ol>`;
}
function rail(t,id) {
  const flight=t.id==='fare';
  const elapsed=Math.floor((now()-t.created)/DAY);
  return `<aside class="rail">
    <header class="toolbar"><h2>跟进详情</h2>${tool('rail','close','收起详情')}</header>
    <div class="rail-body">
      ${btn('detail:'+t.id,sign(t)+`<span><b>${title(t)}</b>${small(running(t)+(t.done?'':elapsed?' · 已跟进 '+elapsed+' 天':' · 今天开始'))}</span>`+icon('next',16),'task-title')}
      ${flight ? btn('compare',graph(t,id),'chart-button') : `<p class="muted">${esc(t.goal)}</p>`}
      ${caption('跟进记录',btn('log:'+t.id,'全部 '+icon('next',12),'text-btn'))}
      ${timeline(t,t.log.slice(0,3))}
      ${btn('page:memories',icon('memory',17)+' 查看记忆'+icon('next',13),'memory-link')}
    </div>
    <div class="next-check">
      ${t.done ? btn('detail:'+t.id,'查看结果','plain') : `<div>${small(t.paused?'暂停中':t.waiting?'需要你的决定':'下次检查')}
        ${btn(t.paused || t.waiting ? 'detail:'+t.id:'simulate', t.paused?'已保留跟进条件':t.waiting?'查看问题':when(t.next), 'next-time')}</div>
        ${tool('pause:'+t.id,t.paused?'play':'pause',t.paused?'恢复跟进':'暂停跟进')}`}
    </div>
  </aside>`;
}

function listPage(page) {
  if (page==='tasks') {
    const open = state.tasks.filter(t=>!t.done), closed=state.tasks.filter(t=>t.done);
    const item = t => row('detail:'+t.id,title(t),esc(t.log[0].text),sign(t),tag(t));
    return caption('长期跟进',btn('new',icon('plus',17)+' 新建','plain')) +
      open.map(item).join('') + (closed.length?caption('已结束')+closed.map(item).join(''):'');
  }
  if (page==='memories') return caption('Milo 记得的事',btn('memory:new',icon('plus',17)+' 添加','plain')) +
    `<p>把旅行偏好改成「旅行时每天只安排一个景点」，再打开东京行程看看变化。单次机票预算只用于这次任务。</p>`+
    state.memories.map((m,i)=>row('memory:'+i,esc(m),'你确认的偏好',icon('memory'),icon('pen',17))).join('');
  if (page==='files') {
    return caption('近期成果') + state.docs.slice().sort((a,b)=>b.at-a.at).map(d=>
      row('doc:'+d.id,d.title,when(d.at)+' 更新',sign(get(d.task)))).join('') +
      caption('本地发件箱') + (state.outbox.map(m=>`<blockquote>${esc(m)}${small('仅本地可见 · 未发送')}</blockquote>`).join('')||small('暂无已批准的草稿'));
  }
  const entries = state.tasks.flatMap(t=>t.log.map(e=>({...e,task:t}))).sort((a,b)=>b.at-a.at);
  return caption('最近活动',btn('settings','通知设置','text-btn'))+entries.map(e=>
    row('log:'+e.task.id,esc(e.text),title(e.task)+' · '+when(e.at)+(e.quiet?' · 静默':''),icon(e.quiet?'moon':'activity',18))).join('');
}
function render(id, bottom=false) {
  const container=$('#'+id), s=side[id], t=get(s.thread || s.focus);
  const old=container.querySelector('.stream');
  const top=old?.scrollTop;
  const follow=!old || old.scrollHeight - old.clientHeight - top < 45;
  const focus=container.contains(document.activeElement) && document.activeElement.matches('textarea');
  const chat=s.page==='chat';
  const withPanel=chat && id==='mac' && !hiddenRail;
  const drawer=s.drawer ? btn('nav',phoneApp?'收起菜单':'','veil')+sidebar(id) : '';
  const navigation=id==='mac' ? (hiddenNav?'':sidebar(id)) : (phoneApp?'':statusBar()) + drawer;
  container.classList.toggle('drawer',Boolean(s.drawer));
  container.innerHTML=`<div class="window">
    ${navigation}
    <div class="center"${phoneApp && s.drawer ? ' inert' : ''}>${deviceBar(id,s,t)}
      <div class="stream"><div class="${chat?'chat':'listing'}">${chat?conversation(s):listPage(s.page)}</div></div>
      ${phoneApp && chat ? phoneSchedule(s.thread) : ''}
      ${chat?composer(s,id):''}
    </div>
    ${withPanel?rail(t,id):''}</div>`;
  if (phoneApp && chat) fitComposer();
  const stream=container.querySelector('.stream');
  stream.scrollTop = (bottom || follow) && chat ? stream.scrollHeight : top || 0;
  if (focus) container.querySelector('textarea')?.focus({preventScroll:true});
}
function refresh(bottom=false) {
  document.body.classList.toggle('dark',state.dark);
  if (phoneApp) $('meta[name=theme-color]').content=state.dark?'#222321':'#ffffff';
  else $('[data-act=theme]').innerHTML=icon(state.dark?'sun':'moon',18);
  for (const id in side) render(id,bottom);
}
function resetViews() {
  for (const id in side) side[id]={page:'chat',input:'',focus:state.focus};
  hiddenNav=hiddenRail=false;
  refresh(true);
}
function goto(id,page,thread) {
  Object.assign(side[id],{page,thread,drawer:false});
  if(thread) side[id].focus=state.focus=thread;
  render(id,true);
  if (page!=='chat') $('#'+id+' .stream').scrollTop=0;
}
function show(id,name,content,kind='') {
  modalDevice=id;
  sheet.className=kind;
  sheet.innerHTML=`<header><h2 id="sheet-title">${esc(name)}</h2>${tool('close','close','关闭')}</header>
    <div class="inside">${content}</div>`;
  if(!sheet.open) sheet.showModal();
  sheet.querySelector('.inside').scrollTop=0;
  sheet.querySelector('input[type=search]')?.focus();
}
function searchHits(value) {
  const has=s=>s.toLowerCase().includes(value.trim().toLowerCase());
  const all=[
    ...state.tasks.filter(t=>has(t.title+t.goal)).map(t=>row('detail:'+t.id,title(t),running(t),sign(t))),
    ...state.docs.filter(d=>has(d.title)).map(d=>row('doc:'+d.id,d.title,'成果库',icon('note'))),
    ...state.messages.filter(m=>has(m.text)).map(m=>row('thread:'+m.task,esc(m.text),when(m.at),icon('chat'))),
    ...state.memories.flatMap((m,i)=>has(m)?[row('memory:'+i,esc(m),'记忆',icon('memory'))]:[])
  ];
  return all.join('') || small('没有找到相关内容');
}
function taskSheet(t) {
  const flight=t.id==='fare';
  const latest=esc(t.log[0].text);
  let controls='';
  if (!t.done && !t.paused) {
    if (flight) controls=actions(btn('budget','修改提醒价','primary'),btn('doc:trip','查看行程','plain'));
    if (t.id==='meeting' && t.waiting) controls=t.draft?
      `<blockquote>${esc(t.draft)}</blockquote><p>批准只会存入本地发件箱，不会对外发送。</p>${actions(btn('approve','批准加入本地发件箱','primary'),btn('reject','放弃草稿','plain'))}`:
      `<p>先讨论哪个问题？</p>${actions(btn('answer:信息层级','信息层级','primary'),btn('answer:视觉方向','视觉方向','plain'))}`;
    if (t.id.startsWith('task')) controls=actions(btn('clue:'+t.id,'补充线索','primary'),btn('edit:'+t.id,'调整任务','plain'));
    if (t.id==='brief') controls=actions(btn('doc:daily','打开晨报','primary'),btn('edit:brief','调整时间','plain'));
    if (t.id==='meeting' && !t.waiting) controls=actions(btn('doc:agenda','查看提纲','plain'));
  }
  return `<div class="line">${tag(t)}${small('开始于 '+stamp(t.created))}</div>
    <p>${esc(t.goal)}</p>${!t.done?small(esc(rule(t))):''}
    <blockquote>${latest}</blockquote>${controls}
    ${!t.done && !t.paused && !t.waiting ? row('check:'+t.id,'立即检查','下次检查 · '+when(t.next),icon('reset')):''}
    ${row('thread:'+t.id,'继续聊这件事','查看和这件事有关的消息',icon('chat'))}
    ${row('log:'+t.id,'跟进记录',t.log.length+' 条活动',icon('history'))}
    ${t.done?'':actions(btn('pause:'+t.id,t.paused?'恢复跟进':'暂停跟进','plain'),
      btn('mute:'+t.id,t.muted?'开启提醒':'仅静音','plain'),btn('end:'+t.id,'结束跟进','plain danger'))}`;
}
function flightSheet(price, at, itineraryOnly=false) {
  const t=get('fare');
  return `<div class="flight-banner"></div><div class="line"><h3>上海 ⇄ 东京</h3><b>${money(price)} / 人</b></div>
    ${small(when(at)+' · 模拟含税报价 · 无预订')}
    <div class="route">${small('4 月 2 日 · 去程 · 当地时间')}<b>上海浦东 09:10 ${icon('forward',16)} 东京羽田 13:05</b></div>
    <div class="route">${small('4 月 6 日 · 回程 · 当地时间')}<b>东京羽田 18:25 ${icon('forward',16)} 上海浦东 20:40</b></div>
    ${itineraryOnly?'':actions(btn('plan','查看五日行程','primary'),!t.done?btn('budget','调整提醒价','plain'):'')+
      row('compare','对比历史价格','最新报价 '+money(t.prices.at(-1).price),icon('price'))}`;
}
// Only this explicit preference has a rule in the travel example.
function itinerary() {
  const pace=state.memories.findLast(m=>/每天.*(景点|景区)/.test(m));
  if (pace && /每天.*[一1]个/.test(pace)) return [
    '羽田机场抵达，入住浅草，下午留给休息。',
    '上野公园赏樱，下午自由活动。',
    '在新宿御苑慢慢逛，今天不换区。',
    '傍晚去目黑川看夜樱，白天自由活动。',
    '上午整理行李，下午前往羽田机场。'
  ];
  return [
    '抵达羽田，入住浅草。傍晚沿隅田川散步。',
    '上午逛上野公园，下午去谷中银座。',
    '新宿御苑赏樱，晚上在神乐坂吃饭。',
    '上午去代官山，傍晚看目黑川夜樱。',
    '筑地吃早午餐，下午留足去羽田机场的时间。'
  ];
}
const briefs=[
  ['Muse','把长期目标和进展放在一起查看，用户能在对话里继续改计划。','https://muse.ai/blog/how-we-designed-muse'],
  ['dot','从助手头像进入活动，能看到单项任务的时间线。','https://help.openai.com/en/articles/20001530-getting-started-with-your-dot'],
  ['Claude Duet','晨间简报会把已起草的内容和需要决定的事一起带回来。','https://support.claude.com/en/articles/17631495-get-started-with-claude-duet'],
  ['Grok Bot','先建议一条例程，交给用户决定是否启用。','https://docs.grok.com/grok-bot/initiative']
];
function docSheet(d) {
  const t=get(d.task);
  let content='';
  if (d.id==='trip') {
    content=flightSheet(d.price,d.at,true)+caption('五日安排')+
      itinerary().map((item,i)=>`<p><b>4 月 ${i+2} 日</b>　${item}</p>`).join('')+
      actions(btn('export','导出行程','plain'),btn('compare','查看价格走势','plain'));
  } else if(d.id==='daily') {
    const i = Math.abs((day(d.at)-day(start))/DAY)%briefs.length;
    const item=briefs[i];
    content=`${small(stamp(d.at)+' · 选自原型研究材料')}
      <h3>今天值得试试的交互</h3><p><b>${item[0]}</b>　${item[1]}</p>
      <a href="${item[2]}" target="_blank" rel="noreferrer">阅读官方说明 ↗</a>
      ${caption('今天需要你决定的事')}
      ${state.tasks.filter(t=>t.waiting&&!t.done).map(t=>row('detail:'+t.id,title(t),esc(t.log[0].text),sign(t))).join('') || small('当前没有待回答的问题。')}`;
  } else content=`${small('3 月 22 日 15:00 · 预计 30 分钟')}<h3>新版首页评审</h3>
    <p>目标 · 确定首页第一屏的内容顺序，选出一版进入可用性测试。</p>
    <blockquote>方案 A 先展示最近项目。方案 B 先展示待确认的变更，最近项目下移一行。</blockquote>
    <p>01　信息层级。回访用户最常做的事是哪一项？</p>
    <p>02　视觉方向。两种强调色能否清楚地标出下一步？</p>
    <p>结束前请确认测试负责人和回看日期。</p>`;
  const memories=state.memories.filter(x=>d.id==='trip'?/飞|行程|旅|景点|出发|东京/.test(x):d.id==='daily'?/晨报|AI/.test(x):/评审|设计/.test(x));
  return content+(memories.length?`<blockquote>${small('相关记忆') + memories.map(esc).join('<br>')}</blockquote>`:'')+
    row('detail:'+t.id,title(t),running(t),sign(t));
}
function form(kind,fields,submit) {
  return `<form data-form="${kind}">${fields}<p role="alert"></p><button class="primary">${submit}</button></form>`;
}
function taskForm(text='', t) {
  const h = text.match(/(?:每天|上午|早上|下午|晚上|\s)?(\d{1,2})(?:点|[:：]00)/);
  const hour = h ? (Number(h[1]) + (/下午|晚上/.test(text) && Number(h[1])<12 ? 12 : 0))%24 : 9;
  return form(t?'edit:'+t.id:'new', `<label>任务名称<input name="title" maxlength="38" value="${esc(t?.title||text.slice(0,18))}" placeholder="例如，跟进客户验收"></label>
    <label>跟进目标<textarea name="goal" maxlength="640" required rows="3" placeholder="你希望我留意什么变化？">${esc(t?.goal||text)}</textarea></label>
    <label>每天几点检查（0–23 时）<input type="number" min="0" max="23" name="hour" required value="${t?.hour??hour}"></label>
    ${small(t?.id==='brief'?'到点后轮换已准备的研究材料。':'只检查你补充的模拟线索，不会访问邮箱或联网。没有变化时保持安静。')}`,t?'保存修改':'确认跟进');
}
function memoryForm(i,text='') {
  return form('memory:'+i, `<label>希望 Milo 记住什么？<textarea required rows="3" name="memory" maxlength="180">${esc(text||state.memories[i]||'')}</textarea></label>`,'保存记忆')+
    (i!=='new'?btn('forget:'+i,'删除记忆','text-btn danger'):'');
}
function scheduled() {
  return active().filter(t=>t.next).sort((a,b)=>a.next-b.next);
}
function simulation() {
  const pending=scheduled();
  return `<p>现在是 <b>${stamp(now())} ${shortTime(now())}</b>。选择要跳到的检查时间，其他到期任务也会补查一次。</p>
    ${pending.map(t=>row('jump:'+t.id,title(t),when(t.next),sign(t))).join('')||small('没有已安排的检查。')}
    <blockquote>票价和事件均为本地样例。无新进展时，Milo 只在活动记录里留下一笔。</blockquote>
    ${phoneApp ? row('guide','使用指南','添加到主屏幕与接续任务',icon('help')) : ''}`;
}

function openSheet(id, action, param) {
  const t=get(param);
  const display=(name,content,cls)=>show(id,name,content,cls);
  switch(action) {
    case 'simulate': return display('推进演示',simulation());
    case 'guide': return display('关于这个原型',`<div class="about">${milo}<h3>Proactive · Milo</h3></div>
      <p>试着在主对话中说「降到 1700 再提醒我」，再点两次「推进演示」里的东京机票追踪。第一次查价会安静地记下结果，第二次会带着更低的价格来找你。</p>
      <p>也可以交代新任务，在任务详情补充一条模拟线索。点头像查看历史。${phoneApp ? '' : '切换设备或刷新后，可以接着处理。'}</p>
      ${phoneApp ? phoneGuide() : ''}
      <p>此页用预设规则和样例数据演示。${persistent?'操作保存在当前浏览器。':'本地保存不可用，仅保留本页操作。'}关闭后停止运行，重开时模拟一次到期补查。没有接入模型、实时票价或系统通知，也不会预订或发信。</p>
      ${row('settings','演示设置','通知与数据管理',icon('gear'))}
      ${btn('reset','重置演示','plain danger')}`);
    case 'settings': return display('设置',
      row('muteall',state.muted?'重新开启主动消息':'静音所有主动消息','静音后仍会检查，结果可在活动和成果库查看',icon(state.muted?'bell':'mute'))+
      row('theme','切换外观',state.dark?'深色':'浅色',icon('moon'))+
      row('guide','设计说明','如何推进时间和接续任务',icon('help'))+
      row('reset','重置演示',persistent?'当前浏览器保存了演示数据':'浏览器存储不可用',icon('reset')));
    case 'reset': return display('重置演示？','<p>这会清除本原型保存的对话、任务、记忆与成果，恢复初始案例。</p>'+
      actions(btn('close','取消','plain'),btn('confirmreset','重置演示','primary')));
    case 'search': return display('搜索',`<input type="search" aria-label="搜索全部" placeholder="搜索对话、任务、成果或记忆"><div id="hits">${searchHits('')}</div>`);
    case 'new': return display('交代一件事',taskForm());
    case 'edit': return display('调整任务',taskForm('',t));
    case 'add': return display('添加到 Milo',
      row('new','新建跟进任务','设置一个目标和检查时间',icon('layers'))+
      row('memory:new','添加记忆','让 Milo 记住一条偏好',icon('memory'))+
      row('simulate','推进演示','快进到任务的下一次检查',icon('skip')));
    case 'memory': return display('记忆',memoryForm(param));
    case 'clue': return display('补充线索',form('clue:'+param,
      `<label>${title(t)}<textarea name="clue" rows="3" maxlength="300" required placeholder="例如，客户同意了验收时间">${esc(t.clue||'')}</textarea></label>
      ${small('下一次检查时读取。保存会替换还未读取的线索。')}`,'保存模拟线索'));
    case 'end': return display('结束跟进？',`<p>停止「${title(t)}」的检查。已保存的成果和记录会保留。</p>`+
      actions(btn('close','取消','plain'),btn('finish:'+param,'结束跟进','primary')));
    case 'detail': return display(t.title, taskSheet(t));
    case 'log': return display(t.title+' · 跟进记录',timeline(t));
    case 'flight': {
      const m=state.messages[param];
      return display('航班详情',flightSheet(m.price,m.at));
    }
    case 'doc': {
      const d=state.docs.find(d=>d.id===param);
      return display(d.title,docSheet(d));
    }
    case 'compare': {
      const f=get('fare');
      return display('东京往返 · 票价走势',graph(f,'sheet')+small('模拟数据 · 最近 14 次检查的含税直飞最低价')+
        f.prices.slice(-14).reverse().map(p=>`<div class="route line">${when(p.at)}<b>${money(p.price)}</b></div>`).join(''));
    }
    case 'budget': return display('调整提醒价',form('budget',`<label>含税直飞往返低于多少元时提醒？
      <input name="limit" type="number" required min="100" max="99999" value="${get('fare').limit}"></label>
      ${small('只修改本次东京之行，不改变其他行程的偏好。')}`,'保存提醒价'));
  }
}

function post(id,text) {
  const s=side[id];
  const t=get(s.thread || s.focus);
  const n=text.replace(/[,，]/g,'').match(/(?:^|[^\d])(\d{3,5})(?!\d)/)?.[1];
  const delegation=/每天|每周|每月|持续|帮我跟|帮我盯|定时|定期/.test(text);
  const reply = message=>{say(t,text,{user:true}); say(t,message);};
  if (/^记住|^请记住|^帮我记住/.test(text)) {
    show(id,'确认要保留的记忆',memoryForm('new',text.replace(/^(?:请|帮我)?记住[：， ]*/,'')));
  } else if (!delegation && (/东京/.test(text) || (t.id==='fare' && /等到|改到|改成|降到|预算|提醒价|低于|以下/.test(text))) && n && +n>=100 && !get('fare').done) {
    const f=get('fare');
    say(f,text,{user:true});
    if(f.limit===+n) say(f,'这趟东京往返的提醒价已经是 '+money(+n)+'。');
    else changeLimit(f,+n);
    side[id].focus=state.focus='fare';
    s.thread=undefined;
  } else if (t.waiting && !t.paused && now()<meetingAt && /视觉|层级/.test(text) && !t.draft) {
    makeDraft(t,/视觉/.test(text)?'视觉方向':'信息层级');
  } else if (/^暂停|^恢复|^继续跟进/.test(text) && !t.done) {
    setPaused(t,text.startsWith('暂停'));
    reply(t.paused?'已暂停「'+t.title+'」，原来的条件和记录会保留。':'已恢复「'+t.title+'」。');
  } else if (!delegation && /进展|进度|还在|查到|怎么样/.test(text)) {
    reply(t.title+' · '+running(t)+'。'+t.log[0].text+'。'+(t.next&&!t.paused?'下次检查在'+when(t.next)+'。':''));
  } else if (!delegation && /行程|安排一下/.test(text) && t.id==='fare') {
    planTravel(id,text);
  } else if (/^(你好|嗨|你是谁|你能做什么|帮助|在吗|hello|hi)[。！!？?]*$/i.test(text)) {
    reply('我是 Milo。你可以说「每天 9 点跟进设计稿」，或者问我「有什么进展」。在这个原型里，我会按规则检查你提供的模拟线索。');
  } else {
    say(t,text,{user:true});
    say(t,'要把它设为一件持续跟进的事吗？我会在约定时间检查你补充的线索，有变化再来找你。',
      {kind:'suggest',goal:text});
  }
}
function planTravel(id, text='帮我排个行程') {
  const t=get('fare');
  say(t,text,{user:true});
  say(t,'五日行程已经排好了。去程和回程都留了去机场的时间，日程可以从成果库再打开。',{kind:'trip'});
  log(t,'已整理五日行程，未进行预订');
  updateDoc('trip',{title:'东京五日行程'});
  openSheet(id,'doc','trip');
}
function exportTrip() {
  const d=state.docs.find(d=>d.id==='trip');
  const content=`东京五日行程 · 模拟数据，未预订\n上海浦东 → 东京羽田 4 月 2 日 09:10–13:05\n东京羽田 → 上海浦东 4 月 6 日 18:25–20:40\n含税往返 ${money(d.price)}/人 · 报价时间 ${stamp(d.at)} ${shortTime(d.at)}\n\n`+
    itinerary().map((item,i)=>`4 月 ${i+2} 日  ${item}`).join('\n');
  const link=document.createElement('a');
  link.href=URL.createObjectURL(new Blob([content],{type:'text/plain;charset=utf-8'}));
  link.download='东京五日行程.txt';
  link.click();
  setTimeout(()=>URL.revokeObjectURL(link.href),1500);
}
function act(id,value) {
  if (syncTab()) return;
  const [command,param]=value.split(':');
  if (['approve','reject','answer'].includes(command) && now()>=meetingAt) {
    sheet.close();
    wake();
    refresh(true);
    return toast('会议已开始，操作已过期。');
  }
  const s=side[id];
  const t=get(param), f=get('fare');
  if (command === 'export') return exportTrip();
  if (sheet.open) sheet.close();
  switch(command) {
    case 'close': return;
    case 'page': return goto(id,param);
    case 'thread': goto(id,'chat',param); save(); return;
    case 'nav':
      if (id==='mac') hiddenNav=!hiddenNav;
      else s.drawer=!s.drawer;
      return render(id);
    case 'rail':
      if (id==='phone' || $('#mac').clientWidth<=985 || document.body.dataset.mode==='both') return openSheet(id,'detail',s.thread||s.focus);
      hiddenRail=!hiddenRail; return render(id);
    case 'theme': state.dark=!state.dark; break;
    case 'confirmreset':
      state=newSession();
      if (phoneApp) savePhoneDrafts({});
      save(); resetViews(); return toast('已恢复初始场景');
    case 'lower':
      if (f.done || f.paused) return;
      post(id,`等到 ${money(Math.max(100,f.limit-300))} 以下再提醒我`);
      break;
    case 'plan': planTravel(id); break;
    case 'jump': case 'check': {
      if (!t || t.done || t.paused || t.waiting) return;
      const before=state.messages.length;
      if(command==='jump') wake(Math.max(now(),t.next),true);
      else check(t,now(),true);
      s.focus=state.focus=t.id;
      if (s.page==='chat') s.thread=undefined;
      const more=state.messages.length-before;
      toast(`${t.title} · ${t.log[0].text}` + (more?' · 主对话有新消息':''));
      break;
    }
    case 'pause': setPaused(t,!t.paused); wake(); toast(running(t)); break;
    case 'muteall': state.muted=!state.muted; toast(state.muted?'已静音，后台检查继续':'已开启主动消息'); break;
    case 'mute': t.muted=!t.muted; log(t,t.muted?'仅静音，继续检查':'恢复主动消息'); toast(t.log[0].text); break;
    case 'finish': finish(t,'你已结束这项跟进');toast('任务已结束');break;
    case 'answer':
      makeDraft(get('meeting'),param);
      s.focus=state.focus='meeting';
      goto(id,'chat');break;
    case 'approve': case 'reject':
      reviewDraft(get('meeting'),command==='approve');
      toast(command==='approve'?'已加入本地发件箱，未发送':'已放弃草稿'); break;
    case 'suggest': return show(id,'确认跟进条件',taskForm(state.messages[param].goal),'proposal-'+param);
    case 'decline': state.messages[param].responded=true;toast('没有创建任务');break;
    case 'forget': state.memories.splice(Number(param),1);toast('已删除记忆');break;
    default: return openSheet(id,command,param);
  }
  save();
  refresh(true);
}
function submit(formEl,id) {
  const fields=Object.fromEntries(new FormData(formEl));
  const [kind,param]=formEl.dataset.form.split(':');
  const t=get(param);
  const error=message=>formEl.querySelector('[role=alert]').textContent=message;
  if (kind==='budget') {
    const f=get('fare');
    if (f.done) return error('任务已经结束。');
    if (+fields.limit!==f.limit) {
      say(f,'东京机票低于 '+money(+fields.limit)+' 再告诉我。',{user:true});
      changeLimit(f,+fields.limit);
      side[id].focus=state.focus='fare';
    }
  } else if (kind==='memory') {
    const text=fields.memory.trim();
    if(!text) return error('请填写想记住的偏好。');
    if(param==='new') state.memories.push(text);
    else state.memories[param]=text;
    toast('已保存到记忆');
  } else if (kind==='clue') {
    if (!fields.clue.trim()) return error('请先填写线索。');
    t.clue=fields.clue.trim();
    log(t,'有一条线索等待下次检查',true);
    toast('已保存，可推进演示查看结果');
  } else {
    const goal=fields.goal.trim(), name=fields.title.trim();
    if(!goal) return error('请填写跟进目标。');
    if(kind==='edit') {
      t.goal=goal; t.title=name||goal.slice(0,18);t.hour=+fields.hour;t.next=slot(now(),t.hour);
      log(t,'已修改约定 · '+rule(t));toast('跟进条件已修改');
    } else {
      const proposal=sheet.className.match(/^proposal-(\d+)$/);
      if(proposal) state.messages[proposal[1]].responded=true;
      const created=startTask(goal,+fields.hour,name,proposal ? Number(proposal[1]) : null);
      side[id].focus=state.focus=created.id;
      goto(id,'chat');
    }
  }
  sheet.close(); save(); refresh(true);
}

function layout() {
  if (phoneApp) return;
  const w=innerWidth,h=innerHeight;
  const chosen=mode || (w<760?'phone':'mac');
  document.body.dataset.mode=chosen;
  document.body.classList.toggle('compact',w<610 && chosen==='phone');
  document.querySelectorAll('.seg [data-mode]').forEach(b=>b.setAttribute('aria-pressed',b.dataset.mode===chosen));
  $('#phone').style.zoom=document.body.classList.contains('compact')?1:Math.min(1.1, Math.max(.72,(h-95)/800));
  for(const id in side) {
    const stream=$('#'+id+' .stream');
    if(stream && side[id].page==='chat') stream.scrollTop=stream.scrollHeight;
  }
}
function deviceOf(el) {
  return el.closest('.device')?.id || (el.closest('dialog') && modalDevice) || (document.body.dataset.mode==='phone'?'phone':'mac');
}
document.addEventListener('click',e=>{
  const button=e.target.closest('button');
  if (button?.dataset.mode) {
    mode=button.dataset.mode;
    layout();
  } else if (button?.dataset.act) act(deviceOf(button),button.dataset.act);
  else if (e.target===sheet) sheet.close();
});
function updateInput(id, value) {
  const s=side[id];
  if (phoneApp) savePhoneDrafts({...phoneDrafts,[s.thread || 'main']:value});
  else s.input=value;
}
document.addEventListener('input',e=>{
  if (e.target.type==='search') $('#hits').innerHTML=searchHits(e.target.value);
  if (e.target.closest('.compose')) updateInput(deviceOf(e.target),e.target.value);
});
document.addEventListener('submit',e=>{
  e.preventDefault();
  const id=deviceOf(e.target);
  if (syncTab()) return;
  if (e.target.dataset.form) return submit(e.target,id);
  const text=e.target.querySelector('textarea').value.trim();
  if (!text) return toast('写一句话，告诉 Milo 你想跟进什么。');
  updateInput(id,'');
  post(id,text);
  save(); refresh(true);
  if (!sheet.open && id==='mac') $('#mac textarea')?.focus();
});
document.addEventListener('keydown',e=>{
  if (sheet.open && e.key==='Escape' && !e.isComposing) {
    e.preventDefault();
    sheet.close();
    return;
  }
  if (e.isComposing || sheet.open) return;
  const id=deviceOf(e.target);
  if (e.key==='Enter' && !e.shiftKey && e.target.closest('.compose') && id==='mac') {
    e.preventDefault();e.target.form.requestSubmit();
  }
  if ((e.metaKey||e.ctrlKey) && e.key.toLowerCase()==='k') {
    e.preventDefault();act(id,'search');
  }
  if(e.key==='Escape') goto(id,'chat');
});
window.addEventListener('resize',layout);
window.addEventListener('storage',e=>{ if(e.key===key) syncTab(); });
window.addEventListener('session-restored',()=>{
  sheet.close();
  for (const s of Object.values(side)) {
    if (!get(s.focus)) s.focus=state.focus;
    if (s.thread && !get(s.thread)) s.thread=undefined;
  }
  refresh();
  toast('已载入另一个标签页的最新进度。');
});
function resume() {
  if(!document.hidden && !sheet.open && !syncTab() && wake().length) refresh(true);
}
document.addEventListener('visibilitychange',resume);
setInterval(resume,15000);
resetViews();
layout();
if (!persistent) toast('浏览器未允许本地保存，本页进度将在关闭后丢失。');

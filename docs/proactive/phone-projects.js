'use strict';

// A project is a cursor into one bot's conversation. The Router and the
// offline client run exactly the same transitions on a newly submitted turn.
const phoneProjects = (() => {
  const key = p => JSON.stringify([p.topic, p.person].map(s => s.normalize('NFC').toLowerCase().replace(/ +/g,' ')));
  const labels = {
    sent:['Sent','已发出'], finish:['Finish','结束跟进'], reopen:['Reopen','重新开启'],
    refresh:['Refresh','更新草稿'], update:['Update: ','进展：']
  };

  function parse(text) {
    const n = text.indexOf('\n');
    const first = n < 0 ? text : text.slice(0,n);
    const en = first.match(/^(?:check in|follow up) with ([\p{L}\p{N}][\p{L}\p{N} '&’_-]{0,63}?) about ([\p{L}\p{N}][\p{L}\p{N} '&’_-]{0,63})[.。]?$/iu);
    const zh = first.match(/^(?:帮我)?跟进 *([\p{L}\p{N}][\p{L}\p{N} '&’_-]{0,63}?) *[，,] *问问 *([\p{L}\p{N}][\p{L}\p{N} '&’_-]{0,63})[.。]?$/u);
    if (!en && !zh) return null;
    const person = (en ? en[1] : zh[2]).trim(), topic = (en ? en[2] : zh[1]).trim();
    const row = {person, topic, zh:!!zh, action:'start'};
    if (n < 0) return row;
    const suffix = text.slice(n+1);
    const version = suffix.match(/^#([1-9]\d*) /);
    const value = version ? suffix.slice(version[0].length) : suffix;
    if (version) row.version = Number(version[1]);
    const prefix = labels.update[+row.zh];
    if (value.startsWith(prefix) && value.slice(prefix.length).trim()) {
      row.update = value.slice(prefix.length).trim();
      if (version) row.action = 'update';
    } else {
      row.action = version && Object.keys(labels).find(k => k !== 'update' && labels[k][+row.zh] === value);
      if (!row.action) return null;
    }
    return row;
  }

  function command(p, action = 'start', update = '') {
    const {topic, person, zh} = p;
    const first = zh ? '帮我跟进 ' + topic + '，问问' + person : 'Check in with ' + person + ' about ' + topic;
    const base = parse(first);
    if (!base || base.topic !== topic || base.person !== person) return null;
    if (action === 'start' && !update) return first;
    const prefix = action === 'start' ? '' : '#' + p.version + ' ';
    return first + '\n' + prefix + labels[action === 'start' ? 'update' : action][+zh] + update;
  }

  const title = p => p.zh ? '跟进 ' + p.topic + '，联系 ' + p.person : 'Check in with ' + p.person + ' about ' + p.topic;
  const opening = p => p.zh ? p.person + '，你好！想跟进一下 ' + p.topic + ' 的进展。' :
    'Hi ' + p.person + ', could you share a quick update on ' + p.topic + '?';

  function kind(text) {
    if (!text) return 'empty';
    if (/\b(?:not (?:yet|approved|resolved|confirmed)|still (?:waiting|blocked))\b|还没|尚未|未通过|未确认|待确认|未解决|未完成/i.test(text)) return 'blocked';
    if (/\b(?:unblocked|(?:no longer|not) (?:blocked|waiting|pending|delayed))\b|已解除|不再(?:等待|卡住|阻塞|延期)|解除阻塞/i.test(text)) return 'resolved';
    if (/\b(?:blocked|blocker|waiting|pending|delayed)\b|卡住|阻塞|等待|延期/i.test(text)) return 'blocked';
    if (/\b(?:approved|confirmed|resolved|completed)\b|已通过|已确认|已解决|通过了|已完成|搞定/i.test(text)) return 'resolved';
    if (/\b(?:date|deadline|due|schedule|tomorrow|monday|tuesday|wednesday|thursday|friday|saturday|sunday)\b|日期|截止|排期|周[一二三四五六日天]|明天|本周|时间|推迟/i.test(text)) return 'date';
    return 'other';
  }

  // The raw update stays in chat. Only the kind of question travels to copy.
  function write(p, evidence) {
    const asks = {
      blocked:['Is anything still blocking progress? What would help move it forward?', '之前卡住的地方解决了吗？还需要什么支持？'],
      resolved:['Thanks for the update. Who will take the next step, and when?', '谢谢你的更新！接下来由谁接手，预计什么时候完成？'],
      date:['Is the current timeline still on track? Please flag any changes.', '目前还能按计划推进吗？如果排期有变化，麻烦告诉我。'],
      other:['What has changed since our last update, and what comes next?', '上次同步后有什么变化？接下来打算怎么推进？'],
      empty:['What’s the next step, and is there anything I can help with?', '下一步准备怎么做？有需要我配合的地方吗？']
    };
    return opening(p) + '\n\n' + asks[kind(evidence)][+p.zh];
  }

  function draftAt(bot, id) {
    const draft = bot.messages[id], user = bot.messages[id-1];
    if (user?.role !== 'user' || draft?.role !== 'bot' || !Array.isArray(draft.briefSources)) return null;
    const request = parse(user.text);
    return request && draft.text.startsWith(opening(request) + '\n\n') ? request : null;
  }

  // Read old check-in offers without replaying commands or scheduling anything.
  function rows(bot) {
    if (bot.projects) return bot.projects;
    const legacy = new Map();
    for (const item of bot.followUps ?? []) {
      if (item.isBrief || item.botID !== bot.id) continue;
      const p = draftAt(bot, item.id);
      if (!p || p.action !== 'start' || p.update || title(p) !== item.title) continue;
      const previous = legacy.get(key(p));
      legacy.set(key(p), {topic:p.topic,person:p.person,zh:p.zh,status:'draft',id:item.id,
        version:item.id,previousID:previous?.id});
    }
    return Array.from(legacy.values()).sort((a,b) => b.version - a.version);
  }

  function valid(bot, wire = false) {
    if (!bot.projects) return bot.projects === undefined;
    if (!Array.isArray(bot.projects)) return false;
    const keys = new Set(), offers = new Set((bot.followUps ?? []).map(item => item.id));
    return bot.projects.every(p => {
      if (!p || !Number.isSafeInteger(p.id) || !Number.isSafeInteger(p.version) || p.version < p.id ||
          !offers.has(p.id) || !['draft','waiting','done'].includes(p.status) ||
          typeof p.topic !== 'string' || typeof p.person !== 'string' || typeof p.zh !== 'boolean') return false;
      const request = draftAt(bot, p.id), version = bot.messages[p.version];
      if (!request || p.topic !== request.topic || p.person !== request.person || p.zh !== request.zh ||
          keys.has(key(p)) || version?.role !== 'bot' || bot.messages[p.version-1]?.role !== 'user') return false;
      keys.add(key(p));
      const action = parse(bot.messages[p.version-1].text);
      if (!action || key(action) !== key(p) || (p.status === 'draft' ? p.id !== p.version :
          action.action !== (p.status === 'waiting' ? 'sent' : 'finish'))) return false;
      if (p.previousID != null) {
        const prior = Number.isSafeInteger(p.previousID) && p.previousID < p.id && draftAt(bot, p.previousID);
        if (!prior || key(prior) !== key(p)) return false;
      }
      if (p.progressID != null) {
        const source = bot.messages[p.progressID];
        const update = Number.isSafeInteger(p.progressID) && p.progressID < p.id && source?.role === 'user' && parse(source.text);
        if (!update?.update || key(update) !== key(p)) return false;
      }
      return !wire || (Array.isArray(p.noteIDs) && p.noteIDs.length <= 3 &&
        p.noteIDs.every((id,i) => Number.isSafeInteger(id) && (!i || id < p.noteIDs[i-1]) && bot.messages[id]?.role === 'user'));
    });
  }

  // Only the owner of the note index may compute this projection. A Router
  // client cannot infer a forgotten or corrected fact from visible history.
  function project(bot, noteIDs) {
    return rows(bot).map(p => ({...p,noteIDs:noteIDs(p.topic)}));
  }

  function retire(bot, id, change, at) {
    const row = bot.followUps.find(item => item.id === id);
    const action = {scheduled:'cancel',offered:'dismiss',delivered:'done'}[row.state];
    if (action && change(bot,row,action,at) && row.version != null) {
      bot.followUps.find(item => item.id === id).version++;
    }
  }

  function turn(bot, text, at, {save, notes, change}) {
    const p = parse(text);
    if (!p) {
      // A mistyped local update must not be routed to the cloud as free chat.
      if (/^(?:check in with |follow up with |(?:帮我)?跟进)[^\n]*\n/iu.test(text)) {
        return {role:'bot',at,text:/^跟进|^帮我/.test(text) ? '请打开项目，选择“记录进展”后重试。' : 'Open the project and choose Add update to try again.'};
      }
      return null;
    }
    const {zh, person, topic, action} = p;
    const existing = rows(bot), before = existing.find(other => key(other) === key(p));
    const version = bot.messages.length + 1;
    const respond = text => ({role:'bot',text,at});
    if (action !== 'start' && (!before || before.version !== p.version ||
        (before.status === 'done') !== (action === 'reopen') || (action === 'sent' && before.status !== 'draft'))) {
      return respond(zh ? '项目已变化，请从项目列表打开最新进展。' : 'This project has changed. Open Projects to see the latest version.');
    }
    function put(row) {
      bot.projects = [{...row, version}, ...existing.filter(other => other !== before)];
    }
    if (action === 'sent') {
      put({...before, status:'waiting'});
      return respond(zh ? '已记录你发出的消息。等' + person + '回复后，点“记录进展”继续。' :
        'Marked as sent by you. When ' + person + ' replies, choose Add update to continue.');
    }
    if (before && action === 'start' && bot.followUps.some(item => item.id === before.id && item.state === 'scheduled')) {
      return respond(zh ? '这项跟进已有提醒。请从项目列表记录进展，或先取消提醒。' :
        'A reminder is already set for this project. Open Projects to log an update or cancel the reminder first.');
    }
    if (before) retire(bot, before.id, change, at);
    if (action === 'finish') {
      put({...before,status:'done'});
      return respond(zh ? topic + ' 的这次跟进已结束。可以在项目列表中重新开启。' :
        'Closed this check-in for ' + topic + '. You can reopen it in Projects.');
    }
    const current = notes(bot, topic).slice(0,3);
    const progressID = p.update ? version-1 : action === 'refresh' ? before.progressID : undefined;
    const progress = p.update ?? (progressID != null ? parse(bot.messages[progressID].text).update : null);
    const evidence = progress && !(current[0]?.index > progressID) ? progress : current[0]?.text;
    put({id:version,previousID:before?.id,progressID,person,topic,zh,status:'draft'});
    return {...save(title(p),null,false),text:write(p,evidence),briefSources:current.map(n => n.index)};
  }

  function summary(bot, entries, zh) {
    const active = entries.filter(p => p.status !== 'done');
    if (!active.length) return zh ? '当前没有进行中的项目。点“开始跟进项目”交代一件新任务。' :
      'No open projects. Choose Start a project to begin.';
    const lines = active.map(p => {
      const changed = JSON.stringify(p.noteIDs) !== JSON.stringify(bot.messages[p.id].briefSources);
      const next = changed ? (zh ? '笔记有变化，核对后更新草稿' : 'Notes changed. Review and redraft.') :
        p.status === 'waiting' ? (zh ? '等待回复，收到后记录进展' : 'Waiting for reply. Add an update when it arrives.') :
          (zh ? '核对草稿，发出后标记' : 'Review the draft and mark it sent after sending.');
      return {changed,text:'• ' + p.topic + ' · ' + p.person + ' — ' + next};
    });
    const lead = zh ? '进行中 · ' + active.length : 'Open projects · ' + active.length;
    const tail = zh ? '打开项目列表可以继续跟进。' : 'Open Projects to continue.';
    return [lead, ...lines.sort((a,b) => b.changed - a.changed).slice(0,10).map(row => row.text), tail].join('\n');
  }

  return {parse, command, draftAt, key, valid, turn, project, kind, summary};
})();
if (typeof module === 'object' && module.exports) module.exports = phoneProjects;

// Keep the existing composer as the sole write path, including its draft
// recovery, tab lock and idempotent Router submit. Never insert chat as HTML.
function projectPanel({$, element, start, session, submit, review, timing}) {
  const sheet = $('#project-sheet'), page = $('#project-page'), error = $('#project-error');
  const heading = $('#project-title'), back = $('#project-back'), close = $('#project-close');
  const strip = $('#project-strip'), open = $('#project-open'), plus = $('#project-plus');
  let owner, chinese;
  const t = (en,zh) => chinese ? zh : en;
  const label = p => p.topic + ' · ' + p.person;
  const status = p => ({
    draft:t('Draft ready','草稿待确认'), waiting:t('Waiting for reply','等待回复'), done:t('Closed','已结束')
  })[p.status];
  const changed = (bot,p) => p.status !== 'done' &&
    JSON.stringify(p.noteIDs) !== JSON.stringify(bot.messages[p.id].briefSources);
  const language = projects => projects[0]?.zh ?? /^zh/i.test(navigator.language);
  const action = (text, fn, cls = '') => {
    const b = element('button',cls,text);
    b.type = 'button';
    b.onclick = fn;
    return b;
  };
  const hint = text => element('p','project-hint',text);
  function alertUser(message) {
    error.hidden = false;
    error.textContent = message;
    error.scrollIntoView({block:'nearest'});
  }
  function show(title, goBack) {
    error.hidden = true;
    page.replaceChildren();
    heading.textContent = title;
    back.textContent = goBack ? t('‹ Back','‹ 返回') : '';
    back.hidden = !goBack;
    back.onclick = goBack || null;
    close.textContent = t('Close','关闭');
    sheet.lang = chinese ? 'zh-CN' : 'en';
    if (!sheet.open) sheet.showModal();
    sheet.scrollTop = 0;
    heading.focus({preventScroll:true});
  }
  close.onclick = () => sheet.close();
  sheet.onclose = () => {
    if (sheet.open) return;
    page.replaceChildren();
    back.onclick = null;
  };
  function actionsBlocked() {
    const s = session();
    if (s.readOnly || s.bot.id !== owner || !s.enabled) return t('This project is no longer available.', '当前无法更改这个项目。');
    if (s.busy) return t('Finish your current message in chat first.', '请先处理输入框里的消息，再继续。');
    if (!s.online) return t('Reconnect to save this update.', '请先恢复连接，再保存进展。');
    return '';
  }
  function apply(p, kind, update = '') {
    const issue = actionsBlocked();
    if (issue) return alertUser(issue);
    const {projects} = session();
    const row = projects.find(r => phoneProjects.key(r) === phoneProjects.key(p));
    if (kind === 'start' && row) {
      if (!update) return detail(row);
      if (row.status === 'done') return alertUser(t('This project is closed. Save your text before reopening it from Projects.',
        '这项跟进已经结束。请先保留刚才输入的内容，再从项目列表重新开启。'));
      edit(row,update);
      return alertUser(t('This project already exists. Review your update before adding it.',
        '这项跟进已存在。已保留你填写的进展，请核对后提交。'));
    }
    if (kind !== 'start' && (!row || row.version !== p.version ||
        JSON.stringify(row.noteIDs) !== JSON.stringify(p.noteIDs))) {
      return alertUser(t('This project changed. Check the latest version in Projects.', '项目有变化，请返回项目列表核对。'));
    }
    const text = phoneProjects.command(p,kind,update);
    if (!text || !phoneProjects.parse(text)) return alertUser(t(
      'Use a project and contact of up to 64 letters, numbers, spaces or simple hyphens each.',
      '请填写项目和联系人。每项最多 64 字，支持汉字、字母、数字、空格和短横线。'));
    if (text.length > 4000) return alertUser(t('Shorten the update by ','进展请再缩短 ') + (text.length - 4000) + t(' characters.',' 个字符。'));
    if (submit(text)) sheet.close();
    else alertUser(t('Check the message in the composer.', '请检查输入框里的消息。'));
  }
  function list() {
    const {projects, bot, readOnly} = session();
    owner = bot.id;
    chinese = language(projects);
    show(t('Projects','跟进项目'));
    const active = projects.filter(p => p.status !== 'done');
    const group = (rows,name) => {
      if (!rows.length) return;
      page.append(element('h3','', name + ' · ' + rows.length));
      for (const p of rows) {
        const line = action('', () => detail(p), 'project-line');
        const flag = changed(bot,p);
        line.append(element('bdi','',label(p)),element('span',flag ? 'updated' : '',flag ? t('Notes changed','笔记有变化') : status(p)),
          element('span','chevron','›'));
        page.append(line);
      }
    };
    group(active,t('In progress','进行中'));
    if (!readOnly) page.append(action(t('+ New project','＋ 新建项目'), () => edit(), 'project-add'));
    group(projects.filter(p => p.status === 'done'),t('Closed','已结束'));
  }
  function edit(p,initial = '') {
    const {bot,projects,connected} = session();
    owner = bot.id;
    chinese = p?.zh ?? language(projects);
    show(p ? label(p) : t('Start a project','开始跟进'),p ? () => detail(p) : projects.length ? list : null);
    const form = element('form','project-form');
    function input(id,name,placeholder,tag = 'input') {
      const title = element('label','',name), value = element(tag,'');
      title.htmlFor = value.id = 'project-' + id;
      value.dir = 'auto';
      value.placeholder = placeholder;
      value.autocomplete = 'off';
      form.append(title,value);
      return value;
    }
    let topic, person, lang;
    if (!p) {
      topic = input('topic',t('Project','项目'),t('e.g. Atlas','例如 Atlas'));
      person = input('person',t('Who are you following up with?','联系人'),t('e.g. Maya','例如 小陈'));
      lang = input('language',t('Draft language','草稿语言'),'','select');
      lang.append(new Option('中文','zh'),new Option('English','en'));
      lang.value = chinese ? 'zh' : 'en';
    }
    const note = input('update',p ? t('What changed?','有什么新进展？') : t('Context · optional','背景（选填）'),
      p ? t('e.g. Legal approved. Next step is QA.','例如 法务已通过，下一步交给测试。') :
        t('e.g. Waiting for the contract review.','例如 正在等待法务确认合同。'),'textarea');
    note.rows = 3;
    note.value = initial;
    const save = element('button','project-primary',p ? t('Save & redraft','记录并更新草稿') : t('Prepare draft','生成跟进草稿'));
    save.type = 'submit';
    form.oninput = () => {
      error.hidden = true;
      save.disabled = p ? !note.value.trim() : !topic.value.trim() || !person.value.trim();
    };
    form.oninput();
    form.onsubmit = e => {
      e.preventDefault();
      if (!save.disabled) apply(p || {topic:topic.value.trim(),person:person.value.trim(),zh:lang.value==='zh'},
        p ? 'update' : 'start',note.value.trim());
    };
    form.append(hint(connected ? t('Saved in this shared bot. Nothing goes to your contact or a model.',
      '记录保存在共享对话里。不会发给联系人或模型。') :
      t('Saved in this chat on this device. Nothing goes to your contact.', '进展保存在本机对话里，不会发给联系人。')));
    if (p) timerNotice(p,form);
    form.append(save);
    page.append(form);
    if (actionsBlocked()) alertUser(actionsBlocked());
  }
  function timerNotice(p,container) {
    const {bot} = session();
    if (bot.followUps.some(r => r.id === p.id && r.state === 'scheduled')) container.append(
      element('p','project-caution', t('Updating or closing will cancel the current reminder.', '更新草稿或结束跟进会取消当前提醒。')));
  }
  function detail(p) {
    const {bot,readOnly,projects} = session();
    const latest = projects.find(row => phoneProjects.key(row) === phoneProjects.key(p));
    if (!latest || bot.id !== owner) return list();
    p = latest;
    chinese = p.zh;
    show(label(p), list);
    const draft = bot.messages[p.id], previous = bot.messages[p.previousID];
    const active = p.status !== 'done', dirty = changed(bot,p);
    const update = p.progressID == null ? '' : phoneProjects.parse(bot.messages[p.progressID].text).update;
    const newNotes = p.noteIDs.filter(id => !draft.briefSources.includes(id));
    const fewer = draft.briefSources.some(id => !p.noteIDs.includes(id));
    const stateLine = element('div','project-state');
    stateLine.append(element('span','',status(p)),element('time','',new Date(bot.messages[p.version].at*1000)
      .toLocaleDateString(chinese ? 'zh-CN' : 'en-US',{month:'short',day:'numeric'})));
    page.append(stateLine);
    if (active && !readOnly) timerNotice(p,page);
    if (dirty) {
      const changes = element('section','project-change');
      changes.append(element('h3','',t('Since the last draft','上次起草之后')));
      for (const id of newNotes) changes.append(element('p','',bot.messages[id].text));
      if (fewer) changes.append(hint(t('Some earlier sources are no longer in the latest three.', '部分旧依据已不在最近三条匹配笔记中。')));
      if (!readOnly) changes.append(action(t('Redraft from notes','根据笔记更新草稿'),() => apply(p,'refresh'),'project-primary'));
      page.append(changes);
    }
    if (update) page.append(element('h3','',t('Last update','上次记录')),element('p','project-progress',update));
    const step = p.status === 'done' ? t('Reopen to prepare a new draft.','重新开启后可以继续起草。') :
      p.status === 'waiting' ? t('When you hear back, add their reply to plan the next step.','收到回复后，记录关键信息，我会帮你准备下一条消息。') :
        t('Review the draft. Mark it sent only after you send it yourself.','先核对草稿。通过自己的渠道发出后，再标记已发出。');
    page.append(hint(step));
    if (!readOnly && active) {
      const buttons = element('div','project-actions');
      if (p.status === 'draft') buttons.append(action(t('I sent it','我已发出'),() => apply(p,'sent'),'project-secondary'));
      buttons.append(action(t('Add update','记录进展'),() => edit(p),'project-primary'));
      page.append(buttons);
    }
    const same = previous?.text === draft.text;
    page.append(element('h3','',previous ? t('Latest draft','本次草稿') : t('Draft','跟进草稿')));
    const text = element('section','project-copy');
    text.append(element('p','',draft.text),action(t('Edit & copy','编辑与复制'),() => review(draft,p.zh)));
    page.append(text);
    function disclosure(title,lines) {
      const details = element('details','project-disclosure');
      details.append(element('summary','',title));
      for (const line of lines) details.append(element('p','',line));
      page.append(details);
    }
    if (previous) disclosure(same ? t('Previous draft · wording unchanged','上一稿 · 措辞未变') : t('Compare previous draft','对照上一稿'), [previous.text]);
    if (p.noteIDs.length) disclosure(t('Current notes · ','当前项目笔记 · ')+p.noteIDs.length, p.noteIDs.map(id => bot.messages[id].text));
    if (readOnly) return;
    if (active) {
      const item = bot.followUps.find(row => row.id === p.id);
      if (['offered','scheduled','delivered'].includes(item?.state)) {
        const controls = timing(item);
        controls.addEventListener('click', e => { if (e.target.closest('[data-follow-up]')) sheet.close(); });
        controls.addEventListener('change', () => sheet.close());
        page.append(controls);
      }
      const finish = action(t('Finish check-in','结束跟进'), () => {
        finish.replaceWith(action(t('Confirm closing this check-in','确认结束这项跟进'),() => apply(p,'finish'),'project-secondary'));
      },'project-finish');
      page.append(finish);
    } else page.append(action(t('Reopen & draft','重新开启并起草'),() => apply(p,'reopen'),'project-primary'));
  }
  function sync() {
    const {bot,projects,enabled,readOnly,welcome} = session();
    if (sheet.open && (!enabled || bot.id !== owner || readOnly)) sheet.close();
    const zh = language(projects);
    start.hidden = !enabled || readOnly;
    start.querySelector('span').textContent = zh ? '开始跟进项目' : 'Start a project';
    strip.hidden = !enabled || welcome || (!projects.length && readOnly);
    plus.hidden = readOnly || !projects.length;
    plus.setAttribute('aria-label',zh ? '新建项目' : 'New project');
    const active = projects.filter(p => p.status !== 'done');
    const changedRows = active.filter(p => changed(bot,p));
    const first = changedRows[0] || active[0];
    open.querySelector('strong').textContent = !projects.length ? (zh ? '＋ 开始跟进项目' : '+ Start a project') :
      (zh ? '项目 · ' : 'Projects · ') + active.length;
    const meta = open.querySelector('span');
    meta.classList.toggle('updated',!!changedRows.length);
    meta.textContent = changedRows.length ? first.topic + (zh ? ' 有新变化' : ' · Notes changed') :
      first ? label(first) + ' · ' + (first.status === 'waiting' ? (zh ? '等待回复' : 'Waiting') : (zh ? '待确认' : 'Draft')) :
        projects.length ? (zh ? '查看已结束项目' : 'View closed') : '';
    open.onclick = projects.length ? list : () => edit();
  }
  start.onclick = plus.onclick = () => edit();
  return {sync, show(p) { owner = session().bot.id; detail(p); }};
}

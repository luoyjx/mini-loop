'use strict';

// All decisions are local to the bundled sample. The phone preview has no
// remote transport, account access or tool caller.
const storageKey = 'proactive:phone:work:v1';
const byID = (items, id) => items.find(item => item.id === id);
const copy = value => JSON.parse(JSON.stringify(value));

function blockedBy(state, thread) {
  const flow = byID(state.workflows, thread.workflowID);
  if (!flow?.enabled) return {page:'workflows', message:'This workflow is paused.'};
  const required = new Set(flow.connectorIDs);
  if (thread.action) required.add(thread.action.connectorID);
  for (const id of required) {
    const app = byID(state.connectors, id);
    if (!app?.enabled) return {page:'connectors', message:`${app?.name || 'A required connector'} is disconnected.`};
  }
  return null;
}

function followUp(state, thread, text) {
  if (/\b(why|now|trigger|flagged)\b/i.test(text)) return thread.reason;
  const source = thread.sources.find(s => [s.connectorID, byID(state.connectors, s.connectorID)?.name, s.title]
    .some(hint => hint && text.toLowerCase().includes(hint.toLowerCase())));
  if (source) return `${source.title} · ${source.stamp}\n${source.excerpt}`;
  if (/\b(source[s]?|evidence|where)\b/i.test(text)) {
    return thread.sources.map(s => `${s.title} · ${s.stamp}\n${s.excerpt}`).join('\n\n') || 'No sources in this sample.';
  }
  if (/\b(to|who|send|destination|approve|post)\b/i.test(text) && thread.action) {
    return `The draft is for ${thread.action.destination}. Only the approval button can record a decision. Nothing is sent from this sample.`;
  }
  if (/\b(status|summary|summarize|blocked|changed|update)\b/i.test(text)) return thread.summary;
  return 'This sample can explain “Why now?”, “What changed?” or “Show sources” using the saved excerpts.';
}

// Time enters only through commands, so reloading can replay the chat without
// repeating a delivery, extending a timer, or calling out to an agent.
const briefTypes = {
  launch: {
    title:'Launch brief', agent:'Release analyst', topic:/\b(launch|friday|release|checkout|eng-482|priya|alex|qa|284)\b/i,
    result:'Hold Friday’s announcement until checkout passes. Priya reopened ENG-482 after payment timeouts. Jordan should review PR #284 and rerun the integration test.\n\nRegroup at 11 AM PT so Alex can brief Customer Success by noon.'
  },
  renewal: {
    title:'Renewal brief', agent:'Account analyst', topic:/\b(acme|renewals?|pricing|monthly|terms)\b/i,
    result:'Acme’s signed order form sets the renewal for July 1 at $2,400 per month, plus tax. Jordan needs both details before the finance review today.'
  },
  sync: {
    title:'Board meeting brief', agent:'Meeting researcher', topic:/\b(board|meeting|deck|slides?)\b/i,
    result:'Join at 1 PM PT, an hour earlier than planned. The room and invitees are unchanged. Use the new deck. Sam presents slide 8, including expansion revenue, after the demo.'
  },
  auth: {
    title:'Review brief', agent:'Review analyst', topic:/\b(sso|eng-473|279|security)\b/i,
    result:'All six checks on PR #279 passed. Ask the security team to review the SSO change before merging it, then follow up on the enterprise rollout in ENG-473.'
  }
};
const qaSource = {
  id:'launch-qa-followup', connectorID:'linear', title:'ENG-482 · QA update', stamp:'10:12 AM',
  excerpt:'QA reproduced the checkout timeout on Friday’s release build. The fix still needs verification.'
};
const canWatch = (state, item) => item && ['review','active'].includes(item.status) && !blockedBy(state, item);
const isRunning = job => job.status === 'running';
const scheduled = reminder => reminder.status === 'scheduled';
const validTime = t => Number.isSafeInteger(t) && t > 0 && t < 8640000000000;
const validDelay = (dueAt, at) => validTime(dueAt) && dueAt > at && dueAt - at <= 365 * 86400;
const validText = text => typeof text === 'string' && text.trim().length > 0 && text.length <= 4000;

function parseReminder(text, at) {
  text = text.replace(/^please /i, '');
  const first = text.match(/^remind me in (\d+) (seconds?|secs?|minutes?|mins?|hours?|hrs?|days?) (?:to )?(.+)$/i);
  const last = text.match(/^remind me to (.+) in (\d+) (seconds?|secs?|minutes?|mins?|hours?|hrs?|days?)[.!]?$/i);
  if (!first && !last) return null;
  const [, count, unit, task] = first || [null,last[2],last[3],last[1]];
  const dueAt = at + Number(count) * ({s:1,m:60,h:3600,d:86400})[unit[0].toLowerCase()];
  return validDelay(dueAt, at) && task.trim() ? {dueAt, text:task.trim()} : null;
}

function dueEvents(state, at) {
  const {messages, jobs, reminders, watchingSince} = state.assistant;
  return [
    ...jobs.filter(isRunning).map(job => ({time:job.startedAt + 9, job})),
    ...reminders.filter(scheduled).map(reminder => ({time:reminder.dueAt, reminder})),
    ...(!messages.some(m => m.id === 'offer-' + qaSource.id) && canWatch(state, byID(state.threads, 'launch'))
      ? [{time:watchingSince + 90}] : [])
  ].filter(e => e.time <= at).sort((a,b) => a.time - b.time);
}

function applyChat(state, {type, id, text, at, dueAt}) {
  if (!validTime(at)) return false;
  const {messages, jobs, reminders} = state.assistant;
  const push = (role, text, fields = {}) => messages.push({
    id:`chat-${state.revision}-${messages.length}`, role, text, at, ...fields
  });
  const schedule = (task, dueAt) => {
    const reminderID = 'reminder-' + state.revision;
    reminders.push({id:reminderID, text:task, dueAt, status:'scheduled'});
    push('router', 'I’ll remind you here.', {reminderID});
  };
  const delegate = threadID => {
    const item = byID(state.threads, threadID);
    if (!canWatch(state, item)) {
      push('router', blockedBy(state, item)?.message || 'This item is closed or snoozed. Check Activity for details.');
      return;
    }
    if (jobs.some(j => j.threadID === threadID && isRunning(j))) {
      push('router', 'That brief is already underway. I’ll bring it back here.');
      return;
    }
    for (const m of messages) {
      if (m.threadID === threadID && m.offer === 'pending') m.offer = 'accepted';
    }
    const {agent, title} = briefTypes[threadID];
    const jobID = 'job-' + state.revision;
    jobs.push({id:jobID, agent, title, threadID, startedAt:at, status:'running'});
    push('router', 'I asked the ' + agent.toLowerCase() + ' to prepare it. I’ll bring the brief back here.', {jobID, threadID});
  };
  switch (type) {
    case 'watch':
      if (state.assistant.watchingSince) return false;
      state.assistant.watchingSince = at;
      break;
    case 'tick': {
      const due = dueEvents(state, at);
      if (!due.length) return false;
      for (const {job, reminder} of due) {
        if (reminder) {
          reminder.status = 'delivered';
          push('reminder', reminder.text, {reminderID:reminder.id});
        } else if (job) {
          const {threadID} = job;
          if (!canWatch(state, byID(state.threads, threadID))) {
            job.status = 'failed';
            push('router', 'I stopped the brief because the item or its access changed. Check Activity to try again.');
            continue;
          }
          job.status = 'completed';
          const qa = byID(byID(state.threads, threadID).sources, qaSource.id);
          job.result = (qa ? qa.excerpt + '\n\n' : '') + briefTypes[threadID].result;
          push('result', job.result, {threadID, jobID:job.id});
        } else {
          const item = byID(state.threads, 'launch');
          item.sources.push(copy(qaSource));
          for (const m of messages) {
            if (m.threadID === item.id && m.offer === 'pending') m.offer = 'dismissed';
          }
          push('alert', qaSource.excerpt + ' Want me to prepare an updated brief?',
            {id:'offer-' + qaSource.id, threadID:item.id, offer:'pending'});
        }
      }
      break;
    }
    case 'cancelJob': {
      const job = byID(jobs, id);
      if (!job || !isRunning(job)) return false;
      job.status = 'cancelled';
      push('router', job.title + ' cancelled.');
      break;
    }
    case 'cancelReminder': {
      const reminder = byID(reminders, id);
      if (!reminder || !scheduled(reminder)) return false;
      reminder.status = 'cancelled';
      push('router', 'Reminder cancelled.');
      break;
    }
    case 'acceptHelp': case 'dismissHelp': {
      const offer = byID(messages, id);
      if (offer?.offer !== 'pending') return false;
      if (type === 'acceptHelp') {
        if (!canWatch(state, byID(state.threads, offer.threadID))) return false;
        push('user', 'Prepare the launch brief.');
        delegate(offer.threadID);
      } else {
        offer.offer = 'dismissed';
        push('user', 'Not now.');
      }
      break;
    }
    case 'schedule':
      if (!validText(text) || !validDelay(dueAt, at)) return false;
      push('user', 'Remind me to ' + text.trim());
      schedule(text.trim(), dueAt);
      break;
    case 'chat': {
      if (!validText(text)) return false;
      text = text.trim();
      const last = messages.at(-1);
      push('user', text);
      // A short answer only addresses the immediately preceding offer.
      // Draft approval still requires a separate review and confirmation.
      if (last?.role === 'alert' && last.offer === 'pending' && canWatch(state, byID(state.threads, last.threadID))) {
        const answer = text.toLowerCase().replace(/[.,!?]+$/, '').replace(/,\s*/, ' ').replace(/\s+/g, ' ');
        if (['yes','yes please','sure','go ahead'].includes(answer)) {
          delegate(last.threadID);
          break;
        }
        if (['no','no thanks','not now'].includes(answer)) {
          last.offer = 'dismissed';
          break;
        }
      }
      const topic = Object.keys(briefTypes).find(id => briefTypes[id].topic.test(text));
      const threadID = topic || messages.findLast(m => m.threadID)?.threadID || 'launch';
      const item = byID(state.threads, threadID);
      if (/^(please )?remind me\b/i.test(text)) {
        const request = parseReminder(text, at);
        if (request) schedule(request.text, request.dueAt);
        else push('router', 'Try “Remind me in 10 seconds to check QA” or use the bell to pick a time.');
      } else if (/\b(approve|send|post|publish|dispatch)\b/i.test(text)) {
        push('router', 'Open the draft in Activity to record a sandbox decision. Nothing will be sent.');
      } else if (/\b(watching|monitoring)\b/i.test(text)) {
        const names = state.workflows.filter(flow =>
          state.threads.some(row => row.workflowID === flow.id && canWatch(state, row))).map(flow => flow.name);
        push('router', names.length ? 'Active workflows include ' + names.join(', ') + '.' : 'No active workflows.');
      } else if (/^(hi|hello|hey|thanks|thank you)\b[!. ]*$/i.test(text)) {
        push('router', /^th/i.test(text) ? 'Anytime.' : 'Hi! I can check on the launch, Acme’s renewal or the board meeting.');
      } else if (/^(?:(?:can|could|would) you )?(?:please )?(prepare|draft|assemble|create|write|make|compile|build|put together|delegate)\b/i.test(text) &&
                 /\b(brief|report|analysis|summary)\b/i.test(text)) {
        delegate(threadID);
      } else if (/\b(jobs?|tasks?|progress|working|running|brief status)\b/i.test(text)) {
        const active = jobs.filter(isRunning);
        push('router', active.length ? active.map(j => j.title + ' is with the ' + j.agent.toLowerCase() + '.').join('\n') : 'No work is running.');
      } else if (/\b(attention|urgent|priorit(?:y|ies)|focus)\b/i.test(text)) {
        const first = state.threads.find(row => row.status === 'review' && canWatch(state, row));
        push('router', first?.summary || 'No active drafts need your review.', {threadID:first?.id});
      } else if (!canWatch(state, item)) {
        push('router', blockedBy(state, item)?.message || 'That thread is closed or snoozed. Check Activity for details.');
      } else if (/\b(why|reason|trigger)\b/i.test(text)) {
        push('router', item.reason, {threadID});
      } else if (/\b(changed|latest|update|new|qa)\b/i.test(text)) {
        push('router', item.sources.at(-1).excerpt, {threadID});
      } else if (topic || /\b(who|when|blocked|status)\b/i.test(text)) {
        push('router', item.summary, {threadID});
      } else {
        push('router', followUp(state, item, text), {threadID});
      }
      break;
    }
    default: return false;
  }
  return true;
}

// Recheck the revision and every required scope at confirmation. A typed
// follow-up is always a question, never permission to act.
function apply(state, command) {
  const {type, id, text, enabled, revision} = command;
  if (state.sandbox !== true || revision !== state.revision) return false;
  if (['chat','watch','tick','schedule','acceptHelp','dismissHelp','cancelJob','cancelReminder'].includes(type)) {
    if (!applyChat(state, command)) return false;
  } else if (type === 'connectors' || type === 'workflows') {
    const target = byID(state[type], id);
    if (!target || typeof enabled !== 'boolean' || target.enabled === enabled) return false;
    target.enabled = enabled;
  } else {
    const thread = byID(state.threads, id);
    if (!thread || thread.status === 'done') return false;
    const add = (role, text) => {
      thread.messages.push({id:`local-${revision}-${role}`, role, text});
      if (thread.messages.length > 100) thread.messages.shift();
    };
    if (thread.status === 'snoozed') {
      if (type !== 'resume') return false;
      thread.status = thread.action ? 'review' : 'active';
    } else if (type === 'snooze') {
      thread.status = 'snoozed';
    } else if (type === 'reply') {
      if (blockedBy(state, thread) || typeof text !== 'string' || !text.trim() || text.length > 4000) return false;
      add('user', text.trim());
      add('router', followUp(state, thread, text));
    } else {
      if (thread.status !== 'review' || !thread.action) return false;
      if (type === 'approve') {
        if (blockedBy(state, thread) || typeof text !== 'string' || !text.trim() || text.length > 4000) return false;
        thread.action.body = text;
        add('receipt', `Approved for ${thread.action.destination} in the sandbox. Nothing was sent.`);
      } else if (type === 'decline') {
        add('receipt', 'Declined. The draft stayed in the sandbox.');
      } else return false;
      thread.status = 'done';
    }
  }
  // A later reconnect cannot revive a brief whose evidence was revoked.
  if (['connectors','workflows','snooze','approve','decline'].includes(type)) {
    for (const job of state.assistant.jobs) {
      if (isRunning(job) && !canWatch(state, byID(state.threads, job.threadID))) {
        job.status = 'cancelled';
        state.assistant.messages.push({
          id:'stop-' + job.id, role:'router', at:command.at,
          text:job.title + ' stopped because its thread or access changed.'
        });
      }
    }
    for (const message of state.assistant.messages) {
      if (message.offer === 'pending' && byID(state.threads, message.threadID).status === 'done') message.offer = 'dismissed';
    }
  }
  state.revision++;
  return true;
}

// Replay only known local operations against the unchanged public fixture.
// A saved tab can never inject a new workflow, destination or source.
function restore(sample, raw) {
  const state = copy(sample);
  const operations = [];
  if (raw) {
    const saved = JSON.parse(raw);
    const {assistant, ...previousSample} = sample;
    if (saved.base === JSON.stringify(sample) || saved.base === JSON.stringify(previousSample)) {
      for (const command of saved.operations) {
        if (!apply(state, command)) throw new Error('Invalid saved decision');
        operations.push(command);
      }
    }
  }
  return {state, operations};
}

if (typeof module === 'object' && module.exports) module.exports = {apply, blockedBy, restore};
if (typeof document !== 'undefined') startPhone(globalThis.proactiveSample);

function startPhone(sample) {
  const $ = selector => document.querySelector(selector);
  const top = $('#top'), stream = $('#stream'), bottom = $('#bottom'), sheet = $('#sheet');
  let state, stored, operations = [], persistent = true;
  let page = 'chat', filter = 'open', threadID, search = null, toastTimer, inboxScroll = 0;
  const now = () => Math.floor(Date.now() / 1000);
  const drafts = new Map(), questions = new Map();
  const rendered = new WeakMap();
  const current = () => byID(state.threads, threadID);
  const app = id => byID(state.connectors, id);
  const flow = item => byID(state.workflows, item.workflowID);
  const esc = value => String(value ?? '').replace(/[&<>"']/g, ch =>
    ({'&':'&amp;', '<':'&lt;', '>':'&gt;', '"':'&quot;', "'":'&#39;'})[ch]);
  const icons = {
    chat:'M4 17a9 9 0 1 1 4 3l-5 1z M8 10h8m-8 4h5',
    bell:'M4 17c2-3 2-4 2-8a6 6 0 0 1 12 0c0 4 0 5 2 8z M10 20q2 3 4 0 M12 2v1',
    brief:'M3 4h18v16H3z M7 8h10m-10 4h10m-10 4h5',
    task:'M3 7h4l1-3h8l1 3h4v13H3z M3 11q9 5 18 0 M12 12v3',
    inbox:'M3 13 6.7 4h10.6l3.7 9v7H3z M3 13h5l2 3h4l2-3h5',
    workflows:'M3 5a2 2 0 1 1 4 0 2 2 0 1 1-4 0 M17 19a2 2 0 1 1 4 0 2 2 0 1 1-4 0 M7 5h9a3.5 3.5 0 0 1 0 7H8a3.5 3.5 0 0 0 0 7h9',
    connectors:'m7 12 9-5 M7 12l9 5 M2 12a3 3 0 1 0 6 0 3 3 0 1 0-6 0 M15 5a3 3 0 1 0 6 0 3 3 0 1 0-6 0 M15 19a3 3 0 1 0 6 0 3 3 0 1 0-6 0',
    search:'M17.7 10a7.7 7.7 0 1 1-15.4 0 7.7 7.7 0 1 1 15.4 0 M16 16l5 5',
    back:'m14.5 5-7 7 7 7', next:'m9 5 7 7-7 7', close:'M6 6l12 12M6 18 18 6',
    snooze:'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0 M12 7v5l3.5 2',
    check:'m4 12 5 5L20 6', arrow:'M4 12h16m-6-6 6 6-6 6',
    send:'M12 20V4m-6 6 6-6 6 6', resume:'M5 9H1V5 M2.2 9A10 10 0 1 1 3 17',
    edit:'M16 4l4 4M4 20l5-1L21 7l-4-4L5 15z',
    lock:'M5 11h14v10H5zM8 11V7a4 4 0 1 1 8 0v4m-4 4v2',
    info:'M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0 M12 11v5 M12 7.8v.2'
  };
  const icon = (name, size = 20) => `<svg width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.85" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${icons[name]}"/></svg>`;
  const marks = {
    slack: ['#36c5f0','#2eb67d','#ecb22e','#e01e5a'].map((color,i) =>
      `<g transform="rotate(${i*90} 12 12)" fill="${color}"><rect x="1" y="7" width="10.5" height="4.5" rx="2.25"/><path d="M11.5 5.8H9.25a2.25 2.25 0 1 1 2.25-2.25z"/></g>`).join(''),
    linear: '<path fill="#5965de" d="M3.5 5.3a10.8 10.8 0 0 1 15.2 15.2zM2.4 7.1 16.9 21.6l-2.5.9L1.5 9.6zM1.2 12l10.8 10.8A10.8 10.8 0 0 1 1.2 12"/>',
    gmail: '<path fill="#4285f4" d="M1 6h4v14H2a1 1 0 0 1-1-1z"/><path fill="#34a853" d="M19 6h4v13a1 1 0 0 1-1 1h-3z"/><path fill="#ea4335" d="M5 5l7 5.25L19 5v5l-7 5.25L5 10z"/><path fill="#c5221f" d="M1 7V5.8C1 3.9 2.7 3.3 4 4.3l1 .7v5z"/><path fill="#fbbc04" d="M23 7V5.8c0-1.9-1.7-2.5-3-1.5l-1 .7v5z"/>',
    github: '<path fill="#161822" d="M12 1a11 11 0 0 0-3.5 21.4c.6.1.8-.2.8-.6v-2c-3 .6-3.8-1.3-3.8-1.3-.6-1.3-1.3-1.6-1.3-1.6-1-.7 0-.7 0-.7 1.2.1 1.8 1.2 1.8 1.2 1 1.7 2.7 1.2 3.3.9.1-.7.4-1.2.7-1.5-2.5-.2-5.1-1.1-5.1-5.5 0-1.2.4-2.2 1.2-3-.2-.3-.6-1.5.1-3.1 0 0 .9-.3 3.1 1.1a10.5 10.5 0 0 1 5.6 0c2.1-1.4 3-1.1 3-1.1.7 1.6.3 2.8.1 3.1.8.8 1.2 1.8 1.2 3 0 4.4-2.6 5.3-5.1 5.5.4.4.8 1.1.8 2.1v2.9c0 .4.2.7.8.6A11 11 0 0 0 12 1"/>',
    drive: '<path fill="#00ac47" d="M8.3 2h7L5 20 1 14z"/><path fill="#ffba00" d="M8.3 2h7L23 15h-7z"/><path fill="#4285f4" d="M1 15h22l-3.5 6H4.5z"/><path fill="#0066da" d="M1 15h7L4.5 21z"/><path fill="#ea4335" d="M16 15h7l-3.5 6z"/>',
    calendar: '<path fill="#4285f4" d="M2 2h20v4H6v16H2z"/><path fill="#fbbc04" d="M18 2h4v16h-4z"/><path fill="#34a853" d="M6 18h12v4H6z"/><path fill="#ea4335" d="M18 18h4l-4 4z"/><text x="12" y="15" text-anchor="middle" font-size="8" font-weight="700" fill="#2265da">31</text>'
  };
  const mark = id => `<span class="mark" aria-hidden="true"><svg viewBox="0 0 24 24">${marks[id] || ''}</svg></span>`;
  const markStack = ids => `<span class="marks">${[...new Set(ids)].map(mark).join('')}</span>`;
  const pill = (action, label, content, id = '') =>
    `<button type="button" data-go="${action}" data-id="${esc(id)}" aria-label="${esc(label)}" class="tool">${content}</button>`;
  const brand = '<img src="apple-touch-icon.png" width="27" height="27" alt="" class="brand">';
  const names = {chat:'Chat', inbox:'Activity', workflows:'Workflows', connectors:'Connectors'};
  const menu = () => `<nav>${Object.entries(names).map(([id, label]) =>
    `<button data-go="page" data-id="${id}" ${id === page ? 'aria-current="page"' : ''}>${icon(id, 23)}${label}</button>`).join('')}</nav>`;

  function storageWarning() {
    persistent = false;
    $('#warning').hidden = false;
    $('#warning').textContent = 'Storage unavailable. Changes stay in this tab.';
  }
  function readState() {
    try {
      stored = localStorage.getItem(storageKey);
      const restored = restore(sample, stored);
      operations = restored.operations;
      return restored.state;
    } catch {
      storageWarning();
      return copy(sample);
    }
  }
  function notice(text) {
    clearTimeout(toastTimer);
    $('#toast').textContent = text;
    toastTimer = setTimeout(() => { $('#toast').textContent = ''; }, 3200);
  }
  function change(type, id, options = {}) {
    if (persistent) {
      try {
        if (stored !== localStorage.getItem(storageKey)) {
          state = readState();
          drafts.clear();
          sheet.close();
          render();
          notice('The workspace changed. Review again.');
          return false;
        }
      } catch { storageWarning(); }
    }
    const command = {type, id, at:now(), revision: state.revision, ...options};
    if (!apply(state, command)) {
      sheet.close();
      render();
      notice('Check the current status and try again.');
      return false;
    }
    if (persistent) {
      try {
        operations.push(command);
        stored = JSON.stringify({base:JSON.stringify(sample), operations});
        localStorage.setItem(storageKey, stored);
      } catch { storageWarning(); }
    }
    return true;
  }

  function timeLabel(seconds, detailed = false) {
    return new Date(seconds * 1000).toLocaleString('en-US', {
      hour:'numeric', minute:'2-digit',
      ...(detailed ? {month:'short', day:'numeric', second:'2-digit'} : {})
    });
  }

  function taskRow(item) {
    const job = !!item.agent;
    const active = job ? isRunning(item) : scheduled(item);
    const action = job ? 'cancelJob' : 'cancelReminder';
    const title = job ? item.title : item.text;
    const detail = job ? item.agent : timeLabel(item.dueAt, true);
    return `<div class="task ${active ? 'active' : ''}">
      ${icon(job ? 'task' : 'bell')}
      <div><b>${esc(title)}</b><small>${esc(detail)} · <span>${esc(item.status)}</span></small></div>
      ${active ? `<button data-go="${action}" data-id="${esc(item.id)}" aria-label="Cancel ${esc(title)}">Cancel</button>` : ''}
    </div>`;
  }

  function tracker() {
    const {jobs, reminders} = state.assistant;
    const items = [...jobs.filter(isRunning), ...reminders.filter(scheduled).sort((a,b) => a.dueAt - b.dueAt)];
    return `<section id="tracker">
      ${items.length ? items.map(taskRow).join('') : '<p>No jobs or reminders pending.</p>'}
      <button class="secondary wide" data-go="remind">${icon('bell',18)} Set a reminder</button>
      <p class="note">This sample runs in your browser. Come back here for results and reminders. Missed messages arrive when you reopen the page.</p>
    </section>`;
  }

  function reminderSheet() {
    const initial = new Date((now() + 600) * 1000);
    const local = new Date(initial.getTime() - initial.getTimezoneOffset() * 60000).toISOString().slice(0,16);
    show('Set a reminder', `<form id="remind">
      <label>Remind me to<input id="task" required maxlength="4000" placeholder="Check on the launch" autocomplete="off"></label>
      <label>Local time<input id="when" required type="datetime-local" value="${local}"></label>
      <p role="alert" id="error"></p>
      <button class="primary wide" type="submit">Remind me in chat</button>
      <p class="note">Reminders appear in this chat while it’s open or the next time you visit.</p>
    </form>`);
  }

  function chatMessage(message) {
    const {role, text, stamp, at, threadID, jobID, reminderID, offer, id} = message;
    const item = byID(state.threads, threadID);
    const job = byID(state.assistant.jobs, jobID);
    const reminder = byID(state.assistant.reminders, reminderID);
    const visibleOffer = offer === 'pending' && canWatch(state, item);
    const sourceLink = item && (role === 'alert' || role === 'result')
      ? `<button class="meta provenance" data-go="sources" data-id="${esc(item.id)}">
        ${markStack(item.sources.map(s => s.connectorID))}<span>${role === 'alert' ? 'Why now · ' : ''}${item.sources.length} sources</span>${icon('next',15)}
      </button>` : '';
    const actions = visibleOffer ? `<div class="actions">
      <button class="primary" data-go="acceptHelp" data-id="${esc(id)}">${icon('brief',18)} Prepare brief</button>
      <button class="secondary" data-go="dismissHelp" data-id="${esc(id)}">Not now</button></div>` : '';
    const label = {
      router:'Proactive', alert:'Important update', reminder:'Reminder', result:job?.title
    }[role];
    const byline = role === 'user' ? '' : `<div class="byline">
      ${role === 'router' ? brand : icon(role === 'result' ? 'brief' : 'bell',17)}
      ${esc(label)}<small>${esc(stamp || timeLabel(at))}</small></div>`;
    const status = role === 'router' && (job || reminder) ? taskRow(job || reminder) : '';
    const review = role === 'result' && item.status === 'review'
      ? `<button class="inline" data-go="thread" data-id="${esc(item.id)}">${mark(item.action.connectorID)} Review draft ${icon('next',16)}</button>` : '';
    return `<article class="message ${role}" data-message="${esc(id)}">
      ${byline}<p>${esc(text)}</p>${status}${sourceLink}${actions}${review}
    </article>`;
  }

  function chat() {
    const {jobs, reminders, messages} = state.assistant;
    const count = jobs.filter(isRunning).length + reminders.filter(scheduled).length;
    top.innerHTML = `<div class="bar chat-header">
      <button data-go="about">${brand}<span><b>Proactive</b><small>${esc(state.workspace)} · Sandbox</small></span></button>
      ${pill('tracker','Tasks and reminders, ' + count + ' active',icon('snooze',22) + (count ? `<span class="badge">${count}</span>` : ''))}
      ${pill('page','Activity',icon('inbox',23),'inbox')}
    </div>`;
    if (!$('#chat-log')) {
      stream.innerHTML = `<section id="chat-log" role="log" aria-label="Chat with Proactive">
        <div class="day">Today · ${esc(messages[0].stamp)}</div></section>`;
      bottom.innerHTML = `<div class="shortcuts">
          <button data-go="remind">${icon('bell',16)}Remind me</button>
          <button data-go="ask" data-id="What changed?">${icon('chat',16)}What changed?</button>
          <button data-go="ask" data-id="Prepare a meeting brief.">${icon('brief',16)}Meeting brief</button>
        </div>
        <form id="composer">
          <textarea aria-label="Message Proactive" maxlength="4000" rows="1" placeholder="Message Proactive…">${esc(questions.get('chat') || '')}</textarea>
          <button aria-label="Send message" type="submit">${icon('send',23)}</button>
        </form>`;
      resizeComposer();
    }
    // Keep focus and the draft intact when work completes or a reminder fires.
    const log = $('#chat-log');
    const previous = Array.from(log.querySelectorAll('.message'));
    messages.forEach((message, index) => {
      const html = chatMessage(message);
      if (rendered.get(previous[index]) === html) return;
      if (previous[index]) previous[index].outerHTML = html;
      else log.insertAdjacentHTML('beforeend', html);
      rendered.set(log.children[index + 1], html);
    });
    previous.slice(messages.length).forEach(el => el.remove());
  }

  function send(type, id, options = {}) {
    if (!change(type, id, options)) return;
    if (sheet.open) sheet.close();
    render({end:true});
    return true;
  }

  function catchUp() {
    const at = now();
    if (!state.assistant.watchingSince && !change('watch', null, {at})) return;
    if (!dueEvents(state, at).length) return;
    const follow = stream.scrollHeight - stream.clientHeight - stream.scrollTop < 52;
    if (!change('tick', null, {at})) return;
    if (page === 'chat' && !current()) render({end:follow, offset:stream.scrollTop});
    if ($('#tracker')) $('#tracker').outerHTML = tracker();
    if (page !== 'chat' || current() || !follow) notice('New message in Chat');
  }

  function header() {
    top.innerHTML = `<div class="bar">
      <button class="workspace" data-go="about">${brand}<b>${esc(state.workspace)}</b><span class="tag">Sandbox</span></button>
      ${page === 'inbox' ? pill('search','Search Activity',icon('search',22)) : pill('about','About this sandbox', icon('info'))}
    </div><h1>${names[page]}</h1>`;
    if (page !== 'inbox') return;
    if (search !== null) {
      top.insertAdjacentHTML('beforeend',`<div class="search">
        <label>${icon('search',18)}<input type="search" id="query" aria-label="Search all threads" value="${esc(search)}" placeholder="Search all threads"></label>
        <button data-go="cancel-search">Cancel</button></div>`);
    } else {
      const count = state.threads.filter(item => item.status === 'review' || item.status === 'active').length;
      top.insertAdjacentHTML('beforeend',`<div class="filters">${[['open','Open '+count],['snoozed','Snoozed'],['done','Done']].map(([id,title]) =>
        `<button data-go="filter" data-id="${id}" aria-pressed="${id === filter}">${title}</button>`).join('')}</div>`);
    }
  }

  function itemRow(thread) {
    const action = thread.action;
    const ready = thread.status === 'review';
    const last = thread.messages.at(-1);
    const blocked = ready && blockedBy(state, thread);
    const icons = thread.sources.map(s => s.connectorID);
    const label = action && ready ? (blocked ? 'Review access' : action.destination) : flow(thread).name;
    return `<button class="item ${ready ? 'review' : ''}" data-go="thread" data-id="${esc(thread.id)}">
      <span class="space"><b>${esc(thread.title)}</b><small>${esc(thread.stamp)}</small></span>
      <span class="preview">${esc(last?.text || thread.summary)}</span>
      <span class="space meta">${markStack(icons)}<span>${esc(label)}</span>
      ${ready ? '<strong>Review</strong>' : ''}${icon('next',15)}</span></button>`;
  }

  function inbox() {
    const groups = {review:'Needs review', active:'Updates', snoozed:'Until you resume', done:'Completed'};
    const query = search?.trim().toLowerCase();
    const matches = item => !query || [item.title, item.summary, flow(item).name, item.reason,
      item.action?.destination, item.action?.body, ...item.messages.map(m => m.text),
      ...item.sources.flatMap(s => [app(s.connectorID).name, s.title, s.excerpt])]
      .some(text => text?.toLowerCase().includes(query));
    let rows = '';
    for (const [status, label] of Object.entries(groups)) {
      if (search === null && (filter === 'open' ? !['review','active'].includes(status) : filter !== status)) continue;
      const items = state.threads.filter(item => item.status === status && matches(item));
      if (!items.length) continue;
      rows += `<section class="group"><h2>${esc(label)}<span>${items.length}</span></h2>${items.map(itemRow).join('')}</section>`;
    }
    stream.innerHTML = rows || `<div class="empty">${icon(filter === 'snoozed' ? 'snooze' : 'inbox',35)}
      <h3>${search !== null ? 'No matching threads' : filter === 'snoozed' ? 'Nothing snoozed' : 'You’re all caught up'}</h3>
      <p>${search !== null ? 'Try a project, person or source.' : filter === 'snoozed' ?
        'Use the clock in a thread to set it aside until you resume it.' : 'Try another view or explore your workflows.'}</p></div>`;
  }

  function preferences() {
    const apps = page === 'connectors';
    stream.innerHTML = `<p class="intro">${apps ?
      'Sample permissions only. These switches never connect to a real account.' :
      'Pausing a workflow stops new alerts, briefs and approvals for it. Existing messages stay in Activity.'}</p>
      <section class="preferences">${state[page].map(item => {
        const missing = item.connectorIDs?.filter(id => !app(id)?.enabled) || [];
        const names = item.connectorIDs?.map(id => app(id)?.name);
        return `<article class="setting ${apps ? 'app' : ''}">
          ${apps ? mark(item.id) : ''}
          <div><h3>${esc(item.name)}</h3><p>${esc(apps ? item.scope : item.description)}</p></div>
          <button data-go="toggle" data-id="${esc(item.id)}" role="switch" aria-label="${esc(item.name)}" aria-checked="${item.enabled}"><span></span></button>
          ${apps ? '' : `<button class="meta links" data-go="page" data-id="connectors">${markStack(item.connectorIDs)}
            <span>${missing.length ? 'Missing '+esc(missing.map(id => app(id).name).join(', ')) : esc(names.join(', '))}</span>${icon('next',15)}</button>`}
        </article>`;
      }).join('')}</section>`;
  }

  const destination = action => `<div class="destination">${mark(action.connectorID)}<div>
    <small>${esc(app(action.connectorID).name)} · ${esc(action.verb)}</small><b>${esc(action.destination)}</b></div></div>`;

  function proposal(item) {
    if (!item.action) return '';
    const editable = item.status === 'review';
    const block = editable && blockedBy(state, item);
    return `<article class="draft">
      <div class="space">${destination(item.action)}
        ${editable ? pill('edit','Edit draft',icon('edit',19)) : '<small>Draft</small>'}</div>
      <p class="body">${esc(drafts.get(item.id) || item.action.body)}</p>
      ${editable ? `<div class="actions">
        <button data-go="decline" class="secondary">Decline</button>
        <button data-go="approve" class="primary" ${block ? 'disabled' : ''}>Review draft ${icon('arrow',18)}</button>
      </div>` : ''}</article>`;
  }

  function thread(item) {
    const done = item.status === 'done';
    const snoozed = item.status === 'snoozed';
    const block = blockedBy(state, item);
    top.innerHTML = `<div class="bar thread-header">
      ${pill('back',page === 'chat' ? 'Back to chat' : 'Back to Activity',icon('back',24))}
      <div><b>${esc(flow(item).name)}</b><small>Sandbox</small></div>
      ${done ? icon('check') : snoozed ? pill('resume','Resume',icon('resume')) : pill('snooze','Snooze',icon('snooze',22))}
    </div>`;
    stream.innerHTML = `<section class="conversation">
      <h1>${esc(item.title)}</h1>
      <div class="byline">${brand}Proactive <small>${esc(item.stamp)}</small></div>
      <p>${esc(item.summary)}</p>
      <button class="meta provenance" data-go="sources">
        ${markStack(item.sources.map(s => s.connectorID))}
        <span>Why now · ${item.sources.length} source${item.sources.length !== 1 ? 's' : ''}</span>${icon('next',16)}
      </button>
      ${proposal(item)}
      ${item.messages.map(m => m.role === 'receipt'
        ? `<p class="receipt">${icon('check',20)}${esc(m.text)}</p>`
        : `<div class="message ${m.role === 'user' ? 'user' : 'router'}">
          ${m.role === 'user' ? '' : '<div class="byline">'+brand+'Proactive</div>'}<p>${esc(m.text)}</p></div>`).join('')}
    </section>`;
    if (done) {
      bottom.innerHTML = `<button data-go="back" class="wide">${icon('back')} Back to ${page === 'chat' ? 'chat' : 'Activity'}</button>`;
    } else if (snoozed) {
      bottom.innerHTML = '<button class="wide" data-go="resume">Resume thread</button>';
    } else if (block) {
      bottom.innerHTML = `<button data-go="page" data-id="${block.page}" class="inline">${icon('lock',17)}${esc(block.message)}${icon('next',16)}</button>`;
    } else {
      bottom.innerHTML = `<form id="composer">
        <textarea aria-label="Ask about this thread" maxlength="4000" rows="1" placeholder="Ask about this thread…">${esc(questions.get(item.id) || '')}</textarea>
        <button aria-label="Send question" type="submit">${icon('send',23)}</button>
      </form>`;
      resizeComposer();
    }
  }

  function render({end = false, offset = 0} = {}) {
    $('#phone').classList.toggle('chat', page === 'chat' && !current());
    if (current()) thread(current());
    else if (page === 'chat') chat();
    else {
      header();
      if (page === 'inbox') inbox();
      else preferences();
      bottom.innerHTML = menu();
    }
    stream.scrollTop = end ? stream.scrollHeight : offset;
  }

  function resizeComposer() {
    const field = $('#composer textarea');
    if (!field) return;
    field.style.height = 'auto';
    field.style.height = field.scrollHeight + 'px';
    $('#composer button').disabled = !field.value.trim();
  }

  function show(title, content, confirm = '') {
    sheet.innerHTML = `<div class="bar"><h2 id="sheet-title">${esc(title)}</h2>
      ${pill('close','Close',icon('close'))}</div>
      <div class="inside">${content}</div>
      ${confirm ? `<button class="primary" data-go="confirm">${esc(confirm)}</button>` : ''}`;
    sheet.showModal();
    $('.inside').scrollTop = 0;
  }

  function sources(item) {
    show('Why now', `<p>${esc(item.reason)}</p><h3>Source excerpts</h3>
      ${item.sources.map(s => `<article class="source">
        <div class="byline">${mark(s.connectorID)}${esc(app(s.connectorID).name)}<small>${esc(s.stamp)}</small></div>
        <b>${esc(s.title)}</b><p>${esc(s.excerpt)}</p></article>`).join('')}`);
  }

  function decision(item, action) {
    const body = drafts.get(item.id) || item.action?.body;
    sheet.dataset.decision = action;
    sheet.dataset.revision = state.revision;
    if (action === 'edit') {
      show('Edit draft', `${destination(item.action)}<textarea maxlength="4000" id="editor" aria-label="Draft text" rows="8">${esc(body)}</textarea>
      <small>Edits stay in this tab until you approve.</small>`, 'Save draft');
      $('#editor').focus();
    } else if (action === 'approve') {
      if (blockedBy(state, item)) return;
      show('Review draft', `${destination(item.action)}
        <p class="body">${esc(body)}</p>
        <h3>Connector scope</h3><p>${esc(app(item.action.connectorID).scope)}</p>
        <p class="note">${icon('lock',18)}Only this draft is approved. Nothing will be sent from this sandbox.</p>`, 'Approve in sandbox');
    } else if (action === 'decline') {
      show('Decline this draft?', `<p>This closes the request for ${esc(item.action.destination)}. Nothing will be sent.</p>`, 'Decline draft');
    } else if (action === 'snooze') {
      show('Snooze thread?', '<p>This moves the thread to Snoozed until you resume it. You can find it in Activity.</p>', 'Move to Snoozed');
    } else if (action === 'reset') {
      show('Reset sandbox?', '<p>This clears local messages, jobs, reminders and decisions. The Mac workspace stays unchanged.</p>', 'Reset sample data');
    }
  }

  function confirm() {
    const type = sheet.dataset.decision;
    if (type === 'reset') {
      if (persistent) {
        try { localStorage.removeItem(storageKey); stored = null; }
        catch { storageWarning(); }
      }
      state = copy(sample);
      operations = [];
      drafts.clear();
      questions.clear();
      sheet.close();
      stream.replaceChildren();
      navigate('chat');
      catchUp();
      return;
    }
    const item = current();
    if (type === 'edit') {
      const value = $('#editor').value;
      if (!value.trim()) return;
      drafts.set(item.id, value);
      sheet.close();
      render({offset:stream.scrollTop});
      notice('Draft updated in this tab');
      return;
    }
    const text = type === 'approve' ? (drafts.get(item.id) || item.action?.body) : undefined;
    if (!change(type, item.id, {text, revision:Number(sheet.dataset.revision)})) return;
    sheet.close();
    if (type === 'snooze') {
      threadID = null;
      render({offset:inboxScroll});
      notice('Moved to Snoozed');
      return;
    }
    drafts.delete(item.id);
    questions.delete(item.id);
    notice('');
    render({end:true});
  }

  function navigate(next) {
    threadID = null;
    page = next;
    search = null;
    filter = 'open';
    render({end:page === 'chat'});
  }
  document.addEventListener('click', event => {
    const button = event.target.closest('[data-go]');
    if (!button) return;
    const {go, id} = button.dataset;
    switch (go) {
      case 'page': navigate(id); break;
      case 'ask': send('chat', null, {text:id}); break;
      case 'tracker': show('Tasks and reminders', tracker()); break;
      case 'remind': reminderSheet(); break;
      case 'acceptHelp': case 'dismissHelp': case 'cancelJob': case 'cancelReminder':
        send(go, id);
        break;
      case 'filter': filter = id; render(); break;
      case 'search': search = ''; render(); $('#query').focus(); break;
      case 'cancel-search': search = null; render(); break;
      case 'thread':
        inboxScroll = stream.scrollTop;
        threadID = id;
        render({end: current().status === 'done' && current().messages.length > 0});
        break;
      case 'back': threadID = null; render({offset:inboxScroll}); break;
      case 'about':
        show('Sample workspace', `<p>Explore work from ${esc(state.workspace)} in a local sandbox. The sample uses saved excerpts and scripted replies. It can’t connect accounts or send messages.</p>
          <p>Jobs and alerts are simulated. Reminders appear in this chat while it’s open or when you return.</p>
          <p>Progress stays in this browser. The Mac app has a separate workspace. Use fictional details only.</p>
          <button class="secondary wide" data-go="reset">Reset sample data</button>`);
        break;
      case 'reset': sheet.close(); decision(null, go); break;
      case 'close': sheet.close(); break;
      case 'sources': sources(id ? byID(state.threads, id) : current()); break;
      case 'edit': case 'approve': case 'decline': case 'snooze':
        decision(current(), go);
        break;
      case 'confirm': confirm(); break;
      case 'resume':
        if (change('resume', threadID)) {
          filter = 'open';
          render();
          notice('Back in Open');
        }
        break;
      case 'toggle': {
        const target = byID(state[page], id);
        const enabled = !target.enabled;
        if (!change(page, id, {enabled})) return;
        const offset = stream.scrollTop;
        preferences();
        stream.scrollTop = offset;
        const active = Array.from(stream.querySelectorAll('[role="switch"]')).find(el => el.dataset.id === id);
        active.focus({preventScroll:true});
        const status = page === 'connectors' ? (enabled ? 'connected in sandbox' : 'disconnected') : (enabled ? 'resumed' : 'paused');
        notice(target.name + ' ' + status);
        break;
      }
    }
  });

  document.addEventListener('input', ({target}) => {
    if (target.id === 'query') {
      search = target.value;
      inbox();
      stream.scrollTop = 0;
    } else if (target.id === 'editor') {
      $('#sheet .primary').disabled = !target.value.trim();
    } else if (target.closest('#composer')) {
      questions.set(threadID || 'chat', target.value);
      resizeComposer();
    }
  });
  document.addEventListener('submit', event => {
    if (event.target.id === 'remind') {
      event.preventDefault();
      const text = $('#task').value.trim();
      const dueAt = Math.floor(new Date($('#when').value).getTime() / 1000);
      if (!text || !validDelay(dueAt, now())) {
        $('#error').textContent = 'Enter a reminder and choose a time in the next year.';
        return;
      }
      send('schedule', null, {text, dueAt});
      return;
    }
    if (event.target.id !== 'composer') return;
    event.preventDefault();
    const field = $('#composer textarea');
    const text = field.value;
    if (!current()) {
      if (text.trim() && send('chat', null, {text})) {
        questions.delete('chat');
        field.value = '';
        resizeComposer();
      }
      return;
    }
    if (!text.trim() || !change('reply', threadID, {text})) return;
    questions.delete(threadID);
    render({end:true});
  });
  document.addEventListener('keydown', event => {
    if (event.key === 'Enter' && !event.shiftKey && !event.isComposing && event.target.closest('#composer')) {
      event.preventDefault();
      $('#composer').requestSubmit();
    }
  });

  function fit() {
    const viewport = window.visualViewport;
    if (!viewport || Math.abs(viewport.scale - 1) > 0.01) return;
    const follow = stream.scrollHeight - stream.clientHeight - stream.scrollTop < 48;
    const style = document.body.style;
    style.setProperty('--height', viewport.height+'px');
    style.setProperty('--offset', viewport.offsetTop+'px');
    document.body.classList.toggle('typing', innerHeight - viewport.height > 100);
    if (follow && (current() || page === 'chat')) stream.scrollTop = stream.scrollHeight;
    if (sheet.open && document.activeElement.id === 'editor') {
      document.activeElement.scrollIntoView({block:'nearest'});
    }
  }
  state = readState();
  render({end:true});
  fit();
  catchUp();
  window.setInterval(catchUp, 1000);
  document.addEventListener('visibilitychange', () => { if (!document.hidden) catchUp(); });
  window.visualViewport?.addEventListener('resize', fit);
  window.visualViewport?.addEventListener('scroll', fit);
  window.addEventListener('resize', resizeComposer);
  window.addEventListener('storage', event => {
    if (!persistent || (event.key !== storageKey && event.key !== null)) return;
    sheet.close();
    drafts.clear();
    state = readState();
    render({end:page === 'chat' && !current()});
    notice('Updated from another tab');
  });
  if (location.protocol !== 'file:' && isSecureContext && 'serviceWorker' in navigator) {
    navigator.serviceWorker.register('phone-sw.js', {scope:'./phone.html'})
      .catch(() => { /* The online shell remains usable. */ });
  }
}

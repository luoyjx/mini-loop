'use strict';

const storageKey = 'proactive:phone:bots:v1';
const greeting = 'Hi, I’m Proactive. What are we working on?';
const connectedGreeting = greeting + ' Ask “What can you do?” to get started.';
const legacyKey = 'proactive:phone:work:v1';
const revisionID = () => crypto.getRandomValues(new Uint32Array(4)).join('-');
const now = () => Math.floor(Date.now() / 1000);
const selected = state => state.bots.find(bot => bot.id === state.selectedID);
const folded = name => name.normalize('NFC').toUpperCase().toLowerCase();
const validName = name => !!name && name.length <= 48 && !/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/u.test(name);

function load(raw, legacy, sample, at = now()) {
  if (raw !== null && raw !== undefined) {
    const state = JSON.parse(raw);
    const ids = new Set();
    const names = new Set();
    if (state.version !== 1 || !Array.isArray(state.bots) || !selected(state)) throw new Error('Invalid bot list');
    for (const bot of state.bots) {
      if (typeof bot.id !== 'string' || !bot.id || ids.has(bot.id) || typeof bot.name !== 'string' ||
          !validName(bot.name) || bot.name.trim() !== bot.name || names.has(folded(bot.name)) ||
          typeof bot.draft !== 'string' || !Array.isArray(bot.messages) ||
          !bot.messages.every(m => ['bot','user'].includes(m.role) && typeof m.text === 'string') || !validateFollowUps(bot) || !projectRules.valid(bot)) {
        throw new Error('Invalid conversation');
      }
      ids.add(bot.id);
      names.add(folded(bot.name));
    }
    return state;
  }
  const messages = legacy && sample ? legacyHistory(legacy, sample) : [];
  if (!messages.length) messages.push({role:'bot', text:greeting, at});
  return {version:1, selectedID:'proactive', bots:[{id:'proactive', name:'Proactive', messages, draft:''}]};
}

function nameError(state, input, editingID = null) {
  const name = input.trim();
  if (!validName(name)) return 'Choose a name of up to 48 characters.';
  if (state.bots.some(bot => bot.id !== editingID && folded(bot.name) === folded(name))) return 'A bot already has this name.';
  return '';
}

function createBot(state, input) {
  if (nameError(state, input)) return false;
  const used = new Set(state.bots.map(bot => bot.id));
  let number = used.size;
  while (used.has('bot-' + number)) number++;
  const id = 'bot-' + number;
  state.bots.unshift({id, name:input.trim(), messages:[], draft:''});
  state.selectedID = id;
  return true;
}

function renameBot(state, id, input) {
  const bot = state.bots.find(bot => bot.id === id);
  if (!bot || bot.name === input.trim() || nameError(state, input, id)) return false;
  bot.name = input.trim();
  return true;
}

function selectBot(state, id) {
  if (!state.bots.some(bot => bot.id === id)) return false;
  state.selectedID = id;
  return true;
}

// A switch only changes the next bot to open. A later send, rename or
// creation supersedes that hint, even after a crash before any cleanup.
function selectionStore(storage) {
  const key = 'proactive:phone:selection:v1';
  let revision = null, persistedID;
  function bind(snapshot, reopen = false) {
    revision = snapshot.historyRevision ?? null;
    persistedID = snapshot.selectedID;
    if (reopen) selectBot(snapshot, preferred());
  }
  function preferred() {
    try {
      const saved = JSON.parse(storage().getItem(key));
      if (saved?.revision === revision) return saved.id;
    } catch { /* A damaged selection can never hide a valid transcript. */ }
    return persistedID;
  }
  function remember(id) {
    storage().setItem(key, JSON.stringify({id, revision}));
  }
  return {bind, remember, preferred};
}

// Keep the local reply rules aligned with ProactiveDomain/BotReply.swift.
// The only context supplied is the selected bot's previous user messages.
const note = text => text.match(/^(?:remember that |记住[：:])(.+)$/is)?.[1].trim();

const months = 'january february march april may june july august september october november december'.split(' ');
const subjectKey = subject => subject.toLowerCase().replace(/ +/g, ' ').replace(/^the /, '');

// Keep independent keys when the same item has both a date and an owner.
function ownerSubject(subject) {
  const key = subjectKey(subject);
  if (/^(it|this|that|them|the)$/.test(key) || /(^| )(?:and|or|owns|but)( |$)/.test(key)) return null;
  return key;
}

function namedOwner(detail) {
  const match = detail?.match(/^(\p{Lu}[\p{L}\p{M}'’-]*(?: \p{Lu}[\p{L}\p{M}'’-]*){0,2}) (?:(?:now )?owns|is (?:now )?responsible for) ([A-Za-z0-9][A-Za-z0-9 -]*?)\.?$/u);
  if (!match) return null;
  const [, person, subject] = match;
  const item = ownerSubject(subject);
  if (!item || /(^| )(?:i|we|he|she|they|who|nobody|no|someone|anyone|and|or|the)( |$)/i.test(person)) return null;
  return {key:'owner:' + item, detail:person + ' owns ' + subject + '.',
    confirmation:'Got it. ' + person + ' now owns ' + subject + '.'};
}

// Only a single, named US date is replaceable.
function namedDate(detail) {
  const match = detail?.match(/^([a-z0-9][a-z0-9 -]* date) is (?:now )?(([a-z]+) ([0-9]{1,2})(?:, ([0-9]{4}))?)\.?$/i);
  if (!match) return null;
  const [, subject, value, month, day, year = '2000'] = match;
  const leap = year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0);
  const days = [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
  if (!(year > 0 && day > 0 && day <= days[months.indexOf(month.toLowerCase())])) return null;
  if (/ owns /i.test(subject)) return null;
  return {key:'date:' + subjectKey(subject), detail:subject + ' is ' + value + '.',
    confirmation:'Updated. I’ll use ' + value + ' for ' + subject + '.'};
}

const factFor = detail => detail ? namedOwner(detail) || namedDate(detail) : null;
const correction = text => factFor(text.trim().match(/^(?:actually, |correction: )(.+)$/i)?.[1]);
const normalized = text => text.toLowerCase().replaceAll('’', "'").replace(/^[.,!?。，！？ ]+|[.,!?。，！？ ]+$/g, '');

// Pad word boundaries so Atlas matches "Atlas: kickoff" but never AtlasX.
function topicWords(text) {
  const words = text.toLowerCase().normalize('NFC').match(/[\p{L}\p{M}\p{N}]+/gu);
  return words ? ' ' + words.join(' ') + ' ' : '';
}

function memoryQuestion(words) {
  const prefix = 'what do you remember about ';
  if (words.startsWith(prefix)) {
    const phrase = topicWords(words.slice(prefix.length));
    return phrase ? 'topic:' + phrase : null;
  }
  const date = words.match(/^(?:what is|what's|when is) ([a-z0-9][a-z0-9 -]* date)$/)?.[1];
  if (date) return 'date:' + subjectKey(date);
  const owner = words.match(/^(?:who owns|who(?: is|'s) (?:responsible for|the owner of)) ([a-z0-9][a-z0-9 -]*)$/)?.[1];
  const item = owner && ownerSubject(owner);
  return item ? 'owner:' + item : null;
}

function memory(previous = []) {
  const notes = [], facts = new Map(), writes = [];
  function add(message) {
    if (message.memoryForgotten) return;
    const explicit = message.memoryDetail ?? note(message.text.trim());
    // Only accepted corrections have a marker. Never upgrade old casual chat.
    const change = message.dateCorrection === true || message.ownerCorrection === true;
    const fact = change ? correction(message.text) : factFor(explicit);
    const slot = fact ? facts.get(fact.key) : undefined;
    if (slot === undefined && !explicit) return;
    const index = slot ?? notes.length;
    const entry = {detail:slot === undefined ? explicit : fact.detail, source:message, index};
    if (fact) facts.set(fact.key, index);
    notes[index] = entry;
    writes.push(entry);
  }
  function latest(phrase, limit) {
    const hits = [];
    for (let i = writes.length - 1; i >= 0; i--) {
      const entry = writes[i];
      if (notes[entry.index] !== entry) continue;
      entry.words ??= topicWords(entry.detail);
      if (!entry.words.includes(phrase)) continue;
      hits.push(entry);
      if (hits.length === limit) break;
    }
    return hits;
  }
  function answer(key) {
    if (key.startsWith('topic:')) {
      const hits = latest(key.slice(6), 4);
      if (!hits.length) return null;
      const shown = hits.slice(0, 3);
      const hint = hits.length > 3 ? '\n\nShowing the 3 most recent matches.' : '';
      const text = hits.length === 1 ? hits[0].detail : shown.map(n => '• ' + n.detail).join('\n') + hint;
      return {text, sources:shown.map(n => n.source)};
    }
    const entry = notes[facts.get(key)];
    if (!entry) return null;
    const text = entry.detail;
    return {text:text[0].toUpperCase() + text.slice(1), sources:[entry.source]};
  }
  previous.forEach(add);
  return {notes, add, answer, latest};
}

// Shared with the independent Router. Only explicit notes and accepted
// corrections can reach a brief. Keep the original message indices for citations.
function currentNotes(bot, topic = '') {
  const phrase = topicWords(topic);
  if (topic && !phrase) return [];
  const history = memory();
  bot.messages.forEach((message, index) => {
    if (message.role === 'user') history.add({...message, index});
  });
  return history.latest(phrase, 100).map(({detail, source}) => ({text:detail, index:source.index}));
}

// Replay only this bot's user messages in order. An older answer cites the
// exact note it used at that point, even after another change to the same fact.
function memorySources(messages, start = 0, end = messages.length) {
  const sources = new Map();
  // Look for questions only on this page. Replay older notes only when
  // a visible answer needs them, including a question just before the page.
  const questions = new Map();
  for (let i = Math.max(start, 1); i < end; i++) {
    const message = messages[i], previous = messages[i - 1];
    if (message.role !== 'bot' || message.stamp) continue;
    if (Array.isArray(message.briefSources)) {
      const notes = message.briefSources.filter(n => n < i && messages[n]?.role === 'user').map(n => messages[n]);
      if (notes.length) sources.set(i, notes);
      continue;
    }
    if (previous.role !== 'user') continue;
    const key = memoryQuestion(normalized(previous.text));
    if (key) questions.set(i, key);
  }
  if (!questions.size) return sources;
  const history = memory();
  for (let i = 0; i < end; i++) {
    const message = messages[i];
    if (message.role === 'user') {
      history.add(message);
    } else if (questions.has(i)) {
      const answer = history.answer(questions.get(i));
      if (answer?.text === message.text) sources.set(i, answer.sources);
    }
  }
  return sources;
}

function followUpTime(at) {
  const date = new Date(at * 1000);
  return date.toLocaleDateString('en-US', {month:'short', day:'numeric', year:'numeric'}) +
    ' at ' + date.toLocaleTimeString('en-US', {hour:'numeric', minute:'2-digit', second:'2-digit'});
}

function afterDelay(at, count, unit) {
  const seconds = Number(count) * {s:1, m:60, h:3600, d:86400}[unit[0].toLowerCase()];
  return seconds > 0 && seconds <= 365 * 86400 ? at + seconds : null;
}

function localDue(at, tomorrow, hour, minute) {
  const day = new Date(at * 1000);
  const due = new Date(day.getFullYear(), day.getMonth(), day.getDate() + Number(tomorrow), hour, minute);
  // Reject nonexistent wall times during a spring-forward transition.
  if (due.getHours() !== hour || due.getMinutes() !== minute || due.getTime() <= at * 1000) return null;
  return due.getTime() / 1000;
}

// Rebuild the current notes once per batch, just before posting. Keep absolute
// source positions so later corrections never change a delivered brief.
function briefWriter(bot, at) {
  const history = memory();
  bot.messages.forEach((message, index) => {
    if (message.role === 'user') history.add({...message, index});
  });
  return topic => {
    const answer = history.answer('topic:' + topicWords(topic));
    const summary = answer?.text ?? 'I don’t have any saved notes about that in this chat.';
    return {role:'bot', text:topic + ' brief\n' + summary, at, briefSources:answer?.sources.map(m => m.index) ?? []};
  };
}

const projectRules = typeof module === 'object' && module.exports ? require('./phone-projects.js') :
  typeof phoneProjects !== 'undefined' ? phoneProjects : null;

function projectsFor(bot) {
  let history;
  return projectRules.project(bot, topic => {
    if (!history) {
      history = memory();
      bot.messages.forEach((message, index) => {
        if (message.role === 'user') history.add({...message, index});
      });
    }
    return history.latest(topicWords(topic), 3).map(n => n.source.index);
  });
}

// Called only on a new submission, before appending either message of the pair.
// Loading old chat, seeing a note or posting a reminder never executes commands.
function followUpReply(bot, text, at) {
  const respond = text => ({role:'bot', text, at});
  function save(title, due, isBrief, onlyIfChanged = false) {
    const id = bot.messages.length + 1;
    const state = due === null ? 'offered' : 'scheduled';
    const item = {id, botID:bot.id, messageID:id, state, title, due, isBrief};
    if (onlyIfChanged) item.baseline = briefWriter(bot, at)(title).text;
    bot.followUps = [...(bot.followUps ?? []), item];
    if (due === null) return respond('Want me to remind you to follow up?');
    if (onlyIfChanged) return respond('I’ll check the latest ' + title + ' notes in this chat on ' +
      followUpTime(due) + ' or when you reopen the page. I’ll only post a brief if the summary changes.');
    const label = isBrief ? title + ' brief scheduled' : 'Reminder set';
    return respond(label + ' for ' + followUpTime(due) + '. I’ll post it in this chat, or when you reopen the page if it’s closed.');
  }
  if (/^(?:what are my reminders\??|list reminders\.?)$/i.test(text)) {
    const pending = scheduledFollowUps(bot);
    return respond(pending.length ? pending.map(item =>
      '• ' + followUpTime(item.due) + ' — ' + item.title + (item.isBrief ? ' brief' : '') +
      (item.baseline ? ' (only if changed)' : '')
    ).join('\n') : 'No reminders scheduled in this chat.');
  }
  if (/^remind me(?: |$)/i.test(text)) {
    const delay = text.match(/^remind me in ([0-9]+) (seconds?|minutes?|hours?|days?) to (.+)$/i);
    const clock = text.match(/^remind me (today|tomorrow) at (0?[1-9]|1[0-2])(?::([0-5][0-9]))? (am|pm) to (.+)$/i);
    const title = (delay?.[3] ?? clock?.[5] ?? '').trim();
    const due = delay ? afterDelay(at, delay[1], delay[2]) : clock && localDue(at,
      clock[1].toLowerCase() === 'tomorrow', Number(clock[2]) % 12 + (/pm/i.test(clock[4]) ? 12 : 0), Number(clock[3] ?? 0));
    if (due !== null && /[\p{L}\p{N}]/u.test(title) && !/\p{Cc}/u.test(title)) return save(title, due, false);
    return respond('No reminder set. Try “Remind me in 15 minutes to check the draft” or “Remind me tomorrow at 9:30 AM to call Legal.” Use a future time within 365 days.');
  }
  if (/^brief me on(?: |$)/i.test(text)) {
    const brief = text.match(/^brief me on ([\p{L}\p{N}][\p{L}\p{N} '&’\-]*?)(?: in ([0-9]+) (seconds?|minutes?|hours?|days?)( if anything changes)?)?\.?$/iu);
    const topic = brief?.[1].trim();
    if (topic && !/\b(in|at|today|tomorrow|if)\b/i.test(topic)) {
      if (!brief[2]) return briefWriter(bot, at)(topic);
      const due = afterDelay(at, brief[2], brief[3]);
      if (due !== null) return save(topic, due, true, !!brief[4]);
    }
    return respond('No brief scheduled. Try “Brief me on Atlas” or “Brief me on Atlas in 5 minutes.”');
  }
  if (/^(?:你在跟进什么|我在跟进什么|我有哪些项目|what are my projects|what are you working on|list projects)[?？。.]?$/i.test(text)) {
    return respond(projectRules.summary(bot,projectsFor(bot),/^[你我]/.test(text)));
  }
  const project = projectRules.turn(bot, text, at, {save,notes:currentNotes,change:changeFollowUp});
  if (project) return project;
  const waiting = text.match(/^i['’]m waiting for ([\p{L}\p{N}][\p{L}\p{N} '&’\-]*)\.?$/iu);
  if (waiting && !/\b(no|not|never|nothing|nobody|without|but|unless|except)\b|n['’]t\b/i.test(waiting[1])) {
    return save('Follow up with ' + waiting[1].trim(), null, false);
  }
  return null;
}

function scheduledFollowUps(bot, through = Infinity) {
  return (bot.followUps ?? []).filter(item => item.botID === bot.id && item.state === 'scheduled' && item.due <= through)
    .sort((a, b) => a.due - b.due || a.id - b.id);
}

function changeFollowUp(bot, item, action, at) {
  const current = bot.followUps?.find(row => row.id === item?.id);
  if (!current || current.botID !== bot.id || current.botID !== item.botID ||
      current.messageID !== item.messageID || current.state !== item.state || current.due !== item.due ||
      current.title !== item.title || current.isBrief !== item.isBrief || current.baseline !== item.baseline) return false;
  let state, due = item.due, baseline = item.baseline;
  switch (item.state + '/' + action) {
    case 'offered/hour': case 'scheduled/hour': state = 'scheduled'; due = at + 3600; break;
    case 'offered/tomorrow': case 'scheduled/tomorrow':
      state = 'scheduled';
      due = localDue(at, true, 9, 0);
      if (due === null) return false;
      break;
    case 'offered/dismiss': state = 'dismissed'; break;
    case 'scheduled/cancel': state = 'canceled'; baseline = null; break;
    case 'delivered/snooze': state = 'scheduled'; due = at + 900; break;
    case 'delivered/done': state = 'done'; break;
    default: return false;
  }
  bot.followUps = bot.followUps.map(row => row === current ? {...current, state, due, baseline} : row);
  return true;
}

function deliverFollowUps(bot, at) {
  const pending = scheduledFollowUps(bot, at);
  if (!pending.length) return 0;
  const completed = new Map(), messages = [];
  let brief;
  for (const item of pending) {
    if (item.isBrief) brief ??= briefWriter(bot, at);
    const message = item.isBrief ? brief(item.title) : {role:'bot', text:'Reminder: ' + item.title, at};
    // Changes to citation positions alone should not interrupt the user.
    if (item.isBrief && message.text === item.baseline) {
      completed.set(item, {...item, state:'unchanged', baseline:null});
      continue;
    }
    const messageID = bot.messages.length + messages.length;
    completed.set(item, {...item, state:'delivered', messageID, baseline:null});
    messages.push({...message, followUpDelivery:true});
  }
  if (messages.length) bot.messages = bot.messages.concat(messages);
  bot.followUps = bot.followUps.map(item => completed.get(item) ?? item);
  return messages.length;
}

function validateFollowUps(bot) {
  if (bot.followUps !== undefined && !Array.isArray(bot.followUps)) return false;
  const controls = new Set();
  for (const item of bot.followUps ?? []) {
    if (!item || item.botID !== bot.id || typeof item.isBrief !== 'boolean' ||
        typeof item.title !== 'string' || !item.title.trim() || item.title.length > messageLimit) return false;
    const {id, messageID, state, due} = item;
    const first = bot.messages[id], current = bot.messages[messageID];
    if (!Number.isSafeInteger(id) || !Number.isSafeInteger(messageID) || id > messageID ||
        controls.has(id) || controls.has(messageID) || bot.messages[id - 1]?.role !== 'user' ||
        first?.role !== 'bot' || first.followUpDelivery || current?.role !== 'bot') return false;
    controls.add(id).add(messageID);
    if (messageID !== id && (!current.followUpDelivery || item.isBrief !== Array.isArray(current.briefSources))) return false;
    if (item.baseline != null && (state !== 'scheduled' || !item.isBrief || messageID !== id ||
        typeof item.baseline !== 'string' || !item.baseline.startsWith(item.title + ' brief\n'))) return false;
    if (state === 'unchanged' && (!item.isBrief || messageID !== id)) return false;
    if (state === 'offered' || state === 'dismissed') {
      if (due !== null || item.isBrief || messageID !== id) return false;
    } else if (!['scheduled','canceled','delivered','done','unchanged'].includes(state) || !Number.isFinite(due) ||
               Math.abs(due) > 8640000000000 || (messageID === id && (state === 'delivered' || state === 'done'))) return false;
  }
  return bot.messages.every((message, index) => {
    if (message.followUpDelivery !== undefined && (message.followUpDelivery !== true || message.role !== 'bot')) return false;
    const sources = message.briefSources;
    if (sources === undefined) return true;
    return message.role === 'bot' && Array.isArray(sources) && sources.length <= 3 && sources.every((id, i) => {
      const source = bot.messages[id];
      return Number.isSafeInteger(id) && id < (i ? sources[i - 1] : index) && source?.role === 'user' &&
        !!(note(source.text.trim()) || source.dateCorrection === true || source.ownerCorrection === true);
    });
  });
}

function reply(message, name, previous, onFallback) {
  const text = message.text;
  const words = normalized(text);
  const last = previous.at(-1)?.text;
  const excerpt = value => {
    const characters = Array.from(value);
    return characters.length > 120 ? characters.slice(0,120).join('') + '…' : value;
  };
  switch (words) {
    case 'hi': case 'hey': case 'hello': case 'good morning': case 'good afternoon': case 'good evening':
    case 'hi ' + name.toLowerCase(): case 'hello ' + name.toLowerCase():
      return 'Hi! I’m ' + name + '. What’s on your mind?';
    case 'who are you': case "what's your name": case 'what is your name':
      return 'I’m ' + name + ', a local demo bot. I can refer back to what you’ve said in this chat.';
    case '你好': case '你是谁': case '你叫什么名字':
      return '你好，我是 ' + name + '。今天想聊什么？';
    case 'what did i say': case 'what did i say last': case 'what was my last message':
      return last ? 'You said “' + last + '”' : 'This is your first message here.';
    case 'what was my first message': case 'what did i say first':
      return previous.length ? 'Your first message was “' + previous[0].text + '”' : 'This is your first message here.';
    case 'what do you remember': case '你记得什么': {
      const {notes} = memory(previous);
      if (notes.length) return notes.map(n => '• ' + n.detail).join('\n');
      return words === '你记得什么' ? '你还没有让我记住什么。' : 'You haven’t asked me to remember anything in this chat yet.';
    }
    case 'thanks': case 'thank you':
      return 'You’re welcome!';
    case 'what do you think': case 'how should i start': case 'what should i do next': case 'tell me more':
      onFallback?.();
      return last ? 'For “' + excerpt(note(last) || last) + '”, I’d start with one concrete outcome. What would count as a good result?' :
        'What would you like to think through?';
    case '': return 'What’s on your mind?';
    default: {
      const change = correction(text);
      const key = change?.key ?? memoryQuestion(words);
      if (key) {
        const found = memory(previous).answer(key);
        const owner = key.startsWith('owner:');
        if (!found) {
          if (key.startsWith('topic:')) return 'I don’t have any saved notes about that in this chat.';
          const missing = owner ? 'I don’t have an owner saved for that yet.' : 'I don’t have that date saved here.';
          return missing + (change ? ' To save it, say “Remember that ' + change.detail + '”' : '');
        }
        if (!change) return found.text;
        if (owner) message.ownerCorrection = true;
        else message.dateCorrection = true;
        return change.confirmation;
      }
      const detail = note(text);
      if (detail) return text.startsWith('记住') ? '我会在这段对话里记住「' + detail + '」。' : 'I’ll remember “' + detail + '” in this chat.';
      onFallback?.();
      if (text.endsWith('?')) return 'Let’s take your question one step at a time. What have you tried so far?';
      return 'You mentioned “' + excerpt(text) + '”. Which part would you like to explore first?';
    }
  }
}

// Only a sent message has a size limit. Keep pasted text intact for editing.
const messageLimit = 4000;
const draftOverflow = text => Math.max(0, text.length - messageLimit);

// A blank draft also overrides any older text embedded in a v1 transcript.
// Concurrent editors keep their own unsent work across reloads in that tab.
const draftPrefix = 'proactive:phone:draft:v1:';

function draftStore(shared, tab, issue = revisionID) {
  const entries = new Map(), unsaved = new Map();

  // A suspended tab may miss several successive sends. Match the receipt on
  // the turn itself, looking only at messages appended since the edit began.
  function consumed(bot, entry) {
    for (let i = entry.count; i < bot.messages.length; i++) {
      const m = bot.messages[i];
      if (m.role === 'user' && (m.sentDraft === entry.revision || m.replacedDraft === entry.revision ||
          (m.requestID === entry.revision && m.text === entry.text.trim()))) return true;
    }
    return false;
  }

  function read(storage, id) {
    const raw = storage.getItem(draftPrefix + id);
    if (raw === null) return;
    try {
      const {revision, text, replaces, count} = JSON.parse(raw);
      if (typeof revision === 'string' && revision && typeof text === 'string') {
        return {revision, text, replaces:typeof replaces === 'string' ? replaces : undefined,
          count:Number.isSafeInteger(count) && count >= 0 ? count : 0};
      }
    } catch { /* An unreadable draft must not hide a valid conversation. */ }
  }

  function active(storage, bot) {
    const entry = read(storage, bot.id);
    if (entry && !consumed(bot, entry)) return entry;
  }

  function write(storage, id, {revision, text, replaces, count}) {
    storage.setItem(draftPrefix + id, JSON.stringify({revision, text, replaces, count}));
  }

  function restore(bot) {
    const pending = unsaved.get(bot.id);
    if (pending) {
      bot.draft = pending.text;
      return;
    }
    const incoming = active(shared(), bot);
    const current = entries.get(bot.id);
    let entry = incoming;
    if (current?.owned && !consumed(bot, current)) {
      // A storage event may arrive before or after the next local keystroke.
      if (!current.separate && current.revision !== incoming?.revision) {
        try {
          write(tab(), bot.id, current);
          current.separate = true;
        } catch {
          unsaved.set(bot.id, {text:current.text, inline:bot.draft});
        }
      }
      entry = current;
    } else if (!current) {
      try {
        const copy = active(tab(), bot);
        // The connected client has only one tab-local store. Reading that
        // same revision twice after reload is not a conflicting edit.
        if (copy && copy.revision !== incoming?.revision) entry = {...copy, owned:true, separate:true};
      } catch { /* Shared drafts can still open if session storage is blocked. */ }
    }
    if (entry) {
      entries.set(bot.id, entry);
      bot.draft = entry.text;
    } else {
      entries.delete(bot.id);
    }
  }

  function edit(bot, text) {
    const inline = unsaved.get(bot.id)?.inline ?? bot.draft;
    bot.draft = text;
    const previous = entries.get(bot.id);
    const revision = issue();
    try {
      const entry = {revision, text, count:bot.messages.length, owned:true, separate:previous?.separate,
        replaces:previous?.replaces};
      if (!entry.separate) {
        if (previous?.revision !== active(shared(), bot)?.revision) entry.separate = true;
        else try {
          write(shared(), bot.id, entry);
        } catch {
          // Quota exhausted mid-edit. The tab copy supersedes this exact earlier text.
          entry.separate = true;
          entry.replaces = previous?.revision;
        }
      }
      if (entry.separate) write(tab(), bot.id, entry);
      entries.set(bot.id, entry);
      return unsaved.delete(bot.id) || (entry.separate && !previous?.separate);
    } catch {
      // Keep the last persisted revision for cleanup. A failed edit must
      // never turn subsequent sends into successful in-memory-only replies.
      unsaved.set(bot.id, {text, inline, revision});
      return true;
    }
  }

  // A send candidate owns its new user message. Save the receipt atomically
  // with that turn, without ever writing a tab-private draft into history.
  function serialize(state, sending) {
    return JSON.stringify({...state, bots:state.bots.map(bot => {
      const entry = entries.get(bot.id);
      if (sending && bot.id === state.selectedID) {
        if (entry) {
          const turn = bot.messages.at(-2);
          turn.sentDraft = entry.revision;
          if (entry.replaces) turn.replacedDraft = entry.replaces;
        }
        return bot;
      }
      if (entry) return {...bot, draft:''};
      const pending = unsaved.get(bot.id);
      return pending ? {...bot, draft:pending.inline} : bot;
    })});
  }

  function sent(bot) {
    unsaved.delete(bot.id);
    const entry = entries.get(bot.id);
    if (!entry) return;
    entries.delete(bot.id);
    try {
      if (entry.separate && read(tab(), bot.id)?.revision === entry.revision) tab().removeItem(draftPrefix + bot.id);
      const revision = entry.separate ? entry.replaces : entry.revision;
      if (revision && read(shared(), bot.id)?.revision === revision) shared().removeItem(draftPrefix + bot.id);
    } catch { /* The saved revision already prevents restoring this text. */ }
  }

  // Identity, not text equality: a new edit may contain exactly the same words.
  const version = id => unsaved.get(id)?.revision ?? unsaved.get(id) ?? entries.get(id)?.revision;
  return {restore, edit, serialize, sent, version, hasUnsaved:() => unsaved.size > 0,
    hasConflict:() => [...entries.values()].some(entry => entry.separate)};
}

// The optional LAN preview uses plain HTTP, where Web Locks are unavailable.
// Overlapping readwrite transactions on one empty IndexedDB store serialize
// their callbacks. No conversation, draft, or lock record goes into this DB.
// The localStorage operation must finish synchronously inside onsuccess.
function storageTurn(factory, change) {
  return new Promise((resolve, reject) => {
    const open = factory.open(storageKey + ':coordination', 1);
    let blocked = false;
    open.onupgradeneeded = () => open.result.createObjectStore('writers');
    open.onblocked = () => {
      blocked = true;
      reject(new Error('Another page is blocking the write queue'));
    };
    open.onerror = () => reject(open.error);
    open.onsuccess = () => {
      const db = open.result;
      try {
        if (blocked) return;
        const tx = db.transaction('writers', 'readwrite');
        tx.onabort = () => reject(tx.error);
        const request = tx.objectStore('writers').count();
        request.onsuccess = () => {
          try { resolve(change()); } catch (error) { reject(error); }
        };
      } catch (error) { reject(error); }
      finally { db.close(); }
    };
  });
}

async function historyLock(scope, change) {
  let entered = false;
  const run = () => {
    entered = true;
    return change();
  };
  const unavailable = error => !entered && ['SecurityError', 'NotSupportedError'].includes(error?.name);
  try {
    const locks = scope.navigator?.locks;
    if (locks) return await locks.request(storageKey, run);
  } catch (error) {
    if (!unavailable(error)) throw error;
  }
  try {
    const factory = scope.indexedDB;
    if (factory) return await storageTurn(factory, run);
  } catch (error) {
    // Never replay a mutation even when it throws after a successful write.
    if (!unavailable(error)) throw error;
  }
  return run();
}

function isSendKey(event) {
  // Some IMEs end composition just before the confirming keydown (229).
  return event.key === 'Enter' && !event.defaultPrevented && !event.isComposing && event.keyCode !== 229 &&
    !event.shiftKey && !event.ctrlKey && !event.altKey && !event.metaKey;
}

function send(state, at = now(), {onFallback, followUpText} = {}) {
  const bot = selected(state);
  const text = bot.draft.trim();
  if (!text || draftOverflow(bot.draft)) return false;
  const message = {role:'user', text, at};
  const response = followUpReply(bot, followUpText ?? text, at) ??
    {role:'bot', text:reply(message, bot.name, bot.messages.filter(m => m.role === 'user'), onFallback), at};
  bot.messages.push(message, response);
  bot.draft = '';
  state.bots.splice(state.bots.indexOf(bot), 1);
  state.bots.unshift(bot);
  return true;
}

// Only clear the field and publish the turn after the transcript write succeeds.
function sendDraft(state, commit) {
  const bot = selected(state);
  const next = {...state, bots:state.bots.map(b => b === bot ? {...b, messages:b.messages.slice()} : b)};
  if (!send(next, Date.now() / 1000) || !commit(next, true)) return false;
  state.bots = next.bots;
  return true;
}

function onlyDeliveriesSince(bot, count) {
  return Number.isSafeInteger(count) && count >= 0 && count < bot.messages.length &&
    bot.messages.slice(count).every(m => m.followUpDelivery === true);
}

// Source buttons and Back to answer retain object references. A write to
// another bot must not invalidate those references or replace the current DOM.
function retainConversation(current, next, allowDelivery = false) {
  const updated = selected(next);
  if (current.id !== updated.id || current.name !== updated.name ||
      !(current.messages.length === updated.messages.length ||
        (allowDelivery && onlyDeliveriesSince(updated, current.messages.length)))) return false;
  for (let i = 0; i < current.messages.length; i++) {
    const a = current.messages[i], b = updated.messages[i];
    for (const key in a) {
      if (a[key] === b[key]) continue;
      if (key !== 'briefSources' || JSON.stringify(a[key]) !== JSON.stringify(b[key])) return false;
    }
    for (const key in b) if (!Object.hasOwn(a, key)) return false;
  }
  if (current.messages.length < updated.messages.length) {
    current.messages = current.messages.concat(updated.messages.slice(current.messages.length));
  }
  Object.assign(current, updated, {messages:current.messages});
  next.bots[next.bots.indexOf(updated)] = current;
  return true;
}

// Keep three pages around the reader, including room to scroll either way.
// The half-open range always refers to the complete, append-only transcript.
function historyRange(count, index) {
  const width = 180;
  const first = Math.max(0, Math.min(index - width / 2, count - width));
  return {first, end:Math.min(count, first + width)};
}

function hasGreeting(bot) {
  const first = bot.messages[0];
  return bot.id === 'proactive' && first?.role === 'bot' && !first.stamp && first.text === greeting;
}

function displayText(bot, index) {
  return index === 0 && hasGreeting(bot) ? 'Hi, I’m ' + bot.name + '. What are we working on?' : bot.messages[index].text;
}

// Match the complete chat, not the mounted page or the quoted copies under replies.
// ASCII folding mirrors the native search and keeps UTF-16 highlight offsets intact.
function findMessages(bot, query) {
  const lower = text => text.replace(/[A-Z]+/g, part => part.toLowerCase());
  const term = lower(query.trim());
  const matches = [];
  if (!term) return matches;
  for (let index = bot.messages.length - 1; index >= 0; index--) {
    const start = lower(displayText(bot, index)).indexOf(term);
    if (start !== -1) matches.push({index, start, end:start + term.length});
  }
  return matches;
}

// Indices are stable within an append-only conversation, even for identical
// timestamps. Persist only a viewport hint, independently of the transcript.
function readingPositions(stream, latest, back, getStorage, page) {
  const anchors = new Map();
  const lines = stream.getElementsByClassName('message');
  const first = () => page?.first ?? 0;
  const count = () => page?.count ?? lines.length;
  const lineAt = index => lines[index - first()];
  const key = id => 'proactive:phone:reading:v1:' + id;
  let visit = null;
  let pending, timer;

  function restore(id) {
    try {
      const saved = JSON.parse(getStorage?.()?.getItem(key(id)) ?? 'null');
      if (saved && (saved.count === count() || page?.canResume?.(saved.count)) && Number.isInteger(saved.index) &&
          saved.index >= 0 && saved.index < saved.count && Number.isFinite(saved.offset) &&
          saved.offset < stream.clientHeight) return saved;
    } catch { /* A damaged or unavailable hint cannot block the chat. */ }
    return null;
  }

  function flush() {
    if (!pending) return;
    clearTimeout(timer);
    const {id, anchor} = pending;
    pending = null;
    try {
      const storage = getStorage();
      if (anchor) storage?.setItem(key(id), JSON.stringify(anchor));
      else storage?.removeItem(key(id));
    } catch { /* Keep the in-memory position if storage is unavailable. */ }
  }

  function update(id, anchor, save) {
    const previous = anchors.get(id);
    anchors.set(id, anchor);
    if (!save || !getStorage) return;
    if (previous?.index === anchor?.index && previous?.offset === anchor?.offset) return;
    if (pending && pending.id !== id) flush();
    pending = {id, anchor};
    clearTimeout(timer);
    if (anchor) timer = setTimeout(flush, 180);
    else flush();
  }

  function remember(id, save = true) {
    const remaining = stream.scrollHeight - stream.clientHeight - Math.max(0, stream.scrollTop);
    const atEnd = (first() + lines.length === count() && remaining <= 48) || !lines.length;
    latest.hidden = atEnd || !!visit;
    if (atEnd) return update(id, null, save);
    // Find the first visible bubble without walking the entire conversation.
    const top = stream.getBoundingClientRect().top;
    let low = 0, high = lines.length - 1;
    while (low < high) {
      const mid = Math.floor((low + high) / 2);
      if (lines[mid].getBoundingClientRect().bottom <= top) low = mid + 1;
      else high = mid;
    }
    let offset = lines[low].getBoundingClientRect().top - top;
    // A long, expanded quote can fill the viewport between two bubbles.
    // Reloads collapse quotes, so restore the answer that owns this one.
    if (low > 0 && offset >= stream.clientHeight) {
      low--;
      offset = 0;
    }
    update(id, {index:first() + low, offset, count:count()}, save);
  }

  // Grow into the next page before reaching the edge. The visible bubble
  // remains mounted, so a prepend never moves the text under the reader.
  function scroll(id) {
    remember(id);
    if (visit && visit.width === stream.clientWidth && visit.height === stream.clientHeight) {
      const target = lineAt(visit.source)?.getBoundingClientRect();
      const top = stream.getBoundingClientRect().top;
      visit.visible = !!target && target.bottom > top && target.top < top + stream.clientHeight;
    }
    const anchor = anchors.get(id);
    if (!anchor || !page) return;
    const top = stream.scrollTop;
    const gap = stream.scrollHeight - stream.clientHeight - top;
    if ((first() && top < stream.clientHeight) ||
        (first() + lines.length < count() && gap < stream.clientHeight)) {
      const line = lineAt(anchor.index);
      const y = line.getBoundingClientRect().top;
      page.center(anchor.index);
      stream.scrollTop += line.getBoundingClientRect().top - y;
      if (visit) lineAt(visit.source)?.classList.add('context-target');
    }
  }

  function jump(id, save = true) {
    update(id, null, save);
    page?.center(count() - 1);
    stream.scrollTop = stream.scrollHeight;
    latest.hidden = true;
  }

  function resume(id) {
    if (!anchors.has(id)) anchors.set(id, restore(id));
    const anchor = anchors.get(id);
    if (anchor && !lineAt(anchor.index)) page?.center(anchor.index);
    const line = anchor && lineAt(anchor.index);
    if (!line) return jump(id, false);
    const rect = line.getBoundingClientRect();
    // Keep some of the anchored bubble visible if a wider layout shortened it.
    const offset = Math.max(anchor.offset, 1 - rect.height);
    stream.scrollTop += rect.top - stream.getBoundingClientRect().top - offset;
    // Reflow can push a highlighted note off screen when the keyboard
    // opens. Leave readers alone if they already scrolled past the note.
    if (visit) {
      visit.width = stream.clientWidth;
      visit.height = stream.clientHeight;
      const target = lineAt(visit.source);
      if (target && visit.visible) {
        const box = target.getBoundingClientRect(), top = stream.getBoundingClientRect().top;
        if (box.top >= top + stream.clientHeight || box.bottom <= top) {
          target.scrollIntoView({block:box.height > stream.clientHeight ? 'start' : 'center'});
        }
      }
    }
    remember(id, false);
  }

  function clearVisit() {
    if (!visit) return;
    lineAt(visit.source)?.classList.remove('context-target');
    back.hidden = true;
    visit = null;
  }

  function reveal(line, id) {
    line.tabIndex = -1;
    line.focus({preventScroll:true});
    const tall = line.getBoundingClientRect().height > stream.clientHeight - 64;
    line.scrollIntoView({block:tall ? 'start' : 'center'});
    remember(id);
  }

  function viewSource(bot, index, source) {
    // Resolve the exact cited object on demand. Text and timestamps can repeat.
    const i = bot.messages.indexOf(source);
    if (i < 0 || i >= index || source.role !== 'user' || bot.messages[index]?.role !== 'bot' ||
        !lineAt(index)) return;
    clearVisit();
    if (!lineAt(i)) page?.center(i);
    const target = lineAt(i);
    if (!target) return;
    visit = {bot, source:i, answer:index, visible:true, width:stream.clientWidth, height:stream.clientHeight};
    target.classList.add('context-target');
    back.hidden = false;
    reveal(target, bot.id);
  }

  function backToAnswer(bot) {
    if (!visit) return;
    const {bot:origin, answer} = visit;
    clearVisit();
    if (bot !== origin) return;
    if (!lineAt(answer)) page?.center(answer);
    const line = lineAt(answer);
    if (!line || !stream.contains(line)) return;
    page?.expand(line);
    reveal(line, bot.id);
  }

  return {remember, scroll, resume, jump, flush, viewSource, backToAnswer, clearVisit};
}

if (typeof module === 'object' && module.exports) module.exports = {memory, note, factFor, correction, load, nameError, createBot, renameBot, selectBot, selected, send, memorySources, readingPositions, historyRange, findMessages, isSendKey, draftOverflow, draftStore, sendDraft, selectionStore, historyLock, retainConversation,
  followUpReply, changeFollowUp, deliverFollowUps, validateFollowUps, scheduledFollowUps, topicWords, currentNotes, projectsFor, projectSummary:projectRules.summary};
if (typeof document !== 'undefined') startPhone();

function startPhone() {
  // WebKit can execute a deferred script before the stylesheet arrives.
  // Measuring an unstyled transcript makes every row appear visible, which
  // would replace a valid saved position with the first row of the window.
  if (document.readyState !== 'complete' && !document.querySelector('link[rel="stylesheet"]')?.sheet) {
    window.addEventListener('load', startPhone, {once:true});
    return;
  }
  const hosted = document.querySelector('meta[name="proactive-router"]')?.content === 'v1';
  if (hosted || location.pathname === '/connected/phone.html') {
    document.querySelector('#phone').hidden = true;
    if (hosted && location.pathname === '/connected/phone.html' && typeof phoneRouter !== 'undefined') {
      phoneRouter.authenticate(mountPhone);
    } else {
      if (location.hash) history.replaceState(null, '', location.pathname);
      document.querySelector('#router-login').hidden = false;
      document.querySelector('#connect').textContent = 'Router client unavailable. Reload this page to try again.';
    }
    return;
  }
  mountPhone(null);
}

function mountPhone(router) {
  const $ = selector => document.querySelector(selector);
  const stream = $('#stream'), sheet = $('#sheet'), name = $('#name'), composer = $('#composer');
  const field = $('textarea'), sendButton = $('#composer button');
  const limitNote = $('#draft-limit');
  const latest = $('#latest');
  const starter = $('#starter');
  const examples = starter.querySelector('optgroup');
  const quickStarts = $('#quick-starts').content.firstElementChild;
  const quickButtons = quickStarts.querySelectorAll('[data-example]');
  if (/^zh/i.test(navigator.language)) {
    for (const button of quickButtons) button.lastChild.textContent =
      button.dataset.example === 'checkin' ? '跟进示例' : '项目简报';
  }
  const newTask = quickStarts.querySelector('#task-open');
  const remoteComputer = quickStarts.querySelector('#computer-open');
  const checkInSheet = $('#checkin-sheet'), projectSheet = $('#project-sheet');
  const startProject = quickStarts.querySelector('#project-start');
  const taskDialog = $('#task-sheet');
  const computerDialog = $('#computer-sheet');
  const arrived = new Set();
  let wake, checking = false;
  const back = $('#back-answer');
  const findButton = $('#find-chat'), findBar = $('#find-bar'), query = $('#find-query');
  const older = $('#find-older'), newer = $('#find-newer'), counter = $('#find-count');
  let matches = [], matchNumber = 0, findTimer;
  const page = {
    first:0, end:0,
    get count() { return selected(state).messages.length; },
    canResume:n => router ? Number.isSafeInteger(n) && n < page.count : onlyDeliveriesSince(selected(state), n),
    center:showHistory,
    expand(line) {
      const button = line.nextElementSibling?.querySelector('[data-go="source"]');
      if (button) setSource(button, true);
    }
  };
  // Do not write a stale position over another tab's newer conversation.
  const reading = readingPositions(stream, latest, back, () =>
    router ? router.storage : persistent && localStorage.getItem(storageKey) === stored ? localStorage : null, page);
  const element = (tag, className, text) => {
    const node = document.createElement(tag);
    node.className = className;
    if (text !== undefined) node.textContent = text;
    return node;
  };
  let state, stored, listing = false, persistent = true, editingID = null;
  let originalName, editRequest;
  const drafts = router ? draftStore(() => router.storage, () => router.storage, router.uuid)
    : draftStore(() => localStorage, () => sessionStorage);
  const selection = selectionStore(() => router ? router.storage : localStorage);
  const mode = router ? 'Router' : 'Local demo';
  let refreshRouter, watchReplies, modelSheet, taskSheet, computerSheet, online = true;
  const partials = new Map();
  const modelDialog = $('#model-sheet');
  function projectsEnabled() {
    return !router || state.capabilities?.includes('projects');
  }
  function projectSession() {
    const bot = selected(state);
    return {
      bot, enabled:projectsEnabled(), readOnly:state.access === 'read', connected:!!router, online,
      busy:!!field.value || !!bot.draft || composer.hasAttribute('aria-busy'),
      projects:router ? bot.projects ?? [] : projectsFor(bot),
      welcome:listing || !bot.messages.length || welcomeOnly(bot)
    };
  }
  const panel = projectPanel({$,element,start:startProject,session:projectSession,
    review:reviewDraft,timing:followUpLine,
    submit(text) {
      if (listing || field.value || field.readOnly || composer.hasAttribute('aria-busy')) return false;
      field.value = text;
      field.dispatchEvent(new Event('input',{bubbles:true}));
      if (sendButton.disabled) return false;
      composer.requestSubmit();
      return true;
    }
  });
  function notice(message) {
    const warning = $('#warning');
    warning.hidden = !message;
    if (warning.textContent !== message) warning.textContent = message;
  }
  function draftNotice() {
    if (drafts.hasUnsaved()) return notice('A draft couldn’t be saved. Keep this page open and try again.');
    notice(drafts.hasConflict() ? 'A draft is saved separately in this tab. Closing the tab discards that copy.' : '');
  }
  function warn(message) {
    persistent = false;
    notice(message);
  }
  function save(candidate = state, sending = false, passive = false) {
    if (!persistent) return true; // A storage-disabled demo can still run in memory.
    function failed(message) {
      if (sheet.open) $('#error').textContent = message;
      else notice(message);
      return false;
    }
    try {
      const snapshot = {...candidate, historyRevision:revisionID()};
      // A timer in a background tab must not steal the user's selection.
      if (passive) selectBot(snapshot, selection.preferred());
      const next = drafts.serialize(snapshot, sending);
      // Narrow the race on hosts without either coordinator. This comparison is not
      // an atomic compare-and-swap on those hosts.
      const raw = localStorage.getItem(storageKey);
      if (raw !== stored) {
        refreshHistory(raw);
        return failed('Updated in another tab. Check your changes and try again.');
      }
      localStorage.setItem(storageKey, next);
      stored = next;
      selection.bind(snapshot);
      if (sending) drafts.sent(selected(candidate));
      draftNotice();
      return true;
    } catch {
      if (stored !== null) return failed(sending ? 'Couldn’t save the message. Your draft is still here.' : 'Couldn’t save. Try again.');
      warn('Unable to save. New changes stay in this tab.');
      return false;
    }
  }
  async function changeHistory(change) {
    if (!persistent) return change();
    try {
      await historyLock(window, () => {
        const raw = localStorage.getItem(storageKey);
        if (raw !== stored) refreshHistory(raw);
        change();
      });
    } catch {
      const message = 'Couldn’t update local history. Check your changes and try again.';
      if (sheet.open) $('#error').textContent = message;
      else notice(message);
    }
  }
  if (router) {
    state = router.initial;
    delete router.initial;
    state.selectedID = state.bots[0].id;
    selection.bind(state, true);
    state.bots.forEach(drafts.restore);
    draftNotice();
    $('#identity small').id = 'reply-status';
    $('[data-go="rename"]').setAttribute('aria-describedby', 'reply-status');
    field.setAttribute('aria-describedby', 'reply-status draft-limit');
    setConnection(true);
    starter.title = 'Reminders, briefs and connections';
    syncAccess();
    if (state.access !== 'read' && state.models) {
      modelSheet = phoneRouter.modelSheet(() => ({bot:selected(state), models:state.models}), sendToRouter);
      starter.title = 'Models, reminders, briefs and connections';
      starter.insertBefore(new Option('Model & usage…', 'models'), examples);
    }
    const account = element('optgroup', '');
    account.label = 'Connection';
    if (typeof phoneComputer !== 'undefined' && router.computer) {
      computerSheet = phoneComputer.sheet(() => state, router.computer);
      remoteComputer.addEventListener('click', () => computerSheet.open());
    }
    if (state.execution) {
      taskSheet = phoneRouter.taskSheet(() => state, sendToRouter, revealTask);
      newTask.addEventListener('click', () => taskSheet.open());
      starter.insertBefore(new Option('New task…', 'dispatch'), starter.options[1]);
      account.append(new Option('Device access…', 'access'));
      starter.title = 'Tasks, ' + starter.title.toLowerCase();
    }
    starter.setAttribute('aria-label', starter.title);
    account.append(new Option('Disconnect from Router', 'disconnect'));
    starter.append(account);
  } else try {
    stored = localStorage.getItem(storageKey);
    state = load(stored, stored === null ? localStorage.getItem(legacyKey) : null, globalThis.proactiveSample);
    if (stored === null) changeHistory(() => { if (stored === null) save(); });
    else {
      selection.bind(state, true);
      state.bots.forEach(drafts.restore);
      draftNotice();
    }
  } catch {
    state ??= load();
    warn('Unable to open local history. New changes stay in this tab.');
  }

  function setConnection(isOnline) {
    online = isOnline;
    if (!online || listing) computerSheet?.dismiss();
    const phone = $('#phone'), connection = online ? 'connected' : 'reconnecting';
    if (phone.dataset.connection !== connection) phone.dataset.connection = connection;
    const status = online ? (state.access === 'read' ? 'Read only' : 'Connected') : 'Reconnecting…';
    const name = $('#identity small'), bots = $('#bots-heading small');
    const id = phoneRouter.effectiveProvider(state.models, selected(state).provider);
    const provider = state.models?.providers.find(p => p.id === id);
    const detail = online && state.access !== 'read' && provider ? 'Cloud · ' + provider.name : status;
    if (name.textContent !== detail) name.textContent = detail;
    if (bots.textContent !== status) bots.textContent = status;
  }

  function syncAccess() {
    const readOnly = state.access === 'read';
    computerSheet?.sync();
    field.readOnly = readOnly;
    $('[data-go="new"]').disabled = readOnly || !!state.execution?.scoped;
    $('[data-go="rename"]').disabled = readOnly;
    $('[data-go="rename"]').title = readOnly ? '' : 'Rename bot';
    document.body.classList.toggle('read-only', readOnly);
    if (readOnly) {
      if (checkInSheet.open) checkInSheet.close();
      if (projectSheet.open) projectSheet.close();
      if (modelDialog.open) modelDialog.close();
      if (sheet.open) sheet.close();
      starter.querySelector('option[value="models"]')?.remove();
    }
  }

  // Connected snapshots contain one append-only history per bot. The
  // selection, scroll position and unsent draft always belong to this tab.
  function receiveWorkspace(next) {
    if (next.workspaceID !== state.workspaceID || next.revision <= state.revision) return;
    const bot = selected(state);
    if (!selectBot(next, bot.id)) return router.disconnect();
    const updated = selected(next);
    const oldCount = bot.messages.length;
    if (updated.messages.length < oldCount) throw new Error('Can’t verify the latest messages.');
    const modelChanged = canRefine(state, bot) !== canRefine(next, updated);
    const controlsChanged = JSON.stringify([bot.followUps, bot.controls, bot.projects, state.sources, state.execution, state.access]) !==
      JSON.stringify([updated.followUps, updated.controls, updated.projects, next.sources, next.execution, next.access]);
    const renamed = bot.name !== updated.name;
    for (const incoming of next.bots) {
      const previous = state.bots.find(b => b.id === incoming.id);
      if (previous && incoming.messages.length > previous.messages.length &&
          (listing || incoming.id !== bot.id)) arrived.add(incoming.id);
      // A successful POST can lose its response. Its receipt only consumes
      // that exact revision, never newer work typed during the request.
      const version = drafts.version(incoming.id);
      if (version && incoming.messages.slice(previous?.messages.length ?? 0).some(m =>
          m.role === 'user' && m.requestID === version)) drafts.sent(incoming);
      drafts.restore(incoming);
    }
    // Keep existing message and bot objects: an open quote uses them to
    // return to its precise answer, even across a remote update.
    const messages = updated.messages.length === oldCount ? bot.messages
      : bot.messages.concat(updated.messages.slice(oldCount));
    Object.assign(bot, updated, {messages});
    next.bots[next.bots.indexOf(updated)] = bot;
    state = next;
    syncAccess();
    for (const id of partials.keys()) {
      if (!bot.controls.some(c => c.id === id && phoneRouter.streaming(c))) partials.delete(id);
    }
    if (listing || (oldCount === 0 && messages.length)) render();
    else {
      if (field.value !== bot.draft) {
        field.value = bot.draft;
        resizeField();
      }
      if (renamed) updateIdentity(bot);
      if (modelChanged) for (const el of stream.querySelectorAll('.draft-actions')) {
        const index = Number(el.dataset.index);
        const request = checkInAt(bot, index);
        if (request) el.replaceWith(draftActions(bot, index, request));
      }
      if (messages.length > oldCount || controlsChanged) syncControls(messages.length > oldCount);
    }
    if (sheet.open) validateName();
    modelSheet?.sync();
    taskSheet?.sync();
    watchReplies?.();
    draftNotice();
  }

  async function sendToRouter(command, draftID) {
    if (state.access === 'read') return null;
    try {
      const result = await router.post(command, draftID);
      const created = result.selectedID;
      receiveWorkspace(result);
      setConnection(true);
      return {created, createdTaskID:result.createdTaskID};
    } catch (error) {
      if (error.status === 401) return router.disconnect();
      // A poll can observe the accepted turn while its POST is still waiting.
      if (command.type === 'send' && draftID && state.bots.find(b => b.id === command.botID)
        ?.messages.some(m => m.role === 'user' && m.requestID === draftID)) return {};
      if (error.status === 403) {
        state.access = 'read';
        syncAccess();
        render();
        taskSheet?.sync();
        setConnection(true);
      }
      if (error.status === 409 || error.status === 422 || command.action === 'send') await refreshRouter();
      const message = error.status && error.status < 500 ? error.message :
        command.action === 'send' ? 'Send status uncertain. Check this card for a receipt before taking further action.' :
        'Couldn’t confirm the update. Check your connection and try again.';
      if (sheet.open && ['create','rename'].includes(command.type)) $('#error').textContent = message;
      else if (command.type === 'model' && modelDialog.open) modelSheet.failed(message);
      else if (taskDialog.open && (command.type === 'dispatch' || command.action === 'edit')) taskSheet.failed(message);
      else notice(message);
      return null;
    }
  }

  const pendingActions = new Set();
  async function submitAction(type, item, botID, action) {
    if (listing || botID !== state.selectedID) return;
    const key = JSON.stringify([type, botID, item.id]);
    if (pendingActions.has(key)) return;
    const selector = type === 'control' ? '.router-control' : '.follow-up:not(.router-control)';
    const rows = stream.querySelectorAll(selector + '[data-index="' + item.messageID + '"]');
    const row = Array.from(rows).find(r => type !== 'control' || r.dataset.control === item.id);
    const fields = row?.querySelectorAll('select,button') ?? [];
    pendingActions.add(key);
    fields.forEach(field => field.disabled = true);
    try {
      const command = item.card ? phoneRouter.taskControl(state, botID, item, action) :
        {type, botID, id:item.id, version:item.version, action};
      if (!command) {
        notice('This task changed or expired. Check the latest card.');
        return refreshRouter();
      }
      if (type === 'act') command.messageID = item.messageID;
      const result = await sendToRouter(command);
      if (result && item.card && action === 'review') revealTask(botID, item.id);
    } finally {
      fields.forEach(field => field.disabled = false);
      pendingActions.delete(key);
      if (item.card) refreshTaskAvailability();
    }
  }

  const graphemes = typeof Intl.Segmenter === 'function' ? new Intl.Segmenter() : null;
  function avatar(bot) {
    if (bot.id === 'proactive') {
      const image = element('img', 'avatar brand');
      image.src = 'apple-touch-icon.png';
      image.alt = '';
      return image;
    }
    const letters = bot.name.split(/\s+/).filter(Boolean).slice(0,2).map(word =>
      graphemes ? graphemes.segment(word).containing(0).segment : Array.from(word)[0]).join('');
    const initials = element('span', 'avatar', letters.toUpperCase());
    // Use the same stable ID hash as BotAvatar, including for non-numeric Router IDs.
    initials.dataset.tone = new TextEncoder().encode(bot.id).reduce((tone, byte) => (tone * 31 + byte) % 4, 0);
    initials.setAttribute('aria-hidden', 'true');
    return initials;
  }

  function timestamp(message, compact = false) {
    if (message.stamp) return message.stamp;
    if (!message.at) return '';
    const date = new Date(message.at * 1000);
    const today = date.toDateString() === new Date().toDateString();
    const clock = date.toLocaleTimeString('en-US', {hour:'numeric', minute:'2-digit'});
    const day = today ? 'Today' : date.toLocaleDateString('en-US', {
      month:'short', day:'numeric', year:date.getFullYear() === new Date().getFullYear() ? undefined : 'numeric'
    });
    return compact ? (today ? clock : day) : day + ' · ' + clock;
  }

  function row(bot) {
    const button = element('button', 'row');
    button.dataset.go = 'open';
    button.dataset.id = bot.id;
    if (bot.id === state.selectedID) button.setAttribute('aria-current', 'true');
    const last = bot.messages.at(-1);
    const content = element('span', 'preview');
    const line = element('span', 'line');
    if (arrived.has(bot.id)) {
      const dot = element('span', 'arrival');
      dot.setAttribute('role', 'img');
      dot.setAttribute('aria-label', 'New reminder');
      line.append(dot);
    }
    line.append(element('b', '', bot.name));
    if (last) line.append(element('small', '', timestamp(last, true)));
    const summary = element('span', 'summary');
    if (bot.draft.trim()) summary.append(element('strong', '', 'Draft · '), bot.draft);
    else summary.textContent = last?.text || 'No messages yet';
    content.append(line, summary);
    button.append(avatar(bot), content);
    return button;
  }

  function sourceDisclosure(sources, index) {
    const box = element('div', 'source');
    const button = element('button', '');
    button.dataset.go = 'source';
    const group = element('div', 'quotes');
    group.id = 'source-' + index;
    button.setAttribute('aria-controls', group.id);
    for (const source of sources) {
      const quote = element('blockquote', '');
      const header = element('small', '', ['You', timestamp(source)].filter(Boolean).join(' · '));
      const view = element('button', '', 'View in chat');
      view.dataset.go = 'context';
      view.addEventListener('click', () => {
        if (!group.hidden && stream.contains(view)) reading.viewSource(selected(state), index, source);
      });
      header.append(view);
      quote.append(header, source.text);
      group.append(quote);
    }
    box.append(button, group);
    setSource(button, false);
    return box;
  }

  function setSource(button, open) {
    button.setAttribute('aria-expanded', String(open));
    const count = button.nextElementSibling.childElementCount;
    button.textContent = count === 1 ? (open ? 'Hide source' : 'Show source')
      : (open ? 'Hide sources' : 'Show ' + count + ' sources');
    button.nextElementSibling.hidden = !open;
  }

  function closeSource() {
    reading.clearVisit();
    const open = $('#log [data-go="source"][aria-expanded="true"]');
    if (open) setSource(open, false);
  }

  // Store only deadlines. Always re-read the newest snapshot under the
  // writer lock, then commit delivery, citations and state in one write.
  function armFollowUps(retry = false) {
    if (router) return; // The Router is the sole scheduler for this workspace.
    clearTimeout(wake);
    if (checking) return;
    let due = Infinity;
    for (const bot of state.bots) for (const item of bot.followUps ?? []) {
      if (item.state === 'scheduled') due = Math.min(due, item.due);
    }
    if (Number.isFinite(due)) {
      const delay = Math.max(retry ? 15000 : 0, due * 1000 - Date.now());
      wake = setTimeout(catchUp, Math.min(60000, Math.ceil(delay)));
    }
  }

  async function catchUp() {
    if (checking) return;
    checking = true;
    let retry = true;
    try {
      await changeHistory(() => {
        const at = Date.now() / 1000;
        const incoming = [], rest = [];
        let quiet = false;
        for (const bot of state.bots) {
          const copy = {...bot};
          if (deliverFollowUps(copy, at)) incoming.push(copy);
          else if (bot.followUps !== copy.followUps) {
            // Finishing without a post leaves activity order unchanged.
            quiet = true;
            rest.push(copy);
          } else rest.push(bot);
        }
        if (incoming.length || quiet) {
          const next = {...state, bots:incoming.concat(rest)};
          if (!save(next, false, true)) return;
          applyFollowUps(next);
        }
        retry = false;
      });
    } finally {
      checking = false;
      armFollowUps(retry);
    }
  }

  function act(item, action) {
    if (router) return submitAction('act', item, item.botID, action);
    changeHistory(() => {
      if (listing || state.selectedID !== item.botID) return;
      const copy = {...selected(state)};
      if (!changeFollowUp(copy, item, action, Date.now() / 1000)) return;
      const next = {...state, bots:state.bots.map(bot => bot.id === copy.id ? copy : bot)};
      if (!save(next)) return;
      applyFollowUps(next);
      armFollowUps();
    });
  }

  function dueTime(at) {
    if (!router || !state.timeZone) return followUpTime(at);
    try {
      return new Date(at * 1000).toLocaleString('en-US', {
        dateStyle:'medium', timeStyle:'medium', timeZone:state.timeZone
      }) + ' · ' + state.timeZone;
    } catch { return followUpTime(at) + ' · Device time'; }
  }

  // Edits are local to the review sheet. Never write a private edit to the transcript.
  function reviewDraft(message, zh) {
    const body = $('#checkin-body'), copy = $('#checkin-copy'), status = $('#checkin-status');
    const label = zh ? '复制' : 'Copy';
    $('#checkin-title').textContent = zh ? '跟进草稿' : 'Check-in draft';
    $('#checkin-close').textContent = zh ? '关闭' : 'Close';
    $('#checkin-hint').textContent = zh ? '只复制正文，不会发送。关闭后不保留修改。' :
      'Copy the text to use elsewhere. Nothing is sent. Closing discards your edits.';
    body.value = message.text;
    body.oninput = () => {
      copy.textContent = label;
      status.textContent = '';
      copy.disabled = !body.value.trim();
    };
    body.oninput();
    copy.onclick = async () => {
      const value = body.value;
      try {
        await navigator.clipboard.writeText(value);
        if (checkInSheet.open && value === body.value) status.textContent = zh ? '已复制草稿' : 'Draft copied';
      } catch {
        if (!checkInSheet.open || value !== body.value) return;
        body.focus();
        body.select();
        status.textContent = zh ? '已选中，请手动复制。' : 'Text selected. Copy it manually.';
      }
    };
    $('#checkin-close').onclick = () => checkInSheet.close();
    checkInSheet.onclose = () => { body.value = ''; copy.onclick = null; };
    checkInSheet.showModal();
    $('#checkin-title').focus();
  }

  // Resolve the original turn by its stable offer ID, even after a snooze or delivery.
  function checkInAt(bot, index) {
    return projectRules.draftAt(bot, index);
  }

  function canRefine(workspace, bot) {
    return !!(router && workspace.access !== 'read' && workspace.capabilities?.includes('memory') &&
      phoneRouter.effectiveProvider(workspace.models, bot.provider) !== 'local');
  }

  function draftActions(bot, index, request) {
    const message = bot.messages[index], box = element('div', 'draft-actions');
    box.dataset.index = index;
    const review = element('button', '', request.zh ? '编辑与复制' : 'Edit & copy');
    review.type = 'button';
    review.setAttribute('aria-haspopup', 'dialog');
    review.onclick = () => reviewDraft(message, request.zh);
    box.append(review);
    if (projectsEnabled()) {
      const more = element('button','continue-project',request.zh ? '查看项目' : 'View project');
      more.type = 'button';
      more.setAttribute('aria-haspopup','dialog');
      more.onclick = () => {
        const current = projectSession();
        if (bot.id !== current.bot.id) return;
        const project = current.projects.find(p => projectRules.key(p) === projectRules.key(request));
        if (project) panel.show(project);
      };
      box.append(more);
    }
    if (state.access === 'read') return box;

    // This just fills the composer. An explicit user send opens the usual
    // scoped preview. Only the existing one-time grant can call the model.
    if (message.briefSources.length && canRefine(state, bot)) {
      const refine = element('button', '', request.zh ? '用模型重写…' : 'Refine with notes…');
      refine.type = 'button';
      refine.className = 'refine';
      refine.disabled = !!field.value || field.readOnly;
      refine.title = request.zh ? '先预览要分享的笔记，确认后再交给模型。' : 'Preview which notes to share before asking the model.';
      refine.onclick = () => {
        if (selected(state).id !== bot.id) return;
        if (field.value || field.readOnly || composer.hasAttribute('aria-busy')) {
          field.focus();
          return;
        }
        const goal = request.zh ? '帮我给' + request.person + '起草一条简短的中文跟进消息，询问下一步。不要透露内部细节。' :
          'Draft a short check-in for ' + request.person + ' asking about the next step. Omit private details.';
        prefill('router:Use ' + request.topic + ' notes once: ' + goal);
      };
      box.append(refine);
    }
    return box;
  }

  function followUpLine(item) {
    const box = element('div', 'follow-up');
    box.dataset.index = item.messageID;
    const bot = selected(state), checkIn = checkInAt(bot, item.id);
    if (checkIn && item.messageID !== item.id) {
      const original = element('button', '', checkIn.zh ? '查看原稿' : 'Review original draft');
      original.type = 'button';
      original.onclick = () => reviewDraft(bot.messages[item.id], checkIn.zh);
      box.append(original);
    }
    const zh = checkIn?.zh;
    const tomorrow = zh ? (router ? '明早 9 点（Router 时间）' : '明早 9 点') :
      (router ? 'Tomorrow, 9 AM (Router time)' : 'Tomorrow, 9 AM');
    const moveLabel = zh ? '更改时间' : 'Change time';
    const status = {unchanged:'Checked · No changes', dismissed:zh ? '未设提醒' : 'No reminder set', canceled:zh ? '提醒已取消' : 'Canceled', done:zh ? '提醒已完成' : 'Done'}[item.state];
    if (status) box.append(element('small', '', status));
    if (item.state === 'scheduled') {
      const time = zh && !router ? new Date(item.due * 1000).toLocaleString('zh-CN',{dateStyle:'medium',timeStyle:'short'}) : dueTime(item.due);
      box.append(element('small', 'due', (zh ? '下次提醒 · ' : 'Next · ') + time));
      const move = element('span', 'move', moveLabel + ' ⌄');
      const menu = element('select', '');
      menu.setAttribute('aria-label', moveLabel + ' · ' + item.title);
      menu.append(new Option(moveLabel, ''), new Option(zh ? '一小时后' : 'In 1 hour', 'hour'), new Option(tomorrow, 'tomorrow'));
      menu.firstElementChild.disabled = true;
      menu.addEventListener('change', () => {
        const action = menu.value;
        menu.value = '';
        if (action) act(item, action);
      });
      move.append(menu);
      box.append(move);
    }
    const actions = {
      offered:[['hour', 'In 1 hour'], ['tomorrow', tomorrow], ['dismiss', 'Dismiss']],
      scheduled:[['cancel', zh ? '取消提醒' : 'Cancel reminder']],
      delivered:[['done', zh ? '完成提醒' : 'Done'], ['snooze', zh ? '推迟 15 分钟' : 'Snooze 15 min']]
    };
    if (state.access === 'read') {
      box.querySelector('.move')?.remove();
      return box;
    }
    let target = box;
    if (checkIn && item.state === 'offered') {
      const details = element('details', 'optional-timing');
      const summary = element('summary', '', checkIn.zh ? '需要稍后提醒吗？' : 'Remind me later');
      target = element('div', '');
      details.append(summary, target);
      box.append(details);
      if (checkIn.zh) actions.offered = [['hour','1 小时后'],['tomorrow',router ? '明早 9 点（Router 时间）' : '明早 9 点'],['dismiss','不用提醒']];
    }
    for (const [key, label] of actions[item.state] ?? []) {
      const button = element('button', '', label);
      button.dataset.followUp = key;
      button.type = 'button';
      button.setAttribute('aria-label', label + ' · ' + item.title);
      button.addEventListener('click', () => act(item, key));
      target.append(button);
    }
    return box;
  }

  function revealTask(botID, id) {
    if (listing || state.selectedID !== botID) return;
    const item = selected(state).controls.find(c => c.id === id && c.card);
    if (!item) return reading.jump(botID);
    closeSource();
    closeFind();
    reading.clearVisit();
    showHistory(item.messageID);
    const card = Array.from(stream.querySelectorAll('.task-card')).find(row => row.dataset.control === id);
    if (!card) return;
    card.focus({preventScroll:true});
    card.scrollIntoView({block:'start'});
    reading.remember(botID);
  }

  // Deadlines belong to the server. Disable on the client too, even while
  // disconnected. A resumed tab recomputes against the wall clock.
  function refreshTaskAvailability() {
    if (!taskSheet || listing || document.hidden) return;
    const bot = selected(state);
    for (const box of stream.querySelectorAll('.task-card')) {
      const item = bot.controls.find(i => i.id === box.dataset.control);
      if (!item?.card) continue;
      const expires = box.querySelector('.task-expiry');
      if (expires) {
        const seconds = Math.ceil(item.card.expiresAt - now());
        const text = seconds > 0 ? 'Review expires in ' + Math.floor(seconds / 60) + ':' +
          String(seconds % 60).padStart(2, '0') : 'Review expired. Nothing was sent.';
        if (expires.textContent !== text) expires.textContent = text;
      }
      const busy = pendingActions.has(JSON.stringify(['control', bot.id, item.id]));
      for (const button of box.querySelectorAll('button[data-action]')) {
        button.disabled = busy || !phoneRouter.taskControl(state, bot.id, item, button.dataset.action, item.card.body);
      }
    }
  }

  function taskCard(box, item, botID) {
    const card = item.card;
    box.signature = JSON.stringify([item, state.execution, state.access]);
    box.classList.add('task-card');
    box.dataset.phase = card.phase;
    box.tabIndex = -1;
    box.setAttribute('role', 'group');
    box.setAttribute('aria-label', item.label);
    const heading = element('div', 'task-heading');
    const title = element('h2', '', item.label);
    title.setAttribute('aria-live', 'polite');
    heading.append(title, element('small', '', card.kind === 'email' ? 'Email' : 'Brief'));
    box.append(heading);
    const metadata = element('dl', 'task-meta');
    function fact(name, text) {
      const value = element('dd', '', text);
      value.dir = 'auto';
      metadata.append(element('dt', '', name), value);
    }
    fact('Host', card.host + (card.remote ? ' · Remote worker' : ' · Local'));
    if (card.kind === 'email') {
      if (card.from) fact('From', card.from);
      fact('To', card.to);
      fact('Subject', card.subject);
    }
    if (card.body) fact('Version', String(card.revision));
    if (card.receipt) fact('Receipt', card.receipt);
    box.append(metadata);
    if (card.body) {
      const body = element('p', 'task-body', card.body);
      body.dir = 'auto';
      box.append(body);
    }
    // No model-rendered HTML, truncation or untrusted clickable content.
    const notes = element('p', 'task-body', card.instruction);
    notes.dir = 'auto';
    if (card.phase === 'proposed') {
      box.append(element('p', 'task-note', card.detail), notes);
    } else {
      const details = element('details', 'task-scope');
      details.append(element('summary', '', 'Task input · Notes only'), notes);
      if (computerSheet?.available()) {
        const open = element('button', '', 'Remote computer…');
        open.type = 'button';
        open.setAttribute('aria-haspopup', 'dialog');
        open.addEventListener('click', () => computerSheet.open());
        details.append(open);
      }
      box.append(details);
    }
    if (card.detail && card.phase !== 'proposed') box.append(element('p', 'task-note', card.detail));
    if (card.phase === 'review' && card.expiresAt) {
      box.append(element('p', 'task-expiry', 'Review expires at ' +
        new Date(card.expiresAt * 1000).toLocaleTimeString('en-US')));
    }
    if (state.access === 'read') return box;
    for (const {key, label} of item.actions) {
      const button = element('button', '', label);
      button.type = 'button';
      button.dataset.action = key;
      button.disabled = pendingActions.has(JSON.stringify(['control', botID, item.id])) ||
        !phoneRouter.taskControl(state, botID, item, key, card.body);
      if (key === 'edit') button.setAttribute('aria-haspopup', 'dialog');
      button.addEventListener('click', () => {
        if (key === 'edit') taskSheet.open(item);
        else submitAction('control', item, botID, key);
      });
      box.append(button);
    }
    return box;
  }

  function resultLink(item, botID) {
    const link = element('button', 'task-link', 'View task');
    link.type = 'button';
    link.dataset.index = item.card.resultMessageID;
    link.dataset.control = item.id;
    link.addEventListener('click', () => revealTask(botID, item.id));
    return link;
  }

  function routerControl(item, botID) {
    const box = element('div', 'follow-up router-control');
    box.dataset.index = item.messageID;
    box.dataset.control = item.id;
    if (item.card) return taskCard(box, item, botID);
    if (phoneRouter.streaming(item)) {
      box.classList.add('streaming');
      const partial = element('p', 'partial bot', partials.get(item.id));
      partial.dir = 'auto';
      partial.hidden = !partial.textContent;
      partial.setAttribute('aria-live', 'off');
      box.append(partial);
    }
    if (item.label) box.append(element('small', '', item.label));
    if (state.access === 'read') return box;
    for (const {key, label} of item.actions) {
      const button = element('button', '', label);
      button.type = 'button';
      button.dataset.action = key;
      button.addEventListener('click', () => submitAction('control', item, botID, key));
      box.append(button);
    }
    return box;
  }

  function updatePartials(frame) {
    if (!frame.size || listing) return;
    // Keep the same committed bubble stationary during updates above a
    // reader. Draft, find results and citation nodes stay mounted.
    let changed = false;
    const follow = latest.hidden && back.hidden && findBar.hidden &&
      !$('#log [data-go="source"][aria-expanded="true"], #log .receipt[open]');
    let anchor, y;
    for (const box of stream.querySelectorAll('.streaming')) {
      const id = box.dataset.control;
      const text = frame.get(id);
      if (!text || text === partials.get(id)) continue;
      if (!changed && !follow) {
        const top = stream.getBoundingClientRect().top;
        anchor = Array.from(stream.querySelectorAll('.message')).find(line => line.getBoundingClientRect().bottom > top);
        y = anchor?.getBoundingClientRect().top;
      }
      const partial = box.querySelector('.partial');
      partial.textContent = text;
      partial.hidden = false;
      partials.set(id, text);
      changed = true;
    }
    if (!changed) return;
    if (follow) stream.scrollTop = stream.scrollHeight;
    else if (anchor) stream.scrollTop += anchor.getBoundingClientRect().top - y;
  }

  function receiptLine(receipt, index, info) {
    const box = element('details', 'receipt');
    box.dataset.index = index;
    box.append(element('summary', '', info ? info.model + ' · Usage' : 'Receipt'));
    const fields = element('div', '');
    function field(label, value, limit) {
      const row = element('p', '');
      row.append(element('span', '', label));
      const detail = element(limit ? 'code' : 'span', '', limit ? value.slice(0, limit) : value);
      if (limit) detail.title = value;
      row.append(detail);
      fields.append(row);
    }
    if (info) {
      box.classList.add('model-cost');
      field('Tokens', info.estimated ? 'Not reported' : info.inputTokens.toLocaleString('en-US') +
        ' in · ' + info.outputTokens.toLocaleString('en-US') + ' out');
      if (info.firstTokenMs != null) field('First token', info.firstTokenMs.toLocaleString('en-US') + ' ms');
      field('Est. cost', phoneRouter.dollars(info.costUSD));
    } else {
      field('Completed', timestamp({at:receipt.completedAt}));
      field('Job', receipt.jobID);
      field('Attempt', String(receipt.attempt));
      if (receipt.source) {
        field('Source', receipt.source.id);
        field('Updated', timestamp({at:receipt.source.updatedAt}));
        field('Version', receipt.source.version, 12);
      }
      field('Inputs', receipt.inputs, 12);
      field('Result', receipt.result, 12);
    }
    box.append(fields);
    box.addEventListener('toggle', () => {
      if (!stream.contains(box)) return;
      if (box.open) box.scrollIntoView({block:'nearest'});
      reading.remember(state.selectedID);
    });
    return box;
  }

  function updateStarterState() {
    examples.disabled = field.readOnly || !!field.value;
    if (router) for (const button of stream.querySelectorAll('.draft-actions .refine')) {
      button.disabled = examples.disabled || composer.hasAttribute('aria-busy');
    }
    starter.disabled = !router && examples.disabled && !starter.querySelector('.pending');
    if (quickStarts.isConnected) {
      const blocked = examples.disabled || composer.hasAttribute('aria-busy');
      startProject.disabled = blocked;
      for (const button of quickButtons) if (button.disabled !== blocked) button.disabled = blocked;
    }
  }

  function updateShortcuts(bot) {
    panel.sync();
    if (computerSheet) {
      computerSheet.sync();
      remoteComputer.hidden = !computerSheet.available();
      const option = starter.querySelector('option[value="computer"]');
      if (remoteComputer.hidden) option?.remove();
      else if (!option) starter.insertBefore(new Option('Remote computer…', 'computer'), examples);
    }
    starter.querySelector('.pending')?.remove();
    const pending = scheduledFollowUps(bot);
    if (pending.length) {
      const group = element('optgroup', 'pending');
      group.label = 'Jump to reminder';
      for (const item of pending) {
        const title = item.title + (item.isBrief ? ' brief' : '');
        group.append(new Option(title + ' · ' + dueTime(item.due), 'jump:' + item.id));
      }
      starter.append(group);
    }
    if (router) {
      if (taskSheet) {
        const allowed = state.access !== 'read' && !!state.execution?.permissions.includes('dispatch');
        const option = starter.querySelector('option[value="dispatch"]');
        option.hidden = option.disabled = !allowed;
        newTask.hidden = !allowed;
        starter.querySelector('.task-jumps')?.remove();
        const tasks = bot.controls.filter(c => c.card).sort((a, b) => b.card.updatedAt - a.card.updatedAt);
        if (tasks.length) {
          const group = element('optgroup', 'task-jumps');
          group.label = 'Jump to a recent task';
          for (const {id, card, label} of tasks.slice(0, 12)) {
            const name = card.subject ?? card.instruction.replace(/\s+/g, ' ').slice(0, 56);
            group.append(new Option(label + ' · ' + name, 'task:' + id));
          }
          starter.insertBefore(group, examples);
        }
      }
      examples.querySelectorAll('.router-example').forEach(option => option.remove());
      const choices = [
        ['What can you do?', 'What can you do?'],
        ['Prepare a brief', 'Prepare a brief on Atlas'],
        ['Check on work', 'What are you working on?'],
        ...(state.capabilities?.includes('routines') ? [
        ['Morning brief', 'Send me a morning brief every weekday at 8 AM.'],
        ['Follow a project', 'Brief me on Atlas every day at 9 AM if anything changes.'],
        ['Prepare for a meeting', 'Prepare me for the Atlas meeting tomorrow at 2 PM.'],
        ['Repeating reminder', 'Remind me every weekday at 9 AM to review the pipeline.'],
        ['View routines', 'What are my routines?'],
        ['Quiet hours', 'Quiet hours from 6 PM to 8 AM.'],
        ] : []),
        ...(state.capabilities?.includes('memory') ? [
        ['Review memory', 'What do you remember?'],
        ['Use notes for one reply', 'Use Atlas notes once: Draft a launch update.'],
        ] : []),
        ...(state.capabilities?.includes('thresholds') ? [
          ['Price alert', 'Alert me when Atlas is below $1,800.']
        ] : []),
        ['List watched sources', 'What are you watching?']
      ];
      for (const source of state.sources) {
        choices.push(['Watch ' + source, 'Watch ' + source], ['Stop watching ' + source, 'Stop watching ' + source]);
      }
      for (const [label, text] of choices) {
        const option = new Option(label, 'router:' + text);
        option.className = 'router-example';
        examples.append(option);
      }
    }
    starter.value = '';
    updateStarterState();
  }

  starter.addEventListener('change', () => {
    const command = starter.value;
    starter.value = '';
    if (listing || sheet.open) return;
    if (computerSheet && command === 'computer') return computerSheet.open();
    if (taskSheet && command === 'dispatch' && !newTask.hidden) return taskSheet.open();
    if (taskSheet && command === 'access') return taskSheet.open(null, true);
    if (taskSheet && command.startsWith('task:')) return revealTask(state.selectedID, command.slice(5));
    if (command === 'models' && modelSheet && state.models) return modelSheet.open();
    if (router && command === 'disconnect') return router.disconnect();
    if (command.startsWith('jump:')) {
      const item = scheduledFollowUps(selected(state)).find(entry => command === 'jump:' + entry.id);
      if (!item) return;
      closeSource();
      closeFind();
      showHistory(item.messageID);
      const line = $('#log .follow-up[data-index="' + item.messageID + '"]');
      if (!line) return;
      line.tabIndex = -1;
      line.focus({preventScroll:true});
      line.scrollIntoView({block:'center'});
      reading.remember(item.botID);
      return;
    }
    prefill(command);
  });

  // The welcome buttons and the clock menu share the editable message path.
  for (const button of quickButtons) button.addEventListener('click', () => prefill(button.dataset.example));
  function prefill(command) {
    if (listing || sheet.open || modelDialog.open || field.readOnly || field.value || composer.hasAttribute('aria-busy')) return;
    const template = router && command.startsWith('router:') ? command.slice(7) : {
      checkin:'Check in with Maya about Atlas',
      remind:'Remind me in 10 seconds to review the launch brief.',
      offer:'I’m waiting for Legal to approve the Atlas brief.',
      brief:'Brief me on Atlas',
      changes:'Brief me on Atlas in 10 seconds if anything changes',
      list:'What are my reminders?'
    }[command];
    if (!template) return;
    closeFind();
    field.value = template;
    field.dispatchEvent(new Event('input', {bubbles:true}));
    field.focus();
  }

  function markArrivals(next) {
    for (const updated of next.bots) {
      if (!listing && updated.id === state.selectedID) continue;
      const bot = state.bots.find(b => b.id === updated.id);
      if (bot && onlyDeliveriesSince(updated, bot.messages.length)) arrived.add(updated.id);
    }
  }

  // Preserve message and source object identity, the editor, and find/quote
  // navigation. On a passive arrival only follow the tail if already there.
  function applyFollowUps(next) {
    markArrivals(next);
    const bot = selected(state);
    const newer = selected(next);
    const delivery = newer.messages.length > bot.messages.length;
    if (bot !== newer) {
      Object.assign(bot, newer);
      next.bots[next.bots.indexOf(newer)] = bot;
    }
    state = next;
    if (listing) render();
    else if (bot !== newer) syncControls(delivery);
  }

  function syncControls(delivery) {
    const bot = selected(state);
    const items = new Map((bot.followUps ?? []).map(item => [item.messageID, item]));
    const wasReading = !latest.hidden || !back.hidden || !findBar.hidden ||
      !!$('#log [data-go="source"][aria-expanded="true"], #log details[open]');
    if (router) {
      const visible = new Map(bot.controls.map(c => [c.id, c]));
      const retained = new Set();
      for (const el of stream.querySelectorAll('.router-control')) {
        const item = visible.get(el.dataset.control);
        if (item?.card && el.signature === JSON.stringify([item, state.execution, state.access])) {
          retained.add(item.id);
        } else el.remove();
      }
      stream.querySelectorAll('.task-link').forEach(el => el.remove());
      for (const item of bot.controls) {
        const result = item.card?.resultMessageID;
        if (result >= page.first && result < page.end) {
          stream.querySelector('.message[data-index="' + result + '"]')?.after(resultLink(item, bot.id));
        }
        if (retained.has(item.id)) continue;
        if (item.messageID < page.first || item.messageID >= page.end) continue;
        const line = stream.querySelector('.message[data-index="' + item.messageID + '"]');
        if (!line) continue;
        const tail = line.nextElementSibling?.classList.contains('source') ? line.nextElementSibling : line;
        tail.after(routerControl(item, bot.id));
      }
    }
    for (const el of stream.querySelectorAll('.follow-up:not(.router-control)')) {
      const item = items.get(Number(el.dataset.index));
      if (item) el.replaceWith(followUpLine(item));
      else el.remove();
    }
    updateShortcuts(bot);
    if (delivery && wasReading) {
      latest.hidden = !back.hidden;
      reading.remember(bot.id);
    } else if (!wasReading) reading.jump(bot.id, false);
    else reading.resume(bot.id);
  }

  function messageFragment(bot, start, end) {
    const fragment = document.createDocumentFragment();
    const sources = memorySources(bot.messages, start, end);
    const controls = new Map(), results = new Map();
    if (router) for (const item of bot.controls) {
      const result = item.card?.resultMessageID;
      if (result >= start && result < end) results.set(result, item);
      if (item.messageID < start || item.messageID >= end) continue;
      if (!controls.has(item.messageID)) controls.set(item.messageID, []);
      controls.get(item.messageID).push(item);
    }
    const items = new Map((bot.followUps ?? []).map(item => [item.messageID, item]));
    for (let i = start; i < end; i++) {
      const message = bot.messages[i];
      const previous = bot.messages[i - 1];
      if (!previous || previous.stamp !== message.stamp || message.at - previous.at >= 900) {
        const time = timestamp(message);
        if (time) {
          const date = element('p', 'date', time);
          date.dataset.index = i;
          fragment.append(date);
        }
      }
      // Keep the prompt preview separate so search offsets and message
      // indices still refer to the committed answer alone, including errors.
      if (router && message.role === 'bot' && typeof message.inReplyToText === 'string' && message.inReplyToText.trim()) {
        const context = element('p', 'reply-context', 'In reply to “');
        context.dataset.index = i;
        context.append(element('bdi', '', message.inReplyToText), '”');
        fragment.append(context);
      }
      const text = displayText(bot, i);
      const line = element('p', 'message ' + message.role, text);
      line.dataset.index = i;
      line.setAttribute('aria-label', (message.role === 'user' ? 'You' : bot.name) + ' · ' + text);
      line.dir = 'auto';
      if (matches[matchNumber]?.index === i) markMatch(line, matches[matchNumber]);
      else if (i === 0 && text === connectedGreeting) styleGreeting(line);
      fragment.append(line);
      if (sources.has(i)) {
        const box = sourceDisclosure(sources.get(i), i);
        box.dataset.index = i;
        fragment.append(box);
      }
      const checkIn = checkInAt(bot, i);
      if (checkIn) fragment.append(draftActions(bot, i, checkIn));
      if (items.has(i)) fragment.append(followUpLine(items.get(i)));
      for (const item of controls.get(i) ?? []) fragment.append(routerControl(item, bot.id));
      if (results.has(i)) fragment.append(resultLink(results.get(i), bot.id));
      if (router && (message.receipt || message.modelInfo)) fragment.append(receiptLine(message.receipt, i, message.modelInfo));
    }
    return fragment;
  }

  function showHistory(index) {
    const bot = selected(state);
    if (!bot.messages.length) return;
    if (quickStarts.isConnected && !welcomeOnly(bot)) quickStarts.remove();
    const {first, end} = historyRange(bot.messages.length, index);
    if (first === page.first && end === page.end) return;
    const log = $('#log');
    if (first >= page.end || end <= page.first) {
      log.replaceChildren(messageFragment(bot, first, end));
    } else {
      // Keep existing nodes, focus, and disclosure state in the overlap.
      while (+log.firstElementChild.dataset.index < first) log.firstElementChild.remove();
      while (+log.lastElementChild.dataset.index >= end) log.lastElementChild.remove();
      if (first < page.first) log.prepend(messageFragment(bot, first, page.first));
      if (end > page.end) log.append(messageFragment(bot, page.end, end));
    }
    page.first = first;
    page.end = end;
    log.classList.toggle('has-earlier', first > 0);
  }

  function markMatch(line, match) {
    const text = line.textContent;
    const mark = element('mark', '', text.slice(match.start, match.end));
    const split = greeting.length;
    if (quickStarts.isConnected && text === connectedGreeting && match.start > split) {
      const hint = element('span', 'welcome-hint');
      hint.append(text.slice(split, match.start), mark, text.slice(match.end));
      line.replaceChildren(greeting, hint);
    } else if (quickStarts.isConnected && text === connectedGreeting && match.end <= split) {
      line.replaceChildren(text.slice(0, match.start), mark, text.slice(match.end, split),
        element('span', 'welcome-hint', text.slice(split)));
    } else {
      line.replaceChildren(text.slice(0, match.start), mark, text.slice(match.end));
    }
    return mark;
  }

  function welcomeOnly(bot) {
    if (bot.messages.length !== 1) return false;
    const first = bot.messages[0];
    return hasGreeting(bot) || (bot.id === 'proactive' && first.role === 'bot' &&
      !first.stamp && first.text === connectedGreeting);
  }

  function styleGreeting(line) {
    // Keep textContent and search offsets identical to the stored message.
    if (line.textContent === connectedGreeting && quickStarts.isConnected) {
      line.replaceChildren(greeting, element('span', 'welcome-hint', connectedGreeting.slice(greeting.length)));
    }
  }

  function clearMatch() {
    const line = $('#log .message mark')?.closest('.message');
    if (line) {
      line.textContent = line.textContent;
      styleGreeting(line);
    }
  }

  function showMatch(number) {
    clearMatch();
    matchNumber = number;
    older.disabled = number + 1 >= matches.length;
    newer.disabled = number === 0;
    const match = matches[number];
    counter.textContent = match ? (number + 1) + ' of ' + matches.length : (query.value.trim() ? 'No matches' : '');
    if (!match) return;
    if (match.index < page.first || match.index >= page.end) page.center(match.index);
    const line = $('#log .message[data-index="' + match.index + '"]');
    const mark = line.querySelector('mark') || markMatch(line, match);
    // A match can be dozens of lines into a single message.
    mark.scrollIntoView({block:mark.offsetHeight > stream.clientHeight ? 'start' : 'center'});
    reading.remember(state.selectedID);
  }

  function openFind() {
    if (listing || sheet.open) return;
    closeSource();
    findBar.hidden = false;
    findButton.setAttribute('aria-expanded', 'true');
    query.focus({preventScroll:true});
    query.select();
  }

  function closeFind() {
    if (findBar.hidden) return;
    clearTimeout(findTimer);
    findBar.hidden = true;
    findButton.setAttribute('aria-expanded', 'false');
    matches = [];
    query.value = '';
    showMatch(0);
  }

  function queueFind(event) {
    clearTimeout(findTimer);
    if (event.isComposing || findBar.hidden) return;
    older.disabled = newer.disabled = true;
    findTimer = setTimeout(() => {
      matches = findMessages(selected(state), query.value);
      showMatch(0);
    }, 100);
  }
  query.addEventListener('input', queueFind);
  query.addEventListener('compositionstart', () => clearTimeout(findTimer));
  query.addEventListener('compositionend', queueFind);

  function resizeField() {
    // Let the browser fit the text without forcing a synchronous layout of
    // the conversation on every keystroke. Older WebKit needs measurement.
    if (!CSS.supports('field-sizing: content')) {
      field.style.height = 'auto';
      field.style.height = field.scrollHeight + 'px';
    }
    updateStarterState();
    const excess = draftOverflow(field.value);
    sendButton.disabled = field.readOnly || composer.hasAttribute('aria-busy') || excess > 0 || !field.value.trim();
    field.setAttribute('aria-invalid', String(excess > 0));
    limitNote.hidden = !excess;
    limitNote.textContent = excess
      ? excess.toLocaleString('en-US') + ' over the ' + messageLimit.toLocaleString('en-US') + ' limit. Shorten to send.'
      : '';
  }

  function updateIdentity(bot) {
    document.title = bot.name + ' · ' + mode;
    $('#title').textContent = bot.name;
    const button = $('[data-go="rename"]');
    button.setAttribute('aria-label', bot.name + ', ' + mode.toLowerCase() + (field.readOnly ? '' : '. Rename bot'));
    button.querySelector('.avatar')?.remove();
    button.prepend(avatar(bot));
    $('#log').setAttribute('aria-label', 'Chat with ' + bot.name);
    // Personalize only the initial welcome. Never edit the stored transcript.
    if (hasGreeting(bot)) {
      const welcome = $('#log .message.bot[data-index="0"]');
      if (welcome) {
        welcome.textContent = displayText(bot, 0);
        welcome.setAttribute('aria-label', bot.name + ' · ' + welcome.textContent);
      }
    }
    const empty = $('#log .empty');
    if (empty) {
      empty.querySelector('.avatar')?.remove();
      empty.prepend(avatar(bot));
      empty.querySelector('h2').textContent = 'Start a conversation with ' + bot.name;
    }
    field.placeholder = field.readOnly ? 'Read-only access' : 'Message ' + bot.name + '…';
    field.setAttribute('aria-label', 'Message ' + bot.name);
  }

  function render() {
    closeFind();
    reading.clearVisit();
    if (router) {
      partials.clear();
      setConnection(online);
      watchReplies?.();
    }
    const bot = selected(state);
    $('#phone').classList.toggle('listing', listing);
    $('#identity').hidden = listing;
    $('#bots-heading').hidden = !listing;
    $('[data-go="bots"]').hidden = listing;
    $('[data-go="new"]').hidden = !listing;
    $('#bottom').hidden = listing;
    if (listing) {
      document.title = 'Bots · ' + mode;
      latest.hidden = true;
      stream.replaceChildren(...state.bots.map(row));
      stream.scrollTop = 0;
      return;
    }
    const log = element('section', '');
    log.id = 'log';
    log.setAttribute('role', 'log');
    stream.replaceChildren(log);
    page.first = page.end = 0;
    if (!bot.messages.length) {
      const empty = element('div', 'empty');
      empty.append(element('h2', ''));
      log.append(empty);
    }
    // Keep shortcuts outside the log so search and reading positions only see real messages.
    if (!bot.messages.length || welcomeOnly(bot)) stream.append(quickStarts);
    updateIdentity(bot);
    updateShortcuts(bot);
    field.value = bot.draft;
    resizeField();
    reading.resume(bot.id);
  }

  function validateName() {
    const error = nameError(state, name.value, editingID);
    $('#error').textContent = name.value ? error : '';
    $('#create').disabled = sheet.hasAttribute('aria-busy') || !!error || (editingID !== null && selected(state).name === name.value.trim());
    name.setAttribute('aria-invalid', String(!!name.value && !!error));
  }

  document.addEventListener('click', event => {
    const button = event.target.closest('[data-go]');
    if (!button) return;
    switch (button.dataset.go) {
      case 'find':
        if (findBar.hidden) openFind();
        else closeFind();
        break;
      case 'older':
        if (!older.disabled) showMatch(matchNumber + 1);
        break;
      case 'newer':
        if (!newer.disabled) showMatch(matchNumber - 1);
        break;
      case 'close-find':
        closeFind();
        findButton.focus({preventScroll:true});
        break;
      case 'source': {
        closeFind();
        const opening = button.getAttribute('aria-expanded') !== 'true';
        closeSource();
        if (opening) {
          setSource(button, true);
          const box = button.parentElement;
          const answer = box.previousElementSibling;
          if (box.offsetHeight + answer.offsetHeight > stream.clientHeight) {
            // Leave the first source and its controls reachable for a long answer.
            button.scrollIntoView({block:'start'});
          } else if (box.nextElementSibling?.classList.contains('follow-up') && !box.nextElementSibling.nextElementSibling) {
            stream.scrollTop = stream.scrollHeight;
          } else if (box.nextElementSibling) box.scrollIntoView({block:'nearest'});
          else stream.scrollTop = stream.scrollHeight;
        }
        reading.remember(state.selectedID);
        break;
      }
      case 'answer':
        reading.backToAnswer(selected(state));
        break;
      case 'latest':
        if (latest.hidden) return;
        closeFind();
        if (document.activeElement === latest) stream.focus({preventScroll:true});
        reading.jump(state.selectedID);
        break;
      case 'bots':
        reading.remember(state.selectedID);
        reading.flush();
        listing = true;
        render();
        break;
      case 'open': {
        const id = button.dataset.id;
        if (!selectBot(state, id)) return;
        arrived.delete(id);
        if (persistent) {
          try {
            // Ignore a stale switch when another tab has replaced the snapshot.
            if (router || localStorage.getItem(storageKey) === stored) {
              selection.remember(id);
              draftNotice();
            }
          } catch {
            if (!drafts.hasUnsaved() && !drafts.hasConflict()) {
              notice('Opened this bot. Your selection couldn’t be saved for next time.');
            }
          }
        }
        listing = false;
        render();
        break;
      }
      case 'new': case 'rename':
        closeFind();
        editingID = button.dataset.go === 'rename' ? state.selectedID : null;
        $('#sheet-title').textContent = editingID ? 'Rename bot' : 'New bot';
        $('#create').textContent = editingID ? 'Save' : 'Create';
        $('#create-note').hidden = !!editingID;
        $('#rename-note').hidden = !editingID;
        name.setAttribute('aria-describedby', editingID ? 'rename-note error' : 'create-note error');
        editRequest = {};
        originalName = editingID ? selected(state).name : '';
        name.value = originalName;
        validateName();
        sheet.showModal();
        name.focus();
        if (editingID) name.select();
        break;
      case 'cancel': sheet.close(); break;
    }
  });
  document.addEventListener('keydown', event => {
    if (listing || sheet.open || modelDialog.open || checkInSheet.open || projectSheet.open || taskDialog.open || computerDialog.open || event.defaultPrevented || event.isComposing || event.keyCode === 229) return;
    if ((event.metaKey || event.ctrlKey) && !event.altKey && !event.shiftKey && event.key.toLowerCase() === 'f') {
      event.preventDefault();
      openFind();
    } else if (event.key === 'Escape' && !findBar.hidden) {
      event.preventDefault();
      closeFind();
      findButton.focus({preventScroll:true});
    } else if (event.target === query && ['Enter', 'ArrowUp', 'ArrowDown'].includes(event.key)) {
      event.preventDefault();
      const down = event.key === 'ArrowDown' || (event.key === 'Enter' && event.shiftKey);
      (down ? newer : older).click();
    } else if (event.key === 'Escape' && !back.hidden && event.target !== field) {
      event.preventDefault();
      reading.backToAnswer(selected(state));
    }
  });
  name.addEventListener('input', validateName);
  $('#new-bot').addEventListener('submit', async event => {
    event.preventDefault();
    if (!sheet.open || sheet.hasAttribute('aria-busy')) return;
    const request = editRequest, input = name.value;
    sheet.setAttribute('aria-busy', 'true');
    $('#create').disabled = true;
    try {
      if (router) {
        if (editingID && originalName !== selected(state).name) {
          originalName = selected(state).name;
          $('#error').textContent = 'Renamed to “' + originalName + '” elsewhere. Save again to use your name.';
          return;
        }
        const command = editingID
          ? {type:'rename', botID:editingID, name:input.trim(), previousName:originalName}
          : {type:'create', name:input.trim()};
        const result = await sendToRouter(command);
        if (!result || !sheet.open || editRequest !== request || input !== name.value) return;
        sheet.close();
        if (editingID) $('[data-go="rename"]').focus({preventScroll:true});
        else if (selectBot(state, result.created)) {
          try { selection.remember(state.selectedID); } catch { notice('Couldn’t save the selected bot.'); }
          listing = false;
          render();
          field.focus();
        }
        return;
      }
      await changeHistory(() => {
        if (!sheet.open || editRequest !== request || input !== name.value) return;
        if (editingID && (state.selectedID !== editingID || originalName !== selected(state).name)) {
          originalName = selected(state).name;
          $('#error').textContent = 'Renamed to “' + originalName + '” in another tab. Save again to use your name.';
          return;
        }
        saveName();
      });
    } finally {
      sheet.removeAttribute('aria-busy');
      if (sheet.open) $('#create').disabled = !!nameError(state, name.value, editingID) ||
        (editingID !== null && selected(state).name === name.value.trim());
    }
  });
  function saveName() {
    const next = {...state, bots:state.bots.map(b => b.id === editingID ? {...b} : b)};
    if (editingID) {
      if (!renameBot(next, editingID, name.value)) return validateName();
      if (!save(next)) return;
      // Keep the transcript, reading position and unsent draft in place.
      const bot = selected(state);
      bot.name = selected(next).name;
      reading.remember(bot.id);
      updateIdentity(bot);
      for (const line of stream.querySelectorAll('.message.bot')) {
        line.setAttribute('aria-label', bot.name + ' · ' + line.textContent);
      }
      reading.resume(bot.id);
      sheet.close();
      $('[data-go="rename"]').focus({preventScroll:true});
      return;
    }
    if (!createBot(next, name.value)) return validateName();
    if (!save(next)) return;
    state = next;
    sheet.close();
    listing = false;
    render();
    field.focus();
  }
  field.addEventListener('input', () => {
    const bot = selected(state);
    if (!persistent) bot.draft = field.value;
    else if (drafts.edit(bot, field.value)) draftNotice();
    resizeField();
  });
  field.addEventListener('keydown', event => {
    if (!isSendKey(event)) return;
    event.preventDefault();
    if (!event.repeat && !sendButton.disabled) composer.requestSubmit();
  });
  composer.addEventListener('submit', async event => {
    event.preventDefault();
    if (listing || sendButton.disabled) return;
    const id = state.selectedID, text = field.value, version = drafts.version(id);
    composer.setAttribute('aria-busy', 'true');
    sendButton.disabled = true;
    try {
      if (router) {
        if (!projectsEnabled() && /^(?:check in with |follow up with |(?:帮我)?跟进)[^\n]*\n/iu.test(text.trim())) {
          notice('Update the Router before sending a project update.');
          return;
        }
        const command = {type:'send', botID:id, text:text.trim()};
        if (state.models) command.expectedProvider = phoneRouter.effectiveProvider(state.models, selected(state).provider);
        const sent = await sendToRouter(command, version);
        if (!sent || listing || state.selectedID !== id) return;
        closeFind();
        closeSource();
        reading.jump(id);
        return;
      }
      await changeHistory(() => {
        // Do not submit a replacement edit, a consumed draft or a different bot
        // if this tab changed while waiting for the other writer.
        if (listing || state.selectedID !== id || selected(state).draft !== text ||
            drafts.version(id) !== version || !sendDraft(state, save)) return;
        closeFind();
        closeSource();
        field.value = '';
        resizeField();
        reading.jump(id);
        if (projectRules.parse(text.trim())) syncControls(false);
        else updateShortcuts(selected(state));
        armFollowUps();
      });
    } finally {
      composer.removeAttribute('aria-busy');
      resizeField();
    }
  });

  function fit() {
    const viewport = window.visualViewport;
    if (!viewport || Math.abs(viewport.scale - 1) > 0.01) return;
    document.body.style.setProperty('--height', viewport.height + 'px');
    document.body.style.setProperty('--offset', viewport.offsetTop + 'px');
    document.body.classList.toggle('typing', innerHeight - viewport.height > 100);
  }
  fit();
  render();
  armFollowUps();
  // The browser can restore a raw scroll offset as it first presents the
  // page. Only the bot's absolute message index identifies the right row.
  window.addEventListener('pageshow', () => {
    armFollowUps();
    if (!listing) reading.resume(state.selectedID);
  }, {once:true});
  stream.addEventListener('scroll', () => {
    if (!listing && !document.hidden) reading.scroll(state.selectedID);
  }, {passive:true});
  window.addEventListener('pagehide', reading.flush);
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) reading.flush();
    else armFollowUps();
  });
  // Covers rotation, keyboard changes, and a growing multiline composer.
  new ResizeObserver(() => {
    if (!listing) reading.resume(state.selectedID);
  }).observe(stream);
  window.visualViewport?.addEventListener('resize', fit);
  window.visualViewport?.addEventListener('scroll', fit);
  window.addEventListener('resize', resizeField);
  function refreshHistory(raw) {
    const next = load(raw);
    next.bots.forEach(drafts.restore);
    draftNotice();
    const current = selected(state);
    selection.bind(next);
    markArrivals(next);
    selectBot(next, current.id);
    const updated = selected(next);
    const delivery = onlyDeliveriesSince(updated, current.messages.length);
    const changed = JSON.stringify(current.followUps) !== JSON.stringify(updated.followUps);
    const unchanged = !listing && retainConversation(current, next, true);
    if (!unchanged) {
      reading.flush();
      if (!listing) reading.remember(current.id, false);
    }
    state = next;
    stored = raw;
    armFollowUps();
    if (!unchanged) render();
    else {
      if (field.value !== updated.draft) {
        field.value = updated.draft;
        resizeField();
      }
      if (delivery || changed) syncControls(delivery);
    }
    if (sheet.open) validateName();
  }
  if (router) {
    if (taskSheet) {
      document.addEventListener('visibilitychange', refreshTaskAvailability);
      setInterval(() => {
        if (!document.hidden && stream.querySelector('.task-expiry')) refreshTaskAvailability();
      }, 1000);
    }
    refreshRouter = router.listen(() => state.revision, receiveWorkspace, setConnection);
    watchReplies = router.watchReplies(() =>
      !listing && selected(state).controls.some(phoneRouter.streaming) ? state : null, updatePartials, refreshRouter);
    watchReplies();
    return;
  }
  window.addEventListener('storage', event => {
    if (!persistent) return;
    try {
      if (event.key?.startsWith(draftPrefix)) {
        // Successful sends update the transcript first. Do not render the
        // conversation again for each character typed in a different tab.
        if (event.newValue === null) return;
        const bot = state.bots.find(b => draftPrefix + b.id === event.key);
        if (!bot) return;
        const before = bot.draft;
        drafts.restore(bot);
        draftNotice();
        if (bot.draft === before) return;
        if (listing) {
          const item = [...stream.children].find(el => el.dataset.id === bot.id);
          item?.replaceWith(row(bot));
        } else if (bot === selected(state)) {
          field.value = bot.draft;
          resizeField();
        }
        return;
      }
      if (event.key !== storageKey) return;
      const raw = localStorage.getItem(storageKey);
      if (raw !== stored) refreshHistory(raw);
    } catch {
      notice('Unable to open updated history. Keep this page open and try again.');
    }
  });
  if (location.protocol !== 'file:' && isSecureContext && 'serviceWorker' in navigator) {
    navigator.serviceWorker.register('phone-sw.js', {scope:'./phone.html'})
      .catch(() => { /* The online shell remains usable. */ });
  }
}

// Version 0.3 stored commands rather than rendered messages. The old reducer
// is confined to this one-time import. Replay only the recorded timestamps,
// never synthesize ticks, resume work, or write to the previous storage key.
function legacyHistory(raw, sample) {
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

  try {
    const saved = JSON.parse(raw);
    if (saved.base !== JSON.stringify(sample) || !Array.isArray(saved.operations)) return [];
    const state = copy(sample);
    for (const command of saved.operations) {
      if (!apply(state, command)) return [];
    }
    const messages = state.assistant.messages;
    if (!messages.slice(sample.assistant.messages.length).some(m => m.role === 'user')) return [];
    return messages.map(({role, text, at, stamp}) => ({
      role:role === 'user' ? 'user' : 'bot', text, at, stamp
    }));
  } catch {
    return [];
  }
}

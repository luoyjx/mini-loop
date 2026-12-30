'use strict';

const storageKey = 'proactive:phone:bots:v1';
const greeting = 'Hi, I’m Proactive. What are we working on?';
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
          !bot.messages.every(m => ['bot','user'].includes(m.role) && typeof m.text === 'string')) {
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
  let revision = null;
  function bind(snapshot, reopen = false) {
    revision = snapshot.historyRevision ?? null;
    if (!reopen) return;
    try {
      const saved = JSON.parse(storage().getItem(key));
      if (saved?.revision === revision) selectBot(snapshot, saved.id);
    } catch { /* A damaged selection can never hide a valid transcript. */ }
  }
  function remember(id) {
    storage().setItem(key, JSON.stringify({id, revision}));
  }
  return {bind, remember};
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
    const explicit = note(message.text.trim());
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
  function answer(key) {
    if (key.startsWith('topic:')) {
      const phrase = key.slice(6), hits = [];
      for (let i = writes.length - 1; i >= 0; i--) {
        const entry = writes[i];
        if (notes[entry.index] !== entry) continue;
        entry.words ??= topicWords(entry.detail);
        if (!entry.words.includes(phrase)) continue;
        hits.push(entry);
        if (hits.length === 4) break;
      }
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
  return {notes, add, answer};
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
    if (message.role !== 'bot' || message.stamp || previous.role !== 'user') continue;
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

function reply(message, name, previous) {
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

function draftStore(shared, tab) {
  const entries = new Map(), unsaved = new Map();

  // A suspended tab may miss several successive sends. Match the receipt on
  // the turn itself, looking only at messages appended since the edit began.
  function consumed(bot, entry) {
    for (let i = entry.count; i < bot.messages.length; i++) {
      const m = bot.messages[i];
      if (m.role === 'user' && (m.sentDraft === entry.revision || m.replacedDraft === entry.revision)) return true;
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
        if (copy) entry = {...copy, owned:true, separate:true};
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
    try {
      const revision = revisionID();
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
      unsaved.set(bot.id, {text, inline});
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
  const version = id => unsaved.get(id) ?? entries.get(id)?.revision;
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

function send(state, at = now()) {
  const bot = selected(state);
  const text = bot.draft.trim();
  if (!text || draftOverflow(bot.draft)) return false;
  const message = {role:'user', text, at};
  const answer = reply(message, bot.name, bot.messages.filter(m => m.role === 'user'));
  bot.messages.push(message, {role:'bot', text:answer, at});
  bot.draft = '';
  state.bots.splice(state.bots.indexOf(bot), 1);
  state.bots.unshift(bot);
  return true;
}

// Only clear the field and publish the turn after the transcript write succeeds.
function sendDraft(state, commit) {
  const bot = selected(state);
  const next = {...state, bots:state.bots.map(b => b === bot ? {...b, messages:b.messages.slice()} : b)};
  if (!send(next) || !commit(next, true)) return false;
  state.bots = next.bots;
  return true;
}

// Source buttons and Back to answer retain object references. A write to
// another bot must not invalidate those references or replace the current DOM.
function retainConversation(current, next) {
  const updated = selected(next);
  if (current.id !== updated.id || current.name !== updated.name ||
      current.messages.length !== updated.messages.length) return false;
  for (let i = 0; i < current.messages.length; i++) {
    const a = current.messages[i], b = updated.messages[i];
    for (const key in a) if (a[key] !== b[key]) return false;
    for (const key in b) if (!Object.hasOwn(a, key)) return false;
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

function displayText(bot, index) {
  const message = bot.messages[index];
  const welcome = index === 0 && bot.id === 'proactive' && message.role === 'bot' &&
    !message.stamp && message.text === greeting;
  return welcome ? 'Hi, I’m ' + bot.name + '. What are we working on?' : message.text;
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
      if (saved?.count === count() && Number.isInteger(saved.index) &&
          saved.index >= 0 && saved.index < count() && Number.isFinite(saved.offset) &&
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

if (typeof module === 'object' && module.exports) module.exports = {load, nameError, createBot, renameBot, selectBot, selected, send, memorySources, readingPositions, historyRange, findMessages, isSendKey, draftOverflow, draftStore, sendDraft, selectionStore, historyLock, retainConversation};
if (typeof document !== 'undefined') startPhone();

function startPhone() {
  // WebKit can execute a deferred script before the stylesheet arrives.
  // Measuring an unstyled transcript makes every row appear visible, which
  // would replace a valid saved position with the first row of the window.
  if (document.readyState !== 'complete' && !document.querySelector('link[rel="stylesheet"]')?.sheet) {
    window.addEventListener('load', startPhone, {once:true});
    return;
  }
  const $ = selector => document.querySelector(selector);
  const stream = $('#stream'), sheet = $('#sheet'), name = $('#name'), composer = $('#composer');
  const field = $('textarea'), sendButton = $('#composer button');
  const limitNote = $('#draft-limit');
  const latest = $('#latest');
  const back = $('#back-answer');
  const findButton = $('#find-chat'), findBar = $('#find-bar'), query = $('#find-query');
  const older = $('#find-older'), newer = $('#find-newer'), counter = $('#find-count');
  let matches = [], matchNumber = 0, findTimer;
  const page = {
    first:0, end:0,
    get count() { return selected(state).messages.length; },
    center:showHistory,
    expand(line) {
      const button = line.nextElementSibling?.querySelector('[data-go="source"]');
      if (button) setSource(button, true);
    }
  };
  // Do not write a stale position over another tab's newer conversation.
  const reading = readingPositions(stream, latest, back, () =>
    persistent && localStorage.getItem(storageKey) === stored ? localStorage : null, page);
  const element = (tag, className, text) => {
    const node = document.createElement(tag);
    node.className = className;
    if (text !== undefined) node.textContent = text;
    return node;
  };
  let state, stored, listing = false, persistent = true, editingID = null;
  let originalName, editRequest;
  const drafts = draftStore(() => localStorage, () => sessionStorage);
  const selection = selectionStore(() => localStorage);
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
  function save(candidate = state, sending = false) {
    if (!persistent) return true; // A storage-disabled demo can still run in memory.
    function failed(message) {
      if (sheet.open) $('#error').textContent = message;
      else notice(message);
      return false;
    }
    try {
      const snapshot = {...candidate, historyRevision:revisionID()};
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
  try {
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

  function avatar(bot) {
    if (bot.id === 'proactive') {
      const image = element('img', 'avatar brand');
      image.src = 'apple-touch-icon.png';
      image.alt = '';
      return image;
    }
    const letters = bot.name.split(/\s+/).slice(0,2).map(word => Array.from(word)[0]).join('');
    const initials = element('span', 'avatar', letters.toUpperCase());
    initials.dataset.tone = Number(bot.id.slice(4)) % 6;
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
    const last = bot.messages.at(-1);
    const content = element('span', 'preview');
    const line = element('span', 'line');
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

  function messageFragment(bot, start, end) {
    const fragment = document.createDocumentFragment();
    const sources = memorySources(bot.messages, start, end);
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
      const text = displayText(bot, i);
      const line = element('p', 'message ' + message.role, text);
      line.dataset.index = i;
      line.setAttribute('aria-label', (message.role === 'user' ? 'You' : bot.name) + ' · ' + text);
      line.dir = 'auto';
      if (matches[matchNumber]?.index === i) markMatch(line, matches[matchNumber]);
      fragment.append(line);
      if (sources.has(i)) {
        const box = sourceDisclosure(sources.get(i), i);
        box.dataset.index = i;
        fragment.append(box);
      }
    }
    return fragment;
  }

  function showHistory(index) {
    const bot = selected(state);
    if (!bot.messages.length) return;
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
    line.replaceChildren(text.slice(0, match.start), mark, text.slice(match.end));
    return mark;
  }

  function clearMatch() {
    const line = $('#log .message mark')?.parentElement;
    if (line) line.textContent = line.textContent;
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
    const excess = draftOverflow(field.value);
    sendButton.disabled = composer.hasAttribute('aria-busy') || excess > 0 || !field.value.trim();
    field.setAttribute('aria-invalid', String(excess > 0));
    limitNote.hidden = !excess;
    limitNote.textContent = excess
      ? excess.toLocaleString('en-US') + ' over the ' + messageLimit.toLocaleString('en-US') + ' limit. Shorten to send.'
      : '';
  }

  function updateIdentity(bot) {
    document.title = bot.name + ' · Local demo';
    $('#title').textContent = bot.name;
    const button = $('[data-go="rename"]');
    button.setAttribute('aria-label', bot.name + ', local demo. Rename bot');
    button.querySelector('.avatar')?.remove();
    button.prepend(avatar(bot));
    $('#log').setAttribute('aria-label', 'Chat with ' + bot.name);
    // Personalize only the initial welcome. Never edit the stored transcript.
    if (bot.id === 'proactive' && bot.messages[0]?.role === 'bot' && !bot.messages[0].stamp && bot.messages[0].text === greeting) {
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
      empty.querySelector('h2').textContent = bot.name;
    }
    field.placeholder = 'Message ' + bot.name + '…';
    field.setAttribute('aria-label', 'Message ' + bot.name);
  }

  function render() {
    closeFind();
    reading.clearVisit();
    const bot = selected(state);
    $('#phone').classList.toggle('listing', listing);
    $('#identity').hidden = listing;
    $('#bots-heading').hidden = !listing;
    $('[data-go="bots"]').hidden = listing;
    $('[data-go="new"]').hidden = !listing;
    $('#bottom').hidden = listing;
    if (listing) {
      document.title = 'Bots · Local demo';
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
      empty.append(element('h2', ''), element('p', '', 'Send a message to start the conversation.'));
      log.append(empty);
    }
    updateIdentity(bot);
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
        if (persistent) {
          try {
            // Ignore a stale switch when another tab has replaced the snapshot.
            if (localStorage.getItem(storageKey) === stored) {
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
        $('#rename-note').hidden = !editingID;
        name.setAttribute('aria-describedby', editingID ? 'rename-note error' : 'error');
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
    if (listing || sheet.open || event.defaultPrevented || event.isComposing || event.keyCode === 229) return;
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
  // The browser can restore a raw scroll offset as it first presents the
  // page. Only the bot's absolute message index identifies the right row.
  window.addEventListener('pageshow', () => {
    if (!listing) reading.resume(state.selectedID);
  }, {once:true});
  stream.addEventListener('scroll', () => {
    if (!listing && !document.hidden) reading.scroll(state.selectedID);
  }, {passive:true});
  window.addEventListener('pagehide', reading.flush);
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) reading.flush();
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
    selectBot(next, current.id);
    const updated = selected(next);
    const unchanged = !listing && retainConversation(current, next);
    if (!unchanged) {
      reading.flush();
      if (!listing) reading.remember(current.id, false);
    }
    state = next;
    stored = raw;
    selection.bind(next);
    if (!unchanged) render();
    else if (field.value !== updated.draft) {
      field.value = updated.draft;
      resizeField();
    }
    if (sheet.open) validateName();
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

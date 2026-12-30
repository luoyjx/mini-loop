'use strict';

const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const {load, nameError, createBot, renameBot, selectBot, selected, send, memorySources, readingPositions, isSendKey, draftOverflow} = require('./phone.js');

const fixture = {};
vm.runInNewContext(fs.readFileSync(__dirname + '/work-sample.js', 'utf8'), fixture);
const sample = JSON.parse(JSON.stringify(fixture.proactiveSample));
const fresh = () => load(null, null, sample, 1000);
const reopen = state => load(JSON.stringify(state));
const legacy = operations => JSON.stringify({
  base:JSON.stringify(sample),
  operations:operations.map((op, i) => ({revision:sample.revision + i, at:1000 + i, ...op}))
});

function say(state, text) {
  selected(state).draft = text;
  assert.ok(send(state, 1200));
  return selected(state).messages.at(-1).text;
}

test('a fresh install and untouched old walkthrough open only the Proactive greeting', () => {
  const state = fresh();
  assert.equal(state.bots.length, 1);
  assert.equal(selected(state).name, 'Proactive');
  assert.deepEqual(selected(state).messages, [
    {role:'bot', text:'Hi, I’m Proactive. What are we working on?', at:1000}
  ]);
  const walkthrough = legacy([{type:'watch'}, {type:'tick', at:1090}]);
  assert.deepEqual(load(null, walkthrough, sample, 1000), state);
  assert.deepEqual(load(null, 'invalid', sample, 1000), state);
});

test('names trim, normalize, and reject duplicates, controls and overlong UTF-16 input', () => {
  const state = fresh();
  for (const invalid of ['', '  ', ' proACTive\n', 'a\nb', 'a\u0000b', 'a'.repeat(49), '🦊'.repeat(25)]) {
    assert.ok(nameError(state, invalid));
    assert.equal(createBot(state, invalid), false);
  }
  assert.equal(state.bots.length, 1);
  assert.ok(createBot(state, '  Café  '));
  assert.equal(selected(state).name, 'Café');
  assert.deepEqual(selected(state).messages, []);
  assert.equal(createBot(state, 'CAFE\u0301'), false);
  assert.ok(createBot(state, '🦊'.repeat(24)));
  assert.equal(state.bots.length, 3);
  assert.deepEqual(reopen(state), state);
});

test('renaming updates only the name, persists through reload, and keeps the same conversation', () => {
  const state = fresh();
  say(state, 'Remember that Atlas is due Friday.');
  selected(state).draft = 'Unsent Atlas question';
  createBot(state, 'Design team');
  say(state, 'A separate conversation');
  selected(state).draft = 'Another draft';
  selectBot(state, 'proactive');
  const expected = reopen(state);
  const bot = selected(state);
  const messages = bot.messages;
  assert.ok(renameBot(state, bot.id, '  PROACTIVE  '));
  assert.equal(bot.name, 'PROACTIVE');
  assert.ok(renameBot(state, bot.id, '  Atlas  '));
  assert.equal(selected(state), bot);
  assert.equal(bot.messages, messages);
  selected(expected).name = 'Atlas';
  assert.deepEqual(reopen(state), expected);
  assert.equal(say(state, 'What do you remember?'), '• Atlas is due Friday.');
  assert.match(say(state, 'Who are you?'), /I’m Atlas/);
});

test('invalid, unchanged, missing and duplicate rename targets leave all bot data intact', () => {
  const state = fresh();
  createBot(state, 'Café');
  createBot(state, 'Delta');
  const before = reopen(state);
  for (const input of ['  ', ' Delta ', 'a\nb', 'a'.repeat(49), '🦊'.repeat(25), ' CAFE\u0301 ', 'proACTIVE']) {
    assert.equal(renameBot(state, state.selectedID, input), false);
  }
  assert.equal(renameBot(state, 'missing', 'Test'), false);
  assert.deepEqual(state, before);
  assert.ok(renameBot(state, state.selectedID, '🦊'.repeat(24)));
  assert.ok(createBot(state, 'DELTA'));
});

test('switches and reloads isolate drafts, history and contextual replies by bot', () => {
  let state = fresh();
  say(state, 'Remember that Atlas is due Friday.');
  selected(state).draft = 'Unsent Atlas question';
  assert.ok(createBot(state, 'Studio'));
  const studio = state.selectedID;
  assert.equal(selected(state).draft, '');
  assert.equal(say(state, 'What did I say?'), 'This is your first message here.');
  assert.match(say(state, 'What do you remember?'), /haven’t asked/);
  say(state, 'Remember that blue is our accent.');
  selected(state).draft = 'What did I say?';
  state = reopen(state);
  assert.equal(state.selectedID, studio);
  assert.equal(selected(state).draft, 'What did I say?');
  assert.ok(send(state, 1201));
  assert.equal(selected(state).draft, '');
  assert.equal(selected(state).messages.at(-1).text, 'You said “Remember that blue is our accent.”');
  assert.equal(say(state, 'What do you remember?'), '• blue is our accent.');
  assert.ok(selectBot(state, 'proactive'));
  state = reopen(state);
  assert.equal(selected(state).name, 'Proactive');
  assert.equal(selected(state).draft, 'Unsent Atlas question');
  assert.equal(say(state, 'What do you remember?'), '• Atlas is due Friday.');
  assert.equal(selectBot(state, 'missing'), false);
  assert.equal(state.selectedID, 'proactive');
  assert.ok(selectBot(state, studio));
  assert.equal(say(state, 'What was my first message?'), 'Your first message was “What did I say?”');
  assert.equal(JSON.stringify(selected(state)).includes('Atlas'), false);
});

test('long transcripts retain the earliest turn, all notes, and ordering even with equal timestamps', () => {
  const state = fresh();
  say(state, 'Remember that the kickoff is at 10.');
  for (let i = 0; i < 100; i++) say(state, 'Line ' + i);
  say(state, 'Remember that the review follows.');
  const saved = reopen(state);
  assert.equal(selected(saved).messages.length, 205);
  assert.equal(say(saved, 'What was my first message?'), 'Your first message was “Remember that the kickoff is at 10.”');
  assert.equal(say(saved, 'What do you remember?'), '• the kickoff is at 10.\n• the review follows.');
  assert.equal(say(saved, 'What did I say?'), 'You said “What do you remember?”');
});

test('correcting a date preserves note order and history across equal timestamps, rename and reload', () => {
  let state = fresh();
  const first = 'Remember that the release date is October 14.';
  assert.ok(createBot(state, 'Launch'));
  const id = state.selectedID;
  say(state, first);
  const original = selected(state).messages.map(message => ({...message}));
  say(state, 'Remember that Maya owns the launch notes.');
  for (let i = 0; i < 31; i++) say(state, 'Entry ' + i);
  assert.ok(selectBot(state, 'proactive'));
  say(state, 'Remember that the release date is December 3.');
  assert.ok(selectBot(state, id));
  say(state, 'Actually, the release date is October 21.');
  assert.ok(renameBot(state, id, 'Release'));
  state = reopen(state);
  assert.deepEqual(selected(state).messages.slice(0, 2), original);
  assert.equal(say(state, 'What was my first message?'), `Your first message was “${first}”`);
  const date = say(state, 'What is the release date?');
  assert.match(date, /October 21/);
  assert.doesNotMatch(date, /October 14/);
  assert.equal(say(state, 'What do you remember?'), '• the release date is October 21.\n• Maya owns the launch notes.');
  say(state, 'Remember that the release date is October 22.');
  assert.equal(say(state, 'What do you remember?'), '• the release date is October 22.\n• Maya owns the launch notes.');
  assert.ok(selectBot(state, 'proactive'));
  assert.equal(say(state, 'What do you remember?'), '• the release date is December 3.');
});

test('topic recall finds only saved whole phrases beyond the current page', () => {
  let state = fresh();
  const note = 'Remember that Atlas: kickoff starts at 10.';
  const question = 'What do you remember about ATLAS kickoff?';
  assert.ok(createBot(state, 'Launch'));
  const id = state.selectedID;
  say(state, 'Atlas kickoff starts at 9.');
  say(state, 'Remember that AtlasX kickoff starts at 8.');
  say(state, 'Remember that Atlas pilot kickoff starts at 11.');
  assert.equal(say(state, question), 'I don’t have any saved notes about that in this chat.');
  say(state, note);
  for (let i = 0; i < 31; i++) say(state, 'Entry ' + i);
  assert.ok(renameBot(state, id, 'Release'));
  assert.ok(selectBot(state, 'proactive'));
  say(state, 'Remember that Atlas kickoff starts at noon.');
  state = reopen(state);
  assert.ok(selectBot(state, id));
  assert.equal(say(state, question), 'Atlas: kickoff starts at 10.');
  const messages = selected(state).messages;
  const sources = memorySources(messages);
  assert.equal(sources.size, 1);
  assert.deepEqual(sources.get(messages.length - 1).map(m => m.text), [note]);
});

test('topic recall ranks current values and keeps earlier sources with equal timestamps', () => {
  const state = fresh();
  const question = 'What do you remember about Atlas?';
  const original = 'Remember that Maya owns the Atlas launch.';
  const update = 'Actually, Jordan owns the Atlas launch.';
  const notes = ['Atlas is internal.', 'Atlas uses blue.', 'Atlas ships Friday.'];
  say(state, original);
  say(state, question);
  const first = selected(state).messages.length - 1;
  for (const note of notes) say(state, 'Remember that ' + note);
  say(state, update);
  assert.equal(say(state, 'What do you remember about Maya?'), 'I don’t have any saved notes about that in this chat.');
  say(state, question);
  const messages = selected(reopen(state)).messages;
  const sources = memorySources(messages);
  assert.equal(sources.size, 2);
  assert.deepEqual(sources.get(first).map(m => m.text), [original]);
  const visible = '• Jordan owns the Atlas launch.\n• Atlas ships Friday.\n• Atlas uses blue.';
  assert.ok(messages.at(-1).text.includes(visible));
  assert.notEqual(messages.at(-1).text, visible);
  assert.doesNotMatch(messages.at(-1).text, /Atlas is internal|Maya/);
  assert.deepEqual(sources.get(messages.length - 1).map(m => m.text),
    [update, 'Remember that ' + notes[2], 'Remember that ' + notes[1]]);
});

test('each date answer cites its own source even when dates and timestamps match', () => {
  let state = fresh();
  const question = 'What’s the release date?';
  const note = 'Remember that the release date is October 14.';
  assert.ok(createBot(state, 'Launch'));
  const id = state.selectedID;
  say(state, note);
  for (let i = 0; i < 31; i++) say(state, 'Entry ' + i);
  say(state, question);
  const firstAnswer = selected(state).messages.length - 1;
  assert.ok(selectBot(state, 'proactive'));
  say(state, question);
  say(state, note);
  assert.equal(memorySources(selected(state).messages).size, 0);

  assert.ok(selectBot(state, id));
  const correction = selected(state).messages.length;
  say(state, 'Actually, the release date is October 14.');
  say(state, 'Remember that the beta release date is October 14.');
  say(state, 'What do you remember?');
  say(state, question);
  assert.ok(renameBot(state, id, 'Release'));
  state = reopen(state);
  const messages = selected(state).messages;
  const sources = memorySources(messages);
  assert.equal(sources.size, 2);
  assert.equal(sources.get(firstAnswer)[0], messages[0]);
  assert.equal(sources.get(messages.length - 1)[0], messages[correction]);
});

test('dates, corrections and questions do not create unrequested notes', () => {
  const state = fresh();
  say(state, 'The release date is October 14.');
  say(state, 'October 17.');
  say(state, 'Actually, the release date is October 21.');
  say(state, 'What is the release date?');
  assert.match(say(state, 'What do you remember?'), /haven’t asked/);
});

test('only matching named dates change, without treating old conversation as new corrections', () => {
  let state = fresh();
  say(state, 'Remember that the release date is April 15.');
  selected(state).messages.push({role:'user', text:'Actually, the release date is May 1.', at:1200});
  state = reopen(state);
  assert.equal(say(state, 'What’s the release date?'), 'The release date is April 15.');
  say(state, 'Remember that the beta release date is March 19.');
  say(state, 'Actually, the release date is February 29, 2027.');
  say(state, 'Actually, the release date is May 5?');
  say(state, 'Actually, the release date is July 1 and reviews start now.');
  say(state, 'Correction: the release date is 04/05.');
  assert.equal(say(state, 'When is the release date?'), 'The release date is April 15.');
  assert.match(say(state, 'Correction: the Release date is now February 29, 2028.'), /Updated/);
  assert.equal(say(state, "What's release date?"), 'The Release date is February 29, 2028.');
  assert.equal(say(state, 'When is the beta release date?'), 'The beta release date is March 19.');
});

test('owner answers keep their original sources after reassignment, rename and reload', () => {
  let state = fresh();
  const question = 'Who owns the launch notes?';
  const original = 'Remember that Maya owns the launch notes.';
  const correction = 'Actually, Jordan Lee owns the launch notes.';
  assert.ok(createBot(state, 'Launch'));
  const id = state.selectedID;
  say(state, original);
  assert.equal(say(state, question), 'Maya owns the launch notes.');
  say(state, 'Remember that drafts stay internal.');
  say(state, correction);
  say(state, 'Actually, Maya and Sam own the launch notes.');
  assert.ok(selectBot(state, 'proactive'));
  say(state, 'Remember that Alex owns the launch notes.');
  assert.ok(selectBot(state, id));
  assert.equal(say(state, 'Who’s responsible for the launch notes?'), 'Jordan Lee owns the launch notes.');
  say(state, 'Remember that Sam owns the launch notes.');
  assert.ok(renameBot(state, id, 'Release'));
  state = reopen(state);
  const messages = selected(state).messages;
  const cited = Array.from(memorySources(messages), ([i, sources]) => [messages[i].text, ...sources.map(m => m.text)]);
  assert.deepEqual(cited, [['Maya owns the launch notes.', original], ['Jordan Lee owns the launch notes.', correction]]);
  assert.equal(say(state, 'What do you remember?'), '• Sam owns the launch notes.\n• drafts stay internal.');
  assert.ok(selectBot(state, 'proactive'));
  assert.equal(say(state, question), 'Alex owns the launch notes.');
});

test('neither an approver nor an old unmarked correction replaces a saved owner', () => {
  const state = fresh();
  say(state, 'Remember that Renée owns the kickoff guide.');
  say(state, 'Remember that Maya approves the kickoff guide.');
  selected(state).messages.push({role:'user', text:'Actually, Chris owns the kickoff guide.', at:1200});
  say(state, 'Actually, Chris is reviewing the kickoff guide.');
  say(state, 'Actually, Alex owns the kickoff guide and Jordan owns the timeline.');
  say(state, 'Actually, Nobody owns the kickoff guide.');
  assert.equal(say(state, 'Who is the owner of the kickoff guide?'), 'Renée owns the kickoff guide.');
  const handoff = 'Correction: Sam Rivera is now responsible for the kickoff guide.';
  say(state, handoff);
  assert.equal(say(state, 'Who owns Kickoff Guide?'), 'Sam Rivera owns the kickoff guide.');
  const messages = selected(state).messages;
  assert.deepEqual(memorySources(messages).get(messages.length - 1).map(m => m.text), [handoff]);
  assert.equal(say(state, 'What do you remember?'), '• Sam Rivera owns the kickoff guide.\n• Maya approves the kickoff guide.');
});

test('owner corrections require one person and an existing owner even for a named date', () => {
  const state = fresh();
  say(state, 'Remember that the release date is October 14.');
  say(state, 'Maya owns the release date.');
  say(state, 'Actually, Jordan Lee owns the release date.');
  say(state, 'Who owns the release date?');
  assert.equal(say(state, 'What do you remember?'), '• the release date is October 14.');
  say(state, 'Remember that Alex owns the release date.');
  say(state, 'Actually, the release date is October 21.');
  say(state, 'Sam owns the release date.');
  say(state, 'Actually, Maya owns the release date?');
  assert.equal(say(state, 'Who owns the release date?'), 'Alex owns the release date.');
  assert.equal(say(state, 'What’s the release date?'), 'The release date is October 21.');
});

test('reading resumes on the same bubble after switching bots, reflow and an appended turn', () => {
  let height = 80, y = 0;
  const latest = {};
  const bubble = i => ({
    getBoundingClientRect() {
      const top = 64 + i * height - y;
      return {top, bottom:top + height, height};
    }
  });
  const lines = Array.from({length:100}, (_, i) => bubble(i));
  const stream = {
    clientHeight:480,
    get scrollHeight() { return height * lines.length; },
    get scrollTop() { return y; },
    set scrollTop(value) { y = Math.max(0, Math.min(value, this.scrollHeight - this.clientHeight)); },
    getBoundingClientRect:() => ({top:64}),
    getElementsByClassName:() => lines
  };
  const end = () => stream.scrollHeight - stream.clientHeight;
  const reading = readingPositions(stream, latest);
  reading.resume('a');
  assert.equal(y, end());
  assert.equal(latest.hidden, true);
  stream.scrollTop = 18 * height + 12;
  reading.remember('a');
  assert.equal(latest.hidden, false);
  reading.resume('b');
  assert.equal(y, end());
  stream.scrollTop = 6 * height;
  reading.remember('b');
  height = 60;
  lines.push(bubble(100), bubble(101));
  reading.resume('a');
  assert.equal(y, 18 * height + 12);
  reading.jump('a');
  assert.equal(y, end());
  assert.equal(latest.hidden, true);
  reading.resume('b');
  assert.equal(y, 6 * height);
  assert.equal(latest.hidden, false);
  stream.scrollTop = end() - 48;
  reading.remember('b');
  assert.equal(latest.hidden, true);
  stream.clientHeight = 300;
  reading.resume('b');
  assert.equal(y, end());
  reading.resume('a');
  assert.equal(y, end());
});

function readingPage(getStorage) {
  const lines = Array.from({length:100}, (_, i) => ({
    getBoundingClientRect() {
      const top = 30 + i * 50 - stream.scrollTop;
      return {top, bottom:top + 50, height:50};
    }
  }));
  let y = 0;
  const stream = {
    clientHeight:400, scrollHeight:5030,
    get scrollTop() { return y; },
    set scrollTop(value) { y = Math.max(0, Math.min(value, this.scrollHeight - this.clientHeight)); },
    getBoundingClientRect:() => ({top:0}),
    getElementsByClassName:() => lines
  };
  const latest = {};
  return {stream, latest, ...readingPositions(stream, latest, {}, getStorage)};
}

test('reload restores per-bot reading offsets, including the first bubble, and latest clears only its own', () => {
  const entries = new Map();
  const storage = () => ({
    getItem:key => entries.get(key),
    setItem:(key, value) => entries.set(key, value),
    removeItem:key => entries.delete(key)
  });
  const first = readingPage(storage);
  first.resume('a');
  first.stream.scrollTop = 1200;
  first.remember('a');
  first.stream.scrollTop = 444.5;
  first.remember('a');
  assert.equal(entries.size, 0);
  first.flush();
  assert.deepEqual([...entries], [['proactive:phone:reading:v1:a', JSON.stringify({index:8, offset:-14.5, count:100})]]);
  first.resume('b');
  first.stream.scrollTop = 0;
  first.remember('b');
  first.flush();
  const reopened = readingPage(storage);
  reopened.resume('a');
  assert.equal(reopened.stream.scrollTop, 444.5);
  assert.equal(reopened.latest.hidden, false);
  reopened.stream.scrollTop = 630;
  reopened.remember('a');
  reopened.jump('a');
  reopened.flush();
  assert.equal(entries.size, 1);
  const again = readingPage(storage);
  again.resume('a');
  assert.equal(again.stream.scrollTop, 4630);
  again.resume('b');
  assert.equal(again.stream.scrollTop, 0);
  again.stream.scrollTop = 4620;
  again.remember('b');
  assert.equal(entries.size, 0);
});

test('stale, malformed or blocked reading storage falls back to latest without disabling in-page return', () => {
  const bad = ['{', 'null', {count:99, index:0, offset:0}, {count:100, index:-1, offset:0},
    {count:100, index:100, offset:0}, {count:100, index:1.5, offset:0},
    {count:100, index:0, offset:'10'}, {count:100, index:0, offset:400}];
  for (const value of bad) {
    const page = readingPage(() => ({getItem:() => typeof value === 'string' ? value : JSON.stringify(value)}));
    page.resume('a');
    assert.equal(page.stream.scrollTop, 4630);
    assert.equal(page.latest.hidden, true);
  }
  const blocked = readingPage(() => { throw new Error('Storage unavailable'); });
  blocked.resume('a');
  blocked.stream.scrollTop = 92;
  blocked.remember('a');
  blocked.flush();
  blocked.resume('b');
  assert.equal(blocked.latest.hidden, true);
  blocked.resume('a');
  assert.equal(blocked.stream.scrollTop, 92);
  blocked.jump('a');
  assert.equal(blocked.latest.hidden, true);
});

test('View in chat and Back to answer use the cited turn, even with duplicate notes and newer replies', () => {
  const state = fresh(), bot = selected(state);
  const note = 'Remember that Maya owns Atlas.';
  say(state, note);
  const second = bot.messages.length;
  say(state, note);
  for (let i = 0; i < 32; i++) say(state, 'Entry ' + i);
  say(state, 'Who owns Atlas?');
  const index = bot.messages.length - 1;
  say(state, 'Thanks!');
  bot.draft = 'Leave this draft in place';
  const original = JSON.stringify(state);
  const [source] = memorySources(bot.messages).get(index);
  let focused, visible;
  const marks = new Set();
  const lines = bot.messages.map((_, i) => ({
    classList:{add:() => marks.add(i), remove:() => marks.delete(i)},
    getBoundingClientRect:() => ({top:i * 50, bottom:i * 50 + 50, height:50}),
    focus() { focused = i; },
    scrollIntoView() { visible = i; }
  }));
  const stream = {
    clientHeight:350, scrollTop:0, scrollHeight:lines.length * 50,
    getBoundingClientRect:() => ({top:0}),
    getElementsByClassName:() => lines,
    contains:line => lines.includes(line)
  };
  const latest = {}, back = {hidden:true};
  const reading = readingPositions(stream, latest, back);
  reading.viewSource(bot, index, source);
  assert.deepEqual([focused, visible], [second, second]);
  assert.deepEqual([...marks], [second]);
  assert.ok(latest.hidden && !back.hidden);
  reading.backToAnswer(bot);
  assert.deepEqual([focused, visible], [index, index]);
  assert.equal(marks.size, 0);
  assert.ok(!latest.hidden && back.hidden);
  assert.equal(JSON.stringify(state), original);

  // A reload replaces every message object, even when the IDs and words are the same.
  const refreshed = selected(reopen(state));
  reading.viewSource(refreshed, index, source);
  assert.ok(back.hidden);
  reading.viewSource(bot, index, source);
  reading.backToAnswer(refreshed);
  assert.ok(back.hidden);
  assert.equal(focused, second);
  reading.viewSource(bot, index, source);
  reading.clearVisit();
  reading.backToAnswer(bot);
  assert.ok(back.hidden);
  assert.equal(focused, second);
});

test('only plain Enter triggers a send shortcut, never an IME confirmation', () => {
  const enter = {key:'Enter', keyCode:13, isComposing:false};
  assert.ok(isSendKey(enter));
  for (const other of [{key:'Escape'}, {isComposing:true}, {keyCode:229}, {defaultPrevented:true},
                       {shiftKey:true}, {ctrlKey:true}, {altKey:true}, {metaKey:true}]) {
    assert.equal(isSendKey({...enter, ...other}), false);
  }
});

test('the composer retains oversized pasted text across switches and reloads', () => {
  const markup = fs.readFileSync(__dirname + '/phone.html', 'utf8');
  assert.doesNotMatch(markup, /<textarea\b[^>]*\bmaxlength\b/i);
  let state = fresh();
  const limit = 'x'.repeat(3998) + '📅';
  const draft = limit + '\nKeep this internal.';
  const bot = selected(state);
  bot.draft = draft;
  assert.equal(draftOverflow(draft), 20);
  assert.equal(send(state), false);
  assert.ok(createBot(state, 'Launch'));
  selected(state).draft = 'Review the timeline';
  state = reopen(state);
  assert.equal(draftOverflow(selected(state).draft), 0);
  assert.ok(selectBot(state, bot.id));
  assert.equal(selected(state).draft, draft);
  assert.equal(selected(state).messages.length, 1);
  assert.equal(draftOverflow(limit), 0);
  selected(state).draft = limit;
  assert.ok(send(state));
  assert.equal(selected(state).messages.at(-2).text, limit);
});

test('invalid drafts never append either side of a turn or clear the text', () => {
  const state = fresh();
  const bot = selected(state);
  for (const draft of [' ', 'a'.repeat(4001)]) {
    bot.draft = draft;
    assert.equal(send(state, 1200), false);
    assert.equal(bot.draft, draft);
    assert.equal(bot.messages.length, 1);
  }
  assert.ok(say(state, 'a'.repeat(4000)));
  assert.equal(bot.messages.length, 3);
});

test('0.3 import preserves a used conversation once and never resumes a pending reminder', () => {
  const old = legacy([
    {type:'watch'},
    {type:'chat', text:'Remember that Atlas ships Friday.'},
    {type:'chat', text:'Remind me in 10 seconds to check on Atlas'}
  ]);
  const state = load(null, old, sample, 5000);
  const messages = selected(state).messages;
  assert.equal(messages.length, sample.assistant.messages.length + 4);
  assert.equal(messages[0].text, sample.assistant.messages[0].text);
  assert.equal(messages.at(-1).text, 'I’ll remind you here.');
  assert.equal(messages.at(-2).at, 1002);
  assert.equal('reminders' in state, false);
  assert.equal(say(state, 'What do you remember?'), '• Atlas ships Friday.');
  const updated = JSON.stringify(state);
  assert.equal(JSON.stringify(load(updated, old, sample, 6000)), updated);
  assert.equal(sample.assistant.messages.length, 3);
  assert.equal(sample.assistant.reminders.length, 0);
});

test('a previously delivered result imports as text with no new work or alerts', () => {
  const old = legacy([
    {type:'watch'},
    {type:'acceptHelp', id:'offer-launch'},
    {type:'tick', at:1010}
  ]);
  const state = load(null, old, sample, 5000);
  assert.equal(selected(state).messages.length, 6);
  assert.match(selected(state).messages.at(-1).text, /ENG-482/);
  assert.equal(selected(state).messages.at(-1).role, 'bot');
  assert.equal('jobs' in state, false);
});

test('corrupt or ambiguous bot data does not silently reset or mix conversations', () => {
  const state = fresh();
  assert.throws(() => load('{bad'));
  assert.throws(() => load(JSON.stringify({...state, selectedID:'other'})));
  state.bots.push({...state.bots[0], name:'Other'});
  assert.throws(() => reopen(state));
});

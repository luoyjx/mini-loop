'use strict';

const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const {load, nameError, createBot, renameBot, selectBot, selected, send, memorySources, readingPositions, isSendKey, draftOverflow} = require('./phone.js');
const {draftStore, sendDraft, historyRange, selectionStore} = require('./phone.js');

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

test('Find in chat matches literal text once per message across pages and only in the current bot', () => {
  const {findMessages} = require('./phone.js');
  const state = fresh();
  const primary = selected(state);
  assert.ok(renameBot(state, primary.id, 'Account review'));
  assert.deepEqual(findMessages(primary, 'ACCOUNT REVIEW'), [{index:0, start:8, end:22}]);
  assert.deepEqual(findMessages(primary, 'Proactive'), []);
  assert.ok(createBot(state, 'Launch'));
  const bot = selected(state);
  bot.draft = 'Unsent draft';
  bot.messages = Array.from({length:10000}, (_, index) => ({
    role:index % 2 ? 'bot' : 'user', text:'No update.', at:123
  }));
  bot.messages[10].text = '📎 İ Atlas[1].* and Atlas[1].*';
  bot.messages[5000].text = 'Atlas1 was delivered.';
  bot.messages[9999].text = 'x'.repeat(3900) + 'ATLAS[1].*';
  const before = JSON.stringify(state);
  const results = findMessages(bot, '  atlas[1].*  ');
  assert.deepEqual(results, [{index:9999, start:3900, end:3910}, {index:10, start:5, end:15}]);
  for (const {index,start,end} of results) {
    assert.equal(bot.messages[index].text.slice(start, end).toLowerCase(), 'atlas[1].*');
  }
  for (const query of ['Unsent draft', 'Account review', '  ', '']) {
    assert.deepEqual(findMessages(bot, query), []);
  }
  assert.deepEqual(findMessages(primary, 'Atlas[1].*'), []);
  assert.equal(JSON.stringify(state), before);
});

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

test('history seeks absolute rows at either end or in the middle of a long chat', () => {
  assert.deepEqual(historyRange(0, -1), {first:0, end:0});
  assert.deepEqual(historyRange(44, 43), {first:0, end:44});
  for (const count of [179, 180, 181, 1000, 10000]) {
    for (const index of [0, 10, Math.floor(count / 2), count - 1]) {
      const {first, end} = historyRange(count, index);
      assert(first >= 0 && first <= index && end > index && end <= count);
      assert.equal(end - first, Math.min(count, 180));
    }
  }
});

test('only requested answers get sources, even if the question or correction is off screen', () => {
  const state = fresh(), bot = selected(state);
  say(state, 'Remember that Maya owns Atlas.');
  const original = bot.messages.at(-2);
  say(state, 'Who owns Atlas?');
  const answer = bot.messages.length - 1;
  say(state, 'Actually, Jordan Lee owns Atlas.');
  const correction = bot.messages.at(-2);
  say(state, 'Who owns Atlas?');
  const last = bot.messages.length - 1;
  assert.deepEqual([...memorySources(bot.messages, answer, answer + 1)], [[answer, [original]]]);
  assert.deepEqual([...memorySources(bot.messages, last, last + 1)], [[last, [correction]]]);
  assert.equal(memorySources(bot.messages, answer + 1, last).size, 0);
});

test('a page edge is not the last message, and scroll preserves the first visible absolute row', () => {
  const lines = [], entries = new Map();
  const storage = () => ({
    getItem:key => entries.get(key), setItem:(key, value) => entries.set(key, value),
    removeItem:key => entries.delete(key)
  });
  const stream = {
    scrollTop:0, clientHeight:400,
    get scrollHeight() { return lines.length * 50; },
    getBoundingClientRect:() => ({top:0}), getElementsByClassName:() => lines
  };
  const page = {
    count:10000, first:0,
    center(index) {
      const {first, end} = historyRange(this.count, index);
      this.first = first;
      lines.length = 0;
      for (let i = first; i < end; i++) {
        lines.push({getBoundingClientRect:() => {
          const top = (i - this.first) * 50 - stream.scrollTop;
          return {top, bottom:top + 50, height:50};
        }});
      }
    }
  };
  const key = 'proactive:phone:reading:v1:a';
  entries.set(key, JSON.stringify({count:10000, index:5115, offset:-4}));
  const latest = {};
  const reader = readingPositions(stream, latest, {}, storage, page);
  reader.resume('a');
  assert.equal(page.first + (stream.scrollTop - 4) / 50, 5115);
  for (const y of [8600, 73, 8454]) {
    const expected = page.first * 50 + y;
    stream.scrollTop = y;
    reader.scroll('a');
    reader.flush();
    assert.equal(page.first * 50 + stream.scrollTop, expected);
    assert.equal(latest.hidden, false);
    assert.equal(JSON.parse(entries.get(key)).index, Math.floor(expected / 50));
  }
  reader.jump('a');
  assert.equal(page.first + lines.length, 10000);
  assert.equal(latest.hidden, true);
  assert.equal(entries.size, 0);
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

function draftStorage() {
  const values = new Map();
  return {
    getItem:key => values.get(key) ?? null,
    setItem:(key, value) => values.set(key, value),
    removeItem:key => values.delete(key)
  };
}

test('100 edits never serialize messages and even an empty edit supersedes an inline v1 draft', () => {
  const local = draftStorage(), tab = draftStorage();
  const drafts = draftStore(() => local, () => tab);
  const state = fresh();
  selected(state).draft = 'Untouched older bot';
  createBot(state, 'Design');
  const bot = selected(state);
  bot.draft = 'Older inline draft';
  const baseline = JSON.stringify(state);
  const key = 'proactive:phone:draft:v1:' + bot.id;
  const reload = () => {
    const next = load(baseline);
    next.bots.forEach(draftStore(() => local, () => tab).restore);
    return selected(next).draft;
  };
  for (const malformed of ['{', 'null', '{"text":"wrong"}', '{"revision":"1","text":{}}']) {
    local.setItem(key, malformed);
    assert.equal(reload(), bot.draft);
  }
  bot.messages.toJSON = () => assert.fail('typing serialized the history');
  for (let i = 1; i <= 100; i++) drafts.edit(bot, 'a'.repeat(i));
  assert.equal(reload(), 'a'.repeat(100));
  const full = 'a'.repeat(4100) + '\nKeep this internal.  ';
  drafts.edit(bot, full);
  assert.equal(reload(), full);
  drafts.edit(bot, '');
  assert.equal(reload(), '');
  delete bot.messages.toJSON;
  renameBot(state, bot.id, 'Product');
  const saved = load(drafts.serialize(state));
  assert.equal(selected(saved).draft, '');
  assert.equal(saved.bots[1].draft, 'Untouched older bot');
});

test('a failed send preserves both drafts and history, and a successful send survives interrupted cleanup', () => {
  const local = draftStorage(), tab = draftStorage();
  const drafts = draftStore(() => local, () => tab);
  const state = fresh();
  drafts.edit(selected(state), 'Project notes');
  createBot(state, 'Hiring');
  drafts.edit(selected(state), 'Candidate interview');
  const before = reopen(state);
  assert.equal(sendDraft(state, () => false), false);
  assert.deepEqual(state, before);
  const retry = load(drafts.serialize(state));
  retry.bots.forEach(draftStore(() => local, () => tab).restore);
  assert.deepEqual(retry, before);
  local.removeItem = () => { throw new Error('Unavailable'); };
  let raw;
  assert.ok(sendDraft(state, next => {
    raw = drafts.serialize(next, true);
    drafts.sent(selected(next));
    return true;
  }));
  const after = load(raw);
  after.bots.forEach(draftStore(() => local, () => tab).restore);
  assert.equal(selected(after).draft, '');
  assert.equal(selected(after).messages[0].text, 'Candidate interview');
  assert.equal(after.bots[1].draft, 'Project notes');
});

test('diverging same-bot edits survive reload in their own tabs and sending one preserves the other', () => {
  const local = draftStorage(), a = draftStorage(), b = draftStorage();
  const first = draftStore(() => local, () => a);
  const second = draftStore(() => local, () => b);
  const one = fresh(), two = fresh();
  first.edit(selected(one), 'First draft');
  second.restore(selected(two));
  second.edit(selected(two), 'Second draft');
  first.restore(selected(one));
  assert.ok(first.hasConflict());
  assert.equal(selected(one).draft, 'First draft');
  assert.ok(renameBot(one, 'proactive', 'Design'));
  first.edit(selected(one), 'Revised after rename');
  const renamed = first.serialize(one);
  assert.equal(renamed.includes('Revised after rename'), false);
  const reopened = draftStore(() => local, () => a);
  const after = load(renamed);
  reopened.restore(selected(after));
  assert.equal(selected(after).name, 'Design');
  assert.equal(selected(after).draft, 'Revised after rename');
  let raw;
  assert.ok(sendDraft(after, next => {
    raw = reopened.serialize(next, true);
    reopened.sent(selected(next));
    return true;
  }));
  assert.equal(reopened.hasConflict(), false);
  const remote = load(raw);
  second.restore(selected(remote));
  assert.equal(selected(remote).draft, 'Second draft');
  assert.equal(selected(remote).messages.at(-2).text, 'Revised after rename');
});

test('a newer shared draft survives sending before its storage event reaches this tab', () => {
  const local = draftStorage(), a = draftStorage(), b = draftStorage();
  const one = fresh(), two = fresh();
  const first = draftStore(() => local, () => a);
  const second = draftStore(() => local, () => b);
  first.edit(selected(one), 'Ready to send');
  second.restore(selected(two));
  second.edit(selected(two), 'Keep this separate');
  let raw;
  assert.ok(sendDraft(one, (next, sending) => {
    raw = first.serialize(next, sending);
    first.sent(selected(next));
    return true;
  }));
  const after = load(raw);
  const blocked = () => { throw new Error('Session storage blocked'); };
  draftStore(() => local, blocked).restore(selected(after));
  assert.equal(selected(after).messages.at(-2).text, 'Ready to send');
  assert.equal(selected(after).draft, 'Keep this separate');
});

test('a stale editor keeps a tab copy before a storage event arrives', () => {
  const local = draftStorage(), a = draftStorage(), b = draftStorage();
  const shared = fresh(), separate = fresh();
  draftStore(() => local, () => a).edit(selected(shared), 'First');
  const second = draftStore(() => local, () => b);
  second.edit(selected(separate), 'Second');
  assert.ok(second.hasConflict());
  const restored = fresh();
  draftStore(() => local, () => b).restore(selected(restored));
  assert.equal(selected(restored).draft, 'Second');
  draftStore(() => local, () => a).restore(selected(restored));
  assert.equal(selected(restored).draft, 'First');
});

test('a quota failure mid-edit can recover in the tab without reviving the shorter draft after send', () => {
  const local = draftStorage(), tab = draftStorage();
  const open = () => draftStore(() => local, () => tab);
  const editor = open(), state = fresh();
  editor.edit(selected(state), 'Brief');
  local.setItem = () => { throw new Error('Quota exceeded'); };
  editor.edit(selected(state), 'Brief for Monday');
  const recovered = open(), next = fresh();
  recovered.restore(selected(next));
  assert.equal(selected(next).draft, 'Brief for Monday');
  local.removeItem = tab.removeItem = () => { throw new Error('Blocked'); };
  let raw;
  assert.ok(sendDraft(next, (turn, sending) => {
    raw = recovered.serialize(turn, sending);
    recovered.sent(selected(turn));
    return true;
  }));
  const after = load(raw);
  open().restore(selected(after));
  assert.equal(selected(after).draft, '');
});

test('a suspended editor skips its consumed draft even after two sends with identical text', () => {
  const local = draftStorage(), a = draftStorage(), b = draftStorage();
  const suspended = draftStore(() => local, () => a), active = draftStore(() => local, () => b);
  const tab = fresh(), state = fresh();
  suspended.edit(selected(tab), 'Review the budget');
  active.restore(selected(state));
  let raw;
  const submit = () => {
    assert.ok(sendDraft(state, (turn, sending) => {
      raw = active.serialize(turn, sending);
      active.sent(selected(turn));
      return true;
    }));
  };
  submit();
  active.edit(selected(state), 'Review the budget');
  submit();
  const resumed = load(raw);
  suspended.restore(selected(resumed));
  assert.equal(selected(resumed).draft, '');
  assert.equal(suspended.hasConflict(), false);
  assert.equal(a.getItem('proactive:phone:draft:v1:proactive'), null);
  // Text equality alone should never consume a newly written draft.
  suspended.edit(selected(resumed), 'Review the budget');
  const latest = load(raw);
  suspended.restore(selected(latest));
  assert.equal(selected(latest).draft, 'Review the budget');
});

test('both storage areas are full, another tab renames, and retry saves exactly one turn', () => {
  const local = draftStorage(), tab = draftStorage();
  const editor = draftStore(() => local, () => tab), state = fresh();
  const bot = selected(state);
  const before = bot.messages.length;
  editor.edit(bot, 'First');
  const put = local.setItem;
  local.setItem = tab.setItem = () => { throw new Error('Full'); };
  editor.edit(bot, 'Second');
  editor.edit(bot, 'Final');
  assert.equal(editor.hasUnsaved(), true);
  assert.equal(sendDraft(state, () => false), false);
  assert.equal(selected(state).draft, 'Final');
  assert.equal(bot.messages.length, before);
  const update = load(editor.serialize(state));
  assert.equal(selected(update).draft, '');
  assert.ok(renameBot(update, bot.id, 'Customer briefing'));
  editor.restore(selected(update));
  assert.equal(selected(update).draft, 'Final');
  local.setItem = put;
  let raw;
  assert.ok(sendDraft(update, (turn, sending) => {
    raw = editor.serialize(turn, sending);
    editor.sent(selected(turn));
    return true;
  }));
  const after = load(raw);
  draftStore(() => local, () => tab).restore(selected(after));
  assert.equal(selected(after).messages.length, before + 2);
  assert.equal(selected(after).messages.at(-2).text, 'Final');
  assert.equal(selected(after).draft, '');
  assert.equal(editor.hasUnsaved(), false);
});

test('an unsaved edit never leaks into a rename and writing resumes when quota returns', () => {
  const local = draftStorage(), tab = draftStorage();
  const editor = draftStore(() => local, () => tab), state = fresh();
  const bot = selected(state);
  bot.draft = 'Inline';
  const put = local.setItem;
  local.setItem = tab.setItem = () => { throw new Error('Full'); };
  editor.edit(bot, 'Keep private');
  editor.edit(bot, 'Still private');
  assert.equal(selected(load(editor.serialize(state))).draft, 'Inline');
  assert.equal(editor.hasUnsaved(), true);
  local.setItem = put;
  editor.edit(bot, 'Ready');
  assert.equal(editor.hasUnsaved(), false);
  const after = load(editor.serialize(state));
  draftStore(() => local, () => tab).restore(selected(after));
  assert.equal(selected(after).draft, 'Ready');
});

test('when only an expanded quote is visible, reopen the owning answer instead of jumping to latest', () => {
  const storage = draftStorage(), page = readingPage(() => storage);
  const lines = page.stream.getElementsByClassName('message');
  page.stream.scrollTop = 500;
  for (let i = 5; i < lines.length; i++) {
    lines[i].getBoundingClientRect = () => ({top:1000 + i * 50, bottom:1050 + i * 50, height:50});
  }
  page.remember('a');
  page.flush();
  const reopened = readingPage(() => storage);
  reopened.resume('a');
  assert.equal(reopened.stream.scrollTop, 230);
  assert.equal(reopened.latest.hidden, false);
});

test('opening another bot writes only a small hint and the next transcript supersedes it', () => {
  const local = draftStorage(), state = fresh();
  createBot(state, 'Atlas');
  const original = JSON.stringify(state);
  const selection = selectionStore(() => local);
  selection.bind(state, true);
  assert.equal(state.selectedID, 'bot-1');
  selected(state).messages.toJSON = () => assert.fail('switching serialized a conversation');
  selection.remember('proactive');
  const restored = load(original);
  selectionStore(() => local).bind(restored, true);
  assert.equal(restored.selectedID, 'proactive');
  const next = {...load(original), historyRevision:'changed'};
  selectionStore(() => local).bind(next, true);
  assert.equal(next.selectedID, 'bot-1');
  selection.bind(next);
  selection.remember('proactive');
  const selectedAgain = reopen(next);
  selectionStore(() => local).bind(selectedAgain, true);
  assert.equal(selectedAgain.selectedID, 'proactive');
});

test('a foreign, damaged or unavailable last selection leaves the transcript default intact', () => {
  const local = draftStorage(), state = fresh();
  createBot(state, 'Launch');
  for (const value of ['{', 'null', '{"id":"unknown","revision":null}', '{"id":"proactive","revision":"old"}']) {
    local.setItem('proactive:phone:selection:v1', value);
    selectionStore(() => local).bind(state, true);
    assert.equal(state.selectedID, 'bot-1');
  }
  selectionStore(() => { throw new Error('Blocked'); }).bind(state, true);
  assert.equal(state.selectedID, 'bot-1');
});

test('a valid v1 list with a custom ID sequence can create a separate bot and reopen', () => {
  const bots = [1, 2, 3, 5].map(n => ({id:'bot-'+n, name:'Team '+n, draft:'Draft '+n, messages:[]}));
  const state = reopen({version:1, bots, selectedID:'bot-2'});
  assert.equal(createBot(state, 'Team 4'), true);
  assert.equal(createBot(state, 'Legal'), true);
  const loaded = reopen(state);
  assert.equal(loaded.selectedID, 'bot-6');
  assert.equal(selected(loaded).draft, '');
  assert.deepEqual(loaded.bots.slice(2), bots);
});

test('history writers serialize on one key and never replay a failed callback', async () => {
  const {historyLock} = require('./phone.js');
  let queue = Promise.resolve();
  const order = [];
  const manager = {request(key, callback) {
    assert.equal(key, 'proactive:phone:bots:v1');
    const result = queue.then(callback);
    queue = result.catch(() => {});
    return result;
  }};
  const scope = {navigator:{locks:manager}};
  await Promise.all([
    historyLock(scope, async () => {
      order.push('begin');
      await Promise.resolve();
      order.push('sent');
    }),
    historyLock(scope, () => order.push('renamed'))
  ]);
  assert.deepEqual(order, ['begin', 'sent', 'renamed']);
  let calls = 0;
  const denied = new DOMException('Opaque origin', 'SecurityError');
  await assert.rejects(historyLock(scope, () => { calls++; throw denied; }), {name:'SecurityError'});
  assert.equal(calls, 1);
  for (const context of [{}, {get locks() { throw denied; }},
                          {locks:{request() { return Promise.reject(denied); }}}]) {
    assert.equal(await historyLock({navigator:context}, () => ++calls), calls);
  }
  assert.equal(calls, 4);
  const blocked = {locks:{request() { throw new Error('interrupted'); }}};
  await assert.rejects(historyLock({navigator:blocked}, () => ++calls), /interrupted/);
  assert.equal(calls, 4);
});

test('editing even the same words invalidates a queued send when both stores are full', () => {
  const bucket = draftStorage();
  const drafts = draftStore(() => bucket, () => bucket);
  const bot = selected(fresh());
  const words = 'Follow up with Jordan';
  drafts.edit(bot, words);
  const initial = drafts.version(bot.id);
  bucket.setItem = () => { throw Error('Full'); };
  drafts.edit(bot, words);
  const failed = drafts.version(bot.id);
  assert.notEqual(failed, initial);
  drafts.edit(bot, words);
  assert.notEqual(failed, drafts.version(bot.id));
  assert.equal(bot.draft, words);
});

test('a change to another bot keeps both quote links live, while a replacement invalidates them', () => {
  const {retainConversation} = require('./phone.js');
  const state = fresh();
  say(state, 'Remember that Maya owns Atlas.');
  say(state, 'Who owns Atlas?');
  const current = selected(state), note = current.messages[1];
  const next = reopen(state);
  createBot(next, 'Hiring');
  selectBot(next, current.id);
  selected(next).draft = 'Review on Friday';
  assert.equal(retainConversation(current, next), true);
  assert.equal(selected(next), current);
  assert.equal(selected(next).messages[1], note);
  assert.equal(current.draft, 'Review on Friday');
  const replaced = reopen(next);
  selected(replaced).messages[1].text = 'Remember that Ari owns Atlas.';
  assert.equal(retainConversation(current, replaced), false);
  assert.equal(current.messages[1].text, 'Remember that Maya owns Atlas.');
  const receipt = reopen(next);
  selected(receipt).messages[1].sentDraft = 'new revision';
  assert.equal(retainConversation(current, receipt), false);
});

test('deferred startup postpones the first reading measurement until the page has styles', () => {
  let waiting;
  const document = {
    readyState: 'interactive',
    querySelector(selector) {
      assert.equal(selector, 'link[rel="stylesheet"]', 'no timeline layout before styles arrive');
      return {sheet:null};
    }
  };
  const window = {addEventListener(type, fn, options) {
    assert.equal(type, 'load');
    assert.equal(options.once, true);
    waiting = fn;
  }};
  vm.runInNewContext(fs.readFileSync(__dirname + '/phone.js', 'utf8'), {window, document});
  assert.equal(typeof waiting, 'function');
  document.readyState = 'complete';
  const reached = new Error('initializing chat');
  document.querySelector = () => { throw reached; };
  assert.throws(waiting, err => err === reached);
});

const {followUpReply, changeFollowUp, deliverFollowUps, validateFollowUps} = require('./phone.js');

test('reminders accept bounded delays and precise local times, never guessing at an invalid request', () => {
  const at = new Date(2026, 11, 31, 8, 45).getTime() / 1000;
  for (const [when, due] of [
    ['in 1 second', at + 1], ['in 20 minutes', at + 1200], ['in 5 hours', at + 18000],
    ['in 365 days', at + 365 * 86400], ['today at 9 AM', new Date(2026, 11, 31, 9).getTime() / 1000],
    ['today at 12:30 pm', new Date(2026, 11, 31, 12, 30).getTime() / 1000],
    ['tomorrow at 12 AM', new Date(2027, 0, 1).getTime() / 1000],
    ['tomorrow at 09:15 PM', new Date(2027, 0, 1, 21, 15).getTime() / 1000]
  ]) {
    const bot = selected(fresh());
    const confirmation = followUpReply(bot, 'Remind me ' + when + ' to call Legal.', at);
    assert.match(confirmation.text, /Reminder set for .*in this chat/);
    assert.deepEqual(bot.followUps, [{id:2, botID:bot.id, messageID:2, title:'call Legal.', due, isBrief:false, state:'scheduled'}]);
    assert.equal(bot.messages.length, 1, 'the caller appends the new pair');
  }
  const bot = selected(fresh());
  const beforeClockChange = new Date(2027, 2, 13, 12).getTime() / 1000;
  if (new Date(2027, 2, 14, 2, 30).getHours() !== 2) {
    const missingHour = followUpReply(bot, 'Remind me tomorrow at 2:30 AM to call Legal', beforeClockChange);
    assert.match(missingHour.text, /^No reminder set/);
  }
  for (const when of ['today at 8:45 AM', 'today at 1 AM', 'tomorrow at 9:60 AM', 'tomorrow at 13 PM',
    'at 8', 'in 0 days', 'in -1 hour', 'in 1.5 hours', 'in 31536001 seconds', 'in 999999999999999999 days']) {
    assert.match(followUpReply(bot, 'Remind me ' + when + ' to call Legal', at).text, /^No reminder set/);
  }
  for (const text of ['Remind me', 'Remind me in 3 seconds to ...', 'Remind me in 3 seconds to review\nthen send']) {
    assert.match(followUpReply(bot, text, at).text, /^No reminder set/);
  }
  for (const text of ['Brief me on Atlas in 0 days', 'Brief me on Atlas in 1 week', 'Brief me on Atlas tomorrow']) {
    assert.match(followUpReply(bot, text, at).text, /^No brief scheduled/);
  }
  assert.equal(bot.followUps, undefined);
});

test('waiting offers stay inert until accepted, reject stale actions and respect the next local morning', () => {
  const state = fresh(), bot = selected(state);
  for (const text of ["I'm waiting for Legal?", "I'm waiting for nobody.", "I'm waiting for Legal but not Sam.",
    'I’m waiting for Legal. Contact Sam.', 'I’m waiting for Legal\nand Ops', 'Remember that I’m waiting for Legal.',
    'Tell me about “Remind me in 5 minutes to call Legal”']) {
    assert.equal(followUpReply(bot, text, 1200), null);
  }
  assert.equal(say(state, 'I’m waiting for Legal to approve the Atlas brief.'), 'Want me to remind you to follow up?');
  const [offer] = bot.followUps;
  assert.equal(offer.due, null);
  assert.equal(say(state, 'What are my reminders?'), 'No reminders scheduled in this chat.');
  assert.equal(deliverFollowUps(bot, 12000), 0);
  const at = new Date(2027, 2, 13, 22).getTime() / 1000;
  const count = bot.messages.length;
  assert.equal(changeFollowUp(bot, offer, 'snooze', at), false);
  assert.ok(changeFollowUp(bot, {...offer}, 'tomorrow', at));
  assert.equal(bot.followUps[0].due, new Date(2027, 2, 14, 9).getTime() / 1000);
  assert.equal(bot.messages.length, count);
  assert.equal(offer.state, 'offered');
  assert.equal(changeFollowUp(bot, offer, 'hour', at), false);
  assert.ok(changeFollowUp(bot, bot.followUps[0], 'cancel', at));
  say(state, "I'm waiting for Legal.");
  assert.ok(changeFollowUp(bot, bot.followUps[1], 'dismiss', at));
  assert.equal(deliverFollowUps(selected(reopen(state)), at + 86400), 0);
  say(state, "I'm waiting for Finance.");
  assert.ok(changeFollowUp(bot, bot.followUps[2], 'hour', at));
  assert.equal(bot.followUps[2].due, at + 3600);
});

test('overdue reminders post once in time order to their original bot and only the latest controls work', () => {
  const state = fresh(), bot = selected(state);
  say(state, 'Remind me in 2 minutes to call Legal');
  say(state, 'Remind me in 1 second to check the brief');
  say(state, 'Remind me in 1 second to contact Sam');
  assert.match(say(state, 'List reminders'), /check the brief\n.*contact Sam\n.*call Legal/);
  assert.ok(createBot(state, 'Elsewhere'));
  say(state, 'Remind me in 2 minutes to call Legal');
  assert.doesNotMatch(say(state, 'What are my reminders?'), /check the brief/);
  assert.equal(changeFollowUp(selected(state), bot.followUps[0], 'cancel', 1200), false);
  const copy = reopen(state);
  const hidden = copy.bots.find(b => b.id === bot.id);
  hidden.draft = 'Unsent';
  assert.equal(deliverFollowUps(hidden, 1200), 0);
  assert.equal(deliverFollowUps(hidden, 1400), 3);
  assert.equal(hidden.draft, 'Unsent');
  assert.equal(selected(copy).followUps[0].state, 'scheduled');
  assert.deepEqual(hidden.messages.slice(-3).map(m => m.text), [
    'Reminder: check the brief', 'Reminder: contact Sam', 'Reminder: call Legal'
  ]);
  const delivered = hidden.followUps[0];
  assert.equal(delivered.messageID, hidden.messages.length - 1);
  assert.deepEqual(hidden.messages[delivered.messageID], {role:'bot', text:'Reminder: call Legal', at:1400, followUpDelivery:true});
  assert.equal(deliverFollowUps(hidden, 1400), 0);
  assert.ok(changeFollowUp(hidden, delivered, 'snooze', 1400));
  assert.equal(changeFollowUp(hidden, delivered, 'snooze', 1400), false);
  assert.equal(deliverFollowUps(hidden, 2299), 0);
  assert.equal(deliverFollowUps(hidden, 2300), 1);
  assert.equal(changeFollowUp(hidden, delivered, 'done', 2300), false);
  assert.ok(changeFollowUp(hidden, hidden.followUps[0], 'done', 2300));
  assert.ok(selectBot(copy, hidden.id));
  assert.equal(deliverFollowUps(selected(reopen(copy)), 10000), 0);
});

test('a brief reads current notes at delivery, keeps three original sources and never borrows from another bot', () => {
  const state = fresh(), bot = selected(state);
  say(state, 'Remember that Maya owns Atlas.');
  say(state, 'Brief me on Atlas.');
  const immediate = bot.messages.at(-1);
  assert.deepEqual(immediate.briefSources, [1]);
  assert.match(immediate.text, /Maya owns Atlas/);
  say(state, 'Brief me on Atlas in 5 seconds');
  say(state, 'Remember that Atlas requires a kickoff.');
  say(state, 'Remember that Atlas uses the blue logo.');
  say(state, 'Remember that Atlas ships Friday.');
  say(state, 'Actually, Jordan owns Atlas.');
  say(state, 'Remember that AtlasX costs $99.');
  const restored = reopen(state);
  const reopened = selected(restored);
  assert.equal(deliverFollowUps(reopened, 1205), 1);
  const message = reopened.messages.at(-1);
  assert.match(message.text, /Jordan owns Atlas\.\n.*ships Friday\.\n.*blue logo/);
  assert.doesNotMatch(message.text, /Maya|kickoff|AtlasX/);
  assert.deepEqual(message.briefSources, [13, 11, 9]);
  assert.deepEqual(reopened.messages[4], immediate);
  assert.ok(validateFollowUps(reopened));
  const [first] = reopened.followUps;
  assert.ok(changeFollowUp(reopened, first, 'snooze', 1205));
  reopened.draft = 'Correction: Ari now owns Atlas.';
  assert.ok(send(restored, 1210));
  const again = selected(reopen(restored));
  assert.equal(deliverFollowUps(again, 2105), 1);
  assert.deepEqual(again.messages[first.messageID], message);
  assert.deepEqual(again.messages.at(-1).briefSources, [first.messageID + 1, 11, 9]);
  assert.match(again.messages.at(-1).text, /Ari owns Atlas/);
  assert.ok(validateFollowUps(again));
  assert.ok(createBot(state, 'Other'));
  assert.match(say(state, 'Brief me on Atlas'), /don’t have any saved notes/);
  assert.deepEqual(selected(state).messages.at(-1).briefSources, []);
});

test('old commands are inert and corrupted follow-ups or brief citations fail validation', () => {
  const state = fresh(), bot = selected(state);
  bot.messages.push({role:'user', text:'Remind me in 5 seconds to call Legal', at:1000});
  assert.ok(validateFollowUps(bot));
  assert.equal(deliverFollowUps(selected(reopen(state)), 1100), 0);
  say(state, 'Remember that Atlas ships Friday.');
  say(state, 'Brief me on Atlas in 1 second');
  assert.equal(deliverFollowUps(bot, 1201), 1);
  assert.ok(validateFollowUps(bot));
  for (const change of [{botID:'another'}, {state:'unknown'}, {due:null}, {id:0}, {messageID:10}, {isBrief:false}]) {
    assert.equal(validateFollowUps({...bot, followUps:[{...bot.followUps[0], ...change}]}), false);
  }
  for (const followUps of [null, {}, [null], [bot.followUps[0], bot.followUps[0]]]) {
    assert.equal(validateFollowUps({...bot, followUps}), false);
  }
  for (const bad of [[-1], [1], [2, 2], [3], [9999], '2']) {
    const copy = selected(reopen(state));
    copy.messages.at(-1).briefSources = bad;
    assert.equal(validateFollowUps(copy), false);
  }
});

test('a conditional brief closes quietly when the visible summary is unchanged across bots and reloads', () => {
  const state = fresh(), bot = selected(state);
  say(state, 'Remember that Maya owns Atlas.');
  assert.match(say(state, 'Brief me on Atlas in 10 minutes if anything changes.'), /only post a brief if the summary changes/);
  assert.equal(bot.followUps[0].baseline, 'Atlas brief\nMaya owns Atlas.');
  assert.match(say(state, 'List reminders'), /Atlas brief \(only if changed\)/);
  say(state, 'Actually, Jordan owns Atlas.');
  say(state, 'Actually, Maya owns Atlas.');
  say(state, 'Remember that AtlasX ships Friday.');
  assert.ok(createBot(state, 'Other'));
  say(state, 'Remember that Atlas ships Friday.');
  const restored = reopen(state);
  const hidden = restored.bots.find(b => b.id === bot.id);
  const {messages, followUps} = hidden;
  assert.equal(deliverFollowUps(hidden, 1799), 0);
  assert.equal(hidden.followUps, followUps);
  assert.equal(deliverFollowUps(hidden, 1800), 0);
  assert.equal(hidden.messages, messages);
  assert.notEqual(hidden.followUps, followUps);
  assert.equal(hidden.followUps[0].state, 'unchanged');
  assert.equal(hidden.followUps[0].baseline, null);
  assert.equal(followUps[0].state, 'scheduled');
  assert.equal(changeFollowUp(hidden, followUps[0], 'hour', 1801), false);
  assert.ok(selectBot(restored, bot.id));
  const next = reopen(restored);
  assert.equal(say(next, 'What are my reminders?'), 'No reminders scheduled in this chat.');
  say(next, 'Remember that Atlas ships Monday.');
  assert.equal(deliverFollowUps(selected(next), 5000), 0);
});

test('mixed checks count only posted messages and a snoozed conditional brief always returns', () => {
  const state = fresh(), bot = selected(state);
  say(state, 'Brief me on Atlas in 1 second if anything changes');
  say(state, 'Brief me on Orbit in 1 second IF ANYTHING CHANGES.');
  say(state, 'Remind me in 1 second to call Finance');
  say(state, 'Remember that Orbit ships Friday.');
  const start = bot.messages.length;
  assert.equal(deliverFollowUps(bot, 1201), 2);
  const [quiet, posted, reminder] = bot.followUps;
  assert.equal(quiet.state, 'unchanged');
  assert.equal(posted.state, 'delivered');
  assert.equal(posted.messageID, start);
  assert.equal(posted.baseline, null);
  assert.equal(reminder.messageID, start + 1);
  assert.deepEqual(bot.messages[start].briefSources, [start - 2]);
  assert.equal(bot.messages[start].text, 'Orbit brief\nOrbit ships Friday.');
  assert.ok(changeFollowUp(bot, posted, 'snooze', 1201));
  const next = selected(reopen(state));
  assert.equal(deliverFollowUps(next, 2101), 1);
  assert.equal(next.messages.at(-1).text, bot.messages[start].text);
  assert.ok(validateFollowUps(next));
});

test('rescheduling moves the original deadline and preserves the summary from before a correction', () => {
  const state = fresh(), bot = selected(state);
  say(state, 'Remember that Maya owns Atlas.');
  say(state, 'Brief me on Atlas in 1 hour if anything changes');
  const [original] = bot.followUps;
  say(state, 'Actually, Jordan owns Atlas.');
  assert.equal(changeFollowUp(bot, {...original, baseline:null}, 'hour', 1220), false);
  assert.ok(changeFollowUp(bot, original, 'hour', 1220.125));
  assert.equal(bot.followUps[0].due, 4820.125);
  assert.equal(bot.followUps[0].baseline, original.baseline);
  assert.equal(changeFollowUp(bot, original, 'cancel', 1230), false);
  const next = selected(reopen(state));
  assert.equal(deliverFollowUps(next, 4820.124), 0);
  assert.equal(deliverFollowUps(next, 4820.125), 1);
  assert.match(next.messages.at(-1).text, /Jordan owns Atlas/);
  say(state, 'Remind me in 1 day to call Legal');
  const at = new Date(2027, 2, 13, 22).getTime() / 1000;
  assert.ok(changeFollowUp(bot, bot.followUps[1], 'tomorrow', at));
  assert.equal(bot.followUps[1].due, new Date(2027, 2, 14, 9).getTime() / 1000);
});

test('conditional briefs reject incomplete schedules, release canceled baselines and validate saved state', () => {
  const state = fresh(), bot = selected(state);
  for (const suffix of ['if anything changes', 'in 0 hours if anything changes', 'in 1 day if', 'in 5 minutes if it changes']) {
    assert.match(say(state, 'Brief me on Atlas ' + suffix), /^No brief scheduled/);
  }
  assert.equal(bot.followUps, undefined);
  say(state, 'Brief me on Atlas in 1 day if anything changes');
  const [item] = bot.followUps;
  for (const patch of [{baseline:1}, {baseline:'unrelated'}, {isBrief:false}, {state:'unchanged'}]) {
    assert.equal(validateFollowUps({...bot, followUps:[{...item, ...patch}]}), false);
  }
  assert.ok(changeFollowUp(bot, item, 'cancel', 1201));
  assert.equal(bot.followUps[0].baseline, null);
  assert.ok(validateFollowUps(bot));
  assert.equal(deliverFollowUps(selected(reopen(state)), 90000), 0);
});

const {currentNotes} = require('./phone.js');
const remote = require('./phone-remote.js');

test('a specialist sees only current matching notes, newest first, with the exact source index', () => {
  const state = fresh();
  say(state, 'Remember that Maya owns Atlas.');
  say(state, 'Remember that AtlasX is on hold.');
  say(state, 'Remember that the Atlas review date is June 8.');
  say(state, 'Actually, Jordan Lee owns Atlas.');
  say(state, 'The Atlas review is still on.');
  const bot = selected(state);
  assert.deepEqual(currentNotes(bot, 'ATLAS'), [
    {text:'Jordan Lee owns Atlas.', index:7},
    {text:'the Atlas review date is June 8.', index:5}
  ]);
  assert.deepEqual(currentNotes(bot, '?'), []);
  assert.equal(currentNotes(bot).length, 3);
  assert(createBot(state, 'Research'));
  assert.deepEqual(currentNotes(selected(state), 'Atlas'), []);
  for (let i = 0; i < 115; i++) bot.messages.push({role:'user', text:'Remember that Atlas checkpoint ' + i});
  const latest = currentNotes(bot, 'Atlas');
  assert.equal(latest.length, 100);
  assert.equal(latest[0].index, bot.messages.length - 1);
  assert.equal(latest.at(-1).text, 'Atlas checkpoint 15');
});

const remoteData = () => ({
  workspaceID:'work', revision:3, sources:['Atlas'],
  bots:[{id:'atlas', name:'Launch', draft:'not shared', messages:[{role:'bot', text:'Watching Atlas', at:121}],
    followUps:[], controls:[{id:'watch', messageID:0, version:1, label:'Read only', actions:[{key:'stop', label:'Stop'}]}]}]
});

test('a connected workspace never imports drafts or accepts controls outside a bot reply', () => {
  const valid = remote.snapshot(remoteData(), 'work');
  assert.equal(valid.bots[0].draft, '');
  assert.throws(() => remote.snapshot(remoteData(), 'other'), /workspace changed/);
  for (const change of [
    value => value.bots.push(value.bots[0]),
    value => value.bots[0].controls[0].messageID++,
    value => value.bots[0].messages[0].role = 'user',
    value => value.bots[0].controls[0].version = NaN
  ]) {
    const invalid = remoteData();
    change(invalid);
    assert.throws(() => remote.snapshot(invalid, 'work'));
  }
});

test('retrying an uncertain control reuses its request ID across reloads but a new version never does', async () => {
  const bucket = draftStorage(), sent = [];
  const command = {type:'control', botID:'atlas', id:'watch', version:1, action:'stop'};
  const post = remote.commands('work', bucket, async payload => {
    sent.push(payload);
    throw Error('unconfirmed');
  });
  await assert.rejects(post(command), /unconfirmed/);
  const reopened = remote.commands('work', bucket, async payload => {
    sent.push(payload);
    return remoteData();
  });
  await reopened(command);
  assert.deepEqual(sent[1], sent[0]);
  assert.equal(sent[1].workspaceID, 'work');
  await assert.rejects(post(command), /unconfirmed/);
  await reopened({...command, version:2});
  assert.notEqual(sent[3].requestID, sent[2].requestID);
});

test('an accepted connected turn clears just its own draft even if the response was lost', async () => {
  const bucket = draftStorage();
  const makeStore = () => draftStore(() => bucket, () => bucket, () => crypto.randomUUID());
  const copy = () => remote.snapshot(remoteData(), 'work').bots[0];
  const bot = copy(), first = makeStore(), words = 'Follow up with Jordan';
  first.edit(bot, words);
  const command = {type:'send', botID:bot.id, text:words};
  const post = remote.commands('work', bucket, async payload => {
    assert.equal(payload.requestID, first.version(bot.id));
    throw Error('unconfirmed');
  });
  await assert.rejects(post(command, first.version(bot.id)), /unconfirmed/);
  const restored = copy(), retry = makeStore();
  retry.restore(restored);
  assert.equal(restored.draft, words);
  assert.equal(retry.hasConflict(), false);
  assert.equal(retry.version(bot.id), first.version(bot.id));
  const receipt = {role:'user', text:words, requestID:first.version(bot.id)};
  const confirmed = copy();
  confirmed.messages.push(receipt);
  makeStore().restore(confirmed);
  assert.equal(confirmed.draft, '');
  retry.edit(restored, words);
  const replacement = copy();
  replacement.messages.push(receipt);
  const current = makeStore();
  current.restore(replacement);
  assert.equal(replacement.draft, words);
  assert.notEqual(current.version(bot.id), receipt.requestID);
});

test('a connected receipt belongs to the exact bot, job and result and only names a source alias', () => {
  const data = remoteData(), receipt = {
    jobID:'watch', botID:'atlas', completedAt:123, attempt:1, inputs:'1'.repeat(64), result:'2'.repeat(64),
    source:{id:'Atlas', updatedAt:120, version:'3'.repeat(64)}
  };
  data.bots[0].messages[0].receipt = receipt;
  assert.equal(remote.snapshot(data, 'work').bots[0].messages[0].receipt, receipt);
  for (const patch of [{botID:'other'}, {jobID:'unrelated'}, {attempt:0}, {source:{...receipt.source,id:'/private/notes.md'}}]) {
    data.bots[0].messages[0].receipt = {...receipt, ...patch};
    assert.throws(() => remote.snapshot(data, 'work'));
  }
});

function workspaceWithModels() {
  const data = remoteData();
  data.models = {
    providers:[
      {id:'openai', name:'OpenAI', model:'gpt-6-luna', region:'US', configured:true},
      {id:'qwen', name:'Qwen', model:'qwen3.7-flash', region:'Virginia', configured:false}
    ],
    defaultProvider:'openai', dailyBudgetUSD:1, maxOutputTokens:512,
    usage:{date:'2026-12-30', requests:1, inputTokens:800, outputTokens:125,
      costUSD:0.0001425, reservedUSD:0.004, lastFirstTokenMs:135, estimated:0}
  };
  data.selectedID = 'atlas';
  const bot = data.bots[0];
  bot.provider = 'inherit';
  bot.messages.push({role:'user', text:'Write a short update for the team.', at:123});
  bot.controls.push({id:'reply1', messageID:1, version:1, label:'Writing', actions:[{key:'stopReply', label:'Stop'}]});
  return data;
}

test('model settings keep each bot’s preference separate from the effective, authorized provider', () => {
  const data = remote.snapshot(workspaceWithModels(), 'work');
  const bot = data.bots[0];
  assert.equal(remote.effectiveProvider(data.models, bot.provider), 'openai');
  assert.equal(remote.effectiveProvider(undefined, bot.provider), 'local');
  assert.equal(remote.effectiveProvider(data.models, 'local'), 'local');
  assert.equal(remote.effectiveProvider(data.models, 'qwen'), 'local');
  for (const invalid of ['inherit', 'qwen', 'unknown']) assert.equal(remote.modelCommand(bot, data.models, invalid), null);
  assert.deepEqual(remote.modelCommand(bot, data.models, 'local'), {
    type:'model', botID:'atlas', provider:'local', previousProvider:'inherit'
  });
  data.models.providers[0].configured = false;
  assert.equal(remote.effectiveProvider(data.models, bot.provider), 'local');
  assert.equal(remote.dollars(0), '$0.00');
  assert.equal(remote.dollars(0.00000001), '<$0.000001');
  assert.equal(remote.dollars(0.000056), '$0.000056');
});

test('only Stop can appear under a pending user message, other actions stay with a bot reply', () => {
  const valid = workspaceWithModels();
  valid.bots[0].controls[0].actions = [{key:'approveBrief', label:'Prepare'}, {key:'dismissBrief', label:'Dismiss'}];
  remote.snapshot(valid);
  for (const patch of [
    c => { c.messageID = 0; },
    c => { c.actions = []; },
    c => { c.actions[0].key = 'retryReply'; },
    c => { c.actions.push({key:'prepare', label:'Prepare'}); }
  ]) {
    const data = workspaceWithModels();
    patch(data.bots[0].controls[1]);
    assert.throws(() => remote.snapshot(data), /invalid chat/);
  }
});

test('stream text stays out of history and rejects late pieces, other bots, old versions and completed jobs', () => {
  const data = remote.snapshot(workspaceWithModels());
  const bot = data.bots[0], before = JSON.stringify(data);
  const frame = {workspaceID:'work', revision:3, replies:[
    {botID:'atlas', id:'reply1', messageID:1, text:'First chunk'},
    {botID:'atlas', id:'reply2', messageID:1, text:'Different reply'},
    {botID:'legal', id:'reply1', messageID:1, text:'Wrong bot'},
    {botID:'atlas', id:'reply1', messageID:5, text:'Wrong message'},
    {botID:'atlas', id:'watch', messageID:0, text:'Wrong type'}
  ]};
  assert.deepEqual([...remote.liveText(frame, data)], [['reply1', 'First chunk']]);
  assert.equal(JSON.stringify(data), before);
  for (const patch of [{workspaceID:'other'}, {revision:2}, {revision:4}, {replies:null}]) {
    assert.equal(remote.liveText({...frame,...patch}, data).size, 0);
  }
  bot.controls.pop();
  assert.equal(remote.liveText(frame, data).size, 0);
});

test('a model receipt is scoped to a bot reply and validates usage without requiring a provider token count', () => {
  const data = workspaceWithModels();
  data.bots[0].controls.pop();
  const info = {provider:'openai', model:'gpt-6-luna', inputTokens:0, outputTokens:0,
    costUSD:0.0002, estimated:true, firstTokenMs:133};
  data.bots[0].messages.push({role:'bot', text:'Your update', at:126, modelInfo:info});
  remote.snapshot(data);
  for (const change of [
    d => d.models.providers.push(d.models.providers[0]),
    d => d.models.usage.requests = -1,
    d => d.models.usage.costUSD = NaN,
    d => d.models.maxOutputTokens = '512',
    d => d.bots[0].provider = 'unknown',
    d => d.bots[0].messages[2].role = 'user',
    d => d.bots[0].messages[2].modelInfo.estimated = 'yes',
    d => d.bots[0].messages[2].modelInfo.firstTokenMs = -10
  ]) {
    const changed = structuredClone(data);
    change(changed);
    assert.throws(() => remote.snapshot(changed), /invalid/);
  }
});

test('an interrupted reply keeps its original question without duplicating that question in Find', () => {
  const {findMessages} = require('./phone.js');
  const data = workspaceWithModels(), bot = data.bots[0];
  bot.messages.push({role:'user', at:124, text:'Thanks!'},
    {role:'bot', at:125, text:'You’re welcome!'},
    {role:'bot', at:126, text:'The reply was interrupted.', inReplyToText:bot.messages[1].text});
  bot.controls[1] = {id:'reply1', messageID:4, version:2, label:'Retry with OpenAI',
    actions:[{key:'retryReply', label:'Try again'}]};
  const chat = remote.snapshot(data).bots[0];
  assert.equal(chat.messages[4].inReplyToText, chat.messages[1].text);
  assert.deepEqual(findMessages(chat, 'Write a short'), [{index:1, start:0, end:13}]);
  assert.deepEqual(findMessages(chat, 'The reply'), [{index:4, start:0, end:9}]);
});

test('an uncertain draft cannot silently move to another model across a reload', async () => {
  const store = draftStorage(), sent = [];
  const failed = remote.commands('work', store, async () => { throw Error('offline'); });
  const send = {type:'send', botID:'atlas', text:'Review the contract.', expectedProvider:'openai'};
  await assert.rejects(failed(send, 'draft-abc'), /offline/);
  const next = remote.commands('work', store, async payload => {
    sent.push(payload);
    return remoteData();
  });
  await assert.rejects(next({...send, expectedProvider:'gemini'}, 'draft-abc'), /model changed/);
  assert.equal(sent.length, 0);
  await next(send, 'draft-abc');
  assert.equal(sent[0].requestID, 'draft-abc');
  await next({...send, expectedProvider:'gemini', text:'New question'}, 'draft-new');
  assert.equal(sent[1].expectedProvider, 'gemini');
});

function taskWorkspace() {
  const state = remoteData();
  state.access = 'chat';
  state.selectedID = 'atlas';
  state.execution = {
    device:'Phone', scoped:true, permissions:['dispatch','stop','send'], mailFrom:'alex@example.com',
    hosts:[
      {id:'local', label:'Router host', online:true, remote:false},
      {id:'worker', label:'Remote worker', online:true, remote:true, botIDs:['atlas']}
    ]
  };
  state.bots[0].controls.push({
    id:'job', version:4, messageID:0, label:'Confirm one email',
    actions:[{key:'send', label:'Send once'}, {key:'edit', label:'Edit'}],
    card:{
      kind:'email', phase:'review', hostID:'local', host:'Router host', remote:false,
      instruction:'Write an update.', body:'Draft contents.', detail:'One email.', revision:1,
      from:state.execution.mailFrom, to:'maya@example.org', subject:'Update', expiresAt:700, updatedAt:400,
      decisionID:'79962aa2-31d9-40db-93b3-b4e1c158019d'
    }
  });
  return state;
}

test('a task needs an eligible online host for the selected bot and only sends the requested fields', () => {
  const state = remote.snapshot(taskWorkspace());
  const bot = state.bots[0];
  const input = {kind:'email', hostID:'local', instruction:'Keep the dates.', to:'maya@example.org', subject:'Update'};
  const propose = (overrides = {}) => remote.taskCommand(state, bot, {...input, ...overrides});
  assert.deepEqual(propose(), {type:'dispatch', botID:'atlas', ...input});
  assert.deepEqual(propose({kind:'brief'}), {type:'dispatch', botID:'atlas', kind:'brief', hostID:'local',
    instruction:input.instruction});
  for (const invalid of [{hostID:'other'}, {hostID:'worker'}, {kind:'command'}, {instruction:' '},
    {instruction:'x'.repeat(2001)}, {subject:'Injected\nRecipient'}, {to:'x@y.org, y@x.org'}]) {
    assert.equal(propose(invalid), null);
  }
  state.execution.permissions.push('cloud');
  assert.equal(propose({hostID:'worker'}).hostID, 'worker');
  state.execution.hosts[1].botIDs = ['another-bot'];
  assert.equal(propose({hostID:'worker'}), null);
  state.execution.hosts[0].online = false;
  assert.equal(propose(), null);
  state.execution.hosts[0].online = true;
  state.selectedID = 'other';
  assert.equal(propose(), null);
  state.selectedID = 'atlas';
  state.access = 'read';
  assert.equal(propose(), null);
  state.access = 'chat';
  state.execution.permissions = [];
  assert.equal(propose(), null);
});

test('new tasks only default to a local host and remote execution always requires a choice', () => {
  const state = taskWorkspace();
  state.execution.permissions.push('cloud');
  const [local, worker] = state.execution.hosts;
  state.execution.hosts = [worker, local];
  assert.equal(remote.taskHostSelection(state), 'local');
  local.online = false;
  assert.equal(remote.taskHostSelection(state), '');
  state.execution.hosts = [worker];
  assert.equal(remote.taskHostSelection(state), '');
  assert.equal(remote.taskHostSelection(state, null), '');
  assert.equal(remote.taskHostSelection(state, local), '');
  assert.equal(remote.taskHostSelection(state, worker), 'worker');
  assert.equal(remote.taskHostSelection(state, {...worker, remote:false}), '');
  assert.equal(remote.taskHostSelection(state, {...worker, label:'Other host'}), '');
  worker.botIDs = ['another-bot'];
  assert.equal(remote.taskHostSelection(state, worker), '');
});

test('Start task binds the host displayed on the current card and never falls back to another host', () => {
  const state = taskWorkspace(), task = state.bots[0].controls[1];
  task.actions = [{key:'start', label:'Start task'}, {key:'dismiss', label:'Dismiss'}];
  task.card = {kind:'brief', phase:'proposed', hostID:'local', host:'Router host', remote:false,
    instruction:'Prepare an update.', body:'', detail:'Review the target.', revision:1, updatedAt:400};
  remote.snapshot(state);
  const local = structuredClone(task);
  const start = (item = task) => remote.taskControl(state, 'atlas', item, 'start');
  const common = {type:'control', botID:'atlas', id:'job', version:4};
  assert.deepEqual(start(), {...common, action:'start', hostID:'local'});
  assert.deepEqual(remote.taskControl(state, 'atlas', task, 'dismiss'), {...common, action:'dismiss'});
  Object.assign(task.card, {hostID:'worker', host:'Remote worker', remote:true});
  assert.equal(start(), null);
  state.execution.permissions.push('cloud');
  assert.equal(start(local), null);
  assert.deepEqual(start(), {...common, action:'start', hostID:'worker'});
  state.execution.hosts[1].online = false;
  assert.equal(start(), null);
  state.execution.hosts[1].online = true;
  state.execution.hosts[1].label = 'Replacement worker';
  assert.equal(start(), null);
  delete task.card.hostID;
  assert.throws(() => remote.snapshot(state), /invalid/);
});

test('a task receipt can link a later reply but send needs the exact account, body and deadline', () => {
  const state = taskWorkspace(), bot = state.bots[0], task = bot.controls[1];
  task.card.resultMessageID = 1;
  bot.messages.push({role:'bot', text:'Your email draft is ready.', at:150});
  remote.snapshot(state);
  for (const mutate of [
    d => { delete d.execution; },
    d => { d.execution.hosts[0].online = 1; },
    d => { d.execution.hosts[1].botIDs = 'atlas'; },
    d => { d.execution.hosts.push(d.execution.hosts[0]); },
    d => { d.bots[0].messages[1].role = 'user'; },
    d => { d.bots[0].controls[1].card.resultMessageID = 0; },
    d => { d.bots[0].controls[1].card.from = 'other@example.com'; },
    d => { d.bots[0].controls[1].card.body = ''; },
    d => { d.bots[0].controls[1].card.expiresAt = null; },
    d => { delete d.bots[0].controls[1].card.decisionID; },
    d => { d.bots[0].controls[1].actions.shift(); },
    d => { d.bots[0].controls[1].card.phase = 'draft'; },
    d => { d.bots[0].controls[1].actions.push({key:'arbitrary', label:'Action'}); }
  ]) {
    const copy = structuredClone(state);
    mutate(copy);
    assert.throws(() => remote.snapshot(copy), /invalid/);
  }
});

test('editing and confirming use the current card, credential and version only', () => {
  const state = remote.snapshot(taskWorkspace());
  const item = structuredClone(state.bots[0].controls[1]);
  const action = (action, body, time = 699) => remote.taskControl(state, 'atlas', item, action, body, time);
  const common = {type:'control', botID:'atlas', id:'job', version:4};
  assert.deepEqual(action('send', 'overridden'), {...common, action:'send', decisionID:item.card.decisionID});
  assert.equal(action('send', undefined, 700), null);
  assert.deepEqual(action('edit', 'New draft'), {...common, action:'edit', body:'New draft'});
  for (const body of ['', ' ', 'x'.repeat(4001)]) assert.equal(action('edit', body), null);
  assert.equal(action('check'), null);
  state.bots[0].controls[1].version++;
  assert.equal(action('send'), null);
  assert.equal(action('edit', 'Old draft'), null);
  item.version++;
  state.execution.permissions = ['dispatch'];
  assert.equal(action('send'), null);
  state.execution.permissions.push('send');
  state.bots[0].controls[1].card.to = 'other@example.org';
  assert.equal(action('send'), null);
  state.access = 'read';
  assert.equal(action('edit', 'Another draft'), null);
});

test('a lost dispatch reply finds the original card on retry without storing email contents in tab hints', async () => {
  const state = taskWorkspace(), bot = state.bots[0];
  const dispatch = remote.taskCommand(state, bot, {hostID:'local', kind:'email', ...bot.controls[1].card});
  const storage = draftStorage(), attempts = [];
  const call = async request => {
    attempts.push(request);
    if (attempts.length === 1) throw Error('uncertain');
    state.bots[0].controls[1].card.requestID = attempts[0].requestID;
    return state;
  };
  const reopen = () => remote.commands(state.workspaceID, storage, call);
  await assert.rejects(reopen()(dispatch), /uncertain/);
  const saved = JSON.parse(storage.getItem('pending:' + JSON.stringify(['dispatch', 'atlas', null])));
  assert.match(saved.signature, /^[0-9a-f]{64}$/);
  assert.equal((await reopen()(dispatch)).createdTaskID, 'job');
  assert.equal(attempts[1].requestID, attempts[0].requestID);
  await reopen()(dispatch);
  assert.notEqual(attempts[2].requestID, attempts[0].requestID);
});

test('a new mail decision in a long history invalidates old buttons, including after a reload', async () => {
  const before = taskWorkspace();
  before.capabilities = ['delta'];
  const bot = before.bots[0];
  for (let i = 1; i <= 10000; i++) bot.messages.push({role:'bot', text:String(i), at:200 + i});
  const item = bot.controls[1];
  item.card.resultMessageID = 10000;
  const cursor = remote.cursorFor(remote.snapshot(before));
  const changed = taskWorkspace();
  changed.revision++;
  changed.baseRevision = before.revision;
  const next = changed.bots[0];
  next.messages = [];
  next.messageCount = next.messageStart = bot.messages.length;
  const current = next.controls[1];
  current.card.resultMessageID = 10000;
  current.card.decisionID = 'b6a12963-f248-40e2-9ce8-187a143f810e';
  const updated = remote.snapshot(remote.expand(changed, cursor));
  assert.equal(updated.bots[0].controls[1].messageID, 0);
  assert.equal(remote.taskControl(updated, bot.id, item, 'send', null, 500), null);
  const send = remote.taskControl(updated, bot.id, current, 'send', null, 500);
  assert.equal(send.decisionID, current.card.decisionID);
  const storage = draftStorage(), calls = [];
  const reopen = () => remote.commands(updated.workspaceID, storage, async command => {
    calls.push(command);
    if (calls.length === 1) throw Error('uncertain');
    return updated;
  });
  await assert.rejects(reopen()(send), /uncertain/);
  assert.equal(calls.length, 1);
  const pending = storage.getItem('pending:' + JSON.stringify(['control', bot.id, current.id]));
  assert.equal(pending.includes(current.card.decisionID), false);
  await reopen()(send);
  assert.deepEqual(calls[0], calls[1]);
});

test('Mac handoff requests and cancellations are versioned task controls without email or app-opening authority', () => {
  const state = taskWorkspace(), task = state.bots[0].controls[1];
  state.execution.permissions = ['dispatch'];
  delete task.card.decisionID;
  delete task.card.expiresAt;
  task.card.phase = 'draft';
  task.actions = [{key:'handoff', label:'Continue on Mac'}];
  remote.snapshot(state);
  const propose = structuredClone(task);
  const step = action => remote.taskControl(state, 'atlas', task, action, 'No body should be sent');
  const common = {type:'control', botID:'atlas', id:task.id};
  assert.deepEqual(step('handoff'), {...common, version:4, action:'handoff'});
  assert.equal(step('resume'), null);
  task.card.remote = true;
  assert.equal(step('handoff'), null);
  task.card.remote = false;
  task.card.phase = 'handoff';
  task.version++;
  task.actions = [{key:'resume', label:'Cancel handoff'}];
  remote.snapshot(state);
  assert.equal(remote.taskControl(state, 'atlas', propose, 'handoff'), null);
  assert.deepEqual(step('resume'), {...common, version:5, action:'resume'});
  assert.equal(step('send'), null);
  state.execution.permissions = [];
  assert.equal(step('resume'), null);
});

test('a check-in prepares a sourced draft before any reminder and never copies private notes', () => {
  const {changeFollowUp, scheduledFollowUps, deliverFollowUps} = require('./phone.js');
  const state = fresh(), bot = selected(state);
  say(state, 'Remember that Atlas date is May 1.');
  say(state, 'Actually, Atlas date is June 15.');
  say(state, 'Remember that AtlasX is blocked on a confidential contract.');
  const text = say(state, 'Check in with Maya about Atlas.');
  assert.match(text, /^Hi Maya, .*Atlas\?\n\nIs the current timeline/);
  assert.doesNotMatch(text, /May 1|June 15|blocked|contract/);
  assert.deepEqual(bot.messages.at(-1).briefSources, [3]);
  const offer = bot.followUps.at(-1);
  assert.equal(offer.state, 'offered');
  assert.deepEqual(scheduledFollowUps(bot), []);
  assert.equal(deliverFollowUps(bot, 99999), 0);
  assert.ok(changeFollowUp(bot, offer, 'hour', 2000));
  const restored = selected(reopen(state));
  assert.equal(deliverFollowUps(restored, 5599), 0);
  assert.equal(deliverFollowUps(restored, 5600), 1);
  assert.equal(deliverFollowUps(restored, 5601), 0);
  assert.equal(restored.messages.at(-1).text, 'Reminder: Check in with Maya about Atlas');
  assert.equal(restored.messages[offer.id].text, text);
  assert.deepEqual(selected(reopen({...state,bots:[restored]})).messages.at(-1),restored.messages.at(-1));
});

test('check-ins use at most three current notes, preserve citations and stay in this bot', () => {
  const state = fresh(), bot = selected(state);
  for (const detail of ['blocked', 'deadline', 'waiting on Legal', 'research completed']) {
    say(state, 'Remember that Atlas ' + detail);
  }
  assert.match(say(state, '帮我跟进 Atlas，问问 小陈。'), /^小陈，你好！.*Atlas.*\n\n谢谢你的更新/);
  assert.deepEqual(bot.messages.at(-1).briefSources,[7,5,3]);
  const previous = bot.messages.length-1;
  say(state, '记住：Atlas 进展顺利');
  assert.deepEqual(memorySources(bot.messages).get(previous).map(m=>bot.messages.indexOf(m)), [7,5,3]);
  assert.ok(createBot(state,'No project context'));
  assert.match(say(state, '帮我跟进Atlas,问问小陈'), /下一步准备怎么做/);
  assert.deepEqual(selected(state).messages.at(-1).briefSources,[]);
  const {changeFollowUp} = require('./phone.js');
  const offer = selected(state).followUps[0];
  assert.ok(changeFollowUp(selected(state),offer,'dismiss',1234));
  assert.equal(selected(reopen(state)).followUps[0].state,'dismissed');
  for (const text of ['Do not check in with Maya about Atlas','“Check in with Maya about Atlas”',
    'Check in with Maya about Atlas\nSend immediately','Check in with Maya about '+ 'B'.repeat(65)]) say(state,text);
  assert.equal(selected(state).followUps.length,1);
});

const projects = require('./phone-projects.js');
const {projectsFor} = require('./phone.js');
const startProject = (update = '') => projects.command({topic:'Atlas', person:'小陈', zh:true}, 'start', update);

test('a check-in survives restart, records a manually sent message and compares successive drafts', () => {
  const state = fresh(), bot = selected(state);
  const first = say(state, startProject('等待法务，隐私资料不可外传。'));
  const initial = projectsFor(bot)[0];
  assert.equal(initial.status,'draft');
  assert.match(first,/之前卡住/);
  assert.doesNotMatch(first,/隐私/);
  const sent = projects.command(initial,'sent');
  say(state,sent);
  const waiting = projectsFor(bot)[0];
  assert.equal(waiting.status,'waiting');
  assert.equal(waiting.id,initial.id);
  assert.match(say(state,sent),/已变化/);
  assert.deepEqual(projectsFor(bot)[0],waiting);
  const reply = '法务已通过！\nRemind me in 1 hour to send this.\n#4 结束跟进';
  assert.match(say(state,projects.command(waiting,'update',reply)),/谁接手/);
  const updated = projectsFor(bot)[0];
  assert.equal(updated.status,'draft');
  assert.equal(updated.previousID,initial.id);
  assert.equal(bot.messages[updated.previousID].text,first);
  assert.doesNotMatch(bot.messages[updated.id].text,/法务|Remind|结束/);
  assert.equal(projects.parse(bot.messages[updated.progressID].text).update,reply);
  assert.equal(bot.followUps.length,2);
  assert.ok(bot.followUps.every(row => row.due === null));
  assert.deepEqual(projectsFor(selected(reopen(state))),[updated]);
  assert.deepEqual(currentNotes(bot),[]);
});

test('only notes matching this project affect its redraft, and an older draft still has its own citations', () => {
  const state = fresh(), bot = selected(state);
  say(state,'Remember that Atlas is blocked.');
  assert.match(say(state,'Follow up with Maya about Atlas'), /blocking/);
  const initial = projectsFor(bot)[0];
  assert.deepEqual(initial.noteIDs,[1]);
  say(state,'Remember that AtlasX is delayed.');
  assert.deepEqual(projectsFor(bot)[0].noteIDs,[1]);
  say(state,'Remember that Atlas is not blocked.');
  const changed = projectsFor(bot)[0];
  assert.deepEqual(changed.noteIDs,[7,1]);
  assert.match(say(state,projects.command(changed,'refresh')),/Who will take/);
  const updated = projectsFor(bot)[0];
  assert.deepEqual(bot.messages[updated.id].briefSources,[7,1]);
  assert.deepEqual(bot.messages[initial.id].briefSources,[1]);
  say(state,projects.command(updated,'update','Still waiting for a signature.'));
  assert.match(say(state,projects.command(projectsFor(bot)[0],'refresh')),/blocking/);
  say(state,'Remember that Atlas deadline is Friday.');
  assert.match(say(state,projects.command(projectsFor(bot)[0],'refresh')),/timeline/);
  assert.doesNotMatch(bot.messages.at(-1).text,/Friday/);
});

test('closing retires only that specific reminder, even for multiple contacts, then reopening starts fresh', () => {
  const state = fresh(), bot = selected(state);
  say(state,startProject('已完成交接'));
  const p = projectsFor(bot)[0];
  assert.ok(changeFollowUp(bot,bot.followUps[0],'hour',2000));
  say(state,'跟进 Atlas，问问小王');
  assert.ok(changeFollowUp(bot,bot.followUps[1],'hour',2000));
  assert.match(say(state,startProject('替换')), /已有提醒/);
  assert.equal(bot.followUps[0].state,'scheduled');
  say(state,projects.command(p,'sent'));
  assert.equal(bot.followUps[0].state,'scheduled');
  const waiting = projectsFor(bot)[0];
  assert.equal(sendDraft({...state,bots:[{...bot,draft:projects.command(waiting,'finish')}]}, () => false),false);
  assert.equal(bot.followUps[0].state,'scheduled');
  assert.equal(projectsFor(bot)[0].status,'waiting');
  say(state,projects.command(waiting,'finish'));
  const done = projectsFor(bot)[0];
  assert.equal(done.status,'done');
  assert.equal(bot.followUps[0].state,'canceled');
  assert.equal(deliverFollowUps(bot,5600),1);
  assert.match(bot.messages.at(-1).text,/小王/);
  assert.match(say(state,projects.command(done,'update','Waiting')),/已变化/);
  say(state,projects.command(done,'reopen'));
  const next = projectsFor(bot)[0];
  assert.equal(next.status,'draft');
  assert.equal(next.progressID,undefined);
  assert.equal(next.previousID,p.id);
  assert.equal(projectsFor(bot).length,2);
  assert.equal(reopen(state).bots.length,1);
  createBot(state,'Different');
  assert.deepEqual(projectsFor(selected(state)),[]);
  assert.match(say(state,projects.command(next,'finish')),/已变化/);
  assert.deepEqual(projectsFor(selected(state)),[]);
});

test('legacy offers project safely, nonspecific check-ins cannot run actions, and broken links fail closed', () => {
  const state = fresh(), bot = selected(state);
  say(state,startProject());
  delete bot.projects;
  const legacy = projectsFor(bot)[0];
  assert.equal(legacy.topic,'Atlas');
  const old = JSON.stringify(state);
  assert.deepEqual(projectsFor(selected(reopen(state))),[legacy]);
  assert.equal(JSON.stringify(state),old);
  say(state,startProject()+'\n#2 结束跟进\n其他内容');
  assert.equal(projectsFor(bot)[0].status,'draft');
  say(state,projects.command(legacy,'update','本周发布'));
  const good = structuredClone(bot.projects[0]);
  for (const broken of [{person:'小王'},{previousID:good.id},{progressID:1},{version:-1},{id:200}]) {
    bot.projects[0] = {...good,...broken};
    assert.throws(() => reopen(state),/Invalid conversation/);
  }
});

test('a project recap prioritizes changes and excludes closed work, note text and private progress', () => {
  const state = fresh(), bot = selected(state);
  say(state,startProject('密文仅本人可见'));
  say(state,'Check in with Maya about Beacon');
  say(state,projects.command(projectsFor(bot)[0],'sent'));
  say(state,'Check in with Mia about Coast');
  say(state,projects.command(projectsFor(bot)[0],'finish'));
  say(state,'记住：Atlas 私密合同发生变化');
  const before = projectsFor(bot);
  const line = say(state,'你在跟进什么？');
  assert.match(line,/进行中 · 2\n• Atlas .*笔记有变化.*\n• Beacon .*等待回复/);
  assert.doesNotMatch(line,/Coast|密文|私密合同/);
  assert.match(say(state,'What are my projects?'),/Notes changed.*\n.*Waiting for reply/);
  assert.deepEqual(projectsFor(bot),before);
});

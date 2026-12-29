'use strict';

const {test} = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const {load, nameError, createBot, renameBot, selectBot, selected, send} = require('./phone.js');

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

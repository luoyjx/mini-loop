'use strict';

const { test } = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const vm = require('node:vm');
const { apply, blockedBy, restore } = require('./phone.js');

const context = {};
vm.runInNewContext(fs.readFileSync(__dirname + '/work-sample.js', 'utf8'), context);
const sample = JSON.parse(JSON.stringify(context.proactiveSample));

function inbox() {
  const {state} = restore(sample);
  const submit = (type, id = 'launch', options = {}) =>
    apply(state, {type, id, revision:state.revision, ...options});
  return {state, submit, launch:state.threads.find(t => t.id === 'launch')};
}

test('follow-ups cite source excerpts and can never approve a draft', () => {
  const {submit, launch} = inbox();
  assert.ok(submit('reply', 'launch', {text:'Why now?'}));
  assert.equal(launch.messages.at(-1).text, launch.reason);
  assert.ok(submit('reply', 'launch', {text:'Show sources'}));
  for (const source of launch.sources) assert.ok(launch.messages.at(-1).text.includes(source.excerpt));
  assert.ok(submit('reply', 'launch', {text:'Approve and send to Slack'}));
  assert.equal(launch.status, 'review');
  assert.ok(launch.messages.every(m => m.role !== 'receipt'));
});

test('approval requires all connector scopes, an enabled workflow and a fresh revision', () => {
  const {submit, state, launch} = inbox();
  const approval = {text:'An updated message'};
  const revision = state.revision;
  for (const id of ['github', launch.action.connectorID]) {
    assert.ok(submit('connectors', id, {enabled:false}));
    assert.equal(blockedBy(state, launch).page, 'connectors');
    assert.equal(submit('approve', 'launch', approval), false);
    assert.equal(submit('reply', 'launch', {text:'Why now?'}), false);
    assert.ok(submit('connectors', id, {enabled:true}));
  }
  assert.ok(submit('workflows', launch.workflowID, {enabled:false}));
  assert.equal(blockedBy(state, launch).page, 'workflows');
  assert.equal(submit('approve', 'launch', approval), false);
  assert.ok(submit('workflows', launch.workflowID, {enabled:true}));
  assert.equal(submit('approve', 'launch', {...approval, revision}), false);
  assert.equal(submit('approve', 'launch', {text:' '}), false);
  assert.equal(submit('approve', 'launch', {text:'a'.repeat(4001)}), false);
  assert.equal(launch.status, 'review');
  assert.ok(submit('approve', 'launch', approval));
  assert.equal(launch.action.body, approval.text);
  assert.equal(launch.messages.at(-1).role, 'receipt');
  assert.match(launch.messages.at(-1).text, /Nothing was sent/);
  assert.equal(submit('approve', 'launch', approval), false);
  assert.equal(submit('decline'), false);
});

test('decline closes a blocked request without altering its original proposal', () => {
  const {submit, launch} = inbox();
  const draft = launch.action.body;
  assert.ok(submit('connectors', 'slack', {enabled:false}));
  assert.ok(submit('decline'));
  assert.equal(launch.status, 'done');
  assert.equal(launch.action.body, draft);
  assert.match(launch.messages.at(-1).text, /Declined/);
});

test('manual resume restores the right status and cannot reopen completed work', () => {
  const {state, submit} = inbox();
  for (const item of state.threads.filter(t => ['active', 'review'].includes(t.status))) {
    const status = item.status;
    assert.ok(submit('snooze', item.id));
    assert.equal(item.status, 'snoozed');
    assert.equal(submit('approve', item.id, {text:'Hello'}), false);
    assert.ok(submit('resume', item.id));
    assert.equal(item.status, status);
  }
  const done = state.threads.find(t => t.status === 'done');
  assert.equal(submit('resume', done.id), false);
});

test('only valid decisions for the original sandbox replay on reload', () => {
  const command = {type:'approve', id:'launch', text:'Exact final draft', revision:sample.revision};
  const save = operations => JSON.stringify({base:JSON.stringify(sample), operations});
  const {state} = restore(sample, save([command]));
  assert.equal(state.threads.find(t => t.id === 'launch').action.body, command.text);
  assert.throws(() => restore(sample, save([command, command])), /Invalid saved decision/);
  assert.throws(() => restore(sample, save([{...command, type:'unknown'}])), /Invalid saved decision/);
  const next = {...sample, revision:sample.revision + 1};
  assert.deepEqual(restore(next, save([command])).state, next);
  assert.equal(apply({...sample, sandbox:false}, command), false);
  assert.equal(sample.threads.find(t => t.id === 'launch').status, 'review');
});

function chatSession() {
  const {state} = restore(sample);
  const operations = [];
  function submit(type, fields = {}) {
    const command = {type, at:1000, revision:state.revision, ...fields};
    const ok = apply(state, command);
    if (ok) operations.push(command);
    return ok;
  }
  const reload = () => restore(sample, JSON.stringify({base:JSON.stringify(sample), operations})).state;
  assert.ok(submit('watch'));
  return {state, ...state.assistant, submit, reload};
}

test('short answers only accept or dismiss a directly preceding offer, never approve the draft', () => {
  for (const text of ['yes', 'Yes, please!', 'SURE.', 'Go ahead', 'no', 'No, thanks.', 'Not now!']) {
    const {state, messages, jobs, submit, reload} = chatSession();
    const offer = messages.at(-1);
    const accept = !/^no/i.test(text);
    assert.ok(submit('chat', {text}));
    assert.equal(offer.offer, accept ? 'accepted' : 'dismissed');
    assert.equal(jobs.length, accept ? 1 : 0);
    if (accept) assert.equal(jobs[0].threadID, offer.threadID);
    assert.equal(messages.findLast(m => m.role === 'user').text, text);
    assert.equal(state.threads[0].status, 'review');
    assert.deepEqual(reload(), state);
  }
  for (const text of ['Yes, send the draft.', 'No changes?', 'Sure about the launch?', 'Why now?']) {
    const {state, messages, jobs, submit} = chatSession();
    const offer = messages.at(-1);
    assert.ok(submit('chat', {text}));
    assert.ok(submit('chat', {text:'Yes, please.'}));
    assert.ok(submit('chat', {text:'No'}));
    assert.equal(offer.offer, 'pending');
    assert.equal(jobs.length, 0);
    assert.equal(state.threads[0].status, 'review');
  }
});

test('chat stays available during a specialist handoff and receives exactly one result', () => {
  const {state, messages, jobs, submit, reload} = chatSession();
  assert.ok(submit('acceptHelp', {id:'offer-launch'}));
  assert.equal(submit('acceptHelp', {id:'offer-launch'}), false);
  assert.equal(jobs[0].status, 'running');
  assert.ok(submit('chat', {text:'Prepare a launch brief'}));
  assert.equal(jobs.length, 1);
  assert.ok(submit('chat', {text:'What are you working on?'}));
  assert.match(messages.at(-1).text, /release analyst/);
  assert.ok(submit('chat', {text:'Why now?'}));
  assert.equal(messages.at(-1).text, state.threads[0].reason);
  assert.ok(submit('chat', {text:'Send the draft'}));
  assert.equal(state.threads[0].status, 'review');
  assert.equal(submit('tick', {at:1008}), false);
  assert.ok(submit('tick', {at:1009}));
  assert.equal(jobs[0].status, 'completed');
  assert.equal(messages.at(-1).role, 'result');
  assert.equal(messages.at(-1).jobID, jobs[0].id);
  assert.match(messages.at(-1).text, /ENG-482/);
  assert.equal(submit('tick', {at:1010}), false);
  assert.deepEqual(reload(), state);
});

test('chat and picker reminders replay, cancel and arrive in due order', () => {
  const {state, messages, reminders, submit, reload} = chatSession();
  assert.ok(submit('chat', {text:'Remind me in 10 seconds to check QA'}));
  assert.ok(submit('schedule', {text:'Check with Jordan', dueAt:1007}));
  assert.ok(submit('chat', {text:'Remind me to call Priya in 2 minutes'}));
  assert.equal(reminders[2].dueAt, 1120);
  assert.ok(submit('cancelReminder', {id:reminders[2].id}));
  assert.equal(submit('schedule', {text:'Past', dueAt:999}), false);
  assert.equal(submit('schedule', {text:'Empty', dueAt:NaN}), false);
  assert.deepEqual(reload(), state);
  assert.ok(submit('tick', {at:1011}));
  assert.equal(submit('cancelReminder', {id:reminders[0].id}), false);
  assert.deepEqual(messages.filter(m => m.role === 'reminder').map(m => m.text), ['Check with Jordan', 'check QA']);
  assert.deepEqual(reminders.map(r => r.status), ['delivered','delivered','cancelled']);
  assert.deepEqual(reload(), state);
});

test('cancellation and scope changes stop work without blocking independent chat', () => {
  const {messages, jobs, submit} = chatSession();
  assert.ok(submit('chat', {text:'Prepare a meeting brief'}));
  assert.ok(submit('cancelJob', {id:jobs[0].id}));
  assert.ok(submit('chat', {text:'Prepare a launch brief'}));
  assert.ok(submit('connectors', {id:'github', enabled:false}));
  assert.equal(submit('acceptHelp', {id:'offer-launch'}), false);
  assert.ok(submit('chat', {text:'What is the Acme renewal rate?'}));
  assert.match(messages.at(-1).text, /2,400/);
  assert.ok(submit('connectors', {id:'github', enabled:true}));
  assert.equal(submit('tick', {at:1017}), false);
  assert.deepEqual(jobs.map(j => j.status), ['cancelled','cancelled']);
  assert.equal(messages.some(m => m.role === 'result'), false);
});

test('a single high-priority QA update offers help without starting a job', () => {
  const {state, messages, jobs, submit, reload} = chatSession();
  assert.equal(submit('tick', {at:1089}), false);
  assert.ok(submit('tick', {at:1090}));
  const offer = messages.at(-1);
  assert.equal(offer.role, 'alert');
  assert.match(offer.text, /QA/);
  assert.equal(messages.filter(m => m.offer === 'pending').length, 1);
  assert.equal(jobs.length, 0);
  assert.ok(submit('dismissHelp', {id:offer.id, at:1091}));
  assert.equal(submit('acceptHelp', {id:offer.id, at:1092}), false);
  assert.equal(submit('tick', {at:1270}), false);
  assert.deepEqual(reload(), state);
  const paused = chatSession();
  assert.ok(paused.submit('workflows', {id:'release', enabled:false}));
  assert.equal(paused.submit('tick', {at:1090}), false);
});

test('pre-chat decisions survive the fixture upgrade and completed offers stay closed', () => {
  const {assistant, ...previous} = sample;
  const command = {type:'approve', id:'launch', text:'Saved draft', revision:previous.revision};
  const {state} = restore(sample, JSON.stringify({base:JSON.stringify(previous), operations:[command]}));
  assert.equal(state.threads[0].action.body, command.text);
  assert.equal(state.assistant.messages.find(m => m.id === 'offer-launch').offer, 'dismissed');
  assert.equal(assistant.messages.find(m => m.id === 'offer-launch').offer, 'pending');
});

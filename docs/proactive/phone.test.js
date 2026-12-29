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

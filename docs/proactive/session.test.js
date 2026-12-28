// Run with node --test docs/proactive/session.test.js. No network or browser required.
const {test} = require('node:test');
const assert = require('node:assert/strict');
const {readFileSync} = require('node:fs');
const vm = require('node:vm');
const source = readFileSync(__dirname + '/session.js','utf8');

function browser() {
  let time = 0;
  const data = new Map();
  const localStorage = {
    getItem: name => data.get(name) ?? null,
    setItem: (name, value) => data.set(name,value),
  };
  function open(app) {
    class Clock extends Date { static now() { return time; } }
    const document=app ? {body:{dataset:{app}}} : undefined;
    const tab = vm.createContext({Date:Clock,document,localStorage,queueMicrotask:()=>{}});
    vm.runInContext(source, tab);
    return expression=>vm.runInContext(expression,tab);
  }
  return {open, hours:n=>{time+=n*3600000;}};
}

test('new threshold affects subsequent checks but not earlier quotes',()=>{
  const run=browser().open();
  run("const t=get('fare'); changeLimit(t,1700); wake(t.next,true)");
  assert.equal(run('t.prices.at(-1).price'),1930);
  assert.equal(run('t.log[0].quiet'),true);
  assert.equal(run("state.messages.filter(m=>m.kind==='fare').length"),1);
  run('wake(t.next,true)');
  assert.equal(run('state.messages.at(-1).price'),1660);
  assert.equal(run('state.messages[1].limit'),2000);
  assert.equal(run('state.docs[0].price'),1660);
});

test('reopening coalesces missed checks and does not replay a check twice',()=>{
  const b=browser();
  const count="get('fare').prices.length";
  assert.equal(b.open()(count),13);
  b.hours(48);
  assert.equal(b.open()(count),14);
  assert.equal(b.open()(count),14);
});

test('the standalone phone keeps its own progress on the same origin as the preview',()=>{
  const b=browser(), phone=b.open('phone'), preview=b.open();
  phone("changeLimit(get('fare'),1700);save()");
  preview("changeLimit(get('fare'),1800);save()");
  assert.equal(b.open('phone')("get('fare').limit"),1700);
  assert.equal(b.open()("get('fare').limit"),1800);
  b.hours(24);
  assert.equal(b.open('phone')("get('fare').prices.length"),14);
  assert.equal(b.open('phone')("get('fare').prices.length"),14);
  assert.equal(preview('syncTab()'),false);
});

test('muting permits new results, pausing prevents checks even after restart',()=>{
  const b=browser(), run=b.open();
  run("const t=get('fare'); t.muted=true; wake(t.next,true); wake(t.next,true)");
  assert.equal(run('state.docs[0].price'),1660);
  assert.equal(run("state.messages.filter(m=>m.kind==='fare').length"),1);
  run('setPaused(t,true); save()');
  b.hours(24);
  assert.equal(b.open()("get('fare').prices.length"),15);
});

test('review stays local and expires when the meeting starts',()=>{
  for (const result of ['approve','reject','expired']) {
    const run=browser().open();
    run("const t=get('meeting'); wake(t.next,true); makeDraft(t,'视觉方向')");
    assert.ok(run('t.draft'));
    if (result==='expired') run('wake(meetingAt,true)');
    run('reviewDraft(t,'+(result!=='reject')+');reviewDraft(t,true)');
    assert.equal(run('t.done'),true);
    assert.equal(run('state.outbox.length'),result==='approve'?1:0);
  }
});

test('a new task checks local clues once and ignores stale browser writes',()=>{
  const b=browser(), run=b.open(), stale=b.open();
  run("const t=startTask('验收',9,'跟进验收'); t.clue='已确认';save()");
  stale('state.dark=true;save()');
  b.hours(24);
  const next=b.open();
  assert.equal(next("get('task4').clue"),'');
  assert.match(next("get('task4').log[0].text"),/已确认/);
  b.hours(24);
  assert.equal(b.open()("state.messages.filter(m=>m.kind==='clue').length"),1);
});

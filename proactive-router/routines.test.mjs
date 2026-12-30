import { test } from 'node:test'
import assert from 'node:assert/strict'
import { randomUUID } from 'node:crypto'
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { openWorkspace } from './workspace.mjs'
import { quietUntil } from './routines.mjs'
import { nextOccurrence } from './routine-time.mjs'

const epoch = date => Date.parse(date + 'Z') / 1000
const conflict = error => error.status === 409

function fixture(t, start = '2026-03-06T13:00') {
  const directory = mkdtempSync(join(tmpdir(), 'proactive-routines-'))
  const file = join(directory, 'Atlas.md')
  let at = epoch(start)
  const options = { directory, clock: () => at, manual: true, sources: { Atlas: file } }
  let owner = openWorkspace(options)
  t.after(() => { owner.close(); rmSync(directory, { recursive: true }) })
  const workspaceID = owner.snapshot().workspaceID
  const bot = (id = 'proactive') => owner.snapshot().bots.find(b => b.id === id)
  const submit = (input, requestID = randomUUID()) =>
    owner.command({ workspaceID, botID: 'proactive', requestID, ...input })
  return {
    bot, submit,
    routines: id => bot(id).controls.filter(c => c.label.startsWith('Routine ')),
    say(text, botID = 'proactive', requestID) { submit({ type: 'send', text, botID }, requestID) },
    act(row, action, botID = 'proactive') {
      return submit({ type: 'control', botID, id: row.id, action, version: row.version })
    },
    restart(extra = {}) { owner.close(); owner = openWorkspace({ ...options, ...extra }) },
    wake(date) { at = epoch(date); owner.runDue() },
    set(date) { at = epoch(date) },
    async update(text) { writeFileSync(file, text); await owner.refreshSources() }
  }
}

test('weekday reminders keep their local hour across DST and deliver once on a long restart', t => {
  const f = fixture(t)
  const id = randomUUID()
  const text = 'Remind me every weekday at 9 AM ET to review the pipeline.'
  f.say(text, 'proactive', id)
  f.say(text, 'proactive', id)
  assert.equal(f.bot().messages.length, 3)
  f.say(text)
  assert.equal(f.routines().length, 1)
  const [initial] = f.routines()
  f.wake('2026-03-06T13:59')
  assert.equal(f.routines()[0].version, initial.version)
  f.wake('2026-03-06T14:00')
  const deliveries = () => f.bot().messages.filter(m => m.text === 'Reminder: review the pipeline')
  assert.equal(deliveries().length, 1)
  f.wake('2026-03-09T12:59')
  assert.equal(deliveries().length, 1)
  f.wake('2026-03-09T13:00')
  assert.equal(deliveries().length, 2)
  assert.throws(() => f.act(initial, 'routinePause'), conflict)
  f.set('2026-04-03T16:00')
  f.restart()
  f.restart()
  f.wake('2026-04-03T17:00')
  assert.equal(deliveries().length, 3)
  assert.match(f.routines()[0].label, /Apr 6, 2026.*9:00 AM.*America\/New_York/)
})

test('pause, resume, reschedule and cancellation invalidate old controls and respect bot boundaries', t => {
  const f = fixture(t)
  f.say('Every Monday at 2 PM PT, remind me to check Legal.')
  const other = f.submit({ type: 'create', name: 'Private' }).selectedID
  const [row] = f.routines()
  assert.throws(() => f.act(row, 'routineCancel', other), conflict)
  assert.throws(() => f.act(row, 'routineResume'), conflict)
  f.act(row, 'routinePause')
  f.say('Move routine 1 to 10:30 AM.')
  const [paused] = f.routines()
  assert.match(paused.label, /Paused/)
  assert.throws(() => f.act(row, 'routineCancel'), conflict)
  f.set('2026-03-10T19:00')
  f.restart()
  f.act(paused, 'routineResume')
  f.wake('2026-03-16T17:29')
  assert.ok(!f.bot().messages.some(m => m.text === 'Reminder: check Legal'))
  f.wake('2026-03-16T17:30')
  assert.equal(f.bot().messages.at(-1).text, 'Reminder: check Legal')
  assert.equal(f.bot(other).messages.length, 0)
  f.say('What are my routines?')
  assert.match(f.bot().messages.at(-1).text, /every Monday at 10:30 AM/)
  f.act(f.routines()[0], 'routineCancel')
  assert.equal(f.routines()[0].actions.length, 0)
  f.set('2026-04-16T17:30')
  f.restart()
  assert.equal(f.bot().messages.filter(m => m.text === 'Reminder: check Legal').length, 1)
})

test('change-only project briefs reread corrections, cite the right user message and withhold private state', t => {
  const f = fixture(t)
  f.say('Remember that Maya owns Atlas.')
  f.say('Brief me on Atlas every day at 9 AM America/New_York if anything changes.')
  f.wake('2026-03-06T14:00')
  assert.equal(f.bot().messages.length, 5)
  assert.match(f.routines()[0].label, /No change/)
  const other = f.submit({ type: 'create', name: 'Other' }).selectedID
  f.say('Remember that Casey owns Atlas.', other)
  f.say('Remember that AtlasX needs approval.')
  f.say('Actually, Jordan owns Atlas.')
  const corrected = f.bot().messages.length - 2
  f.set('2026-03-07T14:00')
  f.restart()
  const delivered = f.bot().messages.at(-1)
  assert.deepEqual(delivered.briefSources, [corrected])
  assert.match(delivered.text, /Jordan owns Atlas/)
  assert.doesNotMatch(delivered.text, /Maya|Casey|AtlasX/)
  assert.doesNotMatch(JSON.stringify(f.bot()), /"baseline"|"recentBriefs"|"routines"/)
  f.wake('2026-03-08T13:00')
  assert.deepEqual(f.bot().messages.at(-1), delivered)
  assert.equal(f.bot(other).messages.length, 2)
})

test('morning brief uses only watched snapshots, cites source versions and drops revoked grants', async t => {
  const f = fixture(t)
  f.say('Send me a morning brief every weekday at 8 AM PT.')
  await f.update('Risk: unreleased data.')
  f.wake('2026-03-06T16:00')
  assert.doesNotMatch(f.bot().messages.at(-1).text, /unreleased/)
  f.say('Watch Atlas')
  f.set('2026-03-09T14:59:30')
  await f.update('Weekly update\nAction: plan release\nRisk: missing approval.')
  f.say('Remember that Riley owns Beacon.')
  f.wake('2026-03-09T15:00')
  const brief = f.bot().messages.at(-1)
  assert.match(brief.text, /Morning brief[\s\S]*Riley owns Beacon[\s\S]*missing approval/)
  assert.match(brief.text, /Atlas · line 3 · [a-f0-9]{12}/)
  assert.doesNotMatch(brief.text, /Atlas\.md|\/tmp\//)
  f.set('2026-03-10T15:00')
  f.restart({ sources: {} })
  assert.match(f.bot().messages.at(-1).text, /Morning brief/)
  assert.doesNotMatch(f.bot().messages.at(-1).text, /missing approval|Watched snapshots/)
})

test('a cold restart waits for verification and never republishes an old watched snapshot', async t => {
  const f = fixture(t)
  f.say('Watch Atlas')
  await f.update('Risk: old text')
  f.say('Brief me on Atlas every day at 2 PM UTC.')
  f.set('2026-03-06T14:00')
  f.restart()
  assert.match(f.routines()[0].label, /Checking sources/)
  assert.doesNotMatch(JSON.stringify(f.bot()), /old text/)
  await f.update('Decision: current text')
  f.wake('2026-03-06T14:00:15')
  assert.match(f.bot().messages.at(-1).text, /Atlas brief[\s\S]*current text/)
  assert.doesNotMatch(f.bot().messages.at(-1).text, /old text/)
  f.wake('2026-03-07T14:00')
  f.wake('2026-03-07T14:00:15')
  assert.match(f.bot().messages.at(-1).text, /unverified snapshots/)
  assert.doesNotMatch(f.bot().messages.at(-1).text, /old text|current text/)
})

test('forgetting the current owner also removes prior versions from future scheduled briefs', t => {
  const f = fixture(t)
  f.say('Remember that Maya owns Atlas.')
  f.say('Actually, Jordan owns Atlas.')
  f.say('Brief me on Atlas every day at 2 PM UTC if anything changes.')
  f.say('Forget note #3.')
  f.act(f.bot().controls.find(c => c.actions.some(a => a.key === 'confirmForget')), 'confirmForget')
  f.set('2026-03-06T14:00')
  f.restart()
  const delivered = f.bot().messages.at(-1)
  assert.match(delivered.text, /Atlas brief.*\nNo matching notes/)
  assert.doesNotMatch(delivered.text, /Maya|Jordan/)
  assert.deepEqual(delivered.briefSources, [])
})

test('quiet hours defer fresh evidence and end immediately when explicitly disabled', t => {
  const f = fixture(t, '2026-03-06T22:00')
  f.say('Quiet hours from 6 PM to 8 AM ET.')
  f.say('Brief me on Atlas every day at 9 PM ET.')
  f.say('Remember that Maya owns Atlas.')
  f.wake('2026-03-07T02:00')
  assert.match(f.routines()[0].label, /Quiet hours/)
  f.say('Actually, Avery owns Atlas.')
  f.wake('2026-03-07T12:59')
  assert.match(f.routines()[0].label, /Quiet hours/)
  f.wake('2026-03-07T13:00')
  assert.match(f.bot().messages.at(-1).text, /Atlas brief[\s\S]*Avery/)
  f.wake('2026-03-08T02:00')
  assert.match(f.routines()[0].label, /Quiet hours/)
  f.say('Turn off quiet hours.')
  f.wake('2026-03-08T02:01')
  assert.match(f.bot().messages.at(-1).text, /Atlas brief/)
})

test('rescheduled meeting prep runs once an hour before the new meeting and expires without a late nudge', t => {
  const f = fixture(t)
  f.say('Remember that Maya owns Atlas.')
  f.say('Prepare me for the Atlas meeting tomorrow at 2 PM ET.')
  const [first] = f.routines()
  f.say('Move routine 1 to 3 PM.')
  assert.throws(() => f.act(first, 'routineCancel'), conflict)
  f.wake('2026-03-07T18:00')
  const preps = () => f.bot().messages.filter(m => m.text.includes('meeting prep ·'))
  assert.equal(preps().length, 0)
  f.wake('2026-03-07T19:00')
  assert.equal(preps().length, 1)
  assert.deepEqual(preps()[0].briefSources, [1])
  assert.match(f.routines()[0].label, /Completed/)
  f.say('Prepare me for the Atlas meeting 2026-03-10 at 11 AM ET.')
  f.set('2026-03-10T15:00')
  f.restart()
  assert.equal(preps().length, 1)
  assert.match(f.routines()[1].label, /Expired/)
})

test('multiple briefings share durable attention limits and recheck notes before delayed delivery', t => {
  const f = fixture(t)
  for (const key of ['Atlas', 'Beacon', 'Compass', 'Delta']) f.say('Brief me on ' + key + ' every day at 14:00 UTC.')
  f.wake('2026-03-06T14:00')
  const reports = () => f.bot().messages.filter(m => m.text.includes(' brief\n'))
  assert.equal(reports().length, 3)
  assert.match(f.routines()[3].label, /Spaced out/)
  f.restart()
  f.say('Remember that Riley owns Delta.')
  f.wake('2026-03-06T14:14')
  assert.equal(reports().length, 3)
  f.wake('2026-03-06T14:15')
  assert.equal(reports().length, 4)
  assert.match(reports().at(-1).text, /Riley owns Delta/)
})

test('overlapping schedules produce one message and a moved daily brief stays quiet on the same date', t => {
  const f = fixture(t)
  f.say('Send me a morning brief every day at 2 PM UTC.')
  f.say('Send me a morning brief every Friday at 2 PM UTC.')
  f.wake('2026-03-06T14:00')
  const posts = () => f.bot().messages.filter(m => m.text.startsWith('Morning brief\n'))
  assert.equal(posts().length, 1)
  f.say('Move routine 1 to 3 PM.')
  f.set('2026-03-06T15:00')
  f.restart()
  assert.equal(posts().length, 1)
  f.wake('2026-03-07T15:00')
  assert.equal(posts().length, 2)
})

test('reject invalid or ambiguous times, quoted commands and conditional starts', t => {
  const f = fixture(t)
  for (const text of [
    'Prepare me for the Atlas meeting 2026-03-08 at 2:30 AM ET.',
    'Prepare me for the Atlas meeting 2026-11-01 at 1:30 AM ET.',
    'Prepare me for the Atlas meeting 2026-03-32 at 1 PM ET.',
    'Prepare me for the Atlas meeting today at 7 AM ET.',
    'Remind me every day at 25:01 to call Legal.',
    'Remind me every day at 10 AM PST to call Legal.',
    'Brief me on   every day at 8 AM.',
    'Prepare me for   meeting tomorrow at 2 PM.',
    'Remind me every day at 10 AM to call Legal if approval is late.',
    '“Remind me every day at 10 AM to call Legal.”',
    'Meeting notes\nRemind me every day at 10 AM to call Legal.',
    'Do not remind me every day at 10 AM to call Legal.',
    'Brief me on Atlas every Thursday at 9 AM Mars/Base.'
  ]) f.say(text)
  assert.equal(f.routines().length, 0)
  assert.equal(f.bot().followUps.length, 0)
  f.say('Remind me in 5 minutes to review every open issue.')
  assert.equal(f.bot().followUps.length, 1)
})

test('a missing hour rolls forward and a repeated hour delivers once, with an unbroken quiet window', () => {
  const zone = 'America/New_York'
  const daily = { repeat: 'day', zone, minute: 150 }
  assert.equal(nextOccurrence(daily, epoch('2026-03-08T06:00')), epoch('2026-03-08T07:30'))
  assert.equal(nextOccurrence(daily, epoch('2026-03-08T07:30')), epoch('2026-03-09T06:30'))
  const early = { ...daily, minute: 90 }
  assert.equal(nextOccurrence(early, epoch('2026-11-01T04:00')), epoch('2026-11-01T05:30'))
  assert.equal(nextOccurrence(early, epoch('2026-11-01T05:30')), epoch('2026-11-02T06:30'))
  const bot = { quietHours: { start: 1080, end: 90, zone } }
  assert.equal(quietUntil(bot, epoch('2026-11-01T05:45')), epoch('2026-11-01T06:30'))
  assert.equal(quietUntil(bot, epoch('2026-11-01T06:30')), 0)
})

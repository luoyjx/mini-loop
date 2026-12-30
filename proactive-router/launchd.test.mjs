import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import {
  chmodSync, existsSync, linkSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync,
  statSync, symlinkSync, unlinkSync, writeFileSync
} from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import { loginAgent } from './launchd.mjs'

// Never bootstrap a real job, even on a development Mac. The only command
// outside the test process is plutil reading the isolated generated file.
const entry = fileURLToPath(new URL('service.mjs', import.meta.url))
const label = 'dev.miniloop.proactive.router'
const uid = process.getuid?.()
const skip = !uid ? 'Requires an unprivileged user account' : false
const domain = 'gui/' + uid
const executable = '/opt/Node & tools/node'
const absent = { status: 113, stderr: 'Could not find service "' + label + '" in domain for user gui' }

function fixture(t) {
  const home = mkdtempSync(join(tmpdir(), 'proactive launcher <test> & node-'))
  t.after(() => rmSync(home, { recursive: true, force: true }))
  const library = join(home, 'Library')
  mkdirSync(library, { mode: 0o700 })
  const folder = join(library, 'LaunchAgents')
  const file = join(folder, label + '.plist')
  const calls = []
  const job = { loaded: false }
  function launchctl(...args) {
    calls.push(args)
    if (args[0] === 'print') {
      assert.deepEqual(args, ['print', domain + '/' + label])
      if (job.inspection) return job.inspection
      return job.loaded ? { status: 0, stdout: 'path = ' + file + '\narguments = {\n\t' + entry + '\n}\n' } : absent
    }
    assert.ok(['bootstrap', 'bootout'].includes(args[0]))
    assert.deepEqual(args.slice(1), [domain, file])
    assert.ok(existsSync(file))
    if (job.failure) return job.failure()
    job.loaded = args[0] === 'bootstrap'
    return { status: 0 }
  }
  const perform = (command, overrides) => loginAgent(command, {
    home, uid, launchctl, executable, sqliteFlag: () => false, ...overrides
  })
  return { home, folder, file, job, calls, perform }
}

test('Mac login startup is explicit, private, idempotent and reversible with one fixed owner', { skip }, t => {
  const f = fixture(t)
  assert.match(f.perform('status'), /not installed/)
  assert.equal(existsSync(f.folder), false)
  assert.match(f.perform('install'), /Installed/)
  const file = statSync(f.file)
  assert.equal(file.mode & 0o777, 0o600)
  assert.equal(file.nlink, 1)
  assert.match(f.perform('status'), /installed and loaded/)
  assert.match(f.perform('install'), /already installed/)
  assert.equal(f.calls.filter(([cmd]) => cmd === 'bootstrap').length, 1)
  assert.equal(statSync(f.file).ino, file.ino)
  assert.deepEqual(readdirSync(f.folder), [label + '.plist'])
  assert.deepEqual(readdirSync(join(f.home, 'Library')), ['LaunchAgents'])
  const xml = readFileSync(f.file, 'utf8')
  assert.match(xml, /&lt;test&gt; &amp; node/)
  assert.doesNotMatch(xml, /Authorization|access-token|--origin|--bind|--sample|--source|models\.json|EnvironmentVariables/)
  if (process.platform === 'darwin') {
    execFileSync('/usr/bin/plutil', ['-lint', f.file])
    const spec = JSON.parse(execFileSync('/usr/bin/plutil', ['-convert', 'json', '-o', '-', f.file]))
    assert.equal(spec.Label, label)
    assert.equal(spec.KeepAlive, true)
    assert.equal(spec.LimitLoadToSessionType, 'Aqua')
    assert.equal(spec.Umask, 0o077)
    assert.equal(spec.ThrottleInterval, 30)
    assert.deepEqual(spec.ProgramArguments, [executable, entry, '--data',
      join(f.home, 'Library/Application Support/dev.miniloop.proactive/Router'), '--port', '48762'])
  }
  assert.match(f.perform('remove'), /Removed/)
  assert.equal(existsSync(f.file), false)
  assert.equal(f.job.loaded, false)
  assert.match(f.perform('remove'), /not installed/)
  assert.equal(f.calls.filter(([cmd]) => cmd === 'bootout').length, 1)
})

test('an older Node gets the SQLite flag and another version can remove, never replace, its plist', { skip }, t => {
  const f = fixture(t)
  const older = { sqliteFlag: () => true }
  f.perform('install', older)
  const original = readFileSync(f.file, 'utf8')
  assert.match(original, /<string>--experimental-sqlite<\/string>/)
  f.job.loaded = false
  assert.match(f.perform('status'), /unloaded/)
  assert.throws(() => f.perform('install', { executable: '/another/node' }), /Node version/)
  assert.equal(readFileSync(f.file, 'utf8'), original)
  f.perform('install', older)
  assert.ok(f.job.loaded)
  assert.match(f.perform('remove', { executable: '/another/node' }), /Removed/)
})

test('a login-session job, a different checkout and unknown diagnostic formats cannot be unloaded', { skip }, t => {
  const f = fixture(t)
  f.job.inspection = { status: 0, stdout: 'arguments = {\n' + entry + '\n}' }
  assert.throws(() => f.perform('install'), /different job/)
  assert.throws(() => f.perform('remove'), /different job/)
  assert.equal(existsSync(f.file), false)
  f.job.inspection = { status: 113, stderr: 'Could not find domain' }
  assert.throws(() => f.perform('install'), /Cannot inspect/)
  delete f.job.inspection
  f.perform('install')
  for (const output of ['unknown', 'path = /tmp/other.plist\n' + entry, 'path = ' + f.file + '\n/other/service.mjs']) {
    f.job.inspection = { status: 0, stdout: output }
    assert.throws(() => f.perform('remove'), /different job/)
  }
  assert.equal(f.calls.filter(([cmd]) => cmd === 'bootout').length, 0)
  assert.ok(existsSync(f.file))
})

test('edited files, symlinks, shared permissions and hard links stay untouched', { skip }, t => {
  const f = fixture(t)
  const personal = join(f.home, 'personal.plist')
  writeFileSync(personal, 'mine', { mode: 0o600 })
  symlinkSync(f.home, f.folder)
  assert.throws(() => f.perform('install'), /directory/)
  unlinkSync(f.folder)
  mkdirSync(f.folder, { mode: 0o700 })
  for (const create of [
    () => symlinkSync(personal, f.file),
    () => linkSync(personal, f.file),
    () => writeFileSync(f.file, 'my custom job', { mode: 0o600 })
  ]) {
    create()
    const original = readFileSync(f.file, 'utf8')
    assert.throws(() => f.perform('install'), /existing LaunchAgent/)
    assert.throws(() => f.perform('remove'), /existing LaunchAgent/)
    assert.equal(readFileSync(f.file, 'utf8'), original)
    unlinkSync(f.file)
  }
  f.perform('install')
  chmodSync(f.file, 0o644)
  assert.throws(() => f.perform('remove'), /existing LaunchAgent/)
  assert.equal(readFileSync(personal, 'utf8'), 'mine')
  assert.ok(f.job.loaded)
})

test('failed bootstrap rolls back only a fresh unchanged file and failed bootout keeps it', { skip }, t => {
  const f = fixture(t)
  f.job.failure = () => ({ status: 5 })
  assert.throws(() => f.perform('install'), /Could not load/)
  assert.equal(existsSync(f.file), false)
  f.job.failure = () => ({ status: null })
  assert.throws(() => f.perform('install'), /unknown/)
  const prior = readFileSync(f.file, 'utf8')
  f.job.failure = () => ({ status: 5 })
  assert.throws(() => f.perform('install'), /Could not load/)
  f.job.loaded = true
  assert.throws(() => f.perform('remove'), /Could not unload/)
  assert.equal(readFileSync(f.file, 'utf8'), prior)
  f.job.loaded = false
  f.perform('remove')
  f.job.failure = () => {
    writeFileSync(f.file, 'unrelated replacement')
    return { status: 5 }
  }
  assert.throws(() => f.perform('install'), /existing LaunchAgent/)
  assert.equal(readFileSync(f.file, 'utf8'), 'unrelated replacement')
})

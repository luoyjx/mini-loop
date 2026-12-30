import { createHash, randomBytes, randomUUID } from 'node:crypto'
import { lstatSync, mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs'
import { join } from 'node:path'
import { DatabaseSync } from 'node:sqlite'

export function digest(value) {
  return createHash('sha256').update(value).digest('hex')
}

export function privateDirectory(path) {
  mkdirSync(path, { recursive: true, mode: 0o700 })
  const info = lstatSync(path)
  if (!info.isDirectory() || info.uid !== process.getuid() || (info.mode & 0o077)) {
    throw new Error('Use a private Router data directory owned by this user (mode 0700).')
  }
}

export function readPrivate(path) {
  const info = lstatSync(path)
  if (!info.isFile() || info.size > 65536 || info.nlink !== 1 || info.uid !== process.getuid() || (info.mode & 0o077)) {
    throw new Error('Router connection files must be private (mode 0600).')
  }
  return readFileSync(path, 'utf8')
}

export function publish(path, content) {
  const temporary = path + '.' + randomUUID()
  writeFileSync(temporary, content, { flag: 'wx', mode: 0o600 })
  renameSync(temporary, path)
}

export function tokenFor(directory) {
  const path = join(directory, 'access-token')
  try {
    const token = readPrivate(path).trim()
    if (!/^[a-zA-Z0-9_-]{43}$/.test(token)) throw new Error('Invalid Router access file.')
    return token
  } catch (error) {
    if (error.code !== 'ENOENT') throw error
    const token = randomBytes(32).toString('base64url')
    publish(path, token)
    return token
  }
}

// This single-user service owns the SQLite connection for its entire lifetime.
// EXCLUSIVE locking rejects a second owner even on a different port. A crash
// releases the OS lock. A persisted request receipt and its effect commit together.
export function openStore(directory, initial) {
  privateDirectory(directory)
  const db = new DatabaseSync(join(directory, 'workspace.sqlite'))
  try {
    db.exec('PRAGMA locking_mode=EXCLUSIVE; PRAGMA synchronous=FULL; BEGIN EXCLUSIVE;')
    db.exec('CREATE TABLE IF NOT EXISTS workspace (id INTEGER PRIMARY KEY CHECK(id=1), body TEXT NOT NULL);' +
      'CREATE TABLE IF NOT EXISTS receipts (requestID TEXT PRIMARY KEY, fingerprint TEXT NOT NULL, selectedID TEXT); COMMIT;')
    const insert = db.prepare('INSERT INTO receipts VALUES(?,?,?)')
    const find = db.prepare('SELECT * FROM receipts WHERE requestID=?')
    const save = db.prepare('INSERT OR REPLACE INTO workspace VALUES(1,?)')
    const row = db.prepare('SELECT body FROM workspace WHERE id=1').get()
    let state = row ? JSON.parse(row.body) : initial()
    if (state.format !== 1) throw new Error('Unsupported Router workspace format.')
    if (!row) save.run(JSON.stringify(state))
    return {
      get state() { return state },
      receipt(id) { return find.get(id) },
      // No asynchronous effects may run inside this synchronous mutation.
      // In-memory readers see the next generation only after COMMIT succeeds.
      change(apply, receipt) {
        const next = structuredClone(state)
        const selectedID = apply(next)
        next.revision++
        db.exec('BEGIN IMMEDIATE')
        try {
          save.run(JSON.stringify(next))
          if (receipt) insert.run(receipt.id, receipt.fingerprint, selectedID ?? null)
          db.exec('COMMIT')
          state = next
          return selectedID
        } catch (error) {
          // Node 22.12 does not expose isTransaction. Try to roll back
          // unless SQLite already confirms the transaction has ended.
          if (db.isTransaction !== false) {
            try { db.exec('ROLLBACK') } catch { /* SQLite may have already rolled back. */ }
          }
          throw error
        }
      },
      close() { db.close() }
    }
  } catch (error) {
    db.close()
    throw error
  }
}

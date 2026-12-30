import { createHash } from 'node:crypto'
import { constants } from 'node:fs'
import { lstat, open, realpath } from 'node:fs/promises'
import { dirname, extname, isAbsolute, normalize } from 'node:path'
import { evidenceLines, excerpt } from './brief-worker.mjs'

export const sourceByteLimit = 256 * 1024

async function inspect(path) {
  const parent = dirname(path)
  const resolved = await realpath(parent)
  // macOS exposes its system temporary directories through these aliases.
  const alias = process.platform === 'darwin' && /^\/(?:tmp|var)(?:\/|$)/.test(parent) &&
    resolved === '/private' + parent
  if (resolved !== parent && !alias) throw new Error('Indirect directory.')
  const entry = await lstat(path, { bigint: true })
  if (!entry.isFile() || entry.nlink !== 1n || entry.size > sourceByteLimit) {
    throw new Error('Invalid file.')
  }
  return entry
}

function sameVersion(before, after) {
  return before.dev === after.dev && before.ino === after.ino && before.size === after.size &&
    before.mtimeNs === after.mtimeNs && before.ctimeNs === after.ctimeNs
}

// Only the host supplies the file path. A source ID from chat is never
// interpreted as a path. Compare the open descriptor with the named file
// on both sides of the read, including when the editor saves by renaming.
export async function readSource(path) {
  try {
    if (!isAbsolute(path) || normalize(path) !== path || !/^\.(?:md|txt)$/i.test(extname(path))) {
      throw new Error('Expected one absolute project note path.')
    }
    const before = await inspect(path)
    const file = await open(path, constants.O_RDONLY | constants.O_NOFOLLOW | constants.O_NONBLOCK)
    try {
      if (!sameVersion(before, await file.stat({ bigint: true }))) throw new Error('Replaced.')
      const bytes = Buffer.alloc(Number(before.size))
      let offset = 0
      while (offset < bytes.length) {
        const { bytesRead } = await file.read(bytes, offset, bytes.length - offset, offset)
        if (!bytesRead) throw new Error('Truncated.')
        offset += bytesRead
      }
      if (!sameVersion(before, await file.stat({ bigint: true })) ||
          !sameVersion(before, await inspect(path)) || bytes.includes(0)) throw new Error('Invalid snapshot.')
      return {
        version: createHash('sha256').update(bytes).digest('hex'),
        updatedAt: Number(before.mtimeNs) / 1e9,
        text: new TextDecoder('utf-8', { fatal: true }).decode(bytes)
      }
    } finally {
      await file.close()
    }
  } catch {
    // Distinguish failure from no change without disclosing a local path.
    throw new Error('The selected project notes could not be read.')
  }
}

// A removal alone never proves that a blocker is resolved. Only a new or
// changed material line is eligible to interrupt the user. Prioritize the
// strongest signal even if a routine edit came first.
export function summarizeChange(previousText, text) {
  const before = new Set()
  for (const item of evidenceLines(previousText)) before.add(item.key)
  const after = new Set()
  let highlight
  for (const item of evidenceLines(text)) {
    after.add(item.key)
    if (!before.has(item.key) && (!highlight || item.group < highlight.group)) highlight = item
  }
  if (!highlight) {
    if (before.size === after.size) return null
    return { important: false, summary: 'Project notes were removed.' }
  }
  return {
    important: highlight.group !== 3,
    summary: 'Line ' + highlight.number + ' · “' + excerpt(highlight.line, 240) + '”'
  }
}

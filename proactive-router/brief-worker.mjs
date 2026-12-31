// This file is the worker's entire read allowance. The connector imports the
// same line classifier, but the child never imports the connector or a path.
import { fileURLToPath } from 'node:url'

const labels = [
  'Risks and blockers', 'Dates and decisions', 'Next steps', 'Project context'
]

const headings = new Map([
  ['risks', 0], ['blockers', 0], ['risks and blockers', 0],
  ['decisions', 1], ['deadlines', 1], ['milestones', 1],
  ['actions', 2], ['action items', 2], ['next steps', 2], ['todo', 2]
])

function category(line, section) {
  // A closed checklist item isn't an instruction to follow up.
  if (/^\[x\]\s|^done\b|^resolved\b|^no (?:open )?(?:risks?|blockers?)\b/i.test(line)) return 3
  if (/\b(?:risks?|at[- ]risk|block(?:ed|er|ers|ing)|critical|urgent|outage|failed|failing|failure|incident|overdue|delay(?:ed|s)?|slipped|escalation)\b/i.test(line)) return 0
  if (/\b(?:decisions?|decided|approved|rejected|sign[- ]off|deadlines?|due(?! to\b)|rescheduled|moved to|by (?:tomorrow|(?:mon|tues|wednes|thurs|fri|satur|sun)day|eod|cob))\b/i.test(line)) return 1
  if (/^\[ \]|\b(?:actions?|action items?|next steps?|follow[- ]up|to[- ]?do|needs? (?:review|approval)|waiting (?:on|for))\b/i.test(line)) return 2
  return section
}

// Untrusted Markdown is treated as plain text. Preserve original line
// numbers even when stripping list decoration and skipping code samples.
export function* evidenceLines(text) {
  let section = 3, number = 0, fence = ''
  for (let line of text.split(/\r\n?|\n/)) {
    number++
    line = line.replace(/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/gu, ' ').trim().replace(/\s+/gu, ' ')
    if (!line) continue
    if (fence) {
      if (line.startsWith(fence)) fence = ''
      continue
    }
    const marker = /^(?:`{3,}|~{3,})/.exec(line)
    if (marker) {
      fence = marker[0]
      continue
    }
    if (/^#{1,6} /.test(line)) {
      line = line.replace(/^#{1,6} /, '')
      section = headings.get(line.toLowerCase()) ?? 3
      if (section !== 3) continue
    }
    line = line.replace(/^(?:[-*+]|\d+[.)]) /, '').replaceAll('**', '').trim()
    if (!line) continue
    const group = category(line, section)
    yield { group, number, line, key: group + '/' + line.toLowerCase() }
  }
}

export function excerpt(text, max = 160) {
  if (text.length <= max) return text
  return text.slice(0, max - 1).replace(/[\uD800-\uDBFF]$/, '').trimEnd() + '…'
}

function brief({ topic, notes, source }) {
  const sections = labels.map(() => ({ rows: [], total: 0 }))
  const seen = new Set()
  function include(item, origin) {
    if (seen.has(item.key)) return
    seen.add(item.key)
    const section = sections[item.group]
    section.total++
    if (section.rows.length < 3) section.rows.push('• ' + excerpt(item.line) + ' [' + origin + ']')
  }
  if (source) {
    for (const item of evidenceLines(source.text)) include(item, 'line ' + item.number)
  }
  notes.forEach((note, index) => {
    for (const item of evidenceLines(note)) include(item, 'note ' + (index + 1))
  })
  if (!seen.size) throw new Error('No usable evidence.')

  const parts = [topic + ' · Project brief']
  for (const [index, { rows, total }] of sections.entries()) {
    if (!total) continue
    const suffix = total > rows.length ? ' (showing 3 of ' + total + ')' : ''
    parts.push(labels[index] + suffix + '\n' + rows.join('\n'))
  }
  if (sections[0].total && !sections[2].total) {
    parts.push('Suggested follow-up\nConfirm a mitigation owner and review time for the flagged risks.')
  }
  if (source) {
    parts.push('Source · ' + source.id + ' · ' + source.version.slice(0, 12) + ' · ' +
      new Date(source.updatedAt * 1000).toISOString())
  }
  return parts.join('\n\n')
}

// When given a list of notes, format a reviewable update without inventing
// recipients, dates or commitments. Preserve already written prose.
function email(input) {
  const text = input.trim().replace(/\r\n?/g, '\n')
  const lines = text.split('\n').map(line => line.trim()).filter(Boolean)
  if (lines.length < 2 || !lines.every(line => /^[-*•+]\s+\S/.test(line))) return text
  return ['Hi,', 'A quick update for you.', lines.map(line => '• ' + line.slice(1).trim()).join('\n'),
    'Thanks!'].join('\n\n')
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  let input = ''
  for await (const chunk of process.stdin.setEncoding('utf8')) {
    input += chunk
    if (input.length > 3_000_000) throw new Error('Input too large.')
  }
  const request = JSON.parse(input)
  const text = request.kind === 'email' ? email(request.notes[0]) : brief(request)
  process.stdout.write(JSON.stringify({ jobID: request.jobID, botID: request.botID, text }))
}

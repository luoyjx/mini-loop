// A one-shot, read-only specialist. It sees just the explicitly selected
// evidence snapshot over stdin. It has no connection to the Router or MCP.
import { setTimeout as wait } from 'node:timers/promises'

const specialists = {
  release(sources) {
    const risk = sources.some(source => /failed|blocker/i.test(source.excerpt))
    return [
      risk ? 'Hold the launch announcement.' : 'Confirm release readiness.',
      risk ? 'Ask Priya for a passing checkout test and QA verification. Give Alex a status update before noon PT.'
        : 'Verify the latest checks with the release owner before announcing a date.'
    ]
  },
  renewals() {
    return ['Renewal terms for finance', 'Confirm the start date, monthly fee and tax treatment against the signed order before replying.']
  },
  meetings() {
    return ['Board meeting prep', 'Use the revised calendar invite. Ask Sam to walk through the forecast after the demo.']
  },
  reviews() {
    return ['Review readiness', 'Wait for the required security sign-off before merging, even with green checks.']
  }
}

let input = ''
for await (const chunk of process.stdin.setEncoding('utf8')) input += chunk
const { id, task, sources } = JSON.parse(input)
if (!Object.hasOwn(specialists, task) || !sources.length) throw new Error('Unknown task or missing evidence')
await wait(Number(process.argv[2]))
const [headline, next] = specialists[task](sources)
const evidence = sources.map(({ title, stamp, excerpt }) => '• ' + title + ' (' + stamp + ') — ' + excerpt)
const report = [headline, ...evidence, next].join('\n')
process.stdout.write(JSON.stringify({ id, report }))

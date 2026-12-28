/*
 * Did the parts of the end-to-end run, between them, run every test exactly once?
 *
 * `.github/workflows/e2e.yml` gives the browser tests to several machines, and each one
 * leaves two of Playwright's JSON reports: `ran.json`, what it ran, and `whole.json`, every
 * test there is. A test that no machine was given would otherwise simply be missing, with
 * every check green.
 *
 *   node scripts/e2e-parts.mjs <directory with one directory per part>
 */
import { readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'

/** Every test in a report, as one line a person can find it by, and how it ended. */
export function testsIn(report) {
  const found = []
  const walk = (suite, above) => {
    for (const spec of suite.specs ?? []) {
      for (const test of spec.tests) {
        const name = [`[${test.projectName}] ${spec.file}:${spec.line}`, ...above, spec.title].join(' › ')
        found.push({ name, status: test.status })
      }
    }
    for (const inner of suite.suites ?? []) walk(inner, [...above, inner.title])
  }
  for (const file of report.suites) walk(file, [])
  return found
}

/** What is wrong with the parts, one line each. Nothing wrong is an empty list. */
export function wrongWith(parts) {
  const wrong = []
  const whole = new Set(parts.flatMap(part => testsIn(part.whole).map(test => test.name)))
  if (whole.size === 0) wrong.push('no part says which tests there are')

  const times = new Map([...whole].map(name => [name, 0]))
  for (const { ran } of parts) {
    for (const { name } of testsIn(ran)) times.set(name, (times.get(name) ?? 0) + 1)
  }
  for (const [name, count] of times) {
    if (!whole.has(name)) wrong.push(`ran, and is not in the list: ${name}`)
    else if (count === 0) wrong.push(`no part ran it: ${name}`)
    else if (count > 1) wrong.push(`${count} parts ran it: ${name}`)
  }
  return wrong
}

if (process.argv[1] === import.meta.filename) {
  const directory = process.argv[2]
  const read = (part, file) => JSON.parse(readFileSync(join(directory, part, file), 'utf8'))
  const parts = readdirSync(directory).map(part => ({ ran: read(part, 'ran.json'), whole: read(part, 'whole.json') }))
  const wrong = wrongWith(parts)
  for (const line of wrong) console.log(`::error::${line}`)
  if (wrong.length > 0) process.exit(1)
  const ended = parts.flatMap(part => testsIn(part.ran))
  const skipped = ended.filter(test => test.status === 'skipped').length
  console.log(`${ended.length} browser tests in ${parts.length} parts: every one ran once, ${skipped} skipped.`)
}

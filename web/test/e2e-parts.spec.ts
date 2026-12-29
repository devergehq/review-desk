import { describe, expect, it } from 'vitest'

import { testsIn, wrongWith } from '../scripts/e2e-parts.mjs'

/* Playwright's own shape: a suite for each file, one for each `describe`, then the tests. */
const report = (...tests: Array<[project: string, file: string, line: number, title: string]>) => ({
  suites: tests.map(([projectName, file, line, title]) => ({
    title: file,
    specs: [],
    suites: [{ title: 'a group', specs: [{ file, line, title, tests: [{ projectName, status: 'expected' }] }] }],
  })),
})

const first = ['desk', 'shell.spec.ts', 3, 'the sidebar'] as const
const second = ['desk', 'sign-in.spec.ts', 9, 'a link'] as const
const inSafari = ['safari', 'sign-in.spec.ts', 9, 'a link'] as const
const whole = report([...first], [...second], [...inSafari])

describe('the parts of an end-to-end run', () => {
  it('names a test by its browser, its file and every title above it', () => {
    expect(testsIn(report([...first]))).toEqual([
      { name: '[desk] shell.spec.ts:3 › a group › the sidebar', status: 'expected' },
    ])
  })

  it('is content when every test ran in one part', () => {
    expect(wrongWith([
      { ran: report([...first], [...second]), whole },
      { ran: report([...inSafari]), whole },
    ])).toEqual([])
  })

  it('names a test that no part ran, also when the other browser ran it', () => {
    expect(wrongWith([{ ran: report([...first], [...second]), whole }]))
      .toEqual(['no part ran it: [safari] sign-in.spec.ts:9 › a group › a link'])
  })

  it('names a test that two parts ran', () => {
    expect(wrongWith([
      { ran: report([...first], [...second], [...inSafari]), whole },
      { ran: report([...first]), whole },
    ])).toEqual(['2 parts ran it: [desk] shell.spec.ts:3 › a group › the sidebar'])
  })

  it('does not pass when there is nothing to compare with', () => {
    expect(wrongWith([])).toEqual(['no part says which tests there are'])
    expect(wrongWith([{ ran: report([...first]), whole: report() }]))
      .toContain('ran, and is not in the list: [desk] shell.spec.ts:3 › a group › the sidebar')
  })
})

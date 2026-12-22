import { describe, expect, it } from 'vitest'

import sample from '../app/data/evidence.json'
import {
  RECORD_LINES,
  citesScreenshot,
  findingOrigins,
  findingProof,
  namedRunFindings,
} from '../app/utils/evidenceFinding'
import { basisOf, reproducedLine } from '../app/utils/findings'

import type { EvidenceDocument, Finding } from '../app/types/desk'

const document = sample as unknown as EvidenceDocument

/** A run shaped as the real BAKE-1971 one is, cut to what these rules read. */
interface Loose {
  evidence: Record<string, unknown>[]
  matrix: Record<string, unknown>[]
  findings: Record<string, unknown>[]
  acceptance: Record<string, unknown>[]
  requirements: Record<string, unknown>[]
  trace_notes: Record<string, unknown>[]
}

const real: Loose = {
  evidence: [
    { id: 'E-87', kind: 'screenshot', run: 3, caption: 'The table on load', file: 'shots/r3-f1-01.png', shot: 'viewport' },
    { id: 'E-105', kind: 'screenshot', run: 3, caption: 'Confirm withdraw', observed: 'Toast: «The client has been notified.»', file: 'shots/r3-f4-withdraw-03.png', shot: 'viewport' },
    { id: 'E-106', kind: 'screenshot', run: 3, caption: 'The toast', file: 'shots/r3-f4-withdraw-03-c2.png', shot: 'element' },
    { id: 'E-117', kind: 'http', run: 3, caption: 'GET client-list → 404', http: { method: 'GET', url: 'https://pb.test/client-list', status: 404, response: { body: { lines: Array.from({ length: 30 }, (_, at) => at) } } } },
    { id: 'E-120', kind: 'video', run: 3, caption: 'The withdraw', file: 'videos/f4.webm' },
  ],
  matrix: [
    { id: 'M-2', status: 'not_met', work: 'The table', ticket: ['T2'], evidence: ['E-87'] },
    { id: 'M-10', status: 'not_met', work: 'Withdraw asks first', ticket: ['T9'], original: ['FR-R19'], evidence: ['E-87', 'E-105'] },
    { id: 'M-11', status: 'diverges', work: 'The toast', ticket: ['T10'], evidence: ['E-106'] },
    { id: 'M-14', status: 'met', work: 'Archived', ticket: ['T12'], evidence: ['E-87'] },
  ],
  findings: [
    { id: 'F1', matrix: ['M-11', 'M-10'], evidence: ['E-105', 'E-106'] },
    { id: 'F3', matrix: ['M-2'], evidence: ['E-87'] },
  ],
  acceptance: [
    { id: 'AC-3', text: 'Withdraw appears only while pending', status: 'met', requirements: ['T9'] },
    { id: 'AC-6', text: 'Withdrawing notifies the client', status: 'not_met', requirements: ['T10'] },
    { id: 'AC-2', text: 'The table pages', status: 'not_met', requirements: ['T2'] },
  ],
  requirements: [{ id: 'FR-R19', layer: 'original' }, { id: 'T9', layer: 'ticket' }],
  trace_notes: [
    { kind: 'mistranslated', text: 'The ticket offers Withdraw when pending', requirements: ['FR-R19', 'T9'] },
    { kind: 'consistent', text: 'Fine', requirements: ['T10'] },
  ],
}
const run = real as unknown as EvidenceDocument

function finding(over: Partial<Finding>): Finding {
  return { seq: 1, key: 'F1', verification: 'unknown', evidence_ids: [], ...over } as Finding
}

describe('what a finding cites, drawn (DEV-1553, S22 and S22b)', () => {
  it('draws a cited screenshot as a picture, with the line the run wrote about it', () => {
    const proof = findingProof(run, ['E-105', 'E-106'])
    expect(proof.shots.map(shot => shot.id)).toEqual(['E-105', 'E-106'])
    expect(proof.shots[0]).toMatchObject({ path: 'shots/r3-f4-withdraw-03.png', closeUp: false, run: 3 })
    expect(proof.shots[0]!.observed).toContain('notified')
    expect(proof.shots[1]!.closeUp).toBe(true)
    expect(proof.records).toEqual([])
  })

  it('draws a finding citing only a query or a log as those records, and no picture', () => {
    const proof = findingProof(document, ['E-25', 'E-32'])
    expect(proof.shots).toEqual([])
    const [db, log] = proof.records
    expect(db).toMatchObject({ id: 'E-25', kind: 'db' })
    expect(db!.table!.columns).toEqual(['id', 'code', 'pct', 'at'])
    expect(db!.table!.rows[0]).toEqual(['1', 'SAVE10', '10', '2026-12-16T02:49:22.452Z'])
    expect(db!.label).toContain('discount_redemptions')
    expect(log).toMatchObject({ id: 'E-32', kind: 'log', label: 'log · larder stdout' })
    expect(log!.lines).toContain('2026-12-16T02:49:26.564Z rate limited')
  })

  it('draws a request as its line and the head of its body, and counts what it cut', () => {
    const [http] = findingProof(run, ['E-117']).records
    expect(http!.lines[0]).toBe('GET https://pb.test/client-list → 404')
    expect(http!.lines).toHaveLength(RECORD_LINES)
    expect(http!.cut).toBeGreaterThan(0)
  })

  it('keeps an id the run does not hold, and a recording, as ids', () => {
    expect(findingProof(run, ['E-120', 'E-999']).others).toEqual([
      { id: 'E-120', kind: 'video' },
      { id: 'E-999', kind: null },
    ])
  })

  it('marks a finding in the list only when it cites a screenshot', () => {
    expect(citesScreenshot(run, ['E-117', 'E-106'])).toBe(true)
    expect(citesScreenshot(run, ['E-117'])).toBe(false)
    expect(citesScreenshot(run, [])).toBe(false)
    expect(citesScreenshot(null, ['E-106'])).toBe(false)
  })
})

describe('where a finding comes from', () => {
  it('takes its rows from the run finding that shares its ids, then their criteria and drifts', () => {
    const origins = findingOrigins(run, ['E-105', 'E-106'])
    expect(origins.map(origin => `${origin.kind} ${origin.id} ${origin.says}`)).toEqual([
      'row M-10 no',
      'row M-11 differs',
      'criterion AC-3 yes',
      'criterion AC-6 no',
      'drift FR-R19 → T9 Mistranslated',
    ])
  })

  /*
   * E-87 is the table on load, which three rows cite. Through a run finding it reaches that
   * finding's rows only; with no run finding, only the rows that share the most ids.
   */
  it('does not tie a finding to every row that cites a common screen', () => {
    expect(findingOrigins(run, ['E-87']).filter(origin => origin.kind === 'row').map(origin => origin.id))
      .toEqual(['M-2'])
    const loose = { ...real, findings: [] } as unknown as EvidenceDocument
    expect(findingOrigins(loose, ['E-87', 'E-105']).filter(origin => origin.kind === 'row').map(origin => origin.id))
      .toEqual(['M-10'])
  })

  /*
   * review-craft (Locus 1f46158) names the run finding a finding restates: `run F-3`. That
   * wins over overlap: E-105 alone would reach F1's rows, but the finding says it is F3.
   */
  it('takes the rows of a run finding it names, before any overlap of ids', () => {
    const rows = (words: string, ids: string[]) =>
      findingOrigins(run, ids, words).filter(origin => origin.kind === 'row').map(origin => origin.id)
    expect(rows('Restates run F-3: the table does not page.', ['E-105'])).toEqual(['M-2'])
    expect(rows('as run F3 found', [])).toEqual(['M-2'])
    expect(rows('nothing named', ['E-105'])).toEqual(['M-10', 'M-11'])
    expect(rows('run F-9 is not in this run', ['E-105'])).toEqual(['M-10', 'M-11'])
  })

  it('reads every run finding a finding names, with or without the hyphen', () => {
    expect(namedRunFindings('Restates run F-3 and Run F12; not "F4" alone.')).toEqual([3, 12])
    expect(namedRunFindings(null)).toEqual([])
  })

  it('says nothing for a finding that cites nothing', () => {
    expect(findingOrigins(run, [])).toEqual([])
  })
})

describe('a finding that cites the run ran', () => {
  it('reads Ran whatever its verification says', () => {
    expect(basisOf(finding({ verification: 'read_not_run', evidence_ids: ['E-12'] }))).toBe('Ran')
    expect(basisOf(finding({ verification: 'read_not_run' }))).toBe('Read')
    expect(basisOf(finding({ verification: 'unknown' }))).toBeNull()
  })

  it('is counted as reproduced under the headline', () => {
    expect(reproducedLine([finding({ evidence_ids: ['E-12'] })])).toBe('It was reproduced by running something.')
  })
})

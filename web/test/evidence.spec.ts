import { describe, expect, it } from 'vitest'

import sample from '../app/data/evidence.json'
import { citedIds, evidenceAnswer, evidenceBand, evidenceHref, staleBanner } from '../app/utils/evidence'
import { fiveQuestions } from '../app/utils/overview'
import { loadSource } from '../app/data/sample'

import type { EvidenceDocument, ReviewDetail, ReviewEvidence } from '../app/types/desk'

/** The synthetic run's row, as the server counts it (DEV-1549). */
const RUN: ReviewEvidence = {
  review_id: 41,
  run: 2,
  head_sha: '9cf7e93',
  scope: 'surgical',
  decision: 'ready_with_fixes',
  headline: 'Lower-case codes now work; the expired-code message and the loyalty line are still open.',
  criteria_total: 4,
  criteria_met: 4,
  drifts: 4,
  evidence_total: 48,
  rows_total: 9,
  rows_met: 7,
  rows_not_run: 0,
  open_blockers: 0,
  artifact_url: 'https://claude.ai/artifact/example',
  schema: 'evidence-run/v1',
  put_at: '2026-12-18T09:20:00Z',
  stale: false,
  stale_rows: [],
  stale_flows: [],
  stale_files: [],
}
const DOCUMENT = sample as unknown as EvidenceDocument

describe('the evidence band', () => {
  it('is not drawn for a review with no run', () => {
    expect(evidenceBand(null, [])).toBeNull()
    expect(evidenceBand(undefined, [])).toBeNull()
    expect(staleBanner(null, 'abc1234')).toBeNull()
    expect(evidenceAnswer(null)).toBeNull()
  })

  it('draws the four figures from the row before the document arrives', () => {
    const band = evidenceBand(RUN, [])!
    expect(band.heading).toBe('From the evidence run · run 2 · read at 9cf7e93')
    expect(band.cells.map(cell => `${cell.figure} ${cell.label}`)).toEqual([
      '4 of 4 ticket criteria met',
      '4 drifts from the spec',
      '48 evidence items',
      '0 not run',
    ])
    expect(band.cells.every(cell => cell.sub === undefined)).toBe(true)
    expect(band.footnote).toBeNull()
    expect(band.page).toBe('https://claude.ai/artifact/example')
  })

  it('adds each figure\'s second line from the document, counting only what it holds', () => {
    const band = evidenceBand(RUN, [], DOCUMENT)!
    const kinds = (DOCUMENT as { evidence: { kind: string }[] }).evidence
    const shots = kinds.filter(item => item.kind === 'screenshot').length
    expect(band.cells[2]!.sub).toContain(`${shots} screenshot`)
    // Every drift is counted under its kind, and `consistent` is not a drift.
    const notes = (DOCUMENT as { trace_notes: { kind: string }[] }).trace_notes
    const drifts = notes.filter(note => note.kind !== 'consistent').length
    const subCount = band.cells[1]!.sub!.split(' · ').reduce((sum, part) => sum + Number(part.split(' ')[0]), 0)
    expect(subCount).toBe(drifts)
    expect(band.footnote).toMatch(/stub|fixture|nothing stubbed/)
  })

  it('lists each cited id once, first citation first, and links it to the page', () => {
    expect(citedIds([{ evidence_ids: ['E-12', 'E-3'] }, { evidence_ids: ['E-3', 'E-1'] }, {}])).toEqual(['E-12', 'E-3', 'E-1'])
    expect(evidenceHref('https://claude.ai/artifact/x', 'E-12')).toBe('https://claude.ai/artifact/x#E-12')
    expect(evidenceHref(null, 'E-12')).toBeNull()
  })
})

describe('a stale run', () => {
  const STALE: ReviewEvidence = { ...RUN, stale: true, stale_rows: ['M-3', 'M-4', 'M-7', 'M-8', 'M-9'], stale_flows: ['f2-refusals', 'f3-loyalty-stub'], stale_files: ['app/codes.mjs'] }

  it('names the commit, the files, the flows, and what a re-run repeats', () => {
    const banner = staleBanner(STALE, 'a41c9e2ffff')!
    expect(banner.says).toBe(
      'The run drove 9cf7e93. Since then a41c9e2 changed app/codes.mjs, so the rows that rest on what changed are no longer proof of this head.',
    )
    expect(banner.rerun).toBe('A re-run repeats only what moved and what is still open: 5 rows and 2 flows (f2-refusals, f3-loyalty-stub). 4 rows carry over.')
    expect(evidenceBand(STALE, [])!.heading).toMatch(/· stale$/)
  })

  it('says the files are not known rather than that none changed', () => {
    const banner = staleBanner({ ...STALE, stale_files: null, stale_flows: [], stale_rows: ['M-8', 'M-9'] }, 'a41c9e2')!
    expect(banner.says).toContain('which files changed is not recorded')
    expect(banner.rerun).toBe('A re-run repeats only what moved and what is still open: 2 rows. 7 rows carry over.')
  })

  it('answers the question as of the run, not of the head', () => {
    expect(evidenceAnswer(STALE)).toBe('4 of 4 ticket criteria seen working · Ready with fixes. As run at 9cf7e93, before the last push.')
  })
})

describe('What you\'d be asked', () => {
  const reviews = loadSource().reviews as ReviewDetail[]
  const withRun = reviews.find(review => review.evidence)!
  const without = reviews.find(review => !review.evidence)!

  it('asks whether it works only when the review has a run, and links to the ticket band', () => {
    const asked = fiveQuestions(withRun)
    expect(asked).toHaveLength(6)
    const works = asked.find(question => question.asks === 'Does it work when you run it?')!
    expect(works.link?.to).toMatch(/understanding#ticket-against-what-was-built$/)
    expect(asked.indexOf(works)).toBe(2)
    expect(fiveQuestions(without)).toHaveLength(5)
    expect(fiveQuestions(without).some(question => question.asks.startsWith('Does it work'))).toBe(false)
  })
})

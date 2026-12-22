import { describe, expect, it } from 'vitest'

import sample from '../app/data/evidence.json'
import {
  flowCards,
  proofByPosition,
  proofForCriteria,
  proofOf,
  runAcceptance,
  runNotVerified,
  specDrifts,
  standingItems,
} from '../app/utils/evidenceCase'
import { CASE_BANDS, bandLabel, caseBands } from '../app/utils/theCase'

import type { EvidenceDocument } from '../app/types/desk'
import type { RunAcceptance } from '../app/utils/evidenceCase'

/** The fields these tests change, loosely: a test sets what the schema would refuse. */
interface Item { id: string, kind: string, flow?: string, run: number, step?: number, attempt?: number, caption: string }
interface Loose {
  acceptance: RunAcceptance[]
  matrix: { id: string, status: string, blocked_by?: string | null, evidence?: string[] }[]
  evidence: Item[]
  flows: { id: string, title: string, run: number, video?: string }[]
  requirements: { id: string, layer: string }[]
  trace_notes: { kind: string, requirements?: string[], text: string, evidence?: string[] }[]
  plan: { not_run: { item: string, why: string }[] }
}

/** The synthetic run (Locus `examples/`), copied so each test can change its own. */
const fresh = () => structuredClone(sample) as unknown as Loose
const doc = (value: Loose) => value as unknown as EvidenceDocument

describe('Ticket against what was built: proof', () => {
  it('gives each criterion its evidence ids, each once', () => {
    const run = doc(fresh())
    expect(runAcceptance(run).map(criterion => proofOf(run, criterion).ids)).toEqual([
      ['E-5', 'E-4'], ['E-7', 'E-6'], ['E-17', 'E-18'], ['E-30'],
    ])
  })

  it('gives a not-run criterion no ids, so it reads not run', () => {
    const run = fresh()
    run.acceptance[3]!.status = 'not_run'
    expect(proofOf(doc(run), run.acceptance[3]!).ids).toEqual([])
  })

  it('says what an open criterion waits on, by the ticket\'s ids or the spec\'s', () => {
    const run = fresh()
    run.acceptance[0]!.status = 'not_met'
    run.matrix[0]!.status = 'not_met'
    run.matrix[0]!.blocked_by = 'BAKE-1970'
    run.acceptance[1]!.status = 'not_met'
    run.acceptance[1]!.requirements = ['CHK-7']
    expect(proofOf(doc(run), run.acceptance[0]!).waitsOn).toEqual(['BAKE-1970'])
    expect(proofOf(doc(run), run.acceptance[1]!).waitsOn).toEqual(['BAKE-1970'])
  })

  it('says nothing waits for a met criterion', () => {
    const run = fresh()
    run.matrix[0]!.status = 'not_met'
    run.matrix[0]!.blocked_by = 'BAKE-1970'
    expect(proofOf(doc(run), run.acceptance[0]!).waitsOn).toEqual([])
  })

  it('matches recorded criteria by position only when the two lists are the same length', () => {
    const run = doc(fresh())
    const four = [4, 2, 1, 3].map(position => ({ position }))
    expect(proofByPosition(four, run).get(3)?.id).toBe('AC-3')
    expect(proofByPosition(four.slice(0, 3), run).size).toBe(0)
    expect(proofByPosition(four, null).size).toBe(0)
  })
})

describe('Matching a recorded criterion by the run\'s id', () => {
  it('matches a criterion that names AC-n to that one, whatever its position or the list\'s length', () => {
    const run = doc(fresh())
    const recorded = [
      { position: 1, text: 'AC-3: the loyalty line shows', note: null },
      { position: 2, text: 'Codes are case-insensitive', note: 'Run calls this AC-1' },
    ]
    const proofs = proofForCriteria(recorded, run)
    expect(proofs.get(1)?.id).toBe('AC-3')
    expect(proofs.get(2)?.id).toBe('AC-1')
  })

  it('falls back to position for a criterion that names none, when the lengths agree', () => {
    const run = doc(fresh())
    const recorded = [1, 2, 3, 4].map(position => ({ position, text: `criterion ${position}`, note: null }))
    recorded[0]!.text = 'names AC-4'
    const proofs = proofForCriteria(recorded, run)
    expect(proofs.get(1)?.id).toBe('AC-4')
    expect(proofs.get(2)?.id).toBe('AC-2')
  })

  it('matches nothing when no id is named and the lengths differ', () => {
    const proofs = proofForCriteria([{ position: 1, text: 'one', note: null }], doc(fresh()))
    expect(proofs.size).toBe(0)
  })

  it('ignores an id the run does not hold', () => {
    const proofs = proofForCriteria([{ position: 1, text: 'AC-99', note: null }], doc(fresh()))
    expect(proofs.size).toBe(0)
  })
})

describe('Workflows, as driven', () => {
  it('draws one card per flow, in the run\'s order', () => {
    expect(flowCards(doc(fresh())).map(card => card.id))
      .toEqual(['f1-apply-code', 'f2-refusals', 'f3-loyalty-stub', 'f4-api'])
  })

  it('draws one thumbnail per step screenshot of the flow\'s last run', () => {
    const run = fresh()
    const card = flowCards(doc(run)).find(one => one.id === 'f1-apply-code')!
    const expected = run.evidence
      .filter((item: Item) => item.flow === 'f1-apply-code' && item.run === 1 && item.kind === 'screenshot')
      .map((item: Item) => item.id)
    expect(card.shots.map(shot => shot.id)).toEqual(expected)
    expect(card.shots.every(shot => shot.path)).toBe(true)
  })

  it('draws only the last attempt when the run records attempts', () => {
    const run = fresh()
    const ofFlow = run.evidence.filter((item: Item) => item.flow === 'f1-apply-code' && item.kind === 'screenshot')
    ofFlow[0]!.attempt = 2
    const items = standingItems(doc(run), run.flows[0]!)
    expect(items.map((item: Item) => item.id)).toEqual([ofFlow[0]!.id])
  })

  it('reads an older document by its recordings: what came after the previous one', () => {
    const run = fresh()
    const flow = { id: 'fx', title: 'x', run: 1, video: 'E-6' }
    run.evidence = [
      { id: 'E-1', kind: 'screenshot', flow: 'fx', run: 1, step: 1, caption: 'first try' },
      { id: 'E-2', kind: 'video', flow: 'fx', run: 1, caption: 'first try' },
      { id: 'E-3', kind: 'screenshot', flow: 'fx', run: 1, step: 1, caption: 'retry' },
      { id: 'E-4', kind: 'screenshot', flow: 'other', run: 1, step: 1, caption: 'other' },
      { id: 'E-5', kind: 'screenshot', flow: 'fx', run: 1, step: 2, caption: 'retry' },
      { id: 'E-6', kind: 'video', flow: 'fx', run: 1, caption: 'retry' },
      { id: 'E-7', kind: 'screenshot', flow: 'fx', run: 1, step: 1, caption: 'stopped' },
    ]
    expect(standingItems(doc(run), flow).map((item: Item) => item.id)).toEqual(['E-3', 'E-5', 'E-6'])
  })

  it('washes a flow with a not-met row and outlines the last screen that row cites', () => {
    const run = fresh()
    const shots = run.evidence
      .filter((item: Item) => item.flow === 'f1-apply-code' && item.run === 1 && item.kind === 'screenshot')
      .map((item: Item) => item.id)
    run.matrix[0]!.status = 'not_met'
    run.matrix[0]!.evidence = [shots[0], shots[1]]
    const card = flowCards(doc(run)).find(one => one.id === 'f1-apply-code')!
    expect(card.status).toBe('not_met')
    expect(card.says).toBe('not met')
    expect(card.shots.filter(shot => shot.failing).map(shot => shot.id)).toEqual([shots[1]])
  })

  it('outlines nothing on a flow that is met', () => {
    const card = flowCards(doc(fresh())).find(one => one.id === 'f1-apply-code')!
    expect(card.status).toBe('met')
    expect(card.shots.some(shot => shot.failing)).toBe(false)
  })

  it('names the criteria a flow\'s screens prove', () => {
    const card = flowCards(doc(fresh())).find(one => one.id === 'f1-apply-code')!
    expect(card.criteria).toEqual(['AC-1', 'AC-2'])
  })
})

describe('Spec against ticket', () => {
  it('draws one row per drift and none for a consistent note', () => {
    const drifts = specDrifts(doc(fresh()))
    expect(drifts.map(drift => drift.kind)).toEqual(['dropped', 'mistranslated', 'ticket_only', 'beyond_ticket'])
    expect(drifts.map(drift => drift.says)).toEqual(['Dropped', 'Mistranslated', 'Ticket only', 'Beyond the ticket'])
  })

  it('reads the spec\'s ids on the left and the ticket\'s on the right', () => {
    const run = fresh()
    run.requirements = [{ id: 'FR-1', layer: 'original' }, { id: 'T1', layer: 'ticket' }]
    run.trace_notes = [
      { kind: 'mistranslated', requirements: ['T1', 'FR-1'], text: 'a' },
      { kind: 'dropped', requirements: ['FR-1'], text: 'b' },
    ]
    expect(specDrifts(doc(run)).map(drift => drift.joins)).toEqual(['FR-1 → T1', 'FR-1 → —'])
  })
})

describe('Spec against ticket: what shows a drift', () => {
  it('carries a note\'s evidence ids, each once, and none when it names none', () => {
    const run = fresh()
    run.trace_notes = [
      { kind: 'dropped', text: 'a', evidence: ['E-3', 'E-3', 'E-5'] },
      { kind: 'mistranslated', text: 'b' },
    ]
    expect(specDrifts(doc(run)).map(drift => drift.ids)).toEqual([['E-3', 'E-5'], []])
  })
})

describe('Not verified, from the run', () => {
  it('lists not-run criteria, then not-run rows, then the plan\'s lines', () => {
    const run = fresh()
    run.acceptance[3]!.status = 'not_run'
    run.matrix[2]!.status = 'not_run'
    const lines = runNotVerified(doc(run))
    expect(lines.slice(0, 2).map(line => line.id)).toEqual(['AC-4', 'M-3'])
    expect(lines.slice(2).map(line => line.title)).toEqual(run.plan.not_run.map((line: { item: string }) => line.item))
  })
})

describe('The bands the tab names', () => {
  it('adds the run\'s two bands after the ticket\'s, only when there is a run', () => {
    expect(caseBands(false)).toBe(CASE_BANDS)
    expect(caseBands(true).map(band => band.id)).toEqual([
      'what-was-wrong', 'ticket-against-what-was-built', 'workflows-as-driven', 'spec-against-ticket',
      'what-was-chosen', 'what-was-built', 'not-verified',
    ])
    expect(bandLabel('workflows-as-driven')).toBe('Workflows, as driven')
  })
})

describe('A thumbnail\'s file', () => {
  it('is the thumbnail, except for a close-up, which draws its own file', () => {
    const run = fresh() as Loose & { evidence: (Item & { file?: string, thumb?: string, shot?: string })[] }
    const shots = run.evidence.filter(item => item.flow === 'f1-apply-code' && item.kind === 'screenshot')
    shots[0]!.file = 'shots/a.png'
    shots[0]!.thumb = 'thumbs/a.jpg'
    shots[1]!.file = 'shots/b.png'
    shots[1]!.thumb = 'thumbs/b.jpg'
    shots[1]!.shot = 'element'
    const card = flowCards(doc(run)).find(one => one.id === 'f1-apply-code')!
    expect(card.shots.slice(0, 2).map(shot => [shot.path, shot.closeUp])).toEqual([
      ['thumbs/a.jpg', false],
      ['shots/b.png', true],
    ])
  })
})

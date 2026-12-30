/**
 * **What a review's evidence run adds to Understanding** — DEV-1552, S21.
 *
 * Four things, each read from the run's document (`GET /reviews/{id}/evidence/{run}`) and
 * none of them written by Review Desk: the proof for each ticket criterion, every flow the
 * run drove as a strip of its screens, what the ticket dropped or added against the spec, and
 * what the run did not reach. A review with no run draws none of it. See
 * `docs/evidence-runs.md`, "What the dashboard draws".
 */

import { pictureFile } from '~/utils/evidence'
import type { AcceptanceCriterion, EvidenceDocument } from '~/types/desk'

/* ----------------------------------- The document's shapes ------------------------------- */

/** The fields of the document these rules read. The vendored schema is the whole shape. */
export interface RunAcceptance {
  id: string
  text: string
  status: string
  source?: string
  requirements?: string[]
  evidence?: string[]
  note?: string
}

interface RunRow {
  id: string
  status: string
  work?: string
  ticket?: string[]
  original?: string[]
  flows?: string[]
  evidence?: string[]
  blocked_by?: string | null
}

interface RunFlow {
  id: string
  label?: string
  title: string
  actor?: string
  run: number
  video?: string
}

interface RunItem {
  id: string
  kind: string
  flow?: string
  step?: number
  run: number
  attempt?: number
  caption: string
  file?: string
  thumb?: string
  shot?: string
  target?: string
}

interface RunFinding {
  id: string
  status?: string
  matrix?: string[]
}

function listOf<T>(document: EvidenceDocument | null | undefined, key: string): T[] {
  const value = (document as Record<string, unknown> | null | undefined)?.[key]
  return Array.isArray(value) ? (value as T[]) : []
}

/** `E-12` → 12, for ordering: ids are numbered in the order the run took them. */
const numberOf = (id: string) => Number(id.replace(/^\D+/, '')) || 0

/** A status, in the words *Observed* uses. */
export const RUN_STATUS_WORDS: Record<string, string> = {
  met: 'yes',
  partial: 'partly',
  not_met: 'no',
  diverges: 'differs',
  outside: 'not in this PR',
  not_run: 'not run',
}

/** The mark a status draws with: the three inks *Observed* already has, and *not run*. */
export function runStatusMark(status: string): 'met' | 'not_met' | 'not_in_this_pr' | 'not_run' {
  if (status === 'met') return 'met'
  if (status === 'not_run') return 'not_run'
  if (status === 'outside') return 'not_in_this_pr'
  return 'not_met'
}

/* ------------------------------ Ticket against what was built ---------------------------- */

/**
 * What the run says of one criterion: its proof, and what it waits on — the `blocked_by` of
 * every open row that answers to one of the criterion's requirements, by the ticket's ids or
 * the spec's. The status stays what it is: a criterion that waits is still not met.
 */
export interface CriterionProof {
  /** The run's own id for the criterion, `AC-1`. */
  id: string
  status: string
  /** The evidence ids that prove it. Empty reads *not run* when the run did not reach it. */
  ids: string[]
  /** Work outside this change that a row behind it waits on, each named once. */
  waitsOn: string[]
}

export function proofOf(document: EvidenceDocument | null | undefined, criterion: RunAcceptance): CriterionProof {
  const asked = new Set(criterion.requirements ?? [])
  const waitsOn = new Set<string>()
  /* A met criterion waits on nothing, whatever a row beside it still does. */
  if (criterion.status !== 'met') {
    for (const row of listOf<RunRow>(document, 'matrix')) {
      if (!row.blocked_by || row.status === 'met') continue
      if ([...(row.ticket ?? []), ...(row.original ?? [])].some(id => asked.has(id))) waitsOn.add(row.blocked_by)
    }
  }
  return {
    id: criterion.id,
    status: criterion.status,
    ids: criterion.status === 'not_run' ? [] : [...new Set(criterion.evidence ?? [])],
    waitsOn: [...waitsOn],
  }
}

/** The run's criteria, in its order. */
export function runAcceptance(document: EvidenceDocument | null | undefined): RunAcceptance[] {
  return listOf<RunAcceptance>(document, 'acceptance')
}

/** The run's criterion id a recorded criterion names, `AC-3`, in its text or its note. */
function namedAcceptance(criterion: Pick<AcceptanceCriterion, 'text' | 'note'>): string | null {
  return `${criterion.text ?? ''} ${criterion.note ?? ''}`.match(/\bAC-\d+\b/)?.[0] ?? null
}

/**
 * **The proof for each criterion the review recorded**: by the run's id where the criterion
 * names one, else by position.
 *
 * Review-craft has the reviewer name a ticket criterion by the run's id (`AC-3`; Locus
 * `7f28f87`, lenses L7), and a criterion that does is matched to that one. A review written
 * before that rule names none, and the review and the run each copy the ticket's criteria in
 * the ticket's order: so such a criterion is matched to the run's at the same position, and
 * only when the two lists are the same length. Lists of different lengths are two readings
 * of the ticket, and matching them would put one criterion's proof beside another — so a
 * criterion neither rule matches reads *—*.
 */
export function proofForCriteria(
  criteria: readonly Pick<AcceptanceCriterion, 'position' | 'text' | 'note'>[],
  document: EvidenceDocument | null | undefined,
): Map<number, CriterionProof> {
  const run = runAcceptance(document)
  const byId = new Map(run.map(criterion => [criterion.id, criterion]))
  const proofs = proofByPosition(criteria, document)
  for (const criterion of criteria) {
    const named = byId.get(namedAcceptance(criterion) ?? '')
    if (named) proofs.set(criterion.position, proofOf(document, named))
  }
  return proofs
}

/** The position fallback of `proofForCriteria`: same-length lists only. */
export function proofByPosition(
  criteria: readonly Pick<AcceptanceCriterion, 'position'>[],
  document: EvidenceDocument | null | undefined,
): Map<number, CriterionProof> {
  const run = runAcceptance(document)
  const proofs = new Map<number, CriterionProof>()
  if (!run.length || run.length !== criteria.length) return proofs
  const ordered = [...criteria].sort((one, other) => one.position - other.position)
  ordered.forEach((criterion, index) => proofs.set(criterion.position, proofOf(document, run[index]!)))
  return proofs
}

/* ---------------------------------- Workflows, as driven --------------------------------- */

export interface FlowShot {
  id: string
  step: number | null
  caption: string
  /** The file to draw: the thumbnail when the run made one, except for a close-up. */
  path: string | null
  /** The file that says whether the picture may have changed: see `pictureFile`. */
  original: string | null
  /** A close-up of one element, which is not the screen. */
  closeUp: boolean
  /** The last screen a not-met row of this flow cites: outlined. */
  failing: boolean
}

export interface FlowCard {
  id: string
  label: string
  title: string
  actor: string | null
  /** `met`, `not_met`, `diverges`, `partial` or `not_run`; null when no row rests on it. */
  status: string | null
  /** The status in words: *met*, *not met*, *differs*, *partly met*, *not run*. */
  says: string | null
  /** The criteria its screens prove, `AC-1`. */
  criteria: string[]
  /** The run's open findings on its rows, `F1`. */
  findings: string[]
  shots: FlowShot[]
}

/**
 * The worst status among the rows a flow drove. A row the run did not reach says nothing about
 * a flow it did drive, so *not run* is the flow's only when every row of it is.
 */
const FLOW_STATUS_ORDER = ['not_met', 'diverges', 'partial', 'met', 'not_run']
const FLOW_STATUS_WORDS: Record<string, string> = {
  met: 'met',
  not_met: 'not met',
  diverges: 'differs',
  partial: 'partly met',
  not_run: 'not run',
}

/**
 * **The screenshots a flow's card draws: the last attempt of the flow's last run.**
 *
 * `evidence[]` keeps every run and every attempt. Items of the flow whose `run` is the flow's
 * `run`, and of those the highest `attempt` (absent on a first attempt, from 2 on a retry;
 * Locus `92e6613`). A document written before `attempt` existed is read by its recordings
 * instead: each attempt ends in one and `flow.video` names the one that stands, so the card
 * draws what came after the previous recording of that flow and run, up to the standing one.
 */
export function standingItems(document: EvidenceDocument | null | undefined, flow: RunFlow): RunItem[] {
  const items = listOf<RunItem>(document, 'evidence')
  const ofRun = items.filter(item => item.flow === flow.id && item.run === flow.run)
  const attempted = items.some(item => item.attempt != null)

  if (attempted) {
    const last = Math.max(...ofRun.map(item => item.attempt ?? 1))
    return ofRun.filter(item => (item.attempt ?? 1) === last)
  }

  const standing = flow.video ? numberOf(flow.video) : null
  if (standing == null || !ofRun.some(item => item.id === flow.video)) return ofRun
  const earlier = ofRun
    .filter(item => item.kind === 'video' && numberOf(item.id) < standing)
    .map(item => numberOf(item.id))
  const after = earlier.length ? Math.max(...earlier) : 0
  return ofRun.filter(item => numberOf(item.id) > after && numberOf(item.id) <= standing)
}

/** One card per flow the run drove, in the document's order. */
export function flowCards(document: EvidenceDocument | null | undefined): FlowCard[] {
  const items = listOf<RunItem>(document, 'evidence')
  const flowOf = new Map(items.filter(item => item.flow).map(item => [item.id, item.flow!]))
  const rows = listOf<RunRow>(document, 'matrix')
  const acceptance = runAcceptance(document)
  const findings = listOf<RunFinding>(document, 'findings')

  return listOf<RunFlow>(document, 'flows').map((flow) => {
    const own = rows.filter(row => (row.flows ?? []).includes(flow.id)
      || (row.evidence ?? []).some(id => flowOf.get(id) === flow.id))
    const statuses = own.map(row => row.status).filter(status => FLOW_STATUS_ORDER.includes(status))
    const status = FLOW_STATUS_ORDER.find(candidate => statuses.includes(candidate)) ?? null

    const ofFlow = new Set(items.filter(item => item.flow === flow.id).map(item => item.id))
    const criteria = acceptance
      .filter(criterion => (criterion.evidence ?? []).some(id => ofFlow.has(id)))
      .map(criterion => criterion.id)

    const ownIds = new Set(own.map(row => row.id))
    const open = findings
      .filter(finding => (finding.status ?? 'open') === 'open')
      .filter(finding => (finding.matrix ?? []).some(id => ownIds.has(id)))
      .map(finding => finding.id)

    const screens = standingItems(document, flow)
      .filter(item => item.kind === 'screenshot')
      .sort((one, other) => (one.step ?? 0) - (other.step ?? 0) || numberOf(one.id) - numberOf(other.id))

    const notMetCites = new Set(own.filter(row => row.status === 'not_met').flatMap(row => row.evidence ?? []))
    const failing = status === 'not_met'
      ? [...screens].reverse().find(item => notMetCites.has(item.id))?.id ?? null
      : null

    return {
      id: flow.id,
      label: flow.label ?? flow.id,
      title: flow.title,
      actor: flow.actor ?? null,
      status,
      says: status ? FLOW_STATUS_WORDS[status]! : null,
      criteria,
      findings: open,
      shots: screens.map(item => ({
        id: item.id,
        step: item.step ?? null,
        caption: item.caption,
        /* A close-up is a small crop already, and its thumbnail is that crop shrunk again. */
        path: (item.shot === 'element' ? item.file ?? item.thumb : item.thumb ?? item.file) ?? null,
        original: pictureFile(item),
        closeUp: item.shot === 'element',
        failing: item.id === failing,
      })),
    }
  })
}

/* ------------------------------------- Spec against ticket ------------------------------- */

export interface SpecDrift {
  kind: string
  /** *Dropped*, *Beyond the ticket*, *Mistranslated*, *Decided otherwise*, *Ticket only*. */
  says: string
  /** The spec's ids → the ticket's and the work's; `—` for a side that names none. */
  joins: string
  text: string
  /** What shows the drift on screen, when the run says (`trace_notes[].evidence`, `7f28f87`). */
  ids: string[]
}

const DRIFT_HEADINGS: Record<string, string> = {
  dropped: 'Dropped',
  beyond_ticket: 'Beyond the ticket',
  mistranslated: 'Mistranslated',
  decided_otherwise: 'Decided otherwise',
  ticket_only: 'Ticket only',
}

/**
 * One row per trace note that is a drift. **A `consistent` note draws no row**: it says the
 * ticket carried the spec faithfully, which is the absence of a drift.
 *
 * A note names the requirements it joins; the document's `requirements[]` says which layer
 * each is (`original` is the spec, then the ticket, then the work), so the row reads the way
 * the drift ran: `FR-R19 → T9`, `AC-4.5.2 → —`.
 */
export function specDrifts(document: EvidenceDocument | null | undefined): SpecDrift[] {
  const layer = new Map(listOf<{ id: string, layer?: string }>(document, 'requirements')
    .map(requirement => [requirement.id, requirement.layer ?? '']))
  return listOf<{ kind: string, text: string, requirements?: string[], evidence?: string[] }>(document, 'trace_notes')
    .filter(note => note.kind !== 'consistent')
    .map((note) => {
      const ids = note.requirements ?? []
      const spec = ids.filter(id => layer.get(id) === 'original')
      const rest = ids.filter(id => layer.get(id) !== 'original')
      const side = (list: string[]) => list.join(', ') || '—'
      return {
        kind: note.kind,
        says: DRIFT_HEADINGS[note.kind] ?? note.kind.replace(/_/g, ' '),
        joins: `${side(spec)} → ${side(rest)}`,
        text: note.text,
        ids: [...new Set(note.evidence ?? [])],
      }
    })
}

/* ---------------------------------------- Not verified ----------------------------------- */

export interface UnverifiedLine {
  /** `AC-4`, `M-13`, or null for a line of the run's plan. */
  id: string | null
  title: string
  why: string | null
}

/**
 * **What the run did not reach**, appended under the review's own *Not verified*: the
 * criteria and rows it marked `not_run`, then the lines of its plan's `not_run`, each once.
 */
export function runNotVerified(document: EvidenceDocument | null | undefined): UnverifiedLine[] {
  const criteria = runAcceptance(document)
    .filter(criterion => criterion.status === 'not_run')
    .map(criterion => ({ id: criterion.id, title: criterion.text, why: criterion.note ?? null }))
  const rows = listOf<RunRow & { note?: string }>(document, 'matrix')
    .filter(row => row.status === 'not_run')
    .map(row => ({ id: row.id, title: row.work ?? row.id, why: row.note ?? row.blocked_by ?? null }))
  const plan = (document as { plan?: { not_run?: { item: string, why: string }[] } } | null | undefined)
    ?.plan?.not_run ?? []
  return [
    ...criteria,
    ...rows,
    ...plan.map(line => ({ id: null, title: line.item, why: line.why })),
  ]
}

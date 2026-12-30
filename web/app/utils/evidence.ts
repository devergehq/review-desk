/**
 * **What a review's evidence run says on Overview** — DEV-1551, S20 and S23.
 *
 * Every rule here reads the run the server serves on `getReview.evidence` and, when the page
 * has it, the run's document (`GET /reviews/{id}/evidence/{run}`). A fact the record does not
 * hold is left out rather than guessed at, as `answerFacts` does for the case: the band's
 * second lines come from the document, so they are absent until it arrives, and the four
 * figures never are. See `docs/evidence-runs.md`, "What the dashboard draws".
 */

import type { EvidenceDocument, EvidenceRun, Finding, ReviewEvidence } from '~/types/desk'

/** The verdict's decision, in words. */
export const DECISION_WORDS: Record<string, string> = {
  ready: 'Ready',
  ready_with_fixes: 'Ready with fixes',
  request_changes: 'Changes needed',
  blocked: 'Blocked',
  cannot_verify: 'Could not be verified',
}

/** A trace note's kind, as the band's second line counts it. `consistent` is not a drift. */
const DRIFT_WORDS: Record<string, string> = {
  dropped: 'dropped',
  beyond_ticket: 'beyond the ticket',
  mistranslated: 'mistranslated',
  decided_otherwise: 'decided otherwise',
  ticket_only: 'ticket only',
}

export interface EvidenceCell {
  figure: string
  label: string
  /** From the document; absent until it is read, or when it would say nothing. */
  sub?: string
}

export interface EvidenceBand {
  heading: string
  headline: string
  stale: boolean
  cells: EvidenceCell[]
  /** The evidence ids this review's findings cite, first citation first, each once. */
  cited: string[]
  /** Who the run signed in as and what it stubbed, when the document says. */
  footnote: string | null
  /** The published evidence page, or null when the run named none. */
  page: string | null
}

/** A short commit. */
const short = (sha: string) => sha.slice(0, 7)

/** "1 thing", "2 things". */
const counted = (n: number, one: string, many = `${one}s`) => `${n} ${n === 1 ? one : many}`

/** Items of one list in the document, or none. */
function listOf<T = Record<string, unknown>>(document: EvidenceDocument | null | undefined, key: string): T[] {
  const value = (document as Record<string, unknown> | null | undefined)?.[key]
  return Array.isArray(value) ? (value as T[]) : []
}

/** `<page>#E-12`: the page opens that item in its lightbox, with what cites it. */
export function evidenceHref(page: string | null | undefined, id: string): string | null {
  return page ? `${page}#${id}` : null
}

/** The evidence ids the findings cite, first citation first, each once. */
export function citedIds(findings: readonly Pick<Finding, 'evidence_ids'>[]): string[] {
  const seen = new Set<string>()
  for (const finding of findings) for (const id of finding.evidence_ids ?? []) seen.add(id)
  return [...seen]
}

/** The band under the bottom line. `null` when the review has no run: no band is drawn. */
export function evidenceBand(
  evidence: ReviewEvidence | null | undefined,
  findings: readonly Pick<Finding, 'evidence_ids'>[],
  document?: EvidenceDocument | null,
): EvidenceBand | null {
  if (!evidence) return null

  const acceptance = listOf<{ status?: string }>(document, 'acceptance')
  const notMet = acceptance.filter(row => row.status === 'not_met').length
  const notRunCriteria = acceptance.filter(row => row.status === 'not_run').length

  const drifts = new Map<string, number>()
  for (const note of listOf<{ kind?: string }>(document, 'trace_notes')) {
    if (!note.kind || note.kind === 'consistent') continue
    drifts.set(note.kind, (drifts.get(note.kind) ?? 0) + 1)
  }

  const kinds = new Map<string, number>()
  for (const item of listOf<{ kind?: string }>(document, 'evidence')) {
    if (item.kind) kinds.set(item.kind, (kinds.get(item.kind) ?? 0) + 1)
  }

  const notRunRows = listOf<{ id?: string, status?: string }>(document, 'matrix')
    .filter(row => row.status === 'not_run')
    .map(row => row.id)
    .filter((id): id is string => Boolean(id))

  const join = (parts: (string | null)[]) => parts.filter(Boolean).join(' · ') || undefined

  const cells: EvidenceCell[] = [
    {
      figure: `${evidence.criteria_met} of ${evidence.criteria_total}`,
      label: 'ticket criteria met',
      sub: document
        ? join([notMet ? `${notMet} not met` : null, notRunCriteria ? `${notRunCriteria} not run` : null])
        : undefined,
    },
    {
      figure: String(evidence.drifts),
      label: evidence.drifts === 1 ? 'drift from the spec' : 'drifts from the spec',
      sub: join([...drifts].map(([kind, n]) => `${n} ${DRIFT_WORDS[kind] ?? kind.replace(/_/g, ' ')}`)),
    },
    {
      figure: String(evidence.evidence_total),
      label: 'evidence items',
      sub: join([
        kinds.get('screenshot') ? counted(kinds.get('screenshot')!, 'screenshot') : null,
        kinds.get('video') ? counted(kinds.get('video')!, 'recording') : null,
      ]),
    },
    {
      figure: String(evidence.rows_not_run),
      label: 'not run',
      sub: notRunRows.length ? (notRunRows.length <= 3 ? notRunRows.join(', ') : counted(notRunRows.length, 'row')) : undefined,
    },
  ]

  return {
    heading: `From the evidence run · run ${evidence.run} · read at ${short(evidence.head_sha)}${evidence.stale ? ' · stale' : ''}`,
    headline: evidence.headline,
    stale: evidence.stale,
    cells,
    cited: citedIds(findings),
    footnote: document ? footnoteOf(document) : null,
    page: evidence.artifact_url ?? null,
  }
}

/** "signed in as baker and shop manager · nothing stubbed". */
function footnoteOf(document: EvidenceDocument): string | null {
  const env = ((document as { run?: { env?: Record<string, unknown> } }).run?.env ?? {}) as {
    users?: { role?: string }[]
    stubs?: { origin?: string }[]
  }
  const roles = (env.users ?? []).map(user => user.role?.split(',')[0]?.trim()).filter(Boolean) as string[]
  const stubs = env.stubs ?? []
  const fromChange = stubs.filter(stub => stub.origin === 'change').length
  const fromRun = stubs.length - fromChange
  const stubbed = !stubs.length
    ? 'nothing stubbed'
    : [
        fromChange ? `${counted(fromChange, 'fixture')} from the change` : null,
        fromRun ? `${counted(fromRun, 'stub')} by the run` : null,
      ].filter(Boolean).join(', ')
  const signedIn = roles.length
    ? `signed in as ${roles.length === 1 ? roles[0] : `${roles.slice(0, -1).join(', ')} and ${roles.at(-1)}`}`
    : null
  return [signedIn, stubbed].filter(Boolean).join(' · ') || null
}

/** "Does it work when you run it?", answered from the verdict. `null` with no run. */
export function evidenceAnswer(evidence: ReviewEvidence | null | undefined): string | null {
  if (!evidence) return null
  const seen = `${evidence.criteria_met} of ${evidence.criteria_total} ticket criteria seen working`
  const verdict = DECISION_WORDS[evidence.decision] ?? evidence.decision
  const when = evidence.stale ? ` As run at ${short(evidence.head_sha)}, before the last push.` : ''
  return `${seen} · ${verdict}.${when}`
}

export interface StaleBanner {
  title: string
  says: string
  rerun: string
}

/** The amber banner over a stale band (S23). `null` when the run is on the head. */
export function staleBanner(evidence: ReviewEvidence | null | undefined, head: string): StaleBanner | null {
  if (!evidence?.stale) return null
  const files = evidence.stale_files
  const flows = evidence.stale_flows ?? []
  const rows = evidence.stale_rows ?? []
  const named = (list: string[], most = 3) =>
    list.length <= most ? list.join(', ') : `${list.slice(0, most).join(', ')} and ${list.length - most} more`

  let says = `The run drove ${short(evidence.head_sha)}. `
  if (files == null) {
    says += `The head is now ${short(head)}, and which files changed is not recorded, so the rows counted below are the open ones only.`
  }
  else if (!files.length) {
    says += `The head is now ${short(head)}, and the recorded commits change no file.`
  }
  else {
    says += `Since then ${short(head)} changed ${named(files)}, so the rows that rest on what changed are no longer proof of this head.`
  }

  const carried = Math.max(0, evidence.rows_total - rows.length)
  const drives = flows.length ? ` and ${counted(flows.length, 'flow')} (${named(flows)})` : ''
  const rerun = `A re-run repeats only what moved and what is still open: ${counted(rows.length, 'row')}${drives}. `
    + `${counted(carried, 'row')} ${carried === 1 ? 'carries' : 'carry'} over.`

  return { title: 'The pull request moved after the evidence run', says, rerun }
}

/** Said under a picture whose file was written after its run was recorded. */
export const MAY_HAVE_CHANGED = 'This picture may have been replaced by a later run.'

/** Said when that could not be looked up, so that it does not read as if nothing had changed. */
export const NOT_CHECKED = 'Review Desk could not check whether this picture has changed.'

/** The line for a picture, or null when it is as its run left it. */
export function changeNote(mayHaveChanged: boolean | null): string | null {
  if (mayHaveChanged === null) return NOT_CHECKED
  return mayHaveChanged ? MAY_HAVE_CHANGED : null
}

/**
 * The file that tells whether an item's picture may have changed: **the whole picture**, and its
 * small version only when that is all there is. Rendering the run's page once more makes every
 * small version anew from the same picture, so a newer one says nothing about it.
 */
export function pictureFile(item: { file?: string, thumb?: string }): string | null {
  return item.file ?? item.thumb ?? null
}

/** What is known of a run's files. Null is a run that said nothing, so nothing was checked. */
export type ChangedFiles = Pick<EvidenceRun, 'files_that_may_have_changed' | 'files_not_checked'> | null

/** The line for an item's picture. */
export function pictureNote(file: string | null, changed: ChangedFiles): string | null {
  if (file === null) return null
  // A server older than this page says nothing of it, as when the page is run from its source.
  if (!changed?.files_not_checked || changed.files_not_checked.includes(file)) return NOT_CHECKED
  return changeNote(changed.files_that_may_have_changed.includes(file))
}

/**
 * **What a finding's evidence ids show, and where in the case the finding comes from** —
 * DEV-1553, S22 and S22b.
 *
 * A finding cites the run's items by id (`finding add --evidence E-12`). Under its code the
 * Findings page draws what those ids are: a screenshot as a picture with the one line the run
 * wrote about it, a request, a query, a log or a command as the record the run kept (S22b), and
 * anything else as an id that opens the run's page. Over them it says which matrix rows,
 * ticket criteria and spec drifts share those ids, so a finding reads back to the requirement
 * it breaks — which is how Patrick works a review: from the requirements and their proof, back
 * to the problem. Read from the run's document; nothing here is written by Review Desk.
 */

import { pictureFile } from '~/utils/evidence'
import type { EvidenceDocument } from '~/types/desk'
import { RUN_STATUS_WORDS, runAcceptance, specDrifts } from '~/utils/evidenceCase'

interface Item {
  id: string
  kind: string
  run: number
  caption?: string
  observed?: string
  file?: string
  thumb?: string
  shot?: string
  http?: {
    method?: string
    url?: string
    status?: number
    request?: { body?: unknown }
    response?: { body?: unknown }
  }
  db?: { engine?: string, query?: string, columns?: string[], rows?: unknown[][], before?: string, after?: string }
  log?: { source?: string, lines?: string[] }
  cli?: { command: string, exit_code?: number, stdout?: string, stderr?: string }
}

interface Row {
  id: string
  status: string
  work?: string
  ticket?: string[]
  original?: string[]
  evidence?: string[]
}

function listOf<T>(document: EvidenceDocument | null | undefined, key: string): T[] {
  const value = (document as Record<string, unknown> | null | undefined)?.[key]
  return Array.isArray(value) ? (value as T[]) : []
}

/* ------------------------------------------ The proof ------------------------------------- */

export interface ProofShot {
  id: string
  run: number
  caption: string
  /** The one line the run wrote about what the screen showed. */
  observed: string | null
  path: string | null
  /** The file that says whether the picture may have changed: see `pictureFile`. */
  original: string | null
  closeUp: boolean
}

/** A record the run kept rather than a picture: S22b's dark card. */
export interface ProofRecord {
  id: string
  kind: 'http' | 'db' | 'log' | 'cli' | 'note'
  /** `db · export_runs, after 02:00`: the kind, then the run's caption. */
  label: string
  /** A query's rows, drawn as a table. */
  table: { columns: string[], rows: string[][] } | null
  /** Everything else, as lines of mono text. */
  lines: string[]
  /** Lines cut from a long body; the whole of it is on the run's page. */
  cut: number
}

export interface FindingProof {
  shots: ProofShot[]
  records: ProofRecord[]
  /** Videos and files, and the ids the run does not hold: drawn as ids that open the page. */
  others: { id: string, kind: string | null }[]
}

/** How many lines of a body or an output a card shows before it sends the reader to the page. */
export const RECORD_LINES = 12

function textOf(value: unknown): string[] {
  if (value == null || value === '') return []
  const text = typeof value === 'string' ? value : JSON.stringify(value, null, 2)
  return text.replace(/\n+$/, '').split('\n')
}

function cutTo(lines: string[]): { lines: string[], cut: number } {
  return lines.length > RECORD_LINES
    ? { lines: lines.slice(0, RECORD_LINES), cut: lines.length - RECORD_LINES }
    : { lines, cut: 0 }
}

function recordOf(item: Item): ProofRecord | null {
  const named = (kind: string, rest?: string | null) =>
    [kind, rest ?? item.caption].filter(Boolean).join(' · ')
  if (item.kind === 'http' && item.http) {
    const http = item.http
    const head = `${http.method ?? 'GET'} ${http.url ?? ''} → ${http.status ?? '?'}`
    const body = textOf(http.response?.body)
    return { id: item.id, kind: 'http', label: named('http'), table: null, ...cutTo([head, ...body]) }
  }
  if (item.kind === 'db' && item.db) {
    const db = item.db
    const rows = (db.rows ?? []).map(row => row.map(cell => (cell == null ? 'null' : String(cell))))
    const query = db.query ? [db.query] : []
    return {
      id: item.id,
      kind: 'db',
      label: named('db', [item.caption, db.after && `after ${db.after}`].filter(Boolean).join(', ') || db.engine),
      table: db.columns?.length ? { columns: db.columns, rows: rows.slice(0, RECORD_LINES) } : null,
      lines: db.columns?.length ? [] : query,
      cut: Math.max(0, rows.length - RECORD_LINES),
    }
  }
  if (item.kind === 'log' && item.log) {
    return { id: item.id, kind: 'log', label: named('log', item.log.source ?? item.caption), table: null, ...cutTo(item.log.lines ?? []) }
  }
  if (item.kind === 'cli' && item.cli) {
    const cli = item.cli
    const exit = cli.exit_code == null ? [] : [`exit ${cli.exit_code}`]
    return {
      id: item.id,
      kind: 'cli',
      label: named('cli'),
      table: null,
      ...cutTo([`$ ${cli.command}`, ...textOf(cli.stdout), ...textOf(cli.stderr), ...exit]),
    }
  }
  if (item.kind === 'note' && item.observed) {
    return { id: item.id, kind: 'note', label: named('note'), table: null, lines: [item.observed], cut: 0 }
  }
  return null
}

/**
 * What a finding's ids are, in the order it cites them. **A screenshot is a picture, a record
 * is a card, anything else is an id** — and an id the document does not hold is still drawn,
 * as an id, so a citation is never silently dropped.
 */
export function findingProof(document: EvidenceDocument | null | undefined, ids: readonly string[]): FindingProof {
  const items = new Map(listOf<Item>(document, 'evidence').map(item => [item.id, item]))
  const proof: FindingProof = { shots: [], records: [], others: [] }
  for (const id of new Set(ids)) {
    const item = items.get(id)
    if (item?.kind === 'screenshot') {
      proof.shots.push({
        id,
        run: item.run,
        caption: item.caption ?? id,
        observed: item.observed ?? null,
        path: item.file ?? null,
        original: pictureFile(item),
        closeUp: item.shot === 'element',
      })
      continue
    }
    const record = item ? recordOf(item) : null
    if (record) proof.records.push(record)
    else proof.others.push({ id, kind: item?.kind ?? null })
  }
  return proof
}

/** Whether a finding cites a screenshot: the picture mark on its row in the list. */
export function citesScreenshot(document: EvidenceDocument | null | undefined, ids: readonly string[] | null | undefined): boolean {
  if (!ids?.length) return false
  const shots = new Set(listOf<Item>(document, 'evidence').filter(item => item.kind === 'screenshot').map(item => item.id))
  return ids.some(id => shots.has(id))
}

/* --------------------------------------- Where it comes from ------------------------------ */

export interface Origin {
  /** `M-11`, `AC-3`, or a drift's heading. */
  id: string
  kind: 'row' | 'criterion' | 'drift'
  /** *no*, *partly*, *Dropped*: the status in the words Understanding uses. */
  says: string
  text: string
  /** What the line is anchored at on the run's page; null for a drift, which has no id. */
  anchor: string | null
}

const overlaps = (a: readonly string[] | undefined, b: ReadonlySet<string>) => (a ?? []).some(id => b.has(id))

/** Those of `candidates` that share the most of `cited`, and share at least one. */
function closest<T>(candidates: T[], idsOf: (candidate: T) => string[] | undefined, cited: ReadonlySet<string>): T[] {
  const scored = candidates.map(candidate => ({ candidate, shared: (idsOf(candidate) ?? []).filter(id => cited.has(id)).length }))
  const best = Math.max(0, ...scored.map(score => score.shared))
  return best === 0 ? [] : scored.filter(score => score.shared === best).map(score => score.candidate)
}

/**
 * The run findings a finding says it restates: `run F-3` in its words, as review-craft writes
 * it since Locus `1f46158`. Matched by number, because the run's own ids are spelled `F3`.
 */
export function namedRunFindings(text: string | null | undefined): number[] {
  return [...new Set([...(text ?? '').matchAll(/\brun F-?(\d+)\b/gi)].map(match => Number(match[1])))]
}

/**
 * **The rows, criteria and drifts a finding comes from**, through the run finding it names
 * and the ids it cites.
 *
 * **A run finding the finding names says which rows** (`run F-3`, in any of its words). Failing
 * that, **the run's own findings still say**: the run finding that shares the most of these
 * ids names its matrix rows, and those are the rows. Only when no run finding shares one are
 * the rows those that cite the most of the ids. Not every row that cites any of them: a screen
 * like the table on load is cited by half the matrix, and drawing all of it would tie a finding
 * to everything, which is to nothing.
 *
 * Criteria and drifts come in through the requirements those rows rest on (ticket and spec
 * ids), so the line runs finding → row → criterion → what the ticket did to the spec. On the
 * real run F1 (the toast and the reload) reads M-10 and M-11, then AC-3 and AC-6, then the
 * drift that mistranslated FR-R19.
 */
export function findingOrigins(
  document: EvidenceDocument | null | undefined,
  ids: readonly string[],
  words?: string | null,
): Origin[] {
  const restates = namedRunFindings(words)
  if (!ids.length && !restates.length) return []
  const cited = new Set(ids)
  const matrix = listOf<Row>(document, 'matrix')
  const runFindings = listOf<{ id: string, evidence?: string[], matrix?: string[] }>(document, 'findings')
  const restated = runFindings.filter(finding => restates.includes(Number(finding.id.replace(/^\D+/, ''))))
  const named = new Set(
    (restated.length ? restated : closest(runFindings, finding => finding.evidence, cited))
      .flatMap(finding => finding.matrix ?? []),
  )
  const rows = named.size
    ? matrix.filter(row => named.has(row.id))
    : closest(matrix, row => row.evidence, cited)
  const requirements = new Set(rows.flatMap(row => [...(row.ticket ?? []), ...(row.original ?? [])]))

  const origins: Origin[] = rows.map(row => ({
    id: row.id,
    kind: 'row',
    says: RUN_STATUS_WORDS[row.status] ?? row.status,
    text: row.work ?? '',
    anchor: row.id,
  }))
  for (const criterion of runAcceptance(document)) {
    if (!overlaps(criterion.requirements, requirements)) continue
    origins.push({
      id: criterion.id,
      kind: 'criterion',
      says: RUN_STATUS_WORDS[criterion.status] ?? criterion.status,
      text: criterion.text,
      anchor: criterion.id,
    })
  }
  const notes = listOf<{ kind: string, requirements?: string[] }>(document, 'trace_notes')
    .filter(note => note.kind !== 'consistent')
  specDrifts(document).forEach((drift, at) => {
    if (!overlaps(notes[at]?.requirements, requirements)) return
    origins.push({ id: drift.joins, kind: 'drift', says: drift.says, text: drift.text, anchor: null })
  })
  return origins
}

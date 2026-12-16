**Title for filing:** Review Desk reads evidence runs: the requirements, the matrix and the proof beside the code review

**Status: proposed, 16 December 2026. Nothing here is built.** Written for filing as one
parent issue and six children (the breakdown is at the end). It is a plan, not a record.

## Summary

Locus now has an `evidence-run` skill: an agent drives a change end to end, traces every
requirement from its original source through the ticket to the work, and writes the result as
one versioned JSON document, **`evidence-run/v1`**. It holds the run, the requirements in three
layers, the evidence items (screenshots, video, HTTP, DB rows, logs, CLI output), a matrix of
requirement ↔ evidence ↔ status, findings and a verdict. A private page is rendered from it. A
review worker runs one at `workers/review.md` step 8 whenever the change can be exercised.

Review Desk today shows what a review *read*. It cannot show what the change *did* when it was
run, and it cannot say which requirements the change meets. This plan has Review Desk
**ingest the evidence document**, store every run of it, and draw it in four places:

- **Overview:** the verdict in one line.
- **Understanding:** the requirement trace, feeding the bands that already exist.
- **A new Evidence tab:** the matrix, with its change from run to run, and the evidence itself.
- **Findings:** each finding links to the evidence that proves it, as `E-14`.

```mermaid
flowchart LR
  W["review worker, step 8"] -->|drives the change| R["evidence-run"]
  R --> J["site/evidence.json<br/>evidence-run/v1"]
  R --> P["private artifact page"]
  J -->|review-desk evidence put| S[("store: evidence_runs")]
  S --> O["Overview: verdict line"]
  S --> U["Understanding: criteria, trace, not verified"]
  S --> E["Evidence tab: matrix, runs, items"]
  S --> F["Findings: E-14 chips"]
```

## Decision needed — Patrick

> **Where does evidence sit in the seven layers: on layer 1 as facts (A), as an eighth layer
> renumbered into place (B), or as an eighth layer appended (C)?**

| | A · Layer 1's facts, plus its own record · recommended | B · Eight layers, renumbered | C · Eight layers, appended |
|---|---|---|---|
| What changes | `layer set --layer 1` gains facts such as `Evidence=7 of 9 rows met`; the document gets its own table and tab | `evidence` becomes layer 5; code review moves to 6, draft to 7, harvest to 8 | `evidence` is layer 8, drawn between 4 and 5 |
| Contract | additive only | `ReviewLayer.number` max 7 → 8; every `--layer 5/6/7` in every worker changes meaning | max 7 → 8; display order no longer equals number |
| Workers in flight | unaffected | **a worker on the old brief writes the wrong layer, silently** | unaffected |
| Where it reads true | step 8 is "run things", and layer 1 already holds its tests | the trail reads in the order the work happens | the trail reads in order; the numbers do not |

**Why A.** Layer 1 already records step 8's results (tests, static analysis, the description
lint), so an evidence run is more of the same step, not a new step. Writing `--layer 5` would
mean something different the day B ships, and nothing would fail. A keeps every number, and
the evidence still gets a first-class home: its own record, its own tab, and its own line on
Overview. If the trail should later read *Evidence* as a step, B can follow as its own change
with a migration of the briefs.

## How a run reaches the store

### The record

One new table, **`evidence_runs`**, one row per run of a review's evidence:

| Column | Holds | Notes |
|---|---|---|
| `review_id` | the review (round) it belongs to | a round is one head commit |
| `run_n` | the document's `runs[-1].n` | **unique with `review_id`**: a second `put` of the same run replaces it, and an older `run_n` is refused |
| `head_sha` | `run.head_sha` | must equal the round's head, or the put is refused (below) |
| `scope` | `full` or `surgical` | |
| `decision`, `headline` | from `verdict` | what Overview draws without opening the document |
| `rows_total`, `rows_met`, `open_blockers` | counted at ingest | Overview's line and the layer-1 fact |
| `artifact_url` | `run.artifact_url`, or `--artifact` | the published page |
| `dir` | the evidence directory on this machine | files are served from here, never copied into the DB |
| `document` | the whole `evidence.json`, as written | the screens read this; it is the contract |
| `schema` | `evidence-run/v1` | a v2 document is refused until a reader for it exists |
| `put_at` | when it was recorded | |

**The document is stored whole rather than spread over tables.** It is already a validated
contract with its own schema. A page needs it whole to draw the matrix's history. And a v2
must be able to arrive without a migration of eleven tables.

### The command

```sh
review-desk evidence put --review "$REVIEW" --file "$EV/site/evidence.json" \
  [--artifact https://claude.ai/artifact/…] [--dir "$EV/site"]
```

1. **Validates against `contract/evidence-run.v1.schema.json`**, vendored from Locus. The `$id`
   and a sha256 are pinned in `contract/README.md`, and a check fails when they drift.
2. **Refuses a document with a secret in it**, using the same rules as Locus's
   `evidence_lint.py`: an `Authorization` or `Cookie` header not `[REDACTED]`, a secret-named
   field, a bearer token or a JWT. Review Desk serves this document over HTTP, so it is the last
   gate before one does.
3. **Refuses a head that is not the round's head.** Evidence from another commit belongs to
   another round. Exit 1, naming both shas.
4. Upserts the row. It then writes layer 1's fact, `Evidence=<met> of <rows> rows met · <decision>`,
   **adding it to the facts already there rather than replacing them**, which is
   the one difference from a session's own `layer set`.
5. Prints the row as JSON with `--json`.

`review-desk evidence show --review N [--run K] [--json]` reads it back. The worker uses it
to cite ids it knows are recorded.

### Rounds and runs

A round is one head commit, and a surgical re-run happens because a new commit arrived. **So
run N of the evidence is normally recorded on round N.** The document carries every run
before it in `runs[]` and in each row's `history[]`. Round 2's record therefore shows run 1 →
run 2 on its own, and **nothing is copied between rounds**.

```mermaid
sequenceDiagram
  participant R1 as Round 1 (head a1b2)
  participant R2 as Round 2 (head c3d4)
  Note over R1: evidence put (run 1, full)
  R1-->>R1: 9 rows: 6 met, 1 not met, 1 partial, 1 outside
  Note over R2: rerun.py plan → 5 rows, 2 flows
  Note over R2: evidence put (run 2, surgical)
  R2-->>R2: history: M-7 not met → met, 4 rows carried
```

## What the dashboard draws

**Nothing is drawn that the document does not hold**, in keeping with the derived answer line
of the Understanding tab. A review with no evidence draws no Evidence tab, not an empty one.
Its *Not verified* band says "No evidence run" only when layer 1 records a reason.

| Where | What | From |
|---|---|---|
| **Header and Overview** | One line: `Evidence · Request changes · 7 of 9 rows met · run 2` linking to the tab, plus *Open the page* for the artifact | the row's counted columns |
| **Understanding · *Ticket against what was built*** | When the review recorded no `criteria`, the evidence's `acceptance[]` draws there, each with its status and E-ids. A recorded criterion always wins | `document.acceptance` |
| **Understanding · new band *Requirements trace*** | The three layers as counts, then the trace notes: *Mistranslated*, *Dropped*, *Ticket only*, *Beyond the ticket*, *Decided otherwise*, *Consistent* | `document.requirements`, `trace_notes` |
| **Understanding · *Not verified*** | `plan.not_run` lines appended under the review's own sentence or file map, labelled *From the evidence run* | `document.plan.not_run` |
| **Evidence tab (new)** | **The matrix**, one row a requirement: original, ticket, what the change does, evidence, status by run (`Not met → Met`, a carried run drawn faint). Rows that moved in the newest run are marked, and *Moved* filters to them. Then **flows**, each with its video and steps. Then **the verdict and what is missing** | `document.matrix`, `flows`, `evidence`, `verdict` |
| **Findings** | A finding with evidence ids draws them as chips under *How it was checked*. A chip opens the item beside the finding: the screenshot, the request and response, or the rows. `verification` reads *Ran* | `finding.evidence_ids` (below) |

**The evidence tab follows the shell's rules**: a row is a row, every item has one address
(`?evidence=E-14`, beside `?finding=F9`), and a page may fold an earlier run's items but never
remove them.

**Media is served from `dir`, by the local server only**, at
`GET /reviews/{id}/evidence/{run}/files/{path}`. The path must resolve inside `dir`. Anything
else is a 404, as is a review whose `dir` has been moved or cleaned. The item is then drawn
with *File no longer on this machine*, linking to the artifact page, which keeps its own copy.

## Contract changes (all additive)

| Operation / schema | Change |
|---|---|
| `GET /reviews/{id}/evidence` | new: the review's runs, newest first, as `EvidenceRunSummary` (the counted columns, no document) |
| `GET /reviews/{id}/evidence/{run}` | new: `EvidenceRun`, whose `document` is `$ref` to the vendored `evidence-run.v1.schema.json` |
| `GET /reviews/{id}/evidence/{run}/files/{path}` | new: the file, by content type; 404 outside `dir` |
| `getReview` | adds `evidence: EvidenceRunSummary \| null`, the newest run, so Overview needs no second call |
| `Finding` | adds `evidence_ids: string[]`, empty by default. `finding add` and `finding edit` take `--evidence E-14` (repeatable). `harvest` leaves it alone |

`validate-examples.mjs` gains an example for each, made from Locus's
`skills/evidence-run/examples/synthetic.evidence.json`.

## Out of scope

- **Running an evidence pass from the dashboard.** The session runs it, as it runs every
  other step. The dashboard reads the result.
- **Editing the document in Review Desk.** A correction is a re-run, so the history stays true.
- **Posting evidence to GitHub.** The posted review carries the artifact link and E-ids in its
  prose (review-craft, "Cite the evidence by id"). Review Desk still never writes to GitHub
  except through a sign-off.
- **Layer renumbering** (option B), unless Patrick picks it.

## Acceptance criteria

1. `review-desk evidence put` records Locus's two synthetic examples on a fixture review, and
   `evidence show --json` returns the documents byte-for-byte as stored.
2. A put whose `run.head_sha` is not the round's head exits 1 and records nothing.
3. A put containing `Authorization: Bearer <token>` exits 1, names the JSON path, and records
   nothing.
4. A second put of the same `run_n` replaces the row; a put of a lower `run_n` than the newest
   recorded exits 1.
5. After a put, layer 1's facts include `Evidence=…`, and the facts that were there before are
   still there.
6. `getReview.evidence` is null for a review with no run, and the dashboard draws no Evidence
   tab for it.
7. On the run-2 example, the Evidence tab shows M-7 as `Not met → Met`, and *Moved* filters the
   matrix to exactly the rows whose latest status differs from the run before.
8. `?evidence=E-37` opens that item, and E-13 from run 1 still opens, under the folded run 1.
9. A finding with `--evidence E-13` draws the chip, and the chip opens E-13 beside it.
10. `GET …/files/../../etc/passwd` and any path resolving outside `dir` answer 404.
11. The contract lints and every new example validates (`npm test` in `contract/`).

## Breakdown

| # | Issue | Repo | Depends on |
|---|---|---|---|
| 1 | Store and CLI: `evidence_runs`, `evidence put` / `show`, schema and secret gates, layer-1 fact | review-desk | — |
| 2 | Contract and server: three operations, `getReview.evidence`, `Finding.evidence_ids`, file serving | review-desk | 1 |
| 3 | Evidence tab: matrix with run delta, flows, items, verdict, `?evidence=` | review-desk | 2 |
| 4 | Findings chips and the item beside the finding | review-desk | 2 |
| 5 | Understanding bands: criteria fallback, *Requirements trace*, *Not verified* lines; Overview line | review-desk | 2 |
| 6 | The review worker calls `evidence put` after each run, and `finding add --evidence` for cited items | locus (`workers/review.md`) | 1 |

+++ Agent notes: where each piece lands

- Store: `crates/store/src/entities/` (a new entity beside the review's), with a migration
  under the store's migrations. `README.md` → "The record" and "Migrations" say how.
- CLI: the `review-desk` command tree. Mirror `brief put` for the schema gate's error shape.
- Contract: `contract/openapi.yaml` and `contract/examples/`. Vendor
  `evidence-run.v1.schema.json` into `contract/` and `$ref` it.
- Server: the local server's operation table (`README.md` → "Which operations are answered").
  File serving needs the same path-escape care as anything that reads a path off the record.
- Web: `web/app/utils/reviewTabs.ts` (the tab and `?evidence=`), `theCase.ts` (`CASE_BANDS`
  for the new band), `findings.ts` (`basisOf` reads *Ran* when `evidence_ids` is non-empty),
  and a new `evidence.ts` for the matrix delta: `history[-2]` → `history[-1]` unless
  `history[-1].carried`.
- Design: `docs/design.md`'s shell rules apply as written. The Evidence tab is a workbench
  (list beside the selected item), like Findings.
- Locus side: the contract reading is `skills/evidence-run/contract.md` → "Reading it from
  another tool".

+++

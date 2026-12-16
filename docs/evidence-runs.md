**Title for filing:** Review Desk reads evidence runs: the proof inside Overview, Understanding and Findings

**Status: proposed, 16 December 2026. Nothing here is built.** Written for filing as one
parent issue and six children (the breakdown is at the end). It is a plan, not a record.

**Revised later on 16 December 2026** for Review Desk's five tabs (Overview, Understanding,
Findings, Draft, Replies). The first version placed evidence in the old seven-layer trail and
asked a layer question that no longer applies. The screens are drawn in `review-desk.pen` as
**S20–S25** (and S22b), beside the S-series they extend.

## Summary

Locus now has an `evidence-run` skill: an agent drives a change end to end, traces every
requirement from its original source through the ticket to the work, and writes the result as
one versioned JSON document, **`evidence-run/v1`**. It holds the run, the requirements in three
layers, the evidence items (screenshots, video, HTTP, DB rows, logs, CLI output), a matrix of
requirement ↔ evidence ↔ status, findings and a verdict. A private page is rendered from it. A
review worker runs one at `workers/review.md` step 8 whenever the change can be exercised.

Review Desk today shows what a review *read*. It cannot show what the change *did* when it was
run, and it cannot say which requirements the change meets. **The run's own page stays the full
record**: every screenshot, every recording, every run. Review Desk stores each run's document,
links to the page, and draws what a review needs from it **inside the tabs that already ask each
question**, with no tab of its own:

| Tab | What it gains | Frame |
|---|---|---|
| **Overview** | A band under the bottom line: the run's headline, four numbers, the E-ids this review cites, *Open the evidence page*. One more question in *What you'd be asked*: "Does it work when you run it?" | S20 |
| **Understanding** | A *Proof* column on *Ticket against what was built*; a new band, *Spec against ticket*, for what the ticket dropped or added; rows not run join *Not verified* | S21 |
| **Understanding** | A new band, *Workflows, as driven*: every flow the run drove as a strip of its screens, the failing screen outlined, each flow's status and criterion | S21 |
| **Findings** | The proof sits under the code: the **screenshot** where the problem shows on screen, else the rows, log line or request the run recorded | S22, S22b |
| **Draft** | A finding with a screenshot **carries it into the GitHub review**, under its prose, with its E-id. Attached only at sign-off | S25 |
| **Overview, after a push** | The band goes stale and names the rows a re-run would repeat | S23 |

```mermaid
flowchart LR
  W["review worker, step 8"] -->|drives the change| R["evidence-run"]
  R --> J["site/evidence.json<br/>evidence-run/v1"]
  R --> P["private artifact page<br/>the full record"]
  J -->|review-desk evidence put| S[("store: evidence_runs")]
  S --> O["Overview: band, stale banner"]
  S --> U["Understanding: proof column,<br/>spec against ticket, not verified"]
  S --> F["Findings: screenshot or record<br/>under the code"]
  S --> D["Draft: screenshot in the<br/>GitHub review, at sign-off"]
  O -.->|Open the evidence page| P
  F -.->|Open E-12| P
```

## Decided — Patrick, 16 December 2026

**Option A: no Evidence tab.** Evidence enriches the tabs that already ask each question, and
the page keeps the rest. Patrick's reasons, in short: the review's own reading of the
requirements is useful but is *its* reading; the run shows what the ticket actually asked, what
is met, partly met and not met, and the proof. Understanding should show the purpose, the real
requirements, how each is met and **every workflow with its screens**; a finding should carry a
**screenshot** where the problem can be seen; and **that screenshot should reach the GitHub
review**, not stay in Review Desk.

Withdrawn the same day: the earlier question of where evidence sits in the seven layers. It
was asked of the old trail, and the five tabs have no layers to number.

## Decision needed — Patrick

> **Where does a screenshot live once it is in a GitHub review: a branch in the PR's own
> repository (A), the artifact page shared with the organisation (B), or attached by hand (C)?**

GitHub has no public API for uploading an image to a comment, and the evidence page is private,
so the author of a PR cannot open it. The image has to be hosted somewhere the PR's readers can
see, and nowhere wider.

| | A · An evidence branch in the PR's repo · recommended | B · The page, shared with the org | C · Attached by hand |
|---|---|---|---|
| How | At sign-off, commit the attached shots to `review-evidence/<pr>` and link each as `…/blob/review-evidence/<pr>/E-12.png?raw=true` | link `artifact_url#E-12`; nothing inline | the reviewer drags each image into GitHub's box after posting |
| Who can see it | exactly those who can see the repo | the org on claude.ai, which the author may not be in | those who can see the PR |
| Inline in the thread | yes | no, a link | yes |
| Cost | one branch per PR, deleted after merge; a push at sign-off | none | a manual step per image, every review |
| Risk | a shot carrying personal data lands in git history | the page's every item is exposed together | forgotten |

**Why A.** It is the only option that is inline, automatic and no wider than the repository. The
push happens at sign-off, under the reviewer's name, like the post itself. Two things are
unproven and are acceptance criteria rather than assumptions: that GitHub renders a
private-repo `?raw=true` image inline in a review comment for a reader with access, and that a
branch push is allowed on the client repositories where reviews are posted.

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
| `rows_total`, `rows_met`, `rows_not_run`, `open_blockers` | counted at ingest | Overview's four numbers, without opening the document |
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
4. Upserts the row.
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
of the Understanding tab. A review with no evidence run draws no band, not an empty one.

| Where | What | From |
|---|---|---|
| **Overview · band** (S20) | *From the evidence run · run N · read at <sha>*, the verdict's headline, four numbers (ticket criteria met, drifts from the spec, evidence items, not run), the E-ids this review's findings cite, and *Open the evidence page* | the row's counted columns, `verdict.headline`, `findings[].evidence_ids` |
| **Overview · *What you'd be asked*** (S20) | "Does it work when you run it?", answered from the verdict, linking to *Understanding › Ticket* | `verdict` |
| **Understanding · *Ticket against what was built*** (S21) | A *Proof* column: each criterion's E-ids, or *not run*. *Observed* comes from the matrix when the review recorded none. A recorded criterion always wins | `document.acceptance`, `matrix` |
| **Understanding · new band *Spec against ticket*** (S21) | One row per drift: *Dropped*, *Beyond the ticket*, *Mistranslated*, *Decided otherwise*, with the ids it joins (`spec §4.2 → —`), one plain line and its proof. *Consistent* notes are not drawn | `trace_notes` |
| **Understanding · *Not verified*** (S21) | `plan.not_run` lines and not-run rows appended under the review's own, ending *From the evidence run* | `plan.not_run`, `matrix` |
| **Understanding · new band *Workflows, as driven*** (S21) | One card per flow: its name, status and criterion, then its steps as a strip of screen thumbnails with E-id and caption. A failing flow is washed red and its failing screen outlined. A thumbnail opens the page at its E-id | `flows[]`, `flows[].steps[].evidence`, `evidence[]` (kind `screenshot`) |
| **Findings · list** (S22) | A picture mark on a row whose finding cites a screenshot | `finding.evidence_ids` |
| **Findings · selected finding** (S22, S22b) | Under the code, *From the evidence run*: **the screenshot** when one is cited, with the one line that says what is wrong in it; otherwise the recorded rows, log line or request as a dark card. Then the other E-ids in a row, and *Open E-12*. The finding's basis reads *Ran* | `finding.evidence_ids`, `evidence[]` |
| **Draft · GitHub preview** (S25) | Each posted finding that cites a screenshot shows it under its prose, captioned with its E-id and run. A check, *Screenshots, checked for secrets*, counts what will be attached. A note says where it will live | `finding.evidence_ids`, `evidence[]` |
| **Overview · stale banner** (S23) | When the round's head is not the run's head: which commit moved, which files the run's flows touch, and how many rows and flows a re-run would repeat. The band's numbers go grey | `flows[].touches` against the round's changed files |

**Every E-id links to the page**, at `<artifact_url>#E-12`, which opens the item in the page's
lightbox with what cites it. Review Desk draws one card per cited item and never a gallery.

**Media for that card is served from `dir`, by the local server only**, at
`GET /reviews/{id}/evidence/{run}/files/{path}`. The path must resolve inside `dir`. Anything
else is a 404, as is a review whose `dir` has been moved or cleaned. The card then reads
*File no longer on this machine* and still links to the page, which keeps its own copy.

**Rounds.** A new commit opens a new round, which has no run of its own until the worker
re-runs. Until then `getReview.evidence` returns the review's newest run with `stale: true`
and the rows the re-run plan would repeat, so the banner can name them.

## Contract changes (all additive)

| Operation / schema | Change |
|---|---|
| `GET /reviews/{id}/evidence` | new: the review's runs, newest first, as `EvidenceRunSummary` (the counted columns, no document) |
| `GET /reviews/{id}/evidence/{run}` | new: `EvidenceRun`, whose `document` is `$ref` to the vendored `evidence-run.v1.schema.json` |
| `GET /reviews/{id}/evidence/{run}/files/{path}` | new: the file, by content type; 404 outside `dir` |
| `getReview` | adds `evidence: EvidenceRunSummary \| null`, the review's newest run, with `stale: bool` and `stale_rows: string[]` (rows whose flows touch files changed since its head), so Overview needs no second call |
| `Finding` | adds `evidence_ids: string[]`, empty by default. `finding add` and `finding edit` take `--evidence E-14` (repeatable). `harvest` leaves it alone |

`validate-examples.mjs` gains an example for each, made from Locus's
`skills/evidence-run/examples/synthetic.evidence.json`.

## Out of scope

- **Running an evidence pass from the dashboard.** The session runs it, as it runs every
  other step. The dashboard reads the result.
- **Editing the document in Review Desk.** A correction is a re-run, so the history stays true.
- **Posting evidence to GitHub outside a sign-off.** Screenshots reach GitHub only with the
  review they belong to, when the reviewer signs off (S25). Review Desk never writes to GitHub
  otherwise.
- **Recordings in the review.** A recording stays on the page; the review links its E-id.
- **An Evidence tab.** Decided against, 16 December 2026 (option A). The matrix, its history and the
  flows stay on the page.

## Acceptance criteria

1. `review-desk evidence put` records Locus's two synthetic examples on a fixture review, and
   `evidence show --json` returns the documents byte-for-byte as stored.
2. A put whose `run.head_sha` is not the round's head exits 1 and records nothing.
3. A put containing `Authorization: Bearer <token>` exits 1, names the JSON path, and records
   nothing.
4. A second put of the same `run_n` replaces the row; a put of a lower `run_n` than the newest
   recorded exits 1.
5. On round 1 with the run-1 example, Overview draws the band with its four numbers and
   *Open the evidence page*, and *What you'd be asked* carries "Does it work when you run it?".
6. `getReview.evidence` is null for a review with no run, and Overview draws no band.
7. Understanding's ticket table shows each criterion's E-ids in *Proof*, and *not run* for a
   criterion the run did not reach; that criterion also appears under *Not verified*.
8. *Spec against ticket* draws one row per non-consistent trace note and no row for
   `consistent`.
9. A finding recorded with `--evidence E-12` shows E-12's card under its code, and *Open E-12*
   goes to `<artifact_url>#E-12`.
10. On round 2 before a re-run, Overview shows the stale banner naming the rows in
    `stale_rows`, and the band's numbers are grey.
11. Understanding draws one *Workflows, as driven* card per flow, with one thumbnail per step
    screenshot, and the not-met flow's failing screen outlined.
12. A finding citing a screenshot shows it under the code; one citing only a DB or log item
    shows that record instead, and no image.
13. Signing off a draft with one cited screenshot attaches exactly that image to the posted
    review; until sign-off nothing is pushed or uploaded. **Probe first:** the
    image renders inline for a reader of the private repository.
14. A screenshot whose evidence item fails the secret check is not attached, and the draft's
    check names it.
15. `GET …/files/../../etc/passwd` and any path resolving outside `dir` answer 404.
16. The contract lints and every new example validates (`npm test` in `contract/`).

## Breakdown

| # | Issue | Repo | Depends on |
|---|---|---|---|
| 1 | Store and CLI: `evidence_runs`, `evidence put` / `show`, schema and secret gates | review-desk | — |
| 2 | Contract and server: three operations, `getReview.evidence` with `stale`, `Finding.evidence_ids`, file serving | review-desk | 1 |
| 3 | Overview: the band, the added question, the stale banner (S20, S23) | review-desk | 2 |
| 4 | Understanding: *Proof* column, *Workflows, as driven*, *Spec against ticket*, *Not verified* lines (S21) | review-desk | 2 |
| 5 | Findings: the screenshot or record under the code, the list's picture mark, *Open E-n* (S22, S22b) | review-desk | 2 |
| 7 | Draft: screenshots in the GitHub preview, the secrets check, and attaching at sign-off (S25), once the hosting decision is made | review-desk | 5 |
| 6 | The review worker calls `evidence put` after each run, and `finding add --evidence` for cited items | locus (`workers/review.md`) | 1 |

+++ Agent notes: where each piece lands

- Store: `crates/store/src/entities/` (a new entity beside the review's), with a migration
  under the store's migrations. `README.md` → "The record" and "Migrations" say how.
- CLI: the `review-desk` command tree. Mirror `brief put` for the schema gate's error shape.
- Contract: `contract/openapi.yaml` and `contract/examples/`. Vendor
  `evidence-run.v1.schema.json` into `contract/` and `$ref` it.
- Server: the local server's operation table (`README.md` → "Which operations are answered").
  File serving needs the same path-escape care as anything that reads a path off the record.
- Web: `theCase.ts` (`CASE_BANDS` gains *Spec against ticket* between *Ticket against what
  was built* and *Approach*), `findings.ts` (`basisOf` reads *Ran* when `evidence_ids` is
  non-empty), and a new `evidence.ts` for the band's numbers and the stale rows. No change to
  `reviewTabs.ts`: there is no new tab.
- Design: `review-desk.pen`, frames S20–S25 and S22b (16 December 2026). `docs/design.md`'s shell rules
  apply as written.
- Locus side: the contract reading is `skills/evidence-run/contract.md` → "Reading it from
  another tool".

+++

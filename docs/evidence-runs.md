**Title for filing:** Review Desk reads evidence runs: the proof inside Overview, Understanding and Findings

**Status: approved, and being built on this branch (DEV-1548), 18 December 2026.** The breakdown
at the end says which ticket builds what.

**Revised on 18 December 2026, before building**, to the contract as it stands at Locus
`92e6613` and to what the first real run held (BAKE-41, three runs). What moved is under
[What changed when it met a real run](#what-changed-when-it-met-a-real-run).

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

## What changed when it met a real run

| The plan said | What is so | What is built |
|---|---|---|
| A round is one head commit | **An unposted round's head moves** (DEV-962): a push before the review is posted opens no new round | A run is stale when its `head_sha` is not the round's head *now*, on its own round as much as on the next |
| Four stored counts draw Overview's four numbers | Those four numbers are criteria met, drifts, evidence items and rows not run, and three of them were not stored | Eight counts (below) |
| One thumbnail per step screenshot | `evidence[]` keeps **every run and every attempt**: F1 was driven five times over three runs, and one attempt was stopped on purpose | A card draws the **last attempt of the flow's last run** (below) |
| `stubbed` marks an item as not real | `stub` may be a list, and a stub now has an `origin`: `run` (stubbed to get past something) or `change` (the change ships it) | An item is marked *Fixture data* when the change ships the stub, *Stubbed* when the run made it, both when both |
| Not met means the change fails it | A row may name `blocked_by`: it waits on work outside this change | The row still reads *Not met*, and says what it waits for |
| A screenshot is a picture of the page | `shot` says `full_page`, `viewport` or `element`, and a close-up names its `target` | The caption says *Close-up* for an element, because a crop is not the screen |
| The environment is the page's business | `env.capture` and `env.dependencies` say what was left out and what was brought forward | Still the page's: Review Desk stores both and draws neither |

**Which screenshots a flow's card draws.** Items of that flow whose `run` is the flow's `run`
and whose `attempt` is the highest among them (`attempt` is absent on a first attempt, and
counts from 2 on a retry; Locus `92e6613`). A document written before `attempt` existed (the
BAKE-41 run is one) is read by its recordings instead: each attempt ends in one and
`flow.video` names the one that stands, so the card draws the items after the previous
recording of that flow and run.

## Where a posted screenshot lives

**On the repository's `pr-assets` branch, as every Deverge PR image already does.** GitHub has
no API for the drag-and-drop upload, so the PR descriptions Claude has written with images commit
them to a long-lived `pr-assets` branch and link them raw: `devergehq/fini` (once
`email-client`) under `pr-assets/pr-<n>/`, `bakery/storefront` under
`pr-assets/<ticket>/`. A review uses the same branch and the folder the repository already uses,
naming each file by its evidence id and a slug of its caption:

```text
pr-assets/pr-514/E-12-empty-definition-export.png
pr-assets/BAKE-41/E-105-confirm-withdraw.png
https://raw.githubusercontent.com/<owner>/<repo>/pr-assets/pr-514/E-12-empty-definition-export.png
```

**The folder style is a setting of the repository**, because the record cannot tell which a
repository uses and the address is part of what is signed off:

```sh
review-desk repo pr-assets --repo bakery/storefront --folder ticket   # pr-assets/<ticket>/
review-desk repo pr-assets --repo devergehq/fini                           # prints the style; pr unless set
review-desk repo pr-assets --repo bakery/clientwork --folder link      # no images at all
```

**`link` is for a repository that must take no images**, a client's for example. A finding then
carries `[E-12 · caption](<artifact_url>#E-12)` where the image would be, and `post` commits
nothing. The page is private until its owner shares it, so share it with the pull request's
author before posting. A run with no `artifact_url` has nothing to link: the Draft's check names
the screenshot and why. The secret check is the same.

`pr` (the default) is `pr-<n>/`. `ticket` is the review's ticket key, as `review open --ticket`
recorded it, and **a review with no ticket that cites a screenshot is refused rather than filed
under `pr-<n>/`**: the body would link a folder nobody in that repository looks in. The draft
does not compose until the ticket is given or the repository is set back to `pr`. Changing the
style leaves a draft already written with the addresses it had; rewriting it composes the new
ones, and one already signed off no longer matches, so `post` refuses it.

The commit happens at sign-off, under the reviewer's name, like the post itself; nothing is
pushed before. Only the images the posted findings cite are committed, never the run's whole
`shots/`, and an image two findings cite is committed once.

**How `post` does it.** After it has checked that the draft is still the one signed off and
before it sends the review, `review-desk post` clones only the `pr-assets` branch (one commit
deep) into a scratch directory, or starts the branch when the repository has none, copies each
attached image to its path, commits *Screenshots for the review of owner/repo#n: E-…* and pushes
`HEAD:refs/heads/pr-assets`. Never a force push; a file already there with the same bytes is not
written again. Git reaches GitHub through `gh auth git-credential`, the account `gh` already
uses. **If the commit or the push fails, nothing is posted**: the post is recorded as failed
(`pr_assets_failed`), because a review that links images that are not there would post broken.
`REVIEW_DESK_PR_ASSETS_REMOTE` points it at another remote, which is how the tests use a bare
repository on disk. The image is visible to exactly those who can see the repository, and those images
have rendered inline in those PRs for the people reading them. Settled by existing practice,
16 December 2026, rather than by a new decision.

## How a run reaches the store

### The record

One new table, **`evidence_runs`**, one row per run of a review's evidence:

| Column | Holds | Notes |
|---|---|---|
| `review_id` | the review (round) it belongs to | a round is one head commit |
| `run_n` | the document's `runs[-1].n` | **unique with `review_id`**: a second `put` of the same run replaces it, and an older `run_n` is refused |
| `head_sha` | `run.head_sha` | must be the round's head when it is put, or the put is refused (below). Either may be an abbreviation of the other |
| `scope` | `full` or `surgical` | |
| `decision`, `headline` | from `verdict` | what Overview draws without opening the document |
| `criteria_total`, `criteria_met`, `drifts`, `evidence_total`, `rows_not_run` | counted at ingest | Overview's four numbers, without opening the document. `drifts` is every trace note that is not `consistent` |
| `rows_total`, `rows_met`, `open_blockers` | counted at ingest | What `evidence show` prints beside them |
| `artifact_url` | `--artifact`, or `run.artifact_url` | the published page; `https://` only, because it is drawn as a link. Null until it is published |
| `dir` | where the run's files are: `evidence-files/review-N-run-K-…`, from the store's own folder | files are served from here, never copied into the DB. A full path is a run without copies: one from before `put` made them, or one of whose files none was there |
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
   and a sha256 are pinned in `contract/README.md`, and a test fails when they drift.
2. **Refuses a document with a secret in it**, using the same rules as Locus's
   `evidence_lint.py`: an `Authorization` or `Cookie` header not `[REDACTED]`, a secret-named
   field, a bearer token, a JWT, an API key, and the same inside a string: a form-encoded or
   JSON body kept as text, a URL's query, an OAuth code beside its `state`. Review Desk serves this document over HTTP, so it is the last
   gate before one does.
3. **Refuses a head that is not the round's head.** Evidence from another commit belongs to
   another round. Exit 1, naming both shas.
4. **Refuses a `run_n` lower than the newest recorded on this round.** A fresh evidence directory
   starts again at run 1, so on a round that already holds run 2 it is refused; continue the
   directory with `rerun.py` instead.
5. **Copies the files the document names** beside the store, into a folder for this run, so that
   neither a later run from the same directory nor the end of a session takes them away. A list
   in that folder, `review-desk-files.json`, holds each file's SHA-256. One that is not there is
   named, and the run is recorded without it. From another Mac the run is refused instead, because
   the file may only not have arrived. **When the same run already has a copy of that file,
   it is refused**, and the run stays as it was: the copy may be the only one left. To add only the
   address of its page, give the run's own copy as `--dir`; the refusal names it. An old copy goes
   last, after the new one and its row are on the disk. A file marked `may_have_changed` keeps its
   mark when the same file is recorded again. **Another file is a new one only when the document
   is another one too**: the same document with another picture is the same run, so that picture is
   marked. A file that could not be checked is marked as well, because the list has no word for a
   doubt whose reason is not known.
6. Upserts the row.
7. Prints the row and that list as JSON with `--json`.

**`review-desk evidence gather`** does step 5 for the runs recorded before it existed. Each run
changes whole or not at all, and only its `dir`; nothing changes in the old directory. Every call
lists every run, so a second one gives the same answer. The `outcome` of a run is `copied`,
`already_copied`, `names_no_file` or `none_there`. The last one leaves its row alone, because the
disk may only be away. **A run with a file that cannot be looked at is `failed`**, with the reason
in `why`, and stays as it was. The others are still copied, the command ends with 2, and the next
call tries that run again. Once a run is `copied`, a file that was missing is not looked for again.

| `state` | The file |
|---|---|
| `kept` | copied |
| `may_have_changed` | copied, but its time is later than the record of its run. A later run may have written over it, and there is no older checksum to tell |
| `not_kept` | not copied; `why` says the reason |

**The page says it under each picture that may have changed**, from
`files_that_may_have_changed` in `GET …/evidence/{run}`. A run without copies is judged by the
times of its files as they are now. `files_not_checked` names those of which it cannot be told:
every file when the list of the run's copies cannot be read, and one that cannot be looked at.
Under these the page says that it could not check.

`review-desk evidence show --review N [--run K] [--json]` reads it back. The worker uses it
to cite ids it knows are recorded.

### Rounds and runs

A surgical re-run happens because a new commit arrived. **Where it is recorded depends on whether
the review was posted in between** (DEV-962): a push to an unposted round moves that round's head,
so runs 1 and 2 sit on one round; a push after posting opens the next round, so run 2 sits on
round 2. The document carries every run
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
| **Understanding · *Ticket against what was built*** (S21) | A *Proof* column: each criterion's E-ids, or *not run*. *Observed* comes from the run when the review recorded none. A recorded criterion always wins. It is matched to the run's by the `AC-n` it names (review-craft asks for that from Locus `7f28f87`), else by position, only when the two lists are the same length | `document.acceptance`, `matrix` |
| **Understanding · new band *Spec against ticket*** (S21) | One row per drift: *Dropped*, *Beyond the ticket*, *Mistranslated*, *Decided otherwise*, with the ids it joins (`spec §4.2 → —`), one plain line and its proof (`trace_notes[].evidence`, from Locus `7f28f87`; drawn when present). *Consistent* notes are not drawn | `trace_notes` |
| **Understanding · waits on** | A row or criterion that names `blocked_by` says *Waits on BAKE-40* beside its status, which stays what it is. A criterion waits on the `blocked_by` of every open row that shares one of its requirements (ticket or spec ids); a met one waits on nothing | `matrix[].blocked_by` |
| **Understanding · *Not verified*** (S21) | `plan.not_run` lines and not-run rows appended under the review's own, ending *From the evidence run* | `plan.not_run`, `matrix` |
| **Understanding · new band *Workflows, as driven*** (S21) | One card per flow: its name, status and criterion, then its steps as a strip of screen thumbnails with E-id and caption. A flow whose rows include one not met is washed red, and the last screen a not-met row cites is outlined. A thumbnail opens the page at its E-id | `flows[]`, `flows[].steps[].evidence`, `evidence[]` (kind `screenshot`) |
| **Findings · list** (S22) | A picture mark on a row whose finding cites a screenshot | `finding.evidence_ids` |
| **Findings · selected finding** (S22, S22b) | Under the code, *From the evidence run*. First *Comes from*: the matrix rows the finding rests on, with their status, then the ticket criteria and spec drifts on those rows' requirements, so the finding reads back to the requirement it breaks. Then **every screenshot it cites**, framed, captioned with its id and run, with the run's `observed` line in red; a picture opens at full size. A request, query, log or command it cites is a dark card (S22b): a request's line and the head of its body, a query's rows as a table, a log's lines, at most 12 lines with the rest counted and left to the page. A recording, a file or an id the run does not hold is an id. *Open E-n* goes to the page at the first cited id. A file that will not load reads *File no longer on this machine* and keeps its link. The basis reads *Ran*, and the headline counts it as reproduced | `finding.evidence_ids`, `evidence[]`, `findings[].matrix`, `matrix[]`, `acceptance[]`, `trace_notes[]` |
| **Findings · which rows** (S22) | The rows are those of the run finding the finding names (`run F-3` in any of its words, as review-craft writes it since Locus `1f46158`); failing that, those of the run finding that shares the most of the finding's ids; with none, the rows that cite the most of them. Not every row that cites any: a screen like the table on load is cited by half the matrix, and tying a finding to all of it ties it to nothing | finding text, `findings[].evidence`, `findings[].matrix`, `matrix[].evidence` |
| **Draft · GitHub preview** (S25) | The body itself carries each attached screenshot under its finding's prose, as `![E-n · caption](raw pr-assets address)` and a `<sub>E-n · run N at sha</sub>` line, inline comments too, so the address is part of what is signed off. The rendered preview draws the image from this machine's copy until it is posted (the *Markdown* view keeps the address). A note at the head of the preview says which ids signing off commits, to which folder of which repository, and that nothing is pushed before. A check, *Screenshots, checked for secrets*, counts the distinct images to attach and names every one that is not, with why: a credential in its item (by where it is, never its value) or its file gone. A refused image is left out of the body and never committed | `finding.evidence_ids`, `evidence[]`, `runs[]`, `DraftDetail.screenshots` |
| **Overview · stale banner** (S23) | When the round's head is not the run's head: which commit moved, which files the run's flows touch, and how many rows and flows a re-run would repeat. The band's numbers go grey | `flows[].touches` against the round's changed files |

**Every E-id links to the page**, at `<artifact_url>#E-12`, which opens the item in the page's
lightbox with what cites it. Review Desk draws one card per cited item and never a gallery.

**Media for that card is served from `dir`, by the local server only**, at
`GET /reviews/{id}/evidence/{run}/files/{path}`. The path must resolve inside `dir`. Anything
else is a 404, as is a review whose `dir` has been moved or cleaned. The card then reads
*File no longer on this machine* and still links to the page, which keeps its own copy.

**Stale.** When the round has no run of its own, `getReview.evidence` returns the newest run of
the nearest earlier round that has one. Either way `stale` is true when that run's `head_sha` is
not the round's head now, and `stale_rows` names the rows `rerun.py plan` would repeat: every
open row, every row an open finding cites, and every row a flow covers when its `touches` match a
changed file. The changed files are the commits the session recorded with `round commits`.
**When none are recorded, `stale_files` is null, not empty**, the rows are the open ones only, and
the banner says the files are not known.

## Contract changes (all additive)

| Operation / schema | Change |
|---|---|
| `GET /reviews/{id}/evidence` | new: the review's runs, newest first, as `EvidenceRunSummary` (the counted columns, no document) |
| `GET /reviews/{id}/evidence/{run}` | new: `EvidenceRun`, whose `document` is `$ref` to the vendored `evidence-run.v1.schema.json` |
| `GET /reviews/{id}/evidence/{run}/files/{path}` | new: the file, by content type, under `Content-Security-Policy: sandbox`. **Only a path the document names** as an item's `file` or `thumb` is served, and only while it resolves inside `dir`, links followed; anything else is 404 |
| `getReview` | adds `evidence: EvidenceRunSummary \| null`, the review's newest run, with `stale: bool`, `stale_rows: string[]`, `stale_flows: string[]` and `stale_files: string[] \| null` (above), so Overview needs no second call |
| `Finding` | adds `evidence_ids: string[]`, empty by default. `finding add` and `finding edit` take `--evidence E-14` (repeatable); `finding edit` is new, changes only this, and replaces the list. `carry_finding` copies them with the finding. `harvest` leaves it alone. An id the run does not hold is refused, `unknown_parent`, and so is any id before a run is recorded |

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
10. After a push and before a re-run, on the same unposted round or on round 2, Overview shows the stale banner naming the rows in
    `stale_rows`, and the band's numbers are grey.
11. Understanding draws one *Workflows, as driven* card per flow, with one thumbnail per step
    screenshot, and the not-met flow's failing screen outlined.
12. A finding citing a screenshot shows it under the code; one citing only a DB or log item
    shows that record instead, and no image.
13. Signing off a draft with one cited screenshot attaches exactly that image to the posted
    review; until sign-off nothing is pushed or uploaded. The image is committed to
    `pr-assets/<folder>/E-12-….png` and the review links it raw.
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
| 7 | Draft: screenshots in the GitHub preview, the secrets check, and committing them to `pr-assets` at sign-off (S25) | review-desk | 5 |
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

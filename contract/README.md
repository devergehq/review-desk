# The Review Desk local API contract

This directory is the agreement between the local Rust server and the Nuxt dashboard. It
holds no implementation of either.

| File | What it is |
|---|---|
| `openapi.yaml` | OpenAPI 3.1 for the local JSON API. 36 operations. |
| `evidence-run.v1.schema.json` | Locus's `evidence-run/v1`, vendored. Never edited here: see below. |
| `examples/` | One example response per endpoint, one request body per write, and the error shape. A `.<variant>.` form adds a second shape where one example cannot show an optional field both present and absent. `getReview.response.round-two.json` is the second round of the same pull request as the canonical one. |
| `validate-examples.mjs` | Checks every example against its schema, and fails when an endpoint has no example. |

**Every example that carries `findings[]` carries the whole of a finding**, the canonical
file and each `.<variant>.` form alike, because `Finding` is `additionalProperties: false`
and `validate-examples.mjs` checks a variant against the same schema. A variant added for
one optional field still has to show every other — a `getReview` variant written to
demonstrate an absent `brief.provenance` needs the finding fields too, or the check goes
red on a file whose own subject never changed.
| `redocly.yaml` | Lint configuration, including the one rule turned off and why. |
| `package.json` | The pinned tooling the checks run on. |

Written for DEV-854. The design it serves is in the Review Desk project brief; the store
it reads from is DEV-850, merged to `master` as pull requests #1 and #2 on 8 October 2026.

## Running the checks

```bash
cd contract
npm ci
npm run lint       # redocly lint openapi.yaml
npm run validate   # node validate-examples.mjs
npm test           # both
```

`.github/workflows/contract.yml` runs the same two commands on every pull request that
touches `contract/`.

**`npm run lint` reports two warnings and exits 0.** Both are `operation-4xx-response`
against `getInbox` and `listRepos`, which take no input and so have no 4xx to declare. The
rule is left on because it is doing real work on the other twenty-two operations — including
`listReviewTimings`, which takes a repository and therefore declares a 400 like every other
read that takes one. CI gates on errors, which is what redocly exits non-zero for.

## The vendored evidence schema

`evidence-run.v1.schema.json` is a copy of the schema Locus's `evidence-run` skill writes to.
Review Desk validates every `evidence put` against it and serves the document unchanged.

| | |
|---|---|
| `$id` | `https://github.com/devergehq/locus/skills/evidence-run/schema/evidence-run.v1.schema.json` |
| Taken from | `devergehq/locus` at `3225f41` (PR #135), 22 December 2026 |
| sha256 | `0b4103d817c852ba9d3c5cfc07f1abe15283a906a2f797cfb21e26116e23e797` |

A test in `crates/store/tests/evidence_runs.rs` fails when the file and the hash disagree. To
take a newer one, copy it from Locus and change both rows. A v2 is a new file beside this one.

## Who may change the record

**The server is on the loopback interface only. Reaching it is enough to read, and every
change needs the developer's cookie as well** (DEV-1346, DEV-1643). Every operation that is
not a `GET` carries `security: developerCookie`, except `signIn`, which is how a browser gets
the cookie. The document's top-level `security: [{}]` says that reads are open. That is why
`redocly.yaml` turns `security-defined` back on: it was off while the honest statement was
"no auth".

The cookie comes from `signIn`, which spends a one-time token. `review-desk serve` prints it,
as the URL's fragment, to its own terminal and nowhere else. Run by the Millryte app, nothing
is printed: the app is given a new token each time the developer clicks Review Desk in its
menu. The four
sign-offs also carry what the page was shown: `ShownDraft`, or the brief's `sha256`. A record
that has moved since is a `409` `changed_since_shown` that writes nothing.

**What this does not stop.** Code running as the developer can read the browser's cookies
or the terminal's scrollback. The cookie stops an agent changing the record with one `curl`;
it does not stop one set on stealing a cookie. The bind still matters as much as it did:
binding `0.0.0.0`, tunnelling the port, or running on a shared machine makes the whole
record readable by anyone who can reach it.

**Two paths are at the root, outside this document**, because they are about the running
program and not the record: `GET /health` and `POST /use`. The README's "Run by the Millryte
app" describes both.

## Conventions

| Rule | How it shows up |
|---|---|
| Times are RFC 3339 in UTC | Every time field is `type: string, format: date-time`, with a `Z` offset. The store holds integer epoch seconds; the server converts here. |
| Foreign identifiers are opaque | `ForeignId` — the Allele session, ledger entry, GitHub review and Linear ticket are strings Review Desk stores and never parses. |
| One error shape | `Error`, with `code` from a closed set, a `message` for a person, and `field`/`expected` when one value caused the refusal. |
| Refused and broken are distinguishable | `store_unavailable` is the only code meaning Review Desk is broken — the HTTP equivalent of DEV-851's exit code 2. Every other code means the request was understood and refused. A caller branches on `code`, never on the message. |
| Nothing **posts** to GitHub | No operation writes to GitHub. Approving a draft sets a status; the review session reads it and posts. One operation *reads* GitHub — `POST /reviews` resolves a head commit when the caller omits one — and that is the only one. |
| Review Desk's own ids are integers | Review id, finding `seq` and rule id, matching `crates/store/src/model.rs`. |
| Null is not zero | A count the store cannot yet answer is `null`. Zero is a measurement; null is the absence of one. |
| Durations are whole seconds | Every `*_seconds` field is an integer, never formatted text: "17 min" is the screen's decision. Null is a duration the record cannot answer — for a review from before DEV-890 that is most of them, and a nought there would say the review took no time at all. |
| The store stamps every time | No request body and no command argument carries a time. A duration a caller could supply is a duration that could be backdated, so the store reads its own clock — `crates/store/src/clock.rs`. |
| A derived field states how it is derived | `Rule.stale` is the one with a threshold in it — no finding has cited the rule for 60 days and it has not been deferred past today — so the number is written in `openapi.yaml` and the server's constant is tied to it by `crates/server/tests/staleness.rs`. It was undefined until DEV-862, and the server used 60 days because a mockup said so. |

`F1` and `R-09` are display keys, derived rather than stored: `F` plus the finding's `seq`,
and `R-` plus the rule's `id` zero-padded to two digits. The server derives them so the
dashboard never computes an identifier.

## Screen to endpoint

Each screen is one GET. The dashboard does no joining.

| Screen | Reads | Writes |
|---|---|---|
| Inbox | `GET /inbox` | `POST /reviews` |
| Reviews | `GET /reviews?repo=&show=` | — |
| One review | `GET /reviews/{reviewId}` | `POST /reviews/{reviewId}/brief/confirm`, `PATCH /reviews/{reviewId}/findings/{seq}`, `POST /reviews/{reviewId}/findings/{seq}/decide`, `POST …/dismiss`, `POST …/restore`, `DELETE /reviews/{reviewId}` |
| — not a screen | `GET /reviews/{reviewId}/brief/problem-statement` | — |
| — not a screen | `GET /timings` | — |
| Draft preview | `GET /reviews/{reviewId}/draft`, `GET …/draft/versions` | `PUT …/draft`, `POST …/draft/versions/{version}/bring-back`, `POST …/findings/{seq}/decide`, `POST …/draft/approve`, `POST …/draft/ticket-and-approve`, `POST …/draft/send-back`, `POST …/held-back/ticket` |
| Rules | `GET /rules?repo=`, `GET /repos` | `POST /rules/{ruleId}/promote`, `/dismiss`, `/retire`, `/defer` |

The Inbox's `POST /reviews` is a write that DEV-854's own table records as "—". The
mockup has a "Start a review" field and a button, and DEV-855 lists it too, so the
endpoint exists. Flagged rather than quietly dropped.

**`GET /timings` is read by no screen either.** It serves every finished review's timings
in one read so that statistics can be computed from it, and DEV-890 deliberately builds no
statistics page: averages, a window and a chart are somebody's later decision, and a server
that had already made them would have decided it. One review's own figures reach the screen
through `GET /reviews/{reviewId}`.

**`GET …/brief/problem-statement` is the one operation no screen reads**, and it is in the
contract rather than only on the command line because a session may be running anywhere.
It serves the problem half of a brief and nothing of the change, which is what a blind
options pass may be shown. See "The brief, by page" below.

## Every visible datum, by screen

The tables map **field kinds**, not the mockups' sample values: "#407" and "#412" are both
`pull_request.pr`, and "F1 · A retried delivery…" is `findings[].key` and `.claim`.

Page chrome is front-end copy and intentionally absent from the API. So that a deliberate
omission is distinguishable from an oversight, it is all of: the product name, the "Sample
data" badge, the navigation, the group and section headings, the summary tiles' captions
("findings matched on the last replay", "reviews that went in a circle", "cap of 20 per
repository" apart from its number), and these fixed sentences —

- "Nothing has been posted. This is what GitHub will show."
- "Starts with the problem brief. No findings are written until you confirm it."
- "Saved as feedback when you approve. Three edits of the same kind become a proposed rule."
- "The review session posts it under your name, with no bot banner."
- "written before the diff was read"
- "Waiting for a session", and beside it either "no session is working on it" or "no round
  has been opened", on a row the queue draws under "Requested, not started" — the group is
  *no other group holds this*, so there is no field for the row to word itself from and
  none is wanted. **Which of the two sentences is a reading of `review_id`**: a round
  nobody is working on, or a review GitHub asked for that no round exists of
- "Every rule names the failure it prevents. A preference with no consequence does not qualify."

Everything else on the five screens is below.

### Inbox — `GET /inbox`, example `examples/getInbox.response.json`

| On the mockup | Field |
|---|---|
| "7 items across 2 repositories" | `totals.items`, `totals.repos` |
| "Confirm the problem · 1" | length of `briefs_to_confirm` |
| "#412" | `briefs_to_confirm[].pull_request.pr` |
| "Retry failed webhook deliveries" | `briefs_to_confirm[].pull_request.title` |
| "acme/portal" | `briefs_to_confirm[].pull_request.repo` |
| "ABC-231" | `ticket_id`, on whichever of the five arrays about a review put the row there |
| "ABC-231" as a link on the row | `ticket_url` on the same item — the address, when the record has one |
| "brief ready 6 min ago" | `briefs_to_confirm[].brief_ready_at` — step 2's time, else the brief's own |
| "nothing else runs until you confirm" | `briefs_to_confirm[].blocks_later_layers` |
| "Approve a draft · 2" | length of `drafts_to_approve` |
| "round 1" | `drafts_to_approve[].round` |
| "1 blocker, 2 should" | `drafts_to_approve[].severities` |
| "4 nits held back for a ticket" | `drafts_to_approve[].held_back` |
| "delta since your last review" | `drafts_to_approve[].is_delta` |
| "ready 20 min ago" | `drafts_to_approve[].draft_ready_at` |
| "Author replied · 1" | length of `author_replies` |
| "finding F2 rejected with a reason" | `author_replies[].events[]` — `finding_key`, `kind: rejected`, `detail` |
| "F1 fixed in a later commit" | `author_replies[].events[]` — `kind: code_changed_after` |
| "replied 2 hours ago" | `author_replies[].replied_at` |
| "Your PRs with no reviewer · 2" | length of `own_prs_without_reviewer` |
| "open 3 days" | `own_prs_without_reviewer[].opened_at` |
| "description lint passes" | `own_prs_without_reviewer[].description_lint.passes` |
| "description is 2.3× its budget" | `own_prs_without_reviewer[].description_lint.budget_ratio` |
| "Proposed rule · 1" | length of `proposed_rules` |
| the rule's sentence | `proposed_rules[].statement` |
| "You cut this kind of finding from 5 of the last 5 drafts…" | `proposed_rules[].why_proposed` |
| "Requested, not started · 2" | length of `awaiting_session` |
| "2 days ago" on a not-started row | `awaiting_session[].requested_at` — when the round was opened, or when GitHub asked for a review no round exists of; never null for either |
| the ticket on a not-started row, named and linked | `awaiting_session[].ticket_id`, `.ticket_url` — a row here is drawn nowhere else, so this is the only item it can take a ticket from; null on a request, which has no round to carry one |
| "round 1" on a not-started row, and no round at all on another | `awaiting_session[].round` — null exactly when `review_id` is |
| a not-started row that links its round, and one that links only its pull request | `awaiting_session[].review_id` — the field that says which of the two kinds the row is. Null is a review GitHub asked for and no session has started: no round, no title, no ticket, and the pull request is the whole of the way out |
| "In progress · 2" | length of `in_progress` |
| "Layer 5 of 7 · code review" | `in_progress[].layer_number`, `.layers_total`, `.layer_name` |
| the ticket on an agent row, named and linked | `in_progress[].ticket_id`, `.ticket_url` — a review here may be in no other array, so it draws its own row |
| "session alive" | `in_progress[].session_alive` |
| "running 20 min" | `in_progress[].in_state_since` |
| "last activity 4 min ago" | `in_progress[].last_activity_at` |
| the progress bar's fill | derived from `layer_number / layers_total` |
| "Handled without you this week" | `handled_without_you.window_days` |
| "9 description problems caught by the CI check" | `handled_without_you.description_problems_caught` |
| "11 nits filed as 3 tickets for an agent" | `handled_without_you.nits_filed`, `.nit_tickets` |
| the "Paste a pull request link" field | `StartReviewRequest.pr_url` |

### One review — `GET /reviews/{reviewId}`, example `examples/getReview.response.json`

| On the mockup | Field |
|---|---|
| "#412" | `review.pr` |
| "Retry failed webhook deliveries" | `review.title` |
| "acme/portal" | `review.repo` |
| "ticket ABC-231" | `review.ticket_id` |
| that id as a link in the header | `review.ticket_url` — the address, when the record has one; the id alone is drawn as text |
| "acme/portal · #412" as a link in the header | `review.repo` and `review.pr`, built into `https://github.com/{repo}/pull/{pr}` — never taken from a stored string |
| "round 1" | `review.round` |
| "head 3f9c2ab" | `review.head_sha` |
| "Updated for 3 commits since 8e1b6d3" | `head_updates.commits` and `.since_sha` — the sentence drops the count when `commits` is null, which is a round whose commits nobody recorded |
| "2 commits brought the base branch in" | `head_updates.base_only` |
| "Paused — the pull request is a draft" | `review.out_of_play`, with `.out_of_play_at` for since when |
| "214 changed lines" | `review.changed_lines` |
| the seven layer chips | `layers[].number`, `.name`, `.state`, `.detail` |
| the card of facts beside a step | `layers[].facts[]` — `label`, `value` |
| the chip's dark / dashed / plain styling | `layers[].state` — `waiting_on_you` and `running` are current, `pending` is not started |
| "17 min" under a finished step | `layers[].seconds` |
| "ran twice · 10 min, then 6 min" | `layers[].runs[]` — `state`, `started_at`, `finished_at`, `seconds` |
| "34 min with the agent" | `timings.with_the_agent_seconds` — requested to draft ready, less the developer's own time inside that span |
| "10 min waiting on you" | `timings.waiting_on_you_seconds` |
| "requested at 10:31" | `timings.requested_at` |
| "draft ready at 11:21" | `timings.draft_ready_at` |
| the problem paragraph | `brief.problem` |
| "from the ticket and the code · you corrected one sentence" | `brief.provenance` |
| the three-box diagram | `brief.diagram`, as mermaid source |
| "A · Retry inside the request" | `brief.options[].key`, `.title` |
| "For:" / "Against:" | `brief.options[].argument_for`, `.argument_against` |
| the "What they built" badge | `brief.options[].chosen` |
| "Verdict: …" | `brief.approach_verdict` |
| "3 in the draft · 2 held back · 1 suppressed" | `finding_dispositions` |
| the Blocker / Should / Nit pill | `findings[].severity` |
| "F1" | `findings[].key` |
| "A retried delivery is sent without an idempotency key" | `findings[].claim` |
| "jobs/DeliverWebhook.php:58" | `findings[].file`, `.line` |
| "lens: sibling diff" | `findings[].lens` |
| "evidence: throwaway test, 2 deliveries for 1 event" | `findings[].evidence` |
| "same ruling as R-09" | `findings[].rule_key`, `.rule_id` |
| "In draft" / "Suppressed" | `findings[].disposition` |
| "Held back · ticket" | `findings[].disposition` plus `nit_ticket.status` |
| "No consequence named · matches a proposed rule…" | `findings[].disposition_reason` |
| "jobs/DeliverWebhook.php · lines 56 to 63, as changed" | `findings[].hunk.file`, and the range derived from `.hunk.start_line` and the markers |
| the code rows, each with its `+`, `−` or blank gutter | `findings[].hunk.lines[].marker`, `.text` |
| the number beside each code row, blank on a removal | `findings[].hunk.lines[].line` |
| "Comment on line 58, as it will post" | `findings[].flagged_line` |
| the comment under that line | `findings[].inline_comment` |
| the "Why it matters" paragraph | `findings[].why_it_matters` |
| the "How we know" block | `findings[].proof` |
| the caption under that block | `findings[].proof_note` |
| the "Reproduced" badge, and its absence | `findings[].verification` |
| the "What would fix it" sentence | `findings[].suggested_fix` |
| the monospace lines under it | `findings[].fix_references` |
| the "Not checked" paragraph | `not_checked` |
| that an "Open draft" link is shown at all | `draft_status` |
| which of the three layer-2 cards is shown | `brief.confirmed` and `brief.confirmation_required` |
| "Confirmation not required. The session recorded this brief as needing none: …" | `brief.confirmation_not_required_because` |
| "Round 1 · posted 6 Oct as Request changes · 5 findings" | `rounds[].round`, `.posted_at`, `.event`, `.findings` |
| "The author came back · 3 commits · 3 replies · 2 threads resolved" | `rounds[].replies`, `.threads_resolved`, and the **next** round's `.commits` — see below |
| "Round 2 · this draft · 2 fixed · 2 still open · 1 new" | `rounds[].statuses` |
| "Round 2 of 3", and a link to the same step of each other round | `review.round` and the length of `rounds[]`, then `rounds[].review_id`, `.posted_at`, `.head_sha` |
| "The last brief before this round was written in round 1." | `rounds[].brief_written`, with `.review_id` for the link |
| "What changed since round 1" | `commits_since_previous_round[].sha`, `.summary`, `.files` |
| "Fixed · 2 · nothing to post" | `findings[].round_status` |
| "Checked. Their new test fails with the fix reverted." | `findings[].round_status_checked` |
| the `a41c9e2` chip on a fixed finding | `findings[].round_status_commit` |
| who decided a status | `findings[].round_status_by` |
| "raised in round 1" | `findings[].continues_round`, linked by `.continues_review_id` |
| "open for 2 rounds" | `findings[].rounds_open` |
| "Introduced by a41c9e2, the commit that fixed F1" | `findings[].introduced_by_commit`, `.introduced_by_seq`, `.introduced_by_key` |
| "Late" | `findings[].late` |
| "Went to ticket ABC-246 in round 1. Not part of this round." | `findings[].round_status` of `ticketed`, with `.round_status_checked` |

Board A2 of the approved designs (DEV-875) adds four sections to this screen, and every
datum on them is below. **All four are written by the agent through the command line** —
`review-desk provenance sources|criteria|changes|lint` — and no operation in this contract
writes any of them, because none of them is the developer's to decide. Review Desk reads no
ticket: what is served is what the session said it read.

| On board A2 | Field |
|---|---|
| "Read from" under the title | `sources[]` |
| the sources table under "Already decided" | `sources[].kind`, `.label`, `.status`, `.note`, `.link` |
| "Ticket ABC-231, Retry webhook deliveries for 24 hours" | `sources[].kind: ticket`, `.label`, `.link` |
| "The pull request description" | `sources[].kind: description` |
| "2 earlier comments on the pull request" | `sources[].kind: comment` |
| the three lines of the Lint section | `description_lint.results[]` |
| "Description length / 1,840 of 2,568 characters" | `description_lint.results[].label`, `.detail` |
| "1 Lint · Description passes" on the chip | `description_lint.passes`, derived from the results |
| "What the ticket asks for" | `criteria[]` |
| "ABC-231 on Linear" above it | `review.ticket_id` |
| the criterion's sentence | `criteria[].text` |
| "Met" / "Not met" / "Not in this PR" | `criteria[].status` |
| "DeliverWebhook.php:61" | `criteria[].file`, `.line` |
| "Finding F1" | `criteria[].finding_seq`, `.finding_key` |
| "The description says it follows in ABC-240" | `criteria[].note` |
| the "What they built" table | `coverage.files[]` |
| "jobs/DeliverWebhook.php" | `coverage.files[].path` |
| "The job now releases itself back to the queue…" | `coverage.files[].summary` |
| "+96 −22" | `coverage.files[].lines_added`, `.lines_removed` |
| "Read in full. Compared with 2 sibling senders." | `coverage.files[].checked`, `.how_checked` |
| "F1 , F2" in the Findings column | `coverage.files[].finding_seqs`, `.finding_keys` |
| the highlighted "resources/admin/** · Not reviewed." row | `coverage.files[].checked: not_reviewed`, with `.how_checked` as the reason |
| each chip's outcome line — "They built B, in 4 files" | `layers[].detail`, which already carried it |

### The two links in a review's header

**Built, and stored, by two different rules, and the difference is the point.**

| Link | Where its address comes from |
|---|---|
| the pull request | **built** by the client from `review.repo` and `review.pr`: `https://github.com/{repo}/pull/{pr}`. No field holds this address, because a stored copy could disagree with the two fields it was built from. |
| the ticket | **stored**, in `review.ticket_url`, because it cannot be built: `ticket_id` is a `ForeignId` and opaque by rule, and the tracker and its workspace are the calling session's knowledge. Only `https` is accepted, refused at the write with `invalid_value`. |

**A client checks `repo` before it builds that address, and does not take `RepoName` as a
promise about every row.** The pattern says what this server accepts and what a sound
database holds; a row written by a Review Desk that predated the pattern can still carry
something else, and `repo` is identity, so nothing can repair it. A name a client cannot
parse is **unlinkable, not impossible** — draw it as text. `web/app/utils/links.ts` is that
rule in the dashboard, and `ticketUrl` beside it makes the same argument for the field it
owns: a column is not a promise about every row in it.

Both open in a new tab with `rel="noopener noreferrer"`, and both say so to a screen
reader. The ticket's link draws the **id** as its text and never the address: a link whose
text is a URL is a link a reader has to parse, and the id is the thing they came for.

A review with `ticket_id` and no `ticket_url` draws the id as text. That is every review
opened before the field existed, and a client must not treat it as a broken link.

### Which commit a finding's link points at

**The review's head is where the review *is*. A finding's line was counted somewhere, and
until DEV-978 nothing said where.** A permalink is `blob/{sha}/{path}#L{line}`, and the
`{sha}` was `review.head_sha` — which drifts away from the line two ways. A carried finding
keeps the earlier round's numbering by design, and since DEV-962 an unposted round's head
moves without a new round opening. The two halves stopped being a pair and nothing said so:
the link resolved, looked right, and sent the reader to whatever is on line 40 now.

| What | Which commit |
|---|---|
| a finding's code link, and the index row in the posted body | `finding.line_sha` — the commit that line was measured on |
| a finding whose `line_sha` is null | `review.head_sha`, exactly as before. **Nothing is invented for it**: a client says the commit was not recorded, and does not say the line was never measured — the line was measured, and what is missing is which commit on |
| a finding that names **no file** | neither. There is nothing in the code to point at, so the row links the pull request. **The condition is the file and not the line**: a finding with a file and no line still links `blob/{sha}/{path}`, so it still has a commit |
| where the inline thread lands | GitHub's. It anchors `path` + `line` + `RIGHT` against the pull request's head, which is why `DraftThread.line_sha` is handed over — **as a fact, not as a `commit_id`** |

`line_sha` is **the writing session's to state and is never derived**. The head is not a
safe default for it: a session reads the diff at one commit for some minutes while the
author pushes, DEV-962 moves the round under it, and a derived value would then assert a
commit nobody measured anything on. The same reason nothing is backfilled — a row written
before the column says it does not know, and that is the honest answer rather than a
reconstruction of one. `title` is null until something writes one for exactly this reason.

**One commit covers `line`, `flagged_line` and the `hunk`.** All three are written in one
call and carried together, so they share one measurement; a second commit on the hunk would
be a second chance for them to disagree about a thing that happened once.

**Compare it with a head by prefix, not by equality.** `head_sha` may be full or
abbreviated and so may this, so the same commit can be written two lengths. Compare on the
shorter of the two, lowercased.

**"A short outcome line per layer" needed no new field.** DEV-875 lists it among what a
review gains; `layers[].detail` has been exactly that line since DEV-854, is written by
`review-desk layer set --detail`, and is served here. A second field for one fact is the
disagreement the next section exists to prevent, so there is one, and
`crates/server/tests/provenance.rs` asserts the round trip rather than a comment claiming
it.

### The brief, by page

Patrick approved a page per step on 10 October 2026 — Understand, Alternatives, Solution —
and the brief of three free-text fields could feed none of them. DEV-882 gave it a
structure. **This table is which field feeds which page**, and it is the one the three
issues that build on it read: DEV-885 draws the pages, DEV-883 writes the record, DEV-884
lints it.

Every field is **plain text**. The pages interpolate and never use `v-html`.

**The three pages are one page since 16 October 2026**, so the Page column reads as which
**band** of it draws the field: Understand is "what was wrong", Alternatives is "what was
chosen", Solution is "what was built". The three addresses all draw the whole page, and
nothing about the contract changed — the table below is unaltered, and `app/components`
holds the bands.

| # | Page | What it draws | Field |
|---|---|---|---|
| 1 | Understand | the headline sentence | `brief.headline` |
| 2 | Understand | the **before** flow, rows of one to three boxes | `brief.flow_before[][]`, captioned by `brief.flow_before_caption` |
| 3 | Understand | the **after** flow, same shape | `brief.flow_after[][]`, captioned by `brief.flow_after_caption` |
| 4 | Understand | the numbered marks on the boxes | `brief.problems[].number`, referenced by `flow_before[][].problem` and `flow_after[][].problem` |
| 5 | Understand | "Was wrong" and "Now", one line each | `brief.problems[].was_wrong`, `.now_fixed` |
| 5 | Understand | the named detail behind a click, split | `brief.problems[].detail_title`, `.detail_before[]`, `.detail_after[]` |
| 5 | Alternatives | what heads a problem's matrix column | `brief.problems[].label`, else the number alone |
| 6 | Understand | the one small supporting table | `brief.support_table.title`, `.columns[]`, `.rows[][]` |
| 7 | Understand | how the system works today, in plain words | `brief.how_it_works_today` |
| 8 | Alternatives | the matrix: a verdict per option per problem | `brief.options[].verdicts[].problem`, `.verdict`, `.why` |
| 9 | Alternatives | the "Ticket" and "Blind" badges | `brief.options[].proposed_by` |
| 10 | Alternatives | the blind pass: what it was given, its pick, its questions, what it looked up | `brief.blind_pass.given`, `.pick_key`, `.pick_why`, `.questions[]`, `.looked_up` |
| 10 | Alternatives | whether to draw the blind column at all | `brief.blind_pass_state` |
| 11 | Solution | the change in parts, as rows of one table | `brief.parts[].title`, `.one_line`, `.lines_added`, `.lines_removed` |
| 11 | Solution | the part's full summary, inside its opened row | `brief.parts[].summary` |
| 11 | Solution | a part's files, with what the change did to each | `brief.parts[].files[].path`, `.lines_added`, `.lines_removed`, `.in_diff` |
| 11 | Solution | the named problem tags on a part's row | `brief.parts[].fixes[]`, `brief.problems[].label` |
| 11 | Solution | which findings sit on which part | **derived**: the review's findings whose `file` is one of `brief.parts[].files[].path`. **The first part that claims the path**, so a finding belongs to one part and is counted once |
| 11 | Solution | the findings no part accounts for | **derived**: the rest of them |
| 12 | Solution | where the ticket left a choice | `brief.open_choices[].left_open`, `.chosen`, `.why`, `.departs_from_ticket` |
| 12 | Solution | where the description and the code disagree | `brief.disagreements[].description_says`, `.code_does`, `.finding_seq` |

Five things about that table are decisions rather than consequences.

1. **A flow is nested, not numbered.** `flow_before` is a list of rows and a row is a list
   of one to three boxes, so a split row is a row of two and nothing has to carry a layout
   number. Three is the cap, in the schema: the page draws a row as a grid inside one
   column, and a fourth box is a row that does not fit.
2. **`problems[].number` is the brief's one internal identity**, and the only number a
   caller assigns. A flow box, an option verdict or a solution part naming a number no
   problem carries is refused on the way in, with the field and the number in the message.
   **`problems[].label` is the only other thing a page may head a column with**, and it is
   optional: DEV-892 added it because the Alternatives matrix was heading each column with
   the whole `was_wrong` sentence, which wrapped ten lines deep on a real review. With no
   label the heading is the number alone and the sentence is one click away — never the
   sentence as a heading.
3. **`in_diff: false` is how a part claims a file the pull request did not change.** Two
   findings on the review this came from sat in files outside the diff, and a part that
   could not name them would leave those findings belonging to no part. Such a file has no
   lines added or removed, which is what being outside the diff means.
4. **A disagreement must name a finding; an open choice need not.** DEV-875's rule again: a
   brief that says the description claims one thing and the code does another, and raises
   nothing about it, posts a review that never mentions it. An open choice is a choice, not
   a fault.
5. **`blind_pass_state` is derived**, from the blind pass's presence and the options'
   `proposed_by` together. `not_run`, `ran_and_found_nothing` and `ran` are three different
   things for the page to draw, and a stored answer could sit above an option list that
   contradicts it.

**Review Desk runs no blind pass.** `blind_pass` is what a session reported running;
`given` and `looked_up` are the session's own words, and nothing here can check either.

**Which is why there is a read for the problem half.**
`GET /reviews/{reviewId}/brief/problem-statement` serves rows 2, 4 and 7 and the
`was_wrong` line of row 5, and nothing else — not `label` either, which names a problem for
a column heading and is no use to a pass that reads sentences — so a session can hand a problem to an
independent pass without handing it the answer. The absences are each argued in `openapi.yaml`; the shortest version
is that the headline states the answer, the after flow and `now_fixed` *are* the change, row
5's detail travels as a pair, and the superseded `diagram` held both flows at once with no
way to separate them.

### A brief written before any of this

A brief that recorded none of it — `problem`, `diagram`, `provenance` and options with a
paragraph each way — reads back exactly as it did. Every new array is served **empty** and
every new string **null**, the way `sources` and `criteria` are for a review that recorded
no provenance, and `proposed_by` reads `ticket` on every option already on the record:
Review Desk runs no blind pass and nothing had run one when those options were written, so
there is nowhere else they could have come from.

### What was not looked at: one answer, never two

A review can hold two records of its coverage. `review.not_checked` is one sentence,
stored since DEV-854 and carried into the posted review. `coverage.files` is the per-file
change map, with a row per area that was not reviewed. **DEV-875 makes the table the source
for coverage and keeps the sentence for the posted review**, and a document that served
both as coverage would let a screen render them side by side saying different things.

So the contract answers the question once, in `coverage.source`:

| `coverage.source` | What the review has | What a screen renders | `not_checked` |
|---|---|---|---|
| `files` | a change map | `coverage.files`, with the `not_reviewed` rows highlighted | **null** |
| `sentence` | no change map, a sentence | `not_checked` | the sentence |
| `none` | neither | no coverage section | null |

Three things make this hold rather than merely ask for it:

1. **`coverage.source` is derived, never stored**, by one function in
   `crates/server/src/wire.rs`. There is nowhere for a second opinion to live.
2. **`not_checked` is served only when it *is* the coverage record.** When the change map
   exists the field is null — not deleted, not emptied; it is still in the store and the
   session that writes the draft body reads it back through `review-desk review show`. A
   page that ignores `coverage.source` and renders both fields anyway still cannot show a
   contradiction, because exactly one of them is ever populated.
3. **The highlighted rows are not a second list.** A screen filters `coverage.files` on
   `checked == "not_reviewed"`. A `coverage.not_reviewed` array would be a copy, and a copy
   is a thing that can differ.

`crates/server/tests/provenance.rs` holds the three states and the transition between them.

### Where the per-file findings come from

`coverage.files[].finding_seqs` is **derived from the review's findings by path**, not
stored against the entry. That is what makes DEV-875's "the per-file entries and the
review's findings agree: a finding listed on a file exists and points at that file" true by
construction: there is one copy of the join and it is the findings themselves. A finding
added after the change map was written appears on its file's row without the map being
rewritten, and an area recorded as `not_reviewed` has none.

It is the same argument `nit_ticket.finding_seqs` makes for reading the held-back nits from
the dispositions rather than storing them against the ticket.

`finding_severities` is also served, for a caller that wants the Inbox's "1 blocker, 2
should" wording on this screen.

**Layer 2 has three states, not two.** `confirmed` true is a brief the developer signed.
`confirmed` false with `confirmation_required` true is one they are being asked to sign, and
is the only one of the three that appears in the Inbox's `briefs_to_confirm`. `confirmed`
false with `confirmation_required` false is a brief an agent recorded as needing no
confirmation — settled, unsigned, in nobody's queue, and the screen must say so rather than
offering the button. The reason is required whenever the flag is false; the threshold behind
it is the caller's and Review Desk does not hold it.

#### A finding's title

Added by DEV-878, which is where board A8 draws one finding per row.

| Field | What it is |
|---|---|
| `title` | The one line the row carries — "A retried delivery carries no idempotency key". `null` when nothing has titled this finding, which is every finding written before migration 11. No maximum length; the empty string is refused. |

**`null` is the normal state and the page has a different rendering for it.** Nothing writes
a title yet, so a finding with none shows its `claim` clamped to two lines. Defaulting the
title from the claim would be a 56-word "title" — the length a claim actually ran to on the
review A8 was drawn from — that no client could tell from a real one.

**It is not `DraftSection.title`.** That is the heading the body posts, and it exists only
once a draft has been written; this is read before that. `decideFinding`'s `rewrite` changes
the block's title and leaves this alone, which is correct: the developer rewriting what gets
posted is not the same act as naming the finding.

#### What a finding is about — the hunk, the comment, the proof and the fix

Added by DEV-874, which is where boards A2 and A3 of the approved design draw a finding in
full. **All eight fields are optional and independent; a finding with none of them displays
with its file and its line, as it always did.**

| Field | What it is |
|---|---|
| `hunk` | The lines around the finding as the pull request changed them: a file, a start line, and each line marked `added`, `removed` or `unchanged`. `null` when the finding has none. |
| `hunk.lines[].line` | **Derived, not stored.** Counting from `hunk.start_line`, an `added` or `unchanged` line takes the next number and a `removed` line takes `null` — it is not in the file any more, and the design draws no number for it. Board A2's F1 starts at 56 and draws 56, 57, (blank), 58 … 63; board A3's F6 opens *on* a removal and still numbers from 58. |
| `flagged_line` | The line the inline comment attaches to. When a `hunk` is present this is one of the numbers that hunk draws, and the server refuses a write that anchors a comment anywhere else. |
| `inline_comment` | The comment as it will be posted on that line. **Not the `claim`**: the claim is what the record says is wrong, this is what the author reads on GitHub. Nothing here posts it. |
| `why_it_matters` | The consequence, in a sentence or two. |
| `proof` | How the review knows — test output, two logged keys, a line read. Newlines are part of it. |
| `proof_note` | The plain caption beneath the proof — "A throwaway test, not committed." Its own field because the proof is drawn as a monospace block and this is a sentence about it. |
| `verification` | `reproduced`, `read_not_run` or `unknown`, defaulting to `unknown`. |
| `suggested_fix` | What would fix it. |
| `fix_references` | Sibling code the fix should look like, in order. `[]` when there are none. |

**Every one of the text fields is stored and served verbatim.** Review Desk does not fetch
code — the project brief's rule — so the hunk the API serves is the only copy of those lines
there is. Nothing trims, re-wraps or normalises them at any point: a line of a single space
is a line of a single space, a tab stays a tab, and a trailing space survives. `text` may be
the empty string. The one piece of text the server looks at before storing is a
`fix_references` entry, which is a pointer the dashboard draws as one line and is refused
when it is blank; refusing is not normalising, and nothing stored is altered.

**A hunk line is one file line.** `text` carries no end-of-line character, and the server
refuses a write whose line text contains one: `hunk.lines[].line` gives exactly one number
per non-removed entry, so an entry holding three file lines would draw three rows under one
number and shift every number after it — and `flagged_line` with them.

**A removed line cannot be commented on.** It carries no number, so no value of
`flagged_line` names it, and a write that tries is refused rather than stored undrawable.
GitHub can comment on the left-hand side of a diff; this model cannot, and that is a stated
limit rather than an oversight.
### A finding across rounds

**A finding's number is its identity.** F2 in round 1 is F2 in round 3: `seq` is allocated
once for the whole pull request, a carried finding keeps the number it had, and a new one
takes the next number unused on the pull request. Before this, each round numbered its
findings from 1, so round 1's F2 and round 2's F2 were unrelated rows and "two fixed, two
still open, one new" was unanswerable.

| Fact | Where |
|---|---|
| Which earlier round a finding continues | `Finding.continues_review_id`, and `.continues_round` for the number |
| What became of it in this round | `Finding.round_status`, with `.round_status_by`, `.round_status_checked`, `.round_status_at`, `.round_status_commit` |
| What a new finding is attributed to | `Finding.introduced_by_commit`, `.introduced_by_seq` |
| The rounds so far | `ReviewDetail.rounds` |
| Which rounds wrote a brief of their own | `ReviewDetail.rounds[].brief_written` |
| What changed between two rounds | `ReviewDetail.commits_since_previous_round` |

**A carried finding keeps everything a finding *is*, including what DEV-874 added.** Its
claim, evidence, disposition, rule citation, hunk, inline comment, consequence, proof, proof
note, verification, suggested fix and fix references all come with it, so a round-two page
can be read without reading round one. The hunk is carried with `INSERT ... SELECT` so the
text never passes through the server process — Review Desk does not fetch code, and that
hunk is the only copy of it there is.

**A carried hunk is the code as it stood at the earlier round's head commit.** For a finding
carried as `still_open` that is correct by definition, which is what the page means by "code
unchanged"; for one carried as `fixed` the page draws no hunk. Where the code did move, the
agent replaces the hunk — nothing in the record can tell that it has, because a hunk is text
rather than a reference to a commit.

**`github_comment_id` is the one column a carry does not copy.** A round posts its own
comments, and `findings_by_github_comment` is unique, so copying it would make the carry
itself fail. `crates/store/tests/rounds.rs` holds a test that fails when a column is added
to `findings`, or a table beside it, and nothing says whether a carry keeps it — which is
how DEV-874's seven columns and three tables were found the moment it merged.

**Three fields are derived, not stored**, so none of them can drift from the chain they
come from: `continues_round`, `rounds_open` and `late`. They are served by `getReview` only,
because each needs a read the other operations have no reason to make — the contract
declares all three nullable, and `setFindingDisposition` returns a `Finding` without them.

**`round_status` is not `disposition`, and both are served.** A disposition says what is to
become of a finding in this round's draft; a round status says what happened to the finding.
A fixed finding has nothing to post, so it is `fixed` with whatever disposition the agent
gave it. **Nothing derives a round status**: an agent or the developer sets it and says how
they checked, which is what `round_status_by` and `round_status_checked` hold.

**`DecidedBy` is a separate set from `Actor`, deliberately.** `Actor` is developer, author or
harvester, and has no value for an agent — which decides most round statuses. Recording an
agent's decision as `developer` would put the developer's name against a check nobody showed
them, which is the mistake `SignOff.waived` was added to stop. Saying a finding is fixed is
not a sign-off: only the developer signs off, and only through `confirmBrief` and
`approveDraft`.

**`late` is three-valued.** True is a finding raised in this round, on code the round's
commits did not touch — something the earlier round could have caught. Null means the
question cannot be answered: a first round, a finding carried from an earlier round, a
finding that names no file, or a round where nothing is known about what its commits
touched. `false` would read as "this was not missed", which is a claim nothing is in a
position to make.

Two of those four were wrong first time and both were found by reviewing the change rather
than by a test. It keyed on `round_status` being `new`, so accepting the author's reason on
a finding raised in this round erased its lateness; it now keys on `continues_review_id`,
which is the fact that says where a finding came from. And it gated on "commits recorded"
rather than "anything known about what they touched", so a round whose commit list arrived
with no file lists reported every new finding as late. `review-desk round commits` now fails
rather than recording a commit whose files it could not read, and refuses a range longer
than GitHub will list in one comparison — its cap is 250 — because a truncated list that
nothing says is truncated feeds the same flag.

**`rounds[].brief_written` is how a step page says where its understanding was written.**
A round holds its own brief or holds none. `briefs` is keyed by the review id, as is every
record behind steps 1 to 4 — the problems, the options, the flows, the parts, the step rows,
their facts and the provenance — and opening a round copies none of it; the only thing
carried between rounds is a finding. So a later round whose session wrote no brief shows
nothing at Understand, Alternatives and Solution, and the page needs this field to name the
round that *did* write one rather than guessing the first. Guessing the first is wrong the
moment a round after the first rewrites the brief.

**`rounds[].commits` counts the commits recorded *for* that round — the ones since the round
before it.** The mockup shows the figure under the *earlier* round's card, as "the author
came back · 3 commits", so the page reads round *n*'s comeback from `rounds[n + 1].commits`.
It is one index rather than a second copy of the number, and the number has one meaning.

**The commits are read from GitHub and written nowhere.** `review-desk round commits` reads
`repos/OWNER/REPO/compare/BASE...HEAD` and one `repos/OWNER/REPO/commits/SHA` per commit,
through the harvest crate's four read-only methods. No operation in this contract fetches
them; the API serves what was recorded.

**A review from before this change reads as a first round.** Its findings have no links and
every `round_status` is `new`, which is true: nothing before migration 7 could carry one, and
inferring a link from a matching number would join two findings that have nothing to do with
each other.

### A round is a posted review

**A new commit opens a round only when the newest round has posted.** Before it, the same
round's head moves and the move is recorded. DEV-962, Patrick on 13 October 2026: "it
shouldn't create a whole new record because that doesn't make any sense… If changes happen
after our post, that's a new review. That's another round." His queue showed one pull
request twice, round 1 and round 2 both offering "changes since your last review", over a
round 1 he had never posted — and the only new commits were the author merging the base
branch in.

| Event on the pull request | Before a post | After a post |
|---|---|---|
| New commits that change the pull request's own diff | **the same round**: the head moves, `head_updates` records it, and the page says "Updated for 3 commits since `8e1b6d3`" | **a new round**, as before |
| Commits that only bring the base branch in | **nothing**: no round, no moved head, no session woken, and a `base_only` row saying they arrived | nothing, and the same row |
| Converted to draft, or the review request withdrawn | **out of play** with the reason, and back when the pull request is | the same |
| Merged or closed | **finished**, which is DEV-957's | the same |

**Posted is `drafts.posted_at`, or a `github_review_id` on the review** — the second is a
review posted through `review link --github-review`, which has no draft at all. It is one
function, `Store::review_is_posted`, because the same word decides whether a newer round
supersedes this one: two spellings would allow a round that can neither move nor be signed
off.

**It moves whoever is at work on it, and that is the reversal.** DEV-945 refused to move a
round anybody had *started*, so that a brief computed from one commit could not end up on a
review the record said was of another. That refusal bought a second unposted round for every
push during a review. What replaces it is the record: the session re-reads the delta, the
page says the head moved and for which commits, and a sign-off given before the move is
withdrawn.

| Fact | Where |
|---|---|
| Every move, with its kind, from, to and time | `ReviewDetail.head_updates.updates[]` |
| The commit the round was opened on | `head_updates.since_sha` — the *first* move's `from_sha`, because the sentence is about the commit the developer last saw |
| How many commits came after it | `head_updates.commits`, **null** rather than zero when the round's commits were never recorded |
| Commits that only brought the base branch in | `head_updates.base_only` |
| Rounds the tidy folded into this one | `head_updates.folded` |
| Why a sign-off is gone | `Draft.signoff_withdrawn_at` and `.signoff_withdrawn_head` |

**`HeadUpdateKind` names the event rather than describing the diff.** DEV-962 asks the move
to record "whether the PR's own diff changed", and a `diff_changed` boolean would hold false
for every move nobody said anything about — an assertion the record was never given. So:
`moved`, `base_only`, `folded`, and each one is a statement something actually made.

**Review Desk cannot tell a base-branch merge from a real push, and does not guess.**
It reads no git and no GitHub, so the caller that has compared the pull request's diff
against its base passes `review open --diff-unchanged`. Omitting it is *not* "the diff
changed": it is "nobody said", and both move the head, which is the safe default — a move is
never destructive, and the page states it.

**A withdrawn sign-off goes back to `drafting`, not to `ready`.** An approved draft is what a
session reads and posts under the developer's name, so one still marked approved over a
commit they never saw would be a review posted in their name about code they did not read.
`ready` would leave "waiting on you to sign off" over a draft written for a commit nobody is
looking at, which is the contradiction DEV-957 removed for a superseded round. `event` is
kept — what it is to be posted as is still true — and approving again clears the withdrawal,
because the history of it is in the append-only table.

**No operation in this contract moves a head.** The commits arrive on GitHub, and the thing
watching GitHub is the Locus dispatcher: `review-desk review open` is where a move is
recorded, and this API serves it.

### The one-off tidy for the duplicate unposted rounds

**It shows, the developer decides, and nothing is deleted without their confirmation.**
DEV-962's fourth item, in its own words: the tidy "shows each pull request's extra unposted
rounds and folds them into the newest (or dismisses them); nothing is deleted without
confirmation". So `GET /duplicate-rounds` is a read that decides nothing, and the two acts it
proposes are the developer's: `POST /reviews/{reviewId}/fold` and the dismissal that already
exists. **There is no command line path to any of the three**, which is the rule every act of
the developer's follows.

| What the proposal says | What the screen offers | What it does |
|---|---|---|
| `act: "fold"` — the round holds nothing | "Fold it into round N" | records the folded round's head on the newest round as a `folded` head update, and the empty row goes |
| `act: "dismiss"` — it holds a brief, a finding, a draft or a posted review | "Dismiss it", with a reason | keeps every row under it and hides it, which is the whole argument for a dismissal over a delete |

**`holds` is the sentence that makes the choice obvious**, and it is the one a refused delete
is composed from: "a brief and 4 findings", or "nothing". A tidy that asked for a decision
without it would be asking the developer to confirm a removal they cannot see the size of.

**An extra round is one that is not the newest and has not posted.** A posted round is a
review that happened rather than a duplicate of anything; the newest round is what the others
fold into; and a round the developer has already dismissed is left out, because offering to
tidy it would ask them to decide the same thing twice.

**Nothing new can appear here.** Since DEV-962 a round opens only when the newest one has
posted, so a pull request cannot grow a second unposted round. What this answers about is the
record as it stood when the rule changed: on 13 October 2026 one pull request was in the queue
twice and another had reached round 4 with no post at all.

### Out of play: draft, withdrawn, and back

**The third way a review leaves the queue, and the only one that undoes itself.** A pull
request converted to a draft is the author saying "not yet"; a withdrawn review request is
somebody saying "not you". Neither is a dismissal — the developer's own act on a review they
decline — and neither is finished, which merged and closed are. So `Review.out_of_play` holds
`draft` or `withdrawn` with `out_of_play_at`, and the review returns on the round it was on.

| Where it shows | What happens |
|---|---|
| The queue and the work list | **gone**, through the one `IN_PLAY` clause a dismissal and a finish already leave by |
| The Reviews list | **kept, under In play**, with `left_the_desk: "out_of_play"` — the row that explains where the review went must not be the row nobody can find |
| A sign-off | **still offered**: the pull request is coming back, and refusing would leave a stuck review rather than protect anybody |
| Everything under the review | untouched: the rounds, the drafts, the sign-offs, the findings |

**It is a fact about the pull request, so every round of it carries the value**, and a round
opened while the request is out of play inherits it. "No round holds one" is then exactly
"the request is back" — the alternative, a value on whichever round happened to be newest,
leaves an early round still saying `draft` after the pull request is ready, and `IN_PLAY`
would answer from whichever row a query reached first.

**Written by the caller watching GitHub, and by nothing in this document.**
`review-desk review out-of-play --repo … --pr … --reason draft|withdrawn` records it and
`review-desk review in-play --repo … --pr …` clears it. Both are safe to re-send: saying the
same reason again does not move `out_of_play_at` (the caller is a poller, and "out of play
since 2 minutes ago" about a pull request pulled back last week is a lie), a different reason
replaces the one held and takes its own time, and putting a pull request in play that already
is changes nothing.

### Draft preview — `GET /reviews/{reviewId}/draft`, example `examples/getDraft.response.json`

| On the mockup | Field |
|---|---|
| "#412" | `review.pr` |
| the rendered review body | `draft.body`, GitHub-flavoured markdown, **composed from `sections`** |
| the Markdown view | the same `draft.body`, unrendered |
| each block of the body, and which finding it is about | `sections[]`, with `.finding_key`, `.heading` and `.posted` |
| "Visible words 118 of 150" | `lint.visible_words`, `.word_budget` |
| "Findings in the body 3 of 3" | `lint.findings_in_body`, `.findings_expected` |
| "Review lint Passes" | `lint.passes`, with `lint.errors` when it does not |
| "Raised before on this PR None" | `lint.raised_before_on_pr` |
| "Your edits to this draft" | `edits[]` |
| "Cut F6 · rename suggestion" | `edits[].kind`, `.finding_key`, `.summary` |
| "Held back · 2 nits" | length of `held_back` |
| "F4 · Backoff schedule repeated in two files" | `held_back[].finding_key`, `.claim` |
| the "Post as" options | the `ReviewEvent` enum — `comment`, `request_changes`, `approve` |
| whether the approve controls are live | `draft.status` |
| "You approved 8e1b6d3, and the pull request has moved on" | `draft.signoff_withdrawn_head` and `.signoff_withdrawn_at`, beside `review.head_sha` |
| that a ticket has already been asked for | `nit_ticket.status`, `.ticket_id` |

The example body carries a mermaid fence and a `<details>` fold, which is what DEV-855's
"renders a mermaid diagram and a folded section from sample markdown" needs to work
against.

### Rules — `GET /rules?repo=`, example `examples/listRules.response.json`

| On the mockup | Field |
|---|---|
| the repository picker's options | `GET /repos` → `repos[].repo`; "All repositories" is `GET /rules` with no `repo` |
| "Active rules 14" | `summary.active_rules` |
| "cap of 20 per repository" | `summary.active_rules_cap` |
| "Same answer on re-run 9 of 10" | `summary.replay_matched`, `.replay_total` |
| "Findings you kept 31 of 40" | `summary.findings_kept`, `.findings_total` |
| "last 30 days, draft to posted" | `summary.findings_window_days` |
| "Raised twice on one PR 2" | `summary.raised_twice_on_one_pr` |
| "Proposed · 1" | length of `proposed` |
| "Why proposed: …" | `proposed[].why_proposed` |
| "Would suppress, not delete…" | `proposed[].note` |
| "R-09" | `active[].key` |
| the rule's sentence | `active[].statement` |
| "Prevents: …" | `active[].prevents` |
| "Decided on #377" | `active[].origin_pr`, linked by `.origin_review_id` |
| "cited by 6 later findings" | `active[].counts.cited_by_findings` |
| "Raised 7" | `active[].counts.raised` |
| "Kept by you 7" | `active[].counts.kept` |
| "Rejected with a reason 0" | `active[].counts.rejected_with_reason` |
| "Caught by the check 9" | `active[].counts.caught_by_check` |
| "Raised in a review since 0" | `active[].counts.raised_in_a_review_since` |
| "Stage: Repository rule" / "CI check" | `active[].stage_label`, from `.stage` |
| "· 1 exception" | `active[].counts.exceptions` |
| "Checked without a model · last said by a human reviewer 19 days ago" | `active[].note`, `.counts.last_human_mention_at` |
| "author disagreed once, with a reason you accepted…" | `active[].note` |
| "Going stale · 1" | length of `stale` |
| "No finding has cited it in 60 days…" | `stale[].note`, `.last_cited_at`, `.stale` |

A rule's count set differs by stage — a repository rule shows raised, kept and rejected; a
CI check shows what the check caught. Every field of `RuleCounts` is therefore optional,
and the screen renders the ones that are present.

## Every button

| Screen | Control | Endpoint |
|---|---|---|
| Inbox | "Understand it first" | `POST /reviews`, sending only `pr_url` — the screen has no head commit, so the server resolves one |
| Inbox | "Read brief", "Open draft", "See reply", "Decide" | none — links to another screen |
| Inbox | "Request review" | **none, deliberately** — see below |
| One review | "Open draft" | none — a link |
| Draft preview | "Rendered", "Markdown", "Edit" | none — view toggles over `draft.body` |
| Draft preview | "Back to the review" | none — a link |
| One review, Draft preview | "Keep", "Cut", "Regrade", "Rewrite" on a finding | `POST …/findings/{seq}/decide`, sending `keep`, `cut`, `regrade` with a `severity`, or `rewrite` with a `title` and a `text` |
| One review, Draft preview | "To a ticket", "Post it", "Drop" on a held-back nit | the same endpoint, sending `to_ticket`, `keep` and `cut` |
| One review | "Raise it again", "Accept their reason", "Move to a ticket", "Withdraw" on a carried finding | the same endpoint, sending `raise_again`, `accept_reason` with the author's reason as the `note`, `to_ticket`, `withdraw` |
| Draft preview | "File as one ticket for an agent" | `POST /reviews/{reviewId}/held-back/ticket` |
| Draft preview | "Sign off and post" | `POST /reviews/{reviewId}/draft/approve` |
| Draft preview | "Ticket what is left, and approve" | `POST /reviews/{reviewId}/draft/ticket-and-approve` |
| Draft preview | "Send back with a note" | `POST /reviews/{reviewId}/draft/send-back` |
| Draft preview | "Bring back" in "Earlier versions" | `POST /reviews/{reviewId}/draft/versions/{version}/bring-back` |
| Rules | repository picker | `GET /rules?repo=` |
| Rules | "Promote" | `POST /rules/{ruleId}/promote` |
| Rules | "Dismiss" | `POST /rules/{ruleId}/dismiss` |
| Rules | "Retire" | `POST /rules/{ruleId}/retire` |
| Rules | "Keep 60 more days" | `POST /rules/{ruleId}/defer` |
| Reviews | repository picker, "In play" / "Dismissed" / "Finished" / "Everything" | `GET /reviews?repo=&show=` |
| Understand | "Dismiss this review", with a reason | `POST /reviews/{reviewId}/dismiss` |
| Understand | "Bring it back" | `POST /reviews/{reviewId}/restore` |
| Understand | "Delete it" → "Delete it for good" | `DELETE /reviews/{reviewId}`, offered only for a review holding nothing: no brief, no findings, no draft, and no review posted on GitHub |
| Reviews | "Tidy the duplicate rounds" | `GET /duplicate-rounds`, which decides nothing — it shows each pull request's extra unposted rounds and what would happen to each |
| Reviews, the tidy | "Fold it into round N" | `POST /reviews/{reviewId}/fold`, offered only where the proposal says `act: "fold"` — a round holding nothing |
| Reviews, the tidy | "Dismiss it", with a reason | `POST /reviews/{reviewId}/dismiss`, which is what the proposal says for a round holding a brief, a finding or a draft |

**"Request review" has no endpoint and should not get one.** It asks GitHub to add a
reviewer to a pull request — a *write* to another system's record. `POST /reviews` reads
GitHub, so the objection is not that GitHub is out of reach; it is that DEV-854 forbids
this API writing there, and the brief gives the reason: Review Desk owns the record, and
the review session performs the outward act. The button belongs to whatever drives the
session, not to this API. Until that exists, the dashboard should either link out to the
pull request or disable the button.

**"Approve and post" does not post.** It sets `draft.status` to `approved`, stores the
chosen event and `approved_at`, and stops. The review session finds the approved draft and
posts it; it then records the GitHub review id through DEV-851's `review link
--github-review`, which is what moves the status to `posted`. How the session learns of
the approval is an open question in the project brief, and nothing in this contract depends
on the answer.

**Eleven buttons, eight decisions.** The approved designs label the same decision
differently depending on where it is drawn: "Keep" on a finding in the draft and "Post it"
on a held-back nit both mean *this is posted*; "Cut" and "Drop" both mean *this is not*;
"To a ticket" and "Move to a ticket" are one act on two screens. `FindingDecision` in
`openapi.yaml` carries the table of what each one changes, and the collapsing is
deliberate — two wire values for one act would be two things to keep in step for ever.

**"Ticket what is left, and approve" cannot link to the ticket, and the design says it
does.** Board A3's caption reads "files the open findings as one ticket and posts an
approval that links to it". Review Desk files no ticket, so at the moment of approval no
ticket id exists and the body cannot carry a link to it; only the session that files the
ticket can add that line. This is the same class of thing as "Request review" above —
recorded rather than quietly dropped. What the endpoint does record is everything else:
the open findings held back and marked `ticketed` by the developer, the one nit ticket
asked for, and the draft approved as `approve`.

**Dismissing a review asks twice, and deleting one asks twice differently.** A dismissal
asks for a reason — the API refuses it without one, as it refuses a dismissed rule without
one — and is undone by "Bring it back" beside it. A delete cannot be undone by anything, so
it is the one act on this desk that asks for a second press, and the second press names the
review: "Delete review 13 — acme/portal #777?". Where a review holds a brief, a finding or
a draft the control is not drawn at all and the card says what it holds; the API refuses it
in the same words, which is what makes the two agree.

**A dismissed review refuses the acts that need an agent afterwards** — `confirmBrief`,
`approveDraft`, `sendBackDraft`, `ticketRestAndApprove`, and `requestNitTicket` **when it
is the developer asking** — each a `409`, because each is an item in the work list a
dismissed review is not in, and performing one would be a sign-off nothing will ever act
on. Everything that needs nobody after it still works on one.

`requestNitTicket` is the one with two roles and only one of them refuses: a session
sending a `ticket_id` is reporting a ticket it has **already filed**, and refusing that
would leave the record never learning which ticket exists in the tracker.

**Neither has a command.** Both are the developer's act from the page — Patrick, 12 October
2026, DEV-945 — for the reason confirming a brief and approving a draft have no command: a
session that could dismiss a review could take its own work out of the developer's sight,
and one that could delete a review could remove the record of it.
`crates/cli/tests/cli.rs` asserts the command line offers no such verb.

**Two writes this contract defines have no control on the mockups**: confirming a brief
and changing a finding's disposition. DEV-854 requires both, and DEV-855's acceptance
criteria require confirming a brief to remove it from the Inbox, so the endpoints are
here. The One review mockup has no button for either — see "What looks wrong" below.

`PATCH …/findings/{seq}` and `POST …/findings/{seq}/decide` both change a disposition, and
they are different operations on purpose. The first is a disposition on its own, for a
caller that is not making a decision about the posted review; the second is the
developer's decision, and it recomposes the body, records who decided and leaves the
lint reading as not checked.

## The draft record

**The merged store has no table for the draft or its approval.** This is the
specification; the migration is a later issue. One draft per review, replaced in place.

| Field | Type | Holds |
|---|---|---|
| `review_id` | integer, primary key | The review it belongs to. One draft per review. |
| `body` | text | The review body as GitHub-flavoured markdown, posted verbatim. **What the draft's blocks compose to** since DEV-877, rewritten in the same transaction as every write and every decision. May be empty while `drafting`. |
| `status` | text | `drafting`, `ready`, `approved`, `sent_back`, `posted`. |
| `event` | text, nullable | The GitHub review event chosen at approval: `comment`, `request_changes`, `approve`. Null until approved. |
| `approved_at` | integer, nullable | When the developer approved it. |
| `sent_back_note` | text, nullable | The developer's instruction when the draft was returned. |
| `sent_back_at` | integer, nullable | When it was returned. |
| `posted_at` | integer, nullable | When the session reported it posted. Set with the review's `github_review_id`, never by this API acting on GitHub. |
| `lint_passes` | integer, nullable | Whether the review-craft lint reported no errors. |
| `lint_visible_words` | integer, nullable | For "118 of 150". |
| `lint_word_budget` | integer, nullable | The budget for this change's size. |
| `lint_findings_in_body` | integer, nullable | Findings the body actually raises. |
| `lint_findings_expected` | integer, nullable | Findings at disposition `in_draft`. A mismatch means one was dropped silently. |
| `lint_raised_before_on_pr` | integer, nullable | Findings already raised in an earlier round on the same pull request. Non-zero is a review going in a circle. |
| `lint_errors` | text, nullable | The lint's error lines, verbatim. |
| `lint_checked_at` | integer, nullable | When the lint last ran. |
| `updated_at` | integer | Last change. |

The status transitions, and nothing else:

```
drafting ──► ready ──► approved ──► posted
                │  ▲
                ▼  │
             sent_back
```

- `drafting → ready` when the session finishes writing. The review then appears in the
  Inbox's "Approve a draft".
- `ready → approved` is `POST …/draft/approve`, which also sets `event` and `approved_at`.
- `ready → sent_back` is `POST …/draft/send-back`, which stores the note.
- `sent_back → ready` when the session has reworked it.
- `approved → posted` when the session reports the GitHub review id. **Only this
  transition involves GitHub, and the session makes it, not the API.**
- `PUT …/draft` is refused once the status is `approved` or `posted`: an approved draft is
  what the session reads, and editing it underneath would change what gets posted.

**The developer's edits are not stored on the draft.** They are `Outcome` rows with actor
`developer`, which is where PR #1 already puts them, and they are the strongest signal in
the feedback loop. `PUT …/draft` takes them in its body rather than inferring them from a
text diff, because "regraded F3 from Blocker to Should" is not recoverable from the
characters that changed.

**Since DEV-877 there are eight kinds, not three**, and the decisions write them
themselves: `cut`, `regraded`, `rewritten`, `kept`, `ticketed`, `raised_again`, `rejected`
and `withdrawn`, each by actor `developer`. `edits[]` on the Draft preview is every outcome
of those kinds — the server reads the list from one constant in the store, so a ninth
decision cannot be added without the screen's list being revisited. A decision made through
`decideFinding` records its own outcome and needs no `edits` entry on a save.

**Accepting the author's reason is recorded as `rejected`, with the reason as the detail.**
That is what `RuleCounts.rejected_with_reason` counts — "author disagreed once, with a
reason you accepted" — so it has to be that kind rather than one of its own that nothing
would read.

### The body is composed, not edited

**Since DEV-877 `draft.body` is what the draft's blocks compose to.** Before it, the
developer dropped a finding from a review by deleting its paragraph out of one block of
markdown — slow, and it left Review Desk with no record of what they did, which is the
strongest signal the feedback loop has.

A draft is an ordered list of blocks of two kinds, in `draft_sections`:

| Kind | Composes to |
|---|---|
| `prose` | its text, exactly as written |
| `finding` | `### {Severity} · F{seq} · {title}`, a blank line, then its text — **while the finding is posted** |

Blocks are joined by a blank line and the body ends in one newline. The heading is the one
derived piece, from the finding's live severity, which is what makes regrading a finding
change its heading rather than leaving a second copy of the severity to disagree with it.

**This is why the composition can reproduce what an agent writes.** Only the part a
decision changes is modelled; everything else — the summary sentence, the not-checked line,
an Open/Resolved index, a method line, a folded proof, a suppressed list — is a prose block
carried through character for character. `contract/examples/getDraft.response.json` is the
one record this repository holds of what an agent wrote, and
`crates/store/tests/composition.rs` decomposes that body, writes it as blocks and asserts
the stored body is the same bytes. The one constraint the composition imposes: a finding
the developer can decide on has to have been written as a `finding` block. A body in the
review-craft house style, where each finding is a `<details>` fold rather than a heading,
stores and posts unchanged — and its findings are prose to Review Desk, so the per-finding
decisions refuse, saying so.

**A finding block posts while its finding does**: disposition `in_draft`, round status
`new` or `still_open`. A carried finding whose round status is `fixed`, `accepted`,
`withdrawn` or `ticketed` is not posted as an open finding, which is the question DEV-873
left open and this answers. The write enforces it too: a `finding` block about a finding
that is not posted is refused rather than stored and silently dropped from the body.

**After any decision the lint reads as not checked.** The lint the agent ran was over a
different body, and a result that still said "passes" would be the record vouching for
words nobody checked. Re-running it is the session's, and out of scope here. It is also
the mechanism that catches the one thing the composition cannot know: a prose block that
*lists* findings — an index, "0 Blockers · 2 Should" — goes stale when the developer cuts
one, and the lint is what reads the body against the findings.

**There is no decision for a block of prose, and that is a limit of the record rather than
an omission.** An outcome is about a finding, so a change to the summary sentence or the
not-checked line has nothing to hang one on. The way the developer changes one is
`PUT …/draft` with the whole composition and that block's text replaced — which clears the
lint, keeps every other block, and is refused once the draft is approved. **A block whose
words did not change keeps what a rewrite replaced**, compared per field, so changing the
summary sentence cannot relabel a paragraph the developer rewrote as the agent's own words.
A session that sends new words is still the author of them.

**A block handed back unchanged is accepted even when its finding no longer posts**, and
that is load-bearing rather than lenient. `sections[]` serves a cut finding's block
deliberately, so the composition the page writes back contains it; refusing it would make
the first cut the last prose edit the developer could make. What the refusal above is *for*
is a caller claiming a finding is raised when the composition will drop it — adding a
block, or giving an existing one new words. Found by the review of DEV-877 after it merged;
`a_block_handed_back_unchanged_does_not_stop_an_edit_somewhere_else` and
`a_block_added_for_a_finding_that_cannot_be_posted_is_still_refused` hold the two halves.

**The body is stored rather than derived.** Every write and every decision recomposes it
in the same transaction. Composing it at read time would let a later change to the record
alter an approved draft underneath the session that is about to post it, and `draft.body`
is the one thing in this database that is posted verbatim.

### Where the blocks of the body live

**`draft_sections`: `(review_id, position)` as the key**, plus `kind`, `finding_seq`,
`title`, `text`, `agent_title` and `agent_text`. Migration 9. A composite foreign key to
`findings (review_id, seq)` is what keeps a block from naming another review's F1, and a
unique index on `(review_id, finding_seq)` is what keeps one finding to one block — the
heading is composed from the finding, so a second block would repeat it.

`agent_title` and `agent_text` are **what a rewrite replaced**. They are not a history:
the newest rewrite replaces the one before it, and the outcomes are where the sequence of
decisions lives. They are the one comparison the feedback loop asks for — what the
developer changed, and from what.

**A block written by a `keep` carrying the developer's own words — the designs' "Post it"
on a held-back nit — holds theirs and keeps the agent's beside them**: the finding's claim
and its consequence, which is what the store would have composed the block from. So
`rewritten` reads true and the outcome's detail says the words were the developer's. Until
the review of DEV-877 found it, the developer's words went into both columns, which left
the record saying the agent wrote them.

The position is the store's to assign; no caller numbers blocks. The whole list is replaced
on every write, which is the arrangement `review_sources` uses and for the same reason: two
prose blocks have nothing to tell them apart but their order.

**Every draft written before migration 9 becomes one prose block holding its whole body**,
and its own body is normalised to end in exactly one newline, so the column and the blocks
agree from the first read. That is the honest reading of a body nothing wrote in parts, and
it has a visible consequence: the per-finding decisions refuse on such a draft. A session
that rewrites the draft in parts gets the buttons.

### Where a review's per-layer status lives

**A new `review_layer` table: `(review_id, number)` as the key, plus `state`, `detail` and
`updated_at`.** Seven rows per review, written by the layer that ran.

Stored rather than derived, deliberately. Most of it looks derivable — layer 2 from
`brief.confirmed_at`, layer 3 from the option count, layer 5 from the finding count, layer
6 from the draft status — but two things break that. Layer 1's lint result has nowhere to
be derived from at all, and a derived status cannot tell a layer that was *skipped* from
one that has not run, which is exactly the distinction "what was not checked" exists to
make. The brief also says each layer writes one thing to the record, and this is layer 1's
and layer 4's one thing.

### Where each step's timings live

**A new `review_layer_states` table: one row per state a step entered, with when it
entered it. Append-only — nothing updates or deletes a row.** `review_layers` above holds
one `updated_at` and overwrites it, which is the defect DEV-890 fixes, and two more columns
on that table would be overwritten by a second run just as surely.

The passes a step has made are **derived from those rows and never stored**, which is the
same argument `coverage` makes: a stored total sitting next to the times it was computed
from is two records of one fact, and a page showing both could show a disagreement. A pass
is one continuous occupancy of a working state, so a draft written, sent back and written
again is two passes at `running` with the developer's own wait between them, and
`layers[].runs` serves both.

| The state entered | What it does to the passes |
|---|---|
| `running`, `waiting_on_you` | closes the pass that was open, and opens a new one |
| `done`, `failed`, `skipped` | closes the pass that was open — or, with none open, records a finish whose start nothing knows |
| `pending` | closes the pass that was open and opens nothing: the step is back to not started |

**A row is appended only when the state changes.** `set_review_layer` is deliberately
idempotent — writing the same state twice is how a session reports progress without
checking first — so a row per write would turn one pass that is still going into ten passes
of a few seconds.

**A review recorded before DEV-890 is never given a made-up start.** Migration 12 backfills
one row per existing `review_layers` row from `updated_at`, which is the only time such a
review holds and whose honest reading is that the step entered the state it is in then. So
a step it had already finished comes out of the middle row of that table as a finish with
no start, every figure needing that start is null, and `timings.last_activity_at` is null
too rather than being drawn from the review's creation.

**`reviews.last_activity_at`** is the other half: when anything last wrote to the review.
Every write moves it and no read does, which is the nearest thing Review Desk can say about
whether a session is alive — Allele owns that and tells this server nothing, which is what
`session_alive: null` has always meant.

**Writing a draft as ready now moves layer 6 to `waiting_on_you`.** It is where
`timings.draft_ready_at` comes from, and it was the one transition of the four that left
the trail stale: the draft holds `approved_at`, `sent_back_at` and `posted_at`, and had no
record of the state the developer is actually waiting in.

### Where the held-back nits' ticket id lives

**On the review: `nit_ticket_status`, `nit_ticket_id`, `nit_ticket_requested_at`,
`nit_ticket_filed_at`.** One ticket per review covering all of that review's held-back
nits, which is what the mockup's single "File as one ticket for an agent" button implies.

`nit_ticket_id` is a `ForeignId` — a Linear ticket, opaque. The findings the ticket covers
are not stored against it; they are every finding on the review at disposition
`held_back`, which the API returns as `nit_ticket.finding_seqs`. That is also what makes
"ticket what is left" need no table of its own: marking the open findings `held_back` puts
them in the ticket.

**A requested ticket is work for an agent, and `work list` reports it.** DEV-877 added a
fifth `WorkKind`, `nits_to_ticket`: the developer asks for the ticket here, Review Desk
files nothing, and the session that serves the review files it and records what it filed
with `review-desk review nit-ticket --ticket ABC-246`. Until DEV-877 nothing reported the
request at all, though the button has existed since DEV-854 — so this closes a gap as well
as serving a new button. A review has at most one kind still: the draft is asked first, so
a draft the developer has just approved *and* ticketed reports `draft_approved` carrying
`nit_ticket_status: requested`, and the ticket becomes the item once the posting is
reported.

### What migration 7 added, for a finding's identity across rounds

Eight columns on `findings` and two tables. DEV-873.

| Column on `findings` | Holds |
|---|---|
| `continues_review_id` | The earlier round this finding was carried from. The number is not repeated beside it, because it cannot differ: a carried finding keeps its number, so this plus `seq` names the finding it continues. SQLite cannot add a composite foreign key by `ALTER TABLE` either way. |
| `round_status` | `new`, `fixed`, `still_open`, `accepted`, `withdrawn`, `ticketed`. `NOT NULL DEFAULT 'new'`, which is the honest value for every finding already on the record. |
| `round_status_by` | `developer`, `agent` or `author` — a `DecidedBy`, not an `Actor`. |
| `round_status_checked` | How it was checked, in the checker's own words. |
| `round_status_at` | When. |
| `round_status_commit` | The commit the status rests on: for a fixed finding, the one that fixed it. |
| `introduced_by_commit` | The commit a new finding is attributed to. |
| `introduced_by_seq` | The earlier finding whose fix caused it, by number. A number alone, because after this migration a number is an identity across the pull request. |

| Table | Holds |
|---|---|
| `round_commits` | `(review_id, sha)` plus `position`, `summary`, `committed_at`. Stored against the round that reviewed them. `position` is GitHub's order rather than a sort on `committed_at`, because a rebased commit can carry a date out of order. |
| `round_commit_files` | `(review_id, sha, path)`. A table rather than a joined string, because "was this finding's file changed since round 1" is a lookup rather than a substring search — it is what `late` is answered from. |

The closed sets `RoundStatus` and `DecidedBy` are `string_enum!` sets in
`crates/store/src/model.rs`, so they name their own valid values in a refusal, as the note
under "Not a store change" asks of the others.

**Writing all of it is the command line's**, and none of it signs anything off:
`review-desk finding carry` records what became of a carried finding,
`review-desk finding became` changes it, `review-desk finding add` takes a new finding's
attribution, `review-desk round commits` reads GitHub and records the commits, and
`review-desk round list` reads the timeline back. `review-desk review open` hands back the
previous round's findings, ready to be carried.

## Store changes this contract needs beyond the merged store

Read against `crates/store/src/model.rs` at `e61137c` on `dev-850-scaffold-store`, then
re-checked against `master` at `5c7b670` after #1 and #2 merged: `model.rs` gained one
error branch and no public function in `entities/` changed, so every item below still
stands. Each item is one migration or one query; a later issue can be written from this
list without re-deriving it.

### New tables

- [ ] **S1 — `draft`.** The table specified above. Needed by: `getDraft`, `saveDraft`,
      `approveDraft`, `sendBackDraft`, and the Inbox's `drafts_to_approve` group.
- [ ] **S2 — `review_layer`.** Seven rows per review: `state`, `detail`, `updated_at`.
      Needed by: `getReview.layers`, and the Inbox's `in_progress` group.
- [ ] **S3 — `brief_option`.** `(review_id, key)` plus `title`, `argument_for`,
      `argument_against`, `chosen`. Replaces `Brief::option_map`, which is one opaque
      `String` today and cannot serve the option cards on the One review screen. Needed
      by: `getReview.brief.options`.
- [ ] **S4 — `rule_exception`.** `rule_id`, `reason`, `created_at`. Needed by:
      `Rule.counts.exceptions` and the "· 1 exception" in `stage_label`.

### New columns on existing tables

- [ ] **S5 — `review.title`.** The pull request's title. On every screen; the store has no
      column for it.
- [ ] **S6 — `review.ticket_id`.** The Linear ticket, opaque. DEV-854 lists the Linear
      ticket among the foreign ids; `Review` in PR #1 carries `session_id`, `ledger_id` and
      `github_review_id` but not this one.
- [ ] **S7 — `review.changed_lines`.** Additions plus deletions. Shown on One review, and
      needed to compute the draft's word budget.
- [ ] **S8 — `review.not_checked`.** What the review did not look at. Shown on One review
      and in the draft body.
- [ ] **S9 — `review.nit_ticket_status`, `nit_ticket_id`, `nit_ticket_requested_at`,
      `nit_ticket_filed_at`.** Specified above.
- [ ] **S10 — `brief.provenance`.** Where the problem statement came from and what the
      developer changed — "from the ticket and the code · you corrected one sentence".
- [ ] **S11 — `finding.rule_id`.** The rule a finding was raised under. The store records
      `Rule::origin_findings` — rule to finding — but not finding to rule, so "cited by 6
      later findings" and a rule's staleness cannot be answered. This is the single most
      load-bearing missing column: the whole feedback loop runs through it.
- [ ] **S12 — `rule.last_cited_at`.** Derivable from S11 once it exists; a stored column
      avoids a scan on every Rules load. Either is acceptable, but the choice must be made.
- [ ] **S13 — `rule.review_again_at`.** Set by "Keep 60 more days". Without it, a deferred
      rule reappears as stale on the next load.
- [ ] **S14 — `rule.why_proposed` and `rule.note`.** The proposal's justification and the
      free line under the statement. Both are shown on the Rules screen and in the Inbox.
- [ ] **S15 — `rule.updated_at`.** `Rule` has `created_at` only, so a promotion, dismissal
      or deferral leaves no trace of when it happened.
- [ ] **S16 — a reason on a rule's stage change.** `set_rule_stage` takes a stage and no
      reason, so "Dismiss" and "Retire" cannot record why. A dismissed proposal with no
      reason gets proposed again next week.

- [x] **S22 — a GitHub read path for the server, for `POST /reviews`.** It needs a pull
      request's head commit, title and changed-line count from a link. `crates/harvest`
      (DEV-859, merged as pull request #6) is that path: read-only, by running `gh`, with
      GitHub behind a four-method trait that has no write in it.

      **This item claimed the harvester already provided all three, and it did not.** Its
      `GitHub` trait returned a `PullRequest` carrying `state`, `state_at`, `head_sha` and
      `author` — the four facts the *harvester* needs — and no title or line count. So when
      DEV-861 built `POST /reviews` against it, the head commit resolved and the other two
      could not: the server wrote `title: null` for every review started from the Inbox,
      and `crates/server/src/api.rs` carried a comment saying this item was wrong rather
      than the item being corrected. A review with no title has nothing for the Inbox and
      the One review screen to list it by, which is every screen it appears on.

      **DEV-862 closed it by widening the read.** `PullRequest` now also carries `title`
      and `changed_lines` — additions plus deletions, as GitHub reports them on the same
      response the head commit comes from — and `POST /reviews` stores both for a caller
      that supplied neither. One `gh api repos/OWNER/REPO/pulls/N`, three facts, still a
      read. The recorded response in `crates/harvest/tests/fixtures/pull_request.json` was
      re-captured from `devergehq/locus#64` with the new fields rather than having them
      written in by hand, so the parsing is still tested against what GitHub actually
      sent.

      This also answers who supplies S5 (`review.title`) and S7 (`review.changed_lines`).

### New queries on the store crate

- [ ] **S17 — cross-repository review queries.** The Inbox needs every review waiting on
      the developer across all repositories. The store offers `find_review`,
      `find_review_by_head`, `latest_round` and `list_reviews(repo, pr)` — all scoped to
      one pull request. Needed by: every group in `getInbox`.
- [ ] **S18 — the repository list.** Distinct repositories across reviews and
      repository-scoped rules, with counts. Needed by: `listRepos`.
- [ ] **S19 — rule counts.** `raised`, `kept`, `rejected_with_reason` and
      `cited_by_findings` aggregated from findings and outcomes. Needs S11.
- [ ] **S20 — the Rules summary figures.** `findings_kept` / `findings_total` over a
      window, and `raised_twice_on_one_pr` from `raised_again` outcomes.
- [ ] **S21 — a repository-scoped rule query that includes proposals.** `rules_for_repo`
      filters to `active`, `lint` and `ci`, which is right for `rules list` in DEV-851 and
      wrong for this screen, whose purpose is deciding on proposals. `list_rules` returns
      every stage but is not scoped to a repository, so neither function serves
      `listRules`. Add a stage filter argument rather than changing either default.

### Added by DEV-875, for board A2 sections 1 to 4

Migration 6 on this branch — **8 once DEV-873 and DEV-874 land ahead of it**; the number is
always the next free one, because a database migrated to 8 with 6 and 7 absent would never
run them.

- [x] **S23 — `review_sources`.** `(review_id, position)` plus `kind`, `label`, `link`.
      Needed by: `getReview.sources`.
- [x] **S24 — `review_criteria`.** `(review_id, position)` plus `text`, `status`, and one
      pointer of `finding_seq` / `file` and `line` / `note`. The composite foreign key to
      `findings (review_id, seq)` is what keeps a criterion from pointing at another
      review's F1. Needed by: `getReview.criteria`.
- [x] **S25 — `review_files`.** `(review_id, path)` plus `position`, `summary`,
      `lines_added`, `lines_removed`, `checked`, `how_checked`. Needed by:
      `getReview.coverage.files`.
- [x] **S26 — `description_lint_results`.** `(review_id, position)` plus `label`, `status`,
      `detail`. Needed by: `getReview.description_lint`.
- [x] **S27 — findings by path.** `findings_on_path(review_id, path)`, which is the join
      S25 deliberately does not store. Needed by: `coverage.files[].finding_seqs`.

Four new closed sets, as `string_enum!` sets so they name their own valid values in a
refusal: `SourceKind`, `CriterionStatus`, `FileCheck`, `DescriptionLintStatus`. The fifth,
`CoverageSource`, is the server's and is derived rather than stored, so it has no enum in
the store.

**Three rules the store enforces rather than documents.** A criterion recorded as `not_met`
must name a finding on the same review; a file entry recorded as `not_reviewed` must say
why; one path gets one entry. Each is a refusal with the alternative named, and
`crates/store/tests/provenance.rs` has one test per rule.

### Added by DEV-877, for the developer's decisions and the assembled draft

Migration 9 on this branch — the number is always the next free one, for the reason
`migrations.rs` gives.

- [x] **S28 — `draft_sections`.** The table specified above. Needed by:
      `getDraft.sections`, `saveDraft`, `decideFinding`, and `draft.body` itself, which is
      now what these compose to.
- [x] **S29 — `OutcomeKind::ticketed` and `::withdrawn`.** Two values on a closed set, so
      that each of the eight decisions leaves exactly one outcome. Overloading `cut` for
      "moved to a ticket" and "no longer stands" would lose the distinction the feedback
      loop exists to draw.
- [x] **S30 — `FindingDecision` and `DraftSectionKind`**, as `string_enum!` sets, so they
      name their own valid values in a refusal.
- [x] **S31 — `Store::decide_finding`.** One transaction: the finding's severity, its
      block, its disposition, its round status, the recomposed body and the outcome that
      records who decided. Takes the actor and refuses anything but the developer, as
      `confirm_brief` and `approve_draft` do.
- [x] **S32 — `Store::ticket_rest_and_approve`.** One transaction: every open finding held
      back and marked `ticketed` by the developer with an outcome each, the review's nit
      ticket asked for, the body recomposed, the draft approved as `approve`, and layer 6
      finished. It runs the same two statements `request_nit_ticket` and `approve_draft`
      do, extracted rather than copied.
- [x] **S33 — `WorkKind::nits_to_ticket`**, and the nit ticket's status and time on a work
      item. Needed by: the Locus dispatcher, so that a ticket the developer asked for is
      not a request nobody can see.
- [x] **S34 — `Finding::is_posted`.** The one rule the composed body is filtered by, in one
      place: disposition `in_draft` and an open round status.

### Added by DEV-890, for how long each of the seven steps took

Migration 12 on this branch. It was written as 11 and renumbered when DEV-878's own 11
merged first — the number is always the next free one, for the reason `migrations.rs`
gives.

- [x] **S35 — `review_layer_states`.** `(review_id, number, state, detail, entered_at)`,
      append-only, read in `id` order. The table specified above. Needed by:
      `layers[].runs`, `layers[].seconds`, `timings`, and `GET /timings`.
- [x] **S36 — `reviews.last_activity_at`.** Nullable, moved by every write to a review and
      by no read. Needed by: `timings.last_activity_at` and
      `in_progress[].last_activity_at`.
- [x] **S37 — an injected clock.** `Store::open_with_clock`, and `Clock::fixed` behind the
      `fixed-clock` feature so a release binary cannot build a clock that lies. It is what
      lets a test assert a duration without sleeping for it, and it is why no write
      function takes a timestamp.
- [x] **S38 — `Store::review_timings`** and **`Store::finished_review_timings`**. One read
      each: one review's figures, and every posted review's. Needed by:
      `getReview.timings` and `listReviewTimings`.
- [x] **S39 — `Store::draft_ready_at`.** When step 6 last entered `waiting_on_you`. Needed
      by: `drafts_to_approve[].draft_ready_at`.
- [x] **S40 — `put_draft` writes layer 6.** On `ready` only, in the same transaction, which
      is where S39's answer comes from.

**What DEV-888 will have to do about this.** `review_layer_states` is keyed on the review
and the step, so an attempt that is set aside must keep its own rows: either the restarted
attempt is a new review id — in which case nothing here changes — or one review id covers
several attempts, in which case the table needs an attempt column and the derivation needs
to group by it. Nothing in this slice deletes or rewrites a row, so a set-aside attempt's
record is already left alone.

### Added by DEV-892, for the two or three words a column heading can be

Migration 13 on this branch — the next free one, for the reason `migrations.rs` gives.

- [x] **S41 — `brief_problems.label`.** Nullable, no length enforced, the empty string
      refused by `put_brief` beside the blank `detail_title` it sits next to. Needed by:
      `brief.problems[].label`, which is what heads a problem's column on the Alternatives
      page. Null on every problem already recorded, and the page then heads the column with
      the number alone — **never with `was_wrong`**, which is a line of prose and on a real
      review wrapped ten lines deep as a heading.

**Not added to the problem statement.** `GET …/brief/problem-statement` still serves
`number` and `was_wrong` and nothing else. A label names a problem for a column heading and
a pass that has not seen the answer reads sentences, so there is nothing for it to do there;
`crates/server/src/wire.rs` says so at the projection rather than leaving it to be
rediscovered.

### Not a store change, but do not miss it

- **Times.** The store holds `Timestamp = i64`, epoch seconds. The contract is RFC 3339.
  The conversion belongs in the server at this boundary; no migration is needed. It is
  listed because it is the one mismatch that will look like a bug the first time somebody
  serialises a `Review` straight out of the store crate.
- **`Severity`, `Disposition`, `OutcomeKind`, `Actor`, `RuleStage`** are the same five
  closed sets as `model.rs`, with the same wire strings. `FindingDecision` and
  `DraftSectionKind` are two more, added by DEV-877. `DraftStatus`, `ReviewEvent`,
  `NitTicketStatus`, `ReviewLayerName` and `ReviewLayerState` are new and should be added
  as `string_enum!` sets so they keep naming their own valid values in errors.

### Facts on the mockups that no store change can supply

These are not migrations. Each one needs a source Review Desk has not got, and no filed
issue gives it one. Every field is declared nullable, and the dashboard must render the
null.

| Fact | Where | Who owns it |
|---|---|---|
| "Your PRs with no reviewer", and those PRs' description lint | Inbox | GitHub. Reachable in principle — see "Reading GitHub" below — but no endpoint or issue covers listing the developer's own pull requests. |
| "session alive" | Inbox, in progress | Allele. The store holds `session_id` and nothing about liveness. |
| What the session is doing (`getReviewSession`'s `reading`) | Every review page | Allele, **asked by the server when the page asks** rather than stored: the record holds the session id and the server reads Allele's control socket for the rest. Null when there is no session or no Allele. |
| "9 description problems caught by the CI check" | Inbox | A CI run. The brief puts `pr_lint.py` in CI explicitly outside this project. |
| "Caught by the check", "Raised in a review since" | Rules | The same CI source. |
| "last said by a human reviewer 19 days ago" | Rules | A GitHub harvest. DEV-859 harvests four kinds of outcome; this is not one of them. |
| "Same answer on re-run 9 of 10" | Rules | The replay consistency check (slice 5, not filed). |

## Reading GitHub

**One operation reads GitHub: `POST /reviews`, and only to resolve a head commit the
caller did not supply.** Nothing in this contract writes to GitHub.

The Inbox's "Start a review" has a pasted pull request link and nothing else, so
`head_sha` is optional on `StartReviewRequest`. When it is omitted the server reads the
pull request and resolves the head commit, the title and the changed-line count, then
creates the review.

**The head is resolved before the review exists, not afterwards.** The alternative — create
the review now, let a review session fill the head in later — was considered and rejected:

- The store finds an existing review by repository, number and head commit
  (`find_review_by_head`), and DEV-851 requires `review open` called twice with the same
  head to return the same review. A review with no head cannot be matched, so a second
  click of "Understand it first" would create a second review.
- `round` is "which round of review this is on that pull request". Which round a commit is
  depends on the commit, so a round assigned before the head is known can turn out to be a
  second round on the first round's commit.
- It would need a nullable column, a new state meaning "head not yet known", and a write to
  resolve it. Resolving at creation needs no store change at all.

**How the server reads it.** By running `gh`, as `crates/harvest/src/gh.rs` does: Review
Desk handles no tokens, uses whatever login the developer already has, and reads only. That
crate's `GitHub` trait returns a `PullRequest`, which since DEV-862 carries the title and
the changed-line count beside the head commit — one response, three facts. **This contract
names no crate**; how the server reads is the server's business. See S22, which was wrong
about this until DEV-862 and says how.

**When the read fails**, `POST /reviews` returns `github_unavailable` and creates nothing.
That code is separate from `store_unavailable` because it is the developer's environment
rather than their request or a broken Review Desk: `gh` missing, or not logged in. The
screen can then say which, and offer the link again.

## What looks wrong

Recorded here rather than acted on, because DEV-854 says to specify and not to implement.

1. **The One review mockup has no control for either write DEV-854 assigns to that
   screen.** Confirming a brief and changing a finding's disposition both need a button
   that is not drawn. The Inbox's "Read brief" links to this screen, so the confirmation
   has to happen here. DEV-855's acceptance criteria require confirming a brief to work.
2. **DEV-854's screen table gives the Inbox no writes**, but the Inbox mockup has "Start
   a review" with a button, and DEV-855 requires it. The endpoint exists here.
3. **"Request review" cannot be built as drawn** without the API *writing* to GitHub,
   which DEV-854 forbids. Reading is now allowed and does not help here: adding a
   reviewer is a write.
4. **The merged `Rule` cannot support the Rules screen** as drawn: no counts, no
   staleness, no reason on a stage change, and no finding-to-rule citation. S11–S16 and
   S19 are the gap. The brief says "Rules carry counts and go stale when nothing cites
   them", so this is a gap against the brief, not only against the mockups.
5. **`Brief::option_map` as one `String`** cannot serve the option cards. S3.
6. **I had this wrong, and it is recorded rather than quietly fixed.** Earlier versions
   of this README said "Review Desk does not read GitHub, by design" and required
   `head_sha` on `POST /reviews`, which made the Inbox's "Start a review" unbuildable —
   the screen has only a link. That claim was an inference from the brief's "one owner per
   fact", not a rule anyone wrote: DEV-854 forbids the API **posting** to GitHub, and
   DEV-859 reads it. Found by the DEV-855 session, 8 October 2026.
7. **Six figures on the mockups have no data source at all** — the table above. The
   Inbox and Rules screens will have visible holes on first run, and the brief's "absent
   is silent, broken is loud" suggests they should read as absent rather than as zero.
8. **Board A3's "Touches F1, F6" column against each commit cannot be derived from what
   DEV-873 asks for.** Two of the three commits on the board are matched to a finding by
   attribution — `round_status_commit` and `introduced_by_commit` — and the third, which
   only adds a test, is shown against F3 by nothing the record holds. The page can match
   `commits_since_previous_round[].files` against `findings[].file`, which is what the
   `late` flag does; that does not produce the board's third row. Recorded rather than
   invented: DEV-873's own table asks for "id, a one-line summary, files touched" and
   nothing more.
9. **Board A3's "Across both rounds" panel — raised, fixed, accepted or ticketed, open,
   introduced by a fix — is five pull-request-wide totals that DEV-873 does not ask for.**
   Four of the five are summable from `rounds[].statuses`; "introduced by a fix" is not,
   because `rounds[].statuses` counts statuses and not attributions. Left out rather than
   guessed at, and it overlaps DEV-875.
10. **A fixed finding keeps whatever disposition it was carried with.** `lint.findings_expected`
   counts findings at `in_draft`, so a fixed finding carried as `in_draft` is still expected
   in the draft body — and the board says "Fixed · 2 · nothing to post". Nothing in DEV-873
   decides a disposition from a status, deliberately: that is the draft's composition, and
   an agent sets it with `finding set`. `RoundStatus`'s own description in `openapi.yaml`
   claimed a fixed finding was "absent from the draft", which was this gap written up as
   though it were closed; corrected.

   **Answered by DEV-877, in the composition rather than in the disposition.** A finding
   block posts only while its finding is at `in_draft` *and* its round status is open, so a
   fixed finding is not posted as an open finding whatever disposition it carries — and a
   write that tries to put one in the body is refused. `lint.findings_expected` is still
   the count of `in_draft` findings, which is the agent's own measure of its draft and is
   not derived here.

11. **"Ticket what is left, and approve" cannot link to the ticket.** Board A3 says the
   approval links to the ticket it files. No ticket id exists at the moment of approval,
   because Review Desk files no ticket; only the session that files it can add that line.
   The endpoint records everything else. See "Every button".

12. **`outcome add` on the command line can write an outcome of a decision's kind with
   actor `developer`.** It cannot *make* a decision — it changes no disposition, no
   severity, no round status and no block of the body, so the draft and what gets posted
   are untouched — but a row saying "the developer cut F2" can be written by an agent, and
   the Draft preview's `edits[]` would list it. The actor has been an argument since PR #1
   and the harvester needs it, so DEV-877 left it alone rather than narrowing an interface
   two other crates are written against. Worth closing when something needs the edits list
   to be evidence rather than a display.

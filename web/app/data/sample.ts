/*
 * Sample mode: invented records, in memory, behind the same twenty-two operations.
 *
 * **This is the only file in `web/` that names a fixture**, and nothing imports it unless
 * `source.ts` decides to — which a production build has already decided not to, so none of
 * this reaches a built dashboard. `test/architecture.spec.ts` and
 * `test/build-output.spec.ts` hold both halves of that.
 *
 * ## Why it survived the switch to the API
 *
 * Two reasons, and neither is nostalgia. The component tests mount five screens and assert
 * what they render; against a real server they would be a server test wearing a component
 * test's clothes, and they would need one running to say anything at all. And a developer
 * changing a screen can see it with records on it without starting a binary and seeding a
 * database.
 *
 * ## It refuses the way the server refuses
 *
 * A write here raises `DeskRequestError` with the contract's own `code` — `invalid_value`
 * for a reason the server would have required, `conflict` for a draft that cannot be
 * edited, `github_unavailable` for a machine where `gh` is not logged in. That is what
 * makes a refusal state tested here a refusal state that works in the binary: the screens
 * branch on `code`, and sample mode speaks the same six.
 *
 * The one thing it cannot be faithful about is a server that is not running, which is why
 * `test/desk.spec.ts` reaches for `api.ts` with a stubbed `fetch` for that state.
 */

import { reactive } from 'vue'

import type { DeskBackend, DraftEditToRecord } from './backend'

import { DeskRequestError } from './fault'
import desk from './desk.json'
import drafts from './drafts.json'
import reviews from './reviews.json'
import rules from './rules.json'
import sampleEvidence from './evidence.json'
import { visibleWords } from '~/utils/draft'
import {
  composeBody,
  composeThreads,
  findingHeading,
  isPosted,
  SEVERITY_LABELS,
} from '~/utils/houseStyle'
import { count, reviewWorkInWords, reviewWorkIsOneThing } from '~/utils/format'
import { nothingMoved } from '~/utils/rounds'
import type { ReviewTab } from '~/utils/reviewTabs'
import type {
  AddFindingRequest,
  PromptedBy,
  SuggestionAnswer,
  ReviewLayerName,
  ReviewMessage,
  MessageAbout,
  Brief,
  DecideFindingRequest,
  DeskSource,
  Disposition,
  DraftDetail,
  DraftHistory,
  EvidenceRun,
  DuplicateRounds,
  DuplicateRoundsPage,
  ExtraRound,
  Finding,
  FoldedRound,
  FindingDecision,
  FindingDecisionMade,
  Inbox,
  InboxAwaitingSessionItem,
  InboxNewestRound,
  InboxPr,
  LeftTheDesk,
  NitTicket,
  NotForSigning,
  Outcome,
  OutcomeKind,
  PrState,
  ReleasedReview,
  RepoName,
  RepoSummary,
  Review,
  ReviewDetail,
  ReviewEvent,
  ReviewList,
  ReviewsShown,
  RoundStatus,
  RoundStatusCounts,
  RoundSummary,
  Rule,
  RuleStage,
  RulesPage,
  SampleReviewRequest,
  SeverityCounts,
  TicketedAndApproved,
} from '~/types/desk'

/*
 * `7`, not `number`. The contract declares `layers_total` as a constant — the screen's
 * "Layer 5 of 7" needs no constant of its own — and the generated type says so, so this one
 * has to be the literal rather than widen.
 */
const LAYERS_TOTAL = 7 as const

/** The whole desk, cloned so a write can never reach the fixture files. */
export function loadSource(): DeskSource {
  return structuredClone({
    reviews: reviews as unknown as ReviewDetail[],
    drafts: drafts as unknown as DraftDetail[],
    rules: rules as unknown as Rule[],
    summary: desk.summary,
    repos: desk.repos,
    own_prs: desk.own_prs,
    /*
     * **The one fixture here that is not a review.** DEV-996: a review GitHub has asked
     * for, recorded before any round of it exists. Cast like the others, because the
     * fixture file is JSON and the type is the record's.
     */
    review_requests: desk.review_requests as DeskSource['review_requests'],
    messages: [],
    handled_without_you: desk.handled_without_you,
    session_liveness: desk.session_liveness as Record<string, boolean | null>,
    // No Allele in sample data: no reading of any session, unless a test puts one here.
    session_readings: {},
    // Nor a GitHub: every pull request is somebody else's, unless a test says otherwise.
    whose: {},
    github_available: desk.github_available,
    // No rulebook in sample data, unless a test puts one here.
    rulebook: null,
  })
}

const source = reactive<DeskSource>(loadSource())

/**
 * Put the desk back as it loaded, optionally with some of it replaced.
 *
 * Tests use this to reach a state no fixture of the record could express — a machine where
 * `gh` cannot be read, for instance, or a database with nothing in it. No screen calls it.
 */
export function resetSource(overrides: Partial<DeskSource> = {}) {
  Object.assign(source, loadSource(), overrides)
}

/** The desk as it stands, for a test that wants to read it without a screen. */
export function currentSource(): DeskSource {
  return source
}

function nowIso(): string {
  return new Date().toISOString()
}

/* ------------------------------- The refusals -------------------------------- */

/** The server's `not_found`, for a review, finding, draft or rule that is not there. */
function notFound(what: string): DeskRequestError {
  return new DeskRequestError({
    code: 'not_found',
    message: `Review Desk holds no ${what}.`,
    field: null,
    expected: null,
    status: 404,
  })
}

/** The server's `invalid_value`, which has to say what it would have accepted. */
function invalidValue(field: string, message: string, expected: string): DeskRequestError {
  return new DeskRequestError({
    code: 'invalid_value',
    message,
    field,
    expected,
    status: 400,
  })
}

/** The server's `conflict`: a statement about the record, not about the request. */
function conflict(message: string): DeskRequestError {
  return new DeskRequestError({
    code: 'conflict',
    message,
    field: null,
    expected: null,
    status: 409,
  })
}

/* ------------------------------- Reading it ---------------------------------- */

function reviewById(id: number): ReviewDetail | undefined {
  return source.reviews.find(item => item.review.id === id)
}

/**
 * What the pull request a review belongs to was last seen to be.
 *
 * **The state is the pull request's and the fixture keeps a copy of it per round**, which
 * is the record's own shape: only the round a harvest read gets its copy written. So
 * reading `detail.review.pr_state` answers a question about one round's last reading, and
 * that was the whole of DEV-957 — Patrick's #2350 has four rounds and one harvest between
 * them, and the queue held three drafts on a merged pull request for ever.
 *
 * The highest-numbered round that holds a state decides it, which is the server's
 * `pr_state!()` clause and carries its argument: a pull request closed, reopened and
 * reviewed again holds `closed` on an early round for ever, so "any settled round" would
 * finish a live pull request. Unlooked-at reads as open.
 */
function prStateOf(repo: string, pr: number): PrState | null {
  return freshestReading(repo, pr)?.review.pr_state ?? null
}

/** When it reached that state, from the same reading. Null while GitHub gave no time. */
function prStateAtOf(repo: string, pr: number): string | null {
  return freshestReading(repo, pr)?.review.pr_state_at ?? null
}

/**
 * The round of this pull request whose harvest reading is freshest.
 *
 * The highest-numbered round that holds a state: within a sweep the rounds are read in
 * order, so the highest round's reading is the latest there is, and the two readings can
 * only disagree in the direction that makes this right — GitHub cannot un-merge a pull
 * request, and a `closed` that a later round reads as `open` is a reopen.
 */
function freshestReading(repo: string, pr: number): ReviewDetail | undefined {
  return source.reviews
    .filter(detail => detail.review.repo === repo && detail.review.pr === pr)
    .filter(detail => detail.review.pr_state != null)
    .sort((a, b) => b.review.round - a.review.round)
    .at(0)
}

/** Whether this review's pull request is finished with: merged or closed. */
function isFinished(detail: ReviewDetail): boolean {
  const state = prStateOf(detail.review.repo, detail.review.pr)
  return state === 'merged' || state === 'closed'
}

/**
 * The reviews that are still on the desk.
 *
 * **Every group of the queue is built from this and not from `source.reviews`**, which is
 * what the server's own queries do — one clause, pasted into each of them, so that a group
 * added later cannot quietly put a review back in front of the developer that has left.
 *
 * **Three ways of leaving, and the same exclusion**, which is the server's `IN_PLAY`: the
 * developer dismissed it, its pull request merged or closed, or the pull request is out of
 * play. A dismissal is somebody's act, a finish is something that happened and out of play
 * is the author pulling the change back — and none of the three is anybody's turn. It said
 * two until DEV-996 noticed it: DEV-962 added the third to `isOffTheDesk` below and this
 * sentence, which is the one a reader meets first, was left behind.
 *
 * The round arithmetic and `reviewById` deliberately read every review, whatever became of
 * it: a round that has left is still a round the pull request reached, and the review is
 * still a page the developer can open.
 */
function inPlay(): ReviewDetail[] {
  return source.reviews.filter(detail => !isOffTheDesk(detail))
}

/**
 * Whether this review has left the desk, any of the three ways. The predicate behind
 * `inPlay`.
 *
 * **Out of play is the third, and it was missing.** DEV-962 added it to the server's
 * `IN_PLAY` — a pull request converted to a draft, or whose review request was withdrawn,
 * "leaves the queue and returns when it's ready or re-requested" — and this predicate
 * asked only the other two, so sample mode and the real server disagreed about the one of
 * the three that undoes itself. **It hid nothing until DEV-994**, because every group was a
 * positive predicate and a missing exclusion only ever kept a row *in*; the new group is a
 * complement, so the same omission would have drawn every out-of-play pull request as
 * "Requested, not started". Found by a red-team pass over DEV-994's design, before the
 * group existed.
 *
 * The fixtures all carry `out_of_play: null`, so this changes nothing anybody can see
 * today; the web tests inject a value to exercise it, which is how the other two ways off
 * the desk are tested here too.
 */
function isOffTheDesk(detail: ReviewDetail): boolean {
  return (
    detail.review.dismissed_at != null
    || detail.review.out_of_play != null
    || isFinished(detail)
  )
}

/**
 * The reviews GitHub has asked for that nothing on the desk answers.
 *
 * **The sample backend's copy of `Store::open_review_requests`, and it has to have one.**
 * Two backends serve this screen and each implements the rule — the alternative is a demo
 * that draws a group the binary does not, which is the omission DEV-994's red team found
 * in this very file. Three exclusions, each the server's:
 *
 * * **withdrawn**, which is GitHub no longer asking;
 * * **satisfied**, which is a round of that pull request opened *at or after* the ask. At
 *   or after rather than after: the record's resolution is one second, and a dispatcher
 *   that records a request and starts a session in one tick is the ordinary case. Every
 *   round counts, whatever became of it — a round that opened and was then dismissed or
 *   merged still answered the request, and filtering those out would draw the pull request
 *   here the moment its round left the desk;
 * * **the record's own answer that the pull request is not to be worked on**: merged or
 *   closed, out of play, or its newest round dismissed. A dismissal is the developer
 *   saying they will not act, and a group that put the pull request back in front of them
 *   under another heading would undo their own act. Unconditional rather than compared
 *   against the ask, which is the server's argument: `requested_at` is last-write-wins, so
 *   a clause comparing two times is one a caller can walk past by moving one of them.
 *
 * **Times are compared as instants, not as text.** The store compares two integers; these
 * fixtures are ISO strings, and text comparison is only chronological while every one of
 * them is spelled the same way — `'2026-10-12T16:40:00+00:00' >= '2026-10-12T16:40:00Z'`
 * is false, because `+` sorts below `Z`, though the two are the same moment. Parsing is
 * what makes the two backends answer the same question, and it is what makes a
 * `requested_at` written as a number by mistake fail loudly rather than compare false
 * against every round in silence.
 */
function outstandingRequests(): SampleReviewRequest[] {
  return source.review_requests.filter((request) => {
    if (request.withdrawn_at != null) return false
    const rounds = source.reviews.filter(
      detail => detail.review.repo === request.repo && detail.review.pr === request.pr,
    )
    const asked = Date.parse(request.requested_at)
    const satisfied = rounds.some(detail => Date.parse(detail.review.created_at) >= asked)
    const gone = rounds.some(
      detail =>
        detail.review.out_of_play != null
        || isFinished(detail)
        || (detail.review.dismissed_at != null && isNewestRound(detail)),
    )
    return !satisfied && !gone
  })
}

/**
 * Whether this is the newest round of its pull request.
 *
 * **An unposted round a newer round supersedes can never be the review that posts**, so it
 * is not work waiting on anybody — DEV-957's comment, where #2316 drew two rows, round 1
 * and round 2 both "Draft ready". It counts every round, dismissed or finished, which is
 * the server's `NEWEST_ROUND` and its argument: filtering the arithmetic too would make
 * round 1 the live round again the moment round 2 was dismissed.
 */
function isNewestRound(detail: ReviewDetail): boolean {
  return newestRoundByPr().get(`${detail.review.repo}#${detail.review.pr}`)
    === detail.review.round
}

/**
 * Every round of this review's pull request, as `GET /reviews/{id}` carries them.
 *
 * **Derived at the moment it is read, for the reason `notForSigning` gives**: the fixtures
 * already hold every round as a review of its own — `globex/portal#2350` is four of them —
 * so a `rounds` array written into `reviews.json` would be a second copy of what the
 * reviews beside it say, and the two could come to disagree about which round posted.
 *
 * Oldest first and counting every round, dismissed or finished, which is the server's own
 * order and its rule: a round that has left is still a round the pull request reached.
 *
 * `commits` is 0 throughout, because the fixtures record no commit comparison for any
 * round. That is the record's own "none recorded" rather than a stub — `rounds[].commits`
 * is three-valued through `commits_since_previous_round` being empty either way, and the
 * fixtures' is empty.
 */
function roundsOf(detail: ReviewDetail): RoundSummary[] {
  return source.reviews
    .filter(one => one.review.repo === detail.review.repo && one.review.pr === detail.review.pr)
    .sort((one, two) => one.review.round - two.review.round)
    .map((one) => {
      const draft = draftById(one.review.id)
      const outcomes = one.outcomes ?? []
      return {
        review_id: one.review.id,
        round: one.review.round,
        head_sha: one.review.head_sha,
        created_at: one.review.created_at,
        /*
         * **Derived from the round's own `dismissed_at`, as `Store::rounds` derives it.** A
         * dismissed round stays in this list — a hole where round 2 was would read as a gap
         * in the record — so the flag is what tells it from a live one, and every other
         * field on a summary is a count that looks the same either way (DEV-954).
         */
        dismissed: one.review.dismissed_at != null,
        posted_at: draft?.draft.posted_at ?? null,
        event: draft?.draft.event ?? null,
        findings: one.findings.length,
        commits: 0,
        replies: outcomes.filter(outcome => outcome.kind === 'replied').length,
        threads_resolved: outcomes.filter(outcome => outcome.kind === 'thread_resolved').length,
        statuses: roundStatuses(one),
        /*
         * **Whether that round wrote a brief, which is the question itself.** Nothing
         * carries a brief between rounds, so a round holds one or holds none — and the
         * fixtures say so directly: `#2350` round 1 has none and round 2 has one, which is
         * the case that makes guessing the first round wrong.
         */
        brief_written: one.brief != null,
      }
    })
}

/**
 * How one round's findings stand.
 *
 * A finding with no `round_status` counts as `new`, which is not a guess: the column is
 * `NOT NULL DEFAULT 'new'`, so that is what the store holds for a finding nothing has
 * decided about. The fixtures predate the column and record none.
 */
function roundStatuses(detail: ReviewDetail): RoundStatusCounts {
  const counts: RoundStatusCounts = {
    new: 0,
    fixed: 0,
    still_open: 0,
    accepted: 0,
    withdrawn: 0,
    ticketed: 0,
  }
  for (const finding of detail.findings) {
    counts[finding.round_status ?? 'new'] += 1
  }
  return counts
}

/** Whether this review's own review is on GitHub: a posted draft, or a recorded id. */
function isPostedReview(detail: ReviewDetail): boolean {
  const draft = draftById(detail.review.id)
  return draft?.draft.posted_at != null || detail.review.github_review_id != null
}

/**
 * Why nothing on this review may be signed off, or null when it may.
 *
 * **The binary's `not_for_signing`, derived from the same facts in the same order**: the
 * draft page draws its sentence from this and the refusals below are raised from it, so a
 * screen tested on fixtures cannot offer a sign-off the record would refuse.
 *
 * Dismissed before finished, because a dismissed review that then merges stays dismissed.
 * Finished before superseded, because once the pull request is over which round is newest
 * no longer matters. A posted round is never superseded: it did post, and a later round
 * does not unmake that.
 */
function notForSigning(detail: ReviewDetail): NotForSigning | null {
  if (detail.review.dismissed_at != null) return { reason: 'dismissed' }

  const state = prStateOf(detail.review.repo, detail.review.pr)
  if (state === 'merged' || state === 'closed') {
    return {
      reason: 'finished',
      how: state,
      at: prStateAtOf(detail.review.repo, detail.review.pr),
    }
  }

  const newest = newestRoundByPr().get(`${detail.review.repo}#${detail.review.pr}`)
    ?? detail.review.round
  if (newest > detail.review.round && !isPostedReview(detail)) {
    return { reason: 'superseded', by_round: newest }
  }
  const draft = draftById(detail.review.id)?.draft
  if (draft && draft.posted_at == null && detail.review.github_review_id != null) {
    return { reason: 'older_on_github' }
  }
  return null
}

function draftById(id: number): DraftDetail | undefined {
  return source.drafts.find(item => item.draft.review_id === id)
}

/** The versions of each draft, from the first time one is asked for or changed. */
const kept = new WeakMap<DraftDetail, DraftHistory>()

function historyOf(detail: DraftDetail): DraftHistory {
  const held = kept.get(detail)
  if (held) return held
  const { body, updated_at } = detail.draft
  const first: DraftHistory = {
    story: null,
    at: null,
    meanwhile: null,
    versions: [{ version: 1, written_by: 'session', written_at: updated_at, body, comments: [], changed_since: [] }],
  }
  kept.set(detail, first)
  return first
}

/** Put the developer's text in the draft, and keep it as the next version. */
function asEdited(
  detail: DraftDetail,
  body: string,
  at: string,
  by: 'developer' | 'brought_back' = 'developer',
): void {
  const history = historyOf(detail)
  detail.draft.body = body
  detail.draft.updated_at = at
  if (history.versions.at(-1)!.body === body) return
  const version = history.versions.length + 1
  history.versions.push({ version, written_by: by, written_at: at, body, comments: [], changed_since: [] })
  history.story = by === 'developer' ? 'edited' : 'brought_back'
  history.at = at
}

function bringBackDraft(id: number, version: number): DraftDetail {
  const detail = draftById(id)
  if (!detail) throw notFound(`draft on review ${id}`)
  if (detail.draft.status === 'approved' || detail.draft.status === 'posted') {
    throw conflict(`This draft is ${detail.draft.status}, so it stays as it is.`)
  }
  const back = historyOf(detail).versions.slice(0, -1).find(one => one.version === version)
  if (!back) throw notFound(`draft version ${version} of review ${id}`)
  asEdited(detail, back.body, nowIso(), 'brought_back')
  relint(detail)
  return detail
}

/**
 * The ticket and its address, for an inbox item that makes a queue row.
 *
 * **On every array that is about a review**, which is what the contract requires and what
 * the queue needs: it draws one row per pull request, so a review reaches its row through
 * `briefs_to_confirm`, `drafts_to_approve` or `author_replies` depending on what it is
 * waiting for — and a pair served on only one of those means a review whose brief is
 * confirmed and whose draft is waiting has a ticket on the record and no way to reach it.
 *
 * `in_progress` and `posted_awaiting_author` carry it too, because a review can be in one
 * of those and in none of the other three: a session is working, or an author has not
 * answered, and nothing is waiting on the developer. Those rows are drawn from those arrays
 * directly. `own_prs_without_reviewer` is the one array with no ticket, and it is the one
 * with no review.
 */
function ticketOf(detail: ReviewDetail): { ticket_id: string | null, ticket_url: string | null } {
  return {
    ticket_id: detail.review.ticket_id ?? null,
    ticket_url: detail.review.ticket_url ?? null,
  }
}

/**
 * Whether a later posted round of this pull request has already answered this outcome.
 *
 * **The sample backend's copy of `ALREADY_REVIEWED`, and it has to have one.** Without it
 * the demo mode draws a stale item the real API does not, which is the one way the two
 * surfaces are allowed to differ and should not.
 *
 * **Two halves, partitioned on the outcome's kind, as the SQL const is.** DEV-983: an
 * earlier round's `code_changed_after` whose commit is the recorded head of a *later* round
 * that has **posted** is work somebody has done — the round that posted read that code.
 * DEV-990: anything else an author or the harvester recorded names no commit, so the
 * question is *when* — a later round that opened after it happened and has posted is a
 * review that had it in front of it. `alreadyAnswered` below is that half.
 *
 * **For the code change, either commit the detail carries will answer**: the commit the
 * change is at, or the commit the `compare A...B` it was read from ends at. The second is
 * what makes "at or before" decidable — a change at a commit between two rounds has its own sha in neither round's
 * head, but the comparison it was found in ends at a head that did post.
 *
 * **The code-change half errs toward showing.** Ancestry is in no record here, so only the
 * rounds' own heads have a known position; a commit this does not recognise is shown. A
 * detail that is not JSON is the same answer, which is why the parse is in a `try`:
 * `outcome add --detail` takes free text and the server's clause guards the same case with
 * `json_valid`. `alreadyAnswered` carries the other half's own direction.
 *
 * **One document the two read differently, said rather than left to be found.** A detail
 * with the same key twice — `{"commit": "a", "commit": "b"}` — is valid JSON, and
 * `JSON.parse` keeps the last value where SQLite's `json_extract` returns the first. So the
 * two backends can disagree about such a document. Nothing in Review Desk writes one: the
 * harvester builds the detail with `serde_json::json!`, which has one key each. It is
 * reachable only by hand, through `outcome add --detail`.
 */
function alreadyReviewed(detail: ReviewDetail, outcome: Outcome): boolean {
  if (outcome.kind !== 'code_changed_after') return alreadyAnswered(detail, outcome)
  if (outcome.detail == null) return false

  let named: unknown
  try {
    named = JSON.parse(outcome.detail)
  }
  catch {
    return false
  }
  if (named == null || typeof named !== 'object') return false

  const fields = named as { commit?: unknown, basis?: unknown }
  const commits = new Set<string>()
  if (typeof fields.commit === 'string') commits.add(fields.commit)
  /*
   * **And the basis has to be a comparison, not merely text with `...` in it.** `detail` is
   * free text, and `{"basis": "annotation...d2e3f42"}` would otherwise hide a change on the
   * strength of a sentence claiming nothing about what any review read. `compare ` is the
   * one prefix the harvester writes, so it is the one prefix this reads. The SQL clause asks
   * the same, and `the_posted_test_here_is_the_one_review_is_posted_makes` is why both are
   * spelt out rather than shared.
   */
  if (typeof fields.basis === 'string' && fields.basis.startsWith('compare ')) {
    const at = fields.basis.indexOf('...')
    if (at >= 0) commits.add(fields.basis.slice(at + 3))
  }
  if (commits.size === 0) return false

  return source.reviews.some(other =>
    other.review.repo === detail.review.repo
    && other.review.pr === detail.review.pr
    && other.review.round > detail.review.round
    && isPostedReview(other)
    && commits.has(other.review.head_sha))
}

/**
 * Whether a later posted round opened after this outcome happened.
 *
 * **The other half of `ALREADY_REVIEWED`** — DEV-990. A pull request showed "The author
 * replied to F18 · replied to round 2" with "Read the reply", though round 3 had opened
 * eight minutes after those replies and posted twenty-nine minutes later. Round 3 is the
 * answer to the reply: its session read round 2's threads, because they were there to read
 * when it opened.
 *
 * **Both halves of the rule are load-bearing.** A round that opened *before* the reply
 * arrived may never have seen it, so such a reply stays in the queue — the safe direction
 * to be wrong in. And a round that has not **posted** is a review that has not happened,
 * so it has answered nothing; posted is asked the way `isPostedReview` asks it, which is
 * the one definition DEV-962 made.
 *
 * **Strictly after, and parsed rather than compared as text.** Two instants in the same
 * second leave the reply shown, which is one more glance rather than one reply nobody
 * reads. `Date.parse` of something that is not an instant is `NaN`, and every comparison
 * with `NaN` is false — so an unreadable timestamp shows too, which is the same direction
 * the clause errs in everywhere else. The SQL half compares two `INTEGER NOT NULL`
 * columns and cannot meet that case at all.
 */
function alreadyAnswered(detail: ReviewDetail, outcome: Outcome): boolean {
  const happened = Date.parse(outcome.occurred_at)
  if (Number.isNaN(happened)) return false

  return source.reviews.some((other) => {
    if (other.review.repo !== detail.review.repo) return false
    if (other.review.pr !== detail.review.pr) return false
    if (other.review.round <= detail.review.round) return false
    if (!isPostedReview(other)) return false
    return Date.parse(other.review.created_at) > happened
  })
}

/**
 * The acts on this review that are still waiting on the developer, in the record's order.
 *
 * The author's and the harvester's, minus what a later posted round has already answered —
 * a code change at a commit it read, or anything else it was opened after. Both halves of
 * the `author_replies` item are built from this one call, because the item's events and its
 * `replied_at` have to describe the same set.
 */
function stillWaiting(detail: ReviewDetail): Outcome[] {
  return detail.outcomes.filter(
    outcome => outcome.actor !== 'developer'
      /*
       * DEV-1344: what the harvester could not answer is not an act of anybody's, and the
       * store keeps it out with `NOT_AN_ACT`. Listed here, it would draw "the author did
       * something" about a finding whose reviewed commit is simply gone from GitHub.
       */
      && outcome.kind !== 'code_change_unknown'
      && !alreadyReviewed(detail, outcome),
  )
}

function prOf(detail: ReviewDetail): InboxPr {
  return {
    repo: detail.review.repo,
    pr: detail.review.pr,
    title: detail.review.title ?? null,
  }
}

/**
 * The severities of the findings that are **in the draft**, which is what the inbox's
 * "Draft ready" row counts.
 *
 * Not `severityTally`, which `utils/format` exports as the inverse — counts in, a
 * sentence out — and which this file already imports a sibling of. One name for two
 * functions with opposite signatures, one import statement apart, is a redeclaration
 * waiting for the first person who reaches for the other one.
 *
 * Separate from `retally` below, which counts the whole review for the One review
 * screen's own figures. Two questions, two counts, one place each.
 */
function draftSeverities(findings: Finding[]): SeverityCounts {
  const counts: SeverityCounts = { blocker: 0, should: 0, nit: 0, question: 0 }
  for (const finding of findings) {
    if (finding.disposition === 'in_draft') counts[finding.severity] += 1
  }
  return counts
}

/** Recount the tallies the API serves precomputed, after a disposition has changed. */
function retally(detail: ReviewDetail) {
  const severities = { blocker: 0, should: 0, nit: 0, question: 0 }
  const dispositions = { in_draft: 0, held_back: 0, suppressed: 0 }
  for (const finding of detail.findings) {
    severities[finding.severity] += 1
    dispositions[finding.disposition] += 1
  }
  detail.finding_severities = severities
  detail.finding_dispositions = dispositions
}

/**
 * Put the draft's held-back list and its ticket back in step with the findings.
 *
 * `DraftDetail.held_back` is a projection of the findings, not a second record of them, so
 * anything that moves a disposition has to rebuild it. Shared by the three operations that
 * do — a disposition change, a decision, and ticketing the rest — because the first of them
 * carried this inline and the next two would each have been a chance to forget a line of it.
 */
function syncHeldBack(owner: ReviewDetail, drafted: DraftDetail | undefined): void {
  if (!drafted) return
  drafted.held_back = owner.findings
    .filter(item => item.disposition === 'held_back')
    .map(item => ({
      finding_seq: item.seq,
      finding_key: item.key,
      claim: item.claim,
      severity: item.severity,
    }))
  drafted.nit_ticket = owner.nit_ticket
}

/**
 * The next outcome id, across the whole desk.
 *
 * The id is `int64` and unique per outcome in the contract, and outcomes live on their
 * review — so counting within one review would hand two reviews the same id. Read from the
 * records each time rather than held in a module variable, because `resetSource` puts the
 * desk back and a counter would keep climbing past what the fixtures hold.
 */
function nextOutcomeId(): number {
  const highest = source.reviews
    .flatMap(detail => detail.outcomes)
    .reduce((top, outcome) => Math.max(top, outcome.id), 0)
  return highest + 1
}

/** Re-run the review lint over a draft body, the way the server does on every save. */
function relint(detail: DraftDetail) {
  const owner = reviewById(detail.draft.review_id)
  const expected = (owner?.findings ?? []).filter(f => f.disposition === 'in_draft')
  const present = expected.filter(f => new RegExp(`\\b${f.key}\\b`).test(detail.draft.body))
  const words = visibleWords(detail.draft.body)
  const budget = detail.lint?.word_budget ?? null
  detail.lint = {
    ...detail.lint,
    visible_words: words,
    findings_in_body: present.length,
    findings_expected: expected.length,
    passes: (budget == null || words <= budget) && present.length === expected.length,
    checked_at: nowIso(),
  }
}

function isActive(rule: Rule): boolean {
  return rule.stage === 'active' || rule.stage === 'lint' || rule.stage === 'ci'
}

function inScope(rule: Rule, repo: string | null): boolean {
  if (repo == null) return true
  return rule.scope.kind === 'global' || rule.scope.repo === repo
}

/**
 * The highest round each pull request has reached, keyed `owner/repo#number`.
 *
 * Read by both the posted group and the reviews list, and built once for each rather than
 * twice: the two had the same four lines, the same key format and the same fold, which is
 * two places for one rule about what supersedes what.
 */
function newestRoundByPr(): Map<string, number> {
  const rounds = new Map<string, number>()
  for (const detail of source.reviews) {
    const key = `${detail.review.repo}#${detail.review.pr}`
    rounds.set(key, Math.max(rounds.get(key) ?? 0, detail.review.round))
  }
  return rounds
}

/**
 * The newest round of this review's pull request: which round, and which review it is.
 *
 * What an `author_replies` item carries so the queue's row can be the newest round —
 * DEV-983. That array is the one that can be about an older round, so without this a pull
 * request whose round 1 was replied to and whose round 2 has been opened and not yet
 * written to is in the answer through that item alone, and the page cannot know round 2
 * exists.
 *
 * **Every round, whatever became of it**, which is `Store::newest_round`'s own rule: a
 * number that fell back to an earlier round the moment the newest was dismissed would name
 * a round the record would not open next.
 */
function newestRoundOf(detail: ReviewDetail): InboxNewestRound {
  const newest = source.reviews
    .filter(other =>
      other.review.repo === detail.review.repo && other.review.pr === detail.review.pr)
    .reduce((top, other) => (other.review.round > top.review.round ? other : top), detail)
  return {
    review_id: newest.review.id,
    round: newest.review.round,
    title: newest.review.title ?? null,
    ticket_id: newest.review.ticket_id ?? null,
    ticket_url: newest.review.ticket_url ?? null,
  }
}

/** The whole Inbox, recomputed from the desk — the shape `GET /inbox` serves. */
function inbox(): Inbox {
  /*
   * **A brief recorded as needing no confirmation is not in this group**, which is what
   * the server does: the group exists to ask the developer for the one act that field
   * says was unnecessary, so listing it would be asking for it anyway. The review is
   * still on the One review screen, where the developer can read it and still send the
   * draft back.
   */
  const briefs_to_confirm = inPlay()
    /*
     * **And only the newest round**, which is the server's `NEWEST_ROUND` on this group:
     * confirming the problem of a round whose commit the author has pushed past asks a
     * session to carry on reviewing a commit nobody is looking at.
     */
    .filter(isNewestRound)
    .filter(detail => detail.brief && !detail.brief.confirmed && detail.brief.confirmation_required)
    .map(detail => ({
      review_id: detail.review.id,
      pull_request: prOf(detail),
      ...ticketOf(detail),
      /*
       * Which round this brief belongs to. Every item that makes a queue row carries one
       * since DEV-957: the row is one pull request, assembled from items that may be about
       * different rounds.
       */
      round: detail.review.round,
      brief_ready_at: detail.brief!.updated_at,
      /* The session held at layer 2 only if nothing after it has run. */
      blocks_later_layers: detail.layers
        .filter(item => item.number > 2)
        .every(item => item.state === 'pending'),
    }))

  /*
   * **Every ready draft, confirmed brief or not**, which is what the server does and what
   * this filtered out until DEV-862's end-to-end test caught the two disagreeing.
   *
   * The Inbox is what is waiting on the developer, and a draft at `ready` is waiting on
   * them whatever layer 2 says. A session may run ahead of the confirmation — the contract
   * gives the brief item `blocks_later_layers` precisely to say whether it did — so hiding
   * the draft would mean a review whose session ran ahead showed nothing to do while a
   * finished draft sat behind it.
   */
  const drafts_to_approve = source.drafts
    .filter(detail => detail.draft.status === 'ready')
    .map(detail => ({ detail, owner: reviewById(detail.draft.review_id) }))
    /*
     * **And the owner is a review in play**, which the other four groups get from
     * `inPlay()` and this one has to say for itself: it is built from the drafts rather
     * than from the reviews, so the filter those four share never reaches it. The server's
     * `reviews_with_draft_status` carries `AND {IN_PLAY}` for this same group, and a
     * dismissed review left under "Drafts to approve" here would be sample mode
     * disagreeing with the binary about a screen this file exists to draw.
     */
    .filter(pair => pair.owner != null && !isOffTheDesk(pair.owner))
    /*
     * **And only the newest round.** DEV-957's comment measured it: #2316 drew two rows,
     * round 1 and round 2 both "Draft ready", and signing round 1 off would have asked a
     * session to post a review of a commit the author has pushed past. A superseded
     * *posted* draft is not in this group anyway — its status is `posted`, not `ready` —
     * so this takes out exactly the rounds that can never post.
     */
    .filter(pair => isNewestRound(pair.owner!))
    .map(({ owner }) => ({
      review_id: owner!.review.id,
      pull_request: prOf(owner!),
      ...ticketOf(owner!),
      round: owner!.review.round,
      /*
       * **The findings in the draft, not the review's**, which is what the binary sends
       * and what the row is captioned as: "Draft ready · 1 blocker, 2 should". This sent
       * `finding_severities` — every finding on the review — so the tally counted nits
       * that had been held back for a ticket and findings that had been set aside, beside
       * a cell saying how many of them were held back. Found during DEV-919 and named in
       * DEV-930's note; the contract now says which findings the figure counts, because
       * saying nothing is how three implementations came to answer it three ways.
       */
      severities: draftSeverities(owner!.findings),
      held_back: owner!.finding_dispositions.held_back,
      is_delta: owner!.review.round > 1,
      /*
       * When the draft became ready: step 6 entering `waiting_on_you`, which the server
       * reads out of the same record. The queue's age cell said "no time recorded" over
       * this row until DEV-890, and a review whose step 6 has not got there yet still
       * says so.
       */
      draft_ready_at: owner!.timings.draft_ready_at,
    }))

  const author_replies = inPlay()
    .map(detail => ({
      review_id: detail.review.id,
      pull_request: prOf(detail),
      ...ticketOf(detail),
      /*
       * **Which round was replied to**, since DEV-957: the queue draws one row per pull
       * request, and a reply is on the round that was posted — which can be older than the
       * round the row is numbered for.
       */
      round: detail.review.round,
      /*
       * **And the round the row itself is**: its number, the review to link and the ticket
       * it draws. The server reads this off `Store::newest_round`; see `newestRoundOf`.
       */
      newest_round: newestRoundOf(detail),
      /*
       * **What is still the developer's to read**, which is not every act the author or the
       * harvester recorded: a code change a later posted round has already reviewed is out
       * (DEV-983), and so is anything else it was opened after (DEV-990). One list, read
       * twice below, because the events and the time have to be about the same set — the
       * row's age comes off this and a figure dated from an event the row does not draw is a
       * figure about nothing the reader can see.
       */
      events: stillWaiting(detail).map(outcome => ({
        finding_seq: outcome.finding_seq,
        finding_key: outcome.finding_key,
        kind: outcome.kind,
        detail: outcome.detail ?? null,
      })),
      /* The newest of those outcomes' own times, which the record has always held. */
      replied_at: stillWaiting(detail)
        .map(outcome => outcome.occurred_at)
        .sort()
        .at(-1) ?? null,
    }))
    .filter(item => item.events.length > 0)

  const proposed_rules = source.rules
    .filter(rule => rule.stage === 'proposed')
    .map(rule => ({
      rule_id: rule.id,
      rule_key: rule.key,
      statement: rule.statement,
      why_proposed: rule.why_proposed ?? null,
      scope: rule.scope,
    }))

  /*
   * **Any review with a running layer but the harvest, which is what the server asks.**
   * `Store::reviews_in_progress` has no draft-status condition — a layer `running` is the
   * whole of it — and this carried `draft_status === 'drafting'`, which hid the shape the
   * queue's cross-group deduplication exists for.
   *
   * **Step 7 is excluded, as the server excludes it** since DEV-933: a harvest sets that
   * step `running` for as long as the pull request stays open, which is a quarter-hourly
   * read of GitHub rather than a session at work, so every posted review would otherwise
   * sit under "with the agent" for weeks. The contract says the same — an
   * `InboxInProgressItem` may not carry layer 7 — so sample mode without this line serves
   * a shape the real server cannot and the contract refuses.
   *
   * Review 12 is still in both groups, and by the step that can put it there: its
   * harvest step no longer counts, and a session has gone back to its code review to work
   * the author's replies — which is the next thing that happens in this loop, and the
   * case the deduplication is for. Its step 7 carries what `record_harvest_step` would
   * write for its outcomes.
   *
   * **The highest-numbered of them, not the first.** `reviews_in_progress` reports
   * `MAX(number)` — a session that left an earlier step running is further on than that
   * step suggests — and this read the first match until the review of this change. No
   * fixture has two non-harvest steps running, so nothing here tells the two apart; the
   * server's rule is written out anyway rather than left to the order a list arrives in,
   * which nothing fixes.
   */
  const in_progress = inPlay()
    .map(detail => ({
      detail,
      running: detail.layers
        .filter(item => item.state === 'running' && item.name !== 'harvest')
        .reduce<typeof detail.layers[number] | undefined>(
          (furthest, item) => (furthest == null || item.number > furthest.number ? item : furthest),
          undefined,
        ),
    }))
    .filter(pair => pair.running != null)
    .map(({ detail, running }) => ({
      review_id: detail.review.id,
      pull_request: prOf(detail),
      ...ticketOf(detail),
      /* Which round the session is working on; the fourth and last array with one. */
      round: detail.review.round,
      /*
       * And the round the queue's row for this pull request is. "With the agent" draws its
       * rows from this array directly, so the newest-round rule has to reach it too.
       */
      newest_round: newestRoundOf(detail),
      layer_number: running!.number,
      layer_name: running!.name,
      layers_total: LAYERS_TOTAL,
      session_id: detail.review.session_id ?? null,
      /*
       * Allele owns session liveness, not Review Desk. A review nothing has reported on
       * is null, and the screen says so rather than assuming the session is alive.
       */
      session_alive: source.session_liveness[String(detail.review.id)] ?? null,
      /*
       * What the record can say where Allele's answer is missing: when this step's current
       * pass began, and when anything last wrote to the review. The queue shows the second
       * one where it showed "Session state unknown".
       */
      in_state_since: running!.runs?.find(run => run.finished_at == null)?.started_at ?? null,
      last_activity_at: detail.timings.last_activity_at,
    }))

  /*
   * **Posted, and with the author** — derived the way the server derives it, out of the
   * same fields, so the two cannot come to disagree. Posted is a posted draft *or* a
   * recorded GitHub review id, and only a pull request's newest round, because nothing
   * ever moves a superseded round's state again to retract it. The three counts are
   * nulled on their own source, which is the server's rule and is copied rather than
   * re-invented: null when a figure would be zero and nothing could have found one.
   */
  const posted_awaiting_author = inPlay()
    /*
     * **`inPlay` is now what says the pull request is not merged**, and this group used to
     * say it for itself by reading the round's own `pr_state` column. That read one round's
     * last harvest rather than the pull request, so a pull request merged a week ago whose
     * newest round nobody had harvested was still "waiting on the author" — with no author
     * left to wait for. DEV-957.
     */
    .filter(detail => isPostedReview(detail) && isNewestRound(detail))
    .map((detail) => {
      const draft = draftById(detail.review.id)
      const harvested = detail.review.harvested_at != null
      const linked = detail.findings.filter(one => one.github_comment_id != null).length
      /* A thread is reached through a finding's comment id; with none, none is read. */
      const readable = harvested && linked > 0
      const byAuthor = (kind: OutcomeKind) =>
        detail.outcomes.filter(one => one.kind === kind && one.actor === 'author').length
      const counted = (count: number, couldLook: boolean) =>
        (count > 0 || couldLook ? count : null)

      return {
        review_id: detail.review.id,
        pull_request: prOf(detail),
        ...ticketOf(detail),
        round: detail.review.round,
        /* The group holds only the newest round, so these are one number. */
        rounds_on_pr: detail.review.round,
        posted_at: draft?.draft.posted_at ?? null,
        posted_as: draft?.draft.event ?? null,
        pr_state: detail.review.pr_state ?? null,
        harvested_at: detail.review.harvested_at ?? null,
        findings: detail.findings.length,
        findings_linked: linked,
        replies: counted(byAuthor('replied'), readable),
        threads_resolved: counted(byAuthor('thread_resolved'), readable),
        /*
         * The harvester's own observation about the code, attributed to nobody — and
         * **distinct findings**, because it records one of these per commit it saw the
         * change in, so a finding touched by three pushes holds three.
         */
        code_changed_after: counted(
          new Set(
            detail.outcomes
              .filter(one => one.kind === 'code_changed_after')
              .map(one => one.finding_seq),
          ).size,
          harvested,
        ),
      }
    })
    .sort((a, b) => (b.posted_at ?? '').localeCompare(a.posted_at ?? ''))

  /*
   * **The group the queue was missing, and the one defined by subtraction.** DEV-994: a
   * pull request whose newest round has been opened and not written to answers none of the
   * five questions above — no brief to confirm, no draft at a status, nothing an author has
   * said, no layer running, nothing posted — so it was in no array, and the queue said
   * nothing about a review that had been requested.
   *
   * **Subtracted from the arrays just built, not from the fixtures again.** That is what
   * the server does and for its reason: `author_replies` drops an item whose every event
   * turned out to be answered, so a rule asking the fixtures a sixth time could subtract a
   * pull request this answer then draws nowhere. Reading what was served cannot disagree
   * with what was served — and here it is also simply shorter, because the arrays are to
   * hand.
   *
   * **The candidates are the newest round of everything still on the desk**, which is the
   * server's `newest_rounds_in_play`: `inPlay` for the three ways off the desk, and
   * `isNewestRound` because the row is one pull request. A dismissed newest round is
   * therefore drawn nowhere, which is the answer rather than a gap — the developer said
   * they would not act on that round.
   */
  const drawnAlready = new Set(
    [
      ...briefs_to_confirm,
      ...drafts_to_approve,
      ...author_replies,
      ...in_progress,
      ...posted_awaiting_author,
    ].map(item => `${item.pull_request.repo}#${item.pull_request.pr}`),
  )
  const awaiting_session: InboxAwaitingSessionItem[] = inPlay()
    .filter(isNewestRound)
    .filter(detail =>
      !drawnAlready.has(`${detail.review.repo}#${detail.review.pr}`))
    .map(detail => ({
      /*
       * **The newest round, so this item needs no `newest_round` of its own.** The group
       * holds only that round, and DEV-983's rule is that the queue's row for a pull
       * request is its newest; the two arrays that carry `newest_round` carry it because
       * they can be about an older one.
       */
      review_id: detail.review.id,
      pull_request: prOf(detail),
      ...ticketOf(detail),
      round: detail.review.round,
      /*
       * **When the round was opened, which is how long it has waited.** Never null. Not
       * when the waiting *began*: a draft the developer approved an hour ago sits on a
       * round that may have opened a week before, and nothing in this record holds when a
       * session stopped, because nothing observes one stopping.
       */
      requested_at: detail.review.created_at,
    }))

  /*
   * **The group's second kind of row: a review GitHub asked for that no round exists of.**
   * DEV-996. The rounds above are pull requests this record holds a review of; these are
   * pull requests it has only been *told* about, by the Locus dispatcher, which sees the
   * request first and queues it until a slot frees. For that whole time the pull request
   * was on GitHub, in the dispatcher, and in no group here.
   *
   * **Subtracted against the rounds as well as the five arrays, and after both**, which is
   * what the server does and for the same reason: the rule is "a pull request this answer
   * has drawn anywhere", and the rounds are part of what it has drawn. GitHub drops a
   * review request when a review is posted and adds it again when the author pushes, so a
   * request standing on a pull request another group holds is ordinary rather than
   * contrived.
   */
  for (const item of awaiting_session) {
    drawnAlready.add(`${item.pull_request.repo}#${item.pull_request.pr}`)
  }
  /*
   * **And the developer's own pull requests, which the five arrays above leave out.**
   * DEV-994's argument for leaving that array out of a subtraction was that every
   * candidate was a review and `own_prs_without_reviewer` holds pull requests nobody has
   * reviewed, so the two sets could not meet. A request is not a review, and nothing stops
   * one being recorded against a pull request this fixture already holds there — `#415`
   * and `#91` are both in it. Without this the page draws that pull request twice, once
   * under each heading, which is exactly the invariant the group was added to keep.
   *
   * **It is empty in the server's answer and populated here**, which is why the server's
   * own term for it subtracts nothing and this one does: the two backends implement the
   * same rule against different records, and the only one that can show the fault is this
   * one. Found by an independent review of this change.
   */
  for (const item of source.own_prs) {
    drawnAlready.add(`${item.pull_request.repo}#${item.pull_request.pr}`)
  }
  awaiting_session.push(
    ...outstandingRequests()
      .filter(request => !drawnAlready.has(`${request.repo}#${request.pr}`))
      .map(request => ({
        /*
         * **Null, and null together.** There is no round: nobody has opened one, which is
         * the whole of what this row reports — and the page branches on this field. No
         * title and no ticket for the same reason: both reach the record when a session
         * opens a round and says what it is reviewing.
         */
        review_id: null,
        pull_request: { repo: request.repo, pr: request.pr, title: null },
        ticket_id: null,
        ticket_url: null,
        round: null,
        /*
         * **When GitHub asked**, as the dispatcher reported it — not when Review Desk was
         * told. The two differ by however long the request sat in the backlog, which is
         * the delay this group exists to make visible.
         */
        requested_at: request.requested_at,
      })),
  )
  /*
   * **One order over both kinds, by the one field both carry**, newest ask first — the
   * server's rule, written out here because this is a second implementation of it rather
   * than a client of it. It sorted on `review_id` until DEV-996, which is the same order
   * wherever the ids ascend with the clock and is not an order a request can be put in at
   * all; the tie-break keeps a round ahead of a request recorded in the same second.
   */
  awaiting_session.sort((a, b) =>
    (b.requested_at ?? '').localeCompare(a.requested_at ?? '')
    || (b.review_id ?? 0) - (a.review_id ?? 0))

  /*
   * **The five waiting groups, and deliberately not the other three.** `in_progress` is
   * with the agent, `awaiting_session` is with nobody and `posted_awaiting_author` is with
   * the author; none of them asks the developer for anything, and `totals.items` is a count
   * of what does. `awaiting_session` is the clearest of the three: it reports that the work
   * has *not* been picked up, and the one thing the developer cannot do about that is pick
   * it up, because Review Desk does not dispatch.
   */
  const groups = [
    briefs_to_confirm,
    drafts_to_approve,
    author_replies,
    source.own_prs,
    proposed_rules,
  ]
  const repos = new Set<string>()
  for (const item of [
    ...briefs_to_confirm,
    ...drafts_to_approve,
    ...author_replies,
    ...source.own_prs,
  ]) {
    repos.add(item.pull_request.repo)
  }
  for (const rule of proposed_rules) {
    if (rule.scope.repo) repos.add(rule.scope.repo)
  }

  return {
    totals: {
      items: groups.reduce((total, group) => total + group.length, 0),
      repos: repos.size,
    },
    briefs_to_confirm,
    drafts_to_approve,
    author_replies,
    own_prs_without_reviewer: source.own_prs,
    proposed_rules,
    in_progress,
    awaiting_session,
    posted_awaiting_author,
    handled_without_you: source.handled_without_you,
  }
}

/**
 * `GET /reviews` — every review, newest first, or one repository's.
 *
 * The step is the furthest that is **not** `pending`, which is the server's rule: not the
 * last step written, because a posted review's step 7 is written as `pending` and that
 * rule would report a harvest that has not begun.
 */
function reviewList(repo: string | null, show: ReviewsShown): ReviewList {
  const rounds = newestRoundByPr()

  /*
   * **How a review left the desk, dismissed before finished.** A review the developer
   * dismissed and whose pull request later merged says dismissed: the dismissal is an act
   * somebody took and the merge is something that happened to it, and DEV-957 settles it
   * that way. The filter below reads this, so the view and the row's own words cannot
   * disagree about which it is.
   */
  const leftTheDesk = (detail: ReviewDetail): LeftTheDesk | null => {
    if (detail.review.dismissed_at != null) return 'dismissed'
    if (isFinished(detail)) return 'finished'
    /*
     * **And superseded last**, which is `NotForSigning`'s order: a round both on a merged
     * pull request and under a newer one says merged, because once the pull request is over
     * which round is newest no longer matters. A posted round is never superseded.
     */
    if (!isNewestRound(detail) && !isPostedReview(detail)) return 'superseded'
    return null
  }

  /*
   * **The filter asks the two ways off the desk, and `leftTheDesk` reports three.** They
   * are not the same question and reading the filter off the label was a defect: a
   * superseded round is *in play* — its pull request is in play and so is its own record —
   * and taking it out of the In play view would make it reachable from no position at all.
   * The server keeps them apart too: `reviews_at_step`'s filter is two bound comparisons
   * and `left_the_desk` is computed after them.
   */
  const offTheDesk = (detail: ReviewDetail): 'dismissed' | 'finished' | null => {
    if (detail.review.dismissed_at != null) return 'dismissed'
    return isFinished(detail) ? 'finished' : null
  }

  const wanted = (detail: ReviewDetail): boolean => {
    switch (show) {
      case 'dismissed': return offTheDesk(detail) === 'dismissed'
      case 'finished': return offTheDesk(detail) === 'finished'
      case 'everything': return true
      /* The default, and the only safe one: a review off the desk is off it. */
      case 'in_play': return offTheDesk(detail) == null
    }
  }

  const reviews = source.reviews
    .filter(detail => (repo == null || detail.review.repo === repo) && wanted(detail))
    .slice()
    .sort((a, b) => b.review.id - a.review.id)
    .map((detail) => {
      const reached = detail.layers.filter(layer => layer.state !== 'pending').at(-1)
      return {
        review: detail.review,
        rounds_on_pr: rounds.get(`${detail.review.repo}#${detail.review.pr}`) ?? detail.review.round,
        /* Absent together: "nothing has started" is not "the lint is pending". */
        ...(reached
          ? {
              step_number: reached.number,
              step_name: reached.name,
              step_state: reached.state,
              step_detail: reached.detail ?? null,
            }
          : {}),
        steps_total: LAYERS_TOTAL,
        last_activity_at: detail.timings.last_activity_at,
        left_the_desk: leftTheDesk(detail),
        /*
         * Which way its pull request ended and when, on a finished row only. A dismissed
         * row whose pull request also merged does not say it merged, so a word or a date
         * for it would be a fact with nothing to attach to.
         *
         * **From `prStateOf`, not from `detail.review.pr_state`.** That column is this
         * round's last harvest and holds nothing for three of the four rounds of a merged
         * pull request, which is the fixture this change is built from.
         */
        finished_how: leftTheDesk(detail) === 'finished'
          ? prStateOf(detail.review.repo, detail.review.pr)
          : null,
        finished_at: leftTheDesk(detail) === 'finished'
          ? prStateAtOf(detail.review.repo, detail.review.pr)
          : null,
      }
    })

  return { repo: (repo as RepoName | null) ?? null, show, reviews }
}

/** The Rules screen for one repository, or for all of them. */
function rulesPage(repo: string | null): RulesPage {
  const scoped = source.rules.filter(rule => inScope(rule, repo))
  const active = scoped.filter(rule => isActive(rule) && !rule.stale)
  return {
    repo: (repo as RepoName | null) ?? null,
    summary: { ...source.summary, active_rules: active.length },
    proposed: scoped.filter(rule => rule.stage === 'proposed'),
    active,
    stale: scoped.filter(rule => rule.stale && rule.stage !== 'retired'),
    rulebook: source.rulebook,
  }
}

/* ------------------------------- The writes ---------------------------------- */

/**
 * `POST /reviews` — the developer pastes a link and nothing else.
 *
 * The link is checked the way `crates/server/src/wire.rs` checks it, and in the same order:
 * a malformed link is refused before anything reaches for GitHub, so a machine with no
 * `gh` is told its link is wrong rather than told `gh` is missing.
 */
function startReview(prUrl: string): Review {
  const match = prUrl
    .trim()
    .match(/^(?:https?:\/\/github\.com\/)?([\w.-]+\/[\w.-]+)(?:\/pull\/|#)(\d+)\/?$/)
  if (!match) {
    throw invalidValue(
      'pr_url',
      'Paste a link like github.com/acme/portal/pull/412.',
      'a pull request link such as https://github.com/acme/portal/pull/412',
    )
  }

  const repo = match[1]!
  const pr = Number(match[2])

  if (source.reviews.some(item => item.review.repo === repo && item.review.pr === pr)) {
    throw conflict(`${repo}#${pr} is already on the desk.`)
  }

  /* No head commit was sent, so the server reads the pull request to resolve one. */
  if (!source.github_available) {
    throw new DeskRequestError({
      code: 'github_unavailable',
      message:
        `Could not read ${repo}#${pr}: gh is not logged in. Run \`gh auth login\`, then `
        + 'try again.',
      field: null,
      expected: null,
      status: 502,
    })
  }

  /*
   * Sample mode records nothing: there is no store behind it and a review invented here
   * would have no brief, no findings and no draft, which would put a row on the Inbox that
   * every screen then showed as empty. The refusal says so, in the one place the real API
   * would have succeeded.
   */
  throw conflict(
    `${repo}#${pr} is a real pull request and these records are invented. Start `
    + 'Review Desk with `review-desk serve` to open a review on it.',
  )
}

/**
 * `POST /reviews/{id}/brief/confirm` — layer 2, and the gate on everything after it.
 *
 * **It sets the confirmation and touches nothing else**, which is what the server does.
 * This used to move layer 2 to `done` and layer 6 to `waiting_on_you` as well, and the
 * server never has: a review's layer rows are written by the layer that ran, through
 * `review-desk layer set`, and the contract says they are stored rather than derived
 * precisely so that a skipped layer can be told from one that has not run.
 *
 * The visible consequence is that the layer trail still reads "2 Understand · waiting on
 * you" after the developer has confirmed. That is what the record says, and the screen is
 * right to show it — the record is what is wrong. Left as it is and reported rather than
 * fixed here, because fixing it is a change to what `confirmBrief` writes, which is beyond
 * DEV-862.
 */
/**
 * Refuse an act that needs an agent afterwards, on a review the developer dismissed.
 *
 * **The binary's own rule, in the binary's own words**, which is what makes a refusal
 * state tested on fixtures one that works against the record: a dismissed review is in no
 * `work list`, so confirming its brief, approving or sending back its draft, or asking for
 * its held-back findings to be ticketed would be the developer signing off something
 * nothing will ever act on.
 */
function refuseIfDismissed(id: number, act: string): void {
  const detail = reviewById(id)
  /*
   * **A review that is not there is not found, not "not dismissed".** Read with `?.` this
   * passed silently for an unknown id and turned the binary's "no review with id N" into
   * "no draft on review N" — a different refusal about a different thing. No caller can
   * reach it that way now, since every one of the five looks the thing up before asking
   * this, but a guard that is right costs nothing and the ordering is the kind of thing
   * this file has had wrong twice.
   */
  if (!detail) throw notFound(`review ${id}`)

  /*
   * **The reasons, from the one value the draft page also draws.** DEV-957 adds the
   * second and third, and the reason generalises exactly: each of these four acts is an
   * item in `work list`, and a finished or superseded review is in no work list — so
   * performing one would be the developer signing something off that nothing will ever act
   * on, with the dashboard telling them "the review session posts it".
   *
   * The name is now narrower than what it does, as it is in the store, and is left alone
   * for the same reason: one guard rather than three.
   */
  const why = notForSigning(detail)
  if (why?.reason === 'dismissed') {
    throw conflict(
      `Review ${id} is dismissed, so no session will be started for it and nothing would `
      + `come of ${act}; bring it back first.`,
    )
  }
  if (why?.reason === 'finished') {
    throw conflict(
      `The pull request of review ${id} ${why.how}, so nothing would come of ${act}: no `
      + `round of a ${why.how} pull request can be posted.`,
    )
  }
  if (why?.reason === 'superseded') {
    throw conflict(
      `Review ${id} is round ${detail.review.round}, and round ${why.by_round} of the same `
      + `pull request is newer, so nothing would come of ${act}: this round was never `
      + `posted and the newest round is the one that can be.`,
    )
  }
  if (why?.reason === 'older_on_github') {
    throw conflict(
      `Review ${id} is on GitHub, sent before its approval ended, or its draft or commit changed, so nothing would come of `
      + `${act}. Edit the review on GitHub, or wait for another commit, which starts a new round.`,
    )
  }
}

function confirmBrief(id: number): Brief {
  const detail = reviewById(id)
  if (!detail) throw notFound(`review ${id}`)
  /* After the brief is looked for, which is the order the handler asks in. See below. */
  if (!detail.brief) throw conflict(`Review ${id} has no brief to confirm.`)
  refuseIfDismissed(id, 'confirming its brief')
  if (detail.brief.confirmed) return detail.brief

  detail.brief.confirmed = true
  detail.brief.confirmed_at = nowIso()
  return detail.brief
}

/**
 * `PATCH /reviews/{id}/findings/{seq}` — move a finding between the draft, held back and
 * suppressed. A finding is never deleted; the reason is what a later rule cites.
 */
function setFindingDisposition(
  reviewId: number,
  seq: number,
  disposition: Disposition,
  reason: string | null,
): Finding {
  const detail = reviewById(reviewId)
  const finding = detail?.findings.find(item => item.seq === seq)
  if (!detail || !finding) throw notFound(`finding ${seq} on review ${reviewId}`)

  const trimmed = (reason ?? '').trim()
  if (disposition !== 'in_draft' && trimmed.length === 0) {
    throw invalidValue(
      'reason',
      'Say why it is not going in the draft. A finding removed without a reason teaches '
      + 'the harvester nothing.',
      'a sentence saying why',
    )
  }

  finding.disposition = disposition
  finding.disposition_reason = disposition === 'in_draft' ? null : trimmed
  retally(detail)

  /* The ticket covers whatever is held back now, not whatever was held back before. */
  if (detail.nit_ticket.status === 'none') {
    detail.nit_ticket.finding_seqs = detail.findings
      .filter(item => item.disposition === 'held_back')
      .map(item => item.seq)
  }

  const drafted = draftById(reviewId)
  if (drafted) {
    syncHeldBack(detail, drafted)
    relint(drafted)
  }

  return finding
}

/** `PUT /reviews/{id}/draft` — the body, plus the edits this save represents. */
function saveDraft(id: number, body: string, edits: DraftEditToRecord[]): DraftDetail {
  const detail = draftById(id)
  if (!detail) throw notFound(`draft on review ${id}`)

  if (detail.draft.status === 'approved' || detail.draft.status === 'posted') {
    throw conflict(
      `This draft is ${detail.draft.status} and cannot be edited: an approved draft is `
      + 'what the review session reads and posts.',
    )
  }

  const owner = reviewById(id)
  const at = nowIso()

  asEdited(detail, body, at)

  for (const edit of edits) {
    const finding = owner?.findings.find(item => item.seq === edit.finding_seq)
    if (!finding) throw notFound(`finding ${edit.finding_seq} on review ${id}`)
    if (edit.summary.trim().length === 0) {
      throw invalidValue(
        'edits[].summary',
        `The edit to ${finding.key} has an empty summary.`,
        'what changed, in a few words',
      )
    }

    const existing = detail.edits.find(
      item => item.finding_seq === edit.finding_seq && item.kind === edit.kind,
    )
    if (existing) {
      existing.summary = edit.summary
      existing.occurred_at = at
    }
    else {
      detail.edits.push({ ...edit, finding_key: finding.key, occurred_at: at })
    }

    if (edit.kind === 'cut' && finding.disposition === 'in_draft' && owner) {
      finding.disposition = 'suppressed'
      finding.disposition_reason = 'Cut from the draft before posting'
      retally(owner)
    }
  }

  relint(detail)
  return detail
}

/** `POST /reviews/{id}/draft/approve` — approved here, posted by the review session. */
function approveDraft(id: number, event: ReviewEvent): DraftDetail {
  /*
   * **The review, then the draft** — the two 404s the handler draws, in its order:
   * `records.review` answers "no review with id N" and only then does `draft_must_be`
   * answer "review N has no draft". Reaching for the draft first said the second about
   * an id that is no review at all, which is the same wrong-subject fault as the guard
   * below, one entity up. It was covered until this file stopped asking about the
   * dismissal first, and that is how it was found: by a review of the commit that moved
   * the guard.
   */
  if (!reviewById(id)) throw notFound(`review ${id}`)
  const detail = draftById(id)
  if (!detail) throw notFound(`draft on review ${id}`)
  if (detail.draft.status !== 'ready') {
    throw conflict(
      `This draft is ${detail.draft.status} and only a draft that is ready can be `
      + 'approved.',
    )
  }
  /*
   * **Last, which is where the binary refuses it**, and the order is the whole of what
   * this file is for. The guard is in the *store*'s `approve_draft`, and the handler
   * reaches it only after `records.review` and `draft_must_be` — so a dismissed review
   * with no draft row answers `404 review N has no draft`, and one whose draft is
   * already posted answers `409 this draft is posted …`. Asked first, as this was, both
   * answered "Review N is dismissed": the same code about a different thing, which is
   * the one fault a fixture backend can have that costs more than having none. Found by
   * a review of this branch, in four calls; the fifth, `requestNitTicket`, carries the
   * same note.
   */
  refuseIfDismissed(id, 'approving its draft')

  detail.draft.status = 'approved'
  detail.draft.event = event
  detail.draft.approved_at = nowIso()
  detail.draft.sent_back_note = null
  detail.draft.sent_back_at = null

  /* `draft_status` is derived from the draft, so it follows; the layer rows do not. */
  const owner = reviewById(id)
  if (owner) owner.draft_status = 'approved'

  return detail
}

/** `POST /reviews/{id}/draft/send-back` — refused without a note, as the API refuses it. */
function sendBackDraft(id: number, note: string): DraftDetail {
  const trimmed = note.trim()
  if (trimmed.length === 0) {
    throw invalidValue(
      'note',
      'Say what the session is to change. A draft sent back with no note teaches it '
      + 'nothing.',
      'what the session is to change',
    )
  }

  /* The review, then the draft, as `approveDraft` above and for its reason. */
  if (!reviewById(id)) throw notFound(`review ${id}`)
  const detail = draftById(id)
  if (!detail) throw notFound(`draft on review ${id}`)
  /*
   * **Ready, or approved and not yet posted.** Taking a sign-off back is the one transition
   * out of `approved`, and it is the developer's: without it a draft the hand-over refuses
   * cannot be posted, rewritten or sent back at all.
   */
  if (detail.draft.status !== 'ready' && detail.draft.status !== 'approved') {
    throw conflict(
      `This draft is ${detail.draft.status} and only a draft that is ready, or one approved `
      + 'and not yet posted, can be sent back.',
    )
  }
  /* Last, where the binary refuses it: see `approveDraft`. The note comes first in both. */
  refuseIfDismissed(id, 'sending its draft back')

  detail.draft.status = 'sent_back'
  detail.draft.sent_back_note = trimmed
  detail.draft.sent_back_at = nowIso()
  /* The sign-off goes with it: the record should not hold one that was withdrawn. */
  detail.draft.event = null
  detail.draft.approved_at = null

  const owner = reviewById(id)
  if (owner) owner.draft_status = 'sent_back'

  /* The note is kept in the conversation too, as the server keeps it. DEV-1141. */
  addMessage(id, 'draft', trimmed, 'send_back')

  return detail
}

/**
 * The tab each step now lives on, as the store's `ReviewTab::for_step` says. Sample mode
 * stands in for the server, so it keeps the server's default; the page itself never works
 * this out — it reads `about` off the message.
 */
const TAB_OF_STEP: Record<ReviewLayerName, ReviewTab> = {
  lint: 'understanding',
  understand: 'understanding',
  alternatives: 'understanding',
  solution_map: 'understanding',
  code_review: 'findings',
  draft: 'draft',
  harvest: 'replies',
}

/** The review's conversation, oldest first. */
function messagesOf(id: number): ReviewMessage[] {
  return source.messages.filter(message => message.review_id === id)
}

/**
 * One of the developer's messages, written as the store writes it: numbered from 1 on its
 * review, and waiting for something to deliver it. **Sample data has no Locus**, so nothing
 * ever does, and every message in sample mode stays unread — which is what a machine whose
 * Locus does not know about messages looks like too.
 */
function addMessage(
  id: number,
  step: ReviewLayerName,
  body: string,
  kind: 'ask' | 'send_back' = 'ask',
  about?: MessageAbout,
): ReviewMessage {
  const words = body.trim()
  if (words.length === 0) throw invalidValue('body', 'An empty message asks nothing.', 'what to ask')
  if (!reviewById(id)) throw notFound(`review ${id}`)
  const message: ReviewMessage = {
    review_id: id,
    seq: messagesOf(id).length + 1,
    step,
    author: 'developer',
    kind,
    body: words,
    in_reply_to: null,
    created_at: nowIso(),
    read_at: null,
    read_by_session: null,
    // DEV-1383: the sample has no Allele, so nothing is ever handed over.
    handed_over_at: null,
    handed_over_count: 0,
    // What the page sent, else the server's default: the tab the step now lives on.
    about: about ? { tab: about.tab, finding: about.finding ?? null } : { tab: TAB_OF_STEP[step], finding: null },
    parsed: false,
    answer: null,
    superseded_by: null,
    suggestion_answers: [],
  }
  source.messages.push(message)
  return message
}

/** `POST /reviews/{id}/held-back/ticket` — Review Desk records it; an agent files it. */
function requestNitTicket(id: number, ticketId: string | null = null): NitTicket {
  const detail = reviewById(id)
  if (!detail) throw notFound(`review ${id}`)

  const seqs = detail.findings
    .filter(finding => finding.disposition === 'held_back')
    .map(finding => finding.seq)
  /*
   * **"No nits" before the dismissal, which is the order the server asks in**: its
   * handler counts the held-back findings itself and only then reaches the store's
   * guard. Asking the other way round answered "this review is dismissed" where the
   * binary answers "it holds back no nits" — the same refusal code about a different
   * thing, which is what this file must never do.
   */
  if (seqs.length === 0) {
    throw conflict(`Review ${id} holds back no nits, so there is nothing to file.`)
  }
  /*
   * **The ask, not the report** — the split the store makes, for its reason: with no
   * ticket id this is the developer asking for one, which needs an agent a dismissed
   * review will never be given; with one it is a session saying which ticket it already
   * filed, and refusing that would lose an id that exists in the tracker.
   */
  if (ticketId == null) {
    refuseIfDismissed(id, 'asking for its held-back findings to be ticketed')
  }

  detail.nit_ticket = {
    ...detail.nit_ticket,
    status: ticketId == null ? 'requested' : 'filed',
    ticket_id: ticketId ?? detail.nit_ticket.ticket_id ?? null,
    finding_seqs: seqs,
    requested_at: detail.nit_ticket.requested_at ?? nowIso(),
    filed_at: ticketId == null ? detail.nit_ticket.filed_at ?? null : nowIso(),
  }

  const drafted = draftById(id)
  if (drafted) drafted.nit_ticket = detail.nit_ticket
  return detail.nit_ticket
}

/* ------------------------- The developer's decisions -------------------------- */

/*
 * **`crates/store/src/entities/decision.rs`'s own three tables, restated once here and
 * nowhere else.**
 *
 * This is the one place in `web/` where sample mode has to reproduce a *rule* rather than
 * patch a record. The eight decisions are not eight branches: each settles a disposition, a
 * round status and exactly one outcome, and separately each either needs a block of the
 * draft that is already there, writes one that is not, or neither. Written as branches in a
 * handler, "every decision leaves exactly one outcome" would be a sentence nobody could
 * check; written as tables, a decision added to the contract is a type error here.
 *
 * The reason it matters that these agree with the store and not merely look like it: a
 * decision that works on fixtures and is refused by the binary is the worst possible shape
 * of this file. `test/desk.spec.ts` asserts the three tables against the contract's own
 * `FindingDecision` description, which carries the same table in prose.
 */

/** What one decision settles, with no reference to the record. */
interface Settled {
  /** Where the finding stands in this round's draft afterwards, or null to leave it. */
  disposition: Disposition | null
  /** What became of the finding this round, or null to leave it. */
  round_status: RoundStatus | null
  /** The outcome kind it is recorded as. Exactly one, always. */
  outcome: OutcomeKind
}

const SETTLES: Record<FindingDecision, Settled> = {
  keep: { disposition: 'in_draft', round_status: null, outcome: 'kept' },
  cut: { disposition: 'suppressed', round_status: null, outcome: 'cut' },
  regrade: { disposition: null, round_status: null, outcome: 'regraded' },
  rewrite: { disposition: null, round_status: null, outcome: 'rewritten' },
  to_ticket: { disposition: 'held_back', round_status: 'ticketed', outcome: 'ticketed' },
  raise_again: { disposition: 'in_draft', round_status: 'still_open', outcome: 'raised_again' },
  /*
   * `rejected`, and the reason is the detail. That is exactly what
   * `RuleCounts.rejected_with_reason` counts — "author disagreed once, with a reason you
   * accepted" — so it has to be that kind rather than one of its own nothing would read.
   */
  accept_reason: { disposition: 'suppressed', round_status: 'accepted', outcome: 'rejected' },
  withdraw: { disposition: 'suppressed', round_status: 'withdrawn', outcome: 'withdrawn' },
}

/** The decisions that write a block for a finding the draft has none for. */
const WRITES_A_BLOCK: FindingDecision[] = ['keep', 'raise_again']

/** The decisions that need a block that is already there — they change words. */
const NEEDS_A_BLOCK: FindingDecision[] = ['cut', 'regrade', 'rewrite']

/** The round statuses that mean the finding is still open. */
const STILL_OPEN: RoundStatus[] = ['new', 'still_open']

/**
 * Recompose the body from the blocks, and clear the lint.
 *
 * **The lint is cleared on every change to the body, and that is the rule rather than a
 * convenience.** The review lint was run by the agent over the body it wrote; the moment a
 * decision changes that body the result is about a different document, and a lint still
 * saying "passes" would be the record vouching for words nobody checked.
 *
 * Blocks are joined by a blank line and the body ends in one newline. A composition with
 * nothing to post is the empty string rather than a lone newline.
 */
function recompose(drafted: DraftDetail, owner: ReviewDetail): void {
  for (const section of drafted.sections) {
    if (section.kind === 'prose') {
      section.posted = true
      continue
    }
    const finding = owner.findings.find(item => item.seq === section.finding_seq)
    /* Derived, never stored: regrading the finding changes the heading it composes. */
    section.severity = finding?.severity ?? section.severity
    section.posted = finding != null && isPosted(finding)
    section.rewritten = section.text !== section.agent_text
      || (section.title ?? null) !== (section.agent_title ?? null)
    section.heading = section.title == null || section.severity == null
      ? null
      : findingHeading(section.severity, section.finding_seq!, section.title)
  }

  /*
   * **The body and the threads together, because a decision changes both.** An anchored
   * finding is a row in the body's index and a comment on the code, so cutting one has to
   * take its row and its thread in the same step — `houseStyle.ts` is the shape, and the
   * binary's `house_style.rs` is what it mirrors.
   */
  drafted.draft.body = composeBody(owner.review, drafted.sections, owner.findings)
  drafted.threads = composeThreads(drafted.sections, owner.findings)
  drafted.draft.updated_at = nowIso()
  /* Not relint(): a decision leaves the lint **not checked**, never passing. */
  drafted.lint = null
}

/**
 * The refusals a decision can earn from the request alone, before the record is touched.
 *
 * Every one of them is `decision.rs`'s `check`, in the same order, so that a request the
 * binary refuses is refused here too — and with the same `field`, because the page reads
 * `field` to decide which control to put the message beside.
 */
function checkDecision(request: DecideFindingRequest): void {
  const blank = (text: string | null | undefined) => (text ?? '').trim().length === 0

  if (request.decision === 'regrade' && request.severity == null) {
    throw invalidValue(
      'severity',
      'Choose the severity to post it at. Regrading is the decision that changes one.',
      'blocker, should, nit or question',
    )
  }

  if (request.decision === 'rewrite' && request.title == null && request.text == null) {
    throw invalidValue(
      'text',
      'A rewrite needs words: the heading, the paragraph, or both.',
      'the heading\'s title, the paragraph, or both — in your own words, which is what '
      + 'gets posted',
    )
  }

  if (request.decision === 'rewrite') {
    if (request.title != null && blank(request.title)) {
      throw invalidValue(
        'title',
        'The heading cannot be blank.',
        'the title the heading posts',
      )
    }
    if (
      request.text != null
      && (request.text.startsWith('\n') || request.text.endsWith('\n'))
    ) {
      throw invalidValue(
        'text',
        'The paragraph begins or ends with a newline.',
        'the paragraph itself; blocks are joined by one blank line, and a block that '
        + 'brought its own would compose a body nobody wrote',
      )
    }
  }

  if (request.decision === 'accept_reason' && blank(request.note)) {
    throw invalidValue(
      'note',
      'Say what the author’s reason was.',
      'the author’s reason, in their words. A rejection with no reason is the one '
      + 'outcome the feedback loop cannot learn from',
    )
  }

  /*
   * Words belong to a rewrite, and to the two decisions that may have to write a block the
   * draft has none of. **Refused rather than ignored** on the other five: an API that
   * accepts a field and does nothing with it is one a caller cannot tell they misused.
   */
  if (
    (request.title != null || request.text != null)
    && !['rewrite', 'keep', 'raise_again'].includes(request.decision)
  ) {
    throw invalidValue(
      'text',
      `Words on a ${request.decision} decision.`,
      'no title and no text on this decision; rewriting what gets posted is its own '
      + 'decision, and this one takes the finding out of the post',
    )
  }

  if (request.severity != null && request.decision !== 'regrade') {
    throw invalidValue(
      'severity',
      `A severity on a ${request.decision} decision.`,
      'no severity on this decision; changing one is a regrade, so that the record says '
      + 'the developer regraded it',
    )
  }
}

/** What the outcome says beyond its kind: `decision.rs`'s `detail_for`. */
function decisionDetail(
  request: DecideFindingRequest,
  finding: Finding,
): string | null {
  const note = (request.note ?? '').trim()
  const withNote = (change: string) => (note.length > 0 ? `${change}: ${note}` : change)

  if (request.decision === 'regrade' && request.severity != null) {
    return withNote(
      `${SEVERITY_LABELS[finding.severity]} to ${SEVERITY_LABELS[request.severity]}`,
    )
  }
  if (request.decision === 'rewrite') {
    const parts: string[] = []
    if (request.title != null) parts.push('the heading')
    if (request.text != null) parts.push('the paragraph')
    return withNote(`rewrote ${parts.join(' and ')}`)
  }
  if (request.title != null || request.text != null) {
    return withNote('posted in the developer\'s own words')
  }
  return note.length > 0 ? note : null
}

/**
 * `POST /reviews/{id}/findings/{seq}/decide` — the developer's decision, and the draft
 * recomposed.
 *
 * One step, like the store's one transaction: the severity, the disposition, the round
 * status, the block and the body are all written before anything is read back, and the
 * three things handed over are one instant of the record.
 */
function decideFinding(
  reviewId: number,
  seq: number,
  request: DecideFindingRequest,
): FindingDecisionMade {
  const owner = reviewById(reviewId)
  const finding = owner?.findings.find(item => item.seq === seq)
  if (!owner || !finding) throw notFound(`finding ${seq} on review ${reviewId}`)

  /* Computed from the request alone, before anything is written. */
  checkDecision(request)
  if (request.prompted_by) prompting(reviewId, request.prompted_by)

  const drafted = draftById(reviewId)
  if (!drafted) throw notFound(`draft on review ${reviewId}`)

  if (drafted.draft.status === 'approved' || drafted.draft.status === 'posted') {
    throw conflict(
      `This draft is ${drafted.draft.status} and cannot be decided about: an approved `
      + 'draft is what the review session posts under your name.',
    )
  }

  const held = drafted.sections.find(
    section => section.kind === 'finding' && section.finding_seq === seq,
  )

  if (NEEDS_A_BLOCK.includes(request.decision) && !held) {
    throw conflict(
      `the draft of review ${reviewId} has no block for ${finding.key}, so there is `
      + 'nothing to decide about: it was written as one block of markdown rather than '
      + 'in parts',
    )
  }

  /*
   * **Keeping a finding this round has already settled is refused rather than quietly
   * reopened.** "Keep" means *post this as it stands*, and a finding carried as fixed,
   * accepted, withdrawn or ticketed is not posted as an open finding. Raising it again is
   * the decision that says it is still open, and it is one button away.
   */
  if (request.decision === 'keep' && !STILL_OPEN.includes(
    (finding.round_status ?? 'new') as RoundStatus,
  )) {
    throw invalidValue(
      'decision',
      `${finding.key} is ${finding.round_status} this round.`,
      'a finding whose round status is new or still open. Raise it again if this round '
      + 'is to say it is still there',
    )
  }

  /* The developer's own words belong to a rewrite once the block exists. */
  if (held && request.decision !== 'rewrite' && (request.title != null || request.text != null)) {
    throw invalidValue(
      'text',
      `${finding.key} already has a block in this draft.`,
      'no words on this decision; rewriting what gets posted is its own decision, so '
      + 'that the record says the developer rewrote it',
    )
  }

  const settled = SETTLES[request.decision]
  const detail = decisionDetail(request, finding)

  /* The severity first, because the heading is composed from it. */
  if (request.severity != null) finding.severity = request.severity

  if (settled.disposition != null) {
    finding.disposition = settled.disposition
    finding.disposition_reason = (request.note ?? '').trim() || null
  }

  if (settled.round_status != null) {
    finding.round_status = settled.round_status
    finding.round_status_by = 'developer'
    finding.round_status_checked = (request.note ?? '').trim() || null
    finding.round_status_at = nowIso()
  }

  if (request.decision === 'rewrite' && held) {
    if (request.title != null) held.title = request.title.trim()
    if (request.text != null) held.text = request.text
  }
  else if (WRITES_A_BLOCK.includes(request.decision) && !held) {
    /*
     * The words a new block is written with. The agent's own title and paragraph are kept
     * beside the developer's, so the record can say whose words were posted — and a finding
     * with neither a consequence nor a comment is refused rather than given an invented
     * paragraph.
     */
    /*
     * **The finding's own title, and its claim only when it has none** — which is
     * `decision.rs`'s `words_for`, and was the claim here while the store used the title.
     * The two composed different headings for the same press, which is this file's whole
     * failure mode: `### Nit · F2 · <56 words>` on fixtures and `### Nit · F2 · <title>`
     * against the binary.
     */
    const agentTitle = finding.title ?? finding.claim
    const agentText = [finding.why_it_matters, finding.inline_comment]
      .find(text => (text ?? '').trim().length > 0)
    if (agentText == null) {
      throw invalidValue(
        'text',
        `${finding.key} has no paragraph to post.`,
        'what the review is to say about it; the finding records no consequence and no '
        + 'comment for the author, and nothing may invent one',
      )
    }
    const title = (request.title ?? '').trim() || agentTitle
    const text = (request.text ?? '').trim().length > 0 ? request.text! : agentText
    drafted.sections.push({
      position: drafted.sections.length + 1,
      kind: 'finding',
      finding_seq: seq,
      finding_key: finding.key,
      severity: finding.severity,
      heading: findingHeading(finding.severity, seq, title),
      title,
      text,
      agent_title: agentTitle,
      agent_text: agentText,
      rewritten: title !== agentTitle || text !== agentText,
      posted: true,
    })
  }

  /* The body last, so it is composed from everything the decision changed. */
  retally(owner)
  syncHeldBack(owner, drafted)
  recompose(drafted, owner)

  const outcome = {
    id: nextOutcomeId(),
    review_id: reviewId,
    finding_seq: seq,
    finding_key: finding.key,
    kind: settled.outcome,
    actor: 'developer' as const,
    occurred_at: nowIso(),
    detail,
  }
  owner.outcomes.push(outcome)
  if (request.prompted_by) answer(reviewId, request.prompted_by, 'accepted', { outcome_id: outcome.id })

  return { finding, outcome, draft: standing(drafted) }
}

/* ------------------------- What the developer made of a suggestion ------------------------- */

/**
 * The suggestion a prompt names, read as the store reads it — DEV-1334. Refused when the
 * reply did not parse, has no suggestion at that place, or has been answered already. The
 * store's own check (`suggestion.rs`) also holds the suggestion's type to the act; sample data
 * holds no session's replies, so the sample is only as strict as it can be shown to be.
 */
function prompting(reviewId: number, prompted: PromptedBy): ReviewMessage {
  const message = messagesOf(reviewId).find(one => one.seq === prompted.message)
  if (!message) throw notFound(`message ${prompted.message} on review ${reviewId}`)
  if (!message.answer) {
    throw invalidValue('seq', `message ${prompted.message} has no answer to act on.`, 'a session reply that parsed')
  }
  const place = prompted.suggestion ?? null
  if (place != null && !(message.answer.suggests ?? [])[place - 1]) {
    throw invalidValue('suggestion', String(place), 'the place of one of the reply\'s suggestions, from 1')
  }
  if (message.suggestion_answers.some(held => (held.suggestion ?? null) === place)) {
    throw conflict(`That suggestion of message ${prompted.message} is already answered.`)
  }
  return message
}

/** Record the developer's answer on the reply it is about. */
function answer(
  reviewId: number,
  prompted: PromptedBy,
  verdict: SuggestionAnswer['verdict'],
  wrote: { finding_seq?: number, outcome_id?: number, reason?: string | null } = {},
): SuggestionAnswer {
  const message = messagesOf(reviewId).find(one => one.seq === prompted.message)!
  const made: SuggestionAnswer = {
    message: prompted.message,
    suggestion: prompted.suggestion ?? null,
    verdict,
    reason: wrote.reason ?? null,
    finding_seq: wrote.finding_seq ?? null,
    finding_key: wrote.finding_seq != null ? `F${wrote.finding_seq}` : null,
    outcome_id: wrote.outcome_id ?? null,
    answered_at: nowIso(),
  }
  message.suggestion_answers.push(made)
  return made
}

/** `POST /reviews/{id}/findings` — the developer adds a finding from the conversation. */
function addFinding(reviewId: number, request: AddFindingRequest): Finding {
  const owner = reviewById(reviewId)
  if (!owner) throw notFound(`review ${reviewId}`)
  const message = prompting(reviewId, request.prompted_by)
  /* One answer adds one finding, whichever door came first — as `suggestion.rs` refuses. */
  if (message.suggestion_answers.some(one => one.finding_seq != null)) {
    throw conflict(`Message ${request.prompted_by.message} already added a finding.`)
  }
  const drafted = draftById(reviewId)
  if (drafted && (drafted.draft.status === 'approved' || drafted.draft.status === 'posted')) {
    throw conflict(`This draft is ${drafted.draft.status}, so no finding can be added to it.`)
  }
  const title = request.title.trim()
  const where = request.where.trim()
  const at = /^(\S+):(\d+)$/.exec(where)
  const seq = Math.max(0, ...owner.findings.map(one => one.seq)) + 1
  const finding: Finding = {
    review_id: reviewId,
    seq,
    key: `F${seq}`,
    lens: 'conversation',
    severity: request.severity,
    file: at ? at[1]! : where,
    line: at ? Number(at[2]) : null,
    line_sha: null,
    claim: title,
    title,
    evidence: null,
    disposition: 'in_draft',
    disposition_reason: null,
    github_comment_id: null,
    rule_id: null,
    rule_key: null,
    hunk: null,
    flagged_line: null,
    inline_comment: null,
    why_it_matters: title,
    proof: null,
    proof_note: null,
    verification: request.basis === 'ran' ? 'reproduced' : request.basis === 'read' ? 'read_not_run' : 'unknown',
    suggested_fix: null,
    fix_references: [],
    created_at: nowIso(),
    round_status: 'new',
    round_status_by: null,
    round_status_checked: null,
    round_status_at: null,
    round_status_commit: null,
    continues_review_id: null,
    introduced_by_commit: null,
    introduced_by_seq: null,
    introduced_by_key: null,
    prompted_by: request.prompted_by.message,
  }
  owner.findings.push(finding)
  retally(owner)
  answer(reviewId, request.prompted_by, 'accepted', { finding_seq: seq })
  return finding
}

/** `POST …/messages/{seq}/suggestions/{n}/dismiss` — kept, and the reason said again. */
function dismissSuggestion(
  reviewId: number,
  seq: number,
  suggestion: number,
  reason: string | null,
): SuggestionAnswer {
  const message = messagesOf(reviewId).find(one => one.seq === seq)
  if (!message?.answer?.suggests?.[suggestion - 1]) throw notFound(`suggestion ${suggestion} of message ${seq}`)
  const said = (reason ?? '').trim() || null
  const held = message.suggestion_answers.find(one => one.suggestion === suggestion)
  if (held?.verdict === 'accepted') throw conflict('That suggestion was accepted.')
  if (held) {
    held.reason = said
    return held
  }
  return answer(reviewId, { message: seq, suggestion }, 'dismissed', { reason: said })
}

/**
 * `POST /reviews/{id}/draft/ticket-and-approve` — file what is left, and approve.
 *
 * **A sign-off, and it neither posts nor files anything.** Every finding the draft would
 * have posted is held back and recorded as ticketed this round by the developer, the one
 * nit ticket is asked for, the body is recomposed without them, and the draft is approved
 * with the event `approve` — which is not the caller's to choose, because a request for
 * changes that ticketed everything it asked for would contradict itself.
 */
function ticketRestAndApprove(id: number, note: string | null): TicketedAndApproved {
  /* The review, then the draft, as `approveDraft` above and for its reason. */
  const owner = reviewById(id)
  if (!owner) throw notFound(`review ${id}`)
  const drafted = draftById(id)
  if (!drafted) throw notFound(`draft on review ${id}`)

  if (drafted.draft.status !== 'ready') {
    throw conflict(
      `This draft is ${drafted.draft.status} and only a draft that is ready can be `
      + 'approved.',
    )
  }
  /* Last, where the binary refuses it: `draft_must_be` runs before the store's guard. */
  refuseIfDismissed(id, 'ticketing what is left and approving')

  const open = owner.findings.filter(isPosted)
  if (open.length === 0) {
    throw invalidValue(
      'review_id',
      `Review ${id} has no open finding to file.`,
      'a review with an open finding; sign the draft off instead, and ask for a ticket '
      + 'for the nits held back on its own',
    )
  }

  const said = (note ?? '').trim() || null
  const at = nowIso()
  for (const finding of open) {
    finding.disposition = 'held_back'
    finding.disposition_reason = said
    finding.round_status = 'ticketed'
    finding.round_status_by = 'developer'
    finding.round_status_checked = said
    finding.round_status_at = at
    owner.outcomes.push({
      id: nextOutcomeId(),
      review_id: id,
      finding_seq: finding.seq,
      finding_key: finding.key,
      kind: 'ticketed',
      actor: 'developer',
      occurred_at: at,
      detail: said,
    })
  }

  retally(owner)
  owner.nit_ticket = {
    ...owner.nit_ticket,
    status: 'requested',
    finding_seqs: owner.findings
      .filter(finding => finding.disposition === 'held_back')
      .map(finding => finding.seq),
    requested_at: owner.nit_ticket.requested_at ?? at,
  }
  syncHeldBack(owner, drafted)
  recompose(drafted, owner)

  drafted.draft.status = 'approved'
  drafted.draft.event = 'approve'
  drafted.draft.approved_at = at
  drafted.draft.sent_back_note = null
  drafted.draft.sent_back_at = null
  owner.draft_status = 'approved'

  return {
    draft: standing(drafted),
    nit_ticket: owner.nit_ticket,
    ticketed: open.map(finding => finding.seq),
    ticketed_keys: open.map(finding => finding.key),
  }
}

/** The stage that follows this one, or `null` at the end of the line. */
function nextStage(stage: RuleStage): RuleStage | null {
  if (stage === 'proposed') return 'active'
  if (stage === 'active') return 'lint'
  if (stage === 'lint') return 'ci'
  return null
}

/**
 * How the Rules screen words each stage.
 *
 * Keyed by `RuleStage` rather than written as a chain of ternaries, for the reason `VERBS`
 * in `utils/format.ts` gives: a stage added to the contract is then a type error here
 * instead of a rule the screen has no word for. `active` is the one that depends on more
 * than the stage, so it asks.
 */
const STAGE_WORDS: Record<RuleStage, (rule: Rule) => string> = {
  proposed: () => 'Proposed',
  active: rule => (rule.scope.kind === 'global' ? 'Global rule' : 'Repository rule'),
  lint: () => 'Lint check',
  ci: () => 'CI check',
  retired: () => 'Retired',
}

/** How the Rules screen words a stage, with the exceptions the server appends. */
function stageLabel(rule: Rule, stage: RuleStage): string {
  const base = STAGE_WORDS[stage](rule)
  const exceptions = rule.counts.exceptions ?? 0
  return exceptions > 0 ? `${base} · ${count(exceptions, 'exception')}` : base
}

function ruleById(id: number): Rule {
  const rule = source.rules.find(item => item.id === id)
  if (!rule) throw notFound(`rule ${id}`)
  return rule
}

/** `POST /rules/{id}/promote` — the developer promotes; the app never promotes itself. */
function promoteRule(id: number, toStage: RuleStage): Rule {
  const rule = ruleById(id)
  const next = nextStage(rule.stage)
  if (next !== toStage) {
    throw conflict(
      `A rule at ${rule.stage} cannot be promoted to ${toStage}: `
      + (next == null ? 'there is no stage after it.' : `the stage that follows is ${next}.`),
    )
  }

  rule.stage = toStage
  rule.why_proposed = null
  rule.stale = false
  rule.stage_label = stageLabel(rule, toStage)
  rule.note = 'Promoted by you. Nothing cites it yet.'
  rule.counts = { ...rule.counts, raised: rule.counts.raised ?? 0, kept: rule.counts.kept ?? 0 }
  return rule
}

/** The reason is required on both, so a rule is not proposed again next week. */
function retireWithReason(id: number, reason: string, what: string): Rule {
  const trimmed = reason.trim()
  if (trimmed.length === 0) {
    throw invalidValue(
      'reason',
      `A rule ${what} with no reason gets proposed again next week.`,
      'why',
    )
  }

  const rule = ruleById(id)
  rule.stage = 'retired'
  rule.stale = false
  rule.stage_label = 'Retired'
  rule.note = `${what === 'dismissed' ? 'Dismissed' : 'Retired'} by you: ${trimmed}`
  return rule
}

/**
 * `POST /reviews/{id}/dismiss` — take a review out of play, with a reason.
 *
 * Refused exactly where the binary refuses: a blank reason is `invalid_value` naming
 * `reason`, and a review already dismissed is `conflict`. A screen's refusal state tested
 * on fixtures is then one that works against the record.
 */
function dismissReview(id: number, reason: string): Review {
  const detail = reviewById(id)
  if (!detail) throw notFound(`review ${id}`)

  const trimmed = reason.trim()
  if (trimmed.length === 0) {
    throw invalidValue(
      'reason',
      'A review dismissed with no reason is one nobody can say why they hid.',
      'why this review is being dismissed',
    )
  }
  if (detail.review.dismissed_at != null) {
    throw conflict(
      `Review ${id} is already dismissed. Restore it first to dismiss it again with `
      + 'different words.',
    )
  }

  detail.review.dismissed_at = new Date().toISOString().replace(/\.\d+Z$/, 'Z')
  detail.review.dismissed_reason = trimmed
  return detail.review
}

/** `POST /reviews/{id}/restore` — bring a dismissed review back. */
function restoreReview(id: number): Review {
  const detail = reviewById(id)
  if (!detail) throw notFound(`review ${id}`)
  if (detail.review.dismissed_at == null) {
    throw conflict(`Review ${id} is not dismissed, so there is nothing to bring back.`)
  }

  /* Both together: a reason with no time reads as in play to every query. */
  detail.review.dismissed_at = null
  detail.review.dismissed_reason = null
  return detail.review
}

/** `POST /reviews/{id}/release` — free a review that a dispatcher took. */
function releaseReview(id: number, takingId: number): ReleasedReview {
  const detail = reviewById(id)
  if (!detail) throw notFound(`review ${id}`)
  const taken = detail.taken ?? null
  if (taken == null || taken.id !== takingId) {
    throw new DeskRequestError({
      code: 'changed_since_shown',
      message: `The holder of review ${id} changed while you were reading it: `
        + `${taken == null ? 'nobody has it now' : `it was taken on ${taken.mac_name} since`}. `
        + 'Nothing was written; read it again and review the change.',
      field: null,
      expected: null,
      status: 409,
    })
  }
  detail.taken = null
  return { released: taken }
}

/**
 * `DELETE /reviews/{id}` — remove a review that never got past being requested.
 *
 * **The same three things the store asks about**, and in the same words, because the
 * refusal is what the developer reads: no brief, no finding, no draft. A fourth thing
 * checked here and not there — or a different sentence — is how a page comes to offer a
 * button the binary refuses.
 */
function deleteReview(id: number): Review {
  const detail = reviewById(id)
  if (!detail) throw notFound(`review ${id}`)

  const held = {
    brief: detail.brief != null,
    findings: detail.findings.length,
    /*
     * **`draft_status`, which is what the card reads and what the server derives this
     * from.** Asking `draftById` instead was a second way to answer one question, and
     * the fixtures already disagreed with it: reviews 18 and 19 carry a `draft_status`
     * with no entry in `drafts.json`, so a review like them holding no brief would have
     * had the card offer a delete that this function refused — the drift both files say
     * must not happen.
     */
    draft: detail.draft_status != null,
    posted: detail.review.github_review_id != null,
  }
  const holds = reviewWorkInWords(held)
  if (holds !== '') {
    /* "lose that" or "lose them", through the helper the binary's own message uses. */
    const lost = reviewWorkIsOneThing(held) ? 'that' : 'them'
    throw conflict(
      `Review ${id} holds ${holds}, and deleting it would lose ${lost}: dismiss it `
      + 'instead, which takes it out of the queue and keeps the record.',
    )
  }

  const went = detail.review
  source.reviews.splice(source.reviews.indexOf(detail), 1)
  return went
}

/**
 * `GET /duplicate-rounds` — the one-off tidy's proposal, over the invented records.
 *
 * **The same three questions the binary asks**, in the same order: a round that is not the
 * newest, that has not posted, and that the developer has not already dismissed. And the
 * same act for each — fold what holds nothing, dismiss what holds something — through the
 * helper `deleteReview` above refuses by, so sample mode cannot offer a fold the binary
 * would refuse.
 */
function duplicateRounds(repo: string | null): DuplicateRoundsPage {
  const byPullRequest = new Map<string, ReviewDetail[]>()
  for (const detail of source.reviews) {
    if (repo != null && detail.review.repo !== repo) continue
    const key = `${detail.review.repo}#${detail.review.pr}`
    byPullRequest.set(key, [...(byPullRequest.get(key) ?? []), detail])
  }

  const pull_requests: DuplicateRounds[] = []
  for (const rounds of byPullRequest.values()) {
    const ordered = [...rounds].sort((one, two) => one.review.round - two.review.round)
    const newest = ordered[ordered.length - 1]
    if (!newest || ordered.length < 2) continue

    const extras: ExtraRound[] = []
    for (const detail of ordered.slice(0, -1)) {
      /* A posted round is a review that happened; a dismissed one is already out of play. */
      if (detail.review.github_review_id != null) continue
      if (detail.review.dismissed_at != null) continue
      const held = {
        brief: detail.brief != null,
        findings: detail.findings.length,
        draft: detail.draft_status != null,
        posted: false,
      }
      const holds = reviewWorkInWords(held)
      extras.push({
        review_id: detail.review.id,
        round: detail.review.round,
        head_sha: detail.review.head_sha,
        created_at: detail.review.created_at,
        holds: holds === '' ? 'nothing' : holds,
        act: holds === '' ? 'fold' : 'dismiss',
      })
    }
    if (extras.length === 0) continue

    pull_requests.push({
      repo: newest.review.repo,
      pr: newest.review.pr,
      title: ordered.find(detail => detail.review.title != null)?.review.title ?? null,
      newest: {
        review_id: newest.review.id,
        round: newest.review.round,
        head_sha: newest.review.head_sha,
      },
      extras,
    })
  }

  /* Newest pull request first, by the newest round's id, as the binary serves them. */
  pull_requests.sort((one, two) => two.newest.review_id - one.newest.review_id)
  return {
    pull_requests,
    pull_requests_affected: pull_requests.length,
    extra_rounds: pull_requests.reduce((total, one) => total + one.extras.length, 0),
  }
}

/**
 * `POST /reviews/{id}/fold` — fold an extra unposted round into the newest one.
 *
 * **It refuses what the binary refuses, in the binary's own words**, and records the folded
 * round's head on the newest round so the sample record answers the way a real one does: a
 * `folded` head update, and the empty row gone.
 */
function foldRound(id: number): FoldedRound {
  const detail = reviewById(id)
  if (!detail) throw notFound(`review ${id}`)

  const rounds = source.reviews.filter(
    other => other.review.repo === detail.review.repo && other.review.pr === detail.review.pr,
  )
  const newest = rounds.reduce(
    (held, other) => (other.review.round > held.review.round ? other : held),
    detail,
  )
  if (newest.review.id === detail.review.id) {
    throw invalidValue(
      'review_id',
      `Round ${detail.review.round} is the newest round of ${detail.review.repo}`
      + `#${detail.review.pr} and the round the others fold into.`,
      'an earlier round than the newest one',
    )
  }
  if (detail.review.github_review_id != null) {
    throw invalidValue(
      'review_id',
      `Round ${detail.review.round} posted its review, so it is a review that happened `
      + 'rather than a duplicate.',
      'a round that was never posted',
    )
  }

  const held = {
    brief: detail.brief != null,
    findings: detail.findings.length,
    draft: detail.draft_status != null,
    posted: false,
  }
  const holds = reviewWorkInWords(held)
  if (holds !== '') {
    const lost = reviewWorkIsOneThing(held) ? 'that' : 'them'
    throw conflict(
      `Review ${id} holds ${holds}, and folding it would lose ${lost}: dismiss it `
      + 'instead, which takes it out of the queue and keeps the record.',
    )
  }

  if (detail.review.head_sha !== newest.review.head_sha) {
    const updates = newest.head_updates ?? nothingMoved()
    newest.head_updates = {
      ...updates,
      folded: updates.folded + 1,
      last_at: new Date().toISOString(),
      updates: [
        ...updates.updates,
        {
          kind: 'folded',
          from_sha: detail.review.head_sha,
          to_sha: newest.review.head_sha,
          at: new Date().toISOString(),
        },
      ],
    }
  }

  const went = detail.review
  source.reviews.splice(source.reviews.indexOf(detail), 1)
  return { folded: went, into: newest.review }
}

/** `POST /rules/{id}/defer` — keep it, and ask again later. */
function deferRule(id: number, days: number): Rule {
  if (!Number.isInteger(days) || days < 1 || days > 365) {
    throw invalidValue(
      'days',
      `${days} is not a period to keep a rule for.`,
      'a whole number of days from 1 to 365',
    )
  }

  const rule = ruleById(id)
  rule.stale = false
  rule.review_again_at = new Date(Date.now() + days * 86_400_000).toISOString()
  rule.note = `Kept for ${count(days, 'day')}. Asked about again after that.`
  return rule
}

/**
 * A read's answer, as a plain object nothing else holds a reference to.
 *
 * **The API hands back a fresh object every read, because it parses fresh JSON, and this
 * has to as well.** Without the clone a read returned the live reactive record the writes
 * mutate in place, which made sample mode behave differently from the server in a way no
 * test was looking at: a component watching `() => props.finding` to notice that its
 * finding had changed never fired, because the object was the same one. The two backends
 * are meant to be indistinguishable, and identity is part of that.
 *
 * It also closes a second hole. A screen handed the live record could have written to it —
 * reaching past the data layer into the fixtures, which is the one thing
 * `test/architecture.spec.ts` exists to prevent and could not have caught.
 *
 * **A JSON round trip rather than `structuredClone`**, and not only because the latter
 * throws on a Vue proxy: this is precisely what the real answer goes through, so sample
 * mode now differs from the API in no way a caller could detect — including on the fields
 * the wire cannot carry.
 */
function answered<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T
}

/**
 * Note that a review has just been written to, and hand back what the write made.
 *
 * **`last_activity_at` moves on every write and on no read**, which the contract states and
 * these records did not do: the stamp sat at whatever the fixture held, so sample mode read
 * "last written to 4 days ago" one second after a sign-off. That is the number the draft
 * page's `PostingWatch` shows while it waits for a session to post, so an invented record
 * that never moved it would have shown the one thing the screen exists to report as a lie.
 *
 * Wrapped around the eight review-scoped writes **where they are listed**, rather than
 * added inside each of them. That does not make the rule structural — a ninth write can
 * still be added without it — and the claim that it did was wrong when it was written
 * here. What the list buys is that all eight are one screenful, so the odd one out is
 * visible; what it costs is that nothing fails when somebody adds the ninth. The Rust side
 * guards the same rule with a test that walks every write; this side has one test, over
 * `approveDraft`, in `test/desk.spec.ts`.
 */
function wrote<T>(reviewId: number, made: T): T {
  const owner = reviewById(reviewId)
  if (owner) owner.timings.last_activity_at = nowIso()
  return made
}

/**
 * A draft document with why it may not be signed off, worked out at the moment it is read.
 *
 * **Computed rather than stored, and that is the point.** `not_for_signing` is about the
 * review's pull request and about which round is newest, so a field written into
 * `drafts.json` would be a second copy of a fact the reviews beside it already hold — and
 * it would go stale the moment a fixture gained a round or a harvest. The server computes
 * it per read for the same reason.
 *
 * Wrapped around every operation that answers with a draft **where they are listed**, like
 * `wrote` above and with the same caveat: a new one has to be wrapped too, and
 * `test/draft.spec.ts` asserts the field is on each of them.
 */
function standing(made: DraftDetail): DraftDetail {
  const owner = reviewById(made.draft.review_id)
  return { ...made, not_for_signing: owner ? notForSigning(owner) : null }
}

/**
 * The twenty-two operations over the records in memory.
 *
 * Every one is `async` so that the composable above cannot tell which backend it has. They
 * resolve immediately — there is nothing to wait for — which means a loading state is not
 * exercised here; `test/api.spec.ts` exercises that against `api.ts` with a stubbed
 * `fetch`, where it is real.
 */
export function sampleBackend(): DeskBackend {
  return {
    isSampleData: true,

    getInbox: async () => answered(inbox()),
    listReviews: async (repo, show = 'in_play') =>
      answered(reviewList(repo, show)),
    getReview: async (id) => {
      const detail = reviewById(id)
      if (!detail) throw notFound(`review ${id}`)
      /*
       * **Why nothing on it may be signed off, worked out at the moment it is read**, for
       * the reason `standing` gives about the draft: it is derived from the review's pull
       * request and from which round is newest, so a field in `reviews.json` would be a
       * second copy of what the reviews beside it already hold.
       */
      return answered({
        ...detail,
        not_for_signing: notForSigning(detail),
        /*
         * Derived for the same reason, one line above — **unless the fixture states them.**
         * No fixture in `reviews.json` does; a test that wants a particular timeline sets
         * `rounds` on the review it loads and is taken at its word, which is how
         * `test/what-happened.nuxt.spec.ts` builds its round-two cases. `??`, so a test
         * asking for an empty timeline gets one rather than a derived one. See `roundsOf`.
         */
        rounds: detail.rounds ?? roundsOf(detail),
      })
    },
    /*
     * **One invented evidence run**, Locus's synthetic example (`app/data/evidence.json`, a copy
     * of `crates/store/tests/fixtures/evidence/synthetic.evidence.json`), for any review whose
     * fixture states `evidence`. The app it describes is invented too.
     */
    getEvidenceRun: async (id, run) => {
      const evidence = reviewById(id)?.evidence
      if (!evidence || evidence.run !== run) throw notFound(`evidence run ${run} of review ${id}`)
      const { stale: _stale, stale_rows: _rows, stale_files: _files, ...row } = evidence
      return answered({ ...row, files_that_may_have_changed: [], files_not_checked: [], document: sampleEvidence as unknown as EvidenceRun['document'] })
    },
    getDraft: async (id) => {
      const detail = draftById(id)
      if (!detail) throw notFound(`draft on review ${id}`)
      return answered(standing(detail))
    },
    getDraftVersions: async (id) => {
      const detail = draftById(id)
      if (!detail) throw notFound(`draft on review ${id}`)
      return answered(historyOf(detail))
    },
    /*
     * **Sample data has no Allele**, so no review in it has a session anyone could ask about:
     * the reading is null and the pages draw no strip, exactly as they do on a machine
     * without Allele. Inventing a session state here would put a fact on screen that no
     * record or program said.
     */
    getReviewSession: async (id) => {
      const detail = reviewById(id)
      if (!detail) throw notFound(`review ${id}`)
      return answered({
        review_id: id,
        session_id: detail.review.session_id ?? null,
        fresh_session: null,
        // No watcher has ever checked a sample review, for the reason there is no reading.
        messages_checked_at: null,
        reading: source.session_readings?.[String(id)] ?? null,
      })
    },
    /* Sample data has no GitHub, so a review is somebody else's unless the source says so. */
    getWhosePullRequest: async (id) => {
      if (!reviewById(id)) throw notFound(`review ${id}`)
      return answered(source.whose?.[String(id)] ?? {
        review_id: id,
        whose: 'somebody_elses',
        author: null,
        why_unknown: null,
      })
    },
    /*
     * Refused as the server refuses it with no Allele: there is nothing to say the session
     * is gone, so nothing is asked. Sample data has no Allele.
     */
    requestFreshSession: async (id) => {
      if (!reviewById(id)) throw notFound(`review ${id}`)
      throw conflict('There is no Allele here to say whether the session is gone, so nothing '
        + 'was asked.')
    },
    listMessages: async (id) => {
      if (!reviewById(id)) throw notFound(`review ${id}`)
      return answered({ review_id: id, messages: messagesOf(id) })
    },
    listRules: async repo => answered(rulesPage(repo)),
    listRepos: async (): Promise<RepoSummary[]> =>
      answered(source.repos.map(repo => ({
        ...repo,
        /* `inScope`, not the rule written out again: one answer to "is this repository's". */
        active_rules: source.rules.filter(rule => isActive(rule) && inScope(rule, repo.repo))
          .length,
      }))),

    startReview: async link => answered(startReview(link)),
    confirmBrief: async id => answered(wrote(id, confirmBrief(id))),
    /* No server, so no cookie and nothing to refuse: the sample's developer is signed in. */
    signIn: async () => answered({ developer: true as const, already: true }),
    getDeveloper: async () =>
      answered({ developer: true, ended: false, app: false, no_sign_off: null }),
    setFindingDisposition: async (reviewId, seq, disposition, reason) =>
      answered(wrote(reviewId, setFindingDisposition(reviewId, seq, disposition, reason))),
    decideFinding: async (reviewId, seq, request) =>
      answered(wrote(reviewId, decideFinding(reviewId, seq, request))),
    addFinding: async (reviewId, request) => answered(wrote(reviewId, addFinding(reviewId, request))),
    dismissSuggestion: async (reviewId, seq, suggestion, reason) =>
      answered(dismissSuggestion(reviewId, seq, suggestion, reason)),
    saveDraft: async (id, body, edits) =>
      answered(standing(wrote(id, saveDraft(id, body, edits)))),
    approveDraft: async (id, event) => answered(standing(wrote(id, approveDraft(id, event)))),
    sendBackDraft: async (id, note) => answered(standing(wrote(id, sendBackDraft(id, note)))),
    bringBackDraft: async (id, version) => answered(standing(wrote(id, bringBackDraft(id, version)))),
    askSession: async (id, step, body, about) => answered(addMessage(id, step, body, 'ask', about)),
    ticketRestAndApprove: async (id, note) =>
      answered(wrote(id, ticketRestAndApprove(id, note))),
    requestNitTicket: async (id, ticketId = null) =>
      answered(wrote(id, requestNitTicket(id, ticketId))),
    /*
     * **Dismissing and restoring are writes to the review and move the stamp**, which is
     * what the store does: both call `mark_review_active`, and its own comment argues
     * for it against the reading that a developer's act is not a session's. Deleting is
     * not wrapped: the review is gone, so there is nothing left to stamp — `wrote` would
     * look up a row it has just removed and quietly do nothing.
     */
    dismissReview: async (id, reason) => answered(wrote(id, dismissReview(id, reason))),
    restoreReview: async id => answered(wrote(id, restoreReview(id))),
    releaseReview: async (id, takingId) => answered(releaseReview(id, takingId)),
    deleteReview: async id => answered(deleteReview(id)),
    listDuplicateRounds: async repo => answered(duplicateRounds(repo)),
    /*
     * Not wrapped in `wrote`, for `deleteReview`'s reason: the round is gone, so there is
     * nothing left to stamp. The round it folded *into* is stamped, because something was
     * written to it — its head updates.
     */
    foldRound: async id => answered(foldRound(id)),
    promoteRule: async (id, toStage) => answered(promoteRule(id, toStage)),
    dismissRule: async (id, reason) => answered(retireWithReason(id, reason, 'dismissed')),
    retireRule: async (id, reason) => answered(retireWithReason(id, reason, 'retired')),
    deferRule: async (id, days) => answered(deferRule(id, days)),

    /* Nothing to be unreachable. Sample mode is always answering. */
    health: async () => ({ status: 'ok', schema_version: 0 }),
  }
}

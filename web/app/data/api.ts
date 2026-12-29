/*
 * The contract's twenty-two operations, as twenty-two functions.
 *
 * **This file and `sample.ts` are the only two places in `web/` that produce records**, and
 * this is the only one that makes an HTTP request. `test/architecture.spec.ts` holds that.
 *
 * Six reads and sixteen writes, named after the `operationId` in `contract/openapi.yaml`,
 * at the paths its `servers` entry gives. Nothing here joins anything: each screen is one
 * GET, which is the contract's own rule and the reason the dashboard needs no client-side
 * model of the record.
 *
 * ## The base URL is relative, and that is the whole deployment story
 *
 * `review-desk serve` serves the dashboard and the API from one binary on one origin, so
 * `/api/v1/inbox` is correct with no configuration — and it keeps the request same-origin,
 * which is what the server's cross-origin guard requires. In development `nuxt dev` serves
 * the dashboard on another port and forwards `/api/v1` to the binary; the proxy is
 * configured in `nuxt.config.ts` and states the `Host` and `Origin` the guard expects. So
 * there is no API host in this file, in an environment variable read at runtime, or in the
 * bundle.
 *
 * ## Nothing here posts to GitHub
 *
 * Approving a draft moves a status. The review session reads the approved draft and posts
 * it under the developer's name — that is the whole point of the preview.
 */

import type { DraftEditToRecord } from './backend'

import { DeskRequestError, NOT_LISTENING, NOT_RUNNING, fault, millryteSays } from './fault'

import type {
  AddFindingRequest,
  SuggestionAnswer,

  ApproveDraftRequest,
  Brief,
  DecideFindingRequest,
  DeferRuleRequest,
  DeskError,
  DismissReviewRequest,
  DuplicateRoundsPage,
  FoldedRound,
  ReviewsShown,
  Disposition,
  DraftDetail,
  DraftHistory,
  EvidenceRun,
  Finding,
  FindingDecisionMade,
  Inbox,
  NitTicket,
  PromoteRuleRequest,
  RepoList,
  RepoSummary,
  RequestNitTicketRequest,
  ReleasedReview,
  ReleaseReviewRequest,
  Review,
  ReviewDetail,
  ReviewEvent,
  ReviewList,
  ReviewSession,
  WhosePullRequest,
  MessageList,
  ReviewMessage,
  MessageAbout,
  ReviewLayerName,
  AskSessionRequest,
  Rule,
  RuleStage,
  RulesPage,
  SaveDraftRequest,
  SendBackDraftRequest,
  ShownDraft,
  SetFindingDispositionRequest,
  StartReviewRequest,
  TicketRestAndApproveRequest,
  TicketedAndApproved,
  WhoIsAsking,
} from '~/types/desk'

/** Where the API is, from the dashboard. The contract's `servers` path, no host. */
export const API_BASE = '/api/v1'

/** The codes the contract declares, so an answer claiming another one is not trusted. */
const CONTRACT_CODES = new Set([
  'bad_request',
  'invalid_value',
  'not_found',
  'conflict',
  'changed_since_shown',
  'not_the_developer',
  'wrong_address',
  'no_sign_off_right',
  'updating',
  'wrong_mac',
  'too_large',
  'github_unavailable',
  'store_unavailable',
])

/**
 * How long a request may take before the screen gives up on it.
 *
 * **Not a precaution — a measured failure.** Every operation but one is a handful of SQLite
 * reads over loopback, so ten seconds is enormous for them. But a request can fail to
 * *answer* rather than fail: `nuxt dev` forwards the API to the binary, and when the binary
 * is not running that forward hangs instead of refusing — measured at thirty seconds and
 * still waiting. Without this, the development loop's answer to "the server is not running"
 * is a loading state that never ends, which is the worst of the three states a read has.
 *
 * It is not only the proxy. A server wedged on a lock answers nothing either, and a page
 * that waits forever for it tells the developer nothing at all.
 */
const WAIT = 10_000

/**
 * How long the sign-in may take. It reads nothing, and a person has just opened a link and is
 * waiting. Safari's engine can leave a request open for good when the server stops under it.
 * Drafting Desk waits as long.
 */
const WAIT_FOR_SIGN_IN = 5_000

/**
 * How long `POST /reviews` may take.
 *
 * Longer, because it is the one operation that leaves the machine: it runs `gh` to read the
 * pull request, and a cold network makes that seconds rather than milliseconds. Giving up on
 * it at ten would report a server that is not answering when it is reading GitHub.
 */
const WAIT_FOR_GITHUB = 30_000

/**
 * A signal that aborts after `wait`.
 *
 * `AbortController` and `setTimeout` rather than `AbortSignal.timeout`, which does the same
 * thing in one line. The one line is not testable: `AbortSignal.timeout` uses a platform
 * timer that a test's clock cannot move, so the deadline could only be checked by waiting
 * out ten real seconds — which is not a test anybody runs.
 */
function deadline(wait: number): { signal: AbortSignal, done: () => void } {
  const controller = new AbortController()
  const timer = setTimeout(
    () => controller.abort(new DOMException('timed out', 'TimeoutError')),
    wait,
  )
  return { signal: controller.signal, done: () => clearTimeout(timer) }
}

/** One request, with the contract's refusal shape read back out of the answer. */
async function send<T>(
  method: string,
  path: string,
  body?: unknown,
  wait: number = WAIT,
): Promise<T> {
  let response: Response
  const limit = deadline(wait)

  try {
    response = await fetch(`${API_BASE}${path}`, {
      method,
      /*
       * **The write's content type is load-bearing, not decoration.** The server refuses a
       * write that is not `application/json`, which is what stops a plain HTML form on
       * another page making one — a form can send only three media types and none of them
       * is JSON. Sent on every request so that the header cannot be forgotten on the one
       * write that matters.
       */
      headers: { 'content-type': 'application/json', 'accept': 'application/json' },
      body: body === undefined ? undefined : JSON.stringify(body),
      /*
       * **The developer's cookie, and nothing cross-origin** — DEV-1346. Signing off needs
       * the `HttpOnly` cookie the sign-in trade set, and `same-origin` is what sends it:
       * this is the page's own origin, and the server sends no CORS headers because there
       * is no other origin it wants to be readable from. It was `omit` until there was a
       * cookie to send.
       */
      credentials: 'same-origin',
      signal: limit.signal,
    })
  }
  catch {
    /*
     * Told apart, because they send the developer to different places. Nothing answering is
     * a server that is not running; nothing answering *in time* is one that is running and
     * stuck, or a proxy in front of one that is not.
     */
    const timedOut = limit.signal.aborted
    limit.done()
    throw new DeskRequestError(fault(
      'unreachable',
      /*
       * The fact, and nothing about what to do with it. Whatever shows this adds that —
       * `DeskState` puts the command beside the message as something to copy, and a notice
       * on a refused write says it in words. Saying it here as well read as a stammer:
       * "Review Desk is not answering. Review Desk is not answering on this address."
       */
      timedOut
        ? `Nothing answered within ${Math.round(wait / 1000)} seconds, so Review Desk may `
        + 'be stuck — or something in front of it may be waiting on a server that is not '
        + 'running.'
        : NOT_LISTENING,
    ))
  }
  /*
   * **The deadline stays armed until the body is read, not until the headers arrive.** A
   * server that sends a status line and then stalls is exactly as unhelpful as one that
   * sends nothing, and clearing the timer here would have let that one hang forever —
   * which is the failure the deadline was added for, surviving in the half of the request
   * nobody was looking at.
   *
   * Cleared on **both** ways out of the fetch above, not only on the one that reaches here:
   * a failed request that left its timer armed would leak one per read, and a page opened
   * against a server that is not running makes several at once.
   */
  let text: string
  try {
    text = await response.text()
  }
  catch {
    throw new DeskRequestError(fault(
      'unreachable',
      `Review Desk answered ${response.status} and then stopped sending within `
      + `${Math.round(wait / 1000)} seconds.`,
      response.status,
    ))
  }
  finally {
    limit.done()
  }

  /*
   * Before anything else is read out of it. On a Mac without the records, Millryte answers here
   * when it cannot pass the request on, or lost the answer. Its text is for the reader, and is
   * not the contract's JSON.
   */
  const word = response.headers.get('Millryte-Says')
  if (word != null) {
    throw new DeskRequestError(millryteSays(word, text, response.status))
  }

  if (response.ok) {
    if (text.length === 0) return undefined as T
    try {
      return JSON.parse(text) as T
    }
    catch {
      throw new DeskRequestError(fault(
        'unreadable',
        'The answer was not the JSON this dashboard expects. Something other than '
        + 'Review Desk may be answering on this address.',
        response.status,
      ))
    }
  }

  /*
   * A refusal. Every error response in the contract is the `Error` object itself rather
   * than a document wrapping one, so this reads `code` and `message` straight off the
   * body — and refuses to trust a `code` the contract does not declare, because a proxy's
   * own error page would otherwise be rendered as if Review Desk had said it.
   */
  let parsed: unknown
  try {
    parsed = JSON.parse(text)
  }
  catch {
    parsed = null
  }

  /*
   * The Millryte app holds this address while the server is stopped, and answers `503` with
   * these words in plain text. A proxy sends a `503` too, to somebody who may not have the
   * app, so the words are what tells them apart (DEV-1682). The server's own is JSON.
   */
  if (response.status === 503 && parsed === null && /not running/i.test(text)) {
    throw new DeskRequestError(fault('not_running', NOT_RUNNING, 503))
  }

  const document = (parsed ?? {}) as Partial<DeskError>
  const code = typeof document.code === 'string' && CONTRACT_CODES.has(document.code)
    ? document.code as DeskError['code']
    : 'unreadable'

  throw new DeskRequestError({
    code,
    message:
      code === 'unreadable'
        ? `Review Desk answered ${response.status} in a shape this dashboard does not `
        + 'know. Something other than Review Desk may be answering on this address.'
        : (document.message ?? `Review Desk answered ${response.status}.`),
    field: document.field ?? null,
    expected: document.expected ?? null,
    status: response.status,
  })
}

/* ------------------------------- The six reads ------------------------------- */

/** `GET /inbox` — the whole Inbox screen in one call. */
export function getInbox(): Promise<Inbox> {
  return send<Inbox>('GET', '/inbox')
}

/**
 * `GET /reviews?repo=` — every review, newest first, or one repository's.
 *
 * The repository is left off rather than sent empty, as `listRules` leaves it off: the
 * picker's "All repositories" is the absence of the parameter, and saying it twice is one
 * place for the two to disagree.
 */
export function listReviews(
  repo: string | null,
  show: ReviewsShown = 'in_play',
): Promise<ReviewList> {
  const asked = new URLSearchParams()
  if (repo != null) asked.set('repo', repo)
  /*
   * Sent only when it is not the default, which is the same rule the repository follows
   * one line up: the absence of the parameter *is* "the reviews in play", and saying it
   * twice is one place for the page and the server to disagree.
   */
  if (show !== 'in_play') asked.set('show', show)
  const query = asked.size === 0 ? '' : `?${asked.toString()}`
  return send<ReviewList>('GET', `/reviews${query}`)
}

/**
 * `GET /duplicate-rounds` — the one-off tidy's proposal, per pull request.
 *
 * A read that decides nothing: it says which pull requests hold more than one unposted
 * round and what would happen to each extra one. The acts are `foldRound` below and
 * `dismissReview`, both the developer's.
 */
export function listDuplicateRounds(repo: string | null): Promise<DuplicateRoundsPage> {
  const asked = new URLSearchParams()
  if (repo != null) asked.set('repo', repo)
  const query = asked.size === 0 ? '' : `?${asked.toString()}`
  return send<DuplicateRoundsPage>('GET', `/duplicate-rounds${query}`)
}

/**
 * `POST /reviews/{id}/fold` — fold an extra unposted round into the newest one.
 *
 * Refused with `conflict` for a round holding a brief, a finding, a draft or the review it
 * posted on GitHub, and the message says which — the proposal says `act: "dismiss"` for
 * exactly those. It answers with the round that went and the round it folded into.
 */
export function foldRound(reviewId: number): Promise<FoldedRound> {
  return send<FoldedRound>('POST', `/reviews/${reviewId}/fold`)
}

/** `GET /reviews/{reviewId}` — one review whole. */
export function getReview(reviewId: number): Promise<ReviewDetail> {
  return send<ReviewDetail>('GET', `/reviews/${reviewId}`)
}

/** `GET /reviews/{reviewId}/evidence/{run}` — one evidence run, its document whole. */
export function getEvidenceRun(reviewId: number, run: number): Promise<EvidenceRun> {
  return send<EvidenceRun>('GET', `/reviews/${reviewId}/evidence/${run}`)
}

/**
 * Where one of a run's files is served from, for an `<img>` or a `<video>`. A path the run
 * does not name, or one no longer on this machine, answers 404.
 */
export function evidenceFileUrl(reviewId: number, run: number, path: string): string {
  return `${API_BASE}/reviews/${reviewId}/evidence/${run}/files/${path.split('/').map(encodeURIComponent).join('/')}`
}

/** `GET /reviews/{reviewId}/draft` — the draft preview in one call. */
export function getDraft(reviewId: number): Promise<DraftDetail> {
  return send<DraftDetail>('GET', `/reviews/${reviewId}/draft`)
}

/** `GET /reviews/{id}/draft/versions` — what the draft was before, oldest first. */
export function getDraftVersions(reviewId: number): Promise<DraftHistory> {
  return send<DraftHistory>('GET', `/reviews/${reviewId}/draft/versions`)
}

/**
 * `GET /reviews/{id}/session` — what the review's Allele session is doing.
 *
 * The server asks Allele and answers within about a second whatever Allele does, so this
 * can be asked on a timer without a slow Allele holding up anything else on the page.
 */
export function getReviewSession(reviewId: number): Promise<ReviewSession> {
  return send<ReviewSession>('GET', `/reviews/${reviewId}/session`)
}

/** `GET /reviews/{id}/whose` — whether it is of the developer's own pull request (DEV-2124). */
export function getWhosePullRequest(reviewId: number): Promise<WhosePullRequest> {
  return send<WhosePullRequest>('GET', `/reviews/${reviewId}/whose`)
}

/** `GET /reviews/{id}/messages` — the review's conversation, oldest first. */
export function listMessages(reviewId: number): Promise<MessageList> {
  return send<MessageList>('GET', `/reviews/${reviewId}/messages`)
}

/** `POST /reviews/{id}/messages` — the developer asks; the server stores it and stops. */
export function askSession(
  reviewId: number,
  step: ReviewLayerName,
  body: string,
  about?: MessageAbout,
): Promise<ReviewMessage> {
  const request: AskSessionRequest = about ? { step, body, about } : { step, body }
  return send<ReviewMessage>('POST', `/reviews/${reviewId}/messages`, request)
}

/** `POST /reviews/{id}/fresh-session` — asked only when Allele says the session is gone. */
export function requestFreshSession(reviewId: number): Promise<ReviewSession> {
  return send<ReviewSession>('POST', `/reviews/${reviewId}/fresh-session`)
}

/**
 * `GET /rules?repo=` — the Rules screen for one repository, or for every one.
 *
 * The repository is left off rather than sent empty: `?repo=` is the picker's "All
 * repositories" and the server reads an empty value as absent, but saying it twice is one
 * place for the two to disagree.
 */
export function listRules(repo: string | null): Promise<RulesPage> {
  const query = repo == null ? '' : `?repo=${encodeURIComponent(repo)}`
  return send<RulesPage>('GET', `/rules${query}`)
}

/** `GET /repos` — the repository picker's options. */
export async function listRepos(): Promise<RepoSummary[]> {
  const answer = await send<RepoList>('GET', '/repos')
  return answer.repos
}

/* ----------------------------- The thirteen writes ---------------------------- */

/**
 * `POST /reviews` — start a review from a pull request link.
 *
 * Only `pr_url` is sent. The screen has no head commit to give, and the server resolves
 * the head, the title and the changed-line count by reading the pull request before it
 * creates anything. That read is a read; nothing here writes to GitHub. It can fail on a
 * machine where `gh` is missing or logged out, which the server reports as
 * `github_unavailable` — the developer's environment rather than their typing, and a
 * different thing for the screen to say.
 */
export function startReview(prUrl: string): Promise<Review> {
  const request: StartReviewRequest = { pr_url: prUrl }
  /* The one operation that leaves the machine, so the one with a longer wait. */
  return send<Review>('POST', '/reviews', request, WAIT_FOR_GITHUB)
}

/** `POST /reviews/{id}/brief/confirm` — the developer's act at layer 2. */
export function confirmBrief(reviewId: number, shownBriefSha256: string): Promise<Brief> {
  /* The brief the page drew, by the `sha256` it was served with. A brief rewritten since is a 409. */
  return send<Brief>('POST', `/reviews/${reviewId}/brief/confirm`, {
    shown_brief_sha256: shownBriefSha256,
  })
}

/**
 * `POST /developer/sign-in` — trade the one-time token from the sign-in link for the
 * developer's cookie. The token is spent by this call; the cookie is set by the answer.
 */
export function signIn(token: string): Promise<{ developer: true, already: boolean }> {
  return send<{ developer: true, already: boolean }>('POST', '/developer/sign-in', { token }, WAIT_FOR_SIGN_IN)
}

/** `GET /developer` — whether this browser is signed in, or was until a restart. */
export function getDeveloper(): Promise<WhoIsAsking> {
  return send<WhoIsAsking>('GET', '/developer', undefined, WAIT_FOR_SIGN_IN)
}

/** `PATCH /reviews/{id}/findings/{seq}` — move a finding, with the reason it moved. */
export function setFindingDisposition(
  reviewId: number,
  seq: number,
  disposition: Disposition,
  reason: string | null,
): Promise<Finding> {
  const request: SetFindingDispositionRequest = { disposition, reason }
  return send<Finding>('PATCH', `/reviews/${reviewId}/findings/${seq}`, request)
}

/**
 * `POST /reviews/{id}/findings/{seq}/decide` — one decision, one transaction.
 *
 * The finding, its block of the body, the body and the outcome recording who decided are
 * written together, and all three come back read inside that transaction — so **one call is
 * one re-render** and the page never patches its own copy.
 *
 * The actor is not sent. It is `developer`, the server refuses any other, and nothing on the
 * command line reaches the function behind this.
 *
 * Refused with `conflict` when the draft is approved or posted, and with `conflict` again —
 * carrying `expected` — when the decision needs a block the draft has none of, which is
 * every draft written as one block of markdown.
 */
export function decideFinding(
  reviewId: number,
  seq: number,
  request: DecideFindingRequest,
): Promise<FindingDecisionMade> {
  return send<FindingDecisionMade>(
    'POST',
    `/reviews/${reviewId}/findings/${seq}/decide`,
    request,
  )
}

/**
 * `POST /reviews/{id}/findings` — the developer adds a finding from the conversation.
 * DEV-1334.
 *
 * **The one developer-side call that adds a finding**: Accept on a `new_finding` suggestion
 * and *Turn into a finding* on an answer both send it. The finding goes into *To post* and
 * carries the reply that prompted it as `prompted_by`.
 */
export function addFinding(reviewId: number, request: AddFindingRequest): Promise<Finding> {
  return send<Finding>('POST', `/reviews/${reviewId}/findings`, request)
}

/**
 * `POST /reviews/{id}/messages/{seq}/suggestions/{n}/dismiss` — dismiss one suggestion, with
 * the developer's reason when they give one. Said again, it keeps the dismissal and replaces
 * the reason. DEV-1334.
 */
export function dismissSuggestion(
  reviewId: number,
  seq: number,
  suggestion: number,
  reason: string | null,
): Promise<SuggestionAnswer> {
  return send<SuggestionAnswer>(
    'POST',
    `/reviews/${reviewId}/messages/${seq}/suggestions/${suggestion}/dismiss`,
    { reason },
  )
}

/**
 * `PUT /reviews/{id}/draft` — the body, and the edits it represents.
 *
 * The edits are stated rather than inferred from a text diff: "regraded F3 from Blocker to
 * Should" is not recoverable from the characters that changed, and the developer's own
 * edits are the strongest signal in the feedback loop.
 *
 * `startedFrom` is the version that was in the editor when they began (DEV-1776).
 */
export function saveDraft(
  reviewId: number,
  body: string,
  edits: DraftEditToRecord[],
  startedFrom: number | null,
): Promise<DraftDetail> {
  const request: SaveDraftRequest = { body, edits, started_from: startedFrom }
  return send<DraftDetail>('PUT', `/reviews/${reviewId}/draft`, request)
}

/** `POST /reviews/{id}/draft/approve` — approved here, posted by the review session. */
export function approveDraft(
  reviewId: number,
  event: ReviewEvent,
  shown: ShownDraft,
): Promise<DraftDetail> {
  const request: ApproveDraftRequest = { event, shown }
  return send<DraftDetail>('POST', `/reviews/${reviewId}/draft/approve`, request)
}

/** `POST /reviews/{id}/draft/send-back` — refused without a note, as the API refuses it. */
export function sendBackDraft(
  reviewId: number,
  note: string,
  shown: ShownDraft,
): Promise<DraftDetail> {
  const request: SendBackDraftRequest = { note, shown }
  return send<DraftDetail>('POST', `/reviews/${reviewId}/draft/send-back`, request)
}

/** `POST /reviews/{id}/draft/versions/{version}/bring-back` — the developer's act. */
export function bringBackDraft(reviewId: number, version: number): Promise<DraftDetail> {
  return send<DraftDetail>('POST', `/reviews/${reviewId}/draft/versions/${version}/bring-back`, {})
}

/**
 * `POST /reviews/{id}/draft/ticket-and-approve` — file what is left, and approve.
 *
 * **A sign-off, and it neither posts nor files anything.** Every finding the draft would
 * have posted is held back and recorded as ticketed this round, the review's one nit ticket
 * moves to `requested`, the body is recomposed without them, and the draft is approved as
 * `approve`.
 *
 * The event is not a parameter: the button says approve, and a request for changes that
 * ticketed everything it asked for would contradict itself.
 */
export function ticketRestAndApprove(
  reviewId: number,
  note: string | null,
  shown: ShownDraft,
): Promise<TicketedAndApproved> {
  const request: TicketRestAndApproveRequest = { note, shown }
  return send<TicketedAndApproved>(
    'POST',
    `/reviews/${reviewId}/draft/ticket-and-approve`,
    request,
  )
}

/**
 * `POST /reviews/{id}/held-back/ticket` — ask for one ticket, or record the one filed.
 *
 * Review Desk records it; an agent files it. With no ticket id this is the developer
 * asking; with one it is the ticket that answered.
 */
export function requestNitTicket(
  reviewId: number,
  ticketId: string | null = null,
): Promise<NitTicket> {
  const request: RequestNitTicketRequest = { ticket_id: ticketId }
  return send<NitTicket>('POST', `/reviews/${reviewId}/held-back/ticket`, request)
}

/**
 * `POST /reviews/{id}/dismiss` — take a review out of play, with a reason.
 *
 * Hidden and kept: the review leaves the queue, the work list an agent reads and the
 * Reviews list's default view, and everything under it stays. The reason is required, as
 * it is for a dismissed rule — a review hidden silently is one nobody can afterwards say
 * why they hid — and it is what the dismissed view draws beside it.
 *
 * Refused with `conflict` when the review is already dismissed.
 */
export function dismissReview(reviewId: number, reason: string): Promise<Review> {
  const request: DismissReviewRequest = { reason }
  return send<Review>('POST', `/reviews/${reviewId}/dismiss`, request)
}

/** `POST /reviews/{id}/restore` — bring a dismissed review back. */
export function restoreReview(reviewId: number): Promise<Review> {
  return send<Review>('POST', `/reviews/${reviewId}/restore`)
}

/**
 * `POST /reviews/{id}/release` — free a review that a dispatcher took.
 *
 * Refused with `changed_since_shown` when `takingId` is not who has it now.
 */
export function releaseReview(reviewId: number, takingId: number): Promise<ReleasedReview> {
  const request: ReleaseReviewRequest = { taking_id: takingId }
  return send<ReleasedReview>('POST', `/reviews/${reviewId}/release`, request)
}

/**
 * `DELETE /reviews/{id}` — remove a review that never got past being requested.
 *
 * Refused with `conflict` for a review holding a brief, a finding, a draft or the review
 * it posted on GitHub, and the message says which. It answers with the review that
 * went, which is the only copy left of it.
 */
export function deleteReview(reviewId: number): Promise<Review> {
  return send<Review>('DELETE', `/reviews/${reviewId}`)
}

/** `POST /rules/{id}/promote` — the developer promotes; the app never promotes itself. */
export function promoteRule(ruleId: number, toStage: RuleStage): Promise<Rule> {
  const request: PromoteRuleRequest = { to_stage: toStage }
  return send<Rule>('POST', `/rules/${ruleId}/promote`, request)
}

/** `POST /rules/{id}/dismiss` — the reason is required, so it is not proposed again. */
export function dismissRule(ruleId: number, reason: string): Promise<Rule> {
  return send<Rule>('POST', `/rules/${ruleId}/dismiss`, { reason })
}

/** `POST /rules/{id}/retire` — a rule that has stopped earning its place. */
export function retireRule(ruleId: number, reason: string): Promise<Rule> {
  return send<Rule>('POST', `/rules/${ruleId}/retire`, { reason })
}

/** `POST /rules/{id}/defer` — keep it, and ask again later. */
export function deferRule(ruleId: number, days: number): Promise<Rule> {
  const request: DeferRuleRequest = { days }
  return send<Rule>('POST', `/rules/${ruleId}/defer`, request)
}

/**
 * `GET /api/v1/health` — not in the contract.
 *
 * It is the server saying it is up and its database is open and migrated. No screen needs
 * it; the retry on a stopped-server message uses it, because asking "are you back?" should
 * not mean re-reading a whole screen's worth of record to find out.
 */
export async function health(): Promise<{ status: string, schema_version: number }> {
  return send('GET', '/health')
}

/* ------------------------------ Not the contract ----------------------------- */

/**
 * `POST /use` — somebody typed or clicked, and whether text they typed is still unsent.
 *
 * At the root rather than under the API, because it is about the running program and not the
 * record: it needs no sign-in, and the Millryte app reads it to choose a quiet moment to
 * update. `useReport` decides when; `keepalive` lets the last one leave with the page. A
 * report that fails is dropped, because the next one says the same thing.
 */
export async function reportUse(unsent: boolean): Promise<void> {
  try {
    await fetch('/use', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ unsent }),
      credentials: 'same-origin',
      keepalive: true,
    })
  }
  catch {
    /* Nobody is waiting for it. */
  }
}

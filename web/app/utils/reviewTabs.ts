/*
 * **A review is one header and five tabs.** DEV-1324, under DEV-1322.
 *
 * `docs/design.md`, *The application shell*: the step trail is replaced by a header — the
 * crumb, the number and title, one state word, one facts line, one next action — and five
 * tabs. Everything the header decides is decided here, so `test/review-tabs.spec.ts` is a
 * test of the rules rather than of a template.
 *
 * Nothing here reads or writes a record. Each function takes what `GET /reviews/{id}`
 * served and answers a value.
 */

import type { LocationQuery } from 'vue-router'
import type { ReviewDetail, ReviewTimings } from '~/types/desk'
import type { ReviewState } from './stateWord'
import { durationLabel } from './format'

import { listCounts } from './findings'
import { shortCommit } from './outcomes'

/** The five tabs, by the suffix their page sits at. */
export type ReviewTab = 'overview' | 'understanding' | 'findings' | 'draft' | 'replies'

/**
 * The tabs in the order the S2 strip draws them, with the suffix each sits at.
 *
 * Overview is the review's own address, `/reviews/{id}`, which is why its suffix is empty.
 */
export const REVIEW_TABS: ReadonlyArray<{ tab: ReviewTab, label: string, suffix: string }> = [
  { tab: 'overview', label: 'Overview', suffix: '' },
  { tab: 'understanding', label: 'Understanding', suffix: 'understanding' },
  { tab: 'findings', label: 'Findings', suffix: 'findings' },
  { tab: 'draft', label: 'Draft', suffix: 'draft' },
  { tab: 'replies', label: 'Replies', suffix: 'replies' },
]

/** Where one tab of one review is. */
export function tabPath(reviewId: number, tab: ReviewTab): string {
  const suffix = REVIEW_TABS.find(one => one.tab === tab)!.suffix
  return suffix === '' ? `/reviews/${reviewId}` : `/reviews/${reviewId}/${suffix}`
}

/**
 * The step routes the tabs replaced, and where each one goes now.
 *
 * **A fragment of its own for the two that landed part way down the case page.** The trail
 * linked Alternatives and Solution with `#what-was-chosen` and `#what-was-built`, so an old
 * link to either with no fragment of its own still lands at its band. A link that carries
 * a fragment keeps it — `…/code-review#F9` arrives at F9 on Findings.
 */
export const RETIRED_ROUTES: Readonly<Record<string, { tab: ReviewTab, band?: string }>> = {
  'understand': { tab: 'understanding' },
  'alternatives': { tab: 'understanding', band: 'what-was-chosen' },
  'solution': { tab: 'understanding', band: 'what-was-built' },
  'code-review': { tab: 'findings' },
  'what-happened': { tab: 'replies' },
}

/**
 * Where an old step address goes: its tab, its query, and its own fragment or its band's.
 *
 * Shaped for `navigateTo`, so the five redirect pages share one answer.
 */
export function retiredRouteTarget(
  reviewId: string | number,
  retired: keyof typeof RETIRED_ROUTES,
  hash: string,
  query: LocationQuery = {},
): { path: string, hash: string, query: LocationQuery } {
  const { tab, band } = RETIRED_ROUTES[retired]!
  return {
    path: tabPath(Number(reviewId), tab),
    hash: hash !== '' ? hash : band ? `#${band}` : '',
    query,
  }
}

/**
 * The count on the Findings tab: **the findings in the *To post* list**, as S4 draws it —
 * "Findings 12" over "To post · 12".
 *
 * Read off `listCounts`, the same grouping the Findings page's three tabs count, so the tab
 * and the list cannot disagree. `null` when the review recorded no findings at all, so a
 * review whose code review has not run draws the tab's name alone rather than a "0" that
 * reads as an answer; a review whose findings were all ticketed or set aside draws 0, which
 * is the answer.
 */
export function findingsCount(detail: Pick<ReviewDetail, 'findings'>): number | null {
  return detail.findings.length > 0 ? listCounts(detail.findings).post : null
}

/**
 * **Where one finding is: the Findings tab with that finding selected.** DEV-1328.
 *
 * `?finding=F9`, which is the address every other tab links a finding by. The page also
 * reads `#F9`, the older form the Solution page wrote and `…/code-review#F9` still carries
 * through its redirect, so a link already held keeps working. `findingAsked` reads both.
 */
export function findingPath(reviewId: number, key: string): string {
  return `${tabPath(reviewId, 'findings')}?finding=${encodeURIComponent(key)}`
}

/**
 * **Where one reply is: the Replies tab with that finding's reply selected.** DEV-1330.
 *
 * The same `?finding=F3` the Findings tab reads, read by the same [`findingAsked`], so one
 * address shape names a finding on either tab. The header's *Answer F3* goes here.
 */
export function replyPath(reviewId: number, key: string): string {
  return `${tabPath(reviewId, 'replies')}?finding=${encodeURIComponent(key)}`
}

/**
 * The finding an address asks for, as its `seq`: `?finding=F9` first, then `#F9`, else null.
 *
 * A value that does not name a finding at all is null, not an error: a stale or mistyped
 * link lands on the list as it opens.
 */
export function findingAsked(query: LocationQuery, hash: string): number | null {
  const raw = query.finding
  const value = Array.isArray(raw) ? raw[0] : raw
  if (typeof value === 'string') {
    const seq = seqOfKey(value)
    if (seq != null) return seq
  }
  return hash.startsWith('#') ? seqOfKey(hash.slice(1)) : null
}

/** `F9` read back as 9; anything else is null. */
function seqOfKey(key: string): number | null {
  const found = /^F([0-9]+)$/.exec(key)
  if (!found) return null
  const seq = Number(found[1])
  return Number.isSafeInteger(seq) && seq > 0 ? seq : null
}

/**
 * **How long the developer has been waiting on now**, or `null` when the record cannot say.
 *
 * The open wait, not the total: `timings.waiting_on_you_seconds` sums the waits that have
 * *ended* — the contract says "a wait still going has no length" — so drawing it beside
 * *Draft ready* would say "2 h waiting on you" over a draft ready for five days. Found by
 * the self-review of #89.
 *
 * Only *Draft ready* has a start the record holds, `timings.draft_ready_at`. A brief waiting
 * to be confirmed and a reply waiting for an answer have none, so they draw no time rather
 * than a guessed one — `docs/design.md`: "A time the record does not hold is left out".
 */
export function openWait(
  state: ReviewState,
  timings: Pick<ReviewTimings, 'draft_ready_at'> | null | undefined,
  now: Date = new Date(),
): string | null {
  if (state !== 'draft_ready' || !timings?.draft_ready_at) return null
  const since = Date.parse(timings.draft_ready_at)
  if (Number.isNaN(since)) return null
  return durationLabel(Math.max(0, Math.floor((now.getTime() - since) / 1000)))
}

/**
 * **The replies waiting on the developer, in two readings.** `answer` is the ones the record
 * would take an answer on here (`answerableReplies`); `read` is every one waiting
 * (`repliesToAnswer`, the tab's count). A bare list means both.
 */
export interface RepliesWaiting {
  answer: readonly string[]
  read: readonly string[]
}

/** The one next action the header draws, top right. */
export interface PrimaryAction {
  /** The words on it, naming what it acts on. Never "Continue". */
  label: string
  /** The tab that holds what it acts on. */
  to: string
  /**
   * What happens after it is pressed, for an action whose effect is not the tab it opens.
   * Only the sign-off has one: the Draft tab draws it under the act (DEV-1329).
   */
  note?: string
  /** One line right under the button, on the tab where it is pressed. The sign-off's only. */
  under?: string
}

/**
 * **What a tab hands the header so the header's action is the act, not a link to it.**
 * DEV-1329: the Draft tab's sign-off. `offered: false` draws no action; `disabled` is every
 * gate the page's old button had.
 */
export interface ActOnTab {
  press: () => void
  disabled: boolean
  working: boolean
  offered: boolean
  /** It would be offered, but this Mac may not sign off. The header says so in its place. */
  refused?: boolean
  /** The id of the sentence saying why it is disabled, when the page draws one. */
  describedBy?: string | null
}

/** Which round the review is, and the commit it read, for the sign-off's words. */
export interface ReadAt {
  round: number
  head: string | null
  /** A review of the developer's own pull request, which needs no sign-off (DEV-2124). */
  selfReview?: boolean
}

/**
 * **The sign-off's label and note, by round.** DEV-1329, S05 and S16.
 *
 * Round 1 is *Sign off and post*; a later round names itself, *Sign off round 2 and post*,
 * because what posts is that round's review over the one already on the pull request.
 *
 * **The note says what the record does, not what S16 paraphrases.** A signed-off draft
 * whose head moves is no longer signed off (DEV-962, `withdrawnLine`), so the commit the
 * round read is the one named. A round with no head recorded leaves the clause out rather
 * than naming nothing.
 *
 * **`under` stands under the button** (DEV-2072). An agent can post an approved draft with the
 * tool `review_post`, and the sign-off is the only go-ahead it needs, so the press has to say
 * so where it is made and not only in the note further down.
 */
function signOff(read: ReadAt | undefined): { label: string, note: string, under: string } {
  const later = read != null && read.round > 1
  const label = later ? `Sign off round ${read.round} and post` : 'Sign off and post'
  const what = later ? `round ${read.round}` : 'it'
  const posts = `An agent posts ${what} under your name, with no bot banner, and does not ask you again.`
  const commit = shortCommit(read?.head ?? null)
  const note = commit
    ? `${posts} If the head moves past ${commit} before it is posted, the sign-off is withdrawn and nothing posts.`
    : posts
  if (read?.selfReview) {
    return {
      label,
      note: `This is your own pull request. An agent may post ${what} as a comment without your sign-off, once a session reports that the linter passed on this text and commit. Somebody else still has to approve the pull request.`,
      under: 'A self-review needs no sign-off once a session reports that the linter passed.',
    }
  }
  return { label, note, under: `An agent may post ${what} as soon as you sign off.` }
}

/**
 * **The one next action, or `null` for a review with nothing for the developer to do.**
 *
 * `docs/design.md`: "One next action, top right, naming what it acts on… A review with
 * nothing for the developer to do has no primary action." Only the three states that wait
 * on the developer have one:
 *
 * | State | Action | Tab |
 * |---|---|---|
 * | Brief ready | Confirm the brief | Understanding, where the brief's card is |
 * | Draft ready | Sign off and post | Draft, where the sign-off is |
 * | Replies in, with a reply the record would take an answer on | Answer F3, or Answer 2 replies | F3's reply on Replies, or Replies |
 * | Replies in, with replies waiting that no answer here would be taken on | Read F3's reply, or Read 2 replies | the same |
 *
 * Every other state is nothing for the developer to do, so no action: a session working
 * or awaited (*Being written*, *Waiting for an agent*), a review posted and quiet, and the
 * ways off the desk (*Merged*, *Closed*, *Dismissed*, *Out of play*, *Superseded* — a round a
 * later one replaced, whose work is the later round's).
 *
 * **A reply is answered on Replies.** *Answer F3* goes to F3's reply there, `?finding=F3`
 * (DEV-1330, [`replyPath`]); more than one goes to the tab, which lists them. Not to F3 on
 * Findings: a reply comes in on a posted review, and Findings refuses every decision on one. DEV-1329 moves the Draft page's sign-off binding into the draft-ready
 * action; both repoint what this answers rather than adding a second place that chooses an
 * action.
 *
 * `toAnswer` is the replies waiting, as [`RepliesWaiting`] — the keys the record would take
 * an answer on (`answerableReplies`) and every key waiting (`repliesToAnswer`) — passed in so
 * this stays a function of values. A bare list means both. `read` is the round and its head, which the sign-off's label and note
 * are worded from (`signOff`); without it the action reads as round 1's with no commit.
 */
export function primaryAction(
  reviewId: number,
  state: ReviewState,
  toAnswer: readonly string[] | RepliesWaiting,
  read?: ReadAt,
): PrimaryAction | null {
  switch (state) {
    case 'brief_ready':
      return { label: 'Confirm the brief', to: tabPath(reviewId, 'understanding') }
    case 'draft_ready':
      return { ...signOff(read), to: tabPath(reviewId, 'draft') }
    case 'replies_in': {
      /*
       * **Answer where the answer would be taken; otherwise read what came back.** DEV-1330
       * self-review, Should 3, ruled by the coordinator: a review marked waiting on you has a
       * next act. A reply arrives on a posted round, which takes no decision, so there the act
       * is reading it — *Answer* is kept for the case where R/A/W would really be taken.
       */
      const { answer, read } = Array.isArray(toAnswer)
        ? { answer: toAnswer as readonly string[], read: toAnswer as readonly string[] }
        : toAnswer as RepliesWaiting
      if (answer.length > 0) {
        return answer.length === 1
          ? { label: `Answer ${answer[0]}`, to: replyPath(reviewId, answer[0]!) }
          : { label: `Answer ${answer.length} replies`, to: tabPath(reviewId, 'replies') }
      }
      if (read.length > 0) {
        return read.length === 1
          ? { label: `Read ${read[0]}’s reply`, to: replyPath(reviewId, read[0]!) }
          : { label: `Read ${read.length} replies`, to: tabPath(reviewId, 'replies') }
      }
      return null
    }
    default:
      return null
  }
}

/**
 * Whether the action above leads to something that needs the right to sign off -- DEV-2056. All
 * do but reading a reply. A Mac without the right is shown the reason in its place.
 */
export function leadsToASignOff(state: ReviewState, waiting: RepliesWaiting): boolean {
  return state === 'brief_ready' || state === 'draft_ready'
    || (state === 'replies_in' && waiting.answer.length > 0)
}

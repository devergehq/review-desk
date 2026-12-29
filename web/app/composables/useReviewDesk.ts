/*
 * The data layer. Every screen reads and writes the desk through this composable and
 * through nothing else.
 *
 * The reads mirror the ones the API offers — one GET per screen, so no screen joins
 * anything:
 *
 *   inbox()          GET /inbox
 *   reviews(repo)    GET /reviews?repo=
 *   review(id)       GET /reviews/{id}
 *   heldReview(id)   GET /reviews/{id}, held by id for the list's preview, with readAhead
 *   draft(id)        GET /reviews/{id}/draft
 *   rules(repo)      GET /rules?repo=
 *   repos()          GET /repos
 *
 * and the writes mirror its sixteen writes, one function each. Which records they reach
 * — the Rust server, or invented ones in memory — is `app/data/source.ts`'s decision, and
 * nothing above this file can tell.
 *
 * ## Reads are resources, not values
 *
 * A read over HTTP has three states a fixture never had: it is in flight, it failed, or it
 * answered. So a read hands back a [`DeskResource`] rather than a value, and a screen
 * renders it through `<DeskState>` — which is what put loading, "nothing here yet", and
 * "the server is not answering, retry" on all five screens from one place rather than five.
 *
 * ## A write refreshes what is on screen, and the screen does not ask it to
 *
 * Every resource registers itself while it is alive, and a write that succeeds refreshes
 * all of them. That is one GET per open screen — the contract's own shape — and it is why
 * no page carries a line of "now reload the thing I just changed", which is the kind of
 * boilerplate that gets forgotten on the one path nobody clicked.
 *
 * ## Nothing is posted to GitHub from here
 *
 * The developer approves a draft and the review session posts it — that is the whole point
 * of the preview.
 */

import {
  computed,
  effectScope,
  isRef,
  onScopeDispose,
  ref,
  shallowReactive,
  shallowRef,
  watch,
  type ComputedRef,
  type EffectScope,
  type Ref,
} from 'vue'

import type { DeskBackend, DraftEditToRecord } from '~/data/backend'

import { evidenceFileUrl } from '~/data/api'
import { asDeskError } from '~/data/fault'
import { chooseSource, loadBackend, sampleWanted, type DeskSourceName } from '~/data/source'
import { detectEdits, findingsInBody, savedLine } from '~/utils/draft'
import { count, mayHaveBeenMade, startedReviewLine } from '~/utils/format'
import type {
  Brief,
  DecideFindingRequest,
  AddFindingRequest,
  SuggestionAnswer,
  ReviewsShown,
  FindingDecision,
  DeskError,
  Disposition,
  DraftDetail,
  DraftHistory,
  EvidenceRun,
  DuplicateRoundsPage,
  Finding,
  FindingDecisionMade,
  FoldedRound,
  Inbox,
  MessageAbout,
  NitTicket,
  RepoName,
  RepoSummary,
  Review,
  ReviewDetail,
  ReviewEvent,
  ShownDraft,
  ReviewList,
  ReviewSession,
  WhosePullRequest,
  MessageList,
  ReviewLayerName,
  Rule,
  RuleStage,
  RulesPage,
  TicketedAndApproved,
} from '~/types/desk'

/** The repository filter's value that means every repository. */
export const ALL_REPOSITORIES = 'all'

/** A disposition in a sentence about what just happened to a finding. */
const DISPOSITIONS: Record<Disposition, string> = {
  in_draft: 'in the draft',
  held_back: 'held back for a ticket',
  suppressed: 'suppressed',
}

/**
 * What each decision came to, in the developer's own terms.
 *
 * Keyed by `FindingDecision` rather than written as a chain of ternaries, for the reason
 * `DISPOSITIONS` above and `VERBS` in `utils/format.ts` are: a ninth decision added to the
 * contract is then a type error here instead of a decision the screen has no word for.
 *
 * Each sentence says what the *record* now holds, not what the button said — "is in the
 * review again" rather than "raised again" — because the notice is read after the fact.
 */
const DECIDED: Record<FindingDecision, string> = {
  keep: 'stays in the review, and its comment posts on its line.',
  cut: 'will not be posted. It stays on the record, set aside by you.',
  regrade: 'will be posted at the severity you chose.',
  rewrite: 'will be posted in your words. The session’s own are kept beside them.',
  to_ticket: 'has left the review for the ticket.',
  raise_again: 'is in the review again, as still open this round.',
  accept_reason: 'is closed: you accepted the author’s reason, and the reason is recorded.',
  withdraw: 'is withdrawn. The record says you withdrew it, not that it was wrong.',
}

/* --------------------------- The records behind it --------------------------- */

/**
 * The backend, resolved once for the whole page.
 *
 * A promise rather than a value, because sample mode is reached by a dynamic import and so
 * cannot be had synchronously. Shared, so five screens do not each load it.
 */
let backend: Promise<DeskBackend> | null = null

function records(): Promise<DeskBackend> {
  backend ??= loadBackend()
  return backend
}

/* ------------------------------- Resources ---------------------------------- */

/** A read, with the three states a read has. */
export interface DeskResource<T> {
  /** What the server answered, or `null` while that is not known. */
  data: Ref<T | null>
  /** Whether a read is in flight. */
  pending: Ref<boolean>
  /** Why the last read failed, or `null`. */
  error: Ref<DeskError | null>
  /** Whether a read has ever finished, which is what tells a first load from a refresh. */
  loaded: Ref<boolean>
  /** Read it again. Behind the retry on an error, and run after every successful write. */
  refresh: () => Promise<void>
}

/** Counts the reads and the changes without a known outcome, to tell which began first. */
let clock = 0

/**
 * Every live resource, so that a write can refresh what is on screen.
 *
 * The refresh functions themselves rather than the resources, each with when its last read
 * began that the record answered. Nothing here needs what they read.
 */
const live = new Map<() => Promise<void>, () => number>()

/** Whether a failed read was still an answer from the record: what was asked for is not there. */
function answeredByTheRecord(error: DeskError): boolean {
  return error.code === 'not_found'
}

/**
 * The resources that a write reads again but does not wait for (DEV-2124).
 *
 * **For an answer that is GitHub's and that no write here changes.** A write's control stays busy
 * until its refresh is done, and GitHub may take 15 seconds or not answer at all.
 */
const aside: typeof live = new Map()

/** Refresh every resource a screen is currently showing, and wait for the record's own. */
async function refreshEverything(): Promise<void> {
  for (const refresh of aside.keys()) void refresh()
  await Promise.all([...live.keys()].map(refresh => refresh()))
}

/**
 * Resources more than one component on a page wants, and the count of who still wants them.
 *
 * **One read, however many ask for it.** The layout used to read the inbox to know which
 * review to link "Reviews" at while the queue read it to draw itself, so the queue issued
 * `GET /inbox` twice on load and twice more after every write, for one document that is
 * the same both times. DEV-930 pointed that item at `/reviews` and deleted the layout's
 * read, so **the double read this was written for is gone** — recorded here rather than
 * left as a reason a reader would check and not find. What it still buys is the other
 * half of the argument, which has no second reader to depend on: two resources over one
 * document can answer differently for as long as one of them is in flight.
 *
 * Counted rather than kept forever: the last component to go takes the resource with it, so
 * a long-lived page does not hold a refresher nothing is watching.
 */
const shared = new Map<string, { resource: DeskResource<unknown>, scope: EffectScope, wanted: number }>()

/**
 * One read, as a resource.
 *
 * It loads immediately. `keep` is what the resource shows while a *refresh* is in flight:
 * the previous answer, so a write does not blank the screen it just changed. A first load
 * has nothing to keep, which is the state `<DeskState>` draws as loading.
 */
function resource<T>(
  read: (from: DeskBackend) => Promise<T>,
  among = live,
): DeskResource<T> {
  const data = shallowRef<T | null>(null)
  const pending = ref(false)
  const error = ref<DeskError | null>(null)
  const loaded = ref(false)

  /*
   * Only the newest read may write the result. Without this, a slow first read answering
   * after a fast refresh would overwrite the newer answer with the older one — which on
   * this app would show a draft the developer had just edited as it was before the edit.
   */
  let generation = 0
  let readAt = 0

  async function refresh(): Promise<void> {
    const mine = ++generation
    const began = ++clock
    pending.value = true
    try {
      const answer = await read(await records())
      if (mine !== generation) return
      data.value = answer
      error.value = null
      loaded.value = true
      readAt = began
    }
    catch (thrown) {
      if (mine !== generation) return
      error.value = asDeskError(thrown)
      if (answeredByTheRecord(error.value)) readAt = began
      /*
       * The last good answer is kept rather than cleared. A server that stops while a page
       * is open should show a message over what the developer was reading, not an empty
       * page — and `<DeskState>` does exactly that when there is data and an error.
       */
      loaded.value = true
    }
    finally {
      if (mine === generation) pending.value = false
    }
  }

  among.set(refresh, () => readAt)
  onScopeDispose(() => {
    among.delete(refresh)
  })

  void refresh()
  return { data, pending, error, loaded, refresh }
}

/** What a write answers: a sentence for the screen, or the refusal to show. */
export type WriteResult
  = | { ok: true, message: string }
    | { ok: false, error: DeskError }

/** How many changes were refused because this Mac may not sign off. The sign-in plugin asks then. */
export const signOffsRefused = ref(0)

/** A change whose outcome is not known, with what the page said about it. */
interface NotKnown {
  at: number
  error: DeskError
  /** The shared read that shows whether it was made. Without one, all that is on screen. */
  shownBy: string | null
}

/**
 * **Changes whose outcome is not known.** The record may hold them already, and sending one again
 * can record it twice. A second answer would also take the first sentence away while it still
 * holds. So the same change is not sent again before the page has read the record since: a read
 * that was only tried does not count.
 */
const notKnown = new Map<string, NotKnown>()

/** What was said about this change, while the page has not read the record since. */
function stillNotKnown(change: string): DeskError | null {
  const first = notKnown.get(change)
  if (!first) return null
  const one = first.shownBy == null ? null : shared.get(first.shownBy)
  const reads = one ? [live.get(one.resource.refresh)!] : [...live.values()]
  if (reads.length === 0 || reads.some(readAt => readAt() < first.at)) return first.error
  notKnown.delete(change)
  return null
}

/** What differs from the plain write. */
interface WriteOptions {
  /**
   * Whether to read every open screen again afterwards. True for every write but one.
   *
   * **The exception is the write whose subject is gone when it returns.** A refresh after
   * a delete re-reads `GET /reviews/{id}` for the review that has just been removed, and
   * the screen that asked for it is still mounted — so it draws "no review with id N. It
   * may have been opened on another database" over the page, for the half-second before
   * the navigation. The caller leaves for the Reviews list instead, which reads on mount,
   * so nothing is left stale by not refreshing here.
   */
  refresh?: boolean
  /** The refusals after which the screen is read again before the page says anything. */
  readAgainAfter?: (error: DeskError) => boolean
  /** See `NotKnown`. */
  shownBy?: string
}

/**
 * Run a write, then refresh what is on screen.
 *
 * The refresh is deliberately part of the write rather than of the screen. `PUT …/draft`
 * re-runs the review lint and `PATCH …/findings/{seq}` changes the held-back list the
 * draft screen shows, so the answer to "what does the record say now" is a read, not the
 * write's return value — and a screen that patched its own copy would drift from the
 * record it is a preview of.
 */
async function write<T>(
  /**
   * What is being changed, the same for a second press of the same form. Without the words
   * typed, except where each text is a change of its own.
   */
  change: string,
  act: (to: DeskBackend) => Promise<T>,
  said: (made: T) => string,
  { refresh = true, readAgainAfter = () => false, shownBy }: WriteOptions = {},
): Promise<WriteResult> {
  const first = stillNotKnown(change)
  if (first) {
    void refreshEverything()
    return { ok: false, error: first }
  }

  let made: T
  try {
    made = await act(await records())
  }
  catch (thrown) {
    const error = asDeskError(thrown)
    if (error.code === 'no_sign_off_right') signOffsRefused.value += 1
    const unknown = mayHaveBeenMade(error)
    if (unknown) notKnown.set(change, { at: ++clock, error, shownBy: shownBy ?? null })
    if (readAgainAfter(error)) await refreshEverything()
    /* Not waited for: the page says at once that it does not know. */
    else if (unknown) void refreshEverything()
    return { ok: false, error }
  }

  if (refresh) await refreshEverything()
  return { ok: true, message: said(made) }
}

/**
 * A sign-off: a write held to what the page showed — DEV-1346.
 *
 * **A `changed_since_shown` refusal reads the record again and says so in the page's own
 * words.** The server wrote nothing; what the developer was looking at is no longer what
 * the record holds, so the screen is read again — which shows them the change — and the
 * notice says why their click did nothing. Their next click is on what they now see.
 */
async function signOff<T>(
  change: string,
  subject: 'draft' | 'brief',
  act: (to: DeskBackend) => Promise<T>,
  said: (made: T) => string,
): Promise<WriteResult> {
  const changed = (error: DeskError) => error.code === 'changed_since_shown'
  const result = await write(change, act, said, { readAgainAfter: changed })
  if (result.ok || !changed(result.error)) return result

  return {
    ok: false,
    error: {
      ...result.error,
      message: `The ${subject} changed while you were reading it · review the change.`,
    },
  }
}

/**
 * One sentence, left for the next screen to say.
 *
 * **For an act whose own screen does not survive it.** Deleting a review takes the
 * developer to the Reviews list, and the sentence about what went — the only
 * acknowledgement an irreversible act gets — belongs where they land rather than on a
 * page that is unmounting. Taken once: a reload or a second visit says nothing, because
 * it is a receipt and not a state.
 */
let handedOver: string | null = null

/** Leave a sentence for the next screen. */
export function handOver(said: string): void {
  handedOver = said
}

/** Take the sentence the last screen left, if there is one. */
export function takeHandOver(): string | null {
  const said = handedOver
  handedOver = null
  return said
}

/**
 * Drop a sentence nobody came to read.
 *
 * **Because it is module state and the screen that consumes it may never be reached.** A
 * delete navigates to the Reviews list, which takes it — but a test that deletes and then
 * mounts something else, or a switch to the invented records, would leave it armed and
 * the next Reviews list would say a review from a database it is no longer reading had
 * been deleted. Called wherever the records change underneath it.
 */
function forgetHandOver(): void {
  handedOver = null
}

/* ------------------------------ The composable ------------------------------- */

export function useReviewDesk() {
  /*
   * Answered without awaiting the backend, because the "Sample data" marker is in the
   * header on every screen and a marker that appeared a frame late would be one nobody
   * could rely on.
   */
  const isSampleData = computed(() => sampleWanted())

  /**
   * Whether invented records are an option at all.
   *
   * A compile-time constant, so it is `false` in a built dashboard and the control that
   * reads it never renders — there would be nothing to switch to, because the fixtures are
   * not in the bundle. Exposed from here rather than read in a component, so that no
   * screen knows which records it is showing: a screen that branched on it would behave
   * differently on fixtures than on the record, which is the one thing sample mode must
   * not do.
   */
  const sampleAvailable = computed(() => import.meta.env.DEV)

  /**
   * Read the invented records instead, and reload so every screen does.
   *
   * Offered on the screen that says the server is not answering, which is the moment it is
   * worth anything: a developer who has not started the binary can still see what they
   * were working on.
   */
  function useSampleRecords(): void {
    chooseSource('sample')
    backend = null
    forgetHandOver()
    try {
      window.location.reload()
    }
    catch {
      /* No window. Nothing to reload, and the choice holds for whatever comes next. */
    }
  }

  /* ------------------------------- The reads ------------------------------- */

  /**
   * `GET /inbox` — the five waiting groups, the reviews in progress, the posted reviews
   * waiting on their author, and the week's figures.
   */
  function inbox(): DeskResource<Inbox> {
    return sharing('inbox', () => resource(from => from.getInbox()))
  }

  /**
   * `GET /reviews?repo=` — every review, newest first, or one repository's.
   *
   * The filter is reactive, the way `rules` is and for the same reason: changing the
   * picker is a new read rather than a filter over a list the dashboard already holds, so
   * the picker cannot come to disagree with the server about what "this repository" means.
   */
  function reviews(
    repo: Ref<string> | ComputedRef<string>,
    show?: Ref<ReviewsShown> | ComputedRef<ReviewsShown>,
  ): DeskResource<ReviewList> {
    /*
     * Both filters are watched as one, because `following` takes one value: a page with
     * two pickers over one read has to re-read when either moves, and two resources over
     * the one document can answer differently while one of them is in flight — which is
     * the argument `shared` above makes for the Inbox.
     */
    const asked = computed(() => ({
      repo: repo.value,
      show: show?.value ?? ('in_play' as ReviewsShown),
    }))
    return following(asked, (from, value) =>
      from.listReviews(
        value.repo === ALL_REPOSITORIES ? null : (value.repo as RepoName),
        value.show,
      ))
  }

  /**
   * `GET /reviews?show=finished` across every repository — the one fixed read the shell
   * makes, **shared** the way `inbox()` is.
   *
   * The sidebar's *Done this week* and the review header's state word both group the inbox
   * with this list (`sidebarGroups`), so they must group the same answer. Through `reviews()`
   * each caller built its own resource and read it on its own — two requests on every review
   * page, and two answers that could differ while one was in flight (DEV-1324's round-2
   * self-review). A fixed key rather than a reactive one: no caller has a picker. The Pull
   * requests list's *Done* tab is the third reader (DEV-1325), the sidebar's group drawn as a
   * tab, so it groups the same answer too.
   */
  function finishedReviews(): DeskResource<ReviewList> {
    return sharing('reviews:all:finished', () =>
      resource(from => from.listReviews(null, 'finished')))
  }

  /**
   * `GET /duplicate-rounds` — the one-off tidy's proposal, per pull request.
   *
   * **The seventh read, and the only one that is not a screen's.** It follows the Reviews
   * page's own repository picker, so the tidy answers about the repository the developer is
   * looking at, and it decides nothing: the two acts it proposes are `foldRound` below and
   * `dismissReview`, both the developer's.
   */
  function duplicateRounds(
    repo: Ref<string> | ComputedRef<string>,
  ): DeskResource<DuplicateRoundsPage> {
    return following(repo, (from, value) =>
      from.listDuplicateRounds(value === ALL_REPOSITORIES ? null : (value as RepoName)))
  }

  /** `GET /reviews/{id}` — one review whole, as the One review screen shows it. */
  function review(id: number | Ref<number> | ComputedRef<number>): DeskResource<ReviewDetail> {
    return following(id, (from, value) => from.getReview(value))
  }

  /**
   * `GET /reviews/{id}`, **held** — the list's preview, which moves from review to review as
   * fast as the pointer does (DEV-1374).
   *
   * Unlike `review`, it reads nothing by itself: the preview asks with `refresh` once the
   * pointer rests, so a sweep down the list is not a read per row. What it draws meanwhile is
   * what is held for the review now asked for — and `null`, never the last review's answer,
   * when nothing is. A write refreshes it like any other read on screen.
   */
  function heldReview(id: Ref<number | null> | ComputedRef<number | null>): HeldReview {
    /*
     * **The preview's own read joins one already in flight** — a read ahead of the same
     * review, say, which on arrival is the selected row's (self-review round 1). Only a write
     * forces a fresh one, because a read that started before the write may answer with the
     * review as it was.
     */
    const refresh = async () => {
      if (id.value != null) await readHeld(id.value)
    }
    const afterWrite = async () => {
      if (id.value != null) await readHeld(id.value, { fresh: true })
    }
    live.set(afterWrite, () => (id.value == null ? clock + 1 : heldReadAt.get(id.value) ?? 0))
    onScopeDispose(() => {
      live.delete(afterWrite)
    })
    return {
      data: computed(() => (id.value == null ? null : heldReviews.get(id.value) ?? null)),
      error: computed(() => {
        if (id.value == null || heldReviews.has(id.value)) return null
        return heldFailures.get(id.value) ?? null
      }),
      refresh,
    }
  }

  /**
   * Read these reviews ahead, three at a time, skipping any already held or in flight.
   *
   * It replaces whatever was queued: the list asks again whenever its rows or its selection
   * change, and the rows of a tab left behind are not worth reading any more. An empty list
   * stops it.
   */
  function readAhead(ids: number[]): void {
    aheadQueue = ids.filter(id => !heldReviews.has(id))
    pumpAhead()
  }

  /** `GET /reviews/{id}/draft` — the draft body, its checks, the edits and the nits. */
  function draft(id: number | Ref<number> | ComputedRef<number>): DeskResource<DraftDetail> {
    return following(id, (from, value) => from.getDraft(value))
  }

  /** `GET /reviews/{id}/draft/versions` — what the draft was before (DEV-1776). */
  function draftVersions(id: number | Ref<number> | ComputedRef<number>): DeskResource<DraftHistory> {
    return following(id, (from, value) => from.getDraftVersions(value))
  }

  /**
   * `GET /reviews/{id}/evidence/{run}` — the run a review is drawn with, its document whole
   * (DEV-1551). `at` is the review and the run together, from `getReview.evidence`; while it
   * is null — no run, or the review not read yet — nothing is asked and `data` stays null.
   */
  /**
   * **Where one of a run's files is read from**: the server's file route, which answers only
   * for a path the document names. Null in sample mode, where no run is on this machine, so a
   * thumbnail draws its caption in place of a picture that would only 404.
   */
  function evidenceFile(reviewId: number, run: number, path: string | null | undefined): string | null {
    if (!path || isSampleData.value) return null
    return evidenceFileUrl(reviewId, run, path)
  }

  function evidenceRun(
    at: ComputedRef<{ reviewId: number, run: number } | null>,
  ): DeskResource<EvidenceRun | null> {
    return following(at, (from, value) => (value ? from.getEvidenceRun(value.reviewId, value.run) : Promise.resolve(null)))
  }

  /**
   * `GET /reviews/{id}/session` — what the review's Allele session is doing.
   *
   * **Shared**, because the strip under the trail and the draft page's posting watch both
   * want it, and two reads of it a second apart could disagree. Not refreshed by anything
   * here except a write: the strip asks it again on its own timer while it is visible.
   */
  function session(id: number): DeskResource<ReviewSession> {
    return sharing(`session:${id}`, () => resource(from => from.getReviewSession(id)))
  }

  /**
   * `GET /reviews/{id}/whose` — whether this is a self-review (DEV-2124).
   *
   * **Shared**, because the header says it on every tab and the draft page offers less for one.
   */
  function whose(id: number): DeskResource<WhosePullRequest> {
    return sharing(`whose:${id}`, () => resource(from => from.getWhosePullRequest(id), aside))
  }

  /**
   * `GET /reviews/{id}/messages` — the review's conversation with its session.
   *
   * Shared for the reason `session` is: the conversation fold asks it again on a timer,
   * and a second reader of it should see the same answer.
   */
  function messages(id: number): DeskResource<MessageList> {
    return sharing(`messages:${id}`, () => resource(from => from.listMessages(id)))
  }

  /** `GET /repos` — the repository picker's options. */
  function repos(): DeskResource<RepoSummary[]> {
    return resource(from => from.listRepos())
  }

  /**
   * `GET /rules?repo=` — the Rules screen, for one repository or all of them.
   *
   * The filter is reactive, so changing the picker is a new read rather than a filter over
   * a list the dashboard already holds. That is the contract's shape — the server decides
   * which rules are in scope, including every global one — and it is why the picker cannot
   * disagree with the server about what "this repository" means.
   */
  function rules(repo: Ref<string> | ComputedRef<string>): DeskResource<RulesPage> {
    return following(repo, (from, value) =>
      from.listRules(value === ALL_REPOSITORIES ? null : (value as RepoName)))
  }

  /* ------------------------------- The writes ------------------------------ */

  /**
   * `POST /reviews` — the developer pastes a link and nothing else.
   *
   * The request carries only `pr_url`: the screen has no head commit to give, and the
   * server resolves the head, the title and the changed-line count by reading the pull
   * request before it creates anything. That read is a read — nothing here writes to
   * GitHub — but it can fail on a machine where `gh` is missing or logged out, and the
   * screen has to tell that apart from a link it refused. One is the developer's
   * environment; the other is their typing.
   */
  async function startReview(link: string): Promise<WriteResult> {
    const trimmed = link.trim()
    if (trimmed.length === 0) {
      return {
        ok: false,
        error: {
          code: 'bad_request',
          message: 'Paste a pull request link first.',
          field: 'pr_url',
          expected: 'a GitHub pull request link',
          status: null,
        },
      }
    }

    return write(
      `start ${trimmed}`,
      to => to.startReview(trimmed),
      // Both answers this can have are one function, in `utils/format.ts`, where the
      // dismissed one can be read in a test: `POST /reviews` hands back the review
      // already on the record, and that review may be one the developer dismissed.
      (review: Review) => startedReviewLine(review),
    )
  }

  /**
   * `POST /reviews/{id}/dismiss` — the developer takes a review out of play.
   *
   * **The reason is checked here as well as at the API**, and that is not a second
   * opinion: the API's refusal is what makes the rule real, and this is what spares the
   * developer a round trip to be told what the form could have told them. The wording is
   * the API's own, so the two cannot say different things about the same blank box.
   */
  async function dismissReview(id: number, reason: string): Promise<WriteResult> {
    const said = reason.trim()
    if (said.length === 0) {
      return {
        ok: false,
        error: {
          code: 'invalid_value',
          message: 'Say why first. A review dismissed with no reason is one nobody can '
            + 'say why they hid.',
          field: 'reason',
          expected: 'why this review is being dismissed',
          status: null,
        },
      }
    }

    return write(
      `dismiss ${id}`,
      to => to.dismissReview(id, said),
      // Short, because the page it is read on says what a dismissal means twice over:
      // once under the trail and once in the card this notice appears in. What the
      // notice has to add is that it happened.
      (review: Review) => `${review.repo}#${review.pr} is dismissed.`,
    )
  }

  /** `POST /reviews/{id}/restore` — bring a dismissed review back. */
  async function restoreReview(id: number): Promise<WriteResult> {
    return write(
      `dismiss ${id}`,
      to => to.restoreReview(id),
      (review: Review) =>
        `${review.repo}#${review.pr} is back in the queue, exactly as it was.`,
    )
  }

  /**
   * `POST /reviews/{id}/release` — free a review that a dispatcher took.
   *
   * A refusal reads the page again: the only one there is means that somebody else has the
   * review now, or nobody, and the developer should see which.
   */
  async function releaseReview(id: number, takingId: number): Promise<WriteResult> {
    return write(
      `release ${id}`,
      to => to.releaseReview(id, takingId),
      () => 'Released. Any dispatcher can take this review now.',
      { readAgainAfter: () => true },
    )
  }

  /**
   * `DELETE /reviews/{id}` — remove a review that never got past being requested.
   *
   * **Nothing is checked here.** The store decides whether a review has been started and
   * says what it holds when it has, and a second judgement in the page is how a button
   * comes to be offered for a review the API refuses. What the page does with the answer
   * is hide the button when the review holds anything — which is a different thing from
   * deciding the refusal.
   */
  async function deleteReview(id: number): Promise<WriteResult> {
    const result = await write(
      `delete ${id}`,
      to => to.deleteReview(id),
      (review: Review) =>
        `Review ${review.id} — ${review.repo}#${review.pr} — is deleted. It held no `
        + 'brief, no findings and no draft, and nothing of it is left.',
      {
        /*
         * **No refresh**: the review this page is reading is the one that has just gone, so
         * reading it again answers 404 and draws "not on the desk" over the page for as
         * long as it takes to leave it. The caller leaves for the Reviews list, which reads
         * on mount.
         */
        refresh: false,
        /*
         * **A refusal does read again**, and it is the one write where that matters. The
         * card hides the delete by reading the review's own four facts, so the only way to
         * be refused is for one of them to have changed since the page read it — a finding
         * written between the read and the `DELETE`. Without this the refusal is drawn
         * directly under "This review never started. No brief, no findings, no draft", with
         * the button still offered, until the developer reloads.
         */
        readAgainAfter: () => true,
      },
    )

    /* Gone from the record, so gone from what the list's preview holds. */
    if (result.ok) heldReviews.delete(id)
    return result
  }

  /**
   * `POST /reviews/{id}/fold` — fold an extra unposted round into the newest one.
   *
   * **Nothing is judged here**, which is `deleteReview`'s rule above and for the same
   * reason: the store decides whether a round may be folded and says what it holds when it
   * may not, and a second judgement in the page is how a button comes to be offered for a
   * round the API refuses. The screen offers the fold only where the proposal says `fold`,
   * which is a different thing from deciding the refusal.
   *
   * **It refreshes**, unlike a delete: the page that asked is the tidy, the proposal it is
   * drawn from has just changed, and the round that went is not the page's own subject.
   */
  async function foldRound(id: number): Promise<WriteResult> {
    return write(
      `fold ${id}`,
      to => to.foldRound(id),
      (folded: FoldedRound) =>
        `Round ${folded.folded.round} is folded into round ${folded.into.round}. Its head `
        + `commit is on round ${folded.into.round}'s record, and the empty round has gone.`,
    )
  }

  /** `POST /reviews/{id}/brief/confirm` — layer 2, and the gate on everything after it. */
  async function confirmBrief(id: number, shownBriefSha256: string): Promise<WriteResult> {
    return signOff(
      `brief ${id}`,
      'brief',
      to => to.confirmBrief(id, shownBriefSha256),
      (brief: Brief) =>
        brief.confirmed
          ? 'Problem confirmed. The draft is yours to sign off.'
          : 'The brief was not confirmed.',
    )
  }

  /**
   * `PATCH /reviews/{id}/findings/{seq}` — move a finding between the draft, held back and
   * suppressed. A finding is never deleted; the reason is what a later rule cites.
   */
  async function setFindingDisposition(
    reviewId: number,
    seq: number,
    disposition: Disposition,
    reason: string,
  ): Promise<WriteResult> {
    return write(
      `finding ${reviewId} ${seq}`,
      to =>
        to.setFindingDisposition(
          reviewId,
          seq,
          disposition,
          reason.trim().length === 0 ? null : reason.trim(),
        ),
      (finding: Finding) => `${finding.key} is now ${DISPOSITIONS[finding.disposition]}.`,
    )
  }

  /**
   * `POST /reviews/{id}/findings/{seq}/decide` — the developer's decision on one finding.
   *
   * **The whole request is the parameter, not a decision and five optional arguments.**
   * Four of the eight decisions carry words and the contract refuses the wrong combination
   * by name, so passing the generated request type means a severity on a cut is a type
   * error here rather than a round trip that comes back refused.
   *
   * The sentence it answers with is the decision in the developer's own terms, because
   * what changed is spread over the finding, the draft and an outcome and none of those is
   * a thing to read back. `FindingDecision`'s table in the contract is where each of the
   * eight is defined; this is only the wording.
   */
  async function decideFinding(
    reviewId: number,
    seq: number,
    request: DecideFindingRequest,
  ): Promise<WriteResult> {
    return write(
      `finding ${reviewId} ${seq}`,
      to => to.decideFinding(reviewId, seq, request),
      (made: FindingDecisionMade) => `${made.finding.key} ${DECIDED[request.decision]}`,
    )
  }

  /**
   * `POST /reviews/{id}/findings` — the developer adds a finding from the conversation.
   * DEV-1334: Accept on a `new_finding`, and *Turn into a finding*. It says which number the
   * finding was given, since that is what the developer goes to look for.
   */
  async function addFinding(reviewId: number, request: AddFindingRequest): Promise<WriteResult> {
    return write(
      `add ${reviewId} ${JSON.stringify(request)}`,
      to => to.addFinding(reviewId, request),
      (made: Finding) => `Added as ${made.key}, in To post. You decide it like any other.`,
    )
  }

  /**
   * `POST …/messages/{seq}/suggestions/{n}/dismiss` — dismiss one suggestion. DEV-1334.
   * Said again with a reason, it keeps the dismissal and records why.
   */
  async function dismissSuggestion(
    reviewId: number,
    seq: number,
    suggestion: number,
    reason: string | null,
  ): Promise<WriteResult> {
    return write(
      `suggestion ${reviewId} ${seq} ${suggestion}`,
      to => to.dismissSuggestion(reviewId, seq, suggestion, reason),
      (made: SuggestionAnswer) => (made.reason ? 'Dismissed, with your reason.' : 'Dismissed.'),
    )
  }

  /**
   * `POST /reviews/{id}/draft/ticket-and-approve` — file what is left, and approve.
   *
   * A sign-off. It neither posts nor files anything: the findings are recorded as ticketed,
   * the one ticket is asked for, and the review session does the rest.
   */
  async function ticketRestAndApprove(
    id: number,
    note: string,
    shown: ShownDraft,
  ): Promise<WriteResult> {
    const said = note.trim()
    return signOff(
      `draft ${id}`,
      'draft',
      to => to.ticketRestAndApprove(id, said.length === 0 ? null : said, shown),
      (made: TicketedAndApproved) =>
        `Signed off. ${count(made.ticketed.length, 'finding')} `
        + `(${made.ticketed_keys.join(', ')}) `
        + 'moved into the ticket. An agent files it; Review Desk does not.',
    )
  }

  /**
   * `PUT /reviews/{id}/draft` — the body, plus the edits this save represents.
   *
   * The edits are read out of the two bodies here rather than left to the server, because
   * "regraded F3 from Blocker to Should" is not recoverable from the characters that
   * changed — and they are the strongest signal in the feedback loop, so they are worth
   * getting from the text rather than asking the developer to label them.
   *
   * `before` and `startedFrom` are the text the developer began with and its version. It is
   * not always the newest: a session may write the draft while they type (DEV-1776).
   *
   * Which findings an edit could be about comes from the old body's own headings, not from
   * a second read of the review: the draft screen is one GET and that GET does not carry
   * the findings. Every finding a body can have been edited away from has a section in it.
   */
  async function saveDraft(
    id: number,
    before: string,
    body: string,
    startedFrom: number | null = null,
  ): Promise<WriteResult> {
    const edits: DraftEditToRecord[] = detectEdits(
      before,
      body,
      findingsInBody(before),
    ).map(edit => ({
      finding_seq: edit.finding_seq,
      kind: edit.kind,
      summary: edit.summary,
    }))

    return write(
      `save ${id}`,
      to => to.saveDraft(id, body, edits, startedFrom),
      () => savedLine(edits),
    )
  }

  /** `POST /reviews/{id}/draft/approve` — approved here, posted by the review session. */
  async function approveDraft(
    id: number,
    event: ReviewEvent,
    shown: ShownDraft,
  ): Promise<WriteResult> {
    return signOff(
      `draft ${id}`,
      'draft',
      to => to.approveDraft(id, event, shown),
      () => 'Signed off. An agent may post it now.',
    )
  }

  /** `POST /reviews/{id}/draft/send-back` — refused without a note, as the API refuses it. */
  async function sendBackDraft(
    id: number,
    note: string,
    shown: ShownDraft,
  ): Promise<WriteResult> {
    return signOff(
      `draft ${id}`,
      'draft',
      to => to.sendBackDraft(id, note, shown),
      () => 'Sent back. The session has the note.',
    )
  }

  /** `POST /reviews/{id}/draft/versions/{version}/bring-back` — the draft there now is kept. */
  async function bringBackDraft(id: number, version: number): Promise<WriteResult> {
    return write(
      `bring back ${id} ${version}`,
      to => to.bringBackDraft(id, version),
      () => `Version ${version} is the draft again. The one before is kept.`,
    )
  }

  /**
   * `POST /reviews/{id}/messages` — the developer asks the review's session something.
   *
   * **It says where the question has gone and no further.** Review Desk stores it; the
   * review's session is handed it by Locus, and the fold shows when that has happened.
   */
  async function askSession(
    id: number,
    step: ReviewLayerName,
    body: string,
    about?: MessageAbout,
  ): Promise<WriteResult> {
    return write(
      `ask ${id} ${body}`,
      to => to.askSession(id, step, body, about),
      () => 'Asked. It is with the review until the session reads it.',
      { shownBy: `messages:${id}` },
    )
  }

  /**
   * `POST /reviews/{id}/fresh-session` — ask the dispatcher for a fresh session.
   *
   * **It says what was asked and no more.** The dispatcher confirms with Allele that the old
   * session is gone before it starts anything, and the strip follows it from there.
   */
  async function requestFreshSession(id: number): Promise<WriteResult> {
    return write(
      `fresh ${id}`,
      to => to.requestFreshSession(id),
      () => 'Asked for a fresh session. The dispatcher checks the old one is gone first.',
    )
  }

  /** `POST /reviews/{id}/held-back/ticket` — Review Desk records it; an agent files it. */
  async function requestNitTicket(id: number): Promise<WriteResult> {
    return write(
      `ticket ${id}`,
      to => to.requestNitTicket(id),
      (ticket: NitTicket) =>
        `${count(ticket.finding_seqs.length, 'finding')} queued as one ticket. `
        + 'An agent files it.',
    )
  }

  /**
   * Read every live resource again — **for the one write that cannot refresh as it returns**.
   *
   * A delete skips the refresh because the page it was made on reads the review that has
   * just gone; its caller leaves first and then calls this. It used to rely on the Reviews
   * list reading on mount, but the inbox is a shared read that does not, so since the list
   * and the sidebar both draw from it (DEV-1325) a deleted review stayed on both until some
   * other write refreshed them. Found by the end-to-end run.
   */
  async function refreshReads(): Promise<void> {
    await refreshEverything()
  }

  /** `POST /rules/{id}/promote` — the developer promotes; the app never promotes itself. */
  async function promoteRule(id: number, toStage: RuleStage = 'active'): Promise<WriteResult> {
    return write(
      `rule ${id}`,
      to => to.promoteRule(id, toStage),
      (rule: Rule) => `${rule.key} promoted. It applies from the next review.`,
    )
  }

  /** `POST /rules/{id}/dismiss` — the reason is required, so it is not proposed again. */
  async function dismissRule(id: number, reason: string): Promise<WriteResult> {
    return write(
      `rule ${id}`,
      to => to.dismissRule(id, reason),
      (rule: Rule) => `${rule.key} dismissed: ${reason.trim()}`,
    )
  }

  /** `POST /rules/{id}/retire` — a rule that has stopped earning its place. */
  async function retireRule(id: number, reason: string): Promise<WriteResult> {
    return write(`rule ${id}`, to => to.retireRule(id, reason), (rule: Rule) => `${rule.key} retired.`)
  }

  /** `POST /rules/{id}/defer` — keep it, and ask again later. */
  async function deferRule(id: number, days: number): Promise<WriteResult> {
    return write(
      `rule ${id}`,
      to => to.deferRule(id, days),
      (rule: Rule) => `${rule.key} kept for ${count(days, 'day')}.`,
    )
  }

  return {
    isSampleData,
    sampleAvailable,
    useSampleRecords,
    inbox,
    reviews,
    finishedReviews,
    review,
    heldReview,
    readAhead,
    draft,
    draftVersions,
    evidenceRun,
    evidenceFile,
    session,
    whose,
    messages,
    duplicateRounds,
    repos,
    rules,
    startReview,
    dismissReview,
    restoreReview,
    releaseReview,
    deleteReview,
    refreshReads,
    foldRound,
    confirmBrief,
    setFindingDisposition,
    decideFinding,
    addFinding,
    dismissSuggestion,
    ticketRestAndApprove,
    saveDraft,
    approveDraft,
    sendBackDraft,
    bringBackDraft,
    askSession,
    requestFreshSession,
    requestNitTicket,
    promoteRule,
    dismissRule,
    retireRule,
    deferRule,
  }
}

/**
 * One resource for every component that asks for it, made once.
 *
 * The caller's scope decides when it is done with it; the resource goes when the last one
 * does. `resource()` registers its own refresher and disposes with the scope that made it, so
 * the shared one is made in a scope of its own, and not in that of whoever asked first — which
 * is why the clean-up is counted here rather than left to Vue.
 */
function sharing<T>(key: string, make: () => DeskResource<T>): DeskResource<T> {
  let held = shared.get(key)
  if (!held) {
    const scope = effectScope(true)
    held = { resource: scope.run(make) as DeskResource<unknown>, scope, wanted: 0 }
    shared.set(key, held)
  }

  held.wanted += 1
  const mine = held
  onScopeDispose(() => {
    mine.wanted -= 1
    if (mine.wanted <= 0) {
      mine.scope.stop()
      shared.delete(key)
    }
  })

  return held.resource as DeskResource<T>
}

/**
 * A resource over a value that can change — a review id from the route, the repository
 * picker — which re-reads when it does.
 */
function following<V, T>(
  value: V | Ref<V> | ComputedRef<V>,
  read: (from: DeskBackend, now: V) => Promise<T>,
): DeskResource<T> {
  const current = (): V => (isRef(value) ? value.value : value)
  const made = resource(from => read(from, current()))
  if (isRef(value)) watch(value, () => void made.refresh())
  return made
}

/* ------------------------------ Held reviews ------------------------------ */

/*
 * **Reviews the list's preview has read, kept by id for as long as the page is** — DEV-1374.
 *
 * The preview used to be remounted for every row and read `GET /reviews/{id}` from scratch,
 * so coming back to a row drew *Reading the review…* again for an answer the page already had.
 * A review read once is now drawn at once from here, and read again quietly behind it once the
 * pointer rests. One answer per review on the desk is the most this holds.
 *
 * **Each read is numbered per review**, for `resource`'s reason: an older read answering after
 * a newer one would put the review back as it was before a write.
 */
const heldReviews = shallowReactive(new Map<number, ReviewDetail>())
const heldFailures = shallowReactive(new Map<number, DeskError>())
const heldReading = new Map<number, { generation: number, done: Promise<void> }>()
let heldGeneration = 0
/** When the last read of each began that the record answered. */
const heldReadAt = new Map<number, number>()

/** Read one review into the held answers, or join the read already in flight. */
function readHeld(id: number, { fresh = false }: { fresh?: boolean } = {}): Promise<void> {
  const inFlight = heldReading.get(id)
  if (inFlight && !fresh) return inFlight.done
  const generation = ++heldGeneration
  const began = ++clock
  const done = (async () => {
    try {
      const answer = await (await records()).getReview(id)
      if (heldReading.get(id)?.generation !== generation) return
      heldReviews.set(id, answer)
      heldFailures.delete(id)
      heldReadAt.set(id, began)
    }
    catch (thrown) {
      if (heldReading.get(id)?.generation !== generation) return
      const error = asDeskError(thrown)
      heldFailures.set(id, error)
      if (answeredByTheRecord(error)) heldReadAt.set(id, began)
    }
    finally {
      if (heldReading.get(id)?.generation === generation) heldReading.delete(id)
    }
  })()
  heldReading.set(id, { generation, done })
  return done
}

/** The reviews waiting to be read ahead, nearest the selection first. */
let aheadQueue: number[] = []
let aheadRunning = 0

/**
 * **At most three reads ahead at once**, so a tab of fifty rows is read in the background
 * without fifty requests landing on the server in one go.
 */
const AHEAD_AT_ONCE = 3

function pumpAhead(): void {
  while (aheadRunning < AHEAD_AT_ONCE && aheadQueue.length > 0) {
    const id = aheadQueue.shift()!
    if (heldReviews.has(id) || heldReading.has(id)) continue
    aheadRunning += 1
    void readHeld(id).finally(() => {
      aheadRunning -= 1
      pumpAhead()
    })
  }
}

/** Drop every held review, so the next page reads against the new records. */
function forgetHeld(): void {
  heldReviews.clear()
  heldFailures.clear()
  heldReading.clear()
  heldReadAt.clear()
  aheadQueue = []
}

/** One review the preview is showing: its held answer, never another review's. */
export interface HeldReview {
  /** The held answer for the review now asked for, or `null` while none has arrived. */
  data: ComputedRef<ReviewDetail | null>
  /** Why the last read of this review failed, when nothing is held for it. */
  error: ComputedRef<DeskError | null>
  /** Read the review asked for again, quietly, joining a read in flight: what is held stays drawn. */
  refresh: () => Promise<void>
}

/**
 * Read the records again from scratch, with some of them replaced.
 *
 * Tests use this to reach a state no fixture of the record could express — a machine where
 * `gh` cannot be read, a database with nothing in it. It also selects sample mode, because
 * a test that wants invented records wants them whatever the URL says. No screen calls it.
 *
 * `overrides` is `Partial<DeskSource>`, typed loosely here so that this file does not
 * import the fixtures to name their shape.
 */
export async function resetDesk(overrides: Record<string, unknown> = {}): Promise<void> {
  chooseSource('sample')
  backend = null
  forgetShared()
  forgetHandOver()
  const { resetSource } = await import('~/data/sample')
  resetSource(overrides)
  await records()
}

/**
 * Which records to read. Used by the development toggle and by the tests.
 *
 * **It drops a handed-over sentence too**, which is the invariant `forgetHandOver` states
 * and the one path where it does real work: `useSampleRecords` reloads the window and
 * `resetDesk` rebuilds everything, so module state goes with them either way. This one
 * changes the records underneath and leaves the page standing.
 */
export function useDeskSource(source: DeskSourceName | null): void {
  forgetHandOver()
  chooseSource(source)
  backend = null
  forgetShared()
}

/** Drop every shared resource, so the next page makes fresh ones against the new records. */
function forgetShared(): void {
  for (const held of shared.values()) held.scope.stop()
  shared.clear()
  forgetHeld()
  notKnown.clear()
}

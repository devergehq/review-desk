// @vitest-environment nuxt
import { mountSuspended } from '@nuxt/test-utils/runtime'
import { readFileSync } from 'node:fs'
import { effectScope, type EffectScope } from 'vue'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import BriefConfirmation from '../app/components/BriefConfirmation.vue'
import ConversationPanel from '../app/components/ConversationPanel.vue'
import { resetDesk, useDeskSource, useReviewDesk, type WriteResult } from '../app/composables/useReviewDesk'
import { useSignInNotice } from '../app/composables/useSignInNotice'
import reviews from '../app/data/reviews.json'
import Draft from '../app/pages/reviews/[id]/draft.vue'
import type { ReviewDetail } from '../app/types/desk'
import { refusal } from '../app/utils/format'

/*
 * **A press whose outcome is not known is not sent again before the page has read the record.**
 * The record may hold it already, so a second one can be recorded twice, and a refusal of the
 * second would say "Nothing was recorded" where that is not known of the first.
 */

const NOT_KNOWN = 'Review Desk did not answer. It is not known whether this was recorded. '
  + 'Load the page again and look.'
const NOTHING_DONE = 'Tower cannot be reached. Nothing was done.'
const SHOWN = { version: 1, body_sha256: 'a'.repeat(64) } as never

type Answer = () => Promise<Response>
const json = (body: unknown, status = 200): Answer => () =>
  Promise.resolve(new Response(JSON.stringify(body), { status }))
const says = (word: string, text: string): Answer => () =>
  Promise.resolve(new Response(`${text}\n`, { status: 503, headers: { 'Millryte-Says': word } }))
const lost: Answer = () => Promise.reject(new TypeError('Failed to fetch'))
const refused = says('unreachable', NOTHING_DONE)
const done = json({ confirmed: true, finding: { key: 'F1' }, review: {}, folded: {}, into: {} })
const gone = json(
  JSON.parse(readFileSync('../contract/examples/errors/not_found.json', 'utf8')), 404)

/** What the next change is answered, in turn, and what every read is answered. */
let changes: Answer[] = []
let reads: (url: string) => Promise<Response> = json([])
/** How many changes were sent. */
let sent = 0

let scope: EffectScope
let desk: ReturnType<typeof useReviewDesk>
const flush = () => new Promise(resolve => setTimeout(resolve, 10))
const words = (result: WriteResult) => (result.ok ? 'done' : refusal(result.error))

beforeEach(async () => {
  changes = []
  reads = json([])
  sent = 0
  vi.stubGlobal('fetch', vi.fn((url: unknown, init?: RequestInit) => {
    if ((init?.method ?? 'GET') === 'GET') return reads(String(url))
    /* The page's own word that somebody uses it is no change. */
    if (String(url).endsWith('/use')) return Promise.resolve(new Response(null, { status: 204 }))
    sent += 1
    return changes.shift()!()
  }))
  useDeskSource('api')
  scope = effectScope()
  desk = useReviewDesk()
})

afterEach(async () => {
  scope.stop()
  vi.unstubAllGlobals()
  await resetDesk()
})

/** A page that shows one read, and has it. */
async function open() {
  const shown = scope.run(() => desk.rules())!
  await flush()
  return shown
}

const confirm = () => desk.confirmBrief(17, 'a'.repeat(64))

/** Every change that a page can ask for. */
const CHANGES: Record<string, () => Promise<WriteResult>> = {
  startReview: () => desk.startReview('https://github.com/acme/portal/pull/412'),
  dismissReview: () => desk.dismissReview(17, 'why'),
  restoreReview: () => desk.restoreReview(17),
  releaseReview: () => desk.releaseReview(17, 1),
  deleteReview: () => desk.deleteReview(17),
  foldRound: () => desk.foldRound(17),
  confirmBrief: confirm,
  setFindingDisposition: () => desk.setFindingDisposition(17, 1, 'nit', ''),
  decideFinding: () => desk.decideFinding(17, 1, { decision: 'post' } as never),
  addFinding: () => desk.addFinding(17, { title: 'one' } as never),
  dismissSuggestion: () => desk.dismissSuggestion(17, 1, 1, null),
  ticketRestAndApprove: () => desk.ticketRestAndApprove(17, '', SHOWN),
  saveDraft: () => desk.saveDraft(17, 'a', 'b', 1),
  approveDraft: () => desk.approveDraft(17, 'COMMENT', SHOWN),
  sendBackDraft: () => desk.sendBackDraft(17, 'why', SHOWN),
  bringBackDraft: () => desk.bringBackDraft(17, 1),
  askSession: () => desk.askSession(17, 'understand' as never, 'why?'),
  requestFreshSession: () => desk.requestFreshSession(17),
  requestNitTicket: () => desk.requestNitTicket(17),
  promoteRule: () => desk.promoteRule(1),
  dismissRule: () => desk.dismissRule(1, 'why'),
  retireRule: () => desk.retireRule(1, 'why'),
  deferRule: () => desk.deferRule(1, 60),
}

describe('a second press, after one whose outcome is not known', () => {
  it('has every change of the page in the table below', () => {
    const source = readFileSync('app/composables/useReviewDesk.ts', 'utf8')
    const all = [...source.matchAll(/async function (\w+)\([^{]*?\): Promise<WriteResult> \{/g)]
      .map(one => one[1]!).filter(name => name !== 'write' && name !== 'signOff')
    expect(Object.keys(CHANGES).sort()).toEqual(all.sort())
  })

  it.each(Object.keys(CHANGES))('%s: is not sent, and the first sentence stays', async (name) => {
    await open()
    reads = refused
    changes = [lost, refused]
    expect(words(await CHANGES[name]!())).toBe(NOT_KNOWN)
    expect(words(await CHANGES[name]!())).toBe(NOT_KNOWN)
    expect(sent).toBe(1)
  })

  it.each(Object.keys(CHANGES))('%s: a refusal alone says what it says', async (name) => {
    await open()
    changes = [refused]
    expect(words(await CHANGES[name]!())).toBe(NOTHING_DONE)
  })

  it('keeps Millryte’s own sentence as well', async () => {
    const first = 'Tower did not answer in time. It is not known whether this was done.'
    await open()
    reads = refused
    changes = [says('unknown', first), refused]
    await confirm()
    expect(words(await confirm())).toBe(first)
  })

  it('is sent once the page has read the record, which it does at once', async () => {
    await open()
    changes = [lost, done, refused]
    await confirm()
    await flush()
    expect(await confirm()).toMatchObject({ ok: true })
    expect(words(await confirm()), 'nothing is unknown any more').toBe(NOTHING_DONE)
  })

  it('a review that is no longer there was read as well', async () => {
    await open()
    reads = gone
    changes = [lost, refused]
    await confirm()
    await flush()
    expect(words(await confirm())).toBe(NOTHING_DONE)
  })

  it('a read that was only tried does not count, and each press tries again', async () => {
    await open()
    reads = refused
    changes = [lost, refused]
    await confirm()
    await flush()
    reads = json([])
    expect(words(await confirm())).toBe(NOT_KNOWN)
    await flush()
    expect(words(await confirm())).toBe(NOTHING_DONE)
    expect(sent).toBe(2)
  })

  it('a read that began before does not count, though it ends after', async () => {
    const page = await open()
    let answer = (_: Response) => {}
    reads = () => new Promise<Response>((resolve) => {
      answer = resolve
    })
    const slow = page.refresh()
    await flush()
    const before = answer
    reads = refused
    changes = [lost, refused]
    await confirm()
    before(new Response('[]'))
    await slow
    expect(words(await confirm())).toBe(NOT_KNOWN)
  })

  it('one part of the page read again is not the page', async () => {
    await open()
    scope.run(() => desk.inbox())
    await flush()
    reads = url => (url.endsWith('/inbox') ? refused() : json([])())
    changes = [lost, refused]
    await confirm()
    await flush()
    expect(words(await confirm())).toBe(NOT_KNOWN)
  })

  it('a question may go again once its conversation was read, whatever else was not', async () => {
    await open()
    scope.run(() => desk.messages(17))
    await flush()
    reads = url => (url.endsWith('/messages') ? json({ messages: [] })() : refused())
    changes = [lost, refused]
    await CHANGES.askSession!()
    await flush()
    expect(words(await CHANGES.askSession!())).toBe(NOTHING_DONE)
  })

  it('GitHub’s answer about whose it is shows nothing of the record', async () => {
    await open()
    scope.run(() => desk.whose(17))
    await flush()
    /* GitHub is slow: the press does not wait for it, and it holds nothing up. */
    reads = url => (url.endsWith('/whose') ? new Promise<Response>(() => {}) : json([])())
    changes = [done, lost, refused]
    expect(await confirm()).toMatchObject({ ok: true })
    await confirm()
    await flush()
    expect(words(await confirm())).toBe(NOTHING_DONE)

    /* And it alone does not count as the record. */
    reads = url => (url.endsWith('/whose') ? json({ whose: 'yours' })() : refused())
    changes = [lost, refused]
    await confirm()
    await flush()
    expect(words(await confirm())).toBe(NOT_KNOWN)
  })

  it('still knows it when the part that opened the conversation is gone', async () => {
    const [first, second] = [effectScope(true), effectScope(true)]
    first.run(() => desk.messages(17))
    second.run(() => desk.messages(17))
    await flush()
    first.stop()
    changes = [lost, refused]
    reads = refused
    await CHANGES.askSession!()
    await flush()
    expect(words(await CHANGES.askSession!())).toBe(NOT_KNOWN)
    reads = json({ messages: [] })
    await CHANGES.askSession!()
    await flush()
    expect(words(await CHANGES.askSession!()), 'and it is still read again').toBe(NOTHING_DONE)
    second.stop()
  })

  it.each([
    ['approveDraft', 'sendBackDraft'], ['sendBackDraft', 'approveDraft'],
    ['ticketRestAndApprove', 'sendBackDraft'],
  ])('%s, then %s: one decision on the draft, so the second is not sent', async (one, other) => {
    await open()
    reads = refused
    changes = [lost, refused]
    await CHANGES[one]!()
    expect(words(await CHANGES[other]!())).toBe(NOT_KNOWN)
    expect(sent).toBe(1)
  })

  it('says nothing about another review', async () => {
    await open()
    reads = refused
    changes = [lost, refused]
    await confirm()
    expect(words(await desk.confirmBrief(18, 'a'.repeat(64)))).toBe(NOTHING_DONE)
  })

  it('shows on the page: Confirm the brief, pressed three times', async () => {
    await open()
    const page = await mountSuspended(BriefConfirmation, { props: {
      reviewId: 17,
      brief: { confirmed: false, confirmation_required: true, sha256: 'a'.repeat(64) } as never,
    } })
    const press = async () => {
      await page.findAll('button').find(one => one.text().includes('Confirm'))!.trigger('click')
      await flush()
    }
    reads = refused
    changes = [lost, done]
    await press()
    expect(page.text()).toContain(NOT_KNOWN)
    reads = json([])
    await press()
    expect(page.text()).toContain(NOT_KNOWN)
    await press()
    expect(page.text()).not.toContain('not known')
    page.unmount()
  })

  it('Ask stays off until the conversation has been read, and the words stay', async () => {
    const detail = (reviews as unknown as ReviewDetail[]).find(one => one.review.id === 41)!
    const reading = { status: 'finished', allele_state: 'idle', state_age_secs: 30, detail: null, read_at: '2026-11-21T06:00:00Z' }
    let conversation: Answer = json({ messages: [] })
    reads = url => (url.endsWith('/messages') ? conversation() : json({ review_id: 41, reading, session_mac: null })())
    const page = await mountSuspended(ConversationPanel, {
      props: { detail, step: 'code_review', tab: 'findings' }, attachTo: document.body,
    })
    await flush()
    const box = page.find('textarea')
    const ask = () => page.findAll('button').find(one => one.text() === 'Ask')!
    await box.setValue('Only once?')
    conversation = refused
    changes = [lost, done]
    await ask().trigger('click')
    await flush()
    expect(page.find('.refused').text()).toBe(NOT_KNOWN)
    expect(ask().attributes('disabled')).toBeDefined()
    await box.trigger('keydown', { key: 'Enter' })
    await flush()
    await box.setValue('Something else?')
    await box.trigger('keydown', { key: 'Enter' })
    await flush()
    expect(sent).toBe(1)
    await box.setValue('Only once?')
    expect((box.element as HTMLTextAreaElement).value).toBe('Only once?')

    conversation = json({ messages: [] })
    document.dispatchEvent(new Event('visibilitychange'))
    await flush()
    expect(ask().attributes('disabled')).toBeUndefined()
    await ask().trigger('click')
    await flush()
    expect(sent).toBe(2)
    page.unmount()
  })

  it('a draft that the re-read brings changed does not take the sentence away', async () => {
    const example = (name: string) =>
      JSON.parse(readFileSync(`../contract/examples/${name}.response.json`, 'utf8'))
    let draft = example('getDraft')
    const id = draft.draft.review_id
    const review = example('getReview')
    review.review.id = id
    reads = (url) => {
      if (url.endsWith(`/reviews/${id}/draft`)) return json(draft)()
      return url.endsWith(`/reviews/${id}`) ? json(review)() : gone()
    }
    const page = await mountSuspended(Draft, { route: `/reviews/${id}/draft` })
    await flush()
    await flush()
    changes = [() => {
      draft = structuredClone(draft)
      draft.draft.body += '\n\nMore.'
      draft.shown = { ...draft.shown, body_sha256: 'b'.repeat(64) }
      return lost()
    }]
    await page.findAll('button').find(one => one.text().startsWith('Sign off and post'))!.trigger('click')
    await flush()
    await flush()
    expect(sent).toBe(1)
    expect(page.text()).toContain('The draft changed while you were reading it')
    expect(page.text()).toContain(NOT_KNOWN)
    page.unmount()
  })
})

/* The app of this environment runs the sign-in plugin, so a link is followed as in a browser. */
describe('a sign-in link that Millryte answered for', () => {
  let notice: ReturnType<typeof useSignInNotice>
  const who = (developer: boolean) =>
    json({ developer, ended: false, app: true })
  let developer: Answer = refused

  /** The browser says that the page is looked at again, and the page asks. */
  const look = async () => {
    window.dispatchEvent(new Event('focus'))
    await flush()
  }

  beforeEach(async () => {
    notice = useSignInNotice()
    notice.value = null
    developer = refused
    changes = [refused]
    reads = url => (url.endsWith('/developer') ? developer() : refused())
    window.history.replaceState(null, '', `/#sign-in=${'a'.repeat(64)}`)
    window.dispatchEvent(new Event('hashchange'))
    await flush()
  })
  afterEach(() => {
    notice.value = null
  })

  it('is told in its words while the question who is signed in gets no answer', async () => {
    expect(notice.value?.text).toBe(NOTHING_DONE)
    await look()
    expect(notice.value?.text, 'no answer is not a no').toBe(NOTHING_DONE)
  })

  it('and then says what the desk says: not signed in', async () => {
    developer = who(false)
    await look()
    expect(notice.value).toEqual({
      text: 'You are not signed in. Open Review Desk from the Millryte menu again.', problem: true,
    })
    developer = refused
    await look()
    expect(notice.value?.text).toContain('You are not signed in.')
  })

  it('or nothing, where the browser is signed in', async () => {
    developer = who(true)
    await look()
    expect(notice.value).toBeNull()
  })
})

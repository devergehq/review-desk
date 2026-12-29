import { mountSuspended } from '@nuxt/test-utils/runtime'
import { readFileSync } from 'node:fs'
import { effectScope, type EffectScope } from 'vue'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import BriefConfirmation from '../app/components/BriefConfirmation.vue'
import { resetDesk, useDeskSource, useReviewDesk, type WriteResult } from '../app/composables/useReviewDesk'
import { refusal } from '../app/utils/format'

/*
 * **A refusal speaks only about its own press.** Where an earlier press of the same form ended
 * without a known outcome, "Nothing was recorded" about the second must not take the first
 * sentence away, until the page has really read the record again or a press succeeds.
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
let reads: Answer = json([])

let scope: EffectScope
let desk: ReturnType<typeof useReviewDesk>
const flush = () => new Promise(resolve => setTimeout(resolve, 10))
const words = (result: WriteResult) => (result.ok ? 'done' : refusal(result.error))

beforeEach(async () => {
  changes = []
  reads = json([])
  vi.stubGlobal('fetch', vi.fn((_: unknown, init?: RequestInit) =>
    (init?.method ?? 'GET') === 'GET' ? reads() : changes.shift()!()))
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

  it.each(Object.keys(CHANGES))('%s: the refusal does not take the first sentence away', async (name) => {
    await open()
    reads = refused
    changes = [lost, refused]
    expect(words(await CHANGES[name]!())).toBe(NOT_KNOWN)
    expect(words(await CHANGES[name]!())).toBe(NOT_KNOWN)
  })

  it.each(Object.keys(CHANGES))('%s: a refusal alone says what it says', async (name) => {
    await open()
    changes = [refused]
    expect(words(await CHANGES[name]!())).toBe(NOTHING_DONE)
  })

  it('keeps Millryte’s own sentence as well', async () => {
    const first = 'Tower did not answer in time. It is not known whether this was done.'
    await open()
    changes = [says('unknown', first), refused]
    await confirm()
    expect(words(await confirm())).toBe(first)
  })

  it('succeeds, and nothing is unknown any more', async () => {
    await open()
    changes = [lost, done, refused]
    await confirm()
    reads = refused
    expect(await confirm()).toMatchObject({ ok: true })
    expect(words(await confirm())).toBe(NOTHING_DONE)
  })

  it('says its own sentence once the record has been read again', async () => {
    const page = await open()
    changes = [lost, refused]
    await confirm()
    await page.refresh()
    expect(words(await confirm())).toBe(NOTHING_DONE)
  })

  it('a review that is no longer there was read as well', async () => {
    const page = await open()
    changes = [lost, refused]
    await confirm()
    reads = gone
    await page.refresh()
    expect(words(await confirm())).toBe(NOTHING_DONE)
  })

  it('a read that was only tried does not count', async () => {
    const page = await open()
    changes = [lost, refused]
    await confirm()
    reads = refused
    await page.refresh()
    expect(words(await confirm())).toBe(NOT_KNOWN)
  })

  it('a read that began before does not count, though it ends after', async () => {
    const page = await open()
    let answer = (_: Response) => {}
    reads = () => new Promise<Response>((resolve) => {
      answer = resolve
    })
    const slow = page.refresh()
    await flush()
    changes = [lost, refused]
    await confirm()
    answer(new Response('[]'))
    await slow
    expect(words(await confirm())).toBe(NOT_KNOWN)
  })

  it('one part of the page read again is not the page', async () => {
    const page = await open()
    scope.run(() => desk.inbox())
    await flush()
    changes = [lost, refused]
    await confirm()
    await page.refresh()
    expect(words(await confirm())).toBe(NOT_KNOWN)
  })

  it('says nothing about another review', async () => {
    await open()
    changes = [lost, refused]
    await confirm()
    expect(words(await desk.confirmBrief(18, 'a'.repeat(64)))).toBe(NOTHING_DONE)
  })

  it('shows on the page: Confirm the brief, pressed twice, then once more', async () => {
    await open()
    const page = await mountSuspended(BriefConfirmation, { props: {
      reviewId: 17,
      brief: { confirmed: false, confirmation_required: true, sha256: 'a'.repeat(64) } as never,
    } })
    const press = async () => {
      await page.findAll('button').find(one => one.text().includes('Confirm'))!.trigger('click')
      await flush()
    }
    changes = [lost, refused, done]
    await press()
    expect(page.text()).toContain(NOT_KNOWN)
    await press()
    expect(page.text()).toContain(NOT_KNOWN)
    expect(page.text()).not.toContain('Nothing was done')
    await press()
    expect(page.text()).not.toContain('not known')
    page.unmount()
  })
})

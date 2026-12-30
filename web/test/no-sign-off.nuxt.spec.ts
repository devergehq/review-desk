// @vitest-environment nuxt
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'
import { mountSuspended } from '@nuxt/test-utils/runtime'
import { flushPromises, type VueWrapper } from '@vue/test-utils'
import { readdirSync, readFileSync } from 'node:fs'
import { join, resolve } from 'node:path'

import ConversationPanel from '../app/components/ConversationPanel.vue'
import DraftVersions from '../app/components/DraftVersions.vue'
import FindingCall from '../app/components/FindingCall.vue'
import ListPreview from '../app/components/ListPreview.vue'
import RemoveReview from '../app/components/RemoveReview.vue'
import TakenBy from '../app/components/TakenBy.vue'
import TidyRounds from '../app/components/TidyRounds.vue'
import { resetDesk, signOffsRefused, useDeskSource, useReviewDesk } from '../app/composables/useReviewDesk'
import { useNoSignOff } from '../app/composables/useSignInNotice'
import { loadSource } from '../app/data/sample'
import Inbox from '../app/pages/index.vue'
import Draft from '../app/pages/reviews/[id]/draft.vue'
import Findings from '../app/pages/reviews/[id]/findings.vue'
import Overview from '../app/pages/reviews/[id]/index.vue'
import Understanding from '../app/pages/reviews/[id]/understanding.vue'
import Rules from '../app/pages/rules.vue'
import type { DraftSection, DraftVersion, DuplicateRoundsPage, ReviewDetail, ReviewMessage, Suggestion } from '../app/types/desk'
import { LOAD_MS, loadDiagrams } from './load-diagrams'

beforeAll(loadDiagrams, LOAD_MS)

/*
 * **On a Mac that may not sign off, the reason stands where the buttons were** -- DEV-2056.
 *
 * Each group of buttons is looked at on one mounted page: there, gone with the reason in their
 * place, and there again. So each also shows that the page follows the right while it is open.
 * A list says it once, not on every row.
 */

const WHY = 'Laptop may not sign off. You can allow that in Millryte on the Mac with the records.'

const mounted: VueWrapper[] = []

beforeEach(async () => {
  useNoSignOff().value = undefined
  await resetDesk()
})
afterEach(async () => {
  while (mounted.length) mounted.pop()!.unmount()
  useNoSignOff().value = undefined
  vi.unstubAllGlobals()
  await resetDesk()
})

async function settle(page: VueWrapper) {
  let quiet = 0
  for (let round = 0; round < 200 && quiet < 3; round += 1) {
    await new Promise(done => setTimeout(done, 0))
    await flushPromises()
    await page.vm.$nextTick()
    quiet = /Reading [^…]*…/.test(page.text()) ? 0 : quiet + 1
  }
}

async function shown(
  component: Parameters<typeof mountSuspended>[0],
  options?: Parameters<typeof mountSuspended>[1],
) {
  const page = await mountSuspended(component, { attachTo: document.body, ...options })
  mounted.push(page)
  await settle(page)
  return page
}

const labels = (page: VueWrapper) => page.findAll('button').map(one => one.text())
const has = (page: VueWrapper, label: string) => labels(page).some(one => one.startsWith(label))
const reasons = (page: VueWrapper) => page.text().split(WHY).length - 1

async function press(page: VueWrapper, label: string) {
  const found = page.findAll('button').find(one => one.text().startsWith(label))
  if (!found) throw new Error(`no button ${label}, only ${JSON.stringify(labels(page))}`)
  await found.trigger('click')
  await settle(page)
}

async function say(page: VueWrapper, why: string | null) {
  useNoSignOff().value = why
  await settle(page)
}

/** There, gone with the reason, and there again. */
async function follows(page: VueWrapper, buttons: string[]) {
  const there = () => buttons.filter(one => has(page, one))
  expect(there(), 'before').toEqual(buttons)
  expect(reasons(page)).toBe(0)
  await say(page, WHY)
  expect(there(), 'while it may not').toEqual([])
  expect(reasons(page)).toBeGreaterThan(0)
  await say(page, null)
  expect(there(), 'after').toEqual(buttons)
  expect(reasons(page)).toBe(0)
}

const review = (id: number) =>
  structuredClone(loadSource().reviews.find(one => one.review.id === id)!) as ReviewDetail

const NEW: Suggestion = {
  type: 'new_finding',
  severity: 'should',
  title: 'The web path exports private columns',
  where: 'ExportController.php:41',
  basis: 'ran',
}
const REGRADE: Suggestion = { type: 'regrade', finding: 'F6', from: 'should', to: 'blocker', why: 'Both leak.' }
const FOLLOW: Suggestion = { type: 'follow_up', question: 'Is there a third path?' }

async function answered(...suggests: Suggestion[]) {
  const answer = {
    kind: 'answer', headline: 'Yes.', points: [{ basis: 'ran', text: 'It returned 14.' }],
    cites: ['F9', 'ExportController.php:41'], suggests,
  }
  await resetDesk({
    messages: [{
      review_id: 41, seq: 1, step: 'code_review', author: 'session', kind: 'reply',
      body: JSON.stringify(answer), in_reply_to: null, created_at: '2026-11-21T06:00:00Z',
      read_at: null, read_by_session: null, handed_over_at: null, handed_over_count: 0,
      about: { tab: 'findings', finding: null }, parsed: true, answer, superseded_by: null,
      suggestion_answers: [],
    } as unknown as ReviewMessage],
  })
  return shown(ConversationPanel, {
    props: { detail: review(41), step: 'code_review', tab: 'findings' },
  })
}

describe('the reason in place of the buttons', () => {
  it('confirming the problem', async () => {
    await follows(await shown(Understanding, { route: '/reviews/17/understanding' }), ['Confirm the problem'])
  })

  it('deciding on a finding, with its keys', async () => {
    const page = await shown(Findings, { route: '/reviews/41/findings' })
    await follows(page, ['PostP', 'Set asideS', 'RegradeG', 'Edit wordingE', 'TicketT'])
    await say(page, WHY)
    expect(reasons(page), 'not in the header as well').toBe(1)
    const detail = useReviewDesk().review(41)
    await settle(page)
    const before = JSON.stringify(detail.data.value!.findings)
    await say(page, WHY)
    for (const key of ['s', 't', 'p']) window.dispatchEvent(new KeyboardEvent('keydown', { key }))
    await settle(page)
    await detail.refresh()
    expect(JSON.stringify(detail.data.value!.findings)).toBe(before)
  })

  it('signing a draft off, sending it back and ticketing the rest', async () => {
    const page = await shown(Draft, { route: '/reviews/17/draft' })
    await follows(page, [
      'Sign off and post', 'Send back with a note', 'Ticket what is left, and sign off',
      'File as one ticket for an agent',
    ])
  })

  it('signing a self-review off, where ticketing the rest is not on offer before or after', async () => {
    const mine = { review_id: 17, whose: 'yours' as const, author: 'me', why_unknown: null }
    await resetDesk({ whose: { 17: mine } })
    const page = await shown(Draft, { route: '/reviews/17/draft' })
    expect(page.find('[data-testid="self-review"]').exists()).toBe(true)
    const ticket = () => has(page, 'Ticket what is left, and sign off')
    const needsNone = () => page.findAll('h2').some(one => one.text() === 'Needs no sign-off.')
    expect(ticket()).toBe(false)
    expect(needsNone()).toBe(true)
    await follows(page, ['Sign off and post', 'Send back with a note'])
    expect(ticket()).toBe(false)
    expect(needsNone()).toBe(true)
    await say(page, WHY)
    expect(needsNone(), 'an agent on this Mac does need one').toBe(false)
    expect(page.findAll('h2').some(one => one.text() === ''), 'an empty heading').toBe(false)
    expect(ticket()).toBe(false)
    expect(page.find('[data-testid="self-review"]').exists(), 'it still says what it is').toBe(true)
  })

  it('taking a sign-off back', async () => {
    await useReviewDesk().approveDraft(15, 'comment')
    await follows(await shown(Draft, { route: '/reviews/15/draft' }), ['Take back the sign-off'])
  })

  it('saving the draft, which keeps what was typed', async () => {
    const page = await shown(Draft, { route: '/reviews/15/draft' })
    await page.findAll('[role="tab"]').find(one => one.text() === 'Edit')!.trigger('click')
    const body = () => page.find('textarea#draft-body').element as HTMLTextAreaElement
    await page.find('textarea#draft-body').setValue('My own words.')
    expect(page.text()).toContain('Save or discard your changes before signing off.')
    await follows(page, ['Save the draft'])
    await say(page, WHY)
    expect(body().value).toBe('My own words.')
    expect(body().readOnly).toBe(true)
    expect(page.text()).not.toContain('Save or discard your changes before signing off.')
  })

  it('bringing an earlier draft back', async () => {
    const version = (number: number): DraftVersion => ({
      version: number, written_by: 'session', written_at: '2026-10-08T03:20:00Z', body: 'Text.', comments: [], changed_since: [],
    })
    await follows(await shown(DraftVersions, {
      props: {
        history: { story: null, at: null, meanwhile: null, versions: [version(1), version(2)] },
        settled: false, unsaved: false, working: false,
      },
    }), ['Bring back'])
  })

  it('a suggestion and "Turn into a finding"', async () => {
    await follows(await answered(REGRADE), ['Regrade', 'Keep as should', 'Turn into a finding'])
    const page = await answered(NEW, REGRADE)
    await follows(page, ['Add to findings', 'Dismiss', 'Regrade'])
    await say(page, WHY)
    expect(reasons(page), 'once for the conversation').toBe(1)
  })

  it('why a suggestion was dismissed', async () => {
    const page = await answered(REGRADE)
    await press(page, 'Keep as should')
    expect(has(page, 'Say why')).toBe(true)
    await say(page, WHY)
    expect(has(page, 'Say why')).toBe(false)
  })

  it('dismissing, bringing back and deleting a review', async () => {
    const fresh = { ...review(17), brief: null, findings: [], draft_status: null, taken: null }
    fresh.review.github_review_id = null
    await follows(await shown(RemoveReview, { props: { detail: fresh } }), ['Dismiss this review', 'Delete it'])
    const gone = review(17)
    gone.review.dismissed_at = '2026-10-08T03:20:00Z'
    await follows(await shown(RemoveReview, { props: { detail: gone } }), ['Bring it back'])
  })

  it('a delete that was already asked about', async () => {
    const fresh = { ...review(17), brief: null, findings: [], draft_status: null, taken: null }
    fresh.review.github_review_id = null
    const page = await shown(RemoveReview, { props: { detail: fresh } })
    await press(page, 'Delete it')
    await follows(page, ['Delete it for good'])
  })

  it('releasing a review: the last answer counts, not the one the review was read with', async () => {
    const taken = { id: 4, mac_name: 'Laptop', project: 'bakery', workspace: 'w', session: 's', taken_at: '2026-10-08T09:30:00Z' }
    await follows(await shown(TakenBy, { props: { detail: { ...review(17), taken } } }), ['Release it'])
    const page = await shown(TakenBy, { props: { detail: { ...review(17), taken, release_refused: WHY } } })
    expect(has(page, 'Release it')).toBe(true)
  })

  it('folding and dismissing duplicate rounds, also when asked about', async () => {
    const extra = { head_sha: 'aaaaaaa', created_at: '2026-10-08T10:31:00Z', holds: 'nothing' }
    const rounds: DuplicateRoundsPage = {
      pull_requests: [{
        repo: 'acme/portal', pr: 412, title: 'Retries', newest: { review_id: 124, round: 4, head_sha: 'eeb41d8' },
        extras: [
          { ...extra, review_id: 101, round: 1, act: 'fold' },
          { ...extra, review_id: 102, round: 2, act: 'dismiss' },
        ],
      }],
      pull_requests_affected: 1,
      extra_rounds: 2,
    }
    const page = await shown(TidyRounds, { props: { page: rounds } })
    await follows(page, ['Fold it into round 4', 'Dismiss it'])
    await press(page, 'Fold it into round 4')
    await follows(page, ['Fold round 1 into round 4'])
  })

  it('the header’s way to a sign-off, on the other tabs', async () => {
    for (const [id, label] of [[17, 'Confirm the brief'], [41, 'Sign off and post']] as const) {
      const page = await shown(Overview, { route: `/reviews/${id}` })
      const action = () => page.find('[data-testid="primary-action"]')
      expect(action().text()).toContain(label)
      await say(page, WHY)
      expect(action().exists()).toBe(false)
      expect(page.find('[data-testid="review-header"]').text()).toContain(WHY)
      await say(page, null)
      expect(action().text()).toContain(label)
    }
  })

  /* 41 waits for its sign-off; 17 waits for its brief as well. */
  it.each([17, 41])('the header’s own sign-off on Draft %i, in the same words, and the foot says it too', async (id) => {
    const page = await shown(Draft, { route: `/reviews/${id}/draft` })
    const header = () => page.find('[data-testid="review-header"]')
    expect(header().text()).toContain('Sign off and post')
    await say(page, WHY)
    expect(header().text()).not.toContain('Sign off and post')
    expect(header().text()).toContain(WHY)
    expect(reasons(page)).toBeGreaterThan(1)
    await say(page, null)
    expect(header().text()).toContain('Sign off and post')
    expect(header().text()).not.toContain(WHY)
  })

  it('but not over a draft that has no sign-off to offer', async () => {
    await useReviewDesk().approveDraft(15, 'comment')
    const page = await shown(Draft, { route: '/reviews/15/draft' })
    await say(page, WHY)
    expect(page.find('[data-testid="review-header"]').text()).not.toContain(WHY)
  })

  it('the way to a sign-off beside the list', async () => {
    const page = await shown(ListPreview, {
      props: { row: { reviewId: 41, pr: 514, state: 'draft_ready' } as never, rested: true },
    })
    const action = () => page.find('[data-testid="preview-action"]')
    expect(action().exists()).toBe(true)
    await say(page, WHY)
    expect(action().exists()).toBe(false)
    expect(reasons(page)).toBe(1)
  })

  it('the four acts on rules, said once', async () => {
    const page = await shown(Rules)
    await follows(page, ['Make it a rule', 'Dismiss, and say why', 'Retire it', 'Keep 60 more days'])
    await say(page, WHY)
    expect(reasons(page)).toBe(1)
  })
})

describe('words typed before the right was taken away', () => {
  it('stay in a reason, which Enter does not send', async () => {
    const page = await shown(Rules)
    await press(page, 'Retire it')
    await page.find('input#retire-5').setValue('The importer is gone.')
    await say(page, WHY)
    expect(has(page, 'Retire the rule')).toBe(false)
    expect(reasons(page)).toBeGreaterThan(0)
    await page.find('input#retire-5').trigger('keyup.enter')
    await settle(page)
    expect(page.text()).not.toContain('R-05 retired')
    expect((page.find('input#retire-5').element as HTMLInputElement).value).toBe('The importer is gone.')
  })

  it('stay in the reason for a dismissed suggestion, which Enter does not send', async () => {
    const page = await answered(REGRADE)
    await press(page, 'Keep as should')
    await press(page, 'Say why')
    await page.find('form.reason input').setValue('Only one leaks.')
    await say(page, WHY)
    await page.find('form.reason').trigger('submit')
    await settle(page)
    expect((page.find('form.reason input').element as HTMLInputElement).value).toBe('Only one leaks.')
    await say(page, null)
    await page.find('form.reason').trigger('submit')
    await settle(page)
    expect(page.find('form.reason').exists(), 'with the right it is sent').toBe(false)
  })

  it('stay in the two other forms on a finding, without their buttons', async () => {
    const finding = review(41).findings.find(one => one.seq === 9)!
    const block = { kind: 'finding', finding_seq: 9, title: 'One', text: 'Words.' } as unknown as DraftSection
    const settled = {
      ...finding, continues_review_id: 40, continues_round: 1, round_status: 'accepted' as const,
    }
    for (const [props, open, send] of [
      [{ finding }, 'Regrade', `Regrade ${finding.key}`],
      [{ finding: settled }, 'Accept their reason', 'Accept it'],
    ] as const) {
      const page = await shown(FindingCall, {
        props: { ...props, sections: [block], draftStatus: 'ready', working: false },
      })
      await press(page, open)
      expect(has(page, send)).toBe(true)
      await say(page, WHY)
      expect(has(page, send)).toBe(false)
      expect(has(page, 'Cancel'), 'the form is still open').toBe(true)
      await say(page, null)
    }
  })

  it('stay in the notes on a draft and on a finding', async () => {
    const draft = await shown(Draft, { route: '/reviews/17/draft' })
    await press(draft, 'Send back with a note')
    await draft.find('textarea#send-back-note').setValue('Shorten F2.')
    await press(draft, 'Ticket what is left, and sign off')
    await say(draft, WHY)
    expect(has(draft, 'Send back')).toBe(false)
    expect(has(draft, 'Ticket it and sign off')).toBe(false)
    expect((draft.find('textarea#send-back-note').element as HTMLTextAreaElement).value).toBe('Shorten F2.')
    await say(draft, null)

    const findings = await shown(Findings, { route: '/reviews/41/findings' })
    await press(findings, 'Edit wording')
    await findings.find('#rewrite-title').setValue('My heading')
    await say(findings, WHY)
    expect(has(findings, 'Post it in my words')).toBe(false)
    expect((findings.find('#rewrite-title').element as HTMLInputElement).value).toBe('My heading')
  })
})

describe('what a Mac without the right may do', () => {
  it('asks the session, starts a review and takes a follow-up question', async () => {
    const page = await answered(FOLLOW)
    await say(page, WHY)
    expect(page.find('[data-testid="accept-follow_up"]').exists()).toBe(true)
    expect(page.find('[data-testid="dismiss-follow_up"]').exists()).toBe(false)

    const inbox = await shown(Inbox)
    expect(has(inbox, 'Start')).toBe(true)
  })
})

describe('asking again', () => {
  it('counts a change refused for the right, and no other refusal', async () => {
    useDeskSource('api')
    const refuse = (code: string, status: number) =>
      vi.stubGlobal('fetch', vi.fn(() => Promise.resolve(new Response(
        JSON.stringify({ code, message: WHY, field: null, expected: null }), { status }))))
    const before = signOffsRefused.value
    refuse('not_the_developer', 401)
    await useReviewDesk().requestNitTicket(17)
    expect(signOffsRefused.value).toBe(before)
    refuse('no_sign_off_right', 403)
    await useReviewDesk().requestNitTicket(17)
    expect(signOffsRefused.value).toBe(before + 1)
    expect(useNoSignOff().value, 'the refusal alone hides nothing').toBeUndefined()
  })

  /* The app of this environment runs the sign-in plugin, which asks every 5 seconds otherwise. */
  it('asks who is signed in at once after such a refusal, and then says why', async () => {
    useDeskSource('api')
    let asked = 0
    vi.stubGlobal('fetch', vi.fn((url: unknown, init?: RequestInit) => {
      if (String(url).endsWith('/developer')) {
        asked += 1
        return Promise.resolve(new Response(JSON.stringify(
          { developer: true, ended: false, app: true, no_sign_off: WHY })))
      }
      if ((init?.method ?? 'GET') === 'GET') return Promise.resolve(new Response('[]'))
      return Promise.resolve(new Response(JSON.stringify(
        { code: 'no_sign_off_right', message: WHY, field: null, expected: null }), { status: 403 }))
    }))
    await useReviewDesk().requestNitTicket(17)
    await new Promise(done => setTimeout(done, 20))
    expect(asked).toBe(1)
    expect(useNoSignOff().value).toBe(WHY)
  })
})

/*
 * **No button is forgotten.** The changes that need the right are read off the server's own list,
 * and whatever draws a control for one of them looks at the right.
 */
describe('every change that the server refuses without the right', () => {
  const routes = readFileSync(resolve('../crates/server/src/route.rs'), 'utf8')
  const lower = (name: string) => name[0]!.toLowerCase() + name.slice(1)
  /** The operations that are not a `GET`, from the routes. */
  const changes = [...routes.matchAll(/Operation::(\w+)[^=]*=>\s*\{?\s*(?:format!\()?"(GET|POST|PUT|PATCH|DELETE) \//g)]
    .filter(one => one[2] !== 'GET').map(one => lower(one[1]!))
  const rule = /fn needs_sign_off_right[\s\S]*?\n {4}\}/.exec(routes)![0]
  const free = [...rule.matchAll(/Operation::(\w+)/g)].map(one => lower(one[1]!))
  const needRight = changes.filter(one => !free.includes(one) && one !== 'signIn')

  /** The buttons are in the component named. */
  const DRAWN_BY: Record<string, string[]> = {
    'pages/reviews/[id]/findings.vue': ['components/FindingCall.vue'],
    'pages/rules.vue': ['components/RuleProposal.vue', 'components/StaleRule.vue'],
  }
  const app = resolve('app')
  const files = readdirSync(app, { recursive: true, encoding: 'utf8' }).filter(one => one.endsWith('.vue'))
  const source = (file: string) => readFileSync(join(app, file), 'utf8')

  it('is one the page knows by the same name', () => {
    expect([...free].sort()).toEqual(['askSession', 'requestFreshSession', 'startReview'])
    expect(needRight).toHaveLength(20)
    const known = readFileSync(join(app, 'composables/useReviewDesk.ts'), 'utf8')
    expect(needRight.filter(one => !known.includes(`async function ${one}(`))).toEqual([])
  })

  it('has its button where the right is looked at', () => {
    const places = files.filter(file => needRight.some(one => source(file).includes(`desk.${one}(`)))
    expect(places.length).toBeGreaterThan(8)
    for (const place of places) {
      for (const file of DRAWN_BY[place] ?? [place]) {
        expect(source(file), file).toContain('useNoSignOff()')
      }
    }
  })
})

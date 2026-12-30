// @vitest-environment nuxt
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import { mountSuspended } from '@nuxt/test-utils/runtime'
import { flushPromises, type VueWrapper } from '@vue/test-utils'

import RemoveReview from '../app/components/RemoveReview.vue'
import TakenBy from '../app/components/TakenBy.vue'
import { resetDesk } from '../app/composables/useReviewDesk'
import { loadSource, sampleBackend } from '../app/data/sample'
import type { ReviewDetail } from '../app/types/desk'

/* Who has a review, and releasing it. The rules are the store's: `tests/taking.rs`. */

const TAKEN = { id: 4, mac_name: 'Laptop', project: 'bakery', workspace: '9f2c1a7b', session: 's-b', taken_at: '2026-10-08T09:30:00Z' }
const LATER = { ...TAKEN, id: 5, mac_name: 'Studio' }

const ID = loadSource().reviews[0]!.review.id

/** Start the desk again, with this review taken by somebody or by nobody. */
async function deskWith(taken: ReviewDetail['taken']) {
  const [first] = structuredClone(loadSource().reviews)
  await resetDesk({ reviews: [{ ...first!, taken }] })
}

/** The review as the desk holds it now. */
const now = () => sampleBackend().getReview(ID)

beforeEach(() => deskWith(TAKEN))
afterEach(() => resetDesk())

async function settle() {
  for (let round = 0; round < 10; round += 1) {
    await new Promise(resolve => setTimeout(resolve, 0))
    await flushPromises()
  }
}

function button(page: VueWrapper, label: string) {
  return page.findAll('button').find(one => one.text() === label)
}

async function askAndRelease(page: VueWrapper) {
  await button(page, 'Release it')!.trigger('click')
  await settle()
  await button(page, `Release review ${ID}`)!.trigger('click')
  await settle()
}

describe('who has a review', () => {
  it('draws nothing when nobody took it', async () => {
    await deskWith(null)
    const page = await mountSuspended(TakenBy, { props: { detail: await now() } })
    expect(page.find('[data-testid=taken-by]').exists()).toBe(false)
  })

  it('names the Mac, and releases it on the second press', async () => {
    const page = await mountSuspended(TakenBy, { props: { detail: await now() } })
    expect(page.text()).toContain('Taken on Laptop')
    expect(page.text()).toContain('bakery/9f2c1a7b')
    await button(page, 'Release it')!.trigger('click')
    await settle()
    expect((await now()).taken, 'the first press only asks').toEqual(TAKEN)

    await button(page, `Release review ${ID}`)!.trigger('click')
    await settle()
    expect((await now()).taken).toBeNull()

    await page.setProps({ detail: await now() })
    expect(page.text()).toContain('Released.')
    expect(page.text()).not.toContain('Taken on')
  })

  it('shows the session of a dispatcher outside Allele', async () => {
    await deskWith({ ...TAKEN, project: null, workspace: null })
    const page = await mountSuspended(TakenBy, { props: { detail: await now() } })
    expect(page.text()).toContain('s-b')
  })

  it('says where to switch signing off on, in place of the button', async () => {
    const MAY_NOT = 'Laptop may not sign off. You can allow that in Millryte on the Mac with the records.'
    const detail = { ...await now(), release_refused: MAY_NOT }
    const page = await mountSuspended(TakenBy, { props: { detail } })
    expect(page.find('.refused').text()).toBe(MAY_NOT)
    expect(page.findAll('button')).toHaveLength(0)
  })

  it('releases nothing when somebody else took it since the page was read', async () => {
    const page = await mountSuspended(TakenBy, { props: { detail: await now() } })
    await deskWith(LATER)
    await askAndRelease(page)
    expect((await now()).taken).toEqual(LATER)
    expect(page.text()).toContain('it was taken on Studio since')
  })

  it('drops the question when the page is read again and shows another holder', async () => {
    const page = await mountSuspended(TakenBy, { props: { detail: await now() } })
    await button(page, 'Release it')!.trigger('click')
    await deskWith(LATER)
    await page.setProps({ detail: await now() })
    expect(button(page, `Release review ${ID}`)).toBeUndefined()
    expect(button(page, 'Release it')).toBeDefined()
  })

  it('offers no delete while it is taken', async () => {
    const read = await now()
    const detail: ReviewDetail = {
      ...read,
      brief: null,
      findings: [],
      draft_status: null,
      review: { ...read.review, github_review_id: null },
    }
    const page = await mountSuspended(RemoveReview, { props: { detail } })
    expect(page.text()).toContain('Release it before you delete it.')
    expect(button(page, 'Delete it')).toBeUndefined()
    await page.setProps({ detail: { ...detail, taken: null } })
    expect(button(page, 'Delete it')).toBeDefined()
  })
})

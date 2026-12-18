// @vitest-environment nuxt
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { mountSuspended } from '@nuxt/test-utils/runtime'
import { flushPromises, type VueWrapper } from '@vue/test-utils'

import { resetDesk } from '../app/composables/useReviewDesk'

import Findings from '../app/pages/reviews/[id]/findings.vue'

vi.setConfig({ testTimeout: 20_000 })

/**
 * Sample review 15 carries the synthetic run, and its F1 cites E-12 and E-14: two requests,
 * no screenshot. That is S22b's case on the page; S22's picture is `findingProof`'s unit test
 * and the browser check on the real run. Review 41 has no run.
 */
const WITH_RUN = 15
const WITHOUT_RUN = 41

async function settle(page: VueWrapper) {
  for (let round = 0; round < 40; round += 1) {
    await new Promise(resolve => setTimeout(resolve, 0))
    await flushPromises()
    await page.vm.$nextTick()
  }
}

async function findings(id: number) {
  const page = await mountSuspended(Findings, { route: `/reviews/${id}/findings` })
  await settle(page)
  return page
}

describe('a finding with its proof from the evidence run (DEV-1553)', () => {
  beforeEach(async () => {
    await resetDesk()
  })

  it('draws the requests F1 cites as records under its code, and no picture', async () => {
    const page = await findings(WITH_RUN)
    const proof = page.find('[data-testid="finding-proof"]')
    expect(proof.exists()).toBe(true)
    const records = proof.findAll('[data-testid="finding-record"]')
    expect(records.map(record => record.find('.record-id').text())).toEqual(['E-12', 'E-14'])
    expect(records[0]!.text()).toContain('→ 422')
    expect(proof.find('[data-testid="finding-shot"]').exists()).toBe(false)
  })

  it('opens the run page at the first id it cites', async () => {
    const page = await findings(WITH_RUN)
    expect(page.find('[data-testid="finding-proof-open"]').attributes('href'))
      .toBe('https://claude.ai/artifact/example-evidence-page#E-12')
  })

  it('reads Ran on a finding that cites the run', async () => {
    const page = await findings(WITH_RUN)
    expect(page.find('#row-1 .basis').text()).toBe('Ran')
  })

  it('draws no proof on a review with no run', async () => {
    const page = await findings(WITHOUT_RUN)
    expect(page.find('[data-testid="finding-proof"]').exists()).toBe(false)
    expect(page.find('[data-testid="finding-pictured"]').exists()).toBe(false)
  })
})

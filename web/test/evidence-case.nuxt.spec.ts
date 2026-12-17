// @vitest-environment nuxt
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { mountSuspended } from '@nuxt/test-utils/runtime'
import { flushPromises, type VueWrapper } from '@vue/test-utils'

import { resetDesk } from '../app/composables/useReviewDesk'
import sample from '../app/data/evidence.json'

import Understand from '../app/pages/reviews/[id]/understanding.vue'

vi.setConfig({ testTimeout: 20_000 })

/**
 * Sample review 15 carries the synthetic run and records no criteria of its own; its brief
 * is the old kind, which draws no rail, so the rail's run bands are `caseBands`'s unit test.
 * Review 41, the one structured brief, mirrors the contract example and has no run.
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

async function understand(id: number) {
  const page = await mountSuspended(Understand, { route: `/reviews/${id}/understanding` })
  await settle(page)
  return page
}

const flows = (sample as unknown as { flows: unknown[] }).flows.length
const drifts = (sample as unknown as { trace_notes: { kind: string }[] }).trace_notes
  .filter(note => note.kind !== 'consistent').length

describe('Understanding with an evidence run (DEV-1552, S21)', () => {
  beforeEach(async () => {
    await resetDesk()
  })

  it('gives each criterion a Proof cell with its evidence ids', async () => {
    const page = await understand(WITH_RUN)
    const proofs = page.findAll('[data-testid="criterion-proof"]')
    expect(proofs).toHaveLength(4)
    expect(proofs[0]!.text()).toContain('E-5')
    expect(page.find('#ticket-against-what-was-built').text()).toContain('met in the evidence run')
  })

  it('draws one Workflows card per flow, with thumbnails captioned by id in sample mode', async () => {
    const page = await understand(WITH_RUN)
    expect(page.findAll('[data-testid="flow-card"]')).toHaveLength(flows)
    const shot = page.find('[data-testid="flow-shot"]')
    expect(shot.find('img').exists()).toBe(false)
    expect(shot.find('.caption').text()).toMatch(/^E-\d+/)
  })

  it('draws a Spec against ticket row per drift', async () => {
    const page = await understand(WITH_RUN)
    expect(page.findAll('[data-testid="spec-drift"]')).toHaveLength(drifts)
  })

  it('appends what the run did not reach to Not verified, marked as the run\'s', async () => {
    const page = await understand(WITH_RUN)
    const run = page.find('[data-testid="not-verified-run"]')
    expect(run.text()).toContain('From the evidence run')
  })

  it('draws none of it for a review with no run', async () => {
    const page = await understand(WITHOUT_RUN)
    expect(page.find('[data-testid="workflows"]').exists()).toBe(false)
    expect(page.find('[data-testid="spec-against-ticket"]').exists()).toBe(false)
    expect(page.find('[data-testid="criterion-proof"]').exists()).toBe(false)
    expect(page.find('[data-testid="not-verified-run"]').exists()).toBe(false)
    expect(page.find('nav[aria-label="On this tab"]').text()).not.toContain('Workflows')
  })
})

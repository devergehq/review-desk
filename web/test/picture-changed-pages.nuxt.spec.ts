// @vitest-environment nuxt
import { beforeEach, describe, expect, it, vi } from 'vitest'
import { mountSuspended } from '@nuxt/test-utils/runtime'
import { flushPromises, type VueWrapper } from '@vue/test-utils'
import type { Component } from 'vue'

import { resetDesk } from '../app/composables/useReviewDesk'
import Draft from '../app/pages/reviews/[id]/draft.vue'
import Findings from '../app/pages/reviews/[id]/findings.vue'
import Understanding from '../app/pages/reviews/[id]/understanding.vue'

import type { Brief, DraftDetail, EvidenceRun, ReviewDetail } from '../app/types/desk'

vi.setConfig({ testTimeout: 20_000 })

/**
 * **The whole pages, from the answer of the server to the words** (DEV-2006): that each page
 * hands on what the run says of its files. The pictures themselves are `picture-changed`.
 */
const REVIEW = 15
const STRUCTURED = 41
const CHANGED = 'This picture may have been replaced by a later run.'
const NOT_CHECKED = 'Review Desk could not check whether this picture has changed.'

const says = vi.hoisted(() => ({
  brief: undefined as unknown,
  files: { files_that_may_have_changed: [] as string[], files_not_checked: [] as string[] },
}))

vi.mock('../app/data/sample', async (original) => {
  const actual = await original<typeof import('../app/data/sample')>()
  return {
    ...actual,
    sampleBackend: () => {
      const backend = actual.sampleBackend()
      return {
        ...backend,
        getReview: async (id: number): Promise<ReviewDetail> => {
          const detail = await backend.getReview(id)
          return {
            ...detail,
            ...(says.brief === undefined ? {} : { brief: says.brief as Brief | null }),
            findings: detail.findings.map(finding => ({ ...finding, evidence_ids: ['E-2', 'E-3', 'E-5'] })),
          }
        },
        getEvidenceRun: async (id: number, run: number): Promise<EvidenceRun> =>
          ({ ...await backend.getEvidenceRun(id, run), ...says.files }),
        getDraft: async (id: number): Promise<DraftDetail> => ({
          ...await backend.getDraft(id),
          screenshots: [true, null, false].map((may_have_changed, n) => ({
            finding_seq: 1, id: `E-${n + 1}`, run: 1, head_sha: '1c94be7', caption: 'Cart', file: `shots/${n}.png`,
            asset_path: `pr-1/${n}.png`, raw_url: `https://example.com/${n}.png`, page_url: null, refused: null, may_have_changed,
          })),
        }),
      }
    },
  }
})

async function open(page: Component, tab: string) {
  const shown = await mountSuspended(page, { route: `/reviews/${REVIEW}/${tab}` })
  for (let round = 0; round < 40; round += 1) {
    await new Promise(resolve => setTimeout(resolve, 0))
    await flushPromises()
    await shown.vm.$nextTick()
  }
  return shown
}

/** The sentence under each picture, by the picture's id. */
function notes(page: VueWrapper, picture: string): Record<string, string> {
  return Object.fromEntries(page.findAll(`[data-testid="${picture}"]`).flatMap((shot) => {
    const note = shot.find('[data-testid="shot-changed"]')
    return note.exists() ? [[shot.find('.id, .bar').text().match(/E-\d+/)![0], note.text()]] : []
  }))
}

describe('the pages say which picture may show a later run (DEV-2006)', () => {
  beforeEach(async () => {
    says.brief = undefined
    says.files = {
      files_that_may_have_changed: ['shots/f1-apply-code-01.png'],
      files_not_checked: ['shots/f1-apply-code-02.png'],
    }
    await resetDesk()
  })

  for (const kind of ['no brief', 'an old brief', 'a structured brief']) {
    it(`on Understanding, with ${kind}`, async () => {
      if (kind === 'no brief') says.brief = null
      if (kind === 'a structured brief') {
        const { sampleBackend } = await import('../app/data/sample')
        says.brief = (await sampleBackend().getReview(STRUCTURED)).brief
      }
      const page = await open(Understanding, 'understanding')
      expect(notes(page, 'flow-shot')).toEqual({ 'E-2': CHANGED, 'E-3': NOT_CHECKED })
    })
  }

  it('on Findings', async () => {
    const page = await open(Findings, 'findings')
    expect(notes(page, 'finding-shot')).toEqual({ 'E-2': CHANGED, 'E-3': NOT_CHECKED })
  })

  it('on Draft, under the check of the screenshots', async () => {
    const page = await open(Draft, 'draft')
    expect(page.findAll('[data-testid="shot-changed"]').map(line => line.text()))
      .toEqual([`E-1: ${CHANGED}`, `E-2: ${NOT_CHECKED}`])
  })
})

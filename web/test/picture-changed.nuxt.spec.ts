// @vitest-environment nuxt
import { describe, expect, it } from 'vitest'
import { mockNuxtImport, mountSuspended } from '@nuxt/test-utils/runtime'

import CaseWorkflows from '../app/components/CaseWorkflows.vue'
import FindingProof from '../app/components/FindingProof.vue'

import type { EvidenceDocument } from '../app/types/desk'

mockNuxtImport('useReviewDesk', () => () => ({
  evidenceFile: (_review: number, _run: number, path: string | null) => (path ? `/files/${path}` : null),
}))

const SAYS = 'This picture may have been replaced by a later run.'

/** Two screens of one flow. The card draws the small version, the finding the whole one. */
const document = {
  flows: [{ id: 'f1', title: 'Apply a code', run: 1 }],
  matrix: [],
  evidence: ['E-1', 'E-2'].map((id, step) => ({
    id, kind: 'screenshot', flow: 'f1', step, run: 1, caption: `Screen ${id}`,
    file: `shots/${id}.png`, thumb: `thumbs/${id}.png`, shot: 'viewport',
  })),
} as unknown as EvidenceDocument

describe('a picture that may show a later run (DEV-2006)', () => {
  for (const changed of ['shots/E-2.png', 'thumbs/E-2.png']) {
    it(`says so under that screen of a flow, and under no other: ${changed}`, async () => {
      const page = await mountSuspended(CaseWorkflows, {
        props: { reviewId: 3, run: 1, document, changed: [changed] },
      })
      const screens = page.findAll('[data-testid="flow-shot"]')
      expect(screens.map(screen => screen.text().includes(SAYS))).toEqual([false, true])
      expect(page.findAll('img')).toHaveLength(2)
    })
  }

  it('says so under the finding it proves', async () => {
    const proof = await mountSuspended(FindingProof, {
      props: { reviewId: 3, run: 1, document, changed: ['shots/E-2.png'], ids: ['E-1', 'E-2'] },
    })
    const shots = proof.findAll('[data-testid="finding-shot"]')
    expect(shots.map(shot => shot.text().includes(SAYS))).toEqual([false, true])
  })

  it('says under every picture when that could not be checked', async () => {
    const NOT_CHECKED = 'Review Desk could not check whether this picture has changed.'
    const props = { reviewId: 3, run: 1, document, changed: null }
    const page = await mountSuspended(CaseWorkflows, { props })
    const proof = await mountSuspended(FindingProof, { props: { ...props, ids: ['E-1'] } })
    expect(page.findAll('[data-testid="shot-changed"]').map(note => note.text())).toEqual([NOT_CHECKED, NOT_CHECKED])
    expect(proof.find('[data-testid="shot-changed"]').text()).toBe(NOT_CHECKED)
  })

  it('says nothing when no file changed', async () => {
    const page = await mountSuspended(CaseWorkflows, {
      props: { reviewId: 3, run: 1, document, changed: [] },
    })
    expect(page.text()).not.toContain(SAYS)
  })
})

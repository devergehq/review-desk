// @vitest-environment nuxt
import { describe, expect, it } from 'vitest'
import { mockNuxtImport, mountSuspended } from '@nuxt/test-utils/runtime'

import FindingProof from '../app/components/FindingProof.vue'

import type { EvidenceDocument } from '../app/types/desk'

/** A desk that serves files, as it does off sample mode, so the picture is an `<img>`. */
mockNuxtImport('useReviewDesk', () => () => ({
  evidenceFile: (reviewId: number, run: number, path: string | null) =>
    path ? `/api/v1/reviews/${reviewId}/evidence/${run}/files/${path}` : null,
}))

const document = {
  evidence: [{ id: 'E-7', kind: 'screenshot', run: 2, caption: 'The cart', file: 'shots/cart.png', shot: 'viewport' }],
} as unknown as EvidenceDocument

describe('a cited screenshot whose file is gone (DEV-1553)', () => {
  it('draws the picture from the run, then says the file is no longer here and keeps the link', async () => {
    const proof = await mountSuspended(FindingProof, {
      props: { reviewId: 3, run: 2, document, changed: null, ids: ['E-7'], page: 'https://claude.ai/artifact/run' },
    })
    const img = proof.find('img')
    expect(img.attributes('src')).toBe('/api/v1/reviews/3/evidence/2/files/shots/cart.png')
    expect(proof.find('[data-testid="shot-changed"]').exists()).toBe(true)
    await img.trigger('error')
    expect(proof.find('[data-testid="shot-changed"]').exists(), 'one message is enough').toBe(false)
    expect(proof.find('[data-testid="finding-shot-missing"]').text()).toBe('File no longer on this machine')
    expect(proof.find('[data-testid="finding-proof-open"]').attributes('href')).toBe('https://claude.ai/artifact/run#E-7')
  })
})

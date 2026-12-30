// @vitest-environment nuxt
import { describe, expect, it } from 'vitest'
import { mockNuxtImport, mountSuspended } from '@nuxt/test-utils/runtime'

import CaseWorkflows from '../app/components/CaseWorkflows.vue'
import FindingProof from '../app/components/FindingProof.vue'

import { pictureNote, type ChangedFiles } from '../app/utils/evidence'

import type { EvidenceDocument } from '../app/types/desk'

mockNuxtImport('useReviewDesk', () => () => ({
  evidenceFile: (_review: number, _run: number, path: string | null) => (path ? `/files/${path}` : null),
}))

const SAYS = 'This picture may have been replaced by a later run.'
const NOT_CHECKED = 'Review Desk could not check whether this picture has changed.'

/** Screens of one flow: two with the same file name in other folders, and one without a whole picture. */
const FILES = {
  'E-1': { file: 'a/cart.png', thumb: 'thumbs/a.png' },
  'E-2': { file: 'b/cart.png', thumb: 'thumbs/b.png' },
  'E-3': { thumb: 'thumbs/c.png' },
}
const document = {
  flows: [{ id: 'f1', title: 'Apply a code', run: 1 }],
  matrix: [],
  evidence: Object.entries(FILES).map(([id, files], step) => ({
    id, kind: 'screenshot', flow: 'f1', step, run: 1, caption: `Screen ${id}`, shot: 'viewport', ...files,
  })),
} as unknown as EvidenceDocument

const VIEWS = [
  { name: 'a screen of a flow', view: CaseWorkflows, picture: 'flow-shot', props: {} },
  { name: 'the proof of a finding', view: FindingProof, picture: 'finding-shot', props: { ids: Object.keys(FILES) } },
]

describe('a picture that may show a later run (DEV-2006)', () => {
  for (const { name, view, picture, props } of VIEWS) {
    const notes = async (changed: string[], unknown: string[] = []) => {
      const page = await mountSuspended(view as typeof FindingProof, {
        props: {
          reviewId: 3, run: 1, document, ids: [], ...props,
          changed: { files_that_may_have_changed: changed, files_not_checked: unknown },
        },
      })
      return page.findAll(`[data-testid="${picture}"]`).map((shot) => {
        const note = shot.find('[data-testid="shot-changed"]')
        if (note.exists()) expect(note.element.closest('[aria-hidden]'), 'read out as well').toBeNull()
        return note.exists() ? note.text() : null
      })
    }

    it(`says so under ${name}, and under no other`, async () => {
      expect(await notes(['b/cart.png'])).toEqual([null, SAYS, null])
      expect(await notes([])).toEqual([null, null, null])
    })

    it(`goes by the whole picture for ${name}, and by the small one only without it`, async () => {
      expect(await notes(['thumbs/a.png', 'thumbs/b.png', 'thumbs/c.png'])).toEqual([null, null, SAYS])
    })

    it(`says under ${name} which one could not be checked`, async () => {
      expect(await notes(['b/cart.png'], ['a/cart.png'])).toEqual([NOT_CHECKED, SAYS, null])
    })
  }

  it('was not checked when an older server says nothing of it', () => {
    expect(pictureNote('a/cart.png', {} as ChangedFiles)).toBe(NOT_CHECKED)
  })

  it('says nothing more under a picture that does not load', async () => {
    const page = await mountSuspended(CaseWorkflows, { props: { reviewId: 3, run: 1, document, changed: null } })
    expect(page.findAll('[data-testid="shot-changed"]')).toHaveLength(3)
    await page.find('img').trigger('error')
    expect(page.findAll('[data-testid="shot-changed"]')).toHaveLength(2)
  })
})

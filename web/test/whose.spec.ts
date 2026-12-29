import { beforeEach, expect, it, vi } from 'vitest'
import { effectScope } from 'vue'

import { resetDesk, useReviewDesk } from '../app/composables/useReviewDesk'

/*
 * **No control waits for GitHub** — DEV-2124. The header asks whose the pull request is on every
 * tab, and a write is done once the page has been read again. GitHub's answer is not part of
 * that: it can take 15 seconds, and no write here changes it.
 */

const github = vi.hoisted(() => ({ asked: 0, answers: true }))

vi.mock('../app/data/sample', async (original) => {
  const actual = await original<typeof import('../app/data/sample')>()
  return {
    ...actual,
    sampleBackend: () => {
      const backend = actual.sampleBackend()
      return {
        ...backend,
        getWhosePullRequest: async (id: number) => {
          github.asked += 1
          if (!github.answers) await new Promise(() => {})
          return backend.getWhosePullRequest(id)
        },
      }
    },
  }
})

const INVOICES = 15

beforeEach(async () => {
  await resetDesk()
  github.asked = 0
  github.answers = true
})

it('a write is done while GitHub has not said whose the pull request is', async () => {
  const scope = effectScope()
  const desk = scope.run(() => useReviewDesk())!
  const whose = scope.run(() => desk.whose(INVOICES))!
  await vi.waitFor(() => expect(whose.data.value?.whose).toBe('somebody_elses'))

  github.answers = false
  const written = desk.dismissReview(INVOICES, 'It is not needed any more.')
  const done = await Promise.race([
    written.then(result => (result.ok ? 'done' : result.error.message)),
    new Promise(resolve => setTimeout(() => resolve('still waiting'), 2000)),
  ])

  expect(done).toBe('done')
  expect(github.asked, 'it is asked again all the same').toBe(2)
  expect(whose.data.value?.whose, 'the last answer stays').toBe('somebody_elses')
  scope.stop()
})

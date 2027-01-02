import { writeFileSync } from 'node:fs'
import { join } from 'node:path'

import { cli, fresh, scratch, seedReadyDraft, serve, signedIn, stop, type Serving } from './harness'
import { expect, test } from './test'

/*
 * DEV-2343, in a real browser, because jsdom cannot draw: a diagram with an ordinary title is
 * drawn with that title, and one that is too long is shown as its text, with a note.
 * That mermaid never gets the long one is measured in `test/mermaid-figure.nuxt.spec.ts`.
 */
test.use({ storageState: { cookies: [], origins: [] } })

const STEPS = Array.from({ length: 1_400 }, (_, n) => `  S${n}["Tray ${n} goes in the oven"] --> S${n + 1}`)
const LONG = ['flowchart LR', ...STEPS].join('\n')

let desk: Serving
let reviewId: number

test.beforeAll(async () => {
  const database = fresh(scratch())
  ;({ reviewId } = seedReadyDraft(database, 'Bake the bread in trays'))
  const sections = join(scratch(), 'sections.json')
  writeFileSync(sections, JSON.stringify([{
    kind: 'prose',
    text: 'The approach fits the ticket.\n\n'
      + '```mermaid\n---\ntitle: The morning bake\n---\nflowchart LR\n  A[Flour] --> B[Bread]\n```\n\n'
      + `\`\`\`mermaid\n${LONG}\n\`\`\``,
  }]))
  cli(database, ['draft', 'put', '--review', String(reviewId), '--sections', sections])
  desk = await serve(database)
})
test.beforeEach(({ context }) => signedIn(context, desk))
test.afterAll(async () => {
  if (desk) await stop(desk)
})

test('a diagram with a title is drawn, and one that is too long is shown as text', async ({ page }) => {
  await page.goto(`${desk.url}reviews/${reviewId}/draft`)

  const drawing = page.locator('button.canvas svg')
  await expect(drawing).toHaveCount(1)
  await expect(drawing).toContainText('The morning bake')

  const note = page.getByText('This diagram is too long to draw.')
  await expect(note).toBeVisible()
  await expect(note).toContainText(`${LONG.length.toLocaleString('en-AU')} characters`)
  await expect(page.locator('figcaption + pre.fallback')).toContainText('Tray 1399 goes in the oven')
})

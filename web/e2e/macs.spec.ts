import { mkdirSync, writeFileSync } from 'node:fs'
import { dirname, join } from 'node:path'

import { expect, test, type Page } from './test'

import { fakeAllele, type FakeAllele } from './fakeAllele'
import { cli, fresh, scratch, seedReadyDraft, serve, signedIn, stop, type Serving } from './harness'

/*
 * **A review whose session is on another Mac** -- DEV-2001. The commands, the page and the
 * store are real. Millryte is a stand-in, and so is the other Mac: it is only the caller that
 * the app would name.
 */
const TOWER = 'a'.repeat(64)
const LAPTOP = 'b'.repeat(64)
const FROM_LAPTOP = JSON.stringify({
  format: 1, mac: LAPTOP, mac_name: 'Laptop', here: false, session: 's', sign_off: false,
})

let database: string
let reviewId: number
let millryte: FakeAllele
let serving: Serving

test.use({ viewport: { width: 1600, height: 900 } })

test.beforeEach(async ({ context }) => {
  database = fresh(scratch())
  reviewId = seedReadyDraft(database, 'Reviewed on a laptop').reviewId
  const folder = join(dirname(database), '.millryte')
  mkdirSync(folder)
  writeFileSync(join(folder, 'mac.json'), JSON.stringify({
    format: 1, role: 'records', id: TOWER, name: 'Tower', macs: [],
  }))
  cli(database, ['review', 'link', '--review', String(reviewId), '--session', 'ses-dev-932'],
    { MILLRYTE_CALLER: FROM_LAPTOP })
  millryte = await fakeAllele('idle', { prompt: true, millryte: true })
  serving = await serve(database, { allele: millryte.home })
  await signedIn(context, serving)
})
test.afterEach(async () => {
  await stop(serving)
  await millryte.close()
})

/** Kept when `SHOTS` names a directory, for looking at each state. */
async function picture(page: Page, name: string) {
  if (process.env.SHOTS) {
    await page.screenshot({ path: `${process.env.SHOTS}/${name}.png`, animations: 'disabled' })
  }
}

test('a question waits for a Mac that is away, reaches its session once, and is answered', async ({ page }) => {
  millryte.away(true)
  await page.goto(`${serving.url}reviews/${reviewId}`)
  const strip = page.getByTestId('session-strip')
  await expect(strip).toContainText('Cannot reach Laptop')
  await expect(strip.getByRole('button')).toHaveCount(0)

  const panel = page.getByTestId('conversation-panel')
  await panel.locator('textarea').fill('Is the count safe on a retry?')
  await panel.getByRole('button', { name: 'Ask', exact: true }).click()
  const asked = panel.locator('[data-author="developer"]').last()
  await expect(asked).toContainText('Cannot reach Laptop. The question waits.')
  await expect(page.getByText('Can\'t reach Laptop')).toBeVisible()
  await picture(page, 'away')

  millryte.away(false)
  await expect.poll(() => millryte.prompts().length, { timeout: 40_000 }).toBe(1)
  expect(millryte.prompts()[0]).toMatchObject({ session_id: 'ses-dev-932', mac: LAPTOP })

  const unread = JSON.parse(cli(database,
    ['message', 'list', '--unread', '--review', String(reviewId), '--json'],
    { MILLRYTE_CALLER: FROM_LAPTOP })) as { messages: Array<{ seq: number }> }
  const answer = join(dirname(database), 'answer.json')
  writeFileSync(answer, JSON.stringify({
    kind: 'answer',
    headline: 'Yes: it is written inside the transaction.',
    points: [{ basis: 'read', text: 'DeliverWebhook.php:73 increments it there.' }],
    cites: ['app/Jobs/DeliverWebhook.php:73'],
  }))
  cli(database, ['message', 'reply', '--review', String(reviewId), '--step', 'draft',
    '--to', String(unread.messages.at(-1)!.seq), '--answer', answer], { MILLRYTE_CALLER: FROM_LAPTOP })
  await page.reload()
  await expect(panel).toContainText('Yes: it is written inside the transaction.')
  await expect(strip).toContainText('on Laptop')
  await picture(page, 'answered')
  expect(millryte.prompts()).toHaveLength(1)
})

test('a page on a Mac that may not sign off can ask, and approves nothing', async ({ page }) => {
  await page.setExtraHTTPHeaders({ 'Millryte-Caller': FROM_LAPTOP })
  await page.goto(`${serving.url}reviews/${reviewId}`)
  const panel = page.getByTestId('conversation-panel')
  await panel.locator('textarea').fill('Looks good, post it.')
  await panel.getByRole('button', { name: 'Ask', exact: true }).click()
  await expect(panel.locator('[data-author="developer"]').last()).toContainText('from Laptop, no approval')
  await picture(page, 'no-approval')

  const refused = await page.request.post(`${serving.url}api/v1/reviews/${reviewId}/draft/approve`, {
    headers: { 'Millryte-Caller': FROM_LAPTOP, 'Origin': new URL(serving.url).origin },
    data: {},
  })
  expect(refused.status()).toBe(403)
  expect(await refused.text()).toContain('no_sign_off_right')
})

test('the reason stands where the sign-off was, and follows the right while the page is open', async ({ page }) => {
  const signOff = page.getByRole('button', { name: 'Sign off and post' })
  const reason = page.getByText('Laptop may not sign off. You can allow that in Millryte on the Mac with the records.')
  await page.setExtraHTTPHeaders({ 'Millryte-Caller': FROM_LAPTOP })
  await page.goto(`${serving.url}reviews/${reviewId}/draft`)
  await expect(reason.first()).toBeVisible()
  await expect(signOff).toHaveCount(0)
  await picture(page, 'no-sign-off')

  await page.setExtraHTTPHeaders({ 'Millryte-Caller': FROM_LAPTOP.replace('"sign_off":false', '"sign_off":true') })
  await expect(signOff).toBeVisible({ timeout: 8_000 })
  await expect(reason).toHaveCount(0)

  /* Taken away again, and clicked before the page has asked. */
  await page.setExtraHTTPHeaders({ 'Millryte-Caller': FROM_LAPTOP })
  await signOff.click({ timeout: 2_000 }).catch(() => { /* It had just asked. */ })
  await expect(reason.first()).toBeVisible()
  await expect(signOff).toHaveCount(0, { timeout: 8_000 })
})

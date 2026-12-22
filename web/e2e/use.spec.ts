import { readFileSync } from 'node:fs'

import { expect, test } from '@playwright/test'

import { ADDRESSES, type Addresses } from './harness'

/*
 * **A page says when somebody uses it, and says nothing by itself** — DEV-1643. The Millryte
 * app reads the answer to choose a quiet moment to update.
 */
const { empty } = JSON.parse(readFileSync(ADDRESSES, 'utf8')) as Addresses

test('typing and clearing reach the server, and an open page does not', async ({ page, request }) => {
  const health = async () => (await request.get(`${empty}health`)).json()

  await page.goto(empty)
  const link = page.getByRole('textbox', { name: 'Start a review' })
  await expect(link).toBeVisible()
  const before = await health()

  await page.waitForTimeout(1_500)
  expect((await health()).last_use).toBe(before.last_use)

  await link.pressSequentially('https://github.com/acme/portal/pull/412')
  await link.press('Tab')
  /* The report is sent after the key is handled, so it may land after this asks. */
  await expect.poll(async () => (await health()).last_use).not.toBe(before.last_use)

  /* The words were begun just after a report, so clearing them is what is said at once. */
  await page.reload()
  await link.fill('https://github.com/acme/portal/pull/412')
  await expect.poll(async () => (await health()).unsent).toBe(true)
  await link.fill('')
  await expect.poll(async () => (await health()).unsent).toBe(false)
})

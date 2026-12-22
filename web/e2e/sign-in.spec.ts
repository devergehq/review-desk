import { randomBytes } from 'node:crypto'

import { expect, test, type Page } from '@playwright/test'

import { fresh, scratch, serve, stop, type Serving } from './harness'

/*
 * **A sign-in link works when the page is already open** — DEV-1676. Run in Chrome and in
 * Safari's engine: opening the link there changes only the fragment, and the page has to hear it.
 */
test.use({ storageState: { cookies: [], origins: [] } })

let link: string
let desk: Serving

test.beforeEach(async () => {
  link = randomBytes(32).toString('hex')
  desk = await serve(fresh(scratch()), { link })
})
test.afterEach(() => stop(desk))

const pasted = 'https://github.com/acme/portal/pull/412'
const start = (page: Page) => page.getByRole('textbox', { name: 'Start a review' })
const cookie = async (page: Page) =>
  (await page.context().cookies()).find(one => one.name === 'rd_developer')?.value

/** Follow a link in this tab, as clicking it or pasting it in the address bar does. */
const follow = (page: Page, token: string) =>
  page.evaluate((hash) => {
    window.location.hash = hash
  }, `sign-in=${token}`)

/** Every address this tab still holds: the bar, the router's copy, and each step back. */
async function addresses(page: Page, back: number): Promise<string> {
  const held: string[] = []
  const read = async () => held.push(await page.evaluate(() =>
    window.location.href + JSON.stringify(window.history.state)))
  await read()
  /* The router writes its own copy back when it goes somewhere. */
  await page.getByRole('link', { name: 'Rules' }).first().click()
  await expect(page).toHaveURL(/\/rules$/)
  await read()
  for (let step = 0; step < back; step += 1) {
    await page.evaluate(() => window.history.back())
    await page.waitForTimeout(200)
    await read()
  }
  return held.join('\n')
}

test('a link opened with the page closed signs in and leaves no trace', async ({ page }) => {
  await page.goto(`${desk.url}#sign-in=${link}`)
  await expect(start(page)).toBeVisible()

  expect(await cookie(page)).toBeTruthy()
  await expect(page.getByText('You are signed in.')).toHaveCount(0)
  expect(await addresses(page, 1)).not.toContain(link)
})

test('a link opened with the page open signs in, keeps the words and leaves no trace', async ({ page }) => {
  await page.goto(desk.url)
  await start(page).fill(pasted)
  expect(await cookie(page)).toBeUndefined()

  await follow(page, link)
  await expect(page.getByText('You are signed in.')).toBeVisible()
  expect(await cookie(page)).toBeTruthy()
  await expect(start(page)).toHaveValue(pasted)

  await page.getByRole('button', { name: 'Close', exact: true }).click()
  await expect(page.getByText('You are signed in.')).toHaveCount(0)
  expect(await addresses(page, 2)).not.toContain(link)
})

test('a used link says so, and the sign-in stays', async ({ page, browser }) => {
  await page.goto(`${desk.url}#sign-in=${link}`)
  await expect(start(page)).toBeVisible()
  const signedIn = await cookie(page)
  await start(page).fill(pasted)

  const used = 'That sign-in link has been used or is not from this run of the server.'
  await follow(page, link)
  await expect(page.getByText(used)).toContainText('You are still signed in.')
  expect(await cookie(page)).toBe(signedIn)
  await expect(start(page)).toHaveValue(pasted)

  /* With the page closed too, and in a browser that never signed in. */
  const other = await (await browser.newContext()).newPage()
  await other.goto(`${desk.url}#sign-in=${link}`)
  await expect(other.getByText(used)).toBeVisible()
  await expect(other.getByText('You are still signed in.')).toHaveCount(0)
  await other.context().close()
})

test('the app answering for a stopped desk reads as not running', async ({ page }) => {
  await page.goto(desk.url)
  await start(page).fill(pasted)
  await page.route('**/api/v1/**', route => route.fulfill({
    status: 503,
    contentType: 'text/plain; charset=utf-8',
    body: 'Review Desk is not running. Start it from the Millryte menu.\n',
  }))

  await follow(page, link)
  const notice = page.getByText('Review Desk is not running. Start it from the Millryte menu.')
  await expect(notice).toBeVisible()
  await expect(start(page)).toHaveValue(pasted)

  await page.getByRole('link', { name: 'Rules' }).first().click()
  await expect(page.getByText('Review Desk is not running', { exact: true })).toBeVisible()
  await expect(page.getByText('Something else is answering')).toHaveCount(0)
})

test('a desk that never answers the link is said, not waited for', async ({ page }) => {
  await page.goto(desk.url)
  await start(page).fill(pasted)

  desk.process.kill('SIGSTOP')
  try {
    await follow(page, link)
    await expect(page.getByText('The sign-in did not reach Review Desk. Open a new link.'))
      .toBeVisible({ timeout: 8_000 })
    await expect(start(page)).toHaveValue(pasted)
  }
  finally {
    desk.process.kill('SIGCONT')
  }
})

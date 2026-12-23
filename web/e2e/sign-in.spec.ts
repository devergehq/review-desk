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

const used = 'That sign-in link has been used or is not from this run of the server.'

test('a used link says nothing to somebody signed in, and the sign-in stays', async ({ page, browser }) => {
  await page.goto(`${desk.url}#sign-in=${link}`)
  await expect(start(page)).toBeVisible()
  const signedIn = await cookie(page)
  await start(page).fill(pasted)

  await follow(page, link)
  await page.waitForTimeout(2_000)
  await expect(page.getByRole('button', { name: 'Close', exact: true })).toHaveCount(0)
  expect(await cookie(page)).toBe(signedIn)
  await expect(start(page)).toHaveValue(pasted)

  /* A browser that is not signed in is told, with the page closed and open. */
  const other = await (await browser.newContext()).newPage()
  await other.goto(`${desk.url}#sign-in=${link}`)
  await expect(other.getByText(used)).toBeVisible()
  await other.getByRole('button', { name: 'Close', exact: true }).click()
  await follow(other, link)
  await expect(other.getByText(used)).toBeVisible()
  await expect(other.locator('code', { hasText: 'review-desk serve' })).toBeVisible()
  await other.context().close()
})

test('a link the browser loads twice at once signs in, and no tab says it was used', async ({ page, context }) => {
  const second = await context.newPage()
  const answers: number[] = []
  for (const tab of [page, second]) {
    tab.on('response', (answer) => {
      if (answer.url().endsWith('/developer/sign-in')) answers.push(answer.status())
    })
    /* Both are sent before either is answered, so the loser has no cookie to show yet. */
    await tab.route('**/developer/sign-in', async (route) => {
      await new Promise(wait => setTimeout(wait, 300))
      await route.continue()
    })
  }
  await Promise.all([page, second].map(tab => tab.goto(`${desk.url}#sign-in=${link}`)))
  await expect.poll(() => answers.at(-1), { timeout: 5_000 }).toBe(200)
  await page.waitForTimeout(2_500)

  expect(await cookie(page)).toBeTruthy()
  for (const tab of [page, second]) {
    await expect(start(tab)).toBeVisible()
    await expect(tab.getByText('sign-in link')).toHaveCount(0)
  }
  /* One trade and one "signed in already", whatever was refused in between. */
  expect(answers.filter(status => status === 200)).toHaveLength(2)
  test.info().annotations.push({ type: 'answers', description: answers.join(' ') })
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

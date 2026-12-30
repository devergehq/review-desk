import { randomBytes } from 'node:crypto'

import { expect, test, type Page } from './test'

import { fresh, openAFreshReview, scratch, serve, stop, type Serving } from './harness'

/*
 * **A sign-in link works when the page is already open** — DEV-1676. Run in Chrome and in
 * Safari's engine: opening the link there changes only the fragment, and the page has to hear it.
 */
test.use({ storageState: { cookies: [], origins: [] } })

/*
 * **No test here needs another**: each starts a server and a store of its own. Saying so lets
 * CI give this file to two machines (`--shard`). With one worker they still run one by one,
 * which they need: most of them measure how long something takes.
 */
test.describe.configure({ mode: 'parallel' })

let link: string
let desk: Serving
let database: string

test.beforeEach(async () => {
  link = randomBytes(32).toString('hex')
  database = fresh(scratch())
  desk = await serve(database, { link })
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

/** Millryte answers in place of the desk: for this path, or for all of them. */
const millryteAnswers = (page: Page, path: string) =>
  page.route(path, route => route.fulfill({
    status: 503,
    headers: { 'Millryte-Says': 'not_done' },
    contentType: 'text/plain; charset=utf-8',
    body: 'Tower cannot be reached. Nothing was done.\n',
  }))
const notSignedIn = 'You are not signed in. Open Review Desk from the Millryte menu again.'

test('a link that Millryte answers for says so only to somebody who is not signed in', async ({ page }) => {
  await page.goto(desk.url)
  await millryteAnswers(page, '**/developer/sign-in')
  await follow(page, link)
  await expect(page.getByText(notSignedIn)).toBeVisible()

  /* The same link works once Millryte passes it on, and the next one it does not. */
  await page.unroute('**/developer/sign-in')
  await follow(page, link)
  await expect(page.getByText('You are signed in.')).toBeVisible()
  await page.getByRole('button', { name: 'Close', exact: true }).click()
  await millryteAnswers(page, '**/developer/sign-in')
  const asked = page.waitForResponse(answer => answer.url().endsWith('/api/v1/developer'))
  await follow(page, 'a'.repeat(64))
  await asked
  await page.waitForTimeout(500)
  await expect(page.getByText('You are not signed in.')).toHaveCount(0)
  await expect(page.getByText('Tower cannot be reached')).toHaveCount(0)
})

test('a link is answered in Millryte’s words while nobody can say who is signed in', async ({ page }) => {
  await page.goto(desk.url)
  await start(page).fill(pasted)
  await millryteAnswers(page, '**/api/v1/**')
  await follow(page, link)
  await expect(page.getByText('Tower cannot be reached. Nothing was done.').first()).toBeVisible()
  await expect(page.getByText('You are not signed in.')).toHaveCount(0)
  await expect(start(page)).toHaveValue(pasted)
})

test('an older link that gets no answer does not replace the word of a newer one', async ({ page }) => {
  await page.goto(desk.url)
  const older = 'a'.repeat(64)
  /* The older link is never answered. The newer one goes to the desk. */
  await page.route('**/developer/sign-in', route =>
    route.request().postData()?.includes(older) ? undefined : route.continue())

  await follow(page, older)
  await page.waitForTimeout(500)
  await follow(page, link)
  await expect(page.getByText('You are signed in.')).toBeVisible()

  await page.waitForTimeout(6_000)
  await expect(page.getByText('The sign-in did not reach')).toHaveCount(0)
  await expect(page.getByText('You are signed in.')).toBeVisible()
})

test('a refused link is not held against somebody an older link then signs in', async ({ page }) => {
  await page.goto(desk.url)
  await page.route('**/developer/sign-in', async (route) => {
    if (route.request().postData()?.includes(link)) await new Promise(wait => setTimeout(wait, 3_500))
    await route.continue()
  })
  await follow(page, link)
  await page.waitForTimeout(200)
  await follow(page, 'b'.repeat(64))
  await expect(page.getByText(used)).toBeVisible()

  await expect.poll(() => cookie(page), { timeout: 8_000 }).toBeTruthy()
  await expect(page.getByText(used)).toHaveCount(0, { timeout: 8_000 })
})

test('a proxy that answers 503 does not read as the app', async ({ page }) => {
  await page.goto(desk.url)
  await page.route('**/api/v1/**', route => route.fulfill({
    status: 503,
    contentType: 'text/html',
    body: '<html><body>503 Service Temporarily Unavailable</body></html>',
  }))
  await page.getByRole('link', { name: 'Rules' }).first().click()
  await expect(page.getByText('Something else is answering').first()).toBeVisible()
  await expect(page.getByText('Millryte')).toHaveCount(0)
})

const ended = (page: Page) => page.getByText('Your sign-in has ended.')

/** Stop the desk and start it again at the same address, as an update does. */
async function restart(gap = 0): Promise<string> {
  const { port } = new URL(desk.url)
  await stop(desk)
  await new Promise(wait => setTimeout(wait, gap))
  const token = randomBytes(32).toString('hex')
  desk = await serve(database, { link: token, port })
  return token
}

test('an open page says that a restart ended the sign-in, until it is signed in again', async ({ page, context }) => {
  await page.goto(`${desk.url}#sign-in=${link}`)
  await start(page).fill(pasted)
  await page.waitForTimeout(6_000)
  await expect(ended(page)).toHaveCount(0)

  const next = await restart()
  await expect(ended(page)).toBeVisible({ timeout: 8_000 })
  await expect(page.locator('code', { hasText: 'review-desk serve' })).toBeVisible()
  await expect(start(page)).toHaveValue(pasted)

  /* The app opens a tab of its own. The first one hears of it, and has its words. */
  const other = await context.newPage()
  await other.goto(`${desk.url}#sign-in=${next}`)
  await expect(start(other)).toBeVisible()
  await expect(ended(other)).toHaveCount(0)
  await expect(ended(page)).toHaveCount(0, { timeout: 8_000 })
  await expect(start(page)).toHaveValue(pasted)
})

test('a restart takes back "You are signed in." when nobody closed it', async ({ page }) => {
  await page.goto(desk.url)
  await follow(page, link)
  await expect(page.getByText('You are signed in.')).toBeVisible()
  await restart()
  await expect(ended(page)).toBeVisible({ timeout: 8_000 })
  await expect(page.getByText('You are signed in.')).toHaveCount(0)
})

test('it stays on the next page, and a page loaded after the restart says it too', async ({ page }) => {
  await page.goto(`${desk.url}#sign-in=${link}`)
  await expect(start(page)).toBeVisible()
  const next = await restart()
  await expect(ended(page)).toBeVisible({ timeout: 8_000 })
  await page.getByRole('link', { name: 'Rules' }).first().click()
  await expect(page).toHaveURL(/\/rules$/)
  await expect(ended(page)).toBeVisible()
  await page.reload()
  await expect(ended(page)).toBeVisible()

  await follow(page, next)
  await expect(page.getByText('You are signed in.')).toBeVisible()
  await expect(ended(page)).toHaveCount(0)
})

test('a desk that is down for a moment, and somebody who never signed in, are told nothing', async ({ page, browser }) => {
  const never = await (await browser.newContext()).newPage()
  await never.goto(desk.url)
  await page.goto(`${desk.url}#sign-in=${link}`)
  await expect(start(page)).toBeVisible()

  /* No answer, then the app's own words for a stopped tool. The sign-in still works after. */
  await page.route('**/api/v1/developer', route => route.abort())
  await page.waitForTimeout(6_000)
  await expect(ended(page)).toHaveCount(0)
  await page.unroute('**/api/v1/developer')
  await page.route('**/api/v1/developer', route => route.fulfill({
    status: 503, contentType: 'text/plain', body: 'Review Desk is not running. Start it from the Millryte menu.\n',
  }))
  await page.waitForTimeout(6_000)
  await expect(ended(page)).toHaveCount(0)

  await restart()
  await never.waitForTimeout(6_000)
  await expect(start(never)).toBeVisible()
  await expect(ended(never)).toHaveCount(0)
  await never.context().close()
})

test('an answer from before the sign-in does not undo it', async ({ page }) => {
  await page.goto(`${desk.url}#sign-in=${link}`)
  await expect(start(page)).toBeVisible()
  const next = await restart()
  await expect(ended(page)).toBeVisible({ timeout: 8_000 })

  /* The next question is asked before the link is opened, and answered after it. */
  let held = 0
  await page.route('**/api/v1/developer', async (route) => {
    if (held++ > 0) return route.continue()
    const answer = await route.fetch()
    await new Promise(wait => setTimeout(wait, 2_000))
    await route.fulfill({ response: answer })
  })
  await expect.poll(() => held, { timeout: 8_000 }).toBeGreaterThan(0)
  await follow(page, next)
  await expect(page.getByText('You are signed in.')).toBeVisible()
  for (let look = 0; look < 15; look += 1) {
    await page.waitForTimeout(200)
    expect(await ended(page).count()).toBe(0)
    expect(await says(page).count()).toBe(1)
  }
})

/*
 * **Whether you are signed in is always on the page** — DEV-1941: at the head of the sidebar,
 * and in the bar on a phone. It says neither when the desk does not answer.
 */
const says = (page: Page) => page.getByText('Signed in', { exact: true }).filter({ visible: true })
const saysNot = (page: Page) => page.getByRole('button', { name: 'Not signed in' })
const DEVELOPER = '**/api/v1/developer'

for (const [name, viewport] of [['wide', { width: 1440, height: 900 }], ['a phone', { width: 390, height: 844 }]] as const) {
  test(`every page says whether you are signed in, ${name}`, async ({ page, browser }) => {
    const { reviewId } = openAFreshReview(database, 'Give a scheduled export its own context')
    const paths = ['', 'rules', ...['', '/understanding', '/findings', '/draft', '/replies'].map(tab => `reviews/${reviewId}${tab}`)]
    const other = await (await browser.newContext({ viewport })).newPage()
    await page.setViewportSize(viewport)
    await page.goto(`${desk.url}#sign-in=${link}`)
    for (const path of paths) {
      await page.goto(`${desk.url}${path}`)
      await expect(says(page), path).toHaveCount(1)
      await expect(saysNot(page), path).toHaveCount(0)
      await other.goto(`${desk.url}${path}`)
      await expect(saysNot(other), path).toHaveCount(1)
      await expect(says(other), path).toHaveCount(0)
    }
    await other.context().close()
  })
}

test('"Not signed in" says how to sign in, and signing in takes that away', async ({ page }) => {
  await page.goto(desk.url)
  await start(page).fill(pasted)
  const how = page.getByText('To sign in, open the link that').filter({ visible: true })
  await expect(saysNot(page)).toHaveAttribute('aria-expanded', 'false')
  await expect(how).toHaveCount(0)
  await saysNot(page).click()
  await expect(how).toHaveText('To sign in, open the link that review-desk serve printed. '
    + 'A link works once: restart it for a new one.')
  await page.keyboard.press('Escape')
  await expect(how).toHaveCount(0)
  await expect(saysNot(page)).toBeFocused()
  await saysNot(page).click()
  await expect(how).toHaveCount(1)
  await start(page).click()
  await expect(how).toHaveCount(0)

  await saysNot(page).click()
  await follow(page, link)
  await expect(says(page)).toBeVisible()
  await expect(how).toHaveCount(0)
  await expect(saysNot(page)).toHaveCount(0)
  await expect(start(page)).toHaveValue(pasted)

  /* Nor does it come back by itself, when a restart ends that sign-in. */
  await restart()
  await expect(saysNot(page)).toBeVisible({ timeout: 8_000 })
  await expect(how).toHaveCount(0)
})

test('the way to sign in is not carried to the next page', async ({ page }) => {
  await page.goto(desk.url)
  await saysNot(page).click()
  await expect(saysNot(page)).toHaveAttribute('aria-expanded', 'true')
  /* By keyboard: a press outside the note closes it anyway. */
  await page.getByRole('link', { name: 'Rules' }).first().press('Enter')
  await expect(page).toHaveURL(/\/rules$/)
  await expect(saysNot(page)).toHaveAttribute('aria-expanded', 'false')
})

test('run by the app, it sends you to the Millryte menu', async ({ page }) => {
  await page.route(DEVELOPER, route => route.fulfill({ json: { developer: false, ended: false, app: true } }))
  await page.goto(desk.url)
  await saysNot(page).click()
  await expect(page.getByText('To sign in, click Review Desk in the Millryte menu.').filter({ visible: true })).toBeVisible()
})

test('after a restart an open page stops saying "Signed in", and says it again after a new link', async ({ page }) => {
  await page.goto(`${desk.url}#sign-in=${link}`)
  await start(page).fill(pasted)
  await expect(says(page)).toBeVisible()
  const next = await restart()
  await expect(saysNot(page)).toBeVisible({ timeout: 8_000 })
  await expect(says(page)).toHaveCount(0)
  await expect(start(page)).toHaveValue(pasted)
  await follow(page, next)
  await expect(says(page)).toBeVisible()
  await expect(start(page)).toHaveValue(pasted)
})

test('a desk that cannot be reached is said to be neither, however it fails', async ({ page }) => {
  await page.goto(`${desk.url}#sign-in=${link}`)
  await start(page).fill(pasted)
  await expect(says(page)).toBeVisible()
  const neither = async (within: number) => {
    await expect(says(page)).toHaveCount(0, { timeout: within })
    await expect(saysNot(page)).toHaveCount(0)
    await expect(start(page)).toHaveValue(pasted)
  }
  const back = async () => expect(says(page)).toBeVisible({ timeout: 12_000 })

  await page.route(DEVELOPER, route => route.abort())
  await neither(8_000)
  await page.unroute(DEVELOPER)
  await back()
  await page.route(DEVELOPER, route => route.fulfill({
    status: 503, contentType: 'text/plain', body: 'Review Desk is not running. Start it from the Millryte menu.\n',
  }))
  await neither(8_000)
  await page.unroute(DEVELOPER)
  await back()
  /* It takes the question and never answers. */
  desk.process.kill('SIGSTOP')
  try {
    await neither(13_000)
  }
  finally {
    desk.process.kill('SIGCONT')
  }
  await back()
})

test('a tab you come back to does not show what it said before', async ({ page }) => {
  await page.goto(`${desk.url}#sign-in=${link}`)
  await expect(says(page)).toBeVisible()
  const below = async () => (await page.getByRole('navigation', { name: 'Review Desk' }).boundingBox())!.y
  const stood = await below()
  const hide = (hidden: boolean) => page.evaluate((to) => {
    Object.defineProperty(document, 'hidden', { configurable: true, get: () => to })
    document.dispatchEvent(new Event('visibilitychange'))
  }, hidden)
  /* Each question waits here until the test lets it through. */
  const waiting: (() => void)[] = []
  await page.route(DEVELOPER, async (route) => {
    await new Promise<void>(done => waiting.push(done))
    await route.continue()
  })
  const answer = () => waiting.splice(0).forEach(go => go())

  /* One is asked, the tab is left, and the answer comes while nobody looks. */
  await page.evaluate(() => window.dispatchEvent(new Event('focus')))
  await expect.poll(() => waiting.length).toBeGreaterThan(0)
  await hide(true)
  expect(await says(page).count(), 'at once: a question without an answer clears it too, after five seconds').toBe(0)
  const late = page.waitForResponse(DEVELOPER)
  answer()
  await late
  await page.waitForTimeout(300)
  await hide(false)
  await page.waitForTimeout(500)
  expect(await says(page).count()).toBe(0)
  expect(await below(), 'the sidebar does not jump').toBe(stood)
  await expect.poll(() => waiting.length).toBeGreaterThan(0)
  answer()
  await expect(says(page)).toBeVisible()
})

/** Hold every question about the sign-in, oldest first, until the test settles it. */
async function questions(page: Page) {
  const held: ((how: 'answer' | 'fail') => void)[] = []
  await page.route(DEVELOPER, async (route) => {
    const how = await new Promise<'answer' | 'fail'>(done => held.push(done))
    await (how === 'answer' ? route.continue() : route.abort())
  })
  const ask = async () => {
    const before = held.length
    await page.evaluate(() => window.dispatchEvent(new Event('focus')))
    await expect.poll(() => held.length).toBeGreaterThan(before)
  }
  return { held, ask }
}

test('a question that fails after a newer one was answered changes nothing', async ({ page }) => {
  await page.goto(`${desk.url}#sign-in=${link}`)
  await expect(says(page)).toBeVisible()
  const { held, ask } = await questions(page)
  await ask()
  await ask()
  const answered = page.waitForResponse(DEVELOPER)
  held[1]!('answer')
  await answered
  await page.waitForTimeout(200)
  const failed = page.waitForEvent('requestfailed')
  held[0]!('fail')
  await failed
  await page.waitForTimeout(200)
  expect(await says(page).count()).toBe(1)
})

test('an answer asked for before the tab was left does not count after it', async ({ page }) => {
  await page.goto(`${desk.url}#sign-in=${link}`)
  await expect(says(page)).toBeVisible()
  const { held, ask } = await questions(page)
  await ask()
  for (const hidden of [true, false]) {
    await page.evaluate((to) => {
      Object.defineProperty(document, 'hidden', { configurable: true, get: () => to })
      document.dispatchEvent(new Event('visibilitychange'))
    }, hidden)
  }
  await expect.poll(() => held.length).toBeGreaterThan(1)
  const answered = page.waitForResponse(DEVELOPER)
  held[0]!('answer')
  await answered
  await page.waitForTimeout(200)
  expect(await says(page).count()).toBe(0)
  held[1]!('answer')
  await expect(says(page)).toBeVisible()
})

test('the keyboard stays on "Not signed in" through one missed answer', async ({ page }) => {
  await page.goto(desk.url)
  await saysNot(page).focus()
  const { held, ask } = await questions(page)
  await ask()
  held[0]!('fail')
  await expect(saysNot(page)).toHaveCount(0)
  await ask()
  held.forEach(settle => settle('answer'))
  await expect(saysNot(page)).toBeFocused()

  /* Somebody who has gone on to something else is left there. */
  const asked = held.length
  await ask()
  held.slice(asked).forEach(settle => settle('fail'))
  await expect(saysNot(page)).toHaveCount(0)
  await start(page).focus()
  await page.unroute(DEVELOPER)
  await expect(saysNot(page)).toBeVisible({ timeout: 12_000 })
  await expect(start(page)).toBeFocused()
})

test('the focus goes back to "Not signed in" only for somebody who was on it and did nothing since', async ({ page }) => {
  const { reviewId } = openAFreshReview(database, 'Give a scheduled export its own context')
  let down = false
  await page.route(DEVELOPER, route => down ? route.abort() : route.continue())
  await page.goto(`${desk.url}reviews/${reviewId}`)
  await expect(saysNot(page)).toBeVisible()
  /* One question without an answer, whatever is done meanwhile, and one with. */
  const miss = async (meanwhile = async () => {}) => {
    const ask = () => page.evaluate(() => window.dispatchEvent(new Event('focus')))
    down = true
    await ask()
    await expect(saysNot(page)).toHaveCount(0)
    await meanwhile()
    down = false
    await ask()
    await expect(saysNot(page)).toBeVisible()
  }
  const nowhere = () => page.evaluate(() => document.activeElement === document.body)

  await miss()
  expect(await nowhere(), 'never on it').toBe(true)
  await saysNot(page).focus()
  await miss(() => page.getByText('Where it stands').first().click())
  expect(await nowhere(), 'a click into the text').toBe(true)
  await saysNot(page).focus()
  await miss(() => page.keyboard.press('ArrowDown'))
  expect(await nowhere(), 'a key that scrolls').toBe(true)

  await saysNot(page).focus()
  await miss()
  await expect(saysNot(page)).toBeFocused()
  await saysNot(page).blur()
  await miss()
  expect(await nowhere(), 'left it before the next one').toBe(true)
})

test('the sidebar does not move with what the tag says, at any width', async ({ page }) => {
  let who: object | null = { developer: true, ended: false, app: true }
  await page.route(DEVELOPER, route => who ? route.fulfill({ json: who }) : route.abort())
  await page.goto(desk.url)
  await expect(says(page)).toBeVisible()
  for (const width of [180, 232, 260, 276, 480]) {
    await page.evaluate(to => localStorage.setItem('review-desk:width:sidebar', String(to)), width)
    const tops: number[] = []
    for (const developer of [true, false, null]) {
      who = developer == null ? null : { developer, ended: false, app: true }
      await page.reload()
      await expect(page.locator('#sidebar .tag')).toHaveText(developer == null ? '' : developer ? 'Signed in' : 'Not signed in')
      expect(Math.round((await page.locator('#sidebar').boundingBox())!.width)).toBe(width)
      tops.push((await page.getByRole('navigation', { name: 'Review Desk' }).boundingBox())!.y)
    }
    expect(tops, `at ${width}`).toEqual([tops[0], tops[0], tops[0]])
  }
})

test('the bar on a phone keeps its height while a review is still loading', async ({ page }) => {
  const { reviewId } = openAFreshReview(database, 'Give a scheduled export its own context')
  let asked = 0
  let letGo = () => {}
  const held = new Promise<void>((resolve) => {
    letGo = resolve
  })
  await page.route(/\/api\/v1\/reviews\/\d+$/, async (route) => {
    asked += 1
    await held
    await route.continue().catch(() => {})
  })
  const height = async (what: string) => (await page.locator(what).boundingBox())!.height
  for (const width of [320, 390, 699]) {
    const before = asked
    await page.setViewportSize({ width, height: 844 })
    await page.goto(`${desk.url}reviews/${reviewId}`)
    await expect(saysNot(page)).toBeVisible()
    await expect.poll(() => asked, 'the review is asked for, and held back').toBeGreaterThan(before)
    expect(await height('.page'), 'shorter than the screen').toBeLessThan(600)
    expect(await height('.topbar'), `at ${width}`).toBe(53)
  }
  letGo()
  await expect(page.getByText('Where it stands').first()).toBeVisible()
  expect(await height('.topbar'), 'with the review there').toBe(53)
})

test('it fits on a phone and in the narrowest sidebar', async ({ page, browser }) => {
  const { reviewId } = openAFreshReview(database, 'Give a scheduled export its own context')
  const signedOut = await (await browser.newContext({ viewport: { width: 1440, height: 900 } })).newPage()
  await page.goto(`${desk.url}#sign-in=${link}`)
  await expect(says(page)).toBeVisible()
  await signedOut.goto(desk.url)
  await signedOut.evaluate(() => localStorage.clear())
  for (const [one, tag] of [[page, says(page)], [signedOut, saysNot(signedOut)]] as const) {
    for (const width of [320, 390, 699]) {
      await one.setViewportSize({ width, height: 844 })
      await one.goto(`${desk.url}reviews/${reviewId}`)
      await expect(tag).toBeVisible()
      const at = await one.evaluate(() => {
        const box = (el: Element) => el.getBoundingClientRect()
        const bar = document.querySelector('.topbar')!
        const seen = [...bar.querySelectorAll('.menu, .topbar-name, .tag, .ask')].map(box)
        const name = bar.querySelector('.topbar-name')!
        return {
          overlaps: seen.some((each, i) => i > 0 && each.left < seen[i - 1]!.right),
          count: seen.length,
          menu: seen[0]!.width,
          right: Math.max(...seen.map(each => each.right)),
          cut: name.scrollWidth > name.clientWidth,
          sideways: document.documentElement.scrollWidth - document.documentElement.clientWidth,
          height: box(bar).height,
        }
      })
      expect(at, `at ${width}`).toMatchObject({ overlaps: false, count: 4, menu: 44, sideways: 0, height: 53 })
      expect(at.right).toBeLessThanOrEqual(width)
      if (width >= 390) expect(at.cut, `the name is whole at ${width}`).toBe(false)
    }
  }
  /* What it says about signing in stays inside the narrowest phone. */
  await signedOut.setViewportSize({ width: 320, height: 844 })
  await saysNot(signedOut).click()
  const how = (await signedOut.locator('.topbar .how').boundingBox())!
  expect(how.x).toBeGreaterThanOrEqual(0)
  expect(how.x + how.width).toBeLessThanOrEqual(320)
  expect(how.y).toBeGreaterThanOrEqual(53)

  /* The sidebar at its least, where the tag is still whole. */
  await signedOut.setViewportSize({ width: 1280, height: 900 })
  await signedOut.getByRole('separator', { name: 'Resize the sidebar' }).press('Home')
  await expect.poll(async () => Math.round((await signedOut.locator('#sidebar').boundingBox())!.width)).toBe(180)
  const tag = (await saysNot(signedOut).boundingBox())!
  expect(tag.x + tag.width).toBeLessThanOrEqual(180 - 14)
  /* One line of it, and as tall to press as every control. */
  expect((await signedOut.locator('#sidebar .tag').boundingBox())!.height).toBeLessThan(26)
  expect(tag.height).toBeGreaterThanOrEqual(44)
  await signedOut.context().close()
})

import { execFileSync } from 'node:child_process'

import { expect, test, type Page } from './test'

import { BINARY, cli, environment, fresh, scratch, serve, signedIn, stop, type Serving } from './harness'

/*
 * **A review taken from a Mac that is switched off is released on the page** -- DEV-2002: the
 * commands, the page and the store together, as two dispatchers and the developer use them.
 */
let database: string
let desk: Serving

test.beforeEach(async ({ context }) => {
  database = fresh(scratch())
  desk = await serve(database)
  await signedIn(context, desk)
})
test.afterEach(() => stop(desk))

/** A Mac's id is the 64 characters of its key. */
const ID: Record<string, string> = { Laptop: 'b'.repeat(64), Studio: 'a'.repeat(64) }

/** One dispatcher asks for the review. A refusal exits 1 and still prints its answer. */
function take(mac: string): { outcome: string, taken: { mac_name: string }, review: { id: number } } {
  const caller = JSON.stringify({
    format: 1,
    mac: ID[mac],
    mac_name: mac,
    here: mac === 'Studio',
    project: 'bakery',
    workspace: `space-${mac}`,
    session: `session-${mac}`,
    sign_off: false,
  })
  try {
    return JSON.parse(execFileSync(BINARY, [
      'review', 'take', '--repo', 'acme/portal', '--pr', '777', '--head', '4f1a9c2',
      '--title', 'Retry deliveries that time out', '--json',
    ], {
      env: environment(database, { MILLRYTE_CALLER: caller }),
      encoding: 'utf8',
    }))
  }
  catch (refused) {
    return JSON.parse((refused as { stdout: string }).stdout)
  }
}

/** Kept when `SHOTS` names a directory, for the pull request and for looking at each state. */
async function picture(page: Page, name: string) {
  if (process.env.SHOTS) {
    await page.screenshot({ path: `${process.env.SHOTS}/${name}.png`, animations: 'disabled' })
  }
}

test('the developer frees a review, and only then does the other dispatcher get it', async ({ page }) => {
  const won = take('Laptop')
  expect(won.outcome).toBe('taken')
  expect(take('Studio')).toMatchObject({ outcome: 'held', taken: { mac_name: 'Laptop' } })

  await page.goto(`${desk.url}reviews/${won.review.id}`)
  const line = page.getByTestId('taken-by')
  await expect(line).toContainText('Taken on Laptop')
  await picture(page, 'taken')

  await line.getByRole('button', { name: 'Release it' }).click()
  await expect(line).toContainText('A session already started on Laptop is not stopped.')
  expect(take('Studio').outcome, 'asking releases nothing').toBe('held')
  await picture(page, 'asked')
  await page.setViewportSize({ width: 390, height: 844 })
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390)
  await picture(page, 'asked-phone')
  await page.setViewportSize({ width: 1440, height: 900 })

  await line.getByRole('button', { name: `Release review ${won.review.id}` }).click()
  await expect(line).toContainText('Released.')
  await expect(line).not.toContainText('Taken on')
  await picture(page, 'released')

  expect(take('Studio').outcome).toBe('taken')
  expect(take('Laptop')).toMatchObject({ outcome: 'held', taken: { mac_name: 'Studio' } })
})

test('a page that is out of date releases nobody else', async ({ page }) => {
  const id = String(take('Laptop').review.id)
  await page.goto(`${desk.url}reviews/${id}`)
  const line = page.getByTestId('taken-by')
  await line.getByRole('button', { name: 'Release it' }).click()

  /* Meanwhile the first one releases it, and the other takes it. */
  execFileSync(BINARY, ['review', 'release', '--review', id], {
    env: environment(database, {
      MILLRYTE_CALLER: JSON.stringify({ format: 1, mac: ID.Laptop, mac_name: 'Laptop', here: false, session: 's' }),
    }),
  })
  expect(take('Studio').outcome).toBe('taken')

  const release = line.getByRole('button', { name: `Release review ${id}` })
  if (await release.isVisible()) await release.click()
  await expect(line).toContainText('Taken on Studio')
  await picture(page, 'out-of-date')
  expect(take('Laptop').outcome).toBe('held')
})

test('a review that nobody took says nothing about it', async ({ page }) => {
  cli(database, ['review', 'open', '--repo', 'acme/portal', '--pr', '5', '--head', '4f1a9c2'])
  await page.goto(`${desk.url}reviews/1`)
  await expect(page.getByRole('heading', { level: 1 })).toBeVisible()
  await expect(page.getByTestId('taken-by')).toHaveCount(0)
})

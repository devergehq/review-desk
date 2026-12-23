import { join } from 'node:path'

import { expect, test, type Page } from '@playwright/test'

import { cli, scratch, seedReadyDraft, serve, signedIn, stop, type Serving } from './harness'

/*
 * **A sidebar row with no round, clicked, selects its pull request in the list.** DEV-1373.
 *
 * `acme/portal#901` is a review GitHub asked for that no session has opened a round of
 * (`review requested`, DEV-996). It has no review page, so the sidebar drew it as text and
 * clicking it did nothing. It is a link now, to the Pull requests list with that row selected.
 *
 * In a browser because the click is the router's and the selection waits on the inbox read:
 * a mounted component sees neither the navigation nor the order the two arrive in.
 *
 * ## Its own database and its own server
 *
 * The acceptance suite's seed holds `#901` too, but the specs before this one change that
 * desk, and by the time this one ran `#901` was no longer drawn as *Not started* there. So it
 * seeds the two rows it needs — one round nobody is working on, one request with no round —
 * and serves them on port 0, as `header-links.spec.ts` does.
 */

const PR = 901
let serving: Serving
let seeded: string

test.beforeAll(async () => {
  const database = join(scratch(), 'sidebar-select.db')
  cli(database, [
    'review', 'open', '--repo', 'acme/portal', '--pr', '902', '--head', '3c1e2a9',
    '--title', 'Skip a scheduled export that has nothing to send',
  ])
  cli(database, [
    'review', 'requested', '--repo', 'acme/portal', '--pr', String(PR),
    '--requested-at', String(Math.floor(Date.now() / 1000) - 24 * 60 * 60),
  ])
  serving = await serve(database)
  seeded = serving.url.endsWith('/') ? serving.url : `${serving.url}/`
})

test.beforeEach(async ({ context }) => {
  await signedIn(context, serving)
})

test.afterAll(async () => {
  if (serving) await stop(serving)
})

const pr = PR

test('clicking a not-started row in the sidebar selects it in the list', async ({ page }) => {
  /* From Rules, so the click is a navigation into the list rather than within it. */
  await page.goto(`${seeded}rules`)

  const group = page.locator('#sidebar .group--being_reviewed')
  await group.locator('summary').click()
  const row = group.locator('.side-row').filter({ hasText: `#${pr}` })
  await expect(row).toContainText('Not started')
  await expect(row).toHaveAttribute('href', `/?pr=acme/portal%23${pr}`)

  /* A link the keyboard reaches, as every other row is. */
  await row.focus()
  await expect(row).toBeFocused()

  await row.click()
  /* Taken on arrival, and replaced with the tab that draws it. */
  await expect(page).toHaveURL(`${seeded}?view=reviewing`)

  await expect(page.getByRole('tab', { name: /^Being reviewed/ })).toHaveAttribute('aria-selected', 'true')
  const selected = page.locator('#panel-reviewing .queue-line--selected')
  await expect(selected).toHaveCount(1)
  await expect(selected).toContainText(`#${pr}`)
  await expect(page.getByTestId('list-preview')).toHaveAttribute('aria-label', `#${pr}, previewed`)
})

test('loading the selection address directly selects the same row', async ({ page }) => {
  /* The ticket's own spelling, with the slash escaped, which the router reads the same. */
  await page.goto(`${seeded}?pr=acme%2Fportal%23${pr}`)
  await expect(page.locator('#panel-reviewing .queue-line--selected')).toContainText(`#${pr}`)
  await expect(page.getByTestId('list-preview')).toHaveAttribute('aria-label', `#${pr}, previewed`)
})

test('the same row clicked again after J or K has moved the selection selects it again', async ({ page }) => {
  /* Self-review round 1, F2: while the address still said `?pr=`, this click went nowhere. */
  await page.goto(`${seeded}?pr=acme%2Fportal%23${pr}`)
  const selected = page.locator('#panel-reviewing .queue-line--selected')
  await expect(selected).toContainText(`#${pr}`)

  /* Away from it, whichever way there is room: the tab sorts its two rows by age. */
  const first = await page.locator('#panel-reviewing .queue-line').first().getAttribute('data-row-key')
  await page.locator('body').press(first === `acme/portal#${pr}` ? 'j' : 'k')
  await expect(selected).not.toContainText(`#${pr}`)

  const group = page.locator('#sidebar .group--being_reviewed')
  if (!(await group.locator('details').evaluate(fold => (fold as HTMLDetailsElement).open))) {
    await group.locator('summary').click()
  }
  await group.locator('.side-row').filter({ hasText: `#${pr}` }).click()
  await expect(selected).toContainText(`#${pr}`)
})

/**
 * **The ask does not outlast the reader's own first move** — DEV-1689. A link to a pull request
 * that has finished is found only in the finished list, which is a read of its own. Until it
 * answers the page draws *Waiting on you* and works, so a reader may have moved on by then.
 *
 * The finished review is written into the server's answers here, since only GitHub can finish
 * a real one, and that answer is held until the test lets it go.
 */
test.describe('a link to a finished pull request, whose list answers late', () => {
  const FINISHED = 954
  const ROWS = 14
  let desk: Serving
  let home: string

  test.beforeAll(async () => {
    const database = join(scratch(), 'late-finished.db')
    for (const title of ['Label the bread by its baking day', 'Count the loaves twice', 'Close the oven log']) {
      seedReadyDraft(database, title)
    }
    /* Enough rows that the list scrolls. */
    for (let n = 4; n <= ROWS; n += 1) seedReadyDraft(database, `Bake batch ${n}`)
    for (const [repo, number] of [['acme/billing-api', '953'], ['acme/portal', String(FINISHED)], ['acme/portal', '955']]) {
      cli(database, ['review', 'open', '--repo', repo!, '--pr', number!, '--head', `3c1e${number}`,
        '--title', `Row ${number}`])
    }
    desk = await serve(database)
    home = desk.url.endsWith('/') ? desk.url : `${desk.url}/`
  })

  test.beforeEach(async ({ context }) => {
    await signedIn(context, desk)
  })

  test.afterAll(async () => {
    if (desk) await stop(desk)
  })

  /** Open the link with the finished list held back; answers what lets it go. */
  async function arrive(page: Page, waits?: Promise<void>): Promise<() => Promise<void>> {
    let letGo!: () => void
    const held = new Promise<void>(resolve => (letGo = resolve))
    const finished = (item: { review: { pr: number } }) => [FINISHED, 955].includes(item.review.pr)

    await page.route(/\/api\/v1\/inbox$/, async (route) => {
      const response = await route.fetch()
      const body = await response.json()
      for (const [group, items] of Object.entries(body)) {
        if (Array.isArray(items)) {
          body[group] = items.filter(item => ![FINISHED, 955].includes(
            item.pull_request?.pr ?? item.review?.pr ?? item.pr))
        }
      }
      await waits
      await route.fulfill({ response, json: body })
    })
    await page.route(/\/api\/v1\/reviews\?show=finished$/, async (route) => {
      const response = await route.fetch({ url: route.request().url().replace('?show=finished', '') })
      const body = await response.json()
      const reviews = body.reviews.filter(finished).map((item: object) => ({
        ...item, left_the_desk: 'finished', finished_how: 'merged', finished_at: new Date().toISOString(),
      }))
      await held
      await route.fulfill({ response, json: { ...body, reviews } })
    })

    await page.goto(`${home}?pr=acme/portal%23${FINISHED}`)
    if (!waits) await expect(page.locator('#panel-waiting .queue-line')).toHaveCount(ROWS)
    return async () => {
      const answered = page.waitForResponse(/show=finished/)
      letGo()
      await answered
      /* The sidebar draws the same answer, and no choice made in the list narrows it. */
      await expect(page.locator('#sidebar .group--done')).toContainText('2')
    }
  }

  const selected = (page: Page) => page.locator('.queue-line--selected:visible')

  async function stillWaitingOnYou(page: Page) {
    await expect(page).toHaveURL(home)
    await expect(page.getByRole('tab', { name: /^Waiting on you/ })).toHaveAttribute('aria-selected', 'true')
  }

  test('a reader who does nothing is taken to it', async ({ page }) => {
    const answer = await arrive(page)
    await answer()
    await expect(page).toHaveURL(`${home}?view=done`)
    await expect(selected(page)).toContainText(`#${FINISHED}`)
  })

  test('a mouse that only rests on the list is not a choice', async ({ page }) => {
    const answer = await arrive(page)
    const waiting = page.locator('#panel-waiting .queue-line')
    const box = (await waiting.nth(1).boundingBox())!
    const at = { clientX: box.x + 40, clientY: box.y + 10, bubbles: true }

    /*
     * What a browser on a screen sends, unasked, when a row is drawn under a mouse that is
     * not moving. A headless one sends nothing, so it is sent here: twice while waiting, and
     * again on the row of *Done* that the page then draws in the same place.
     */
    await waiting.nth(1).dispatchEvent('mouseover', at)
    await waiting.nth(1).dispatchEvent('mousemove', at)
    await answer()
    await expect(page).toHaveURL(`${home}?view=done`)
    const other = page.locator('#panel-done .queue-line').filter({ hasNotText: `#${FINISHED}` })
    await other.dispatchEvent('mouseover', at)
    await other.dispatchEvent('mousemove', at)
    await expect(selected(page)).toContainText(`#${FINISHED}`)

    /* And the first real movement does choose. */
    await other.dispatchEvent('mousemove', { ...at, clientX: at.clientX + 1 })
    await expect(selected(page)).not.toContainText(`#${FINISHED}`)
  })

  test('J before the answer keeps the row it moved to', async ({ page }) => {
    const answer = await arrive(page)
    await page.locator('body').press('j')
    const chosen = await page.locator('#panel-waiting .queue-line').nth(1).getAttribute('data-row-key')
    await expect(selected(page)).toHaveAttribute('data-row-key', chosen!)
    await answer()
    await stillWaitingOnYou(page)
    await expect(selected(page)).toHaveAttribute('data-row-key', chosen!)
  })

  test('a mouse moved onto a row before the answer keeps that row', async ({ page }) => {
    const answer = await arrive(page)
    const third = page.locator('#panel-waiting .queue-line').nth(2)
    const box = (await third.boundingBox())!
    await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2, { steps: 5 })
    await expect(third).toHaveClass(/queue-line--selected/)
    /* It rests there: a mouse that only crosses is another test. */
    await page.waitForTimeout(200)
    await answer()
    await stillWaitingOnYou(page)
    await expect(third).toHaveClass(/queue-line--selected/)
  })

  test('text typed before the answer stays in the find field', async ({ page }) => {
    const answer = await arrive(page)
    await page.locator('input#start').fill('loaves')
    await answer()
    await stillWaitingOnYou(page)
    await expect(page.locator('input#start')).toHaveValue('loaves')
    await expect(selected(page)).toContainText('Count the loaves twice')
  })

  test('a repository picked before the answer stays picked', async ({ page }) => {
    const answer = await arrive(page)
    const billing = page.getByRole('radio', { name: /^acme\/billing-api/ })
    await billing.click()
    await answer()
    await stillWaitingOnYou(page)
    await expect(billing).toHaveAttribute('aria-checked', 'true')
  })
  /** The middle of a row, and the row the browser says is there. */
  async function middleOf(page: Page, nth: number) {
    const box = (await page.locator('#panel-waiting .queue-line').nth(nth).boundingBox())!
    return { x: box.x + box.width / 2, y: box.y + box.height / 2 }
  }
  const rowAt = (page: Page, at: { x: number, y: number }) => page.evaluate(({ x, y }) =>
    document.elementFromPoint(x, y)?.closest('[data-row-key]')?.getAttribute('data-row-key'), at)

  test('scrolling selects the row that comes under the mouse, and is a choice', async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 600 })
    const answer = await arrive(page)
    const at = await middleOf(page, 1)
    await page.mouse.move(at.x, at.y, { steps: 3 })
    const before = await rowAt(page, at)
    await page.mouse.wheel(0, 300)
    await expect.poll(() => rowAt(page, at)).not.toBe(before)
    await expect.poll(async () =>
      await selected(page).getAttribute('data-row-key') === await rowAt(page, at)).toBe(true)
    await answer()
    await stillWaitingOnYou(page)
  })

  test('scrolling after J selects the row that comes under the mouse', async ({ page }) => {
    await page.setViewportSize({ width: 1440, height: 600 })
    await arrive(page)
    const at = await middleOf(page, 1)
    await page.mouse.move(at.x, at.y, { steps: 3 })
    await page.locator('body').press('j')
    const byKey = (await selected(page).getAttribute('data-row-key'))!
    await page.mouse.wheel(0, 300)
    await expect.poll(() => rowAt(page, at)).not.toBe(byKey)
    await expect.poll(async () =>
      await selected(page).getAttribute('data-row-key') === await rowAt(page, at)).toBe(true)
  })

  test('a scroll still running when J is pressed does not take its row', async ({ page }) => {
    await arrive(page)
    const at = await middleOf(page, 1)
    await page.mouse.move(at.x, at.y, { steps: 3 })
    /* In one go: a trackpad sends wheel events for a moment after the fingers have stopped. */
    const byKey = await page.evaluate(async ({ x, y }) => {
      const list = document.querySelector('.list')!
      const wheel = () => list.dispatchEvent(new WheelEvent('wheel', { bubbles: true, deltaY: 4 }))
      wheel()
      document.body.dispatchEvent(new KeyboardEvent('keydown', { key: 'j', bubbles: true }))
      await new Promise(resolve => requestAnimationFrame(resolve))
      const chosen = document.querySelector('#panel-waiting .queue-line--selected')!
      wheel()
      document.querySelectorAll('#panel-waiting .queue-line .row')[5]!.dispatchEvent(
        new MouseEvent('mouseover', { bubbles: true, clientX: x, clientY: y }))
      return chosen.getAttribute('data-row-key')!
    }, at)
    await page.waitForTimeout(100)
    await expect(selected(page)).toHaveAttribute('data-row-key', byKey)
  })

  /**
   * Hold the finished list inside the page as well, so that `act` and the answer fall in the
   * same moment. `act` runs in the page, just before the answer is let go.
   */
  async function actAsItAnswers(page: Page, act: () => void) {
    await page.addInitScript(() => {
      const real = window.fetch.bind(window)
      const held = Promise.withResolvers<null>()
      const arrived = Promise.withResolvers<null>()
      Object.assign(window, { letGo: held.resolve, arrived: arrived.promise })
      window.fetch = async (input, init) => {
        const response = await real(input, init)
        if (!response.url.endsWith('show=finished')) return response
        const body = await response.text()
        arrived.resolve(null)
        await held.promise
        return new Response(body, { status: response.status, headers: response.headers })
      }
    })
    const answer = await arrive(page)
    const answered = answer()
    await page.evaluate(async (source) => {
      const held = window as unknown as { letGo: (nothing: null) => void, arrived: Promise<null> }
      await held.arrived
      new Function(`(${source})()`)()
      held.letGo(null)
    }, act.toString())
    await answered
  }

  test('a tab chosen in the same moment as the answer stays open', async ({ page }) => {
    await actAsItAnswers(page, () => {
      [...document.querySelectorAll<HTMLElement>('[role=tab]')]
        .find(tab => tab.innerText.trim().startsWith('Your own'))!.click()
    })
    await page.waitForTimeout(200)
    await expect(page.getByRole('tab', { name: /^Your own/ })).toHaveAttribute('aria-selected', 'true')
    await expect(page).not.toHaveURL(/pr=|view=done/)
  })

  test('a mouse that stopped just before the answer does not choose in Done', async ({ page }) => {
    const at = { clientX: 400, clientY: 300, bubbles: true }
    await actAsItAnswers(page, () => {
      const row = document.querySelectorAll('#panel-waiting .queue-line .row')[2]!
      row.dispatchEvent(new MouseEvent('mousemove', { bubbles: true, clientX: 390, clientY: 300 }))
      row.dispatchEvent(new MouseEvent('mouseover', { bubbles: true, clientX: 400, clientY: 300 }))
    })
    await expect(page).toHaveURL(`${home}?view=done`)
    const other = page.locator('#panel-done .queue-line').filter({ hasNotText: `#${FINISHED}` })
    await other.dispatchEvent('mouseover', at)
    await page.waitForTimeout(300)
    await expect(selected(page)).toContainText(`#${FINISHED}`)
  })

  test('a mouse that only crosses the list is not a choice', async ({ page }) => {
    const answer = await arrive(page)
    /* In the page, so that the whole crossing takes less than the rest that counts. */
    await page.evaluate(() => {
      const list = document.querySelector('.list')!
      const rows = [...document.querySelectorAll('#panel-waiting .queue-line .row')]
      window.dispatchEvent(new MouseEvent('mousemove', { clientX: 400, clientY: 5 }))
      rows.slice(0, 4).forEach((row, nth) => row.dispatchEvent(
        new MouseEvent('mouseover', { bubbles: true, clientX: 400, clientY: 200 + nth * 40 })))
      list.dispatchEvent(new MouseEvent('mouseleave'))
    })
    await page.waitForTimeout(300)
    await answer()
    await expect(page).toHaveURL(`${home}?view=done`)
    await expect(selected(page)).toContainText(`#${FINISHED}`)
  })

  test('J with no row to go to yet is not a choice', async ({ page }) => {
    let draw!: () => void
    const answer = await arrive(page, new Promise<void>(resolve => (draw = resolve)))
    await expect(page.locator('#sidebar')).toBeVisible()
    await page.locator('body').press('j')
    draw()
    await expect(page.locator('#panel-waiting .queue-line')).toHaveCount(ROWS)
    await answer()
    await expect(page).toHaveURL(`${home}?view=done`)
    await expect(selected(page)).toContainText(`#${FINISHED}`)
  })

  test('the tab that is already open is a choice too', async ({ page }) => {
    const answer = await arrive(page)
    await page.getByRole('tab', { name: /^Waiting on you/ }).click()
    await answer()
    await stillWaitingOnYou(page)
  })

  test('Enter opens the row the mouse selected, not the one J left the focus on', async ({ page }) => {
    await arrive(page)
    await page.locator('body').press('j')
    await expect(page.locator('#panel-waiting .queue-line').nth(1).locator('a.row')).toBeFocused()
    const at = await middleOf(page, 3)
    await page.mouse.move(at.x, at.y, { steps: 5 })
    const third = page.locator('#panel-waiting .queue-line').nth(3)
    await expect(third).toHaveClass(/queue-line--selected/)
    const href = await third.locator('a.row').getAttribute('href')
    await page.keyboard.press('Enter')
    await expect(page).toHaveURL(new URL(href!, home).href)
  })
})

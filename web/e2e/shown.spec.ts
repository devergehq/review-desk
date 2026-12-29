/*
 * **A sign-off is of the draft the page showed** — DEV-1346, in a browser.
 *
 * The bug DEV-1345 names, end to end: the developer opens a draft, a session rewrites it
 * through the command line while they read, and they press "Sign off and post". The click
 * must not approve text they never saw. The server refuses with `changed_since_shown`, and
 * the page reads the draft again and says so in its own words.
 *
 * And the other half: the same press from a browser that never signed in is refused, which
 * is what an agent with `curl` and no cookie gets too.
 *
 * Its own server, for the reason `rounds.spec.ts` gives: rewriting a seeded draft under the
 * page would change what the acceptance path asserts.
 */
import { writeFileSync } from 'node:fs'
import { join } from 'node:path'

import { expect, test } from './test'

import { cli, scratch, serve, signedIn, stop, type Serving } from './harness'

let serving: Serving
let directory: string
let database: string
let reviewId: number
/* A second review, for the browser with no cookie: the first is signed off by then. */
let anotherId: number
/* A third, for a draft re-drawn by a re-read the developer did not ask for. */
let redrawnId: number
/* A fourth, with a nit held back, for the write that does not move the draft. */
let ticketedId: number
/* A fifth, which the developer edits while a session writes it. */
let editedId: number
/* A sixth, whose sign-off is recorded while its answer is lost. */
let lostId: number

function putDraft(text: string, review: number = reviewId) {
  const path = join(directory, `shown-body-${review}-${Date.now()}.json`)
  writeFileSync(path, JSON.stringify([{ kind: 'prose', text }]))
  cli(database, ['draft', 'put', '--review', String(review), '--sections', path])
}

function openReview(pr: string, head: string): number {
  const opened = cli(database, [
    'review', 'open',
    '--repo', 'acme/portal',
    '--pr', pr,
    '--head', head,
    '--title', 'Bind the sign-off to the draft that was shown',
  ])
  return Number(opened.match(/\d+/)?.[0])
}

test.beforeAll(async () => {
  directory = scratch()
  database = join(directory, 'shown.db')
  reviewId = openReview('734', 'a7b8c90')
  putDraft('The draft the developer opened.')
  anotherId = openReview('735', 'b8c9d01')
  putDraft('A draft for the browser that has no cookie.', anotherId)
  redrawnId = openReview('736', 'c9d0e12')
  ticketedId = openReview('737', 'd0e1f23')
  const nit = join(directory, 'shown-nit.json')
  writeFileSync(nit, JSON.stringify({
    lens: 'conventions',
    severity: 'nit',
    claim: 'Name the constant after what it holds',
    file: 'app/Exports/ScheduledExport.php',
    line: 12,
    disposition: 'held_back',
  }))
  cli(database, ['finding', 'add', '--review', String(ticketedId), '--file', nit])
  /* The redrawn one holds a nit too, so it has a write that does not move its draft. */
  cli(database, ['finding', 'add', '--review', String(redrawnId), '--file', nit])
  putDraft('The draft as it was when the page opened.', redrawnId)
  putDraft('The draft before the nit ticket was asked for.', ticketedId)
  editedId = openReview('738', 'e1f2a34')
  putDraft('The first line.\n\nThe second line.', editedId)
  lostId = openReview('739', 'f2a3b45')
  putDraft('A draft whose sign-off gets no answer.', lostId)
  serving = await serve(database)
})

test.beforeEach(async ({ context }) => {
  await signedIn(context, serving)
})

test.afterAll(async () => {
  await stop(serving)
})

test('a draft rewritten while it was being read is not signed off', async ({ page }) => {
  await page.goto(`${serving.url}reviews/${reviewId}/draft`)
  await expect(page.getByText('The draft the developer opened.')).toBeVisible()

  /* The session rewrites it behind the page. */
  putDraft('A different draft, written while the developer was reading.')

  await page.getByRole('button', { name: 'Sign off and post' }).click()

  await expect(
    page.getByText('The draft changed while you were reading it · review the change.'),
  ).toBeVisible()
  /* Read again, so what is on screen now is what the record holds. */
  await expect(page.getByText('A different draft, written while the developer was reading.'))
    .toBeVisible()
  const record = JSON.parse(
    cli(database, ['draft', 'show', '--review', String(reviewId), '--json']),
  ) as { draft: { status: string } }
  expect(record.draft.status).toBe('ready')

  /* The next press is on what the developer now sees, and goes through. */
  await page.getByRole('button', { name: 'Sign off and post' }).click()
  await expect(page.getByText(/Signed off\./).first()).toBeVisible()
})

test('a sign-off that was recorded without an answer is neither denied nor sent again', async ({ page }) => {
  const notKnown = 'It is not known whether this was recorded. Load the page again and look.'
  const signOff = page.getByRole('button', { name: 'Sign off and post' })
  await page.goto(`${serving.url}reviews/${lostId}/draft`)
  await expect(signOff).toBeEnabled()

  /*
   * The server records the first press. Its answer never reaches the page, and then the other
   * Mac cannot be reached: Millryte answers every read, and would answer a second press.
   */
  let presses = 0
  const millryte = (body: string) => ({
    status: 503,
    headers: { 'Millryte-Says': 'not_done' },
    contentType: 'text/plain; charset=utf-8',
    body,
  })
  await page.route('**/api/v1/**', async (route) => {
    if (!route.request().url().endsWith('/draft/approve')) {
      return route.fulfill(millryte('Tower cannot be reached.\n'))
    }
    presses += 1
    if (presses > 1) return route.fulfill(millryte('Tower cannot be reached. Nothing was done.\n'))
    await route.fetch()
    return route.abort()
  })
  await signOff.click()
  await expect(page.getByText(notKnown)).toBeVisible()
  await signOff.click()
  await expect(signOff).toBeEnabled()
  await page.waitForTimeout(500)
  await expect(page.getByText(notKnown)).toBeVisible()
  await expect(page.getByText('Nothing was done.')).toHaveCount(0)
  expect(presses).toBe(1)

  /* Loaded again, the page shows that the first press was recorded. */
  await page.unroute('**/api/v1/**')
  await page.reload()
  await expect(page.getByText('A draft whose sign-off gets no answer.')).toBeVisible()
  await expect(signOff).toHaveCount(0)
  const record = JSON.parse(
    cli(database, ['draft', 'show', '--review', String(lostId), '--json']),
  ) as { draft: { status: string } }
  expect(record.draft.status).toBe('approved')
})

test('a browser that never signed in cannot sign off', async ({ page, context }) => {
  await context.clearCookies()

  await page.goto(`${serving.url}reviews/${anotherId}/draft`)
  await page.getByRole('button', { name: 'Send back with a note' }).click()
  await page.locator('textarea#send-back-note').fill('Cut F1')
  await page.getByRole('button', { name: 'Send back', exact: true }).click()

  await expect(page.getByText(/only the developer can do this/i)).toBeVisible()
})

test('a draft rewritten and then re-read says so before anything is signed off', async ({ page }) => {
  await page.goto(`${serving.url}reviews/${redrawnId}/draft`)
  await expect(page.getByText('The draft as it was when the page opened.')).toBeVisible()

  putDraft('Rewritten behind the page.', redrawnId)

  /*
   * Any write re-reads every open screen: here, asking for the nit ticket, which writes
   * nothing to the draft. It was asking the session something until DEV-1333: with no Allele,
   * as here, *Ask this review* is read only, so asking is no longer a write this page can make.
   */
  await page.getByRole('button', { name: 'File as one ticket for an agent' }).click()

  await expect(page.getByText('Rewritten behind the page.')).toBeVisible()
  await expect(
    page.getByText('The draft changed while you were reading it · review the change.'),
  ).toBeVisible()

  /*
   * **And the next sign-off reads as what it is.** The developer has now seen the rewrite;
   * signing it off is a success, not a second warning — round 3 of DEV-1346's self-review
   * found the flag behind the warning outliving it.
   */
  await page.getByRole('button', { name: 'Sign off and post' }).click()
  await expect(page.getByText(/^Signed off\./).first()).toBeVisible()
  await expect(
    page.getByText(/The draft changed while you were reading it/),
  ).toHaveCount(0)
})

/*
 * **Asking for the nit ticket does not move the draft, so its re-read is not the developer's
 * change.** The second round of DEV-1346's self-review found the notice muted here: the page
 * muted it for every one of its own writes, and this one writes nothing to the draft.
 */
test('a rewrite that arrives with the nit ticket\'s re-read says so too', async ({ page }) => {
  await page.goto(`${serving.url}reviews/${ticketedId}/draft`)
  await expect(page.getByText('The draft before the nit ticket was asked for.')).toBeVisible()

  putDraft('Rewritten before the nit ticket was asked for.', ticketedId)
  await page.getByRole('button', { name: 'File as one ticket for an agent' }).click()

  await expect(page.getByText('Rewritten before the nit ticket was asked for.')).toBeVisible()
  await expect(
    page.getByText('The draft changed while you were reading it · review the change.'),
  ).toBeVisible()
})

/*
 * **Two writers at once** — DEV-1776. The developer types while a session writes the draft. What
 * they typed is saved, the session's text is kept, and the page shows what is on the record.
 */
test('an edit is saved over a draft that a session wrote meanwhile, and both are kept', async ({ page }) => {
  const draft = (...more: string[]) =>
    JSON.parse(cli(database, ['draft', ...more, '--review', String(editedId), '--json']))

  await page.goto(`${serving.url}reviews/${editedId}/draft`)
  await expect(page.getByText('The second line.')).toBeVisible()
  await page.getByRole('tab', { name: 'Edit' }).click()
  const field = page.locator('textarea#draft-body')
  await field.fill((await field.inputValue()).replace('The first line.', 'My first line.'))

  putDraft('Written by the session meanwhile.', editedId)
  await page.getByRole('button', { name: 'Save the draft' }).click()

  await expect(page.getByText('My first line.')).toBeVisible()
  await expect(page.getByText('Written by the session meanwhile.')).toHaveCount(0)
  const now = draft('show')
  expect(now.draft.body).toContain('My first line.')
  /* Judged against what they had in front of them, not against the session's newer text. */
  expect(now.user_edit).toMatchObject({
    version: 3,
    added: ['My first line.'],
    removed: ['The first line.'],
  })
  const bodies = draft('versions').versions.map((one: { body: string }) => one.body.trim())
  expect(bodies[1]).toBe('Written by the session meanwhile.')

  /* And the session cannot write over it without having read it. */
  expect(() => putDraft('Written over it.', editedId)).toThrow()

  /* The page says so, and the session's text is one press away. */
  await expect(page.getByTestId('draft-story')).toHaveText(
    /^You edited this draft on .* The agent also wrote a draft while you were typing\./,
  )
  await expect(page.getByText('Saved.', { exact: true })).toBeVisible()
  const back = page.getByRole('button', { name: 'Bring back version 2' })
  await expect(back).toBeHidden()
  await page.getByTestId('draft-story').getByRole('link', { name: 'Earlier versions' }).click()
  await expect(back).toBeInViewport()
  await page.getByRole('button', { name: 'Bring back version 2' }).click()
  await expect(page.getByText('Version 2 is the draft again.')).toBeVisible()
  expect(draft('show').draft.body.trim()).toBe('Written by the session meanwhile.')
  expect(draft('versions').versions).toHaveLength(4)
})

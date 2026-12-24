import { mkdirSync, readFileSync, writeFileSync } from 'node:fs'
import { join, resolve } from 'node:path'

import { cli, cliJson, fresh, scratch, seedReadyDraft, serve, signedIn, stop, type Serving } from './harness'
import { expect, test, type Page } from './test'

/*
 * **Everything the pages use works under the policy they are served with** — DEV-1729, in
 * Chrome and in Safari's engine. The policy lets a page run the files this server serves and
 * the built page's own inline scripts, by their hash.
 *
 * `./test` fails every test here in which the browser blocked something.
 */
test.use({ storageState: { cookies: [], origins: [] } })

const RUN = resolve('../crates/store/tests/fixtures/evidence/synthetic.evidence.json')
/** Four by four pixels of one colour. */
const PICTURE = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAQAAAAECAIAAAAmkwkpAAAAEElEQVR4nGMwTpsJRwzEcQDrIxMhwmPP/AAAAABJRU5ErkJggg==', 'base64')

const BODY = `The approach fits the ticket.

\`\`\`mermaid
flowchart LR
  A["Schedule runs"] --> B["Writer redacts"]
\`\`\`

<details>
<summary>How I checked</summary>

Ran the job twice against a local endpoint.

</details>
`

let desk: Serving
let database: string
let reviewId: number

test.beforeAll(async () => {
  database = fresh(scratch())
  ;({ reviewId } = seedReadyDraft(database, 'Redact the export in the writer'))

  /* An evidence run whose one picture is a real one, and a finding that cites it. */
  const run = scratch()
  const document = JSON.parse(readFileSync(RUN, 'utf8'))
  document.run.head_sha = 'b4d9e01'
  writeFileSync(join(run, 'evidence.json'), JSON.stringify(document))
  mkdirSync(join(run, 'shots'))
  writeFileSync(join(run, 'shots/f1-apply-code-01.png'), PICTURE)
  cli(database, ['evidence', 'put', '--review', String(reviewId), '--file', join(run, 'evidence.json')])

  const finding = join(run, 'finding.json')
  writeFileSync(finding, JSON.stringify({
    lens: 'correctness',
    severity: 'should',
    claim: 'The discount is drawn before the total',
    title: 'The discount is drawn before the total',
    file: 'app/cart.ts',
    line: 12,
    disposition: 'in_draft',
    evidence_ids: ['E-2'],
  }))
  const { finding: { seq } } = cliJson(
    database,
    ['finding', 'add', '--review', String(reviewId), '--file', finding],
  ) as unknown as { finding: { seq: number } }

  const sections = join(run, 'sections.json')
  writeFileSync(sections, JSON.stringify([
    { kind: 'prose', text: BODY.trim() },
    { kind: 'finding', finding_seq: seq, text: 'The total moves when the discount arrives.' },
  ]))
  cli(database, ['draft', 'put', '--review', String(reviewId), '--sections', sections])
  desk = await serve(database)
})
test.beforeEach(({ context }) => signedIn(context, desk))
test.afterAll(async () => {
  if (desk) await stop(desk)
})

const draft = (page: Page) => page.goto(`${desk.url}reviews/${reviewId}/draft`)

test('a draft draws its diagram, its folded section and its fonts', async ({ page }) => {
  await draft(page)

  const drawing = page.locator('button.canvas svg').first()
  await expect(drawing).toContainText('Writer redacts')
  /* mermaid's own stylesheet, inside the drawing, is in force. */
  expect(await drawing.locator('.node rect').first().evaluate(
    box => getComputedStyle(box).fill)).toBe('rgb(255, 255, 255)')

  const words = page.getByText('Ran the job twice against a local endpoint.')
  await expect(words).toBeHidden()
  await page.locator('summary', { hasText: 'How I checked' }).click()
  await expect(words).toBeVisible()

  const fonts = await page.evaluate(async () => {
    await document.fonts.ready
    return [...document.fonts].filter(font => font.status === 'loaded').map(font => font.family)
  })
  expect(fonts.join(' ')).toContain('Instrument Sans')
})

test('a finding shows the picture of its evidence run', async ({ page }) => {
  await page.goto(`${desk.url}reviews/${reviewId}/findings`)
  await page.getByText('The discount is drawn before the total').first().click()

  const picture = page.getByTestId('finding-shot').locator('img')
  await picture.scrollIntoViewIfNeeded()
  await expect.poll(() => picture.evaluate(img => (img as HTMLImageElement).naturalWidth))
    .toBe(4)
})

test('the page follows the record without a reload', async ({ page }) => {
  await draft(page)
  await page.locator('label.verdict-segment', { has: page.locator('input[value="comment"]') }).click()
  await page.getByRole('button', { name: 'Sign off and post' }).click()
  await expect(page.getByText('— waiting for the session to post it.')).toBeVisible()

  cli(database, ['draft', 'posted', '--review', String(reviewId), '--github-review', '1842003517'])
  await expect(page.locator('.watch')).toContainText('Posted on GitHub.', { timeout: 20_000 })
})

test('a page runs only the scripts its policy names', async ({ page, blocked }) => {
  const answer = await page.goto(desk.url)
  const policy = answer!.headers()['content-security-policy']!
  expect(policy).toMatch(/^script-src 'self'( 'sha256-[A-Za-z0-9+/]{43}=')+; object-src 'none'; base-uri 'none'; frame-ancestors 'none'$/)

  await expect(page.getByRole('heading', { name: 'Pull requests', level: 1 })).toBeVisible()
  expect(blocked).toEqual([])

  await page.evaluate(() => {
    const script = document.createElement('script')
    script.textContent = 'window.ran = "a script in the page"'
    document.body.append(script)
    const box = document.createElement('div')
    box.innerHTML = '<img src="data:," onerror="window.ran = \'an attribute\'">'
    document.body.append(box)
  })
  await expect.poll(() => blocked.length).toBeGreaterThanOrEqual(2)
  expect(await page.evaluate(() => (window as unknown as { ran?: string }).ran)).toBeUndefined()
  blocked.length = 0
})

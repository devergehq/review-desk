import { test as base } from '@playwright/test'

export { expect, type Locator, type Page } from '@playwright/test'

/** What the browser says when a page asks for something its content policy does not allow. */
const BLOCKED = /content security policy/i

/*
 * **Every browser test also asks that the policy blocked nothing** — DEV-1729. A blocked
 * script or picture throws nothing and may leave the page looking whole, so a test of the
 * page alone can pass over it. Every spec takes `test` from here for that reason.
 * A browser context that a test opens itself is not watched.
 *
 * A test that means something to be blocked empties the list when it has read it.
 */
export const test = base.extend<{ blocked: string[] }>({
  blocked: [async ({ context }, use) => {
    const blocked: string[] = []
    context.on('console', (message) => {
      if (BLOCKED.test(message.text())) blocked.push(message.text())
    })
    await use(blocked)
    base.expect(blocked, 'the content policy blocked something').toEqual([])
  }, { auto: true }],
})

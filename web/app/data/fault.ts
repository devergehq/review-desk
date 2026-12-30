/*
 * What went wrong, as the one shape every screen renders.
 *
 * **A module of its own, and the reason is the bundle rather than tidiness.** The composable
 * needs `asDeskError` on every write, and sample mode needs `DeskRequestError` to refuse the
 * way the server refuses — so both used to import `api.ts`, which put the whole HTTP client
 * in the app shell's static graph. Sample mode in particular had no business pulling in the
 * client it exists to stand in for.
 *
 * This file imports nothing but types, so everything that needs the error shape can have it
 * without the client that produces most of them.
 *
 * **It was split out while chasing a hang it turned out to have nothing to do with.** The
 * end-to-end job was failing with an empty `<div id="__nuxt">` and the bundle was blamed
 * three times; the cause was the HTTP transport losing requests, and it is fixed in the
 * server. The split is kept because the reason above stands on its own, not because it
 * fixed anything.
 */

import type { DeskError, MillryteWord } from '~/types/desk'

/**
 * A refusal, thrown so that a read and a write report failure the same way.
 *
 * It carries the contract's `Error` object rather than a message, because the screens branch
 * on `code` and never on wording — a `github_unavailable` is the developer's environment and
 * names a command that fixes it, while a `conflict` is about the record and names what state
 * it is in.
 */
export class DeskRequestError extends Error {
  readonly desk: DeskError

  constructor(desk: DeskError) {
    super(desk.message)
    this.name = 'DeskRequestError'
    this.desk = desk
  }
}

/**
 * One `DeskError`, built in one place.
 *
 * Four literals carried the same `field: null, expected: null` and two of them carried the
 * same sentence, so a field added to `DeskError` meant four edits and the two sentences
 * could drift apart while meaning the same thing.
 */
export function fault(
  code: DeskError['code'],
  message: string,
  status: number | null = null,
): DeskError {
  return { code, message, field: null, expected: null, status }
}

/** There is nothing on the other end. The one sentence for it, written once. */
export const NOT_LISTENING = 'Nothing is listening on this address.'

/** What the Millryte app says while it holds this address and the server is stopped. */
export const NOT_RUNNING = 'Review Desk is not running. Start it from the Millryte menu.'

const MILLRYTE_WORDS: readonly MillryteWord[] = ['unreachable', 'not_done', 'done', 'unknown']

/**
 * What Millryte itself answered, by the word in its `Millryte-Says` header.
 *
 * A word this page does not know counts as `unknown`: a newer Millryte may have more of them,
 * and nothing may be claimed that is not known.
 */
export function millryteSays(word: string, text: string, status: number): DeskError {
  const message = text.trim()
  if (word === 'no_right') return fault('no_sign_off_right', message, status)
  const says = MILLRYTE_WORDS.find(known => known === word) ?? 'unknown'
  return { ...fault('millryte', message, status), says }
}

/**
 * Whatever went wrong, as the one error shape the screens render.
 *
 * Anything that is not already a refusal is `unreachable`: the server was stopped, or never
 * started, or the port moved — a state DEV-862 requires a screen to handle with a message
 * and a retry, and one no contract code describes. Calling it `store_unavailable` would tell
 * the developer their database is broken when their server is simply not running.
 */
export function asDeskError(thrown: unknown): DeskError {
  if (thrown instanceof DeskRequestError) return thrown.desk
  return fault('unreachable', NOT_LISTENING)
}

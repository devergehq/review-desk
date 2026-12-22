import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

import { questionHeld } from '../app/composables/useAskBox'
import { ONE_MINUTE, useReport, wordsOnThePage } from '../app/utils/useReport'

/* When `POST /use` is sent — DEV-1643. That the server takes it is `from_app.rs`'s test. */

let words = false
let sent: boolean[] = []

function page() {
  return useReport(() => words, unsent => sent.push(unsent))
}

beforeEach(() => {
  vi.useFakeTimers()
  words = false
  sent = []
})

afterEach(() => {
  vi.useRealTimers()
})

describe('when a page says it is used', () => {
  it('says so on the first key or click, and then at most once a minute', () => {
    const report = page()
    for (let second = 0; second < 150; second += 1) {
      report.used()
      vi.advanceTimersByTime(1_000)
    }
    expect(sent).toEqual([false, false, false])
  })

  it('says nothing while nobody touches it', () => {
    const report = page()
    vi.advanceTimersByTime(10 * ONE_MINUTE)
    expect(sent).toEqual([])
    report.used()
    vi.advanceTimersByTime(10 * ONE_MINUTE)
    expect(sent).toEqual([false])
  })

  it('says when the minute ends that words begun in it are unsent', () => {
    const report = page()
    report.used()
    vi.advanceTimersByTime(10_000)
    words = true
    report.used()
    report.used()
    expect(sent).toEqual([false])
    vi.advanceTimersByTime(ONE_MINUTE - 10_000)
    expect(sent).toEqual([false, true])
    vi.advanceTimersByTime(10 * ONE_MINUTE)
    expect(sent).toEqual([false, true])
  })

  it('says nothing late when the words went inside the minute', () => {
    const report = page()
    report.used()
    words = true
    report.used()
    words = false
    vi.advanceTimersByTime(10 * ONE_MINUTE)
    expect(sent).toEqual([false])
  })

  it('says at once that a key cleared the words, inside the minute too', () => {
    const report = page()
    words = true
    report.used()
    words = false
    report.used()
    expect(sent).toEqual([true, false])
  })

  it('says once, soon, that the words were sent or cleared', () => {
    const report = page()
    words = true
    report.used()
    expect(sent).toEqual([true])
    vi.advanceTimersByTime(5_000)
    /* The answer to a write empties the field, with nobody touching the page. */
    words = false
    vi.advanceTimersByTime(1_000)
    expect(sent).toEqual([true, false])
    vi.advanceTimersByTime(10 * ONE_MINUTE)
    expect(sent).toEqual([true, false])
  })

  it('says that the words went with the page', () => {
    const report = page()
    report.left()
    expect(sent).toEqual([])
    words = true
    report.used()
    report.left()
    expect(sent).toEqual([true, false])
  })
})

describe('where words can be', () => {
  function holding(html: string, value: string) {
    document.body.innerHTML = html
    document.querySelector<HTMLTextAreaElement>('textarea, input')!.value = value
    return wordsOnThePage(document)
  }

  it('counts a text field that holds some', () => {
    expect(holding('<textarea></textarea>', 'Why?')).toBe(true)
    expect(holding('<input type="text">', 'Why?')).toBe(true)
    expect(holding('<textarea></textarea>', '  \n')).toBe(false)
  })

  it('does not count a filter, a choice, or what cannot be typed in', () => {
    expect(holding('<input type="text" data-filter>', 'portal')).toBe(false)
    expect(holding('<input type="radio">', 'on')).toBe(false)
    expect(holding('<textarea disabled></textarea>', 'Why?')).toBe(false)
  })

  it('counts a question held for a review whose page is not open', () => {
    expect(questionHeld({ '$sask-box:7': 'Why?' })).toBe(true)
    expect(questionHeld({ '$sask-box:7': ' ', '$sother': 'x' })).toBe(false)
  })
})

/**
 * How long a diagram's text may be before this page refuses to draw it (DEV-2343).
 *
 * The number is mermaid's own limit. The page counts itself, before mermaid gets any of the
 * text, and it counts all of it: the front matter, where a diagram's title is written, too.
 *
 * Drafting Desk has the same file. Change both.
 */
export const DIAGRAM_LIMIT = 50_000

export function isTooLongToDraw(source: string): boolean {
  return source.length > DIAGRAM_LIMIT
}

/** The note for the reader, who may never have heard of mermaid. */
export function tooLongNote(source: string): string {
  const count = (n: number) => n.toLocaleString('en-AU')
  return `This diagram is too long to draw. Its text has ${count(source.length)} characters, `
    + `and this page draws up to ${count(DIAGRAM_LIMIT)}. The text is below.`
}

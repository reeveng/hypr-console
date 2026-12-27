import * as Effect from "effect/Effect"
import { pipe } from "effect/Function"

import { read } from "./reader"

interface Page extends Window {
  consolePageZoom?: { readonly value: string, readonly priority: string }
  readonly find?: (query: string, matchCase: boolean, backwards: boolean, wrap: boolean) => boolean
}

const page: Page = window
const limit = 16_000

const selected = (): string => {
  const field = document.activeElement
  if (field instanceof HTMLInputElement || field instanceof HTMLTextAreaElement) {
    if (field.type === "password") return ""
    const start = field.selectionStart
    const end = field.selectionEnd
    if (start !== null && end !== null)
      return field.value.slice(start, Math.min(end, start + limit))
  }
  return window.getSelection()?.toString().slice(0, limit) ?? ""
}

const zoom = (percent: number): void => {
  const style = document.documentElement?.style
  if (!style || !Number.isFinite(percent)) return
  if (percent === 100) {
    const previous = page.consolePageZoom
    if (previous) style.setProperty("zoom", previous.value, previous.priority)
    delete page.consolePageZoom
    return
  }
  page.consolePageZoom ??= {
    value: style.getPropertyValue("zoom"),
    priority: style.getPropertyPriority("zoom"),
  }
  style.setProperty("zoom", `${percent}%`, "important")
}

// Some engines have no native window.find. Keep the next and wraparound
// candidates as we walk the text nodes, without copying the entire document.
const searchText = (query: string, backwards: boolean): boolean => {
  const selection = window.getSelection()
  if (!document.body || !selection || !query) return false
  const cursor = selection.rangeCount ? selection.getRangeAt(0) : undefined
  const walker = document.createTreeWalker(document.body, NodeFilter.SHOW_TEXT)
  const needle = query.replace(/[.*+?^${}()|[\]\\]/g, "\\$&")
  const pattern = new RegExp(needle, "giu")
  let first: Range | undefined
  let next: Range | undefined
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const element = node.parentElement
    if (!element || element.closest("script, style, noscript, textarea, [hidden]")) continue
    const text = node.nodeValue
    if (!text || !element.getClientRects().length) continue
    for (const match of text.matchAll(pattern)) {
      const range = document.createRange()
      range.setStart(node, match.index)
      range.setEnd(node, match.index + match[0].length)
      if (!first || backwards) first = range
      const after = !cursor || range.compareBoundaryPoints(Range.END_TO_START, cursor) >= 0
      const before = !cursor || range.compareBoundaryPoints(Range.START_TO_END, cursor) <= 0
      if (backwards ? before : after) {
        next = range
        if (!backwards) break
      }
    }
    if (next && !backwards) break
  }
  const target = next ?? first
  if (!target) return false
  const field = document.activeElement
  if (field instanceof HTMLInputElement || field instanceof HTMLTextAreaElement) field.blur()
  selection.removeAllRanges()
  selection.addRange(target)
  target.startContainer.parentElement?.scrollIntoView({ block: "nearest" })
  return true
}

const run = (action: string, input: string) => pipe(
  Effect.try(() => {
    switch (action) {
      case "article": return read(document)
      case "selection": return selected()
      case "stop": return window.stop()
      case "zoom": return zoom(Number(input))
      case "find":
      case "previous": {
        const backwards = action === "previous"
        return page.find?.(input, false, backwards, true) ?? searchText(input, backwards)
      }
    }
  }),
  Effect.orElseSucceed(() => action === "find" || action === "previous" ? false : ""),
  Effect.runSync,
)

// The generator verifies each insertion point is a single string literal.
export const result = run("__CONSOLE_ACTION__", "__CONSOLE_INPUT__")

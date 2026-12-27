import * as Effect from "effect/Effect"
import * as Option from "effect/Option"
import { pipe } from "effect/Function"

import { watchLinks } from "./links"
import { titleBinding } from "./policy"

interface Page extends Window {
  readonly [titleBinding]?: (message: string) => void
}

// Servo's embedder can cancel loads, but lacks a network cookie policy.
// In its page world, restrict document.cookie in cross-origin frames.
// Chromium and WebKit have native cookie controls and run this in isolated worlds.
const embeddedCookies = Effect.gen(function*() {
  if (window === window.top) return
  const sameOrigin = yield* pipe(
    Effect.try(() => window.top?.document),
    Effect.option,
  )
  if (Option.isSome(sameOrigin)) return

  yield* Effect.try(() => Object.defineProperty(Document.prototype, "cookie", {
    enumerable: true,
    configurable: false,
    get: () => "",
    set: (_value: string) => {},
  }))
})

// Chromium can miss title-only updates. Keep the notification bounded, even
// if the DOM contains a very long title or an unpaired UTF-16 surrogate.
const watchTitle = (notify: (message: string) => void) => Effect.sync(() => {
  const title = () => document.title.slice(0, 2048).replace(/[\uD800-\uDFFF]/gu, "\uFFFD")
  document.addEventListener("DOMContentLoaded", () => {
    let previous = title()
    notify(previous)
    const head = document.head
    if (!head) return
    let pending = false
    new MutationObserver(() => {
      if (pending || previous === title()) return
      pending = true
      window.setTimeout(() => {
        pending = false
        const next = title()
        if (previous === next) return
        previous = next
        notify(next)
      }, 100)
    }).observe(head, { subtree: true, childList: true, characterData: true })
  }, { once: true })
})

Effect.runSync(Effect.gen(function*() {
  yield* watchLinks
  yield* Effect.ignore(embeddedCookies)
  const notify = (window as Page)[titleBinding]
  if (window === window.top && typeof notify === "function") yield* watchTitle(notify)
}))

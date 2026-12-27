import * as Effect from "effect/Effect"
import * as Option from "effect/Option"
import { pipe } from "effect/Function"

import { titleBinding } from "./policy"

const probe = (host: string, path: string) => pipe(
  Effect.tryPromise(() => fetch(`http://${host}:${location.port}${path}`, {
    mode: "no-cors",
    cache: "no-store",
  })),
  Effect.option,
  Effect.map(Option.isSome),
)

// A successful reply proves the lookalike domain was allowed to run. The
// frame should still be unable to read back its third-party cookie.
const embedded = Effect.gen(function*() {
  const allowed = new URL(`http://notgoogle-analytics.com:${location.port}/allowed`)
  const frame = document.createElement("iframe")
  frame.hidden = true
  frame.src = allowed.href
  const reply = Effect.callback<boolean>(resume => {
    const receive = (event: MessageEvent<unknown>) => {
      if (event.source !== frame.contentWindow || event.origin !== allowed.origin) return
      window.removeEventListener("message", receive)
      resume(Effect.succeed(event.data === "cookie blocked"))
    }
    window.addEventListener("message", receive)
    document.body.append(frame)
    return Effect.sync(() => window.removeEventListener("message", receive))
  })
  return yield* pipe(
    reply,
    Effect.timeoutOption("12 seconds"),
    Effect.ensuring(Effect.sync(() => frame.remove())),
  )
})

const reportCookieAccess = Effect.gen(function*() {
  const shared = yield* pipe(
    Effect.try(() => {
      document.cookie = "console_embed=1; Path=/"
      return document.cookie.includes("console_embed=")
    }),
    Effect.orElseSucceed(() => false),
  )
  parent.postMessage(shared ? "cookie shared" : "cookie blocked", `http://ordinary.test:${location.port}`)
})

const canvasBlocked = Effect.gen(function*() {
  const context = document.createElement("canvas").getContext("2d")
  if (!context) return false
  context.fillRect(0, 0, 1, 1)
  return yield* pipe(
    Effect.try(() => context.getImageData(0, 0, 1, 1)),
    Effect.match({
      onFailure: (failure) =>
        failure.cause instanceof DOMException && failure.cause.name === "SecurityError",
      onSuccess: () => false,
    }),
  )
})

const link = (href: string, expected: string) => Effect.gen(function*() {
  const target = document.createElement("a")
  target.href = href
  target.setAttribute("ping", "/blocked")
  target.hidden = true
  document.body.append(target)
  let protectedLink = false
  target.addEventListener("click", event => {
    event.preventDefault()
    protectedLink = !target.hasAttribute("ping") && target.href === new URL(expected, location.href).href
  })
  target.click()
  yield* Effect.sleep("1 millis")
  const restored = target.getAttribute("href") === href && target.getAttribute("ping") === "/blocked"
  target.remove()
  return protectedLink && restored
})

const ready = Effect.gen(function*() {
  if (titleBinding in window) return "Browser exposed its private title binding to the page"
  if (new Date().getTimezoneOffset() !== 0) return "Browser exposed the host time zone"
  if (navigator.language.toLowerCase() !== "en-us" ||
      navigator.languages.some(language => !["en-us", "en"].includes(language.toLowerCase())))
    return "Browser exposed the host language preferences"
  if (document.createElement("canvas").getContext("webgl")) return "Browser exposed WebGL"
  if (document.cookie.includes("console_fixture=") || localStorage.console_fixture)
    return "Browser reused storage from another tab or worker"
  document.cookie = "console_fixture=1; Path=/"
  localStorage.console_fixture = "1"
  if (!document.cookie.includes("console_fixture=1") || localStorage.console_fixture !== "1")
    return "Browser could not use first-party storage"
  if (!innerWidth || !innerHeight || innerWidth % 200 || innerHeight % 100)
    return "Browser exposed the exact viewport size"
  if (navigator.userAgent.includes("HeadlessChrome/") && !(yield* canvasBlocked))
    return "Chromium exposed readable canvas pixels"

  const frame = yield* embedded
  if (Option.isNone(frame)) return "Browser blocked a lookalike domain or its reply"
  if (!frame.value) return "Browser allowed embedded cookie access"
  if ((yield* probe("google-analytics.com", "/blocked")) ||
      (yield* probe(location.hostname, "/tracker-redirect")))
    return "Browser contacted a tracker"
  const signed = "/file?utm_source=required&%73ig=example"
  if (!(yield* link(signed, signed))) return "Browser changed a signed link"
  if (!(yield* link("/file?x=a%2fb&u%74m_source=test&x=2#end", "/file?x=a%2fb&x=2#end")))
    return "Browser changed the destination or left a tracking field"
  const video = "https://www.youtube.com/watch?v=Abcd-1234_X"
  if (!(yield* link(video + "&si=remove&feature=other&t=42#top", video + "&t=42&feature=shared#top")))
    return "Browser did not normalize the video link"
  const short = "https://youtu.be/Abcd-1234_X"
  if (!(yield* link(short, short + "?feature=shared")))
    return "Browser missed a short video link"
  return "Console browser test"
})

const check = Effect.gen(function*() {
  const heading = document.querySelector("h1")
  if (!heading || getComputedStyle(heading).color !== "rgb(1, 2, 3)")
    return "Browser did not apply the page style"
  const field = document.querySelector("input")
  if (!field) return "Browser did not create an input"
  field.addEventListener("click", () => {
    if (document.activeElement === field) document.title = "Console browser input focused"
  })
  field.addEventListener("input", () => {
    if (field.value === "z") document.title = "Console browser input typed"
  })
  window.addEventListener("scroll", () => {
    if (field.value === "z" && window.scrollY >= 100) document.title = "Console browser scrolled down"
  })
  return yield* ready
})

const main = pipe(check, Effect.matchCause({
  onSuccess: (title) => { document.title = title },
  onFailure: () => { document.title = "Browser page checks failed" },
}))

Effect.runFork(window === window.top ? main : reportCookieAccess)

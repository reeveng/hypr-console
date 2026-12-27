import * as Effect from "effect/Effect"

import { clean } from "./links.ts"
import { signatures, trackers } from "./policy.ts"

const check = (input: string, expected = input) => Effect.gen(function*() {
  const actual = clean(input)
  if (actual !== expected) {
    yield* Effect.fail(new Error(`Cleaning ${input} gave ${actual}, expected ${expected}`))
  }
  if (clean(actual) !== actual) {
    yield* Effect.fail(new Error(`Cleaning ${input} a second time changed the result`))
  }
})

Effect.runSync(Effect.gen(function*() {
  for (const key of trackers) {
    yield* check(`/?${key}=value`, "/")
    yield* check(`/?q=1&${key.toUpperCase()}&q=2#end`, "/?q=1&q=2#end")
  }
  for (const key of signatures) {
    yield* check(`/path?fbclid=1&${key.toUpperCase()}=required&utm_medium=email`)
  }
  yield* check("/?utm_campaign=x&%73ig=required")
  yield* check("/?q=a+b&u%74m_source=x&q=%2f&&msclkid=3#?gclid=4", "/?q=a+b&q=%2f&#?gclid=4")
  yield* check("/?%ff=x&broken=%&gclid=y&bad%=3", "/?%ff=x&broken=%&bad%=3")
  yield* check("/?fbclid=1&gclid=2#top", "/#top")
  yield* check("/?&utm_source=1&", "/?&")
  yield* check("/?next=utm_source&gclid_extra=2#?utm_campaign=x")
  yield* check("/?next=https%3A%2F%2Fexample.org%2F%3Fgclid%3D1")
  yield* check("/path#fragment?utm_source=x")
  yield* check("/path?")
  const id = "Abcd-1234_X"
  const watch = `https://www.youtube.com/watch?v=${id}`
  yield* check(watch, watch + "&feature=shared")
  yield* check(watch + "&feature=shared")
  yield* check(watch + "&feature=feed&t=3&si=a&feature=other&list=p%2fQ#time",
    watch + "&t=3&list=p%2fQ&feature=shared#time")
  yield* check(watch + "&%73i=a&u%74m_source=x&%66eature=feed", watch + "&feature=shared")
  yield* check(watch + "&si=a&sig=keep")
  for (const base of [
    `https://youtu.be/${id}`, `https://youtube.com/shorts/${id}`,
    `https://m.youtube.com/live/${id}`, `https://www.youtube-nocookie.com/embed/${id}`,
    `https://WWW.YOUTUBE.COM.:443/v/${id}`,
  ]) {
    yield* check(base + "#top", base + "?feature=shared#top")
    yield* check(base + "?si=tracking&t=5", base + "?t=5&feature=shared")
    yield* check(base + "?", base + "?feature=shared")
  }
  for (const other of [
    "https://youtube.com/watch?v=", "https://youtube.com/playlist?list=a",
    "https://youtube.com/watch?list=b", "https://youtube.com/embed/videoseries?list=x",
    "https://youtube.com/embed/live_stream?channel=b", "https://youtube.com/shorts",
    "https://youtube.com/shorts/one/more", "https://youtu.be/", "https://youtu.be/robots.txt",
    "https://youtube.com.example.org/watch?v=abc", "https://notyoutube.com/watch?v=abc",
    "https://www.youtube.com@example.org/watch?v=a", "https://example.org/?next=" + watch,
  ]) yield* check(other + (other.includes("?") ? "&" : "?") + "si=keep&feature=original")
}))

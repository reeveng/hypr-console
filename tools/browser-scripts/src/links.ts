import * as Effect from "effect/Effect"
import * as Option from "effect/Option"
import { pipe } from "effect/Function"

import {
  signatures, trackers, youtubeFeature, youtubeFields, youtubeHosts, youtubePaths, youtubeShortHosts,
} from "./policy.ts"

const signed = new Set<string>(signatures)
const tracking = new Set<string>(trackers)
const decode = Option.liftThrowable(decodeURIComponent)
const parse = Option.liftThrowable((href: string) => new URL(href))
const videoHosts = new Set<string>(youtubeHosts)
const shortHosts = new Set<string>(youtubeShortHosts)
const videoPaths = new Set<string>(youtubePaths)
const replacedFields = new Set<string>(youtubeFields)
const host = (hostname: string) => hostname.toLowerCase().replace(/\.$/, "")
const videoId = (id: string) => /^[\w-]+$/.test(id) && id !== "videoseries" && id !== "live_stream"

const video = (url: URL) => {
  if (url.protocol !== "https:" && url.protocol !== "http:") return false
  if (url.username || url.password) return false
  const name = host(url.hostname)
  const path = url.pathname.slice(1).replace(/\/$/, "")
  if (shortHosts.has(name)) return videoId(path)
  if (!videoHosts.has(name)) return false
  if (path === "watch") return url.searchParams.getAll("v").some(videoId)
  const [route, id, extra] = path.split("/")
  return extra === undefined && videoPaths.has(route) && !!id && videoId(id)
}

const youtubeVideo = (href: string) =>
  /youtu/i.test(href) && Option.exists(parse(href), video)

// Inspect the names only. Re-encoding the query would change repeated keys,
// blank values, plus signs and percent escapes that the destination may need.
export const clean = (href: string): string => {
  const hash = href.indexOf("#")
  const page = hash < 0 ? href : href.slice(0, hash)
  const start = page.indexOf("?")
  const shared = youtubeVideo(href)
  if (start < 0) return shared ? page + "?" + youtubeFeature + href.slice(page.length) : href

  const original = page.slice(start + 1)
  const fields = original.length === 0 ? [] : original.split("&")
  const keep: string[] = []
  for (const field of fields) {
    const key = pipe(
      decode(field.split("=", 1)[0]),
      Option.map((value) => value.toLowerCase()),
      Option.getOrElse(() => ""),
    )
    if (signed.has(key)) return href
    if (!tracking.has(key) && !(shared && replacedFields.has(key))) keep.push(field)
  }

  if (shared) keep.push(youtubeFeature)
  else if (keep.length === fields.length) return href
  const query = keep.length > 0 ? "?" + keep.join("&") : ""
  return page.slice(0, start) + query + href.slice(page.length)
}

type Link = HTMLAnchorElement | HTMLAreaElement

const webLink = (node: EventTarget): node is Link =>
  (node instanceof HTMLAnchorElement || node instanceof HTMLAreaElement) &&
  (node.protocol === "http:" || node.protocol === "https:")

const prepare = (link: Link, original: string) => Effect.try(() => {
  const ping = link.getAttribute("ping")
  const href = link.href
  const destination = clean(href)
  if (destination === href && ping === null) return

  // Keep the native action, including modifiers, download targets and cancellation.
  // Restore only the attributes the page hasn't changed in the meantime.
  if (ping !== null) link.removeAttribute("ping")
  if (destination !== href) link.setAttribute("href", destination)
  window.setTimeout(() => {
    if (destination !== href && link.getAttribute("href") === destination)
      link.setAttribute("href", original)
    if (ping !== null && !link.hasAttribute("ping")) link.setAttribute("ping", ping)
  }, 0)
})

const follow = (event: Event): void => pipe(
  Option.fromNullishOr(event.composedPath().find(webLink)),
  Option.flatMap((link) => pipe(
    Option.fromNullishOr(link.getAttribute("href")),
    Option.map((original) => prepare(link, original)),
  )),
  Option.getOrElse(() => Effect.void),
  Effect.ignore,
  Effect.runSync,
)

export const watchLinks = Effect.sync(() => {
  window.addEventListener("click", follow, true)
  window.addEventListener("auxclick", follow, true)
  const name = host(location.hostname)
  if (window !== window.top || !(videoHosts.has(name) || shortHosts.has(name))) return

  // YouTube can change videos in the same document without following an anchor.
  const update = () => Effect.runSync(Effect.ignore(Effect.try(() => {
    const href = location.href
    if (!youtubeVideo(href)) return
    const destination = clean(href)
    if (destination !== href) history.replaceState(history.state, "", destination)
  })))
  window.addEventListener("yt-navigate-finish", update)
  window.addEventListener("popstate", update)
  window.addEventListener("pageshow", update)
  update()
})

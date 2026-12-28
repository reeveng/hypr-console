import { match } from "effect/Boolean";
import { constant } from "effect/Function";

import { isNullish, isNotUndefined } from "effect/Predicate";
import { getOrElse, liftThrowable } from "effect/Option";
import { perform, withInput } from "./decision.ts";
import {
  signatures,
  trackers,
  youtubeFeature,
  youtubeFields,
  youtubeHosts,
  youtubePaths,
  youtubeShortHosts,
} from "./policy.ts";

const FIRST = 0;
const NEXT = 1;
const ABSENT = -1;
const AFTER_CLICK = 0;
const signed = new Set<string>(signatures);
const tracking = new Set<string>(trackers);
const decode = liftThrowable(decodeURIComponent);
const videoHosts = new Set<string>(youtubeHosts);
const shortHosts = new Set<string>(youtubeShortHosts);
const videoPaths = new Set<string>(youtubePaths);
const replacedFields = new Set<string>(youtubeFields);

function host({ hostname }: { hostname: string }) {
  return hostname.toLowerCase().replace(/\.$/u, "");
}

type VideoId = string & { readonly videoId: unique symbol };

function videoId(id: string): id is VideoId {
  return /^[\w-]+$/u.test(id) && id !== "videoseries" && id !== "live_stream";
}

type Sharing = "video" | "ordinary";

function sharing({ href }: { href: string }): Sharing {
  return match(/youtu/iu.test(href), {
    onFalse: constant("ordinary"),
    onTrue: classify.bind(globalThis, { href }),
  });
}

function classify({ href }: { href: string }): Sharing {
  try {
    const url = new URL(href);
    const web = ["https:", "http:"].includes(url.protocol) && !url.username && !url.password;
    const video = routeKind({ url }) === "video";

    return match(web && video, { onFalse: constant("ordinary"), onTrue: constant("video") });
  } catch {
    return "ordinary";
  }
}

function routeKind({ url }: { url: URL }): Sharing {
  const name = host(url);
  const path = url.pathname.slice(NEXT).replace(/\/$/u, "");
  const [route, id = "", extra] = path.split("/");
  const playback = path === "watch" && url.searchParams.getAll("v").some(videoId);
  const embedded = isNullish(extra) && videoPaths.has(route) && videoId(id);
  const video =
    (shortHosts.has(name) && videoId(path)) || (videoHosts.has(name) && (playback || embedded));

  return match(video, { onFalse: constant("ordinary"), onTrue: constant("video") });
}

/** Inspect only the field names so encoded values, duplicate keys and signatures survive unchanged. */
export function clean({ href }: { href: string }): string {
  const hash = href.indexOf("#");
  const page = href.slice(
    FIRST,
    match(hash === ABSENT, { onFalse: constant(hash), onTrue: constant(href.length) }),
  );
  const start = page.indexOf("?");
  const shared = sharing({ href }) === "video";
  const suffix = href.slice(page.length);
  const original = match(start === ABSENT, {
    onFalse: constant(page.slice(start + NEXT)),
    onTrue: constant(""),
  });
  const fields = match(Boolean(original), {
    onFalse: constant([]),
    onTrue: constant(original.split("&")),
  });
  const keep: string[] = [];
  let protectedUrl = false;

  for (const field of fields) {
    const [encoded] = field.split("=", NEXT);
    const key = getOrElse(decode(encoded), constant("")).toLowerCase();

    protectedUrl ||= signed.has(key);
    perform({
      condition: !tracking.has(key) && !(shared && replacedFields.has(key)),
      run: keep.push.bind(keep, field),
    });
  }

  perform({ condition: shared, run: keep.push.bind(keep, youtubeFeature) });
  const query = match(keep.length > FIRST, {
    onFalse: constant(""),
    onTrue: constant(`?${keep.join("&")}`),
  });
  const base = match(start === ABSENT, {
    onFalse: constant(page.slice(FIRST, start)),
    onTrue: constant(page),
  });

  return match(protectedUrl || (!shared && keep.length === fields.length), {
    onFalse: constant(`${base}${query}${suffix}`),
    onTrue: constant(href),
  });
}

type Link = HTMLAnchorElement | HTMLAreaElement;

function webLink(node: EventTarget): node is Link {
  return (
    (node instanceof HTMLAnchorElement || node instanceof HTMLAreaElement) &&
    ["http:", "https:"].includes(node.protocol)
  );
}

type LinkEdit = {
  link: Link;
  original: string;
  href: string;
  destination: string;
  ping: string | null;
};

function restore({ link, original, destination, href, ping }: LinkEdit) {
  perform({
    condition: destination !== href && link.getAttribute("href") === destination,
    run: link.setAttribute.bind(link, "href", original),
  });
  perform({
    condition: !isNullish(ping) && !link.hasAttribute("ping"),
    run: link.setAttribute.bind(link, "ping", ping ?? ""),
  });
}

function edit({ ...change }: LinkEdit) {
  const { link, ping, destination, href } = change;

  perform({ condition: !isNullish(ping), run: link.removeAttribute.bind(link, "ping") });
  perform({
    condition: destination !== href,
    run: link.setAttribute.bind(link, "href", destination),
  });
  globalThis.setTimeout(restore, AFTER_CLICK, change);
}

function hideSource({ link }: { link: Link }) {
  const rel = link.getAttribute("rel");
  const protectedRel = `${rel ?? ""} noreferrer`.trim();
  const restoreRel = match(isNullish(rel), {
    onFalse: constant(link.setAttribute.bind(link, "rel", rel ?? "")),
    onTrue: constant(link.removeAttribute.bind(link, "rel")),
  });

  link.setAttribute("rel", protectedRel);
  globalThis.setTimeout(() => {
    perform({ condition: link.getAttribute("rel") === protectedRel, run: restoreRel });
  }, AFTER_CLICK);
}

function prepare({ link }: { link: Link }) {
  const ping = link.getAttribute("ping");
  const original = link.getAttribute("href");
  const { href } = link;
  const destination = clean({ href });

  perform({
    condition: !isNullish(original) && (destination !== href || !isNullish(ping)),
    run: edit.bind(globalThis, { destination, href, link, original: original ?? "", ping }),
  });
  perform({
    condition:
      !isNullish(original) && link.origin !== globalThis.origin && !link.relList.contains("noreferrer"),
    run: hideSource.bind(globalThis, { link }),
  });
}

function follow({ inputEvent }: { inputEvent: Event }) {
  const link = inputEvent.composedPath().find(webLink);

  perform({
    condition: isNotUndefined(link),
    run: liftThrowable(prepare).bind(globalThis, { link: link! }),
  });
}

function replaceVideo() {
  const { href } = location;
  const destination = clean({ href });

  perform({
    condition: destination !== href && sharing({ href }) === "video",
    run: history.replaceState.bind(history, history.state, "", destination),
  });
}

const tryUpdate = liftThrowable(replaceVideo);

function update() {
  tryUpdate();
}

function watchNavigation() {
  globalThis.addEventListener("yt-navigate-finish", update);
  globalThis.addEventListener("popstate", update);
  globalThis.addEventListener("pageshow", update);
  update();
}

export function watchLinks() {
  const listener = withInput({ key: "inputEvent", run: follow });

  globalThis.addEventListener("click", listener, true);
  globalThis.addEventListener("auxclick", listener, true);
  const name = host(location);

  perform({
    condition: globalThis.self === globalThis.top && (videoHosts.has(name) || shortHosts.has(name)),
    run: watchNavigation,
  });
}

import { match } from "effect/Boolean";
import { Clock } from "effect/Clock";
import { constant, constVoid, type FunctionN } from "effect/Function";
import { get, set, make, type MutableRef } from "effect/MutableRef";
import { isNotNullish } from "effect/Predicate";
import { perform, withInput } from "./decision.ts";
import { titleBinding } from "./policy.ts";

const TIMEOUT = 12_000;
const ZERO = 0;
const PIXEL = 1;
const WIDTH = 200;
const HEIGHT = 100;
const THREADS = 4;
const AFTER_CLICK = 1;
const SCROLL = 100;
const BLOCKED = "cookie blocked";
const SHARED = "cookie shared";

type Access = typeof BLOCKED | typeof SHARED;
type Status = Access | "timeout";

class CheckFailureError extends Error {
  override readonly name = "CheckFailureError";
}

function fail({ message }: { message: string }): never {
  throw new CheckFailureError(message);
}

function verify({ condition, message }: { condition: boolean; message: string }) {
  match(condition, { onFalse: fail.bind(globalThis, { message }), onTrue: constVoid });
}

async function probe({ host, path }: { host: string; path: string }) {
  const controller = new AbortController();
  const timer = globalThis.setTimeout(controller.abort.bind(controller), TIMEOUT);

  try {
    await fetch(`http://${host}:${location.port}${path}`, {
      cache: "no-store",
      mode: "no-cors",
      signal: controller.signal,
    });

    return "reached";
  } catch {
    return "blocked";
  } finally {
    globalThis.clearTimeout(timer);
  }
}

type Frame = { frame: HTMLIFrameElement; allowed: URL };
type Reply = FunctionN<[status: Status], void>;

function receive(this: Frame & { resolve: Reply }, { event }: { event: MessageEvent<unknown> }) {
  const { frame, allowed, resolve } = this;
  const result = match(event.data === BLOCKED, {
    onFalse: constant<Access>(SHARED),
    onTrue: constant<Access>(BLOCKED),
  });

  perform({
    condition: event.source === frame.contentWindow && event.origin === allowed.origin,
    run: resolve.bind(globalThis, result),
  });
}

function listen(this: Frame & { signal: AbortSignal }, { resolve }: { resolve: Reply }) {
  const { signal, frame, allowed } = this;
  const run = receive.bind({ allowed, frame, resolve });

  globalThis.addEventListener("message", withInput({ key: "event", run }), { signal });
  signal.addEventListener("abort", resolve.bind(globalThis, "timeout"), { once: true });
  document.body.append(frame);
}

/** A lookalike domain must run without gaining access to third-party cookies. */
async function embedded() {
  const allowed = new URL(`http://notgoogle-analytics.com:${location.port}/allowed`);
  const frame = document.createElement("iframe");

  frame.setAttribute("hidden", "");
  frame.setAttribute("src", allowed.href);
  const controller = new AbortController();
  const timer = globalThis.setTimeout(controller.abort.bind(controller), TIMEOUT);

  try {
    const run = listen.bind({ allowed, frame, signal: controller.signal });

    return await new Promise<Status>(withInput({ key: "resolve", run }));
  } finally {
    globalThis.clearTimeout(timer);
    controller.abort();
    frame.remove();
  }
}

function setCookie({ name }: { name: string }) {
  // Exercise the same synchronous cookie setter available to page scripts.
  // oxlint-disable-next-line orbit/no-property-mutation, unicorn/no-document-cookie
  document.cookie = `${name}=1; Path=/`;
}

function access(): Access {
  try {
    setCookie({ name: "console_embed" });

    return match(document.cookie.includes("console_embed="), {
      onFalse: constant<Access>(BLOCKED),
      onTrue: constant<Access>(SHARED),
    });
  } catch {
    return BLOCKED;
  }
}

function reportCookieAccess() {
  globalThis.parent.postMessage(access(), `http://ordinary.test:${location.port}`);
}

function canvas() {
  const context = document.createElement("canvas").getContext("2d");
  const message = "Chromium exposed readable canvas pixels";

  verify({ condition: Boolean(context), message });
  context!.fillRect(ZERO, ZERO, PIXEL, PIXEL);

  try {
    context!.getImageData(ZERO, ZERO, PIXEL, PIXEL);
  } catch (error) {
    verify({ condition: error instanceof DOMException && error.name === "SecurityError", message });

    return;
  }

  fail({ message });
}

type LinkCheck = {
  target: HTMLAnchorElement;
  expected: string;
  protectedLink: MutableRef<boolean>;
};

function clicked(this: LinkCheck, { event }: { event: Event }) {
  event.preventDefault();
  const { target, expected, protectedLink } = this;
  const destination = new URL(expected, location.href);

  set(
    protectedLink,
    !target.hasAttribute("ping") &&
      target.href === destination.href &&
      target.relList.contains("noreferrer") === (destination.origin !== location.origin),
  );
}

function pause({ resolve }: { resolve: () => void }) {
  globalThis.setTimeout(resolve, AFTER_CLICK);
}

async function link({
  href,
  expected,
  message,
  ping = "/blocked",
}: {
  href: string;
  expected: string;
  message: string;
  ping?: string | null;
}) {
  const target = document.createElement("a");

  target.setAttribute("href", href);
  target.setAttribute("rel", "external");
  target.setAttribute("referrerpolicy", "unsafe-url");
  perform({
    condition: isNotNullish(ping),
    run: target.setAttribute.bind(target, "ping", ping ?? ""),
  });

  target.setAttribute("hidden", "");
  document.body.append(target);
  const protectedLink = make(false);
  const run = clicked.bind({ expected, protectedLink, target });

  target.addEventListener("click", withInput({ key: "event", run }));
  target.click();
  await new Promise<void>(withInput({ key: "resolve", run: pause }));
  const restored =
    target.getAttribute("href") === href &&
    target.getAttribute("ping") === ping &&
    target.getAttribute("rel") === "external";

  target.remove();
  verify({ condition: get(protectedLink) && restored, message });
}

function exposedLanguage(language: string) {
  return !["en-us", "en"].includes(language.toLowerCase());
}

function privacy() {
  verify({
    condition: !(titleBinding in globalThis),
    message: "Browser exposed its private title binding to the page",
  });
  const now = Clock.defaultValue().currentTimeMillisUnsafe();

  verify({
    condition: new Date(now).getTimezoneOffset() === ZERO,
    message: "Browser exposed the host time zone",
  });
  verify({
    condition:
      navigator.language.toLowerCase() === "en-us" && !navigator.languages.some(exposedLanguage),
    message: "Browser exposed the host language preferences",
  });
  verify({
    condition: !document.createElement("canvas").getContext("webgl"),
    message: "Browser exposed WebGL",
  });
  verify({
    condition:
      !document.cookie.includes("console_fixture=") && !localStorage.getItem("console_fixture"),
    message: "Browser reused storage from another tab or worker",
  });
  setCookie({ name: "console_fixture" });
  localStorage.setItem("console_fixture", "1");
  verify({
    condition:
      document.cookie.includes("console_fixture=1") &&
      localStorage.getItem("console_fixture") === "1",
    message: "Browser could not use first-party storage",
  });
  verify({
    condition:
      innerWidth > ZERO &&
      innerHeight > ZERO &&
      innerWidth % WIDTH === ZERO &&
      innerHeight % HEIGHT === ZERO,
    message: "Browser exposed the exact viewport size",
  });
  perform({ condition: navigator.userAgent.includes("HeadlessChrome/"), run: canvas });
}

type ThreadReporter = {
  addEventListener: (
    type: "message",
    receive: (event: MessageEvent<unknown>) => void,
    options: AddEventListenerOptions,
  ) => void;
};

async function reportedThreads({ port }: { port: ThreadReporter }) {
  const controller = new AbortController();
  const timer = globalThis.setTimeout(controller.abort.bind(controller), TIMEOUT);

  try {
    return await new Promise<unknown>((resolve) => {
      port.addEventListener("message", (event) => resolve(event.data), {
        once: true,
        signal: controller.signal,
      });
      controller.signal.addEventListener("abort", resolve.bind(globalThis, "timeout"));
    });
  } finally {
    globalThis.clearTimeout(timer);
    controller.abort();
  }
}

async function checkThreads() {
  const message = "Chromium exposed the host processor count";

  verify({ condition: navigator.hardwareConcurrency === THREADS, message });
  const source = new Blob(
    [
      'if ("onconnect" in self) onconnect = e => e.ports[0].postMessage(navigator.hardwareConcurrency);',
      "else postMessage(navigator.hardwareConcurrency);",
    ],
    { type: "text/javascript" },
  );
  const url = URL.createObjectURL(source);
  const worker = new Worker(url);
  const shared = new SharedWorker(url);

  try {
    shared.port.start();
    const [dedicated, common] = await Promise.all([
      reportedThreads({ port: worker }),
      reportedThreads({ port: shared.port }),
    ]);

    verify({ condition: dedicated === THREADS && common === THREADS, message });
  } finally {
    shared.port.close();
    worker.terminate();
    URL.revokeObjectURL(url);
  }
}

async function ready() {
  privacy();
  await match(navigator.userAgent.includes("HeadlessChrome/"), {
    onFalse: constVoid,
    onTrue: checkThreads,
  });
  const frame = await embedded();

  verify({
    condition: frame !== "timeout",
    message: "Browser blocked a lookalike domain or its reply",
  });
  verify({ condition: frame === BLOCKED, message: "Browser allowed embedded cookie access" });
  const message = "Browser contacted a tracker";

  verify({
    condition: (await probe({ host: "google-analytics.com", path: "/blocked" })) === "blocked",
    message,
  });
  verify({
    condition: (await probe({ host: location.hostname, path: "/tracker-redirect" })) === "blocked",
    message,
  });
  const signed = "/file?utm_source=required&%73ig=example";

  const outside = "https://example.org/plain";

  await link({
    expected: outside,
    href: outside,
    message: "Browser shared the referring page",
    ping: null,
  });
  await link({ expected: signed, href: signed, message: "Browser changed a signed link" });
  await link({
    expected: "/file?x=a%2fb&x=2#end",
    href: "/file?x=a%2fb&u%74m_source=test&x=2#end",
    message: "Browser changed the destination or left a tracking field",
  });
  const video = "https://www.youtube.com/watch?v=Abcd-1234_X";

  await link({
    expected: `${video}&t=42&feature=shared#top`,
    href: `${video}&si=remove&feature=other&t=42#top`,
    message: "Browser did not normalize the video link",
  });
  const short = "https://youtu.be/Abcd-1234_X";

  await link({
    expected: `${short}?feature=shared`,
    href: short,
    message: "Browser missed a short video link",
  });
}

function title({ text }: { text: string }) {
  const node = document.querySelector("title") ?? document.createElement("title");

  node.replaceChildren(text);
  document.head.append(node);
}

type Input = { field: HTMLInputElement };

function focused({ field }: Input) {
  perform({
    condition: document.activeElement === field,
    run: title.bind(globalThis, { text: "Console browser input focused" }),
  });
}

function typed({ field }: Input) {
  perform({
    condition: field.value === "z",
    run: title.bind(globalThis, { text: "Console browser input typed" }),
  });
}

function scrolled({ field }: Input) {
  perform({
    condition: field.value === "z" && globalThis.scrollY >= SCROLL,
    run: title.bind(globalThis, { text: "Console browser scrolled down" }),
  });
}

async function check() {
  try {
    const heading = document.querySelector("h1");

    verify({
      condition: isNotNullish(heading) && getComputedStyle(heading).color === "rgb(1, 2, 3)",
      message: "Browser did not apply the page style",
    });
    const field = document.querySelector("input");

    verify({ condition: isNotNullish(field), message: "Browser did not create an input" });
    const input = { field: field! };

    field!.addEventListener("click", focused.bind(globalThis, input));
    field!.addEventListener("input", typed.bind(globalThis, input));
    globalThis.addEventListener("scroll", scrolled.bind(globalThis, input));
    await ready();
    title({ text: "Console browser test" });
  } catch (error) {
    const text =
      (error instanceof CheckFailureError && error.message) || "Browser page checks failed";

    title({ text });
  }
}

function start() {
  void check();
}

match(globalThis.self === globalThis.top, { onFalse: reportCookieAccess, onTrue: start });

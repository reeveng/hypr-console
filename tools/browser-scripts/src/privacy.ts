import { make, get, set, type MutableRef } from "effect/MutableRef";
import { constant, constVoid, type FunctionN } from "effect/Function";
import { isFunction } from "effect/Predicate";
import { liftThrowable, isNone } from "effect/Option";
import { perform } from "./decision.ts";
import { watchLinks } from "./links.ts";
import { titleBinding } from "./policy.ts";

type Notify = FunctionN<[message: string], void>;
type Page = Window & { readonly [titleBinding]?: Notify };
const LIMIT = 2048;
const FIRST = 0;
const TITLE_DELAY = 100;
const page: Page = globalThis.self;

function topDocument() {
  return globalThis.top!.document;
}

function blockForeignCookies() {
  // Servo has no native third-party cookie policy. Cross-origin frames need a read-only cookie accessor.
  // oxlint-disable-next-line orbit/no-property-mutation
  Object.defineProperty(Document.prototype, "cookie", {
    configurable: false,
    enumerable: true,
    get: constant(""),
    set: constVoid,
  });
}

function title() {
  return document.title.slice(FIRST, LIMIT).replaceAll(/[\uD800-\uDFFF]/gu, "\uFFFD");
}

function watchTitle({ notify }: { notify: Notify }) {
  const previous = title();

  notify(previous);
  const state = make({ pending: false, previous });
  const watch = { notify, state };

  perform({ condition: Boolean(document.head), run: observe.bind(globalThis, watch) });
}

type Watch = { notify: Notify; state: MutableRef<{ previous: string; pending: boolean }> };

function observe({ ...watch }: Watch) {
  const observer = new MutationObserver(changed.bind(globalThis, watch));

  observer.observe(document.head, { characterData: true, childList: true, subtree: true });
}

function changed({ notify, state }: Watch) {
  const { pending, previous } = get(state);

  perform({
    condition: !pending && previous !== title(),
    run: schedule.bind(globalThis, { notify, state }),
  });
}

function schedule({ notify, state }: Watch) {
  set(state, { ...get(state), pending: true });
  globalThis.setTimeout(publish, TITLE_DELAY, { notify, state });
}

function publish({ notify, state }: Watch) {
  const { previous } = get(state);
  const next = title();

  set(state, { pending: false, previous: next });
  perform({ condition: previous !== next, run: notify.bind(globalThis, next) });
}

watchLinks();
perform({
  condition: page !== globalThis.top && isNone(liftThrowable(topDocument)()),
  run: liftThrowable(blockForeignCookies),
});
const notify = page[titleBinding];

perform({
  condition: page === globalThis.top && isFunction(notify),
  run: globalThis.addEventListener.bind(
    globalThis,
    "DOMContentLoaded",
    watchTitle.bind(globalThis, { notify: notify! }),
    { once: true },
  ),
});

import { match } from "effect/Boolean";
import { constant, constNull, constUndefined, untupled } from "effect/Function";
import { type, when, exhaustive } from "effect/Match";
import { isUnknown, isNotNullish } from "effect/Predicate";
import { perform } from "../decision.ts";
import {
  Command,
  type Bookmark,
  type BookmarkNode,
  type BrowserApi,
  type Message,
  type Tab,
  type Sender,
  type MessageOf,
} from "./api.ts";

type OpenName = "open";
type GoName = "go";
type FindName = "find";
type ShowName = "show";
type AskName = "ask";
declare const browser: BrowserApi;
const ZERO = 0;
const SAID = 0;
const FROM = 1;

function host({ url = "" }: { url?: string }) {
  try {
    return new URL(url).host;
  } catch {
    return "";
  }
}

function engine({ name, isDefault }: { name: string; isDefault?: boolean }) {
  return { here: Boolean(isDefault), name };
}

async function engines() {
  const all = await browser.search.get();

  const preferred: ReturnType<typeof engine>[] = [];
  const others: ReturnType<typeof engine>[] = [];

  for (const entry of all.map(engine)) {
    const list = match(entry.here, { onFalse: constant(others), onTrue: constant(preferred) });

    list.push(entry);
  }

  return [...preferred, ...others];
}

async function ask({ said: { query, engine: name } }: { said: MessageOf<AskName> }) {
  const options = match(Boolean(name), {
    onFalse: constant({ query }),
    onTrue: constant({ engine: name, query }),
  });

  await browser.search.search(options);

  return Command.completed;
}

async function find({ said: { query }, from }: { said: MessageOf<FindName>; from: Sender }) {
  const lookup = browser.find.find.bind(browser.find);
  const result = await lookup(query, { tabId: from.tab!.id });

  return { many: (result && result.count) ?? ZERO };
}

function show({ said: { at }, from }: { said: MessageOf<ShowName>; from: Sender }) {
  return match(Boolean(from.tab), {
    onFalse: constant(Command.unavailable),
    onTrue: highlight.bind(globalThis, { at, from }),
  });
}

async function highlight({ at, from }: { at: number; from: Sender }) {
  await browser.find.highlightResults({ rangeIndex: at, tabId: from.tab!.id });

  return Command.completed;
}

async function unfind() {
  await browser.find.removeHighlighting();

  return Command.completed;
}

function tabInfo(this: Sender, { id, title, url, active }: Tab) {
  const here = match(Boolean(this.tab), {
    onFalse: constant(active),
    onTrue: constant(Boolean(this.tab && id === this.tab.id)),
  });

  return { here, host: host({ url }), id, title };
}

async function tabs({ from }: { from: Sender }) {
  const all = await browser.tabs.query({ currentWindow: true });

  return all.map(tabInfo.bind(from));
}

async function go({ said: { id } }: { said: MessageOf<GoName> }) {
  await browser.tabs.update(id, { active: true });

  return Command.completed;
}

async function create() {
  await browser.tabs.create({});

  return Command.completed;
}

async function remove({ tab }: Sender) {
  await browser.tabs.remove(tab!.id);

  return Command.completed;
}

function close({ from }: { from: Sender }) {
  return match(Boolean(from.tab), {
    onFalse: constant(Command.alreadyClosed),
    onTrue: remove.bind(globalThis, from),
  });
}

async function reopen() {
  await browser.sessions.restore();

  return Command.completed;
}

async function open({ said: { url } }: { said: MessageOf<OpenName> }) {
  await browser.tabs.create({ active: false, url });

  return Command.completed;
}

function address() {
  return browser.around.address();
}

function menu() {
  return browser.around.menu();
}

function keyboard() {
  return browser.around.keyboard();
}

type Request = { said: Message | null; from: Sender };
const route = type<Request>().pipe(
  when({ said: { say: "engines" } }, engines),
  when({ said: { say: "ask" } }, ask),
  when({ said: { say: "find" } }, find),
  when({ said: { say: "show" } }, show),
  when({ said: { say: "unfind" } }, unfind),
  when({ said: { say: "tabs" } }, tabs),
  when({ said: { say: "go" } }, go),
  when({ said: { say: "new" } }, create),
  when({ said: { say: "close" } }, close),
  when({ said: { say: "reopen" } }, reopen),
  when({ said: { say: "open" } }, open),
  when({ said: { say: "address" } }, address),
  when({ said: { say: "menu" } }, menu),
  when({ said: { say: "keyboard" } }, keyboard),
  when(isUnknown, constUndefined),
  exhaustive,
);

function failure({ said }: Request) {
  return match(Boolean(said && ["engines", "tabs", "find"].includes(said.say)), {
    onFalse: constant(Command.failed),
    onTrue: constNull,
  });
}

/** Firefox must receive a synchronous undefined when a message belongs to another listener. */
function receive({ [SAID]: said, [FROM]: from }: [Message | null, Sender]) {
  const request = { from, said };

  try {
    const result = route(request);

    return match(isNotNullish(result), {
      onFalse: constUndefined,
      onTrue: respond.bind(globalThis, { request, result }),
    });
  } catch {
    return Promise.resolve(failure(request));
  }
}

async function respond({
  result,
  request,
}: {
  result: ReturnType<typeof route>;
  request: Request;
}) {
  try {
    return await result;
  } catch {
    return failure(request);
  }
}

browser.runtime.onMessage.addListener(untupled(receive));

function under({ children, url, title, id }: BookmarkNode): Bookmark[] {
  const leaf = match(Boolean(url), {
    onFalse: constant([]),
    onTrue: constant([{ id, title: (title ?? "").replaceAll(/\s+/gu, " ").trim(), url: url! }]),
  });

  return match(Boolean(children), {
    onFalse: constant(leaf),
    onTrue: descend.bind(globalThis, { children: children! }),
  });
}

function descend({ children }: { children: readonly BookmarkNode[] }): Bookmark[] {
  return children.flatMap(under);
}

type IndexState = "idle" | "indexing" | "queued";
let indexing: IndexState = "idle";

function queue() {
  indexing = "queued";
}

async function writeIndex() {
  try {
    const tree = await browser.bookmarks.getTree();

    return await browser.around.bookmarks(tree.flatMap(under));
  } catch {
    return Command.failed;
  }
}

/** Coalesce changes during a write into one more pass. */
async function refresh() {
  indexing = "indexing";
  await writeIndex();
  finish();
}

function finish() {
  const again = indexing === "queued";

  indexing = "idle";
  perform({ condition: again, run: tell });
}

function start() {
  void refresh();
}

function tell() {
  match(indexing === "idle", { onFalse: queue, onTrue: start });
}

browser.bookmarks.onCreated.addListener(tell);
browser.bookmarks.onChanged.addListener(tell);
browser.bookmarks.onRemoved.addListener(tell);
tell();

const ONCE = "once";
const DEFAULT_STORE = "firefox-default";

type Navigation = { tabId: number; url: string };

async function apart({ tab, url }: { tab: Tab; url: string }) {
  const where = host({ url });
  const name = match(Boolean(where), {
    onFalse: constant(ONCE),
    onTrue: constant(`${ONCE}: ${where}`),
  });
  const { cookieStoreId } = await browser.contextualIdentities.create({
    color: "pink",
    icon: "fingerprint",
    name,
  });

  await browser.tabs.create({
    active: tab.active,
    cookieStoreId,
    index: tab.index,
    url,
    windowId: tab.windowId,
  });
  await browser.tabs.remove(tab.id);

  return { cancel: true };
}

async function redirect({ tabId, url }: Navigation) {
  try {
    const tab = await browser.tabs.get(tabId);

    return await match(tab.cookieStoreId === DEFAULT_STORE, {
      onFalse: constant({}),
      onTrue: apart.bind(globalThis, { tab, url }),
    });
  } catch {
    return {};
  }
}

function navigate({ ...request }: Navigation) {
  return match(request.tabId >= ZERO, {
    onFalse: constant({}),
    onTrue: redirect.bind(globalThis, request),
  });
}

browser.webRequest.onBeforeRequest.addListener(
  navigate,
  { types: ["main_frame"], urls: ["<all_urls>"] },
  ["blocking"],
);

function store({ cookieStoreId }: Tab) {
  return cookieStoreId;
}

async function sweep() {
  try {
    const identities = await browser.contextualIdentities.query({});
    const openTabs = await browser.tabs.query({});
    const held = new Set(openTabs.map(store));
    const unused: Promise<unknown>[] = [];

    for (const { name, cookieStoreId } of identities) {
      perform({
        condition: name.startsWith(ONCE) && !held.has(cookieStoreId),
        run: discard.bind(globalThis, { cookieStoreId, unused }),
      });
    }

    await Promise.all(unused);

    return Command.completed;
  } catch {
    return Command.failed;
  }
}

function discard({ unused, cookieStoreId }: { unused: Promise<unknown>[]; cookieStoreId: string }) {
  unused.push(browser.contextualIdentities.remove(cookieStoreId));
}

function removed() {
  void sweep();
}

browser.tabs.onRemoved.addListener(removed);

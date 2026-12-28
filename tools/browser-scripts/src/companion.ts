import { match } from "effect/Boolean";
import { constant, constNull, constUndefined, type FunctionN, untupled } from "effect/Function";
import { isNotUndefined } from "effect/Predicate";
import { perform } from "./decision.ts";

type Listener<Args extends unknown[] = []> = {
  addListener: FunctionN<[callback: FunctionN<Args, void>], void>;
};
type NativePort = {
  onDisconnect: Listener;
  postMessage: FunctionN<[message: { domain: string | null }], void>;
};
type ActiveTab = { active: boolean } & { incognito: boolean } & { url?: string };
type Update = [id: number, change: { url?: string }, tab: ActiveTab];
type Focused = { id: number; focused: boolean } & { incognito: boolean };
type Browser = {
  runtime: {
    connectNative: FunctionN<[name: string], NativePort>;
    lastError?: { message?: string };
    onStartup: Listener;
  };
  windows: {
    getLastFocused: FunctionN<[query: { windowTypes: string[] }], Promise<Focused>>;
    onFocusChanged: Listener;
  };
  tabs: {
    query: FunctionN<[query: { active: true; windowId: number }], Promise<ActiveTab[]>>;
    onActivated: Listener;
    onUpdated: Listener<Update>;
  };
  alarms: {
    onAlarm: Listener;
    create: FunctionN<[name: string, schedule: { periodInMinutes: number }], void>;
  };
};
declare global {
  var browser: Browser | undefined;
  var chrome: Browser;
}
const api = globalThis.browser ?? globalThis.chrome;
const ALARM_MINUTES = 0.5;
const UPDATE_MS = 10_000;
const CHANGE = 1;
const TAB = 2;
let port: NativePort | null = constNull();
let revision = 0;
const NEXT = 1;

function disconnected({ native }: { native: NativePort }) {
  const { lastError: _lastError } = api.runtime;

  port = match(port === native, { onFalse: constant(port), onTrue: constNull });
}

function connect() {
  const native = api.runtime.connectNative("org.console.habits");

  native.onDisconnect.addListener(disconnected.bind(globalThis, { native }));
  port = native;

  return native;
}

function report({ url }: { url?: string }) {
  const address = new URL(url || "about:blank");
  const domain = match(["http:", "https:"].includes(address.protocol), {
    onFalse: constNull,
    onTrue: constant(address.hostname),
  });
  const active = port ?? connect();

  const send = active.postMessage.bind(active);

  send({ domain });
}

async function inspectTab({ checking, windowId }: { checking: number; windowId: number }) {
  const [tab] = await api.tabs.query({ active: true, windowId });

  perform({
    condition: checking === revision && Boolean(tab) && !tab.incognito,
    run: report.bind(globalThis, tab),
  });
}

async function sendActiveDomain() {
  revision += NEXT;
  const checking = revision;

  try {
    const focused = await api.windows.getLastFocused({ windowTypes: ["normal"] });

    return await match(focused.focused && !focused.incognito, {
      onFalse: constUndefined,
      onTrue: inspectTab.bind(globalThis, { checking, windowId: focused.id }),
    });
  } catch {
    return constNull();
  }
}

function refresh() {
  void sendActiveDomain();
}

function updated({ [CHANGE]: change, [TAB]: tab }: Update) {
  perform({ condition: tab.active && isNotUndefined(change.url), run: refresh });
}

api.windows.onFocusChanged.addListener(refresh);
api.tabs.onActivated.addListener(refresh);
api.tabs.onUpdated.addListener(untupled(updated));
api.runtime.onStartup.addListener(refresh);
api.alarms.onAlarm.addListener(refresh);
api.alarms.create("active-domain", { periodInMinutes: ALARM_MINUTES });
globalThis.setInterval(refresh, UPDATE_MS);
refresh();

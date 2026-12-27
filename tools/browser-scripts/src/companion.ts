interface Listener<Args extends unknown[] = []> {
  addListener(callback: (...args: Args) => void): void;
}

interface NativePort {
  onDisconnect: Listener;
  postMessage(message: { domain: string | null }): void;
}

interface ActiveTab {
  active: boolean;
  incognito: boolean;
  url?: string;
}

interface Browser {
  runtime: {
    connectNative(name: string): NativePort;
    lastError?: { message?: string };
    onStartup: Listener;
  };
  windows: {
    getLastFocused(query: { windowTypes: string[] }): Promise<{
      id: number; focused: boolean; incognito: boolean;
    }>;
    onFocusChanged: Listener;
  };
  tabs: {
    query(query: { active: true; windowId: number }): Promise<ActiveTab[]>;
    onActivated: Listener;
    onUpdated: Listener<[number, { url?: string }, ActiveTab]>;
  };
  alarms: {
    onAlarm: Listener;
    create(name: string, schedule: { periodInMinutes: number }): void;
  };
}

const host = globalThis as typeof globalThis & { browser?: Browser; chrome: Browser };
const api = host.browser ?? host.chrome;
let port: NativePort | undefined;
let revision = 0;

function connection() {
  if (!port) {
    const native = api.runtime.connectNative("org.console.habits");
    native.onDisconnect.addListener(() => {
      // Read Chrome's lastError so a missing host can be retried quietly.
      void api.runtime.lastError;
      if (port === native) port = undefined;
    });
    port = native;
  }
  return port;
}

async function sendActiveDomain() {
  const checking = ++revision;
  try {
    const window = await api.windows.getLastFocused({ windowTypes: ["normal"] });
    if (!window.focused || window.incognito) return;
    const [tab] = await api.tabs.query({ active: true, windowId: window.id });
    if (checking !== revision || !tab || tab.incognito) return;

    let domain: string | null = null;
    if (tab.url) {
      const url = new URL(tab.url);
      if (url.protocol === "http:" || url.protocol === "https:") {
        domain = url.hostname;
      }
    }
    connection().postMessage({ domain });
  } catch {
    // The window or the native port may close during an asynchronous lookup.
  }
}

api.windows.onFocusChanged.addListener(sendActiveDomain);
api.tabs.onActivated.addListener(sendActiveDomain);
api.tabs.onUpdated.addListener((_id, change, tab) => {
  if (tab.active && change.url !== undefined) sendActiveDomain();
});
api.runtime.onStartup.addListener(sendActiveDomain);
api.alarms.onAlarm.addListener(sendActiveDomain);
api.alarms.create("active-domain", { periodInMinutes: 0.5 });
setInterval(sendActiveDomain, 10_000);
sendActiveDomain();

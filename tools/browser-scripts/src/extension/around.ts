import { publish } from "../host.ts";
import { match } from "effect/Boolean";
import { constant, type FunctionN } from "effect/Function";
import { isNotNullish } from "effect/Predicate";
import { withInput } from "../decision.ts";
import { Command, type Bookmark } from "./api.ts";

type BrowserWindow = {
  focus: () => void;
  readonly gURLBar?: { select: () => void };
  readonly PanelUI?: { show: () => void };
};
type DesktopProcess = {
  readonly stdin: {
    write: FunctionN<[text: string], Promise<unknown>>;
    close: () => Promise<unknown>;
  };
  wait: () => Promise<{ readonly exitCode: number }>;
};
type Pipe = "pipe";
type Start = { command: string; stdin?: Pipe };
declare const ExtensionAPI: new () => object;
declare const Services: {
  readonly wm: { getMostRecentWindow: FunctionN<[kind: string], BrowserWindow | null> };
};
declare const ChromeUtils: {
  importESModule: FunctionN<
    [path: string],
    {
      readonly Subprocess: {
        call: FunctionN<
          [options: Start & { arguments: readonly string[] }],
          Promise<DesktopProcess>
        >;
      };
    }
  >;
};

function desktopProcess({ ...options }: Start) {
  const { Subprocess } = ChromeUtils.importESModule("resource://gre/modules/Subprocess.sys.mjs");

  return Subprocess.call({ ...options, arguments: [] });
}

function activate({ target, run }: { target: BrowserWindow; run: () => void }) {
  target.focus();
  run();

  return Command.completed;
}

function address() {
  const target = Services.wm.getMostRecentWindow("navigator:browser");
  const bar = target && target.gURLBar;

  return match(isNotNullish(bar), {
    onFalse: constant(Command.unavailable),
    onTrue: select.bind(globalThis, { target: target! }),
  });
}

function select({ target }: { target: BrowserWindow }) {
  const bar = target.gURLBar!;

  return activate({ run: bar.select.bind(bar), target });
}

function menu() {
  const target = Services.wm.getMostRecentWindow("navigator:browser");
  const panel = target && target.PanelUI;

  return match(isNotNullish(panel), {
    onFalse: constant(Command.unavailable),
    onTrue: show.bind(globalThis, { target: target! }),
  });
}

function show({ target }: { target: BrowserWindow }) {
  const panel = target.PanelUI!;

  return activate({ run: panel.show.bind(panel), target });
}

async function focusChrome({ run }: { run: typeof menu }) {
  try {
    return await Promise.resolve(run());
  } catch {
    return Command.failed;
  }
}

const ICON_TIMEOUT = 12_000;
const HEX = 16;
const DIGITS = 2;
const SUCCESS = 0;

function hex(byte: number) {
  return byte.toString(HEX).padStart(DIGITS, "0");
}

async function picture({ url }: { url: string }) {
  try {
    const answer = await fetch(`page-icon:${url}`, { signal: AbortSignal.timeout(ICON_TIMEOUT) });
    const bytes = new Uint8Array(await answer.arrayBuffer());

    return Array.from(bytes, hex).join("");
  } catch {
    return "";
  }
}

async function appendBookmark({
  pending,
  entry: { id, url, title },
}: {
  pending: Promise<string[]>;
  entry: Bookmark;
}) {
  const lines = await pending;
  const icon = await picture({ url });

  lines.push([id, url, title, icon].join("\t"));

  return lines;
}

async function bookmarkIndex({ bookmarks }: { bookmarks: readonly Bookmark[] }) {
  try {
    let pending = Promise.resolve<string[]>([]);

    for (const entry of bookmarks) {
      pending = appendBookmark({ entry, pending });
    }

    const lines = await pending;
    const running = await desktopProcess({
      command: "/usr/local/bin/bookmarks-index",
      stdin: "pipe",
    });

    await running.stdin.write(`${lines.join("\n")}\n`);
    await running.stdin.close();
    const { exitCode } = await running.wait();

    return match(exitCode === SUCCESS, {
      onFalse: constant({ ...Command.failed, exitCode }),
      onTrue: constant(Command.completed),
    });
  } catch {
    return Command.failed;
  }
}

async function keyboard() {
  try {
    await desktopProcess({ command: "/usr/local/bin/keyboard-show" });

    return Command.started;
  } catch {
    return Command.failed;
  }
}

class Around extends ExtensionAPI {
  readonly around = {
    address: focusChrome.bind(globalThis, { run: address }),
    bookmarks: withInput({ key: "bookmarks", run: bookmarkIndex }),
    keyboard,
    menu: focusChrome.bind(globalThis, { run: menu }),
  };

  getAPI() {
    return { around: this.around };
  }
}

publish({ around: Around });

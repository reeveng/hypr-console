import type { FunctionN } from "effect/Function";

export const Command = {
  alreadyClosed: { state: "already-closed" },
  completed: { state: "completed" },
  failed: { state: "failed" },
  started: { state: "started" },
  unavailable: { state: "unavailable" },
} as const;
export type Completion =
  | typeof Command.completed
  | (typeof Command.failed & { readonly exitCode?: number });
export type CommandOutcome =
  | Completion
  | typeof Command.unavailable
  | typeof Command.alreadyClosed
  | typeof Command.started;
export type Bookmark = {
  readonly id: string;
  readonly title: string;
  readonly url: string;
};
export type BookmarkNode = Pick<Bookmark, "id"> & {
  readonly title?: string;
  readonly url?: string;
  readonly children?: readonly BookmarkNode[];
};
export type Tab = TabAddress & {
  readonly id: number;
  readonly index: number;
  readonly windowId: number;
  readonly active: boolean;
};
export type Sender = {
  readonly tab?: Tab;
};
type Arguments = {
  engines: object;
  ask: { readonly query: string; readonly engine?: string };
  find: { readonly query: string };
  show: { readonly at: number };
  unfind: object;
  tabs: object;
  go: { readonly id: number };
  new: object;
  close: object;
  reopen: object;
  open: { readonly url: string };
  address: object;
  menu: object;
  keyboard: object;
};
export type Answers = {
  engines: readonly { readonly name: string; readonly here: boolean }[];
  ask: Completion;
  find: { readonly many: number };
  show: CommandOutcome;
  unfind: Completion;
  tabs: readonly (Pick<Tab, "title" | "id"> & {
    readonly host: string;
    readonly here: boolean;
  })[];
  go: Completion;
  new: Completion;
  close: CommandOutcome;
  reopen: Completion;
  open: Completion;
  address: CommandOutcome;
  menu: CommandOutcome;
  keyboard: CommandOutcome;
};
export type Message = {
  [Name in keyof Arguments]: { readonly say: Name } & Arguments[Name];
}[keyof Arguments];
export type MessageOf<Name extends keyof Answers> = Extract<Message, { say: Name }>;
type ChangeEvent = {
  addListener: FunctionN<[listener: FunctionN<[], void>], void>;
};
type Identity = {
  readonly name: string;
  readonly cookieStoreId: string;
};
type Guard = {
  readonly cancel?: boolean;
};
export type BrowserApi = {
  readonly search: {
    get: FunctionN<[], Promise<readonly { readonly name: string; readonly isDefault?: boolean }[]>>;
    search: FunctionN<[options: Arguments["ask"]], Promise<void>>;
  };
  readonly find: {
    find: FunctionN<
      [query: string, options: { readonly tabId: number }],
      Promise<{ readonly count: number } | undefined>
    >;
    highlightResults: FunctionN<
      [options: { readonly tabId: number; readonly rangeIndex: number }],
      Promise<void>
    >;
    removeHighlighting: FunctionN<[], Promise<void>>;
  };
  readonly tabs: {
    get: FunctionN<[id: number], Promise<Tab>>;
    query: FunctionN<[options: { readonly currentWindow?: boolean }], Promise<readonly Tab[]>>;
    update: FunctionN<[id: number, options: { readonly active: boolean }], Promise<Tab>>;
    create: FunctionN<[options: Partial<Omit<Tab, "id">>], Promise<Tab>>;
    remove: FunctionN<[id: number], Promise<void>>;
    readonly onRemoved: ChangeEvent;
  };
  readonly sessions: { restore: FunctionN<[], Promise<unknown>> };
  readonly around: {
    address: FunctionN<[], Promise<CommandOutcome>>;
    menu: FunctionN<[], Promise<CommandOutcome>>;
    keyboard: FunctionN<[], Promise<CommandOutcome>>;
    bookmarks: FunctionN<[bookmarks: readonly Bookmark[]], Promise<Completion>>;
  };
  readonly bookmarks: {
    getTree: FunctionN<[], Promise<readonly BookmarkNode[]>>;
    readonly onCreated: ChangeEvent;
    readonly onChanged: ChangeEvent;
    readonly onRemoved: ChangeEvent;
  };
  readonly contextualIdentities: {
    create: FunctionN<
      [options: { readonly name: string; readonly color: string; readonly icon: string }],
      Promise<Identity>
    >;
    query: FunctionN<[options: Record<string, never>], Promise<readonly Identity[]>>;
    remove: FunctionN<[id: string], Promise<unknown>>;
  };
  readonly webRequest: {
    readonly onBeforeRequest: {
      addListener: FunctionN<
        [
          listener: FunctionN<
            [request: { readonly tabId: number; readonly url: string }],
            Guard | Promise<Guard>
          >,
          match: { readonly urls: readonly string[]; readonly types: readonly string[] },
          flags: readonly string[],
        ],
        void
      >;
    };
  };
  readonly runtime: {
    getURL: FunctionN<[resource: string], string>;
    sendMessage: <Name extends keyof Answers>({
      ...message
    }: MessageOf<Name>) => Promise<Answers[Name]>;
    readonly onMessage: {
      addListener: FunctionN<
        [
          listener: FunctionN<
            [message: Message | null, sender: Sender],
            Promise<unknown> | undefined
          >,
        ],
        void
      >;
    };
  };
};
type TabAddress = {
  readonly title?: string;
  readonly url?: string;
  readonly cookieStoreId?: string;
};

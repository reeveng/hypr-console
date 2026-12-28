/** Arrows move between targets or spell labels. A chooses, B backs out and Y shows labels. */
import { page, publish, PAD_INSTALLED } from "../host.ts";
import { match } from "effect/Boolean";
import { constant, constNull, constVoid, type FunctionN, untupled } from "effect/Function";
import { type, when, exhaustive } from "effect/Match";
import { isUnknown, isNullish, isNotNullish, isFunction, isObject } from "effect/Predicate";
import { fromNullishOr, getOrThrowWith, liftPredicate, toArray } from "effect/Option";
import { sort } from "effect/Array";
import { ensure, perform, withInput } from "../decision.ts";
import type { Answers, BrowserApi, MessageOf } from "./api.ts";

type Way = "u" | "r" | "d" | "l";
type HintMode = "take" | "new";
type PageElement = HTMLElement & { readonly disabled?: boolean };

type PadLogic = {
  readonly memory: WebAssembly.Memory;
  readonly hint_label: FunctionN<[count: number, index: number], bigint>;
  readonly geometry_buffer: FunctionN<[count: number], number>;
  readonly place_hints: FunctionN<[width: number, height: number], void>;
  readonly walk_toward: FunctionN<
    [x: number, y: number, dx: number, dy: number, standing: number],
    number
  >;
};

type Item = {
  readonly element: PageElement;
  readonly rect: DOMRect;
};

type Mark = {
  readonly label: string;
  readonly node: HTMLElement;
  readonly wrote: HTMLElement;
};

type TargetMark = Mark & {
  readonly target: PageElement;
  readonly take?: never;
  readonly rect: DOMRect;
};

type DeedMark = Mark & {
  readonly target?: never;
  readonly take: () => unknown;
};

type Hints = {
  readonly mode: HintMode;
  readonly marks: readonly (TargetMark | DeedMark)[];
  readonly bar: HTMLElement;
  readonly wasm: PadLogic;
  readonly typed: string;
};

type Purpose = "query" | "tab";
type CardRow = {
  readonly purpose: Purpose;
  readonly key: string;
  readonly says: string;
  readonly aside: string;
  readonly now: boolean;
  readonly does: ({ text }: { text: string }) => unknown;
};

type CardRequest = {
  readonly title: string;
  readonly typing?: string;
  readonly note?: string;
  readonly standing?: string;
  readonly rows: () => Promise<readonly CardRow[]>;
};

type Card = {
  readonly node: HTMLElement;
  readonly list: HTMLElement;
  readonly field: HTMLInputElement | null;
  readonly rows: { row: CardRow; node: HTMLElement }[];
  readonly at: number;
};

type PadState = {
  host: HTMLDivElement | null;
  root: ShadowRoot | null;
  hints: Hints | null;
  standing: PageElement | null;
  card: Card | null;
  found: { readonly query: string; readonly many: number; at: number } | null;
  pointer: { readonly x: number; readonly y: number } | null;
  noting?: number;
};

declare const browser: BrowserApi;
const FIRST = 0;
const NEXT = 1;
const BEFORE = -1;
const UP = "u";
const DOWN = "d";
const LEFT = "l";
const RIGHT = "r";
const WAYS: readonly Way[] = [UP, RIGHT, DOWN, LEFT];
const ARROWS: Readonly<Partial<Record<string, Way>>> = {
  ArrowDown: DOWN,
  ArrowLeft: LEFT,
  ArrowRight: RIGHT,
  ArrowUp: UP,
};
const GLYPH: Readonly<Record<string, string>> = {
  [DOWN]: "↓",
  [LEFT]: "←",
  [RIGHT]: "→",
  [UP]: "↑",
};
const AXIS = {
  [DOWN]: [FIRST, NEXT],
  [LEFT]: [BEFORE, FIRST],
  [RIGHT]: [NEXT, FIRST],
  [UP]: [FIRST, BEFORE],
} as const;
const ROW_STEP = { [DOWN]: NEXT, [UP]: BEFORE } as const;
const PRESSABLE = [
  "a[href]",
  "button",
  "input:not([type=hidden])",
  "select",
  "textarea",
  "summary",
  "label[for]",
  "video",
  "audio",
  "[role=button]",
  "[role=link]",
  "[role=tab]",
  "[role=checkbox]",
  "[role=radio]",
  "[role=switch]",
  "[role=menuitem]",
  "[role=option]",
  "[onclick]",
  '[contenteditable=""]',
  "[contenteditable=true]",
  '[tabindex]:not([tabindex="-1"])',
].join(",");
const BLOCKED_INPUTS = new Set([
  "checkbox",
  "radio",
  "button",
  "submit",
  "reset",
  "file",
  "range",
  "color",
]);

let state: PadState = {
  card: constNull(),
  found: constNull(),
  hints: constNull(),
  host: constNull(),
  pointer: constNull(),
  root: constNull(),
  standing: constNull(),
};

const CENTER = 2;
const SIZE = 4;
const STRIDE = 6;
const TOLERANCE = 6;
const TIMEOUT = 12_000;
const NOTE_TIME = 4000;
const POINTER_DISTANCE = 12;
const SCROLL_X = 0.4;
const SCROLL_Y = 0.6;
const END = 1n;
const RADIX = 4n;
const TOUCH = 5;

function update({ ...changes }: Partial<PadState>) {
  state = { ...state, ...changes };
}

async function ask<Name extends keyof Answers>({
  ...said
}: { readonly say: Name } & MessageOf<Name>): Promise<Answers[Name] | null> {
  try {
    return await browser.runtime.sendMessage<Name>(said);
  } catch {
    return constNull();
  }
}

function make<Tag extends keyof HTMLElementTagNameMap>({
  kind,
  style,
  text = "",
}: {
  kind: Tag;
  style: string;
  text?: string;
}) {
  const node = document.createElement(kind);

  node.setAttribute("class", style);
  node.append(text);

  return node;
}

function span({ style, text }: { style: string; text: string }) {
  return make({ kind: "span", style, text });
}

function div({ style, text }: { style: string; text?: string }) {
  return make({ kind: "div", style, text });
}

type Action = () => unknown;

function clicked(this: { does: Action }, { event }: { event: Event }) {
  event.stopPropagation();
  this.does();
}

function onClick({ node, does }: { node: HTMLElement; does: Action }) {
  node.addEventListener("click", withInput({ key: "event", run: clicked.bind({ does }) }));
}

function tap({ glyph, about, does }: { glyph: string; about: string; does: Action }) {
  const node = make({ kind: "button", style: "tap", text: glyph });

  node.setAttribute("title", about);
  node.setAttribute("aria-label", about);
  onClick({ does, node });

  return node;
}

async function resource({ name }: { name: string }) {
  const response = await fetch(browser.runtime.getURL(name), {
    signal: AbortSignal.timeout(TIMEOUT),
  });

  ensure({ condition: response.ok, message: `Cannot load ${name} (HTTP ${response.status})` });

  return response;
}

async function styleSheet(name: string) {
  const response = await resource({ name });

  return response.text();
}

function constructed(text: string) {
  const sheet = new CSSStyleSheet();

  return sheet.replace(text);
}

let mounting: Promise<ShadowRoot> | null = constNull();

async function mount() {
  try {
    const sheets = await Promise.all(["palette.css", "pad.css"].map(styleSheet));
    const host = document.createElement("div");

    host.setAttribute("id", "console-pad");
    const root = host.attachShadow({ mode: "open" });

    try {
      const styles = await Promise.all(sheets.map(constructed));

      root.adoptedStyleSheets.push(...styles);
    } catch {
      for (const text of sheets) {
        root.append(make({ kind: "style", style: "", text }));
      }
    }

    root.append(div({ style: "bars" }));
    update({ host, root });

    return root;
  } catch (error) {
    mounting = constNull();

    throw error;
  }
}

async function surface() {
  mounting ??= mount();
  const root = await mounting;
  const parent = document.querySelector("body") ?? document.documentElement;

  perform({ condition: !root.host.isConnected, run: parent.append.bind(parent, root.host) });

  return root;
}

function bars({ root }: { root: ShadowRoot }) {
  return root.querySelector<HTMLElement>(".bars")!;
}

let loading: Promise<PadLogic> | null = constNull();

function valid(candidate: unknown): candidate is PadLogic {
  return (
    isObject(candidate) &&
    candidate.memory instanceof WebAssembly.Memory &&
    isFunction(candidate.hint_label) &&
    isFunction(candidate.geometry_buffer) &&
    isFunction(candidate.place_hints) &&
    isFunction(candidate.walk_toward)
  );
}

function invalidModule() {
  return new Error("Missing pad navigation exports");
}

async function load() {
  try {
    const response = await resource({ name: "pad.wasm" });
    const { instance } = await WebAssembly.instantiate(await response.arrayBuffer());

    return getOrThrowWith(liftPredicate(instance.exports, valid), invalidModule);
  } catch (error) {
    loading = constNull();

    throw error;
  }
}

function logic() {
  loading ??= load();

  return loading;
}

function labelAt({ wasm, count, index }: { wasm: PadLogic; count: number; index: number }) {
  let label = "";

  for (let bits = wasm.hint_label(count, index); bits > END; bits /= RADIX) {
    label = `${WAYS[Number(bits % RADIX)]}${label}`;
  }

  return label;
}

function drawn({ label, typed = "" }: { label: string; typed?: string }) {
  const node = span({ style: "label", text: "" });

  for (let index = FIRST; index < label.length; index += NEXT) {
    const way = label[index];
    const style = match(index < typed.length, {
      onFalse: constant("owed"),
      onTrue: constant("said"),
    });

    node.append(make({ kind: "b", style, text: GLYPH[way] }));
  }

  return node;
}

function geometry({ wasm, items }: { wasm: PadLogic; items: readonly { rect: DOMRect }[] }) {
  const address = wasm.geometry_buffer(items.length);
  const fields = new Float64Array(wasm.memory.buffer, address, items.length * STRIDE);

  for (const [index, { rect }] of items.entries()) {
    fields.set([rect.left, rect.top, rect.width, rect.height], index * STRIDE);
  }

  return fields;
}

function position({ node, left, top }: { node: HTMLElement; left: number; top: number }) {
  node.style.setProperty("left", `${left}px`);
  node.style.setProperty("top", `${top}px`);
}

function settle({ wasm, marks }: { wasm: PadLogic; marks: readonly TargetMark[] }) {
  const fields = geometry({ items: marks, wasm });

  for (const [index, { node }] of marks.entries()) {
    const { width, height } = node.getBoundingClientRect();

    fields.set([width, height], index * STRIDE + SIZE);
  }

  wasm.place_hints(innerWidth, innerHeight);

  for (const [index, { node }] of marks.entries()) {
    position({ left: fields[index * STRIDE], node, top: fields[index * STRIDE + NEXT] });
  }
}

function bounds({ node }: { node: PageElement }) {
  const rect = node.getBoundingClientRect();
  const visible =
    rect.width >= SIZE &&
    rect.height >= SIZE &&
    rect.bottom > FIRST &&
    rect.right > FIRST &&
    rect.top < innerHeight &&
    rect.left < innerWidth;

  return match(visible, { onFalse: constNull, onTrue: styled.bind(globalThis, { node, rect }) });
}

function styled({ node, rect }: { node: PageElement; rect: DOMRect }) {
  const style = getComputedStyle(node);

  return match(
    style.visibility === "visible" && style.display !== "none" && Number(style.opacity) !== FIRST,
    { onFalse: constNull, onTrue: constant(rect) },
  );
}

function seen({ node }: { node: PageElement | null }) {
  const enabled = Boolean(
    node &&
    node.isConnected &&
    node.disabled !== true &&
    node.getAttribute("aria-hidden") !== "true",
  );

  return match(enabled, { onFalse: constNull, onTrue: bounds.bind(globalThis, { node: node! }) });
}

function covers(this: Item, other: Item) {
  const { element, rect } = this;

  return (
    other.element !== element &&
    element.contains(other.element) &&
    Math.abs(other.rect.width - rect.width) < TOLERANCE &&
    Math.abs(other.rect.height - rect.height) < TOLERANCE
  );
}

function inner(this: Item[], item: Item) {
  return match(this.some(covers.bind(item)), { onFalse: constant([item]), onTrue: constant([]) });
}

const ORDER = [BEFORE, FIRST, NEXT] as const;

function readingOrder({ [FIRST]: one, [NEXT]: two }: [Item, Item]) {
  const distance = one.rect.top - two.rect.top || one.rect.left - two.rect.left;

  return ORDER[Math.sign(distance) + NEXT];
}

function pressable() {
  const found: Item[] = [];

  for (const element of document.querySelectorAll<PageElement>(PRESSABLE)) {
    const rect = seen({ node: element });

    perform({
      condition: Boolean(rect) && !(state.host && state.host.contains(element)),
      run: found.push.bind(found, { element, rect: rect! }),
    });
  }

  return sort(found.flatMap(inner.bind(found)), untupled(readingOrder));
}

type Deed = { says: string; does: Action };

function searchCard() {
  void raise(searching({}));
}

function pageCard() {
  void raise(searching({ standing: "page" }));
}

function tabCard() {
  void raise({ note: "The one you are on is in mint.", rows: tabRows, title: "The tabs" });
}

function topOfPage() {
  globalThis.scrollTo({ behavior: "auto", top: FIRST });
}

function deeds(): Deed[] {
  return [
    { does: searchCard, says: "Look for something" },
    { does: pageCard, says: "Find on this page" },
    { does: tabCard, says: "The tabs" },
    { does: ask.bind(globalThis, { say: "address" }), says: "The address bar" },
    { does: ask.bind(globalThis, { say: "menu" }), says: "The browser's menu" },
    { does: ask.bind(globalThis, { say: "new" }), says: "A new tab" },
    { does: ask.bind(globalThis, { say: "close" }), says: "Close this tab" },
    { does: ask.bind(globalThis, { say: "reopen" }), says: "The tab that was closed" },
    { does: location.reload.bind(location), says: "Load it again" },
    {
      does: topOfPage,
      says: "The top of the page",
    },
  ];
}

const hintCopy = {
  new: { dismiss: "Y or B puts them away", instruction: "Open in a new tab" },
  take: {
    dismiss: "Press Y for a new tab. Press B to put them away.",
    instruction: "Press what is written on it",
  },
};

type AnyMark = TargetMark | DeedMark;

function targetMark(mark: AnyMark): mark is TargetMark {
  return isNotNullish(mark.target);
}

function targets(mark: AnyMark) {
  return toArray(liftPredicate(mark, targetMark));
}

function links(item: Item) {
  return match(Boolean(item.element.closest("a[href]")), {
    onFalse: constant([]),
    onTrue: constant([item]),
  });
}

function linkItems() {
  return pressable().flatMap(links);
}

function execute({ does }: Deed) {
  away();
  does();
}

function actionMark({
  bar,
  label,
  deed,
}: {
  bar: HTMLElement;
  label: string;
  deed: Deed;
}): DeedMark {
  const node = span({ style: "deed", text: "" });
  const wrote = drawn({ label });

  node.append(wrote, span({ style: "says", text: deed.says }));
  onClick({ does: execute.bind(globalThis, deed), node });
  bar.append(node);

  return { label, node, take: deed.does, wrote };
}

async function hints({ mode }: { mode: HintMode }) {
  const [root, wasm] = await Promise.all([surface(), logic()]);

  away();
  const items = match(mode === "new", { onFalse: pressable, onTrue: linkItems });
  const actions = match(mode === "take", { onFalse: constant([]), onTrue: deeds });
  const count = items.length + actions.length;
  const copy = hintCopy[mode];
  const bar = div({ style: "bar" });

  bar.classList.toggle("new", mode === "new");
  bar.append(span({ style: "saying", text: copy.instruction }));
  const commands: DeedMark[] = [];

  for (const [index, deed] of actions.entries()) {
    const label = labelAt({ count, index, wasm });

    commands.push(actionMark({ bar, deed, label }));
  }

  bar.append(
    span({ style: "quiet", text: copy.dismiss }),
    tap({ about: "put the labels away", does: away, glyph: "×" }),
  );
  bars({ root }).append(bar);
  const marks: TargetMark[] = [];

  for (const [index, { element, rect }] of items.entries()) {
    const label = labelAt({ count, index: index + actions.length, wasm });
    const node = drawn({ label });

    node.classList.add("hint");
    node.classList.toggle("new", mode === "new");
    root.append(node);
    marks.push({ label, node, rect, target: element, wrote: node });
  }

  settle({ marks, wasm });
  update({ hints: { bar, marks: [...commands, ...marks], mode, typed: "", wasm } });
  unstand();
}

function away() {
  for (const hint of toArray(fromNullishOr(state.hints))) {
    for (const { node } of hint.marks.flatMap(targets)) {
      node.remove();
    }

    hint.bar.remove();
  }

  update({ hints: constNull() });
}

function toggleHints() {
  const { hints: active } = state;

  match(Boolean(active && active.mode === "new"), { onFalse: showHints, onTrue: away });
}

function showHints() {
  const mode = match(Boolean(state.hints), {
    onFalse: constant<HintMode>("take"),
    onTrue: constant<HintMode>("new"),
  });

  void hints({ mode });
}

function chooseMark({ mark, mode }: { mark: AnyMark; mode: HintMode }) {
  away();
  match(targetMark(mark), {
    onFalse: mark.take ?? constVoid,
    onTrue: take.bind(globalThis, { element: mark.target!, mode }),
  });
}

function sameLabel(this: { typed: string }, { label }: Mark) {
  return label === this.typed;
}

function starts(this: { proposed: string }, { label }: Mark) {
  return label.startsWith(this.proposed);
}

function redraw({ wrote, label, typed }: { wrote: HTMLElement; label: string; typed: string }) {
  wrote.replaceChildren(...drawn({ label, typed }).childNodes);
}

function narrow({ hint, typed }: { hint: Hints; typed: string }) {
  update({ hints: { ...hint, typed } });

  for (const { label, node, wrote } of hint.marks) {
    const shown = label.startsWith(typed);

    node.classList.toggle("gone", !shown);
    perform({ condition: shown, run: redraw.bind(globalThis, { label, typed, wrote }) });
  }
}

function typeLabel({ hint, way }: { hint: Hints; way: Way }) {
  const proposed = `${hint.typed}${way}`;
  const typed = match(hint.marks.some(starts.bind({ proposed })), {
    onFalse: constant(""),
    onTrue: constant(proposed),
  });
  const mark = hint.marks.find(sameLabel.bind({ typed }));

  match(Boolean(mark), {
    onFalse: narrow.bind(globalThis, { hint, typed }),
    onTrue: chooseMark.bind(globalThis, { mark: mark!, mode: hint.mode }),
  });
}

function placeBox({ node, rect }: { node: HTMLElement; rect: DOMRect }) {
  position({ left: rect.left, node, top: rect.top });
  node.style.setProperty("width", `${rect.width}px`);
  node.style.setProperty("height", `${rect.height}px`);
}

function current({ element }: Item) {
  return element === state.standing;
}

type Movement = { way: Way; wasm: PadLogic; items: Item[]; from: DOMRect };

function toward({ way, wasm, items, from }: Movement) {
  const [dx, dy] = AXIS[way];

  geometry({ items, wasm });
  const index = items.findIndex(current);
  const next = wasm.walk_toward(
    from.left + from.width / CENTER,
    from.top + from.height / CENTER,
    dx,
    dy,
    index,
  );

  return items[next];
}

function initial({ items }: { items: Item[] }) {
  unstand();

  return items[FIRST];
}

function stand({ root, item }: { root: ShadowRoot; item: Item }) {
  const { element } = item;

  update({ pointer: constNull(), standing: element });
  element.scrollIntoView({ behavior: "auto", block: "nearest", inline: "nearest" });
  const node =
    root.querySelector<HTMLElement>(".standing") ?? appendBar({ parent: root, style: "standing" });

  placeBox({ node, rect: element.getBoundingClientRect() });
}

function scroll({ way }: { way: Way }) {
  const [horizontal, vertical] = AXIS[way];

  globalThis.scrollBy({
    behavior: "auto",
    left: horizontal * innerWidth * SCROLL_X,
    top: vertical * innerHeight * SCROLL_Y,
  });
}

async function walk({ way }: { way: Way }) {
  const [root, wasm] = await Promise.all([surface(), logic()]);
  const from = seen({ node: state.standing });
  const items = pressable();
  const item = match(Boolean(from), {
    onFalse: initial.bind(globalThis, { items }),
    onTrue: toward.bind(globalThis, { from: from!, items, wasm, way }),
  });

  match(Boolean(item), {
    onFalse: scroll.bind(globalThis, { way }),
    onTrue: stand.bind(globalThis, { item, root }),
  });
}

function removeAll({ selector }: { selector: string }) {
  for (const root of toArray(fromNullishOr(state.root))) {
    for (const node of root.querySelectorAll(selector)) {
      node.remove();
    }
  }
}

function unstand() {
  update({ standing: constNull() });
  removeAll({ selector: ".standing" });
}

function editable(node: Element | null): node is HTMLElement {
  return (
    node instanceof HTMLElement &&
    (node.isContentEditable ||
      node instanceof HTMLTextAreaElement ||
      (node instanceof HTMLInputElement && !BLOCKED_INPUTS.has(node.type)))
  );
}

function steered(node: Element | null): node is HTMLElement {
  return (
    editable(node) ||
    node instanceof HTMLSelectElement ||
    (node instanceof HTMLInputElement && node.type === "range")
  );
}

function owns(node: Element | null): node is HTMLElement {
  return steered(node) || node instanceof HTMLVideoElement;
}

async function openLink({ url }: { url: string }) {
  const result = await ask({ say: "open", url });
  const text = match(Boolean(result && result.state === "completed"), {
    onFalse: constant("The link could not be opened"),
    onTrue: constant("It is in a new tab, behind this one"),
  });

  await note({ text });
}

function typeHere() {
  void ask({ say: "keyboard" });
  void note({ text: "Type. X puts the keyboard away, B leaves the field" });
}

function steer() {
  void note({ text: "The d-pad changes it, B when you are done" });
}

function focusable(node: unknown): node is HTMLElement {
  return isObject(node) && isFunction(node.focus);
}

function clickable(node: unknown): node is HTMLElement {
  return isObject(node) && isFunction(node.click);
}

function activate({ element }: { element: PageElement }) {
  perform({ condition: focusable(element), run: focus.bind(globalThis, { element }) });
  match(steered(element), {
    onFalse: press.bind(globalThis, { element }),
    onTrue: controls.bind(globalThis, { element }),
  });
}

function controls({ element }: { element: PageElement }) {
  match(editable(element), { onFalse: steer, onTrue: typeHere });
}

function focus({ element }: { element: HTMLElement }) {
  element.focus({ preventScroll: true });
}

function clickElement({ element }: { element: HTMLElement }) {
  element.click();
}

function press({ element }: { element: HTMLElement }) {
  perform({ condition: clickable(element), run: clickElement.bind(globalThis, { element }) });
}

function take({ element, mode }: { element: PageElement; mode: HintMode }) {
  const link = element.closest<HTMLAnchorElement>("a[href]");
  const url = (link && link.href) ?? "";

  void match(mode === "new" && Boolean(url), {
    onFalse: activate.bind(globalThis, { element }),
    onTrue: openLink.bind(globalThis, { url }),
  });
}

function addField({ node, placeholder }: { node: HTMLElement; placeholder: string }) {
  const field = make({ kind: "input", style: "field" });

  field.setAttribute("type", "text");
  field.setAttribute("placeholder", placeholder);
  node.append(field);
  void ask({ say: "keyboard" });

  return field;
}

async function raise({ title, typing, note: help, standing, rows }: CardRequest) {
  const root = await surface();

  away();
  shut();
  const node = div({ style: "card" });
  const heading = div({ style: "top" });
  const out = make({ kind: "button", style: "shut", text: "×" });

  onClick({ does: shut, node: out });
  heading.append(span({ style: "title", text: title }), out);
  node.append(heading);
  const field = match(isNotNullish(typing), {
    onFalse: constNull,
    onTrue: addField.bind(globalThis, { node, placeholder: typing! }),
  });
  const list = div({ style: "rows" });

  node.append(list);

  for (const text of toArray(fromNullishOr(help))) {
    node.append(div({ style: "quiet", text }));
  }

  root.append(node);
  const card: Card = { at: FIRST, field, list, node, rows: [] };

  update({ card });
  const choices = await rows();

  perform({
    condition: state.card === card,
    run: fill.bind(globalThis, { card, choices, standing }),
  });
}

function rowClick({ at }: { at: number }) {
  for (const card of toArray(fromNullishOr(state.card))) {
    const selected = { ...card, at };

    update({ card: selected });
    chose(selected);
  }
}

function rowNode({ row, index }: { row: CardRow; index: number }) {
  const node = div({ style: "row" });
  const style = match(row.now, { onFalse: constant("says"), onTrue: constant("now") });

  node.append(span({ style, text: row.says }));
  perform({
    condition: Boolean(row.aside),
    run: node.append.bind(node, span({ style: "aside", text: row.aside })),
  });
  onClick({ does: rowClick.bind(globalThis, { at: index }), node });

  return node;
}

function fill({
  card,
  choices,
  standing,
}: {
  card: Card;
  choices: readonly CardRow[];
  standing?: string;
}) {
  const rows: Card["rows"] = [];
  let at = FIRST;

  for (const [index, row] of choices.entries()) {
    const node = rowNode({ index, row });

    card.list.append(node);
    rows.push({ node, row });
    at = match(row.key === standing, { onFalse: constant(at), onTrue: constant(index) });
  }

  for (const field of toArray(fromNullishOr(card.field))) {
    focus({ element: field });
  }

  markCard({ ...card, at, rows });
}

function markCard({ ...card }: Card) {
  update({ card });

  for (const [index, { node }] of card.rows.entries()) {
    node.classList.toggle("on", index === card.at);
  }

  for (const { node } of toArray(fromNullishOr(card.rows[card.at]))) {
    node.scrollIntoView({ behavior: "auto", block: "nearest" });
  }
}

function step({ card, by }: { card: Card; by: number }) {
  const count = card.rows.length;
  const at = (card.at + by + count) % Math.max(NEXT, count);

  perform({ condition: count > FIRST, run: markCard.bind(globalThis, { ...card, at }) });
}

function missing() {
  void note({ text: "Type what you are looking for first" });
}

function chose({ rows, at, field }: Card) {
  const text = (field && field.value.trim()) ?? "";

  for (const { row } of toArray(fromNullishOr(rows[at]))) {
    match(row.purpose === "query" && !text, {
      onFalse: row.does.bind(row, { text }),
      onTrue: missing,
    });
  }
}

function shut() {
  for (const { node } of toArray(fromNullishOr(state.card))) {
    node.remove();
  }

  update({ card: constNull() });
}

function searching({ standing }: { standing?: string }): CardRequest {
  return {
    note: "Type, then take the row you want. X puts the keyboard away.",
    rows: searchRows,
    standing,
    title: "Look for something",
    typing: "What are you after?",
  };
}

type Query = { text: string };

function searchEngine(this: { name: string }, { text }: Query) {
  shut();
  void ask({ engine: this.name, query: text, say: "ask" });
}

function searchSite(this: { host: string }, { text }: Query) {
  shut();
  void ask({ query: `site:${this.host} ${text}`, say: "ask" });
}

function searchPage({ text }: Query) {
  shut();
  void find({ query: text });
}

function engineRow({ name, here }: { name: string; here: boolean }): CardRow {
  const aside = match(here, { onFalse: constant(""), onTrue: constant("the usual one") });

  return {
    aside,
    does: searchEngine.bind({ name }),
    key: name,
    now: here,
    purpose: "query",
    says: name,
  };
}

async function searchRows() {
  const engines = (await ask({ say: "engines" })) ?? [];
  const rows = engines.map(engineRow);
  const { host } = location;
  const site: CardRow = {
    aside: "",
    does: searchSite.bind({ host }),
    key: "site",
    now: false,
    purpose: "query",
    says: `On ${host}`,
  };

  perform({ condition: Boolean(host), run: rows.push.bind(rows, site) });
  rows.push({
    aside: "",
    does: searchPage,
    key: "page",
    now: false,
    purpose: "query",
    says: "On this page",
  });

  return rows;
}

function go({ id }: { id: number }) {
  shut();
  void ask({ id, say: "go" });
}

async function tabRows() {
  const tabs = (await ask({ say: "tabs" })) ?? [];
  const rows: CardRow[] = [];

  for (const { id, title, host, here } of tabs) {
    rows.push({
      aside: host,
      does: go.bind(globalThis, { id }),
      key: String(id),
      now: here,
      purpose: "tab",
      says: title || host || "a tab",
    });
  }

  return rows;
}

type Found = NonNullable<PadState["found"]>;

async function find({ query }: { query: string }) {
  const answer = await ask({ query, say: "find" });
  const many = (answer && answer.many) ?? FIRST;

  await match(many > FIRST, {
    onFalse: note.bind(globalThis, { text: `Nothing on this page says ${query}` }),
    onTrue: show.bind(globalThis, { at: FIRST, many, query }),
  });
}

async function show({ ...found }: Found) {
  update({ found });
  await ask({ at: found.at, say: "show" });
  await saying();
}

function nextMatch({ by }: { by: number }) {
  for (const found of toArray(fromNullishOr(state.found))) {
    const at = (found.at + by + found.many) % found.many;

    void show({ ...found, at });
  }
}

type Bar = "finding" | "noting";

function appendBar({ parent, style }: { parent: ShadowRoot | HTMLElement; style: string }) {
  const node = div({ style });

  parent.append(node);

  return node;
}

function byName({ root, name }: { root: ShadowRoot; name: Bar }) {
  return (
    root.querySelector(`.${name}`) ?? appendBar({ parent: bars({ root }), style: `bar ${name}` })
  );
}

async function saying() {
  const root = await surface();

  for (const found of toArray(fromNullishOr(state.found))) {
    const bar = byName({ name: "finding", root });

    bar.replaceChildren(
      span({ style: "saying", text: `${found.at + NEXT} of ${found.many}` }),
      span({ style: "says", text: found.query }),
      tap({
        about: "the match before this one",
        does: nextMatch.bind(globalThis, { by: BEFORE }),
        glyph: "↑",
      }),
      tap({ about: "the next match", does: nextMatch.bind(globalThis, { by: NEXT }), glyph: "↓" }),
      span({ style: "quiet", text: "Press ↑ or ↓ to move. Press B when you are done." }),
      tap({ about: "done looking", does: unfind, glyph: "×" }),
    );
  }
}

function unfind() {
  update({ found: constNull() });
  void ask({ say: "unfind" });
  removeAll({ selector: ".finding" });
}

async function note({ text }: Query) {
  const root = await surface();
  const bar = byName({ name: "noting", root });

  bar.replaceChildren(span({ style: "saying", text }));
  globalThis.clearTimeout(state.noting);
  update({ noting: globalThis.setTimeout(bar.remove.bind(bar), NOTE_TIME) });
}

function backPage() {
  const active = document.activeElement;

  match(owns(active), { onFalse: backOrClear, onTrue: HTMLElement.prototype.blur.bind(active) });
}

function backOrClear() {
  match(Boolean(state.standing), { onFalse: history.back.bind(history), onTrue: unstand });
}

const back = type<PadState>().pipe(
  when({ hints: isNotNullish }, away),
  when({ card: isNotNullish }, shut),
  when({ found: isNotNullish }, unfind),
  when(isUnknown, backPage),
  exhaustive,
);

type Input = { event: Event };

function swallow({ event }: Input) {
  event.preventDefault();
  event.stopPropagation();
}

type Arrow = Input & { way: Way };
type RowKey = typeof UP | typeof DOWN;

function isRowKey(way: Way): way is RowKey {
  return way === UP || way === DOWN;
}

function hintArrow({ event, way, hints: hint }: Arrow & { hints: Hints }) {
  swallow({ event });
  typeLabel({ hint, way });
}

function rowArrow({ event, way, card }: Arrow & { card: Card | null }) {
  for (const key of toArray(liftPredicate(way, isRowKey))) {
    swallow({ event });
    const by = ROW_STEP[key];

    match(Boolean(card), {
      onFalse: nextMatch.bind(globalThis, { by }),
      onTrue: step.bind(globalThis, { by, card: card! }),
    });
  }
}

function move({ way, event }: Arrow) {
  swallow({ event });
  void walk({ way });
}

function pageArrow({ ...arrow }: Arrow) {
  const active = document.activeElement;

  perform({ condition: active === state.host || !owns(active), run: move.bind(globalThis, arrow) });
}

const direct = type<Arrow & PadState>().pipe(
  when({ hints: isNotNullish }, hintArrow),
  when({ card: isNotNullish }, rowArrow),
  when({ found: isNotNullish }, rowArrow),
  when(isUnknown, pageArrow),
  exhaustive,
);

function escape({ event }: Input) {
  swallow({ event });
  back(state);
}

function enter({ event }: Input) {
  for (const card of toArray(fromNullishOr(state.card))) {
    swallow({ event });
    chose(card);
  }
}

type Key = { event: KeyboardEvent };

function escapeKey({ event }: Key) {
  perform({
    condition: isNullish(document.fullscreenElement),
    run: escape.bind(globalThis, { event }),
  });
}

function arrowKey({ event }: Key) {
  for (const way of toArray(fromNullishOr(ARROWS[event.key]))) {
    direct({ ...state, event, way });
  }
}

const key = type<Key>().pipe(
  when({ event: { key: "Escape" } }, escapeKey),
  when({ event: { key: "Enter" } }, enter),
  when(isUnknown, arrowKey),
  exhaustive,
);

function keydown({ event }: Key) {
  perform({
    condition: !event.altKey && !event.ctrlKey && !event.metaKey,
    run: key.bind(globalThis, { event }),
  });
}

function menu({ event }: Input) {
  swallow({ event });
  perform({ condition: !state.card || Boolean(state.hints), run: toggleHints });
}

/** A touch long press still opens the native menu. */
function contextMenu({ event }: { event: MouseEvent & { mozInputSource?: number } }) {
  perform({ condition: event.mozInputSource !== TOUCH, run: menu.bind(globalThis, { event }) });
}

function takeStanding({ event }: Input) {
  for (const element of toArray(fromNullishOr(state.standing))) {
    swallow({ event });
    unstand();
    take({ element, mode: "take" });
  }
}

const select = type<PadState & Input>().pipe(
  when({ hints: isNotNullish }, swallow),
  when({ card: isNotNullish }, enter),
  when(isUnknown, takeStanding),
  exhaustive,
);

function click({ event }: Input) {
  const inside = state.host && event.composedPath().includes(state.host);

  perform({ condition: inside !== true, run: select.bind(globalThis, { ...state, event }) });
}

type Point = NonNullable<PadState["pointer"]>;

function movedFrom({ point, pointer }: { point: Point; pointer: Point }) {
  const distance = Math.abs(point.x - pointer.x) + Math.abs(point.y - pointer.y);

  perform({ condition: distance > POINTER_DISTANCE, run: unstand });
}

function mousemove({ event }: { event: MouseEvent }) {
  const point = { x: event.clientX, y: event.clientY };
  const { pointer, standing } = state;

  match(Boolean(pointer && standing), {
    onFalse: update.bind(globalThis, { pointer: point }),
    onTrue: movedFrom.bind(globalThis, { point, pointer: pointer! }),
  });
}

type MovementState = "ready" | "queued";
let movement: MovementState = "ready";

function visibleMark(item: TargetMark) {
  const rect = seen({ node: item.target });

  item.node.classList.toggle("gone", !rect);

  return match(Boolean(rect), {
    onFalse: constant([]),
    onTrue: constant([{ ...item, rect: rect! }]),
  });
}

function redrawSurface() {
  movement = "ready";

  for (const hint of toArray(fromNullishOr(state.hints))) {
    const marks = hint.marks.flatMap(targets).flatMap(visibleMark);

    settle({ marks, wasm: hint.wasm });
  }

  for (const root of toArray(fromNullishOr(state.root))) {
    for (const node of root.querySelectorAll<HTMLElement>(".standing")) {
      const rect = seen({ node: state.standing });

      match(Boolean(rect), {
        onFalse: unstand,
        onTrue: placeBox.bind(globalThis, { node, rect: rect! }),
      });
    }
  }
}

function queueMovement() {
  movement = "queued";
  globalThis.requestAnimationFrame(redrawSurface);
}

function moved() {
  perform({ condition: movement === "ready", run: queueMovement });
}

function onReady() {
  globalThis.addEventListener("DOMContentLoaded", searchCard, { once: true });
}

function newPage() {
  match(document.readyState === "loading", { onFalse: searchCard, onTrue: onReady });
}

function start() {
  publish({ [PAD_INSTALLED]: true });
  globalThis.addEventListener("keydown", withInput({ key: "event", run: keydown }), true);
  globalThis.addEventListener("contextmenu", withInput({ key: "event", run: contextMenu }), true);
  globalThis.addEventListener("click", withInput({ key: "event", run: click }), true);
  globalThis.addEventListener("mousemove", withInput({ key: "event", run: mousemove }), true);
  globalThis.addEventListener("scroll", moved, true);
  globalThis.addEventListener("resize", moved, true);
  perform({ condition: document.documentElement.dataset.console === "new", run: newPage });
}

perform({ condition: isNullish(page[PAD_INSTALLED]), run: start });

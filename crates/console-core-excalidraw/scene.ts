import type { Item } from "./types.ts";
import { reject } from "./reject.ts";
import { connected } from "./links.ts";
const supported = new Set([
  "rectangle",
  "ellipse",
  "diamond",
  "line",
  "arrow",
  "freedraw",
  "text",
  "image",
  "frame",
]);
export function drawable(item: Item) {
  return (
    typeof item?.id === "string" &&
    supported.has(item.type) &&
    [item.x, item.y, item.width, item.height, item.angle ?? 0].every(Number.isFinite) &&
    (item.groupIds == null || Array.isArray(item.groupIds)) &&
    (item.boundElements == null ||
      (Array.isArray(item.boundElements) &&
        item.boundElements.every((ref) => typeof ref?.id === "string"))) &&
    (item.scale == null ||
      (Array.isArray(item.scale) &&
        item.scale.length === 2 &&
        item.scale.every(Number.isFinite))) &&
    (item.points == null ||
      (Array.isArray(item.points) &&
        item.points.every((p) => Array.isArray(p) && p.length === 2 && p.every(Number.isFinite))))
  );
}

export function nonce() {
  return crypto.getRandomValues(new Uint32Array(1))[0] & 0x7fffffff;
}

export function identity() {
  return Array.from(crypto.getRandomValues(new Uint8Array(12)), (n) =>
    n.toString(16).padStart(2, "0"),
  ).join("");
}

const digits = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

// Increment the integer portion of a fractional index, retaining space between peers.
export function after(key?: string | null): string {
  if (!key) return "a0";
  const first = key.charCodeAt(0);
  const length = first >= 97 ? first - 95 : 92 - first;
  const head = key.slice(0, length);
  for (let i = head.length - 1; i > 0; i--) {
    const n = digits.indexOf(head[i]);
    if (n >= 0 && n < 61) return head.slice(0, i) + digits[n + 1] + "0".repeat(length - i - 1);
  }
  if (first === 90) return "a0";
  if (first === 122) return key + "V";
  return String.fromCharCode(first + 1) + "0".repeat(first < 97 ? length - 2 : length);
}

// Make space for a single layer without revising any stationary peer.
function between(low?: string | null, high?: string | null) {
  if (!high) return after(low);
  if (!low) {
    const first = high.charCodeAt(0);
    const length = first >= 97 ? first - 95 : 92 - first;
    const integer = high.slice(0, length);
    if (high.length > length) return integer;
    for (let i = integer.length - 1; i > 0; i--) {
      const n = digits.indexOf(integer[i]);
      if (n > 0) return integer.slice(0, i) + digits[n - 1] + "z".repeat(length - i - 1);
    }
    if (first === 97) return "Zz";
    if (first <= 65) return null;
    return String.fromCharCode(first - 1) + "z".repeat(first < 97 ? length : length - 2);
  }
  if (low >= high) return null;
  const next = after(low);
  if (next < high) return next;
  if (!high.startsWith(low)) return low + "V";
  const suffix = high.slice(low.length);
  const position = suffix.search(/[^0]/);
  if (position < 0) return null;
  const n = digits.indexOf(suffix[position]);
  if (n < 1) return null;
  return low + "0".repeat(position) + (n === 1 ? "0V" : digits[Math.floor(n / 2)]);
}

function compare(a: string, b: string) {
  return a < b ? -1 : a > b ? 1 : 0;
}

export function element(type: string, x: number, y: number, width: number, height: number, fields?: Partial<Item>): Item {
  return {
    type,
    x,
    y,
    width,
    height,
    id: identity(),
    version: 1,
    versionNonce: nonce(),
    updated: Date.now(),
    angle: 0,
    strokeColor: "#1e1e1e",
    backgroundColor: "transparent",
    strokeWidth: 2,
    strokeStyle: "solid",
    fillStyle: "solid",
    opacity: 100,
    roughness: 0,
    roundness: null,
    isDeleted: false,
    locked: false,
    groupIds: [],
    frameId: null,
    boundElements: null,
    link: null,
    seed: nonce(),
    ...fields,
  };
}

function same(a: Item | undefined, b: Item) {
  return a?.version === b?.version && a?.versionNonce === b?.versionNonce;
}

// History records only local changes. Undo emits a newer revision (including
// tombstones) and never resurrects an object changed remotely in the meantime.
type History = { expected: Item; restore: Item }[][];
export class Scene {
  #items = new Map<string, Item>();
  #past: History = [];
  #future: History = [];
  #ordered?: Item[];
  #mode: string;

  constructor(elements: Item[], mode: string) {
    this.#mode = mode;
    this.receive(elements);
  }

  get all() {
    return (this.#ordered ??= [...this.#items.values()].sort(
      (a, b) => compare(a.index ?? "", b.index ?? "") || compare(a.id, b.id),
    ));
  }

  get visible() {
    return reject(this.all, (e) => e.isDeleted);
  }
  get(id?: string | null) {
    if (id == null) return;
    return this.#items.get(id);
  }

  receive(elements: Item[]) {
    const defaults = { version: 1, versionNonce: 0, isDeleted: false };
    let last = this.all.at(-1)?.index;
    for (const e of elements) {
      if (typeof e?.id !== "string" || typeof e.type !== "string") continue;
      const old = this.get(e.id);
      if (
        old &&
        (old.version > e.version ||
          (old.version === e.version && old.versionNonce <= e.versionNonce))
      )
        continue;
      const index = e.index || after(last);
      if (!last || index > last) last = index;
      this.#ordered = undefined;
      this.#items.set(e.id, { ...defaults, ...e, index });
    }
  }

  commit(elements: Item[]) {
    if (this.#mode !== "drawing" || !elements.length) return;
    this.#future = [];
    this.#apply(connected(reject(this.all, (e) => !drawable(e)), elements), this.#past);
  }

  layer(items: Item[], direction: "back" | "front" | "backward" | "forward") {
    if (this.#mode !== "drawing" || !items.length) return;
    const raise = direction === "front" || direction === "forward";
    const single = direction === "forward" || direction === "backward";
    const ids = new Set(reject(items, (e) => e.locked).map((e) => e.id));
    const ordered = this.visible;
    if (!raise) ordered.reverse();
    let boundary;
    if (!single) {
      while (ordered.length && ids.has(ordered.at(-1)!.id)) boundary = ordered.pop()!.index;
    }
    const changes = [];
    let pending: Item[] = [];
    const key = (e: Item) => e?.groupIds?.at(-1) ?? e?.containerId ?? e?.id;
    for (let i = 0; i < ordered.length; i++) {
      const item = ordered[i];
      if (ids.has(item.id)) {
        pending.push(item);
        continue;
      }
      if (!pending.length || (!single && i < ordered.length - 1)) continue;
      while (i + 1 < ordered.length && key(ordered[i]) === key(ordered[i + 1])) i++;
      let anchor = ordered[i].index;
      const limit = ordered[i + 1]?.index ?? boundary;
      for (const moved of pending) {
        const index = raise ? between(anchor, limit) : between(limit, anchor);
        if (!index) return;
        changes.push({ ...moved, index });
        anchor = index;
      }
      pending = [];
    }
    if (!changes.length) return;
    this.#future = [];
    this.#apply(changes, this.#past);
  }

  #apply(elements: Item[], stack: History) {
    const changes = [];
    let last = this.all.at(-1)?.index;
    for (const e of elements) {
      const old = this.get(e.id);
      const index = e.index ?? old?.index ?? after(last);
      if (!last || index > last) last = index;
      const next = {
        ...e,
        index,
        version: (old?.version ?? 0) + 1,
        versionNonce: nonce(),
        updated: Date.now(),
      };
      this.#items.set(e.id, next);
      this.#ordered = undefined;
      changes.push({ expected: next, restore: old ?? { ...next, isDeleted: true } });
    }
    stack.push(changes);
    if (stack.length > 64) stack.shift();
  }

  history(direction: "undo" | "redo") {
    const [from, to] =
      direction === "undo" ? [this.#past, this.#future] : [this.#future, this.#past];
    while (from.length) {
      const changes = reject(from.pop()!, (c) => !same(this.get(c.expected.id), c.expected));
      if (!changes.length) continue;
      this.#apply(
        changes.map((c) => c.restore),
        to,
      );
      // Consecutive changes to the same object now refer to its rebased version.
      for (const { restore } of changes) {
        const previous = from.findLast((batch) => batch.some((c) => c.expected.id === restore.id));
        const item = previous?.find((c) => c.expected.id === restore.id);
        if (item && same(item.expected, restore)) item.expected = this.get(restore.id)!;
      }
      break;
    }
  }
}

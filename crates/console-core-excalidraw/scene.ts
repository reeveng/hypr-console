import { Class } from "effect/Data";
import { Clock } from "effect/Clock";
import { randomBytesUnsafe, randomHexUnsafe } from "effect/crypto/SecureRandom";
import { value, when, exhaustive } from "effect/Match";
import { get, make, set } from "effect/MutableRef";
import { fromNullishOr, getOrUndefined, none } from "effect/Option";
import { match } from "effect/Boolean";
import { constant, constVoid, constUndefined, constNull } from "effect/Function";
import { isObject, isString, isNullish, isUnknown, isNotUndefined } from "effect/Predicate";
import { HALF, NO_ROTATION } from "./geometry.ts";
import type { Item, Pair, HistoryDirection, LayerDirection } from "./types.ts";
import { decision, deleted, locked, reject } from "./reject.ts";
import { connected } from "./links.ts";

const EMPTY = 0;
const FIRST = 0;
const FIRST_DIGIT = 0;
const ID_BYTES = 12;
const INITIAL_VERSION = 0;
const LAST = -1;
const LOWER_A = 97;
const LOWER_Z = 122;
const MAX_HISTORY = 64;
const MIN_KEY_LENGTH = 2;
const NEXT = 1;

const PAIR_SIZE = 2;
const NONCE_RANGE = 2_147_483_648;
const PREVIOUS = 1;
const SECOND_DIGIT = 1;
const UPPER_A = 65;
const UPPER_Z = 90;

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

function isPair(candidate: unknown): candidate is Pair {
  return (
    Array.isArray(candidate) && candidate.length === PAIR_SIZE && candidate.every(Number.isFinite)
  );
}

function hasId(candidate: unknown): candidate is Pick<Item, "id"> {
  return isObject(candidate) && isString(candidate.id);
}

export function drawable(item: unknown): item is Item {
  return (
    isObject(item) &&
    isString(item.id) &&
    isString(item.type) &&
    supported.has(item.type) &&
    [item.x, item.y, item.width, item.height, item.angle ?? NO_ROTATION].every(Number.isFinite) &&
    validGroups(item.groupIds) &&
    validReferences(item.boundElements) &&
    validGeometry(item)
  );
}

function validGeometry(
  item: Record<string, unknown>,
): item is Record<string, unknown> & Pick<Item, "scale" | "points"> {
  const { scale, points } = item;

  return (
    (isNullish(scale) || isPair(scale)) &&
    (isNullish(points) || (Array.isArray(points) && points.every(isPair)))
  );
}

function validGroups(groups: unknown): groups is string[] | null | undefined {
  return isNullish(groups) || (Array.isArray(groups) && groups.every(isString));
}

function validReferences(refs: unknown): refs is Pick<Item, "id">[] | null | undefined {
  return isNullish(refs) || (Array.isArray(refs) && refs.every(hasId));
}

const clock = Clock.defaultValue();

export function timestamp() {
  return clock.currentTimeMillisUnsafe();
}

export function nonce() {
  const bytes = randomBytesUnsafe(Uint32Array.BYTES_PER_ELEMENT);

  return (
    new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength).getUint32(FIRST) % NONCE_RANGE
  );
}

export function identity() {
  return randomHexUnsafe(ID_BYTES);
}

const digits = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const LAST_DIGIT = digits.length - PREVIOUS;
const FIRST_KEY = "a0";

type Position = { key: string; first: number; length: number; integer: string };

function position({ key }: { key: string }): Position {
  const first = key.codePointAt(FIRST)!;
  const length = match(first >= LOWER_A, {
    onFalse: constant(UPPER_Z - first + MIN_KEY_LENGTH),
    onTrue: constant(first - LOWER_A + MIN_KEY_LENGTH),
  });

  return { first, integer: key.slice(FIRST, length), key, length };
}

function nextInteger({ first, key, length }: Position) {
  const padding = match(first < LOWER_A, {
    onFalse: constant(length),
    onTrue: constant(length - MIN_KEY_LENGTH),
  });

  return value(first).pipe(
    when(UPPER_Z, constant(FIRST_KEY)),
    when(LOWER_Z, constant(`${key}V`)),
    when(isUnknown, incrementPrefix.bind(globalThis, { first, padding })),
    exhaustive,
  );
}

function incrementPrefix({ first, padding }: { first: number; padding: number }) {
  return String.fromCodePoint(first + NEXT) + "0".repeat(padding);
}

function increment({ key }: { key: string }) {
  const parsed = position({ key });
  const { integer, length } = parsed;
  let index = integer.length - PREVIOUS;

  for (
    ;
    index > FIRST &&
    (digits.indexOf(integer[index]) < FIRST_DIGIT || digits.indexOf(integer[index]) === LAST_DIGIT);
  ) {
    index -= PREVIOUS;
  }

  return match(index > FIRST, {
    onFalse: nextInteger.bind(globalThis, parsed),
    onTrue: adjustDigit.bind(globalThis, { index, integer, length, padding: "0", step: NEXT }),
  });
}

function adjustDigit({
  integer,
  index,
  step,
  length,
  padding,
}: {
  integer: string;
  index: number;
  step: number;
  length: number;
  padding: string;
}) {
  const digit = digits.indexOf(integer[index]);

  return (
    integer.slice(FIRST, index) + digits[digit + step] + padding.repeat(length - index - PREVIOUS)
  );
}

/** Increment the integer portion of a fractional index, retaining space between peers. */
export function after({ key }: { key?: string | null } = {}): string {
  return match(Boolean(key), {
    onFalse: constant(FIRST_KEY),
    onTrue: increment.bind(globalThis, { key: key! }),
  });
}

function before({ key }: { key: string }) {
  const parsed = position({ key });

  return match(key.length > parsed.length, {
    onFalse: decrement.bind(globalThis, parsed),
    onTrue: constant(parsed.integer),
  });
}

function decrement({ first, integer, length }: Position) {
  let index = integer.length - PREVIOUS;

  for (; index > FIRST && digits.indexOf(integer[index]) <= FIRST_DIGIT;) {
    index -= PREVIOUS;
  }

  const padding = match(first < LOWER_A, {
    onFalse: constant(length - MIN_KEY_LENGTH),
    onTrue: constant(length),
  });

  return value({ first, head: index <= FIRST, minimum: first <= UPPER_A }).pipe(
    when(
      { head: false },
      adjustDigit.bind(globalThis, { index, integer, length, padding: "z", step: -PREVIOUS }),
    ),
    when({ first: LOWER_A }, constant("Zz")),
    when({ minimum: true }, constNull),
    when(isUnknown, decrementPrefix.bind(globalThis, { first, padding })),
    exhaustive,
  );
}

function decrementPrefix({ first, padding }: { first: number; padding: number }) {
  return String.fromCodePoint(first - PREVIOUS) + "z".repeat(padding);
}

type Gap = { low?: string | null; high?: string | null };

/** Make space for a single layer without revising any stationary peer. */
function between({ low, high }: Gap) {
  return value({ absent: !high, first: !low }).pipe(
    when({ absent: true }, after.bind(globalThis, { key: low })),
    when({ first: true }, before.bind(globalThis, { key: high! })),
    when(isUnknown, intermediate.bind(globalThis, { high: high!, low: low! })),
    exhaustive,
  );
}

function intermediate({ low, high }: { low: string; high: string }) {
  const next = after({ key: low });
  const suffix = high.slice(low.length);

  return value({ invalid: low >= high, room: next < high, shared: high.startsWith(low) }).pipe(
    when({ invalid: true }, constNull),
    when({ room: true }, constant(next)),
    when({ shared: false }, constant(`${low}V`)),
    when(isUnknown, midpoint.bind(globalThis, { low, suffix })),
    exhaustive,
  );
}

function midpoint({ low, suffix }: { low: string; suffix: string }) {
  const offset = suffix.search(/[^0]/u);
  const digit = digits.indexOf(suffix[offset]);
  const tail = match(digit === SECOND_DIGIT, {
    onFalse: constant(digits[Math.floor(digit * HALF)]),
    onTrue: constant("0V"),
  });

  const zeros = "0".repeat(Math.max(FIRST, offset));

  return match(offset >= FIRST && digit >= SECOND_DIGIT, {
    onFalse: constNull,
    onTrue: constant(low + zeros + tail),
  });
}

function compare({ first, second }: { first: string; second: string }) {
  return Number(first > second) - Number(first < second);
}

export function element({
  type,
  x,
  y,
  width,
  height,
  fields,
}: {
  type: string;
  x: number;
  y: number;
  width: number;
  height: number;
  fields?: Partial<Item>;
}): Item {
  const id = identity();
  const versionNonce = nonce();
  const updated = timestamp();
  const seed = nonce();

  return {
    angle: 0,
    backgroundColor: "transparent",
    boundElements: constNull(),
    fillStyle: "solid",
    frameId: constNull(),
    groupIds: [],
    height,
    id,
    isDeleted: false,
    link: constNull(),
    locked: false,
    opacity: 100,
    roughness: 0,
    roundness: constNull(),
    seed,
    strokeColor: "#1e1e1e",
    strokeStyle: "solid",
    strokeWidth: 2,
    type,
    updated,
    version: 1,
    versionNonce,
    width,
    x,
    y,
    ...fields,
  };
}

function same({ first, second }: { first: Item | undefined; second: Item }) {
  return match(
    isNotUndefined(first) &&
      first.version === second.version &&
      first.versionNonce === second.versionNonce,
    { onFalse: constant("changed"), onTrue: constant("same") },
  );
}

type Revision = { expected: Item; restore: Item };
type History = Revision[][];
type ChangeSet = { elements: Item[]; stack: History };
type Index = Item["index"];
type Layers = { items: Item[]; direction: LayerDirection };

function compareItems(first: Item, second: Item) {
  return (
    compare({ first: first.index ?? "", second: second.index ?? "" }) ||
    compare({ first: first.id, second: second.id })
  );
}

function groupKey({ item }: { item: Item }) {
  return (item.groupIds ?? []).at(LAST) ?? item.containerId ?? item.id;
}

function itemId({ id }: Item) {
  return id;
}

function readIndex({ item }: { item?: Item }) {
  const { index } = item ?? {};

  return index;
}

function lastIndex({ items }: { items: Item[] }) {
  return readIndex({ item: items.at(LAST) });
}

function later({ index, last }: { index: string; last: Index }) {
  return match(!last || index > last, { onFalse: constant(last), onTrue: constant(index) });
}

function restoredItem({ restore }: Revision) {
  return restore;
}

function matchesItem(this: Item, { expected }: Revision) {
  return expected.id === this.id;
}

function batchIncludes(this: Item, batch: Revision[]) {
  return batch.some(matchesItem.bind(this));
}

function replaceExpected({
  history,
  restore,
  latest,
}: {
  history: History;
  restore: Item;
  latest: Item;
}) {
  const batch = history.findLast(batchIncludes.bind(restore)) ?? [];
  const offset = batch.findIndex(matchesItem.bind(restore));
  const revision = batch[offset];

  match(Boolean(revision) && same({ first: revision.expected, second: restore }) === "same", {
    onFalse: constVoid,
    onTrue: rebaseRevision.bind(globalThis, { batch, latest, offset }),
  });
}

function rebaseRevision({
  batch,
  latest,
  offset,
}: {
  batch: Revision[];
  latest: Item;
  offset: number;
}) {
  batch.splice(offset, NEXT, { ...batch[offset], expected: latest });
}

type LayerMove = { ids: Set<string>; ordered: Item[]; direction: LayerDirection };

function stationary(this: Set<string>, { id }: Item) {
  return !this.has(id);
}

function limitFor({ direction, ordered, ids }: LayerMove) {
  const lastStationary = ordered.findLastIndex(stationary.bind(ids));

  return match(direction === "forward" || direction === "backward", {
    onFalse: constant(lastStationary + NEXT),
    onTrue: constant(ordered.length),
  });
}

function layerChanges({ ids, ordered, direction }: LayerMove) {
  const single = direction === "forward" || direction === "backward";
  const end = limitFor({ direction, ids, ordered });
  const pending: Item[] = [];
  const changes: Item[] = [];
  let status = "ready";

  for (let offset = FIRST; offset < end && status === "ready"; offset += NEXT) {
    const item = ordered[offset];
    const moving = ids.has(item.id);

    match(moving, { onFalse: constVoid, onTrue: pending.push.bind(pending, item) });
    const place = !moving && pending.length > EMPTY && (single || offset === end - PREVIOUS);

    offset = match(place, {
      onFalse: constant(offset),
      onTrue: lastInGroup.bind(globalThis, { limit: end, offset, ordered }),
    });
    status = match(place, {
      onFalse: constant("ready"),
      onTrue: placeLayers.bind(globalThis, { changes, direction, offset, ordered, pending }),
    });
  }

  return match(status === "ready", { onFalse: constant([]), onTrue: constant(changes) });
}

function lastInGroup({
  ordered,
  offset,
  limit,
}: {
  ordered: Item[];
  offset: number;
  limit: number;
}) {
  const key = groupKey({ item: ordered[offset] });
  let end = offset;

  for (; end + NEXT < limit && groupKey({ item: ordered[end + NEXT] }) === key;) {
    end += NEXT;
  }

  return end;
}

function placeLayers({
  changes,
  direction,
  offset,
  ordered,
  pending,
}: {
  changes: Item[];
  direction: LayerDirection;
  offset: number;
  ordered: Item[];
  pending: Item[];
}) {
  let anchor = ordered[offset].index;
  const limit = readIndex({ item: ordered[offset + NEXT] });
  const raise = direction === "front" || direction === "forward";

  let offsetInGroup = FIRST;

  for (; offsetInGroup < pending.length && anchor; offsetInGroup += NEXT) {
    const moved = pending[offsetInGroup];
    const gap = match(raise, {
      onFalse: constant({ high: anchor, low: limit }),
      onTrue: constant({ high: limit, low: anchor }),
    });
    const index = between(gap);

    match(Boolean(index), {
      onFalse: constVoid,
      onTrue: changes.push.bind(changes, { ...moved, index }),
    });
    anchor = index;
  }

  pending.splice(FIRST);

  return match(Boolean(anchor), { onFalse: constant("blocked"), onTrue: constant("ready") });
}

/** Undo emits new revisions only for changes that peers have left intact. */
export class Scene extends Class<{ mode: string }> {
  readonly #items = new Map<string, Item>();
  readonly #past: History = [];
  readonly #future: History = [];
  readonly #ordered = make(none<Item[]>());

  constructor({ elements, mode }: { elements: Item[]; mode: string }) {
    super({ mode });
    Object.freeze(this);
    this.receive({ elements });
  }

  get all(): Item[] {
    return getOrUndefined(get(this.#ordered)) ?? this.#sort();
  }

  #sort() {
    const items = [...this.#items.values()].toSorted(compareItems);

    set(this.#ordered, fromNullishOr(items));

    return items;
  }

  get visible() {
    return reject({ discard: deleted, items: this.all });
  }

  get({ id }: { id?: string | null }) {
    return match(isNullish(id), {
      onFalse: this.#items.get.bind(this.#items, id!),
      onTrue: constUndefined,
    });
  }

  receive({ elements }: { elements: Item[] }) {
    let last = lastIndex({ items: this.all });

    for (const item of elements) {
      last = match(hasId(item) && isString(item.type), {
        onFalse: constant(last),
        onTrue: this.#merge.bind(this, { item, last }),
      });
    }
  }

  #merge({ item, last }: { item: Item; last: Index }) {
    const old = this.get({ id: item.id });
    const stale =
      old &&
      (old.version > item.version ||
        (old.version === item.version && old.versionNonce <= item.versionNonce));

    return match(Boolean(stale), {
      onFalse: this.#accept.bind(this, { item, last }),
      onTrue: constant(last),
    });
  }

  #accept({ item, last }: { item: Item; last: Index }) {
    const defaults = { isDeleted: false, version: 1, versionNonce: 0 };
    const index = item.index || after({ key: last });

    set(this.#ordered, none());
    this.#items.set(item.id, { ...defaults, ...item, groupIds: item.groupIds ?? [], index });

    return later({ index, last });
  }

  commit({ elements }: { elements: Item[] }) {
    match(this.mode === "drawing" && elements.length > EMPTY, {
      onFalse: constVoid,
      onTrue: this.#edit.bind(this, { elements }),
    });
  }

  #edit({ elements }: { elements: Item[] }) {
    this.#future.splice(FIRST);
    const current = reject({ discard: unsupported, items: this.all });

    this.#apply({ elements: connected({ changes: elements, current }), stack: this.#past });
  }

  layer({ direction, items }: Layers) {
    match(this.mode === "drawing" && items.length > EMPTY, {
      onFalse: constVoid,
      onTrue: this.#move.bind(this, { direction, items }),
    });
  }

  #move({ direction, items }: Layers) {
    const raise = direction === "front" || direction === "forward";
    const ids = new Set(reject({ discard: locked, items }).map(itemId));
    const { visible } = this;
    const ordered = match(raise, {
      onFalse: visible.reverse.bind(visible),
      onTrue: constant(visible),
    });
    const elements = layerChanges({ direction, ids, ordered });

    match(elements.length > EMPTY, {
      onFalse: constVoid,
      onTrue: this.#reorder.bind(this, { elements }),
    });
  }

  #reorder({ elements }: { elements: Item[] }) {
    this.#future.splice(FIRST);
    this.#apply({ elements, stack: this.#past });
  }

  #apply({ elements, stack }: ChangeSet) {
    const changes: Revision[] = [];
    let last = lastIndex({ items: this.all });

    for (const item of elements) {
      const old = this.get({ id: item.id });
      const { index: previous, version = INITIAL_VERSION } = old ?? {};
      const index = item.index ?? previous ?? after({ key: last });

      last = later({ index, last });
      const versionNonce = nonce();
      const next = { ...item, index, updated: timestamp(), version: version + NEXT, versionNonce };

      this.#items.set(item.id, next);
      changes.push({ expected: next, restore: old ?? { ...next, isDeleted: true } });
    }

    set(this.#ordered, none());
    stack.push(changes);
    match(stack.length > MAX_HISTORY, { onFalse: constVoid, onTrue: stack.shift.bind(stack) });
  }

  history({ direction }: { direction: HistoryDirection }) {
    const [from, to] = match(direction === "undo", {
      onFalse: constant([this.#future, this.#past]),
      onTrue: constant([this.#past, this.#future]),
    });
    let changes: Revision[] = [];

    for (; from.length > EMPTY && changes.length === EMPTY;) {
      changes = reject({ discard: changedRemotely.bind(this), items: from.pop()! });
    }

    match(changes.length > EMPTY, {
      onFalse: constVoid,
      onTrue: this.#restore.bind(this, { changes, from, to }),
    });
  }

  #restore({ changes, from, to }: { changes: Revision[]; from: History; to: History }) {
    this.#apply({ elements: changes.map(restoredItem), stack: to });

    for (const { restore } of changes) {
      replaceExpected({ history: from, latest: this.#items.get(restore.id)!, restore });
    }
  }
}

function changedRemotely(this: Scene, { item }: { item: Revision }) {
  return decision({
    when: same({ first: this.get({ id: item.expected.id }), second: item.expected }) !== "same",
  });
}

export function unsupported({ item }: { item: Item }) {
  return decision({ when: !drawable(item) });
}

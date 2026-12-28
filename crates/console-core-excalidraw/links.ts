/** Keep changes to either end of a binding in the same undoable transaction. */
import { isNotNullish } from "effect/Predicate";
import { match } from "effect/Boolean";
import { constant, constNull, constVoid } from "effect/Function";
import { fromNullishOr, getOrNull, map } from "effect/Option";
import type { Binding, Item, Pair, Point, Vertex } from "./types.ts";
import type { Scene } from "./scene.ts";
import { decision, reject } from "./reject.ts";
import { HALF, NO_ROTATION, center, rotate, worldPoints, withPoints } from "./geometry.ts";

const EMPTY = 0;
const FIRST = 0;
const INSERT_ONLY = 0;
const LAST = -1;
const MIN_DIMENSION = 1;
const PREVIOUS = 1;
const REPLACE_ONE = 1;

export const containers = ["rectangle", "diamond", "ellipse", "image"];
const parents = new Set([...containers, "frame", "arrow"]);

type Batch = { pending: Map<string, Item>; prior: Map<string, Item> };
type Endpoint = "startBinding" | "endBinding";
type Movement = { shape: Item; old: Item; dx: number; dy: number };
type BoundReference = { id: string; type: string };
type Adjustment = { item: Item; end: Endpoint; index: number; initial: Item; shape: Item };

function indexById({ items }: { items: Item[] }) {
  const entries = new Map<string, Item>();

  for (const item of items) {
    entries.set(item.id, item);
  }

  return entries;
}

export function connected({ current, changes }: { current: Item[]; changes: Item[] }) {
  const batch = { pending: indexById({ items: changes }), prior: indexById({ items: current }) };

  for (const shape of changes) {
    match(parents.has(shape.type), {
      onFalse: constVoid,
      onTrue: moveChildren.bind(globalThis, { batch, current, shape }),
    });
  }

  for (const item of current) {
    match(item.isDeleted, {
      onFalse: refreshBindings.bind(globalThis, { batch, item }),
      onTrue: constVoid,
    });
  }

  return [...batch.pending.values()];
}

function moveChildren({ batch, current, shape }: { batch: Batch; current: Item[]; shape: Item }) {
  const { pending, prior } = batch;
  const old = prior.get(shape.id);
  const previous = old ?? shape;
  const movement = { dx: shape.x - previous.x, dy: shape.y - previous.y, old: previous, shape };

  for (const ref of shape.boundElements ?? []) {
    const item = pending.get(ref.id) ?? prior.get(ref.id);

    match(ref.type === "text" && isNotNullish(item) && !item.isDeleted, {
      onFalse: constVoid,
      onTrue: updateLabel.bind(globalThis, { item: item!, movement, pending, previous: old }),
    });
  }

  match(shape.type === "frame", {
    onFalse: constVoid,
    onTrue: moveFrame.bind(globalThis, { current, movement, pending }),
  });
}

function updateLabel({
  item,
  movement,
  pending,
  previous,
}: {
  item: Item;
  movement: Movement;
  pending: Map<string, Item>;
  previous?: Item;
}) {
  const { shape } = movement;

  match(shape.isDeleted, {
    onFalse: constVoid,
    onTrue: pending.set.bind(pending, item.id, { ...item, isDeleted: true }),
  });
  match(Boolean(previous) && !pending.has(item.id), {
    onFalse: constVoid,
    onTrue: moveLabel.bind(globalThis, { item, movement, pending }),
  });
}

function moveLabel({
  item,
  movement,
  pending,
}: {
  item: Item;
  movement: Movement;
  pending: Map<string, Item>;
}) {
  const { old, shape, dx, dy } = movement;
  const [cx, cy] = center({ item: shape });
  const [ox, oy] = center({ item: old });

  pending.set(item.id, { ...item, x: item.x + dx + cx - ox, y: item.y + dy + cy - oy });
}

function moveFrame({
  current,
  movement,
  pending,
}: {
  current: Item[];
  movement: Movement;
  pending: Map<string, Item>;
}) {
  const { shape, dx, dy } = movement;

  for (const item of current) {
    match(item.frameId === shape.id && !item.isDeleted, {
      onFalse: constVoid,
      onTrue: updateChild.bind(globalThis, { dx, dy, item, pending, shape }),
    });
  }
}

function updateChild({
  dx,
  dy,
  item,
  pending,
  shape,
}: {
  dx: number;
  dy: number;
  item: Item;
  pending: Map<string, Item>;
  shape: Item;
}) {
  const draft = pending.get(item.id);

  match(shape.isDeleted, {
    onFalse: constVoid,
    onTrue: pending.set.bind(pending, item.id, { ...(draft ?? item), frameId: constNull() }),
  });
  match(!shape.isDeleted && !draft && Boolean(dx || dy), {
    onFalse: constVoid,
    onTrue: pending.set.bind(pending, item.id, { ...item, x: item.x + dx, y: item.y + dy }),
  });
}

function wasDeleted(this: Batch, { item }: { item: BoundReference }) {
  const target = this.pending.get(item.id) ?? this.prior.get(item.id);

  return decision({ when: isNotNullish(target) && target.isDeleted });
}

function refreshBindings({ batch, item }: { batch: Batch; item: Item }) {
  const next = batch.pending.get(item.id) ?? item;
  const references = next.boundElements ?? [];

  match(references.length > EMPTY, {
    onFalse: constVoid,
    onTrue: removeDeleted.bind(globalThis, { batch, next, references }),
  });
  match(item.type === "arrow" && !next.isDeleted && (item.points ?? []).length > EMPTY, {
    onFalse: constVoid,
    onTrue: updateArrow.bind(globalThis, { batch, item }),
  });
}

function removeDeleted({
  batch,
  next,
  references,
}: {
  batch: Batch;
  next: Item;
  references: BoundReference[];
}) {
  const kept = reject({ discard: wasDeleted.bind(batch), items: references });

  match(kept.length !== references.length, {
    onFalse: constVoid,
    onTrue: batch.pending.set.bind(batch.pending, next.id, { ...next, boundElements: kept }),
  });
}

function updateArrow({ batch, item }: { batch: Batch; item: Item }) {
  const { pending, prior } = batch;
  const arrow = pending.get(item.id) ?? item;
  const points = worldPoints({ item: arrow });
  const changes = new Map<number, Pair>();
  let result = arrow;

  for (const [end, index] of [
    ["startBinding", FIRST],
    ["endBinding", points.length - PREVIOUS],
  ] as const) {
    const id = elementId({ binding: item[end] });
    const shape = pending.get(id ?? "");
    const initial = prior.get(id ?? "");

    result = match(Boolean(id && shape && initial && result[end]), {
      onFalse: constant(result),
      onTrue: adjustEndpoint.bind(globalThis, {
        arrow: result,
        changes,
        end,
        index,
        initial: initial!,
        item,
        shape: shape!,
      }),
    });
  }

  match(result !== arrow, {
    onFalse: constVoid,
    onTrue: pending.set.bind(pending, result.id, result),
  });
  match(changes.size > EMPTY, {
    onFalse: constVoid,
    onTrue: moveEndpoints.bind(globalThis, { arrow: result, changes, pending, points }),
  });
}

function moveEndpoints({
  arrow,
  changes,
  pending,
  points,
}: {
  arrow: Item;
  changes: Map<number, Pair>;
  pending: Map<string, Item>;
  points: Pair[];
}) {
  for (const [index, point] of changes) {
    points.splice(index, REPLACE_ONE, point);
  }

  pending.set(arrow.id, withPoints({ absolute: points, item: arrow }));
}

function adjustEndpoint({
  arrow,
  changes,
  end,
  index,
  initial,
  item,
  shape,
}: Adjustment & { arrow: Item; changes: Map<number, Pair> }) {
  const changed =
    shape.x !== initial.x ||
    shape.y !== initial.y ||
    shape.width !== initial.width ||
    shape.height !== initial.height ||
    shape.angle !== initial.angle;

  match(!shape.isDeleted && changed, {
    onFalse: constVoid,
    onTrue: adjustPoint.bind(globalThis, { changes, index, initial, item, shape }),
  });

  return match(shape.isDeleted, {
    onFalse: constant(arrow),
    onTrue: detach.bind(globalThis, { arrow, end }),
  });
}

function detach({ arrow, end }: { arrow: Item; end: Endpoint }) {
  return { ...arrow, [end]: constNull() };
}

function adjustPoint({
  changes,
  index,
  initial,
  item,
  shape,
}: {
  changes: Map<number, Pair>;
  index: number;
  initial: Item;
  item: Item;
  shape: Item;
}) {
  const side = match(index === FIRST, { onFalse: constant(LAST), onTrue: constant(FIRST) });
  const [px, py] = worldPoints({ item }).at(side)!;
  const [dx, dy] = rotate({
    angle: -(initial.angle || NO_ROTATION),
    x: px - initial.x - initial.width * HALF,
    y: py - initial.y - initial.height * HALF,
  });
  const [rx, ry] = rotate({
    angle: shape.angle || NO_ROTATION,
    x: (dx * shape.width) / (initial.width || MIN_DIMENSION),
    y: (dy * shape.height) / (initial.height || MIN_DIMENSION),
  });

  changes.set(index, [shape.x + shape.width * HALF + rx, shape.y + shape.height * HALF + ry]);
}

export function link({ shape, item }: { shape: Item; item: Item }) {
  const ref = { id: item.id, type: item.type };

  return { ...shape, boundElements: [...(shape.boundElements ?? []), ref] };
}

function binding({ id }: Item): Binding {
  return { elementId: id, focus: 0, gap: 1 };
}

function elementId({ binding: reference }: { binding?: Binding | null }) {
  const { elementId: id } = reference ?? {};

  return id;
}

function attach({ item, start, end }: { item: Item; start?: Item; end?: Item }) {
  const arrow = {
    ...item,
    endBinding: fromNullishOr(end).pipe(map(binding), getOrNull),
    startBinding: fromNullishOr(start).pipe(map(binding), getOrNull),
  };
  const changes: Item[] = [arrow];

  for (const shape of [start, end]) {
    match(Boolean(shape), {
      onFalse: constVoid,
      onTrue: attachShape.bind(globalThis, { changes, item, shape: shape! }),
    });
  }

  return changes;
}

function attachShape({ changes, item, shape }: { changes: Item[]; item: Item; shape: Item }) {
  changes.push(link({ item, shape }));
}

export function bindArrow({ item, start, end }: { item: Item; start?: Item; end?: Item }) {
  return match(item.type === "arrow" && start !== end, {
    onFalse: constant([item]),
    onTrue: attach.bind(globalThis, { end, item, start }),
  });
}

type VertexEdit = { gesture: Vertex & { at: Point }; point: Point; scene: Scene; target?: Item };

/** Keep the two sides of an endpoint binding in a single history entry. */
export function editVertex({ gesture, point, scene, target }: VertexEdit) {
  return match(gesture.at.x === point.x && gesture.at.y === point.y, {
    onFalse: moveVertex.bind(globalThis, { gesture, point, scene, target }),
    onTrue: constant([]),
  });
}

function moveVertex({ gesture, point, scene, target }: VertexEdit) {
  const { edge, index, kind } = gesture;
  const points = worldPoints({ item: edge });
  const count = match(kind === "bend", {
    onFalse: constant(REPLACE_ONE),
    onTrue: constant(INSERT_ONLY),
  });

  points.splice(index, count, [point.x, point.y]);
  const next = withPoints({ absolute: points, item: edge });
  const endpoint = edge.type === "arrow" && (index === FIRST || index === points.length - PREVIOUS);

  return match(endpoint, {
    onFalse: constant([next]),
    onTrue: rebind.bind(globalThis, { edge, index, next, scene, target }),
  });
}

function rebind({
  edge,
  index,
  next,
  scene,
  target,
}: {
  edge: Item;
  index: number;
  next: Item;
  scene: Scene;
  target?: Item;
}) {
  const [end, opposite] = match(index === FIRST, {
    onFalse: constant(["endBinding", "startBinding"] as const),
    onTrue: constant(["startBinding", "endBinding"] as const),
  });
  const otherId = elementId({ binding: edge[opposite] });
  const before = scene.get({ id: elementId({ binding: edge[end] }) });
  const { id: targetId } = target ?? {};
  const after = match(targetId === otherId, { onFalse: constant(target), onTrue: constNull });
  const { id: beforeId } = before ?? {};
  const { id: afterId } = after ?? {};

  return match(beforeId === afterId, {
    onFalse: replaceBinding.bind(globalThis, { after, before, end, next, otherId }),
    onTrue: constant([next]),
  });
}

function replaceBinding({
  after,
  before,
  end,
  next,
  otherId,
}: {
  after?: Item | null;
  before?: Item;
  end: Endpoint;
  next: Item;
  otherId?: string;
}) {
  const updated = { ...next, [end]: fromNullishOr(after).pipe(map(binding), getOrNull) };
  const changes = [updated];

  match(Boolean(before && !before.isDeleted && before.id !== otherId), {
    onFalse: constVoid,
    onTrue: unlink.bind(globalThis, { changes, item: updated, shape: before! }),
  });
  const references = (after && after.boundElements) ?? [];

  match(Boolean(after) && !references.some(matchesId.bind(updated)), {
    onFalse: constVoid,
    onTrue: attachShape.bind(globalThis, { changes, item: updated, shape: after! }),
  });

  return changes;
}

function unlink({ changes, item, shape }: { changes: Item[]; item: Item; shape: Item }) {
  changes.push({
    ...shape,
    boundElements: reject({ discard: pointsTo.bind(item), items: shape.boundElements ?? [] }),
  });
}

function matchesId(this: Item, { id }: BoundReference) {
  return id === this.id;
}

function pointsTo(this: Item, { item }: { item: BoundReference }) {
  return decision({ when: item.id === this.id });
}

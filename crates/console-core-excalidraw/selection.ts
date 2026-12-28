import { match } from "effect/Boolean";
import { fromNullishOr, match as optionMatch } from "effect/Option";
import { when, exhaustive, value } from "effect/Match";
import { isUnknown } from "effect/Predicate";
import { constant, constVoid, constUndefined } from "effect/Function";
import { applyPaint } from "./painting.ts";
import { DEFAULT_FONT_SIZE } from "./text.ts";
import type { Pair, Box, Handle, Item, Point, Selection, Transform } from "./types.ts";
import { decision, reject } from "./reject.ts";
import {
  HALF,
  UNIT_SCALE,
  NO_ROTATION,
  FULL_TURN,
  center,
  worldPoints,
  withPoints,
} from "./geometry.ts";
import { bounds } from "./canvas.ts";

const CENTER_AXIS = 0;
const CORNER_RADIUS = 2;
const EMPTY = 0;
const END_SIDE = 1;
const FIRST = 0;
const HANDLE_RADIUS_RATIO = 0.68;
const HANDLE_SIZE = 8;
const HIT_RADIUS = 9;
const INNER_STROKE = 1.5;
const LAST = -1;
const MIN_EDGE_POINTS = 2;
const MIN_HANDLE_SPACING = 36;
const OUTER_STROKE = 3.5;
const PREVIOUS = 1;
const ROTATE_OFFSET = 24;
const ROTATION_STEPS = 12;
const SIDES = 2;
const SINGLE = 1;
const START_ANGLE = 0;
const START_SIDE = -1;

/** A hit, a marquee and a Shift toggle operate on the same editable set. Visit each group once, including labels of siblings and frame contents. */
type Member = Pick<Item, "id"> &
  Partial<Pick<Item, "frameId" | "groupIds" | "locked" | "isDeleted" | "containerId">>;

export function relatedSelection({
  items,
  initial,
}: {
  items: Member[];
  initial: Iterable<string>;
}) {
  const members = new Map<string, string[]>();
  const children = new Map<string, string[]>();
  const byId = new Map<string, Member>();
  const index = { byId, children, members };

  for (const item of items) {
    match(item.locked !== true && item.isDeleted !== true, {
      onFalse: constVoid,
      onTrue: indexMember.bind(globalThis, { index, item }),
    });
  }

  const picked = new Set<string>();
  const queue = new Set(initial);
  const onSome = includeMember.bind({ children, members, picked, queue });

  for (const id of queue) {
    optionMatch(fromNullishOr(byId.get(id)), { onNone: constVoid, onSome });
  }

  return picked;
}

type Groups = Map<string, string[]>;
type Membership = { members: Groups; children: Groups };
type MemberIndex = Membership & { byId: Map<string, Member> };

function indexMember({ index, item }: { index: MemberIndex; item: Member }) {
  index.byId.set(item.id, item);
  addMember({ group: (item.groupIds ?? []).at(LAST), id: item.id, list: index.members });
  addMember({ group: item.containerId, id: item.id, list: index.children });
  addMember({ group: item.frameId, id: item.id, list: index.children });
}

function addMember({ list, group, id }: { list: Groups; group?: string | null; id: string }) {
  const key = group ?? "";
  const ids = list.get(key) ?? [];

  ids.push(id);
  match(Boolean(key), { onFalse: constVoid, onTrue: list.set.bind(list, key, ids) });
}

function includeMember(
  this: Membership & { picked: Set<string>; queue: Set<string> },
  { id, groupIds, containerId }: Member,
) {
  const { children, members, picked, queue } = this;

  picked.add(id);
  const group = (groupIds ?? []).at(LAST) ?? "";

  for (const sibling of members.get(group) ?? []) {
    queue.add(sibling);
  }

  members.delete(group);
  match(Boolean(containerId), { onFalse: constVoid, onTrue: queue.add.bind(queue, containerId!) });

  for (const child of children.get(id) ?? []) {
    queue.add(child);
  }
}

function belongsToEdge(this: Item, item: Item) {
  return item === this || item.containerId === this.id;
}

function handles({ box, zoom, items }: { box: Box; zoom: number; items: Item[] }): Handle[] {
  const edges = reject({
    discard: notEdge,
    items,
  });

  const [edge] = edges;
  const single =
    edges.length === SINGLE &&
    edge.elbowed !== true &&
    (edge.points ?? []).length >= MIN_EDGE_POINTS &&
    items.every(belongsToEdge.bind(edge));

  return match(single, {
    onFalse: resizeHandles.bind(globalThis, { box, zoom }),
    onTrue: edgeHandles.bind(globalThis, { box, edge, zoom }),
  });
}

function edgeHandles({ box, zoom, edge }: { box: Box; zoom: number; edge: Item }): Handle[] {
  const points = worldPoints({ item: edge });
  const pins: Handle[] = [];

  for (const [index, [x, y]] of points.entries()) {
    pins.push({ cursor: "crosshair", edge, index, kind: "vertex", x, y });
  }

  for (let offset = PREVIOUS; offset < points.length; offset += PREVIOUS) {
    const [x, y] = points[offset - PREVIOUS];
    const [xx, yy] = points[offset];
    const pin: Handle = {
      cursor: "crosshair",
      edge,
      index: offset,
      kind: "bend",
      x: (x + xx) * HALF,
      y: (y + yy) * HALF,
    };

    match(Math.hypot(xx - x, yy - y) * zoom >= MIN_HANDLE_SPACING, {
      onFalse: constVoid,
      onTrue: pins.push.bind(pins, pin),
    });
  }

  pins.push(rotationHandle({ box, zoom }));

  return pins;
}

function rotationHandle({ box, zoom }: { box: Box; zoom: number }): Handle {
  return {
    cursor: "grab",
    kind: "rotate",
    x: box.x + box.width * HALF,
    y: box.y - ROTATE_OFFSET / zoom,
  };
}

function resizeHandles({ box, zoom }: { box: Box; zoom: number }) {
  const grips: Handle[] = [];
  const { x, y, width, height } = box;

  for (const [sx, sy, cursor] of [
    [START_SIDE, START_SIDE, "nwse"],
    [END_SIDE, START_SIDE, "nesw"],
    [END_SIDE, END_SIDE, "nwse"],
    [START_SIDE, END_SIDE, "nesw"],
    [START_SIDE, CENTER_AXIS, "ew"],
    [END_SIDE, CENTER_AXIS, "ew"],
    [CENTER_AXIS, END_SIDE, "ns"],
    [CENTER_AXIS, START_SIDE, "ns"],
  ] as const) {
    const visible =
      (sx !== CENTER_AXIS || width * zoom >= MIN_HANDLE_SPACING) &&
      (sy !== CENTER_AXIS || height * zoom >= MIN_HANDLE_SPACING);
    const handle: Handle = {
      cursor: `${cursor}-resize`,
      kind: "resize",
      sx,
      sy,
      x: x + (sx + END_SIDE) * width * HALF,
      y: y + (sy + END_SIDE) * height * HALF,
    };

    match(visible, { onFalse: constVoid, onTrue: grips.push.bind(grips, handle) });
  }

  grips.push(rotationHandle({ box, zoom }));

  return grips;
}

type SelectionPaint = { ctx: CanvasRenderingContext2D; items: Item[]; zoom: number; ink: string };

export function paintSelection({ ctx, items, zoom, ink }: SelectionPaint) {
  match(items.length > EMPTY, {
    onFalse: constVoid,
    onTrue: drawSelection.bind(globalThis, { ctx, ink, items, zoom }),
  });
}

function drawSelection({ ctx, items, zoom, ink }: SelectionPaint) {
  const box = bounds({ items });
  const size = HANDLE_SIZE / zoom;

  ctx.save();
  const accent = ctx.strokeStyle;

  applyPaint({ ctx, paint: { lineWidth: OUTER_STROKE / zoom, strokeStyle: ink } });
  ctx.strokeRect(box.x, box.y, box.width, box.height);
  applyPaint({ ctx, paint: { lineWidth: INNER_STROKE / zoom, strokeStyle: accent } });
  ctx.strokeRect(box.x, box.y, box.width, box.height);

  for (const handle of handles({ box, items, zoom })) {
    ctx.beginPath();
    applyPaint({
      ctx,
      paint: {
        fillStyle: match(handle.kind === "bend", {
          onFalse: constant(ink),
          onTrue: constant(accent),
        }),
      },
    });

    match(handle.kind === "resize", {
      onFalse: ctx.arc.bind(
        ctx,
        handle.x,
        handle.y,
        size * HANDLE_RADIUS_RATIO,
        START_ANGLE,
        FULL_TURN,
      ),
      onTrue: ctx.roundRect.bind(
        ctx,
        handle.x - size * HALF,
        handle.y - size * HALF,
        size,
        size,
        CORNER_RADIUS / zoom,
      ),
    });
    ctx.fill();
    ctx.stroke();
  }

  ctx.restore();
}

type HandleQuery = { items: Item[]; at: Point; zoom: number };

export function handleAt({ items, at, zoom }: HandleQuery) {
  return match(items.length === EMPTY, {
    onFalse: findHandle.bind(globalThis, { at, items, zoom }),
    onTrue: constUndefined,
  });
}

function findHandle({ at, items, zoom }: HandleQuery) {
  const box = bounds({ items });
  const handle = handles({ box, items, zoom }).find(nearby.bind({ at, zoom }));

  return match(Boolean(handle), {
    onFalse: constUndefined,
    onTrue: constant({ ...handle!, at, box, original: items }),
  });
}

function nearby(this: { at: Point; zoom: number }, candidate: Handle) {
  return Math.hypot(this.at.x - candidate.x, this.at.y - candidate.y) * this.zoom < HIT_RADIUS;
}

type Modifiers = Partial<Pick<KeyboardEvent, "shiftKey" | "altKey">>;
type TransformInput = { gesture: Transform & Selection; modifiers: Modifiers; point: Point };

export function transform({ gesture, point, modifiers }: TransformInput): Item[] {
  const dx = point.x - gesture.at.x;
  const dy = point.y - gesture.at.y;

  return match(Boolean(dx || dy), {
    onFalse: constant([]),
    onTrue: transformSelection.bind(globalThis, { dx, dy, gesture, modifiers, point }),
  });
}

function transformSelection({ dx, dy, gesture, modifiers, point }: TransformInput & PointDelta) {
  return value(gesture).pipe(
    when({ kind: "rotate" }, rotateSelection.bind({ modifiers, point })),
    when({ kind: "resize" }, resizeSelection.bind({ dx, dy, modifiers })),
    exhaustive,
  );
}

type PointDelta = { dx: number; dy: number };

function rotateSelection(
  this: { modifiers: Modifiers; point: Point },
  { box, original, at }: Selection,
) {
  const { modifiers, point } = this;
  const cx = box.x + box.width * HALF;
  const cy = box.y + box.height * HALF;
  const delta = Math.atan2(point.y - cy, point.x - cx) - Math.atan2(at.y - cy, at.x - cx);
  const snap = Math.PI / ROTATION_STEPS;
  const angle = match(modifiers.shiftKey === true, {
    onFalse: constant(delta),
    onTrue: constant(Math.round(delta / snap) * snap),
  });
  const cosine = Math.cos(angle);
  const sine = Math.sin(angle);
  const result: Item[] = [];

  for (const item of original) {
    const [mx, my] = center({ item });
    const x = item.x + mx - cx;
    const y = item.y + my - cy;

    result.push({
      ...item,
      angle: (item.angle || NO_ROTATION) + angle,
      x: cx + cosine * x - sine * y - mx,
      y: cy + sine * x + cosine * y - my,
    });
  }

  return result;
}

function resizeSelection(
  this: PointDelta & { modifiers: Modifiers },
  { box, original, sx, sy }: Selection & { sx: number; sy: number },
) {
  const { dx, dy, modifiers } = this;
  const centered = modifiers.altKey ?? false;
  const originX =
    box.x +
    match(centered, { onFalse: constant((UNIT_SCALE - sx) * HALF), onTrue: constant(HALF) }) *
      box.width;
  const originY =
    box.y +
    match(centered, { onFalse: constant((UNIT_SCALE - sy) * HALF), onTrue: constant(HALF) }) *
      box.height;
  const factor = match(centered, { onFalse: constant(UNIT_SCALE), onTrue: constant(SIDES) });
  const scaleX = Math.max(UNIT_SCALE / box.width, UNIT_SCALE + (factor * sx * dx) / box.width);
  const scaleY = Math.max(UNIT_SCALE / box.height, UNIT_SCALE + (factor * sy * dy) / box.height);
  const uniform = original.length === SINGLE && ["image", "text"].includes(original[FIRST].type);

  const scale = match(Math.abs(scaleX - UNIT_SCALE) > Math.abs(scaleY - UNIT_SCALE), {
    onFalse: constant(scaleY),
    onTrue: constant(scaleX),
  });
  const factors = match(Boolean(modifiers.shiftKey) !== uniform, {
    onFalse: constant({ scaleX, scaleY }),
    onTrue: constant({ scaleX: scale, scaleY: scale }),
  });

  return original.map(resizeItem.bind({ originX, originY, ...factors }));
}

type Scale = { originX: number; originY: number; scaleX: number; scaleY: number };

function resizePoint(this: Scale, pair: Pair): Pair {
  const [x, y] = pair;
  const { originX, originY, scaleX, scaleY } = this;

  return [originX + (x - originX) * scaleX, originY + (y - originY) * scaleY];
}

function resizeLine(this: Scale, { item }: { item: Item }) {
  const absolute = worldPoints({ item }).map(resizePoint.bind(this));

  return withPoints({ absolute, item });
}

function resizeItem(this: Scale, candidate: Item) {
  const { scaleX, scaleY } = this;
  const x = this.originX + (candidate.x - this.originX) * scaleX;
  const y = this.originY + (candidate.y - this.originY) * scaleY;
  const item = {
    ...candidate,
    height: candidate.height * scaleY,
    width: candidate.width * scaleX,
    x,
    y,
  };

  return value({ line: (candidate.points ?? []).length > EMPTY, type: candidate.type }).pipe(
    when({ line: true }, resizeLine.bind(this, { item: candidate })),
    when({ type: "text" }, resizeLabel.bind(globalThis, { item, scaleY })),
    when(isUnknown, constant(item)),
    exhaustive,
  );
}

function resizeLabel({ item, scaleY }: { item: Item; scaleY: number }) {
  return { ...item, fontSize: Math.max(UNIT_SCALE, (item.fontSize ?? DEFAULT_FONT_SIZE) * scaleY) };
}

function unknownAlignment(): never {
  throw new Error("Unknown alignment");
}

type Alignment = { x?: number; y?: number };
const alignments = new Map<string, Alignment>([
  ["left", { x: CENTER_AXIS }],
  ["center", { x: HALF }],
  ["right", { x: UNIT_SCALE }],
  ["top", { y: CENTER_AXIS }],
  ["middle", { y: HALF }],
  ["bottom", { y: UNIT_SCALE }],
]);

export function aligned({ items, action }: { items: Item[]; action: string }) {
  const group = bounds({ items });
  const alignment = alignments.get(action) ?? unknownAlignment();

  return items.map(align.bind({ alignment, group }));
}

function align(this: { alignment: Alignment; group: Box }, item: Item) {
  const { group, alignment } = this;
  const box = bounds({ items: [item] });
  const dx = group.x - box.x + (group.width - box.width) * (alignment.x ?? CENTER_AXIS);
  const dy = group.y - box.y + (group.height - box.height) * (alignment.y ?? CENTER_AXIS);

  return match("x" in alignment, {
    onFalse: constant({ ...item, y: item.y + dy }),
    onTrue: constant({ ...item, x: item.x + dx }),
  });
}

function notEdge({ item }: { item: Item }) {
  return decision({ when: item.type !== "arrow" && item.type !== "line" });
}

import { match } from "effect/Boolean";
import { ensure, withInput } from "./inputs.ts";
import { type, when, exhaustive } from "effect/Match";
import { isUnknown } from "effect/Predicate";
import { fromNullishOr, match as optionMatch } from "effect/Option";
import { constant, constVoid, constUndefined } from "effect/Function";
import { applyPaint, resizeCanvas } from "./painting.ts";
import type { Images, Item, Pair, Point } from "./types.ts";
import { differentType, reject } from "./reject.ts";
import { DEFAULT_FONT_SIZE, DEFAULT_LINE_HEIGHT, font, loadFont } from "./text.ts";
import { HALF, UNIT_SCALE, NO_ROTATION, ORIGIN, FULL_TURN, center } from "./geometry.ts";
import { drawable } from "./scene.ts";

const EMPTY = 0;
const DASH_LENGTH = 9;
const DASH_GAP = 7;
const DOT_LENGTH = 1;
const DOT_GAP = 5;

export const DOTTED = [DOT_LENGTH, DOT_GAP];
export const DASHED = [DASH_LENGTH, DASH_GAP];

const ARROW_HALF_WIDTH_RATIO = 0.45;
const ARROW_LENGTH_RATIO = 0.35;
const CORNER_DIVISOR = 4;
const DEFAULT_STROKE = 1;
const DIAMETER_FACTOR = 2;
const DIAMOND_BACK = -2;
const DOT_RADIUS = 4;
const EXPORT_INSET = 16;
const EXPORT_PADDING = EXPORT_INSET + EXPORT_INSET;
const FIRST = 0;
const FRAME_LABEL_Y = -6;

export const FULL_OPACITY = 100;
const HATCH_SPACING = 9;
const LAST = -1;
const BAR_RADIUS = 6;
const MAX_ARROW_LENGTH = 14;
const MAX_CORNER_RADIUS = 20;
const MAX_EXPORT_SIDE = 8192;
const MIN_PIXEL = 1;
const PENULTIMATE = -2;
const SECOND = 1;
const SINGLE = 1;

export function bounds({ items }: { items: Item[] }) {
  let left = Infinity;
  let top = Infinity;
  let right = -Infinity;
  let bottom = -Infinity;

  for (const item of items) {
    const { x, y, width: itemWidth, height: itemHeight } = item;
    const points = item.points ?? [
      [ORIGIN, ORIGIN],
      [itemWidth, ORIGIN],
      [ORIGIN, itemHeight],
      [itemWidth, itemHeight],
    ];
    const rotation = item.angle || NO_ROTATION;
    const cosine = Math.cos(rotation);
    const sine = Math.sin(rotation);
    const [cx, cy] = center({ item });

    for (const [px, py] of points) {
      const dx = px - cx;
      const dy = py - cy;
      const rx = x + cx + dx * cosine - dy * sine;
      const ry = y + cy + dx * sine + dy * cosine;

      left = Math.min(left, rx);
      right = Math.max(right, rx);
      top = Math.min(top, ry);
      bottom = Math.max(bottom, ry);
    }
  }

  return match([left, top, right, bottom].every(Number.isFinite), {
    onFalse: constant({ height: 1, width: 1, x: 0, y: 0 }),
    onTrue: constant({
      height: Math.max(MIN_PIXEL, bottom - top),
      width: Math.max(MIN_PIXEL, right - left),
      x: left,
      y: top,
    }),
  });
}

type Outline = { shape: Path2D; item: Item; line: boolean; kind: string };

function polyline({ shape, item }: Outline) {
  const [first, ...rest] = item.points!;

  shape.moveTo(...first);

  for (const point of rest) {
    shape.lineTo(...point);
  }
}

function ellipse({ shape, item: { width, height } }: Outline) {
  shape.ellipse(
    width * HALF,
    height * HALF,
    Math.abs(width * HALF),
    Math.abs(height * HALF),
    ORIGIN,
    ORIGIN,
    FULL_TURN,
  );
}

function diamond({ shape, item: { width, height } }: Outline) {
  shape.moveTo(width * HALF, ORIGIN);
  shape.lineTo(width, height * HALF);
  shape.lineTo(width * HALF, height);
  shape.lineTo(ORIGIN, height * HALF);
  shape.closePath();
}

function rectangle({ shape, item: { width, height, roundness } }: Outline) {
  const radius = Math.min(
    MAX_CORNER_RADIUS,
    Math.abs(width) / CORNER_DIVISOR,
    Math.abs(height) / CORNER_DIVISOR,
  );

  shape.roundRect(
    ORIGIN,
    ORIGIN,
    width,
    height,
    match(Boolean(roundness), { onFalse: constant(ORIGIN), onTrue: constant(radius) }),
  );
}

const trace = type<Outline>().pipe(
  when({ line: true }, polyline),
  when({ kind: "ellipse" }, ellipse),
  when({ kind: "diamond" }, diamond),
  when(isUnknown, rectangle),
  exhaustive,
);

function outline({ item }: { item: Item }) {
  const shape = new Path2D();

  trace({ item, kind: item.type, line: (item.points ?? []).length > EMPTY, shape });

  return shape;
}

export function hit({
  ctx,
  item,
  point,
  margin,
}: {
  ctx: CanvasRenderingContext2D;
  item: Item;
  point: Point;
  margin: number;
}) {
  const rotation = item.angle || NO_ROTATION;
  const cosine = Math.cos(rotation);
  const sine = Math.sin(rotation);
  const [cx, cy] = center({ item });
  const dx = point.x - item.x - cx;
  const dy = point.y - item.y - cy;
  const x = cx + dx * cosine + dy * sine;
  const y = cy + dy * cosine - dx * sine;
  const path = outline({ item });

  ctx.save();
  ctx.resetTransform();
  applyPaint({
    ctx,
    paint: { lineWidth: (item.strokeWidth ?? DEFAULT_STROKE) + margin * DIAMETER_FACTOR },
  });
  const inside =
    ctx.isPointInStroke(path, x, y) ||
    (!item.points && item.type !== "frame" && ctx.isPointInPath(path, x, y));

  ctx.restore();

  return match(inside, { onFalse: constUndefined, onTrue: constant(item) });
}

const drawMarker = type<Marker>().pipe(
  when({ type: "dot" }, dot),
  when({ type: "circle" }, dot),
  when({ type: "circle_outline" }, dot),
  when({ type: "bar" }, bar),
  when(isUnknown, arrowhead),
  exhaustive,
);

export function head({
  ctx,
  type: marker,
  tip,
  previous,
}: {
  ctx: CanvasRenderingContext2D;
  type: string | null | undefined;
  tip: Pair;
  previous?: Pair;
}) {
  match(Boolean(marker && previous), {
    onFalse: constVoid,
    onTrue: drawHead.bind(globalThis, { ctx, previous: previous!, tip, type: marker! }),
  });
}

type Context = CanvasRenderingContext2D;

function drawHead({
  ctx,
  previous,
  tip,
  type: marker,
}: {
  ctx: Context;
  previous: Pair;
  tip: Pair;
  type: string;
}) {
  const dx = tip[FIRST] - previous[FIRST];
  const dy = tip[SECOND] - previous[SECOND];
  const angle = Math.atan2(dy, dx);

  ctx.save();
  ctx.translate(...tip);
  ctx.rotate(angle);
  ctx.setLineDash([]);
  applyPaint({ ctx, paint: { fillStyle: ctx.strokeStyle } });
  ctx.beginPath();
  const length = Math.min(MAX_ARROW_LENGTH, ARROW_LENGTH_RATIO * Math.hypot(dx, dy));
  const half = length * ARROW_HALF_WIDTH_RATIO;

  drawMarker({ ctx, half, length, type: marker });
  ctx.stroke();
  ctx.restore();
}

type Marker = { ctx: Context; half: number; length: number; type: string };

function dot({ ctx, type: marker }: Marker) {
  ctx.arc(-DOT_RADIUS, ORIGIN, DOT_RADIUS, ORIGIN, FULL_TURN);
  match(marker !== "circle_outline", {
    onFalse: constVoid,
    onTrue: fillMarker.bind(globalThis, { ctx }),
  });
}

function fillMarker({ ctx }: { ctx: Context }) {
  ctx.fill();
}

function bar({ ctx }: Marker) {
  ctx.moveTo(ORIGIN, -BAR_RADIUS);
  ctx.lineTo(ORIGIN, BAR_RADIUS);
}

function arrowhead({ ctx, half, length, type: marker }: Marker) {
  ctx.moveTo(-length, -half);
  ctx.lineTo(ORIGIN, ORIGIN);
  ctx.lineTo(-length, half);
  match(marker === "diamond" || marker === "diamond_outline", {
    onFalse: constVoid,
    onTrue: ctx.lineTo.bind(ctx, DIAMOND_BACK * length, ORIGIN),
  });
  match(["triangle", "triangle_outline", "diamond", "diamond_outline"].includes(marker), {
    onFalse: constVoid,
    onTrue: ctx.closePath.bind(ctx),
  });
  match(marker === "triangle" || marker === "diamond", {
    onFalse: constVoid,
    onTrue: fillMarker.bind(globalThis, { ctx }),
  });
}

type PaintItem = { ctx: Context; images: Images; item: Item };
const dashStyles = new Map([
  ["dashed", DASHED],
  ["dotted", DOTTED],
]);
const textPositions = new Map<CanvasTextAlign, number>([
  ["center", HALF],
  ["right", UNIT_SCALE],
]);
const drawContent = type<PaintItem>().pipe(
  when({ item: { type: "text" } }, drawText),
  when({ item: { type: "image" } }, drawImage),
  when(isUnknown, drawShape),
  exhaustive,
);

function draw({ ctx, images, item }: PaintItem) {
  const [cx, cy] = center({ item });

  ctx.translate(item.x + cx, item.y + cy);
  ctx.rotate(item.angle || NO_ROTATION);
  ctx.translate(-cx, -cy);
  applyPaint({
    ctx,
    paint: {
      globalAlpha: (item.opacity ?? FULL_OPACITY) / FULL_OPACITY,
      lineCap: "round",
      lineJoin: "round",
      lineWidth: item.strokeWidth ?? DEFAULT_STROKE,
      strokeStyle: item.strokeColor ?? "#1e1e1e",
    },
  });

  optionMatch(fromNullishOr(dashStyles.get(item.strokeStyle ?? "")), {
    onNone: constVoid,
    onSome: ctx.setLineDash.bind(ctx),
  });
  drawContent({ ctx, images, item });
}

function drawText({ ctx, item }: PaintItem) {
  const itemWidth = item.width;

  applyPaint({ ctx, paint: { fillStyle: ctx.strokeStyle } });
  const size = item.fontSize ?? DEFAULT_FONT_SIZE;

  applyPaint({
    ctx,
    paint: { font: font({ item }), textAlign: item.textAlign ?? "left", textBaseline: "top" },
  });
  const x = (textPositions.get(ctx.textAlign) ?? ORIGIN) * itemWidth;
  const lines = (item.text ?? "").split("\n");

  for (const [index, line] of lines.entries()) {
    ctx.fillText(line, x, index * size * (item.lineHeight ?? DEFAULT_LINE_HEIGHT), itemWidth);
  }
}

function drawImage({ ctx, images, item }: PaintItem) {
  const image = images.get(item.fileId!);

  match(Boolean(image && image.naturalWidth > ORIGIN), {
    onFalse: placeholder.bind(globalThis, { ctx, item }),
    onTrue: paintImage.bind(globalThis, { ctx, image: image!, item }),
  });
}

function placeholder({ ctx, item }: { ctx: Context; item: Item }) {
  applyPaint({ ctx, paint: { strokeStyle: "#888" } });
  ctx.strokeRect(ORIGIN, ORIGIN, item.width, item.height);
}

function paintImage({ ctx, image, item }: { ctx: Context; image: HTMLImageElement; item: Item }) {
  const { width: itemWidth, height: itemHeight } = item;
  const [sx, sy] = item.scale ?? [UNIT_SCALE, UNIT_SCALE];

  ctx.translate(
    match(sx < ORIGIN, { onFalse: constant(ORIGIN), onTrue: constant(itemWidth) }),
    match(sy < ORIGIN, { onFalse: constant(ORIGIN), onTrue: constant(itemHeight) }),
  );
  ctx.scale(sx, sy);
  const crop = item.crop ?? {
    height: image.naturalHeight,
    width: image.naturalWidth,
    x: ORIGIN,
    y: ORIGIN,
  };

  ctx.drawImage(
    image,
    crop.x,
    crop.y,
    crop.width,
    crop.height,
    ORIGIN,
    ORIGIN,
    itemWidth,
    itemHeight,
  );
}

function crossHatch({ ink }: { ink: Context }) {
  ink.moveTo(ORIGIN, ORIGIN);
  ink.lineTo(HATCH_SPACING, HATCH_SPACING);
}

function hatch({ ctx, item }: PaintItem) {
  const tile = document.createElement("canvas");

  resizeCanvas({ canvas: tile, height: HATCH_SPACING, width: HATCH_SPACING });
  const ink = tile.getContext("2d")!;

  applyPaint({ ctx: ink, paint: { lineWidth: 2, strokeStyle: item.backgroundColor } });
  ink.moveTo(ORIGIN, HATCH_SPACING);
  ink.lineTo(HATCH_SPACING, ORIGIN);

  match(item.fillStyle === "cross-hatch", {
    onFalse: constVoid,
    onTrue: crossHatch.bind(globalThis, { ink }),
  });
  ink.stroke();

  return ctx.createPattern(tile, "repeat")!;
}

function fillShape({ ctx, item, shape, images }: PaintItem & { shape: Path2D }) {
  const fillStyle = match(item.fillStyle === "solid", {
    onFalse: hatch.bind(globalThis, { ctx, images, item }),
    onTrue: constant(item.backgroundColor!),
  });

  applyPaint({ ctx, paint: { fillStyle } });
  ctx.fill(shape);
}

function frameTitle({ ctx, item }: PaintItem) {
  applyPaint({ ctx, paint: { fillStyle: "#868e96", strokeStyle: "#868e96" } });
  ctx.fillText(item.name ?? "Frame", ORIGIN, FRAME_LABEL_Y);
}

function ends({ ctx, item }: PaintItem) {
  const { points = [] } = item;

  head({ ctx, previous: points[SECOND], tip: points[FIRST], type: item.startArrowhead });
  head({ ctx, previous: points.at(PENULTIMATE), tip: points.at(LAST)!, type: item.endArrowhead });
}

function drawShape({ ctx, item, images }: PaintItem) {
  const shape = outline({ item });
  const params = { ctx, images, item };

  match(Boolean(item.backgroundColor) && item.backgroundColor !== "transparent", {
    onFalse: constVoid,
    onTrue: fillShape.bind(globalThis, { ...params, shape }),
  });
  match(item.type === "frame", { onFalse: constVoid, onTrue: frameTitle.bind(globalThis, params) });
  ctx.stroke(shape);
  match((item.points ?? []).length > SINGLE, {
    onFalse: constVoid,
    onTrue: ends.bind(globalThis, params),
  });
}

function frameEntry(item: Item): [string, Item] {
  return [item.id, item];
}

function clip(this: Context, { x, y, width, height }: Item) {
  this.beginPath();
  this.rect(x, y, width, height);
  this.clip();
}

export function paint({
  ctx,
  items,
  images,
}: {
  ctx: CanvasRenderingContext2D;
  items: Item[];
  images: Images;
}) {
  const frames = new Map(
    reject({
      discard: differentType({ type: "frame" }),
      items,
    }).map(frameEntry),
  );
  const onSome = clip.bind(ctx);

  for (const item of items) {
    ctx.save();
    optionMatch(fromNullishOr(frames.get(item.frameId!)), { onNone: constVoid, onSome });
    draw({ ctx, images, item });
    ctx.restore();
  }
}

function decode({ image }: { image: HTMLImageElement }) {
  return image.decode();
}

type Resource = { images: Images; item: Item };

function imageReady({ images, item }: Resource) {
  return optionMatch(fromNullishOr(images.get(item.fileId!)), {
    onNone: constUndefined,
    onSome: withInput({ key: "image", run: decode }),
  });
}

function fontReady({ item }: Resource) {
  return loadFont({ id: item.fontFamily });
}

const resource = type<Resource>().pipe(
  when({ item: { type: "image" } }, imageReady),
  when({ item: { type: "text" } }, fontReady),
  when(isUnknown, constUndefined),
  exhaustive,
);

export async function picture({
  items,
  images,
  background,
  side = MAX_EXPORT_SIDE,
}: {
  items: Item[];
  images: Images;
  background: string;
  side?: number;
}) {
  ensure({
    condition: items.every(drawable),
    message: "Cannot export every element in this drawing",
  });
  const box = bounds({ items });
  const itemWidth = box.width + EXPORT_PADDING;
  const itemHeight = box.height + EXPORT_PADDING;
  const scale = Math.min(
    MIN_PIXEL,
    Math.max(MIN_PIXEL, Math.min(MAX_EXPORT_SIDE, side)) / Math.max(itemWidth, itemHeight),
  );
  const canvas = document.createElement("canvas");

  resizeCanvas({
    canvas,
    height: Math.max(MIN_PIXEL, Math.floor(itemHeight * scale)),
    width: Math.max(MIN_PIXEL, Math.floor(itemWidth * scale)),
  });
  const ctx = canvas.getContext("2d")!;

  applyPaint({ ctx, paint: { fillStyle: background } });
  ctx.fillRect(ORIGIN, ORIGIN, canvas.width, canvas.height);
  ctx.scale(scale, scale);
  ctx.translate(EXPORT_INSET - box.x, EXPORT_INSET - box.y);
  const resources: Promise<void>[] = [];

  for (const item of items) {
    optionMatch(fromNullishOr(resource({ images, item })), {
      onNone: constVoid,
      onSome: resources.push.bind(resources),
    });
  }

  await Promise.all(resources);
  paint({ ctx, images, items });

  return canvas;
}

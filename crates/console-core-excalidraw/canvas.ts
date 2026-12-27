import type { Images, Item, Pair, Point } from "./types.ts";
import { reject } from "./reject.ts";
import { font, loadFont } from "./text.ts";
import { center } from "./geometry.ts";
import { drawable } from "./scene.ts";
export function bounds(items: Item[]) {
  let left = Infinity,
    top = Infinity,
    right = -Infinity,
    bottom = -Infinity;
  for (const e of items) {
    const { x, y, width: w, height: h } = e;
    const points = e.points ?? [
      [0, 0],
      [w, 0],
      [0, h],
      [w, h],
    ];
    const a = e.angle || 0,
      c = Math.cos(a),
      s = Math.sin(a);
    const [cx, cy] = center(e);
    for (const [px, py] of points) {
      const dx = px - cx,
        dy = py - cy;
      const rx = x + cx + dx * c - dy * s,
        ry = y + cy + dx * s + dy * c;
      left = Math.min(left, rx);
      right = Math.max(right, rx);
      top = Math.min(top, ry);
      bottom = Math.max(bottom, ry);
    }
  }
  if (![left, top, right, bottom].every(Number.isFinite)) return { x: 0, y: 0, w: 1, h: 1 };
  return { x: left, y: top, w: Math.max(1, right - left), h: Math.max(1, bottom - top) };
}

function outline(e: Item) {
  const shape = new Path2D();
  const { width: w, height: h } = e;
  if (e.points?.length) {
    shape.moveTo(...e.points[0]);
    for (const p of e.points.slice(1)) shape.lineTo(...p);
  } else if (e.type === "ellipse") {
    shape.ellipse(w / 2, h / 2, Math.abs(w / 2), Math.abs(h / 2), 0, 0, Math.PI * 2);
  } else if (e.type === "diamond") {
    shape.moveTo(w / 2, 0);
    shape.lineTo(w, h / 2);
    shape.lineTo(w / 2, h);
    shape.lineTo(0, h / 2);
    shape.closePath();
  } else {
    shape.roundRect(0, 0, w, h, e.roundness ? Math.min(20, Math.abs(w) / 4, Math.abs(h) / 4) : 0);
  }
  return shape;
}

export function hit(ctx: CanvasRenderingContext2D, e: Item, point: Point, margin: number) {
  const a = e.angle || 0,
    c = Math.cos(a),
    s = Math.sin(a);
  const [cx, cy] = center(e);
  const dx = point.x - e.x - cx,
    dy = point.y - e.y - cy;
  const x = cx + dx * c + dy * s,
    y = cy + dy * c - dx * s;
  const path = outline(e);
  ctx.save();
  ctx.resetTransform();
  ctx.lineWidth = (e.strokeWidth || 1) + margin * 2;
  const inside =
    ctx.isPointInStroke(path, x, y) ||
    (!e.points && e.type !== "frame" && ctx.isPointInPath(path, x, y));
  ctx.restore();
  return inside;
}

export function head(ctx: CanvasRenderingContext2D, type: string | null | undefined, tip: Pair, previous?: Pair) {
  if (!type || !previous) return;
  const angle = Math.atan2(tip[1] - previous[1], tip[0] - previous[0]);
  ctx.save();
  ctx.translate(...tip);
  ctx.rotate(angle);
  ctx.setLineDash([]);
  ctx.fillStyle = ctx.strokeStyle;
  ctx.beginPath();
  const length = Math.min(14, 0.35 * Math.hypot(tip[0] - previous[0], tip[1] - previous[1]));
  const half = length * 0.45;
  if (type === "dot" || type === "circle" || type === "circle_outline") {
    ctx.arc(-4, 0, 4, 0, Math.PI * 2);
    if (type !== "circle_outline") ctx.fill();
  } else if (type === "bar") {
    ctx.moveTo(0, -6);
    ctx.lineTo(0, 6);
  } else {
    ctx.moveTo(-length, -half);
    ctx.lineTo(0, 0);
    ctx.lineTo(-length, half);
    if (type === "diamond" || type === "diamond_outline") ctx.lineTo(-2 * length, 0);
    if (["triangle", "triangle_outline", "diamond", "diamond_outline"].includes(type))
      ctx.closePath();
    if (type === "triangle" || type === "diamond") ctx.fill();
  }
  ctx.stroke();
  ctx.restore();
}

function draw(ctx: CanvasRenderingContext2D, e: Item, images: Images) {
  const { width: w, height: h } = e;
  const [cx, cy] = center(e);
  ctx.translate(e.x + cx, e.y + cy);
  ctx.rotate(e.angle || 0);
  ctx.translate(-cx, -cy);
  ctx.globalAlpha = (e.opacity ?? 100) / 100;
  ctx.strokeStyle = e.strokeColor ?? "#1e1e1e";
  ctx.lineWidth = e.strokeWidth || 1;
  ctx.lineCap = "round";
  ctx.lineJoin = "round";
  if (e.strokeStyle === "dashed") ctx.setLineDash([9, 7]);
  if (e.strokeStyle === "dotted") ctx.setLineDash([1, 5]);
  if (e.type === "text") {
    ctx.fillStyle = ctx.strokeStyle;
    const size = e.fontSize || 20;
    ctx.font = font(e);
    ctx.textBaseline = "top";
    ctx.textAlign = e.textAlign ?? "left";
    const x = ctx.textAlign === "center" ? w / 2 : ctx.textAlign === "right" ? w : 0;
    const lines = String(e.text ?? "").split("\n");
    lines.forEach((s, i) => ctx.fillText(s, x, i * size * (e.lineHeight ?? 1.25), w));
  } else if (e.type === "image") {
    const image = images.get(e.fileId!);
    if (image?.naturalWidth) {
      const [sx, sy] = e.scale ?? [1, 1];
      ctx.translate(sx < 0 ? w : 0, sy < 0 ? h : 0);
      ctx.scale(sx, sy);
      const crop = e.crop;
      if (crop) ctx.drawImage(image, crop.x, crop.y, crop.width, crop.height, 0, 0, w, h);
      else ctx.drawImage(image, 0, 0, w, h);
    } else {
      ctx.strokeStyle = "#888";
      ctx.strokeRect(0, 0, w, h);
    }
  } else {
    const shape = outline(e);
    if (e.backgroundColor && e.backgroundColor !== "transparent") {
      ctx.fillStyle = e.backgroundColor;
      if (e.fillStyle === "solid") ctx.fill(shape);
      else {
        const tile = document.createElement("canvas");
        tile.width = tile.height = 9;
        const ink = tile.getContext("2d")!;
        ink.strokeStyle = e.backgroundColor;
        ink.lineWidth = 2;
        ink.moveTo(0, 9);
        ink.lineTo(9, 0);
        if (e.fillStyle === "cross-hatch") {
          ink.moveTo(0, 0);
          ink.lineTo(9, 9);
        }
        ink.stroke();
        ctx.fillStyle = ctx.createPattern(tile, "repeat")!;
        ctx.fill(shape);
      }
    }
    if (e.type === "frame") {
      ctx.fillStyle = ctx.strokeStyle = "#868e96";
      ctx.fillText(e.name ?? "Frame", 0, -6);
    }
    ctx.stroke(shape);
    if (e.points && e.points.length > 1) {
      head(ctx, e.startArrowhead, e.points[0], e.points[1]);
      head(ctx, e.endArrowhead, e.points.at(-1)!, e.points.at(-2));
    }
  }
}

export function paint(ctx: CanvasRenderingContext2D, items: Item[], images: Images) {
  const frames = new Map(reject(items, (e) => e.type !== "frame").map((e) => [e.id, e]));
  for (const item of items) {
    ctx.save();
    const frame = frames.get(item.frameId!);
    if (frame) {
      ctx.beginPath();
      ctx.rect(frame.x, frame.y, frame.width, frame.height);
      ctx.clip();
    }
    draw(ctx, item, images);
    ctx.restore();
  }
}

export async function picture(items: Item[], images: Images, background: string, side = 8192) {
  if (!items.every(drawable)) throw new Error("Cannot export every element in this drawing");
  const box = bounds(items);
  const w = box.w + 32,
    h = box.h + 32;
  const scale = Math.min(1, Math.max(1, Math.min(8192, side)) / Math.max(w, h));
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.floor(w * scale));
  canvas.height = Math.max(1, Math.floor(h * scale));
  const ctx = canvas.getContext("2d")!;
  ctx.fillStyle = background;
  ctx.fillRect(0, 0, canvas.width, canvas.height);
  ctx.scale(scale, scale);
  ctx.translate(16 - box.x, 16 - box.y);
  await Promise.all(
    reject(items, (e) => e.type !== "image").map((e) => images.get(e.fileId!)?.decode()),
  );
  await Promise.all(reject(items, (e) => e.type !== "text").map((e) => loadFont(e.fontFamily)));
  paint(ctx, items, images);
  return canvas;
}

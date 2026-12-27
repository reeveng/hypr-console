import type { Box, Handle, Item, Point, Selection, Transform } from "./types.ts";
import { reject } from "./reject.ts";
import { center, worldPoints, withPoints } from "./geometry.ts";
import { bounds } from "./canvas.ts";

// A hit, a marquee and a Shift toggle operate on the same editable set.
// Visit each group once, including labels of siblings and frame contents.
type Member = Pick<Item, "id"> & Partial<Pick<Item, "frameId" | "groupIds" | "locked" | "isDeleted" | "containerId">>;
export function relatedSelection(items: Member[], initial: Iterable<string>) {
  const members = new Map<string, string[]>(), children = new Map<string, string[]>(), byId = new Map<string, Member>();
  function add(map: Map<string, string[]>, key: string | undefined | null, item: Member) {
    if (!key) return;
    if (!map.has(key)) map.set(key, []);
    map.get(key)!.push(item.id);
  }
  for (const item of items) {
    if (item.locked || item.isDeleted) continue;
    byId.set(item.id, item);
    add(members, item.groupIds?.at(-1), item);
    add(children, item.containerId, item);
    add(children, item.frameId, item);
  }
  const picked = new Set<string>(), queue = new Set(initial);
  for (const id of queue) {
    const item = byId.get(id);
    if (!item) continue;
    picked.add(id);
    const group = item.groupIds?.at(-1);
    if (group) {
      for (const sibling of members.get(group) ?? []) queue.add(sibling);
      members.delete(group);
    }
    if (item.containerId) queue.add(item.containerId);
    for (const child of children.get(id) ?? []) queue.add(child);
  }
  return picked;
}

function handles(box: Box, zoom: number, items: Item[]): Handle[] {
  const edges = reject(items, (item) => item.type !== "arrow" && item.type !== "line");
  if (edges.length === 1 && !edges[0].elbowed && (edges[0].points?.length ?? 0) >= 2 &&
      items.every((item) => item === edges[0] || item.containerId === edges[0].id)) {
    const edge = edges[0];
    const points = worldPoints(edge);
    const pins = points.map<Handle>(([x, y], index) => ({
      kind: "vertex", x, y, index, edge, cursor: "crosshair",
    }));
    for (let i = 1; i < points.length; i++) {
      const [x, y] = points[i - 1], [xx, yy] = points[i];
      if (Math.hypot(xx - x, yy - y) * zoom < 36) continue;
      pins.push({
        kind: "bend", x: (x + xx) / 2, y: (y + yy) / 2, index: i, edge, cursor: "crosshair",
      });
    }
    pins.push({ kind: "rotate", x: box.x + box.w / 2, y: box.y - 24 / zoom, cursor: "grab" });
    return pins;
  }
  const handles: Handle[] = [];
  const { x, y, w, h } = box;
  for (const [sx, sy, cursor] of [
    [-1, -1, "nwse"],
    [1, -1, "nesw"],
    [1, 1, "nwse"],
    [-1, 1, "nesw"],
    [-1, 0, "ew"],
    [1, 0, "ew"],
    [0, 1, "ns"],
    [0, -1, "ns"],
  ] as const) {
    if ((!sx && w * zoom < 36) || (!sy && h * zoom < 36)) continue;
    handles.push({
      kind: "resize",
      sx,
      sy,
      x: x + ((sx + 1) * w) / 2,
      y: y + ((sy + 1) * h) / 2,
      cursor: cursor + "-resize",
    });
  }
  handles.push({ kind: "rotate", x: x + w / 2, y: y - 24 / zoom, cursor: "grab" });
  return handles;
}

export function paintSelection(ctx: CanvasRenderingContext2D, items: Item[], zoom: number, ink: string) {
  if (!items.length) return;
  const box = bounds(items);
  const size = 8 / zoom;
  ctx.save();
  const accent = ctx.strokeStyle;
  ctx.strokeStyle = ink;
  ctx.lineWidth = 3.5 / zoom;
  ctx.strokeRect(box.x, box.y, box.w, box.h);
  ctx.strokeStyle = accent;
  ctx.lineWidth = 1.5 / zoom;
  ctx.strokeRect(box.x, box.y, box.w, box.h);
  for (const handle of handles(box, zoom, items)) {
    ctx.beginPath();
    ctx.fillStyle = handle.kind === "bend" ? accent : ink;
    if (handle.kind !== "resize") ctx.arc(handle.x, handle.y, size * 0.68, 0, Math.PI * 2);
    else ctx.roundRect(handle.x - size / 2, handle.y - size / 2, size, size, 2 / zoom);
    ctx.fill();
    ctx.stroke();
  }
  ctx.restore();
}

export function handleAt(items: Item[], at: Point, zoom: number) {
  if (!items.length) return;
  const box = bounds(items);
  const handle = handles(box, zoom, items).find((h) => Math.hypot(at.x - h.x, at.y - h.y) * zoom < 9);
  if (handle) return { ...handle, box, original: items, at };
}

export function transform(gesture: Transform & Selection, point: Point, modifiers: { shiftKey?: boolean; altKey?: boolean }) {
  const { original, at, box } = gesture;
  const dx = point.x - at.x,
    dy = point.y - at.y;
  if (!dx && !dy) return [];
  if (gesture.kind === "rotate") {
    const cx = box.x + box.w / 2,
      cy = box.y + box.h / 2;
    let angle = Math.atan2(point.y - cy, point.x - cx) - Math.atan2(at.y - cy, at.x - cx);
    const snap = Math.PI / 12;
    if (modifiers.shiftKey) angle = Math.round(angle / snap) * snap;
    const c = Math.cos(angle),
      s = Math.sin(angle);
    return original.map((e) => {
      const [mx, my] = center(e);
      const x = e.x + mx - cx,
        y = e.y + my - cy;
      return {
        ...e,
        x: cx + c * x - s * y - mx,
        y: cy + s * x + c * y - my,
        angle: (e.angle || 0) + angle,
      };
    });
  }
  const { sx, sy } = gesture;
  const centered = modifiers.altKey;
  const originX = box.x + (centered ? 0.5 : (1 - sx) / 2) * box.w;
  const originY = box.y + (centered ? 0.5 : (1 - sy) / 2) * box.h;
  const factor = centered ? 2 : 1;
  let scaleX = Math.max(1 / box.w, 1 + (factor * sx * dx) / box.w);
  let scaleY = Math.max(1 / box.h, 1 + (factor * sy * dy) / box.h);
  const uniform = original.length === 1 && ["image", "text"].includes(original[0].type);
  if (Boolean(modifiers.shiftKey) !== uniform) {
    const scale = Math.abs(scaleX - 1) > Math.abs(scaleY - 1) ? scaleX : scaleY;
    scaleX = scaleY = scale;
  }
  return original.map((e) => {
    const item = {
      ...e,
      x: originX + (e.x - originX) * scaleX,
      y: originY + (e.y - originY) * scaleY,
      width: e.width * scaleX,
      height: e.height * scaleY,
    };
    if (e.points?.length)
      return withPoints(
        e,
        worldPoints(e).map(([x, y]) => [
          originX + (x - originX) * scaleX,
          originY + (y - originY) * scaleY,
        ]),
      );
    if (e.type === "text") item.fontSize = Math.max(1, (e.fontSize || 20) * scaleY);
    return item;
  });
}

export function aligned(items: Item[], action: string) {
  const group = bounds(items);
  return items.map((item) => {
    const b = bounds([item]);
    const dx = group.x - b.x,
      dy = group.y - b.y;
    switch (action) {
      case "left":
        return { ...item, x: item.x + dx };
      case "center":
        return { ...item, x: item.x + dx + (group.w - b.w) / 2 };
      case "right":
        return { ...item, x: item.x + dx + group.w - b.w };
      case "top":
        return { ...item, y: item.y + dy };
      case "middle":
        return { ...item, y: item.y + dy + (group.h - b.h) / 2 };
      case "bottom":
        return { ...item, y: item.y + dy + group.h - b.h };
      default:
        throw new Error("Unknown alignment");
    }
  });
}

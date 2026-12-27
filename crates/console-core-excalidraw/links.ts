import type { Item, Point, Vertex } from "./types.ts";
import type { Scene } from "./scene.ts";
import { reject } from "./reject.ts";
import { center, rotate, worldPoints, withPoints } from "./geometry.ts";
// Keep both ends of a binding in the same undoable transaction.
export const containers = ["rectangle", "diamond", "ellipse", "image"];

export function connected(current: Item[], changes: Item[]) {
  const prior = new Map(current.map((item) => [item.id, item]));
  const pending = new Map(changes.map((item) => [item.id, item]));
  const get = (id: string) => pending.get(id) ?? prior.get(id)!;
  const put = (item: Item) => pending.set(item.id, item);

  for (const shape of changes) {
    if (!containers.includes(shape.type) && shape.type !== "frame" && shape.type !== "arrow")
      continue;
    const old = prior.get(shape.id);
    const dx = shape.x - (old?.x ?? shape.x),
      dy = shape.y - (old?.y ?? shape.y);
    for (const ref of shape.boundElements ?? []) {
      if (ref.type !== "text") continue;
      const label = get(ref.id);
      if (!label || label.isDeleted) continue;
      if (shape.isDeleted) put({ ...label, isDeleted: true });
      else if (old && !pending.has(label.id)) {
        put({
          ...label,
          x: label.x + dx + center(shape)[0] - center(old)[0],
          y: label.y + dy + center(shape)[1] - center(old)[1],
        });
      }
    }
    if (shape.type === "frame") {
      for (const item of current) {
        if (item.frameId !== shape.id || item.isDeleted) continue;
        if (shape.isDeleted) put({ ...get(item.id), frameId: null });
        else if (!pending.has(item.id) && (dx || dy))
          put({ ...item, x: item.x + dx, y: item.y + dy });
      }
    }
  }

  for (const item of current) {
    if (item.isDeleted) continue;
    const next = get(item.id);
    if (next.boundElements?.some((ref) => get(ref.id)?.isDeleted === true)) {
      put({ ...next, boundElements: reject(next.boundElements, (ref) => get(ref.id)?.isDeleted === true) });
    }
    if (item.type !== "arrow" || next.isDeleted || !item.points?.length) continue;
    const shifted = worldPoints(next);
    let arrow = get(item.id),
      moved = false;
    for (const [end, index] of [
      ["startBinding", 0],
      ["endBinding", shifted.length - 1],
    ] as const) {
      const id = item[end]?.elementId;
      if (!id) continue;
      const shape = pending.get(id),
        initial = prior.get(id);
      if (!shape || !initial || !arrow[end]) continue;
      if (shape.isDeleted) {
        arrow = { ...arrow, [end]: null };
        put(arrow);
      } else if (
        shape.x !== initial.x ||
        shape.y !== initial.y ||
        shape.width !== initial.width ||
        shape.height !== initial.height ||
        shape.angle !== initial.angle
      ) {
        const [px, py] = worldPoints(item).at(index === 0 ? 0 : -1)!;
        const [dx, dy] = rotate(
          px - initial.x - initial.width / 2,
          py - initial.y - initial.height / 2,
          -(initial.angle || 0),
        );
        const [rx, ry] = rotate(
          (dx * shape.width) / (initial.width || 1),
          (dy * shape.height) / (initial.height || 1),
          shape.angle || 0,
        );
        shifted[index] = [shape.x + shape.width / 2 + rx, shape.y + shape.height / 2 + ry];
        moved = true;
      }
    }
    if (moved) put(withPoints(arrow, shifted));
  }
  return [...pending.values()];
}

export function link(shape: Item, item: Item) {
  const ref = { id: item.id, type: item.type };
  return { ...shape, boundElements: [...(shape.boundElements ?? []), ref] };
}

export function bindArrow(item: Item, start?: Item, end?: Item) {
  if (item.type !== "arrow" || start === end) return [item];
  const binding = (shape?: Item) => (shape ? { elementId: shape.id, gap: 1, focus: 0 } : null);
  return [
    { ...item, startBinding: binding(start), endBinding: binding(end) },
    ...[start, end].flatMap((shape) => shape ? [link(shape, item)] : []),
  ];
}


// Keep the two sides of an endpoint binding in a single history entry.
export function editVertex(gesture: Vertex & { at: Point }, point: Point, scene: Scene, target?: Item) {
  const { edge, at, index, kind } = gesture;
  if (at.x === point.x && at.y === point.y) return [];
  const points = worldPoints(edge);
  points.splice(index, kind === "bend" ? 0 : 1, [point.x, point.y]);
  const next = withPoints(edge, points);
  if (edge.type !== "arrow" || (index !== 0 && index !== points.length - 1)) return [next];
  const end = index === 0 ? "startBinding" : "endBinding";
  const opposite = index === 0 ? "endBinding" : "startBinding";
  const otherId = edge[opposite]?.elementId;
  const before = scene.get(edge[end]?.elementId);
  const after = target?.id === otherId ? null : target;
  if (before?.id === after?.id) return [next];
  next[end] = after ? { elementId: after.id, gap: 1, focus: 0 } : null;
  const changes = [next];
  if (before && !before.isDeleted && before.id !== otherId) {
    changes.push({
      ...before,
      boundElements: reject((before.boundElements ?? []), (entry) => entry.id === edge.id),
    });
  }
  if (after && !after.boundElements?.some((entry) => entry.id === edge.id))
    changes.push(link(after, next));
  return changes;
}

import type { Item, Pair } from "./types.ts";
// Linear elements start at their first point, which may be on any side.
export function center(e: Item): Pair {
  if (!e.points?.length) return [e.width / 2, e.height / 2];
  let left = Infinity,
    top = Infinity,
    right = -Infinity,
    bottom = -Infinity;
  for (const [x, y] of e.points) {
    left = Math.min(left, x);
    right = Math.max(right, x);
    top = Math.min(top, y);
    bottom = Math.max(bottom, y);
  }
  return [(left + right) / 2, (top + bottom) / 2];
}

export function rotate(x: number, y: number, angle: number): Pair {
  const c = Math.cos(angle),
    s = Math.sin(angle);
  return [x * c - y * s, x * s + y * c];
}

export function worldPoints(item: Item): Pair[] {
  const [cx, cy] = center(item);
  return item.points!.map<Pair>(([x, y]) => {
    const [dx, dy] = rotate(x - cx, y - cy, item.angle || 0);
    return [item.x + cx + dx, item.y + cy + dy];
  });
}

export function withPoints(item: Item, absolute: Pair[]): Item {
  const [x, y] = absolute[0];
  let left = x,
    right = x,
    top = y,
    bottom = y;
  const points = absolute.map<Pair>(([px, py]) => {
    left = Math.min(left, px);
    right = Math.max(right, px);
    top = Math.min(top, py);
    bottom = Math.max(bottom, py);
    return [px - x, py - y];
  });
  return { ...item, x, y, points, angle: 0, width: right - left, height: bottom - top };
}

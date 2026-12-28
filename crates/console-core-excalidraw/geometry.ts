import type { Item, Pair } from "./types.ts";

export const HALF = 0.5;
export const NO_ROTATION = 0;
export const ORIGIN = 0;
export const UNIT_SCALE = 1;
export const FULL_TURN = Math.PI + Math.PI;
const FIRST = 0;

/** Linear elements start at their first point, which may be on any side. */
export function center({ item }: { item: Item }): Pair {
  const points = item.points ?? [];
  const first = points.at(FIRST);
  let [left, top] = first ?? [ORIGIN, ORIGIN];
  let [right, bottom] = first ?? [item.width, item.height];

  for (const [x, y] of points) {
    left = Math.min(left, x);
    right = Math.max(right, x);
    top = Math.min(top, y);
    bottom = Math.max(bottom, y);
  }

  return [(left + right) * HALF, (top + bottom) * HALF];
}

export function rotate({ x, y, angle }: { x: number; y: number; angle: number }): Pair {
  const cosine = Math.cos(angle);
  const sine = Math.sin(angle);

  return [x * cosine - y * sine, x * sine + y * cosine];
}

export function worldPoints({ item }: { item: Item }): Pair[] {
  const [cx, cy] = center({ item });

  const result: Pair[] = [];

  for (const [x, y] of item.points!) {
    const [dx, dy] = rotate({ angle: item.angle || NO_ROTATION, x: x - cx, y: y - cy });

    result.push([item.x + cx + dx, item.y + cy + dy]);
  }

  return result;
}

export function withPoints({ item, absolute }: { item: Item; absolute: Pair[] }): Item {
  const [[x, y]] = absolute;
  let left = x;
  let right = x;
  let top = y;
  let bottom = y;
  const points: Pair[] = [];

  for (const [px, py] of absolute) {
    left = Math.min(left, px);
    right = Math.max(right, px);
    top = Math.min(top, py);
    bottom = Math.max(bottom, py);

    points.push([px - x, py - y]);
  }

  return { ...item, angle: NO_ROTATION, height: bottom - top, points, width: right - left, x, y };
}

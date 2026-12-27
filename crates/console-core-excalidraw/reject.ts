export function reject<T>(items: readonly T[], discard: (item: T) => boolean): T[] {
  const kept = [];
  for (const item of items) {
    if (!discard(item)) kept.push(item);
  }
  return kept;
}

import * as Option from "effect/Option"

export const when = (condition: boolean): Option.Option<void> =>
  condition ? Option.some(undefined) : Option.none()

export const rejectSome = <A>(discard: (item: A) => boolean) =>
  Option.flatMap((item: A) => discard(item) ? Option.none() : Option.some(item))

export function reject<A>(items: readonly A[], discard: (item: A) => boolean): A[] {
  const kept: A[] = []
  for (const item of items) {
    if (!discard(item)) kept.push(item)
  }
  return kept
}

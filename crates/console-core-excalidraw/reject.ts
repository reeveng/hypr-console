import { partition } from "effect/Array";
import { fromPredicate } from "effect/Filter";
import { flow, constant } from "effect/Function";
import { match } from "effect/Boolean";
import { withInput } from "./inputs.ts";
import type { Item } from "./types.ts";

type Decision = "keep" | "discard";

export function decision({ when }: { when: boolean }): Decision {
  return match(when, { onFalse: constant("keep"), onTrue: constant("discard") });
}

function isDiscard(value: Decision): value is Discard {
  return value === "discard";
}

type Discard = "discard";

export function reject<Value>({
  items,
  discard,
}: {
  items: readonly Value[];
  discard: ({ item }: { item: Value }) => Decision;
}): Value[] {
  const predicate = flow(withInput({ key: "item", run: discard }), isDiscard);
  const [, kept] = partition(items, fromPredicate(predicate));

  return kept;
}

export function differentType({ type }: { type: string }) {
  return excludeOtherTypes.bind({ type });
}

function excludeOtherTypes(this: { type: string }, { item }: { item: Item }) {
  return decision({ when: item.type !== this.type });
}

export function locked({ item }: { item: Item }) {
  return decision({ when: item.locked });
}

export function deleted({ item }: { item: Item }) {
  return decision({ when: item.isDeleted });
}

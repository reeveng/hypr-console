import { match } from "effect/Boolean";
import { constVoid, flow, type FunctionN } from "effect/Function";
import { getOrUndefined, none } from "effect/Option";
import { singleton } from "effect/Record";

/** Adapt a positional callback from an external API to a named argument. */
export function withInput<Key extends string, Input, Output>({
  key,
  run,
}: {
  key: Key;
  run: ({ ...fields }: Record<Key, Input>) => Output;
}): FunctionN<[Input], Output> {
  const receiver = getOrUndefined(none<unknown>());

  return flow((singleton<Key, Input>).bind(receiver, key), run);
}

function raise(this: { message: string }): never {
  throw new Error(this.message);
}

export function ensure({ condition, message }: { condition: boolean; message: string }) {
  match(condition, { onFalse: raise.bind({ message }), onTrue: constVoid });
}

export function perform({ condition, run }: { condition: boolean; run: () => unknown }) {
  match(condition, { onFalse: constVoid, onTrue: run });
}

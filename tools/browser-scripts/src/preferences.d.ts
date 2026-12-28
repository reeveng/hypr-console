import type { FunctionN } from "effect/Function";

declare global {
  var user_pref: FunctionN<[key: string, value: string | number | boolean], void>;
}

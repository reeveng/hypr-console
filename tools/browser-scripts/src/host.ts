/** The browser evaluates these scripts independently, sometimes more than once in the same window. */
import type { FunctionN } from "effect/Function";

export type Zoom = { readonly value: string; readonly priority: string };
export const PAD_INSTALLED = "__consolePad";
type PageBindings = { readonly [PAD_INSTALLED]?: true; readonly consolePageZoom?: Zoom };
type Binding =
  | { readonly [PAD_INSTALLED]: true }
  | { readonly consolePageZoom: Zoom | undefined }
  | { readonly around: new () => { getAPI: () => { around: object } } };

export type Page = Window &
  PageBindings & {
    readonly find?: FunctionN<
      [query: string, matchCase: boolean, backwards: boolean, wrap: boolean],
      boolean
    >;
  };

export const page: Page = globalThis.self;

export function publish({ ...binding }: Binding) {
  // Subsequent script evaluations and LibreWolf's experiment loader read these bindings from the host.
  // oxlint-disable-next-line orbit/no-property-mutation
  Object.assign(globalThis, binding);
}

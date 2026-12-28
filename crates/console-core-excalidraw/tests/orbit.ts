import { untupled } from "effect/Function";
import { compareDrawing, type Page } from "./orbit.test.ts";

type Comparison = [page: Page, assets: string, wasm: string];
const PAGE_ARGUMENT = 0;
const ASSETS_ARGUMENT = 1;
const WASM_ARGUMENT = 2;

function runComparison({
  [PAGE_ARGUMENT]: page,
  [ASSETS_ARGUMENT]: assets,
  [WASM_ARGUMENT]: wasm,
}: Comparison) {
  return compareDrawing({ assets, page, wasm });
}

export const compare = untupled(runComparison);

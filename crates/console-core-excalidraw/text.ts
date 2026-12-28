import { match } from "effect/Boolean";
import { constant, constUndefined } from "effect/Function";
import { value, when, exhaustive } from "effect/Match";
import { isUnknown, isString } from "effect/Predicate";
import { applyPaint } from "./painting.ts";
import { HALF } from "./geometry.ts";
import type { Item, Typography } from "./types.ts";

const CASCADIA = 3;
const COMIC_SHANNS = 8;

export const DEFAULT_FONT_SIZE = 20;
export const DEFAULT_LINE_HEIGHT = 1.25;
const EXCALIFONT = 5;
const HELVETICA = 2;
const LIBERATION_SANS = 9;
const LILITA_ONE = 7;
const MIN_WIDTH = 1;
const NUNITO = 6;
const UNIT_ZOOM = 1;

export const VIRGIL = 1;

export const families = new Map([
  [
    EXCALIFONT,
    [
      "Excalifont",
      "cursive",
      "Excalifont/Excalifont-Regular-a88b72a24fb54c9f94e3b5fdaa7481c9.woff2",
    ],
  ],
  [VIRGIL, ["Virgil", "cursive", "Virgil/Virgil-Regular.woff2"]],
  [HELVETICA, ["Helvetica", "sans-serif"]],
  [CASCADIA, ["Cascadia", "monospace", "Cascadia/CascadiaCode-Regular.woff2"]],
  [
    NUNITO,
    [
      "Nunito",
      "sans-serif",
      "Nunito/Nunito-Regular-XRXI3I6Li01BKofiOc5wtlZ2di8HDIkhdTQ3j6zbXWjgeg.woff2",
    ],
  ],
  [
    LILITA_ONE,
    ["Lilita One", "sans-serif", "Lilita/Lilita-Regular-i7dPIFZ9Zz-WBtRtedDbYEF8RXi4EwQ.woff2"],
  ],
  [
    COMIC_SHANNS,
    [
      "Comic Shanns",
      "monospace",
      "ComicShanns/ComicShanns-Regular-279a7b317d12eb88de06167bd672b4b4.woff2",
    ],
  ],
  [LIBERATION_SANS, ["Liberation Sans", "sans-serif", "Liberation/LiberationSans-Regular.woff2"]],
]);

declare global {
  var EXCALIDRAW_ASSET_PATH: string | undefined;
}
const loading = new Map<string, Promise<void>>();

async function registerFont({ face }: { face: FontFace }) {
  document.fonts.add(face);

  try {
    await face.load();
  } catch {
    document.fonts.delete(face);
  }
}

function cachedFont({ name, url }: { name: string; url: URL }) {
  const face = new FontFace(name, `url("${url.href}")`);
  const ready = registerFont({ face });

  loading.set(url.href, ready);

  return ready;
}

function localFont({ name, base, file }: { name: string; file: string; base: string }) {
  const url = new URL(`fonts/${file}`, new URL(base, document.baseURI));

  return match(url.origin === location.origin, {
    onFalse: constUndefined,
    onTrue: readFont.bind({ name, url }),
  });
}

function readFont(this: { name: string; url: URL }) {
  return loading.get(this.url.href) ?? cachedFont(this);
}

/** Load fonts only from the host, leaving the drawing usable when fonts are unavailable. */
export function loadFont({ id = VIRGIL }: { id?: number } = {}) {
  const base = globalThis.EXCALIDRAW_ASSET_PATH;
  const [name, , file] = families.get(id) ?? [];

  return value({
    base,
    file,
    name,
    supported: Boolean(base) && Boolean(file) && typeof FontFace !== "undefined",
  }).pipe(
    when({ base: isString, file: isString, name: isString, supported: true }, localFont),
    when(isUnknown, constUndefined),
    exhaustive,
  );
}

export function font({ item, zoom = UNIT_ZOOM }: { item: Partial<Typography>; zoom?: number }) {
  const [name, fallback] = families.get(item.fontFamily ?? VIRGIL) ?? families.get(VIRGIL)!;

  return `${(item.fontSize ?? DEFAULT_FONT_SIZE) * zoom}px "${name}", ${fallback}`;
}

export function measure({
  ctx,
  shape,
  box,
}: {
  ctx: CanvasRenderingContext2D;
  shape: Item;
  box?: Item;
}) {
  const lines = (shape.text ?? "").split("\n");

  applyPaint({ ctx, paint: { font: font({ item: shape }) } });
  let width = MIN_WIDTH;

  for (const line of lines) {
    width = Math.max(width, ctx.measureText(line).width);
  }

  const height =
    lines.length *
    (shape.fontSize ?? DEFAULT_FONT_SIZE) *
    (shape.lineHeight ?? DEFAULT_LINE_HEIGHT);
  const item = { ...shape, height, width };

  return value({ box, item }).pipe(
    when({ box: { isDeleted: false } }, centerText),
    when(isUnknown, constant(item)),
    exhaustive,
  );
}

function centerText({ item, box }: { item: Item; box: Item }) {
  return {
    ...item,
    containerId: box.id,
    verticalAlign: "middle",
    x: box.x + (box.width - item.width) * HALF,
    y: box.y + (box.height - item.height) * HALF,
  };
}

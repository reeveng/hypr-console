import type { Item, Typography } from "./types.ts";
// Hosts can serve the same fonts as their existing drawings. Never fetch
// external assets or require a font download to open a drawing.
export const families = new Map([
  [
    5,
    [
      "Excalifont",
      "cursive",
      "Excalifont/Excalifont-Regular-a88b72a24fb54c9f94e3b5fdaa7481c9.woff2",
    ],
  ],
  [1, ["Virgil", "cursive", "Virgil/Virgil-Regular.woff2"]],
  [2, ["Helvetica", "sans-serif"]],
  [3, ["Cascadia", "monospace", "Cascadia/CascadiaCode-Regular.woff2"]],
  [
    6,
    [
      "Nunito",
      "sans-serif",
      "Nunito/Nunito-Regular-XRXI3I6Li01BKofiOc5wtlZ2di8HDIkhdTQ3j6zbXWjgeg.woff2",
    ],
  ],
  [7, ["Lilita One", "sans-serif", "Lilita/Lilita-Regular-i7dPIFZ9Zz-WBtRtedDbYEF8RXi4EwQ.woff2"]],
  [
    8,
    [
      "Comic Shanns",
      "monospace",
      "ComicShanns/ComicShanns-Regular-279a7b317d12eb88de06167bd672b4b4.woff2",
    ],
  ],
  [9, ["Liberation Sans", "sans-serif", "Liberation/LiberationSans-Regular.woff2"]],
]);

declare global { interface Window { EXCALIDRAW_ASSET_PATH?: string } }
const loading = new Map<string, Promise<FontFace | boolean>>();
export function loadFont(id = 1) {
  const base = window.EXCALIDRAW_ASSET_PATH;
  const [name, , file] = families.get(id) ?? [];
  if (!file || !base || typeof FontFace === "undefined") return;
  const url = new URL("fonts/" + file, new URL(base, document.baseURI));
  if (url.origin !== location.origin) return;
  if (!loading.has(url.href)) {
    const face = new FontFace(name, 'url("' + url.href + '")');
    document.fonts.add(face);
    loading.set(
      url.href,
      face.load().catch(() => document.fonts.delete(face)),
    );
  }
  return loading.get(url.href);
}

export function font(item: Partial<Typography>, zoom = 1) {
  const [name, fallback] = families.get(item.fontFamily ?? 1) ?? families.get(1)!;
  return (item.fontSize || 20) * zoom + 'px "' + name + '", ' + fallback;
}

export function measure(ctx: CanvasRenderingContext2D, shape: Item, box?: Item) {
  const lines = (shape.text ?? "").split("\n");
  ctx.font = font(shape);
  const width = lines.reduce((w, line) => Math.max(w, ctx.measureText(line).width), 1);
  const height = lines.length * (shape.fontSize || 20) * (shape.lineHeight ?? 1.25);
  const item = { ...shape, width, height };
  if (box && !box.isDeleted) {
    item.containerId = box.id;
    item.verticalAlign = "middle";
    item.x = box.x + (box.width - width) / 2;
    item.y = box.y + (box.height - height) / 2;
  }
  return item;
}

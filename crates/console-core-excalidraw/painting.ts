type Paint = Partial<
  CanvasFillStrokeStyles & CanvasTextDrawingStyles & CanvasPathDrawingStyles & CanvasCompositing
>;

type Field = HTMLInputElement | HTMLTextAreaElement | HTMLSelectElement;
type BrowserUpdate =
  | { target: CanvasRenderingContext2D; properties: Paint }
  | { target: Field; properties: { value: string } }
  | { target: DOMStringMap; properties: { action: string } };

function updateBrowser({ target, properties }: BrowserUpdate) {
  // Canvas and form controls require setters on live browser objects. Copies have no visible effect.
  // oxlint-disable-next-line orbit/no-property-mutation
  Object.assign(target, properties);
}

export function applyPaint({ ctx, paint }: { ctx: CanvasRenderingContext2D; paint: Paint }) {
  updateBrowser({ properties: paint, target: ctx });
}

export function setValue({ field, value }: { field: Field; value: string }) {
  updateBrowser({ properties: { value }, target: field });
}

export function setAction({ button, name }: { button: HTMLButtonElement; name: string }) {
  updateBrowser({ properties: { action: name }, target: button.dataset });
}

export function resizeCanvas({
  canvas,
  width,
  height,
}: {
  canvas: HTMLCanvasElement;
  width: number;
  height: number;
}) {
  canvas.setAttribute("width", String(width));
  canvas.setAttribute("height", String(height));
}

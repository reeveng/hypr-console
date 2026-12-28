/** The browser owns presentation, storage callbacks and input. Geometry for newly drawn shapes comes from the same transactional editor as Notes. */
import { Class } from "effect/Data";
import { make, get, set } from "effect/MutableRef";
import { type, when, exhaustive } from "effect/Match";
import { getOrElse, liftPredicate, fromNullishOr, match as matchOption } from "effect/Option";
import { match } from "effect/Boolean";
import { flow, constant, constNull, constVoid, constUndefined } from "effect/Function";
import { withInput } from "./inputs.ts";
import { applyPaint, resizeCanvas, setValue, setAction } from "./painting.ts";
import {
  isObject,
  isString,
  isNotUndefined,
  isNullish,
  isUnknown,
  isError,
} from "effect/Predicate";
import { HALF, UNIT_SCALE, NO_ROTATION, ORIGIN, FULL_TURN } from "./geometry.ts";
import type {
  Drawing,
  Binding,
  LayerDirection,
  Tagged,
  HistoryDirection,
  Endpoints,
  Gestures,
  Handle,
  Item,
  MountOptions,
  Pair,
  Path,
  Person,
  Picture,
  Point,
  Pointer,
  Selection,
  Style,
  Typography,
} from "./types.ts";
import { decision, deleted, differentType, locked, reject } from "./reject.ts";
import { VIRGIL, font, loadFont, measure, families } from "./text.ts";

import { paintSelection, handleAt, transform, aligned, relatedSelection } from "./selection.ts";
import { bindArrow, containers, editVertex, link, connected } from "./links.ts";
import { gestures } from "./gestures.ts";
import { timestamp, unsupported, Scene, element, identity, nonce, drawable } from "./scene.ts";
import { DASHED, DOTTED, FULL_OPACITY, bounds, head, hit, paint, picture } from "./canvas.ts";
import { convertDiagram } from "./diagram.ts";
import { drawing, embed, isPicture, parseJson, readSketch } from "./sketch.ts";

const AFTER_FIRST = 1;
const CLEAR_LABEL = 14;
const CANCEL_LABEL = 17;
const CONTAINER_TOLERANCE = 8;
const DEFAULT_STROKE = 1;
const DUPLICATE_OFFSET = 20;
const EMPTY = 0;
const FIRST = 0;
const FIT_OFFSET = 25;
const HAND_LABEL = 1;
const HELP_LABEL = 16;
const HIT_TOLERANCE = 5;
const HORIZONTAL_INSET = 60;
const IMAGE_LABEL = 13;
const INSERT_X = 40;
const INSERT_Y = 80;
const LARGE_NUDGE = 10;
const LASER_RADIUS = 5;
const LAST = -1;
const MAX_FONT_SIZE = 512;
const MAX_IMAGE_SIDE = 600;
const MAX_STROKE_WIDTH = 20;
const MAX_ZOOM = 30;
const MIDDLE_BUTTON = 1;
const MIN_ARROW_POINTS = 2;
const MIN_SIZE = 1;
const MIN_ZOOM = 0.01;
const NO_MOVEMENT = 0;
const NUDGE = 1;
const OUTLINE_WIDTH = 1;
const PINCH_CONTACTS = 2;
const POINTER_FONT_SIZE = 13;
const POINTER_LABEL_OFFSET = 8;
const POINTER_RADIUS = 4;
const PRESSED_RADIUS = 7;
const REDO_LABEL = 12;
const ROTATION_STEPS = 12;
const SEARCH_LABEL = 15;
const SECONDARY_BUTTON = 2;
const SINGLE = 1;
const UNDO_LABEL = 11;
const VERTICAL_INSET = 110;
const WHEEL_SENSITIVITY = 300;
const ZOOM_STEP = 1.2;

export function read({ sketch }: { sketch: Blob }) {
  return readSketch({ sketch });
}

export function fromDiagram({
  source,
  wasm,
  signal = new AbortController().signal,
}: {
  source: string;
  wasm?: BufferSource;
  signal?: AbortSignal;
}) {
  return convertDiagram({ signal, source, wasm });
}

type Interaction = { preview?: Item[]; original?: Item[]; id?: number } & (
  | Tagged<{
      idle: unknown;
      pinch: { cx: number; cy: number; distance: number };
      laser: { id: number };
      pan: { id: number } & Point;
      erase: { id: number; preview: Item[] };
      draw: { id: number; at: Point; tool: string; style: Style; path?: Path };
      move: { id: number; at: Point; original: Item[] };
      marquee: { id: number; at: Point; end: Point };
    }>
  | (Handle & Selection & { id: number })
);

const keys = new Map([
  ["v", "select"],
  ["h", "hand"],
  ["r", "rectangle"],
  ["d", "diamond"],
  ["o", "ellipse"],
  ["a", "arrow"],
  ["l", "line"],
  ["p", "pen"],
  ["t", "text"],
  ["f", "frame"],
  ["e", "erase"],
  ["k", "laser"],
]);
const tools = [...keys.values()];
const labels: Record<string, string> = {
  de: "Auswahl Hand Rechteck Raute Ellipse Pfeil Linie Stift Text Rahmen Radierer Rückgängig Wiederholen Bild Leeren Suche Hilfe Abbrechen",
  en: "Select Hand Rectangle Diamond Ellipse Arrow Line Pen Text Frame Eraser Undo Redo Image Clear Search Help Cancel",
  fr: "Sélection Main Rectangle Losange Ellipse Flèche Ligne Crayon Texte Cadre Gomme Annuler Rétablir Image Effacer Rechercher Aide Annuler",
  nl: "Selecteren Hand Rechthoek Ruit Ellips Pijl Lijn Pen Tekst Kader Gum Ongedaan Opnieuw Afbeelding Wissen Zoeken Hulp Annuleren",
};

function add<Key extends keyof HTMLElementTagNameMap>({
  tag,
  parent,
  css,
}: {
  tag: Key;
  parent: HTMLElement;
  css: string;
}) {
  const node = document.createElement(tag);

  node.setAttribute("style", css);
  parent.append(node);

  return node;
}

export function mount({ ...options }: MountOptions) {
  const events = new AbortController();
  const { signal } = events;
  const root = document.createElement("section");

  root.setAttribute(
    "style",
    "position:relative;width:100%;height:100%;overflow:hidden;isolation:isolate;font:14px system-ui",
  );
  options.element.append(root);

  const unmount = closeSurface.bind(globalThis, { events, root });

  void initialize({ options, root, signal, unmount });

  return unmount;
}

type Surface = {
  options: MountOptions;
  root: HTMLElement;
  signal: AbortSignal;
  unmount: () => void;
};

function closeSurface({ events, root }: { events: AbortController; root: HTMLElement }) {
  events.abort();
  root.remove();
}

type Host = Surface & { editor: Gestures };
type View = {
  panel: HTMLElement;
  space: SpaceKey;
  tool: string;
  state: Interaction;
  selected: Set<string>;
  laser: Point | null;
  people: Person[];
  background: string;
  zoom: number;
  x: number;
  y: number;
  theme: string;
  editing: HTMLTextAreaElement | null;
  typography: Typography;
  endpoints: Endpoints;
  style: Style;
};
type SpaceKey = "up" | "down";
type Kind<Key extends Interaction["kind"]> = Extract<Interaction, { kind: Key }>;
type EventInput<Key extends keyof HTMLElementEventMap> = { inputEvent: HTMLElementEventMap[Key] };
type Drag<State> = PointerMoveInput & { position: Point; state: State };
type PointerMoveInput = EventInput<"pointermove">;
type KeyDownInput = EventInput<"keydown">;
type PointerDownInput = EventInput<"pointerdown">;
type DrawGesture = Kind<"draw">;
type PinchGesture = Kind<"pinch">;
type PanGesture = Kind<"pan">;
type EraseGesture = Kind<"erase">;
type MarqueeGesture = Kind<"marquee">;
type MoveGesture = Kind<"move">;
type VertexGesture = Kind<"vertex" | "bend">;
type TransformGesture = Kind<"rotate" | "resize">;
type PointerUpInput = EventInput<"pointerup">;
type PointerCancelInput = EventInput<"pointercancel">;
type KeyUpInput = EventInput<"keyup">;
type LostPointerCaptureInput = EventInput<"lostpointercapture">;
type DoubleClickInput = EventInput<"dblclick">;
type WheelInput = EventInput<"wheel">;
type DropInput = EventInput<"drop">;
type CopyInput = EventInput<"copy">;
type PasteInput = EventInput<"paste">;
type DragOverInput = EventInput<"dragover">;
type Pressed = { at: Point; id: number; inputEvent: PointerEvent };
type Label = { at: Point; old?: Item | null; container?: Item | null };
type TextEdit = Label & { textArea: HTMLTextAreaElement };
type Shortcut = Pick<KeyboardEvent, "code" | "key" | "shiftKey"> & {
  mod: boolean;
  mode: MountOptions["mode"];
};
type Pattern = "strokeStyle" | "fillStyle";

function asError({ error }: { error: unknown }) {
  return getOrElse(liftPredicate(error, isError), makeError.bind(globalThis, { error }));
}

function makeError({ error }: { error: unknown }) {
  return new Error(String(error));
}

function failed({
  options,
  root,
  error,
}: {
  options: MountOptions;
  root: HTMLElement;
  error: Error;
}) {
  root.replaceChildren(error.message);
  const { failed: notify } = options;
  const report = notify ?? constVoid;

  report.call(options, error);
}

async function initialize({ options, root, signal, unmount }: Surface) {
  try {
    const editor = await gestures({ signal, wasm: options.wasm });

    match(signal.aborted, {
      onFalse: start.bind(globalThis, { editor, options, root, signal, unmount }),
      onTrue: constVoid,
    });
  } catch (error) {
    match(signal.aborted, {
      onFalse: failed.bind(globalThis, { error: asError({ error }), options, root }),
      onTrue: constVoid,
    });
  }
}

function prepare({ options, root, editor, signal, unmount }: Host) {
  const writer = options.mode === "drawing";
  const scene = new Scene({ elements: options.elements, mode: options.mode });
  const files = new Map<string, Picture>();
  const images = new Map<string, HTMLImageElement>();
  const labelsHere = (
    labels[(options.language ?? "en").split("-")[FIRST] ?? "en"] ?? labels.en
  ).split(" ");
  const controls = new Map<string, HTMLButtonElement>();

  const canvas = add({
    css: "position:absolute;inset:0;width:100%;height:100%;touch-action:none;outline:none",
    parent: root,
    tag: "canvas",
  });

  canvas.setAttribute("tabindex", "0");
  canvas.classList.add("interactive");
  canvas.setAttribute("aria-label", "Drawing");
  const ctx = canvas.getContext("2d")!;

  const overlay = add({
    css: "position:absolute;inset:0;width:100%;height:100%;pointer-events:none",
    parent: root,
    tag: "canvas",
  });

  overlay.setAttribute("aria-hidden", "true");
  const ui = overlay.getContext("2d")!;
  const chrome = "background:var(--panel,Canvas);color:var(--text,CanvasText)";
  const warning = add({
    css: `position:absolute;bottom:10px;right:10px;${chrome}`,
    parent: root,
    tag: "output",
  });
  const strip = `position:absolute;display:flex;align-items:center;gap:4px;padding:5px;border:1px solid var(--edge,ButtonBorder);border-radius:10px;overflow-x:auto;${
    chrome
  }`;
  const bar = add({
    css: `${strip};top:10px;left:50%;transform:translateX(-50%);width:max-content;max-width:95%`,
    parent: root,
    tag: "div",
  });

  bar.setAttribute("role", "toolbar");
  const properties = add({
    css: `${strip};bottom:62px;left:10px;max-width:92%;display:none`,
    parent: root,
    tag: "div",
  });
  const navigation = add({
    css: `${strip};bottom:10px;left:10px;max-width:92%`,
    parent: root,
    tag: "div",
  });
  const panel = bar;
  const space: SpaceKey = "up";
  const touches = new Map<number, Point>();
  const popup = add({
    css: `display:none;position:absolute;top:62px;left:10px;padding:10px;border-radius:6px;max-width:90%;${
      chrome
    }`,
    parent: root,
    tag: "div",
  });
  const tool = match(writer, { onFalse: constant("hand"), onTrue: constant("select") });
  const state: Interaction = { kind: "idle" };
  const selected = new Set<string>();
  const laser: Point | null = constNull();
  const people: Person[] = [];
  const background = "#ffffff";
  const zoom = 1;
  const x = 0;
  const y = 0;
  const { theme } = options;
  const editing: HTMLTextAreaElement | null = constNull();
  const typography: Typography = { fontFamily: 5, fontSize: 20, textAlign: "left" };
  const requested = new Set<number>();

  const endpoints: Endpoints = { endArrowhead: "arrow", startArrowhead: constNull() };
  const endpointFields = new Map<keyof Endpoints, HTMLSelectElement>();
  const style = {
    backgroundColor: "transparent",
    fillStyle: "solid",
    opacity: 100,
    strokeColor: "#1e1e1e",
    strokeStyle: "solid",
    strokeWidth: 2,
  };

  const view = make<View>({
    background,
    editing,
    endpoints,
    laser,
    panel,
    people,
    selected,
    space,
    state,
    style,
    theme,
    tool,
    typography,
    x,
    y,
    zoom,
  });

  return {
    canvas,
    controls,
    ctx,
    editor,
    endpointFields,
    files,
    images,
    labelsHere,
    navigation,
    options,
    overlay,
    popup,
    properties,
    requested,
    root,
    scene,
    signal,
    touches,
    ui,
    unmount,
    view,
    warning,
    writer,
  };
}

const alignments = ["left", "center", "right"] as const;
const cursors = new Map([
  ["hand", "grab"],
  ["select", "default"],
]);

type Context = CanvasRenderingContext2D;

const paintInteraction = type<{ ctx: Context; state: Interaction; ui: Context }>().pipe(
  when({ state: { kind: "marquee" } }, paintMarquee),
  when({ state: { kind: "draw" } }, paintDraw),
  when(isUnknown, constVoid),
  exhaustive,
);

class DrawingSurface extends Class<{ host: ReturnType<typeof prepare> }> {
  get #view() {
    return get(this.host.view);
  }

  #update({ ...changes }: Partial<View>) {
    set(this.host.view, { ...this.#view, ...changes });
  }

  #on<Key extends keyof HTMLElementEventMap>({
    target: eventTarget,
    key,
    fn,
  }: {
    target: HTMLElement;
    key: Key;
    fn: ({ inputEvent }: { inputEvent: HTMLElementEventMap[Key] }) => void;
  }) {
    eventTarget.addEventListener(key, withInput({ key: "inputEvent", run: fn }), {
      signal: this.host.signal,
    });
  }

  #request({ id = VIRGIL }: { id?: number } = {}) {
    match(this.host.requested.has(id), {
      onFalse: this.#requestFont.bind(this, { id }),
      onTrue: constVoid,
    });
  }

  #requestFont({ id }: { id: number }) {
    this.host.requested.add(id);
    void this.#waitForFont({ id });
  }

  async #waitForFont({ id }: { id: number }) {
    try {
      const ready = loadFont({ id });

      await ready;
      match(Boolean(ready) && !this.host.signal.aborted, {
        onFalse: constVoid,
        onTrue: this.#render.bind(this),
      });
    } catch (error) {
      this.#reportError({ error });
    }
  }

  #point({ inputEvent }: { inputEvent: MouseEvent }) {
    const { x, y, zoom } = this.#view;
    const rect = this.host.canvas.getBoundingClientRect();

    return {
      x: Math.round((inputEvent.clientX - rect.left - x) / zoom),
      y: Math.round((inputEvent.clientY - rect.top - y) / zoom),
    };
  }

  #chosen() {
    const { selected } = this.#view;

    return reject({ discard: uneditable.bind({ selected }), items: this.host.scene.visible });
  }

  #target({ position, container = false }: { position: Point; container?: boolean }) {
    const { scene, ctx } = this.host;
    const tolerance = match(container, {
      onFalse: constant(HIT_TOLERANCE),
      onTrue: constant(CONTAINER_TOLERANCE),
    });

    return scene.visible.findLast(
      underPointer.bind({
        container,
        ctx,
        margin: tolerance / this.#view.zoom,
        position,
      }),
    );
  }

  #changed({ patch }: { patch: Partial<Item> }) {
    this.host.scene.commit({ elements: this.#chosen().map(applyPatch.bind({ patch })) });
    this.#render();
  }

  #fit({ items = this.host.scene.visible }: { items?: Item[] } = {}) {
    const { canvas } = this.host;
    const box = bounds({
      items: reject({
        discard: unsupported,
        items,
      }),
    });

    const zoom = Math.min(
      UNIT_SCALE,
      Math.max(
        MIN_ZOOM,
        Math.min(
          (canvas.clientWidth - HORIZONTAL_INSET) / box.width,
          (canvas.clientHeight - VERTICAL_INSET) / box.height,
        ),
      ),
    );
    const x = canvas.clientWidth * HALF - (box.x + box.width * HALF) * zoom;
    const y = canvas.clientHeight * HALF + FIT_OFFSET - (box.y + box.height * HALF) * zoom;

    this.#update({ x, y, zoom });
    this.#render();
  }

  #magnify({
    factor,
    cx = this.host.canvas.clientWidth * HALF,
    cy = this.host.canvas.clientHeight * HALF,
  }: {
    factor: number;
    cx?: number;
    cy?: number;
  }) {
    const { x, y, zoom } = this.#view;
    const next = Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, zoom * factor));

    this.#update({
      x: cx - ((cx - x) * next) / zoom,
      y: cy - ((cy - y) * next) / zoom,
      zoom: next,
    });
    this.#render();
  }

  #spotlight({ position, color }: { position: Point; color: string }) {
    const { ui } = this.host;
    const { zoom } = this.#view;

    applyPaint({ ctx: ui, paint: { fillStyle: color } });
    ui.beginPath();
    ui.arc(position.x, position.y, LASER_RADIUS / zoom, ORIGIN, FULL_TURN);
    ui.fill();
  }

  #resize({ height, width }: { height: number; width: number }) {
    const { canvas, overlay } = this.host;

    for (const layer of [canvas, overlay]) {
      resizeCanvas({ canvas: layer, height, width });
    }
  }

  #render() {
    const { canvas, ctx, images, scene, warning } = this.host;
    const { background, state, x, y, zoom } = this.#view;
    const ratio = globalThis.devicePixelRatio || UNIT_SCALE;
    const width = Math.round(canvas.clientWidth * ratio);
    const height = Math.round(canvas.clientHeight * ratio);

    match(canvas.width !== width || canvas.height !== height, {
      onFalse: constVoid,
      onTrue: this.#resize.bind(this, { height, width }),
    });
    ctx.resetTransform();
    applyPaint({ ctx, paint: { fillStyle: background } });
    ctx.fillRect(ORIGIN, ORIGIN, width, height);
    ctx.scale(ratio, ratio);
    ctx.translate(x, y);
    ctx.scale(zoom, zoom);
    const current = reject({ discard: unsupported, items: scene.visible });
    const changes = state.preview ?? [];
    const updated = match(changes.length > EMPTY, {
      onFalse: constant([]),
      onTrue: connected.bind(globalThis, { changes, current }),
    });
    const preview = new Map(updated.map(indexItem));
    const items = reject({ discard: deleted, items: current.map(previewItem.bind(preview)) });

    warning.replaceChildren(
      match(scene.visible.some(hiddenElement), {
        onFalse: constant(""),
        onTrue: constant("Unsupported elements preserved but hidden"),
      }),
    );

    for (const item of items) {
      match(item.type === "text", {
        onFalse: constVoid,
        onTrue: this.#request.bind(this, { id: item.fontFamily }),
      });
    }

    paint({ ctx, images, items });
    this.#overlay({ height, items, width });
  }

  #overlay({ height, items, width }: { height: number; items: Item[]; width: number }) {
    const { canvas, controls, ctx, root, ui } = this.host;
    const { laser, people, selected, state, theme, tool, zoom } = this.#view;

    this.#refreshEndpoints({ items });
    root.style.setProperty("color-scheme", theme);
    const css = getComputedStyle(root);
    const accent = css.getPropertyValue("--pink").trim() || "Highlight";
    const ink = css.getPropertyValue("--night").trim() || "HighlightText";
    const laserColor = css.getPropertyValue("--coral").trim() || accent;

    ui.resetTransform();
    ui.clearRect(ORIGIN, ORIGIN, width, height);
    ui.setTransform(ctx.getTransform());
    applyPaint({ ctx: ui, paint: { lineWidth: OUTLINE_WIDTH / zoom, strokeStyle: accent } });
    paintSelection({
      ctx: ui,
      ink,
      items: reject({
        discard: unselected.bind({ selected }),
        items,
      }),
      zoom,
    });

    paintInteraction({ ctx, state, ui });
    match(Boolean(laser), {
      onFalse: constVoid,
      onTrue: this.#spotlight.bind(this, { color: laserColor, position: laser! }),
    });

    for (const { pointer: cursor, name } of people) {
      match(cursor.tool === "laser", {
        onFalse: paintCursor.bind(globalThis, { accent, cursor, name, ui, zoom }),
        onTrue: this.#spotlight.bind(this, { color: laserColor, position: cursor }),
      });
    }

    canvas.style.setProperty(
      "filter",
      match(theme === "dark", {
        onFalse: constant(""),
        onTrue: constant("invert(93%) hue-rotate(180deg)"),
      }),
    );

    for (const [name, control] of controls) {
      control.setAttribute("aria-pressed", String(name === tool));
      control.style.setProperty(
        "background",
        match(name === tool, {
          onFalse: constant("transparent"),
          onTrue: constant("var(--pink,Highlight)"),
        }),
      );
      control.style.setProperty(
        "color",
        match(name === tool, {
          onFalse: constant("inherit"),
          onTrue: constant("var(--night,HighlightText)"),
        }),
      );
    }
  }

  #refreshEndpoints({ items }: { items: Item[] }) {
    const { endpoints, selected, tool } = this.#view;
    const { endpointFields } = this.host;
    const arrow = items.find(selectedArrow.bind(selected));

    for (const [name, field] of endpointFields) {
      field.toggleAttribute("hidden", !arrow && tool !== "arrow");
      setValue({ field, value: (arrow ?? endpoints)[name] ?? "" });
    }
  }

  #cancel() {
    const { editor } = this.host;

    match(this.#view.state.kind === "draw", {
      onFalse: constVoid,
      onTrue: editor.cancel.bind(editor),
    });
    this.#update({ laser: constNull(), state: { kind: "idle" } });
    this.#render();
  }

  #reportError({ error }: { error: unknown }) {
    match(this.host.signal.aborted, {
      onFalse: this.#showMessage.bind(this, { message: asError({ error }).message }),
      onTrue: constVoid,
    });
  }

  #showMessage({ message }: { message: string }) {
    const { popup } = this.host;

    popup.replaceChildren(message);
    popup.style.setProperty("display", "block");
  }

  #choose({ name }: { name: string }) {
    const { canvas, popup } = this.host;

    this.#cancel();
    this.#update({ tool: name });
    match(name === "text", {
      onFalse: constVoid,
      onTrue: this.#request.bind(this, { id: this.#view.typography.fontFamily }),
    });
    this.#view.selected.clear();
    canvas.style.setProperty("cursor", cursors.get(name) ?? "crosshair");
    popup.style.setProperty("display", "none");
    canvas.focus();
    this.#render();
  }

  #added({ pictures }: { pictures: Picture[] }) {
    for (const file of pictures) {
      match(
        isPicture(file) &&
          /^data:image\/(?:png|jpeg|gif|webp|svg\+xml|avif)[;,]/iu.test(file.dataURL),
        { onFalse: constVoid, onTrue: this.#addImage.bind(this, { file }) },
      );
    }
  }

  #addImage({ file }: { file: Picture }) {
    const { files, images } = this.host;

    files.set(file.id, file);
    const image = new Image();

    this.#on({ fn: this.#render.bind(this), key: "load", target: image });
    image.setAttribute("src", file.dataURL);
    images.set(file.id, image);
  }

  #insert({ file, at }: { file: File | undefined; at: Point }) {
    match(this.host.writer && isNotUndefined(file) && file.type.startsWith("image/"), {
      onFalse: constVoid,
      onTrue: this.#readImage.bind(this, { at, file: file! }),
    });
  }

  #readImage({ at, file }: { at: Point; file: File }) {
    const reader = new FileReader();

    this.#onReader({ at, file, reader });
    reader.readAsDataURL(file);
  }

  #onReader({ at, file, reader }: { at: Point; file: File; reader: FileReader }) {
    const { signal } = this.host;

    reader.addEventListener("load", this.#loaded.bind(this, { at, file, reader }), { signal });
    reader.addEventListener("error", this.#readFailed.bind(this, { reader }), { signal });
  }

  #readFailed({ reader }: { reader: FileReader }) {
    this.#reportError({ error: reader.error ?? new Error("Cannot read image") });
  }

  #loaded({ at, file, reader }: { at: Point; file: File; reader: FileReader }) {
    const url = getOrElse(liftPredicate(reader.result, isString), constant(""));

    match(Boolean(url), {
      onFalse: this.#readFailed.bind(this, { reader }),
      onTrue: this.#loadImage.bind(this, { at, file, url }),
    });
  }

  #loadImage({ at, file, url }: { at: Point; file: File; url: string }) {
    const id = identity();

    this.#added({ pictures: [{ created: timestamp(), dataURL: url, id, mimeType: file.type }] });
    const image = this.host.images.get(id);

    match(isNotUndefined(image), {
      onFalse: constVoid,
      onTrue: this.#decode.bind(this, { at, id, image: image! }),
    });
  }

  #decode({ at, id, image }: { at: Point; id: string; image: HTMLImageElement }) {
    void this.#commitImage({ at, id, image });
  }

  async #commitImage({ at, id, image }: { at: Point; id: string; image: HTMLImageElement }) {
    const { signal, scene } = this.host;

    try {
      await image.decode();

      signal.throwIfAborted();
      const scale = Math.min(
        MIN_SIZE,
        MAX_IMAGE_SIDE / Math.max(image.naturalWidth, image.naturalHeight),
      );

      scene.commit({
        elements: [
          element({
            fields: {
              crop: constNull(),
              fileId: id,
              scale: [UNIT_SCALE, UNIT_SCALE],
              status: "saved",
              strokeColor: "transparent",
            },
            height: image.naturalHeight * scale,
            type: "image",
            width: image.naturalWidth * scale,
            x: at.x,
            y: at.y,
          }),
        ],
      });
      this.#render();
    } catch (error) {
      this.#reportError({ error });
    }
  }

  #label({ ...label }: Label) {
    match(this.host.writer, { onFalse: constVoid, onTrue: this.#editLabel.bind(this, label) });
  }

  #editLabel({ at, old, container }: Label) {
    const { root } = this.host;
    const { typography, zoom, x, y } = this.#view;
    const pos = old ?? at;
    const textArea = add({
      css: "position:absolute;min-width:120px;min-height:44px;resize:both",
      parent: root,
      tag: "textarea",
    });

    this.#update({ editing: textArea });
    textArea.style.setProperty("left", `${pos.x * zoom + x}px`);
    textArea.style.setProperty("top", `${pos.y * zoom + y}px`);
    const item = old ?? typography;

    this.#request({ id: item.fontFamily ?? typography.fontFamily });
    textArea.style.setProperty("font", font({ item, zoom }));
    textArea.style.setProperty("text-align", item.textAlign ?? typography.textAlign);
    const { originalText, text } = old ?? {};

    setValue({ field: textArea, value: originalText ?? text ?? "" });
    const edit = { at, container, old, textArea };

    this.#on({
      fn: this.#finishLabel.bind(this, { edit, save: true }),
      key: "blur",
      target: textArea,
    });
    this.#on({
      fn: flow(editKey.bind(edit), this.#labelKey.bind(this)),
      key: "keydown",
      target: textArea,
    });
    textArea.focus();
    textArea.select();
  }

  #labelKey({ edit, inputEvent }: KeyDownInput & { edit: TextEdit }) {
    const { key, isComposing, shiftKey } = inputEvent;

    match(!isComposing && (key === "Escape" || (key === "Enter" && !shiftKey)), {
      onFalse: constVoid,
      onTrue: this.#stopEditing.bind(this, { edit, inputEvent }),
    });
  }

  #stopEditing({ edit, inputEvent }: { edit: TextEdit; inputEvent: KeyboardEvent }) {
    inputEvent.preventDefault();
    this.#finishLabel({ edit, save: inputEvent.key !== "Escape" });
  }

  #finishLabel({ edit, save }: { edit: TextEdit; save: boolean }) {
    match(this.#view.editing === edit.textArea, {
      onFalse: constVoid,
      onTrue: this.#closeLabel.bind(this, { edit, save }),
    });
  }

  #closeLabel({ edit, save }: { edit: TextEdit; save: boolean }) {
    const { canvas, scene } = this.host;
    const { textArea, old, container } = edit;

    this.#update({ editing: constNull() });
    textArea.remove();
    match(
      save &&
        (!old || scene.get({ id: old.id }) === old) &&
        (!container || scene.get({ id: container.id }) === container),
      { onFalse: constVoid, onTrue: this.#saveLabel.bind(this, edit) },
    );
    canvas.focus();
    this.#render();
  }

  #saveLabel({ at, container, old, textArea }: TextEdit) {
    const { scene } = this.host;
    const { value: text } = textArea;

    match(Boolean(text.trim()), {
      onFalse: removeLabel.bind(globalThis, { old, scene }),
      onTrue: this.#measureLabel.bind(this, { at, container, old, text }),
    });
  }

  #measureLabel({ at, old, container, text }: Label & { text: string }) {
    const { scene, ctx } = this.host;
    const { typography, style } = this.#view;
    const pos = old ?? at;
    const shape =
      old ??
      element({
        fields: {
          ...typography,
          autoResize: true,
          containerId: constNull(),
          lineHeight: 1.25,
          opacity: style.opacity,
          strokeColor: style.strokeColor,
          textAlign: match(Boolean(container), {
            onFalse: constant(typography.textAlign),
            onTrue: constant("center"),
          }),
          verticalAlign: "top",
        },
        height: 1,
        type: "text",
        width: 1,
        x: pos.x,
        y: pos.y,
      });
    const item = measure({
      box: container ?? scene.get({ id: shape.containerId }),
      ctx,
      shape: { ...shape, originalText: text, text },
    });

    const elements = [item];

    matchOption(fromNullishOr(container), {
      onNone: constVoid,
      onSome: withInput({ key: "shape", run: linkLabel.bind({ elements, item }) }),
    });
    scene.commit({ elements });
  }

  #pointer({
    inputEvent,
    button: pressedButton,
  }: {
    inputEvent: PointerEvent;
    button: Pointer["button"];
  }) {
    const { tool } = this.#view;
    const position = this.#point({ inputEvent });

    this.host.options.pointed({
      pointer: {
        ...position,
        button: pressedButton,
        tool: match(tool === "laser", { onFalse: constant("pointer"), onTrue: constant("laser") }),
      },
    });

    return position;
  }

  #touch({ inputEvent }: PointerDownInput) {
    this.host.touches.set(inputEvent.pointerId, { x: inputEvent.clientX, y: inputEvent.clientY });
  }

  #down({ inputEvent }: PointerDownInput) {
    const touch = inputEvent.pointerType === "touch";

    match(touch, { onFalse: constVoid, onTrue: this.#touch.bind(this, { inputEvent }) });
    match(touch && this.host.touches.size > SINGLE, {
      onFalse: this.#press.bind(this, { inputEvent }),
      onTrue: this.#beginPinch.bind(this, { inputEvent }),
    });
  }

  #beginPinch({ inputEvent }: PointerDownInput) {
    inputEvent.preventDefault();
    this.host.canvas.setPointerCapture(inputEvent.pointerId);
    this.#cancel();
    this.#update({ state: { kind: "pinch", ...this.#pinch() } });
  }

  #press({ inputEvent }: PointerDownInput) {
    match(this.#view.state.kind === "idle" && inputEvent.button !== SECONDARY_BUTTON, {
      onFalse: constVoid,
      onTrue: this.#begin.bind(this, { inputEvent }),
    });
  }

  #begin({ inputEvent }: PointerDownInput) {
    const { canvas, writer } = this.host;

    inputEvent.preventDefault();
    canvas.focus();
    canvas.setPointerCapture(inputEvent.pointerId);
    const at = this.#pointer({ button: "down", inputEvent });
    const { pointerId: id } = inputEvent;
    const { tool, space } = this.#view;
    const pan =
      !writer || tool === "hand" || inputEvent.button === MIDDLE_BUTTON || space === "down";

    this.#beginTool({ at, id, inputEvent, pan, tool });
    this.#render();
  }

  readonly #beginTool = type<Pressed & { pan: boolean; tool: string }>().pipe(
    when({ tool: "laser" }, this.#beginLaser.bind(this)),
    when({ pan: true }, this.#beginPan.bind(this)),
    when({ tool: "text" }, this.#beginText.bind(this)),
    when({ tool: "erase" }, this.#beginErase.bind(this)),
    when({ tool: "select" }, this.#beginSelect.bind(this)),
    when(isUnknown, this.#beginDraw.bind(this)),
    exhaustive,
  );

  #beginLaser({ at, id }: Pressed) {
    this.#update({ laser: at, state: { id, kind: "laser" } });
  }

  #beginPan({ id, inputEvent }: Pressed) {
    const { x, y } = this.#view;

    this.#update({
      state: { id, kind: "pan", x: x - inputEvent.clientX, y: y - inputEvent.clientY },
    });
  }

  #beginText({ at }: Pressed) {
    const current = this.#target({ position: at });

    this.#label({
      at,
      old: match(Boolean(current && current.type === "text"), {
        onFalse: constNull,
        onTrue: constant(current),
      }),
    });
  }

  #beginErase({ id, inputEvent }: Pressed) {
    this.#update({ state: { id, kind: "erase", preview: [] } });
    this.#move({ inputEvent });
  }

  #beginSelect({ at, id, inputEvent }: Pressed) {
    const { zoom } = this.#view;
    const touched = this.#target({ position: at });
    const { containerId } = touched ?? {};
    const current = this.host.scene.get({ id: containerId }) ?? touched;
    const handle = handleAt({ at, items: this.#chosen(), zoom });
    const pressed = { at, id, inputEvent };

    match(Boolean(handle), {
      onFalse: this.#selectAt.bind(this, { current, pressed }),
      onTrue: this.#beginTransform.bind(this, { handle: handle!, id }),
    });
  }

  #beginTransform({ handle, id }: { handle: Handle & Selection; id: number }) {
    this.#update({ state: { ...handle, id } });
  }

  #selectAt({ current, pressed }: { current: Item | undefined; pressed: Pressed }) {
    match(isNotUndefined(current), {
      onFalse: this.#marquee.bind(this, pressed),
      onTrue: this.#selectItem.bind(this, { ...pressed, current: current! }),
    });
  }

  #marquee({ at, id, inputEvent }: Pressed) {
    const { selected } = this.#view;

    match(inputEvent.shiftKey, { onFalse: selected.clear.bind(selected), onTrue: constVoid });
    this.#update({ state: { at, end: at, id, kind: "marquee" } });
  }

  #selectItem({ at, id, inputEvent, current }: Pressed & { current: Item }) {
    const { selected } = this.#view;

    match(!selected.has(current.id) && !inputEvent.shiftKey, {
      onFalse: constVoid,
      onTrue: selected.clear.bind(selected),
    });
    const toggle = inputEvent.shiftKey && selected.has(current.id);
    const items = reject({ discard: unsupported, items: this.host.scene.visible });

    for (const key of relatedSelection({ initial: [current.id], items })) {
      match(toggle, {
        onFalse: selected.add.bind(selected, key),
        onTrue: selected.delete.bind(selected, key),
      });
    }

    this.#update({ state: { at, id, kind: "move", original: this.#chosen() } });
  }

  #beginDraw({ at, id }: Pressed) {
    const { tool, endpoints, style } = this.#view;

    this.#update({
      state: {
        at,
        id,
        kind: "draw",
        style: match(tool === "arrow", {
          onFalse: constant({ ...style }),
          onTrue: constant({ ...style, ...endpoints }),
        }),
        tool,
      },
    });
    const fill = Number.parseInt(style.backgroundColor.slice(AFTER_FIRST), 16);

    this.host.editor.start({
      at,
      preview: flow(withId.bind({ id }), this.#preview.bind(this)),
      style: {
        fill: match(style.backgroundColor === "transparent", {
          onFalse: constant(fill),
          onTrue: constNull,
        }),
        stroke: Number.parseInt(style.strokeColor.slice(AFTER_FIRST), 16),
        width: Math.round(style.strokeWidth),
      },
      tool,
    });
  }

  #preview({ id, path }: { id: number; path?: Path }) {
    const { state } = this.#view;

    this.#drawPreview({ id, path, state });
  }

  readonly #drawPreview = type<{ id: number; path?: Path; state: Interaction }>().pipe(
    when({ state: { kind: "draw" } }, this.#checkPreview.bind(this)),
    when(isUnknown, constVoid),
    exhaustive,
  );

  #checkPreview({ id, path, state }: { id: number; path?: Path; state: DrawGesture }) {
    match(id === state.id, {
      onFalse: constVoid,
      onTrue: this.#showPath.bind(this, { state: { ...state, path } }),
    });
  }

  #showPath({ state }: { state: DrawGesture }) {
    this.#update({ state });
    this.#render();
  }

  #pinch() {
    const { touches, canvas } = this.host;
    const [first, second] = touches.values();
    const rect = canvas.getBoundingClientRect();

    return {
      cx: (first.x + second.x) * HALF - rect.x,
      cy: (first.y + second.y) * HALF - rect.y,
      distance: Math.max(MIN_SIZE, Math.hypot(first.x - second.x, first.y - second.y)),
    };
  }

  #move({ inputEvent }: PointerMoveInput) {
    const { state } = this.#view;

    match(this.host.touches.has(inputEvent.pointerId), {
      onFalse: constVoid,
      onTrue: this.#touch.bind(this, { inputEvent }),
    });
    this.#moveTool({ inputEvent, state });
  }

  readonly #moveTool = type<PointerMoveInput & { state: Interaction }>().pipe(
    when({ state: { kind: "pinch" } }, this.#zoomPinch.bind(this)),
    when({ state: { kind: "idle" } }, this.#hover.bind(this)),
    when(isUnknown, this.#drag.bind(this)),
    exhaustive,
  );

  #zoomPinch({ state }: { state: PinchGesture }) {
    const current = this.#pinch();
    const { x, y } = this.#view;

    this.#update({ x: x + (current.cx - state.cx), y: y + (current.cy - state.cy) });
    this.#magnify({ cx: current.cx, cy: current.cy, factor: current.distance / state.distance });
    this.#update({ state: { kind: "pinch", ...current } });
  }

  #hover({ inputEvent }: PointerMoveInput) {
    const at = this.#pointer({ button: "up", inputEvent });

    match(this.#view.tool === "select", {
      onFalse: constVoid,
      onTrue: this.#cursor.bind(this, { at }),
    });
  }

  #cursor({ at }: { at: Point }) {
    const { cursor } = handleAt({ at, items: this.#chosen(), zoom: this.#view.zoom }) ?? {};

    const next =
      cursor ??
      match(Boolean(this.#target({ position: at })), {
        onFalse: constant("default"),
        onTrue: constant("move"),
      });

    this.host.canvas.style.setProperty("cursor", next);
  }

  #drag({ inputEvent }: PointerMoveInput) {
    match(this.#view.state.id === inputEvent.pointerId, {
      onFalse: constVoid,
      onTrue: this.#dragTo.bind(this, { inputEvent }),
    });
  }

  #dragTo({ inputEvent }: PointerMoveInput) {
    const position = this.#pointer({ button: "down", inputEvent });
    const { state } = this.#view;

    this.#dragTool({ inputEvent, position, state });
    this.#render();
  }

  readonly #dragTool = type<Drag<Interaction>>().pipe(
    when({ state: { kind: "laser" } }, this.#moveLaser.bind(this)),
    when({ state: { kind: "pan" } }, this.#pan.bind(this)),
    when({ state: { kind: "erase" } }, this.#erase.bind(this)),
    when({ state: { kind: "marquee" } }, this.#extend.bind(this)),
    when({ state: { kind: "draw" } }, this.#draw.bind(this)),
    when({ state: { kind: "move" } }, this.#translate.bind(this)),
    when({ state: { kind: "vertex" } }, this.#vertex.bind(this)),
    when({ state: { kind: "bend" } }, this.#vertex.bind(this)),
    when({ state: { kind: "resize" } }, this.#transform.bind(this)),
    when({ state: { kind: "rotate" } }, this.#transform.bind(this)),
    when(isUnknown, constVoid),
    exhaustive,
  );

  #moveLaser({ position }: { position: Point }) {
    this.#update({ laser: position });
  }

  #pan({ inputEvent, state }: Drag<PanGesture>) {
    this.#update({ x: state.x + inputEvent.clientX, y: state.y + inputEvent.clientY });
  }

  #erase({ position, state }: Drag<EraseGesture>) {
    const item = this.#target({ position });

    matchOption(fromNullishOr(item), {
      onNone: constVoid,
      onSome: withInput({ key: "item", run: eraseItem.bind(state.preview) }),
    });
  }

  #extend({ position, state }: Drag<MarqueeGesture>) {
    this.#update({ state: { ...state, end: position } });
  }

  #draw({ position, state, inputEvent }: Drag<DrawGesture>) {
    const dx = position.x - state.at.x;
    const dy = position.y - state.at.y;
    const square =
      inputEvent.shiftKey && ["ellipse", "rectangle", "diamond"].includes(this.#view.tool);
    const at = match(square, {
      onFalse: constant(position),
      onTrue: constant({
        ...position,
        y: state.at.y + (Math.sign(dy) || UNIT_SCALE) * Math.abs(dx),
      }),
    });

    this.host.editor.move({ at });
  }

  #translate({ position, state }: Drag<MoveGesture>) {
    const dx = position.x - state.at.x;
    const dy = position.y - state.at.y;
    const preview = match(Boolean(dx || dy), {
      onFalse: constant([]),
      onTrue: translated.bind(globalThis, { dx, dy, items: state.original }),
    });

    this.#update({ state: { ...state, preview } });
  }

  #vertex({ position, state }: Drag<VertexGesture>) {
    const preview = editVertex({
      gesture: state,
      point: position,
      scene: this.host.scene,
      target: this.#target({ container: true, position }),
    });

    this.#update({ state: { ...state, preview } });
  }

  #transform({ position, state, inputEvent }: Drag<TransformGesture>) {
    const preview = transform({ gesture: state, modifiers: inputEvent, point: position });

    this.#update({ state: { ...state, preview } });
  }

  #up({ inputEvent }: PointerUpInput) {
    const { touches } = this.host;

    touches.delete(inputEvent.pointerId);
    const { state } = this.#view;

    match(state.kind === "pinch", {
      onFalse: this.#release.bind(this, { inputEvent }),
      onTrue: this.#endPinch.bind(this),
    });
  }

  #endPinch() {
    match(this.host.touches.size < PINCH_CONTACTS, {
      onFalse: constVoid,
      onTrue: this.#cancel.bind(this),
    });
  }

  #release({ inputEvent }: PointerUpInput) {
    const { state } = this.#view;

    match(isNullish(state.id) || state.id === inputEvent.pointerId, {
      onFalse: constVoid,
      onTrue: this.#finish.bind(this, { inputEvent }),
    });
  }

  #finish({ inputEvent }: PointerUpInput) {
    match(this.#view.state.kind === "idle", {
      onFalse: this.#move.bind(this, { inputEvent }),
      onTrue: constVoid,
    });
    this.#pointer({ button: "up", inputEvent });
    this.#update({ laser: constNull() });
    const { state } = this.#view;

    this.#finishTool({ inputEvent, state });
    this.#update({ state: { kind: "idle" } });
    this.#render();
  }

  readonly #finishTool = type<PointerUpInput & { state: Interaction }>().pipe(
    when({ state: { kind: "draw" } }, this.#finishDrawing.bind(this)),
    when({ state: { kind: "marquee" } }, this.#enclose.bind(this)),
    when(isUnknown, this.#commitPreview.bind(this)),
    exhaustive,
  );

  #commitPreview() {
    const { scene } = this.host;
    const { preview = [] } = this.#view.state;

    match(preview.length > EMPTY, {
      onFalse: constVoid,
      onTrue: scene.commit.bind(scene, { elements: preview }),
    });
  }

  #finishDrawing({ inputEvent, state: gesture }: PointerUpInput & { state: DrawGesture }) {
    const end = this.#point({ inputEvent });

    this.host.canvas.setAttribute("aria-busy", "true");
    void this.#complete({ end, gesture });
  }

  async #complete({ end, gesture }: { end: Point; gesture: DrawGesture }) {
    const { canvas, editor, signal } = this.host;

    try {
      const created = await editor.finish();

      signal.throwIfAborted();
      match(Boolean(created), {
        onFalse: constVoid,
        onTrue: this.#commitDrawing.bind(this, { created: created!, end, gesture }),
      });
    } catch (error) {
      this.#reportError({ error });
    } finally {
      match(editor.pending === EMPTY, {
        onFalse: constVoid,
        onTrue: canvas.removeAttribute.bind(canvas, "aria-busy"),
      });
    }
  }

  #commitDrawing({ created, end, gesture }: { created: Item; end: Point; gesture: DrawGesture }) {
    const { scene } = this.host;
    const shape = { ...created, ...gesture.style, id: identity(), seed: nonce() };
    const frame = scene.visible.findLast(containsShape.bind(shape));
    const item = { ...shape, frameId: (frame ?? { id: shape.frameId }).id };
    const elements = match(item.type === "arrow", {
      onFalse: constant([item]),
      onTrue: this.#bindArrow.bind(this, { at: gesture.at, end, item }),
    });

    scene.commit({ elements });
    this.#render();
  }

  #bindArrow({ at, end, item }: { at: Point; end: Point; item: Item }) {
    return bindArrow({
      end: this.#target({ container: true, position: end }),
      item,
      start: this.#target({ container: true, position: at }),
    });
  }

  #enclose({ state: { at, end } }: { state: MarqueeGesture }) {
    const { selected } = this.#view;
    const available = reject({ discard: unsupported, items: this.host.scene.visible });
    const enclosed = reject({ discard: outside.bind({ at, end }), items: available }).map(readId);

    for (const key of relatedSelection({ initial: enclosed, items: available })) {
      selected.add(key);
    }
  }

  #cancelPointer({ inputEvent }: PointerCancelInput) {
    this.host.touches.clear();
    this.#pointer({ button: "up", inputEvent });
    this.#cancel();
  }

  #keyUp({ inputEvent }: KeyUpInput) {
    match(inputEvent.key === " ", { onFalse: constVoid, onTrue: this.#blur.bind(this) });
  }

  #blur() {
    this.#update({ space: "up" });
  }

  #lost({ inputEvent }: LostPointerCaptureInput) {
    match(this.#view.state.id === inputEvent.pointerId, {
      onFalse: constVoid,
      onTrue: this.#cancel.bind(this),
    });
  }

  #doubleClick({ inputEvent }: DoubleClickInput) {
    match(this.#view.tool === "select", {
      onFalse: constVoid,
      onTrue: this.#editAt.bind(this, { inputEvent }),
    });
  }

  #editAt({ inputEvent }: DoubleClickInput) {
    const at = this.#point({ inputEvent });
    const item = this.#target({ position: at });

    match(!item || item.type === "text", {
      onFalse: this.#editContainer.bind(this, { at, item: item! }),
      onTrue: this.#label.bind(this, { at, old: item }),
    });
  }

  #editContainer({ at, item }: { at: Point; item: Item }) {
    const existing = this.host.scene.visible.find(boundTo.bind(item));

    const container = match(Boolean(existing), { onFalse: constant(item), onTrue: constNull });

    match(containers.includes(item.type), {
      onFalse: constVoid,
      onTrue: this.#label.bind(this, {
        at,
        container,
        old: existing,
      }),
    });
  }

  #wheel({ inputEvent }: WheelInput) {
    inputEvent.preventDefault();
    match(inputEvent.ctrlKey || inputEvent.metaKey, {
      onFalse: this.#scroll.bind(this, { inputEvent }),
      onTrue: this.#magnify.bind(this, {
        cx: inputEvent.offsetX,
        cy: inputEvent.offsetY,
        factor: Math.exp(-inputEvent.deltaY / WHEEL_SENSITIVITY),
      }),
    });
  }

  #scroll({ inputEvent }: WheelInput) {
    const { x, y } = this.#view;

    this.#update({ x: x - inputEvent.deltaX, y: y - inputEvent.deltaY });
    this.#render();
  }

  #drop({ inputEvent }: DropInput) {
    inputEvent.preventDefault();
    const { files = [] } = inputEvent.dataTransfer ?? {};

    this.#insert({ at: this.#point({ inputEvent }), file: files[FIRST] });
  }

  #duplicate({ items }: { items: Item[] }) {
    const ids = new Map(items.map(newIdentity));
    const groups = new Map<string, string>();
    const copies = items.map(duplicateItem.bind({ groups, ids }));

    this.host.scene.commit({ elements: copies });
    this.#update({ selected: new Set(ids.values()) });
    this.#render();
  }

  #changeHistory({ direction }: { direction: HistoryDirection }) {
    void this.#applyHistory({ direction });
  }

  async #applyHistory({ direction }: { direction: HistoryDirection }) {
    this.#cancel();
    const { editor, scene, signal } = this.host;

    try {
      await editor.settled();
      signal.throwIfAborted();
      scene.history({ direction });
      this.#view.selected.clear();
      this.#render();
    } catch (error) {
      this.#reportError({ error });
    }
  }

  #search() {
    const { popup, labelsHere } = this.host;

    popup.replaceChildren();
    popup.style.setProperty("display", "block");
    const field = add({ css: "font:inherit", parent: popup, tag: "input" });

    field.setAttribute("type", "search");
    field.setAttribute("placeholder", labelsHere[SEARCH_LABEL]);
    this.#on({ fn: this.#find.bind(this, { field }), key: "input", target: field });
    this.#on({ fn: this.#escape.bind(this), key: "keydown", target: field });
    field.focus();
  }

  #find({ field }: { field: HTMLInputElement }) {
    const matches = reject({
      discard: noMatch.bind({ query: field.value.toLowerCase() }),
      items: this.host.scene.visible,
    });

    match(matches.length > EMPTY, {
      onFalse: constVoid,
      onTrue: this.#fit.bind(this, { items: matches }),
    });
  }

  #escape({ inputEvent }: KeyDownInput) {
    match(inputEvent.key === "Escape", {
      onFalse: constVoid,
      onTrue: this.#choose.bind(this, { name: this.#view.tool }),
    });
  }

  #usedFiles({ items }: { items: Item[] }) {
    const ids = new Set(items.flatMap(imageIds));

    return Object.fromEntries(
      reject({ discard: unusedPicture.bind(ids), items: [...this.host.files] }),
    );
  }

  #copy({ inputEvent }: CopyInput) {
    match(
      this.host.writer && this.#view.selected.size > EMPTY && Boolean(inputEvent.clipboardData),
      { onFalse: constVoid, onTrue: this.#writeClipboard.bind(this, { inputEvent }) },
    );
  }

  #writeClipboard({ inputEvent }: CopyInput) {
    inputEvent.preventDefault();
    const copied = this.#chosen();

    inputEvent.clipboardData!.setData(
      "text/plain",
      JSON.stringify({
        elements: copied,
        files: this.#usedFiles({ items: copied }),
        type: "excalidraw/clipboard",
      }),
    );
    match(inputEvent.type === "cut", { onFalse: constVoid, onTrue: this.#delete.bind(this) });
  }

  #paste({ inputEvent }: PasteInput) {
    match(this.host.writer && Boolean(inputEvent.clipboardData), {
      onFalse: constVoid,
      onTrue: this.#readClipboard.bind(this, { inputEvent }),
    });
  }

  #readClipboard({ inputEvent }: PasteInput) {
    const data = inputEvent.clipboardData!;

    match(data.files.length > EMPTY, {
      onFalse: this.#pasteData.bind(this, { data, inputEvent }),
      onTrue: this.#pasteImage.bind(this, { data, inputEvent }),
    });
  }

  #pasteImage({ data, inputEvent }: PasteInput & { data: DataTransfer }) {
    inputEvent.preventDefault();
    const { x, y, zoom } = this.#view;

    this.#insert({
      at: { x: -x / zoom + INSERT_X, y: -y / zoom + INSERT_Y },
      file: data.files[FIRST],
    });
  }

  #pasteData({ data, inputEvent }: PasteInput & { data: DataTransfer }) {
    const text = data.getData("text/plain");

    match(Boolean(text), {
      onFalse: constVoid,
      onTrue: this.#pasteContent.bind(this, { inputEvent, text }),
    });
  }

  #pasteContent({ text, inputEvent }: PasteInput & { text: string }) {
    inputEvent.preventDefault();
    const data = clipboardData({ text });

    match(isObject(data) && data.type === "excalidraw/clipboard", {
      onFalse: this.#pasteText.bind(this, { text }),
      onTrue: this.#pasteScene.bind(this, { data }),
    });
  }

  #pasteScene({ data }: { data: unknown }) {
    try {
      const clipboard = drawing({ scene: data });

      match(clipboard.elements.every(drawable), {
        onFalse: this.#showMessage.bind(this, { message: "Unsupported clipboard drawing" }),
        onTrue: this.#pasteDrawing.bind(this, clipboard),
      });
    } catch {
      this.#showMessage({ message: "Invalid clipboard drawing" });
    }
  }

  #pasteDrawing({ elements, files }: Drawing) {
    const needed = new Set(elements.map(readFileId));

    this.#added({
      pictures: reject({
        discard: existingPicture.bind({ files: this.host.files, needed }),
        items: Object.values(files),
      }),
    });
    this.#duplicate({ items: elements });
  }

  #pasteText({ text }: { text: string }) {
    const { canvas } = this.host;
    const { x, y, zoom } = this.#view;

    this.#label({
      at: { x: (canvas.clientWidth * HALF - x) / zoom, y: (canvas.clientHeight * HALF - y) / zoom },
    });
    matchOption(fromNullishOr(this.#view.editing), {
      onNone: constVoid,
      onSome: withInput({ key: "field", run: fillText.bind({ text }) }),
    });
  }

  #keydown({ inputEvent }: KeyDownInput) {
    const key = inputEvent.key.toLowerCase();
    const mod = inputEvent.metaKey || inputEvent.ctrlKey;
    const { code, shiftKey } = inputEvent;
    const shortcut = { code, key, mod, mode: this.host.options.mode, shiftKey };
    const action = this.#common(shortcut) ?? this.#editShortcut(shortcut);

    match(isNotUndefined(action), {
      onFalse: constVoid,
      onTrue: this.#runShortcut.bind(this, { action: action!, inputEvent }),
    });
  }

  #runShortcut({ action, inputEvent }: KeyDownInput & { action: () => void }) {
    action();
    inputEvent.preventDefault();
    this.#render();
  }

  readonly #common = type<Shortcut>().pipe(
    when({ key: " " }, this.#holdSpace.bind(this)),
    when({ key: "escape" }, this.#defaultTool.bind(this)),
    when({ key: "+" }, this.#zoomIn.bind(this)),
    when({ key: "=" }, this.#zoomIn.bind(this)),
    when({ key: "-" }, this.#zoomOut.bind(this)),
    when({ code: "Digit1", shiftKey: true }, this.#fitAll.bind(this)),
    when({ code: "Digit2", shiftKey: true }, this.#fitSelected.bind(this)),
    when({ key: "0", mod: true }, this.#actualSize.bind(this)),
    when({ key: "f", mod: true }, this.#findShortcut.bind(this)),
    when({ key: "k", mod: false }, this.#chooseShortcut.bind(this)),
    when(isUnknown, constUndefined),
    exhaustive,
  );

  #holdSpace() {
    return this.#update.bind(this, { space: "down" });
  }

  #defaultTool({ mode }: Shortcut) {
    const name = match(mode === "drawing", {
      onFalse: constant("hand"),
      onTrue: constant("select"),
    });

    return this.#choose.bind(this, { name });
  }

  #zoomIn() {
    return this.#magnify.bind(this, { factor: ZOOM_STEP });
  }

  #zoomOut() {
    return this.#magnify.bind(this, { factor: UNIT_SCALE / ZOOM_STEP });
  }

  #fitAll() {
    return this.#fit.bind(this);
  }

  #actualSize() {
    return this.#magnify.bind(this, { factor: UNIT_SCALE / this.#view.zoom });
  }

  #findShortcut() {
    return this.#search.bind(this);
  }

  #fitSelected() {
    const items = this.#chosen();

    return match(items.length > EMPTY, {
      onFalse: constUndefined,
      onTrue: constant(this.#fit.bind(this, { items })),
    });
  }

  readonly #editShortcut = type<Shortcut>().pipe(
    when({ mode: "reading" }, constUndefined),
    when({ key: "a", mod: true }, this.#allShortcut.bind(this)),
    when({ key: "z", mod: true }, this.#undoShortcut.bind(this)),
    when({ key: "y", mod: true }, this.#redoShortcut.bind(this)),
    when({ key: "d", mod: true }, this.#duplicateShortcut.bind(this)),
    when({ code: "BracketLeft", mod: true }, this.#lowerShortcut.bind(this)),
    when({ code: "BracketRight", mod: true }, this.#raiseShortcut.bind(this)),
    when({ key: "g", mod: true }, this.#groupShortcut.bind(this)),
    when({ key: "delete" }, this.#deleteShortcut.bind(this)),
    when({ key: "backspace" }, this.#deleteShortcut.bind(this)),
    when({ key: isArrowKey }, this.#nudgeShortcut.bind(this)),
    when({ mod: false }, this.#chooseShortcut.bind(this)),
    when(isUnknown, constUndefined),
    exhaustive,
  );

  #allShortcut() {
    return this.#selectAll.bind(this);
  }

  #undoShortcut({ shiftKey }: Shortcut) {
    const direction = match(shiftKey, {
      onFalse: constant("undo" as const),
      onTrue: constant("redo" as const),
    });

    return this.#changeHistory.bind(this, { direction });
  }

  #redoShortcut() {
    return this.#changeHistory.bind(this, { direction: "redo" });
  }

  #duplicateShortcut() {
    return this.#repeat.bind(this);
  }

  #lowerShortcut({ shiftKey }: Shortcut) {
    const direction = match(shiftKey, {
      onFalse: constant("backward" as const),
      onTrue: constant("back" as const),
    });

    return this.#layer.bind(this, { direction });
  }

  #raiseShortcut({ shiftKey }: Shortcut) {
    const direction = match(shiftKey, {
      onFalse: constant("forward" as const),
      onTrue: constant("front" as const),
    });

    return this.#layer.bind(this, { direction });
  }

  #groupShortcut({ shiftKey }: Shortcut) {
    return this.#group.bind(this, { shiftKey });
  }

  #deleteShortcut() {
    return this.#delete.bind(this);
  }

  #nudgeShortcut({ key, shiftKey }: Shortcut) {
    return this.#nudge.bind(this, { key, shiftKey });
  }

  #chooseShortcut({ key }: { key: string }) {
    const name = keys.get(key);

    return match(isNotUndefined(name), {
      onFalse: constUndefined,
      onTrue: constant(this.#choose.bind(this, { name: name! })),
    });
  }

  #selectAll() {
    const selected = new Set(
      reject({ discard: locked, items: this.host.scene.visible }).map(readId),
    );

    this.#update({ selected });
  }

  #repeat() {
    this.#duplicate({ items: this.#chosen() });
  }

  #delete() {
    this.#changed({ patch: { isDeleted: true } });
  }

  #group({ shiftKey }: { shiftKey: boolean }) {
    const group = identity();

    this.host.scene.commit({
      elements: this.#chosen().map(groupItem.bind({ group, shiftKey })),
    });
  }

  #nudge({ key, shiftKey }: { key: string; shiftKey: boolean }) {
    const step = match(shiftKey, { onFalse: constant(NUDGE), onTrue: constant(LARGE_NUDGE) });
    const dx =
      new Map([
        ["arrowright", step],
        ["arrowleft", -step],
      ]).get(key) ?? NO_MOVEMENT;
    const dy =
      new Map([
        ["arrowdown", step],
        ["arrowup", -step],
      ]).get(key) ?? NO_MOVEMENT;

    this.host.scene.commit({ elements: translated({ dx, dy, items: this.#chosen() }) });
  }

  #layer({ direction }: { direction: LayerDirection }) {
    this.host.scene.layer({ direction, items: this.#chosen() });
    this.#render();
  }

  #button({ name, text, action }: { name: string; text: string; action: () => void }) {
    const node = add({
      css: "border:0;border-radius:6px;min-height:32px;min-width:max-content;padding:0 7px;font:inherit;cursor:pointer;background:transparent;color:inherit",
      parent: this.#view.panel,
      tag: "button",
    });

    node.setAttribute("type", "button");
    node.replaceChildren(text);

    setAction({ button: node, name });
    this.#on({ fn: this.#click.bind(this, { action }), key: "click", target: node });

    return node;
  }

  #click({ action }: { action: () => void }) {
    this.host.canvas.focus();
    action();
  }

  #input({
    title,
    type: inputType,
    value,
    change,
  }: {
    title: string;
    type: string;
    value: string;
    change: ({ value }: { value: string }) => void;
  }) {
    const node = add({
      css: "width:34px;flex-shrink:0",
      parent: this.host.properties,
      tag: "input",
    });

    node.setAttribute("type", inputType);
    node.setAttribute("title", title);
    node.setAttribute("aria-label", title);

    setValue({ field: node, value });
    this.#on({ fn: changeInput.bind(globalThis, { change, node }), key: "change", target: node });

    return node;
  }

  #textProperty<Key extends keyof Typography>({
    key,
    value,
  }: {
    key: Key;
    value: Typography[Key];
  }) {
    void this.#applyTextProperty({ key, value });
  }

  async #applyTextProperty<Key extends keyof Typography>({
    key,
    value,
  }: {
    key: Key;
    value: Typography[Key];
  }) {
    const typography = { ...this.#view.typography, [key]: value };

    this.#update({ typography });
    const selectedLabels = reject({
      discard: differentType({ type: "text" }),
      items: this.#chosen(),
    });

    try {
      const task = match(key === "fontFamily", {
        onFalse: constUndefined,
        onTrue: loadFont.bind(globalThis, { id: typography.fontFamily }),
      });

      await task;
      this.host.signal.throwIfAborted();
      match(this.#view.typography[key] === value, {
        onFalse: constVoid,
        onTrue: this.#remeasure.bind(this, { patch: { [key]: value }, selectedLabels }),
      });
    } catch (error) {
      this.#reportError({ error });
    }
  }

  #remeasure({ selectedLabels, patch }: { selectedLabels: Item[]; patch: Partial<Typography> }) {
    const { scene, ctx } = this.host;
    const items = reject({ discard: replaced.bind(scene), items: selectedLabels });

    scene.commit({ elements: items.map(measureLabel.bind({ ctx, patch, scene })) });
    this.#render();
  }

  #property<Key extends keyof Style>({ name, value }: { name: Key; value: Style[Key] }) {
    this.#update({ style: { ...this.#view.style, [name]: value } });
    this.#changed({ patch: { [name]: value } });
  }

  #addTool({ name, index }: { name: string; index: number }) {
    const { controls, labelsHere } = this.host;
    const text = match(name === "laser", {
      onFalse: constant(labelsHere[index]),
      onTrue: constant("Laser"),
    });

    controls.set(name, this.#button({ action: this.#choose.bind(this, { name }), name, text }));
  }

  #readingTools() {
    this.#addTool({ index: HAND_LABEL, name: "hand" });
    this.#addTool({ index: tools.indexOf("laser"), name: "laser" });
  }

  #writingTools() {
    const { root, properties, labelsHere } = this.host;

    for (const [index, name] of tools.entries()) {
      this.#addTool({ index, name });
    }

    this.#button({
      action: this.#changeHistory.bind(this, { direction: "undo" }),
      name: "undo",
      text: labelsHere[UNDO_LABEL],
    });
    this.#button({
      action: this.#changeHistory.bind(this, { direction: "redo" }),
      name: "redo",
      text: labelsHere[REDO_LABEL],
    });
    const picker = add({ css: "display:none", parent: root, tag: "input" });

    picker.setAttribute("type", "file");
    picker.setAttribute("accept", "image/png,image/jpeg,image/gif,image/webp,image/svg+xml");
    this.#on({ fn: this.#pick.bind(this, { picker }), key: "change", target: picker });
    this.#button({
      action: picker.click.bind(picker),
      name: "image",
      text: labelsHere[IMAGE_LABEL],
    });
    this.#button({
      action: togglePanel.bind(globalThis, { display: "flex", panel: properties }),
      name: "properties",
      text: "⚙",
    }).setAttribute("aria-label", "Style");
    this.#update({ panel: properties });
    this.#styleTools();
    this.#textTools();
    this.#layerTools();
    this.#input({
      change: this.#background.bind(this),
      title: "Canvas",
      type: "color",
      value: this.#view.background,
    });
    this.#button({
      action: this.#confirmClear.bind(this),
      name: "clear",
      text: labelsHere[CLEAR_LABEL],
    });
  }

  #pick({ picker }: { picker: HTMLInputElement }) {
    const { x, y, zoom } = this.#view;
    const [file] = picker.files ?? [];

    this.#insert({ at: { x: (INSERT_X - x) / zoom, y: (INSERT_Y - y) / zoom }, file });
    setValue({ field: picker, value: "" });
  }

  #styleTools() {
    const { properties, endpointFields } = this.host;

    this.#input({
      change: this.#stroke.bind(this),
      title: "Stroke",
      type: "color",
      value: this.#view.style.strokeColor,
    });
    this.#input({ change: this.#fill.bind(this), title: "Fill", type: "color", value: "#ffffff" });
    this.#button({
      action: this.#fill.bind(this, { value: "transparent" }),
      name: "transparent",
      text: "∅",
    });
    const width = this.#input({
      change: this.#width.bind(this),
      title: "Width",
      type: "number",
      value: "2",
    });

    width.setAttribute("min", "1");
    width.setAttribute("max", "20");
    this.#input({
      change: this.#opacity.bind(this),
      title: "Opacity",
      type: "range",
      value: "100",
    });

    for (const [name, values] of [
      ["strokeStyle", ["solid", "dashed", "dotted"]],
      ["fillStyle", ["solid", "hachure", "cross-hatch"]],
    ] as const) {
      const field = add({ css: "font:inherit", parent: properties, tag: "select" });

      field.setAttribute("aria-label", name);

      for (const value of values) {
        field.add(new Option(value, value));
      }

      this.#on({ fn: this.#pattern.bind(this, { field, name }), key: "change", target: field });
    }

    for (const [name, caption] of [
      ["startArrowhead", "Start"],
      ["endArrowhead", "End"],
    ] as const) {
      const field = add({ css: "font:inherit", parent: properties, tag: "select" });

      endpointFields.set(name, field);
      field.setAttribute("aria-label", `${caption} arrowhead`);

      for (const value of [
        "",
        "arrow",
        "bar",
        "circle",
        "circle_outline",
        "triangle",
        "triangle_outline",
        "diamond",
        "diamond_outline",
      ] as const) {
        field.add(new Option(`${caption} (${(value || "none").replace("_", " ")})`, value));
      }

      this.#on({ fn: this.#endpoint.bind(this, { field, name }), key: "change", target: field });
    }
  }

  #stroke({ value }: { value: string }) {
    this.#property({ name: "strokeColor", value });
  }

  #fill({ value }: { value: string }) {
    this.#property({ name: "backgroundColor", value });
  }

  #width({ value }: { value: string }) {
    const amount = Number(value);

    this.#property({
      name: "strokeWidth",
      value: Math.max(DEFAULT_STROKE, Math.min(MAX_STROKE_WIDTH, amount)),
    });
  }

  #opacity({ value }: { value: string }) {
    this.#property({ name: "opacity", value: Number(value) });
  }

  #pattern({ field, name }: { field: HTMLSelectElement; name: Pattern }) {
    this.#property({ name, value: field.value });
  }

  #endpoint({ field, name }: { field: HTMLSelectElement; name: keyof Endpoints }) {
    const endpoints = { ...this.#view.endpoints, [name]: field.value || constNull() };

    this.#update({ endpoints });
    const arrows = reject({ discard: differentType({ type: "arrow" }), items: this.#chosen() });

    this.host.scene.commit({
      elements: arrows.map(applyPatch.bind({ patch: { [name]: endpoints[name] } })),
    });
    this.#render();
  }

  #textTools() {
    const { properties } = this.host;
    const family = add({ css: "font:inherit", parent: properties, tag: "select" });

    family.setAttribute("aria-label", "Font");

    for (const [id, [name]] of families) {
      family.add(new Option(name, String(id)));
    }

    this.#on({ fn: this.#family.bind(this, { family }), key: "change", target: family });
    const size = this.#input({
      change: this.#fontSize.bind(this),
      title: "Font size",
      type: "number",
      value: "20",
    });

    size.setAttribute("min", "1");
    size.setAttribute("max", "512");
    size.style.setProperty("width", "4em");
    const alignText = add({ css: "font:inherit", parent: properties, tag: "select" });

    alignText.setAttribute("aria-label", "Text alignment");

    for (const name of alignments) {
      alignText.add(new Option(name, name));
    }

    this.#on({ fn: this.#textAlign.bind(this, { alignText }), key: "change", target: alignText });
  }

  #family({ family }: { family: HTMLSelectElement }) {
    this.#textProperty({ key: "fontFamily", value: Number(family.value) });
  }

  #fontSize({ value }: { value: string }) {
    const amount = Number(value);

    this.#textProperty({
      key: "fontSize",
      value: Math.max(MIN_SIZE, Math.min(MAX_FONT_SIZE, amount)),
    });
  }

  #textAlign({ alignText }: { alignText: HTMLSelectElement }) {
    const alignment = alignments[alignText.selectedIndex];

    match(isNotUndefined(alignment), {
      onFalse: constVoid,
      onTrue: this.#textProperty.bind(this, { key: "textAlign", value: alignment }),
    });
  }

  #layerTools() {
    const { properties } = this.host;
    const alignment = add({ css: "font:inherit", parent: properties, tag: "select" });

    alignment.setAttribute("aria-label", "Align");

    for (const action of ["Align", "left", "center", "right", "top", "middle", "bottom"]) {
      alignment.add(new Option(action, action));
    }

    this.#on({ fn: this.#align.bind(this, { alignment }), key: "change", target: alignment });
    this.#button({ action: this.#rotate.bind(this), name: "rotate", text: "↻" });

    for (const [action, caption, title] of [
      ["back", "⇊", "Send to back"],
      ["backward", "↓", "Send backward"],
      ["forward", "↑", "Bring forward"],
      ["front", "⇈", "Bring to front"],
    ] as const) {
      const layer = this.#button({
        action: this.#layer.bind(this, { direction: action }),
        name: action,
        text: caption,
      });

      layer.setAttribute("title", title);
      layer.setAttribute("aria-label", title);
    }
  }

  #align({ alignment }: { alignment: HTMLSelectElement }) {
    const items = this.#chosen();

    match(alignment.selectedIndex > FIRST && items.length > SINGLE, {
      onFalse: constVoid,
      onTrue: this.#alignItems.bind(this, { action: alignment.value, items }),
    });
    setValue({ field: alignment, value: "Align" });
    this.#render();
  }

  #alignItems({ action, items }: { action: string; items: Item[] }) {
    this.host.scene.commit({ elements: aligned({ action, items }) });
  }

  #rotate() {
    this.host.scene.commit({ elements: this.#chosen().map(rotateItem) });
    this.#render();
  }

  #background({ value }: { value: string }) {
    this.#update({ background: value });
    this.#render();
  }

  #confirmClear() {
    const { labelsHere, root, signal } = this.host;
    const dialog = add({
      css: "border:1px solid ButtonBorder;border-radius:10px;color:CanvasText;background:Canvas",
      parent: root,
      tag: "dialog",
    });
    const title = `${labelsHere[CLEAR_LABEL]}?`;

    dialog.setAttribute("aria-label", title);
    const message = add({ css: "margin:0 0 1em", parent: dialog, tag: "p" });

    message.replaceChildren(title);
    const form = add({
      css: "display:flex;gap:8px;justify-content:end",
      parent: dialog,
      tag: "form",
    });

    form.setAttribute("method", "dialog");

    for (const [action, caption] of [
      ["cancel", labelsHere[CANCEL_LABEL]],
      ["clear", labelsHere[CLEAR_LABEL]],
    ] as const) {
      const button = add({ css: "font:inherit", parent: form, tag: "button" });

      button.setAttribute("value", action);
      button.replaceChildren(caption);
    }

    dialog.addEventListener("close", this.#handleClear.bind(this, { dialog }), {
      once: true,
      signal,
    });
    dialog.showModal();
  }

  #handleClear({ dialog }: { dialog: HTMLDialogElement }) {
    dialog.remove();
    match(dialog.returnValue === "clear", { onFalse: constVoid, onTrue: this.#clear.bind(this) });
  }

  #clear() {
    this.host.scene.commit({
      elements: this.host.scene.visible.map(applyPatch.bind({ patch: { isDeleted: true } })),
    });
    this.#render();
  }

  #navigation() {
    const { navigation, labelsHere } = this.host;

    this.#update({ panel: navigation });
    this.#button({
      action: this.#magnify.bind(this, { factor: UNIT_SCALE / ZOOM_STEP }),
      name: "out",
      text: "−",
    });
    this.#button({
      action: this.#magnify.bind(this, { factor: ZOOM_STEP }),
      name: "in",
      text: "+",
    });
    this.#button({ action: this.#fit.bind(this), name: "fit", text: "⛶" });
    this.#button({
      action: this.#search.bind(this),
      name: "search",
      text: labelsHere[SEARCH_LABEL],
    });
    this.#button({ action: this.#help.bind(this), name: "help", text: labelsHere[HELP_LABEL] });
  }

  #help() {
    const { popup, labelsHere } = this.host;

    togglePanel({ display: "block", panel: popup });
    popup.replaceChildren([...keys.keys()].map(helpText.bind(labelsHere)).join(", "));
  }

  open() {
    const { canvas, options, signal, unmount, writer } = this.host;

    this.#on({ fn: this.#down.bind(this), key: "pointerdown", target: canvas });
    this.#on({ fn: this.#move.bind(this), key: "pointermove", target: canvas });
    this.#on({ fn: this.#up.bind(this), key: "pointerup", target: canvas });
    this.#on({ fn: this.#cancelPointer.bind(this), key: "pointercancel", target: canvas });
    this.#on({ fn: this.#keyUp.bind(this), key: "keyup", target: canvas });
    this.#on({ fn: this.#blur.bind(this), key: "blur", target: canvas });
    this.#on({ fn: this.#lost.bind(this), key: "lostpointercapture", target: canvas });
    this.#on({ fn: this.#doubleClick.bind(this), key: "dblclick", target: canvas });
    this.#on({ fn: this.#wheel.bind(this), key: "wheel", target: canvas });
    this.#on({ fn: preventDrag, key: "dragover", target: canvas });
    this.#on({ fn: this.#drop.bind(this), key: "drop", target: canvas });
    this.#on({ fn: this.#copy.bind(this), key: "copy", target: canvas });
    this.#on({ fn: this.#copy.bind(this), key: "cut", target: canvas });
    this.#on({ fn: this.#paste.bind(this), key: "paste", target: canvas });
    this.#on({ fn: this.#keydown.bind(this), key: "keydown", target: canvas });

    match(writer, {
      onFalse: this.#readingTools.bind(this),
      onTrue: this.#writingTools.bind(this),
    });
    this.#navigation();
    this.#added(options);
    const observer = new ResizeObserver(this.#render.bind(this));

    observer.observe(canvas);
    signal.addEventListener("abort", observer.disconnect.bind(observer), { once: true });
    this.#fit();
    options.opened({
      island: {
        added: this.#added.bind(this),
        collaborated: this.#collaborated.bind(this),
        elements: this.#elements.bind(this),
        picture: this.#picture.bind(this),
        pictures: this.#pictures.bind(this),
        reconciled: this.#reconciled.bind(this),
        rethemed: this.#rethemed.bind(this),
        sketch: this.#sketch.bind(this),
        unmount,
      },
    });
  }

  #collaborated({ people }: { people: Person[] }) {
    this.#update({ people });
    this.#render();
  }

  #elements() {
    return this.host.scene.all;
  }

  async #picture({ side }: { side?: number }) {
    const { editor, images, scene } = this.host;

    await editor.settled();

    return picture({ background: this.#view.background, images, items: scene.visible, side });
  }

  #pictures() {
    return [...this.host.files.values()];
  }

  #reconciled({ elements }: { elements: Item[] }) {
    const { scene } = this.host;

    scene.receive({ elements });
    const { state } = this.#view;
    const stale = (state.original ?? state.preview ?? []).some(versionChanged.bind(scene));

    match(stale, { onFalse: this.#render.bind(this), onTrue: this.#cancel.bind(this) });
  }

  #rethemed({ theme }: { theme: string }) {
    this.#update({ theme });
    this.#render();
  }

  async #sketch() {
    const { editor, images, scene } = this.host;

    await editor.settled();
    const { background } = this.#view;
    const elements = scene.visible;
    const appState = { viewBackgroundColor: background };
    const data = {
      appState,
      elements,
      files: this.#usedFiles({ items: elements }),
      source: "legion-go",
      type: "excalidraw",
      version: 2,
    };

    return embed({
      canvas: await picture({ background, images, items: elements }),
      scene: data,
    });
  }
}

function uneditable(this: { selected: Set<string> }, { item }: { item: Item }) {
  return decision({ when: !drawable(item) || !this.selected.has(item.id) || item.locked });
}

function unselected(this: { selected: Set<string> }, { item }: { item: Item }) {
  return decision({ when: !this.selected.has(item.id) || item.locked });
}

function missingBinding(this: Map<string, string>, { item }: { item: { id: string } }) {
  return decision({ when: !this.has(item.id) });
}

function noMatch(this: { query: string }, { item }: { item: Item }) {
  return decision({
    when: !(item.text ?? item.name ?? "").toLowerCase().includes(this.query),
  });
}

function unusedPicture(this: Set<string | undefined>, { item }: { item: [string, Picture] }) {
  return decision({ when: !this.has(item[FIRST]) });
}

function existingPicture(
  this: { needed: Set<string | undefined>; files: Map<string, Picture> },
  { item }: { item: Picture },
) {
  return decision({ when: !this.needed.has(item.id) || this.files.has(item.id) });
}

function replaced(this: Scene, { item }: { item: Item }) {
  return decision({ when: this.get({ id: item.id }) !== item });
}

function hiddenElement(item: Item) {
  return !drawable(item);
}

function underPointer(
  this: { container: boolean; ctx: CanvasRenderingContext2D; position: Point; margin: number },
  item: Item,
) {
  const { ctx, position, margin, container } = this;

  return (
    drawable(item) &&
    !item.locked &&
    (!container || containers.includes(item.type)) &&
    isNotUndefined(hit({ ctx, item, margin, point: position }))
  );
}

function applyPatch(this: { patch: Partial<Item> }, item: Item): Item {
  return { ...item, ...this.patch };
}

function indexItem(item: Item): [string, Item] {
  return [item.id, item];
}

function previewItem(this: Map<string, Item>, item: Item) {
  return this.get(item.id) ?? item;
}

function selectedArrow(this: Set<string>, item: Item) {
  return item.type === "arrow" && this.has(item.id) && !item.locked;
}

function paintMarquee({ ui, state: { at, end } }: { ui: Context; state: MarqueeGesture }) {
  ui.strokeRect(at.x, at.y, end.x - at.x, end.y - at.y);
}

function paintDraw({ ctx, state: { path, style, tool } }: { ctx: Context; state: DrawGesture }) {
  matchOption(fromNullishOr(path), {
    onNone: constVoid,
    onSome: paintPath.bind({ ctx, style, tool }),
  });
}

function paintPath(this: { ctx: Context; style: Style; tool: string }, { points }: Path) {
  const { ctx, style: previewStyle, tool } = this;

  ctx.save();
  applyPaint({
    ctx,
    paint: {
      globalAlpha: previewStyle.opacity / FULL_OPACITY,
      lineWidth: previewStyle.strokeWidth,
      strokeStyle: previewStyle.strokeColor,
    },
  });

  match(previewStyle.strokeStyle === "dashed", {
    onFalse: constVoid,
    onTrue: ctx.setLineDash.bind(ctx, DASHED),
  });
  match(previewStyle.strokeStyle === "dotted", {
    onFalse: constVoid,
    onTrue: ctx.setLineDash.bind(ctx, DOTTED),
  });
  ctx.beginPath();
  match(tool === "arrow" && points.length >= MIN_ARROW_POINTS, {
    onFalse: paintStroke.bind(globalThis, { ctx, points }),
    onTrue: paintArrow.bind(globalThis, { ctx, points, previewStyle }),
  });
  ctx.restore();
}

function paintArrow({
  ctx,
  points,
  previewStyle,
}: {
  ctx: Context;
  points: Point[];
  previewStyle: Style;
}) {
  const [first, second] = points.map(toPair);

  ctx.moveTo(...first);
  ctx.lineTo(...second);
  ctx.stroke();
  head({ ctx, previous: second, tip: first, type: previewStyle.startArrowhead });
  head({ ctx, previous: first, tip: second, type: previewStyle.endArrowhead });
}

function toPair({ x, y }: Point): Pair {
  return [x, y];
}

function paintStroke({ ctx, points }: { ctx: Context; points: Point[] }) {
  for (const position of points) {
    ctx.lineTo(position.x, position.y);
  }

  ctx.stroke();
}

function paintCursor({
  accent,
  cursor,
  name,
  ui,
  zoom,
}: {
  accent: string;
  cursor: Pointer;
  name: string;
  ui: Context;
  zoom: number;
}) {
  applyPaint({ ctx: ui, paint: { fillStyle: accent } });
  ui.beginPath();
  ui.arc(
    cursor.x,
    cursor.y,
    match(cursor.button === "down", {
      onFalse: constant(POINTER_RADIUS),
      onTrue: constant(PRESSED_RADIUS),
    }) / zoom,
    ORIGIN,
    FULL_TURN,
  );
  ui.fill();
  applyPaint({ ctx: ui, paint: { font: `${POINTER_FONT_SIZE / zoom}px sans-serif` } });
  ui.fillText(name, cursor.x + POINTER_LABEL_OFFSET / zoom, cursor.y);
}

function linkLabel(this: { elements: Item[]; item: Item }, { shape }: { shape: Item }) {
  this.elements.push(link({ item: this.item, shape }));
}

function sameId(this: Item, other: Item) {
  return this.id === other.id;
}

function eraseItem(this: Item[], { item }: { item: Item }) {
  match(this.some(sameId.bind(item)), {
    onFalse: this.push.bind(this, { ...item, isDeleted: true }),
    onTrue: constVoid,
  });
}

function translated({ dx, dy, items }: { dx: number; dy: number; items: Item[] }) {
  return items.map(translateItem.bind({ dx, dy }));
}

function translateItem(this: { dx: number; dy: number }, item: Item): Item {
  return { ...item, x: item.x + this.dx, y: item.y + this.dy };
}

function containsShape(this: Item, parentFrame: Item) {
  return (
    parentFrame.type === "frame" &&
    this.type !== "frame" &&
    this.x >= parentFrame.x &&
    this.y >= parentFrame.y &&
    this.x < parentFrame.x + parentFrame.width &&
    this.y < parentFrame.y + parentFrame.height
  );
}

function outside(this: { at: Point; end: Point }, { item }: { item: Item }) {
  const { at, end } = this;
  const box = bounds({ items: [item] });

  return decision({
    when:
      item.locked ||
      box.x < Math.min(at.x, end.x) ||
      box.y < Math.min(at.y, end.y) ||
      box.x + box.width > Math.max(at.x, end.x) ||
      box.y + box.height > Math.max(at.y, end.y),
  });
}

function readId(item: Item) {
  return item.id;
}

function boundTo(this: Item, candidate: Item) {
  return candidate.containerId === this.id;
}

function preventDrag({ inputEvent }: DragOverInput) {
  inputEvent.preventDefault();
}

type Ids = Map<string, string>;

function newIdentity(item: Item): [string, string] {
  return [item.id, identity()];
}

function copyGroup(this: Ids, id: string) {
  const group = this.get(id) ?? identity();

  this.set(id, group);

  return group;
}

function copyBinding(this: Ids, binding: { id: string; type: string }) {
  return { ...binding, id: this.get(binding.id)! };
}

function remap({ ids, binding }: { ids: Ids; binding?: Binding | null }) {
  const elementId = binding && ids.get(binding.elementId);

  return match(Boolean(elementId), {
    onFalse: constNull,
    onTrue: constant({ ...binding!, elementId: elementId! }),
  });
}

function duplicateItem(this: { groups: Ids; ids: Ids }, item: Item): Item {
  const { ids, groups } = this;
  const boundElements = reject({
    discard: missingBinding.bind(ids),
    items: item.boundElements ?? [],
  }).map(copyBinding.bind(ids));

  return {
    ...item,
    frameId: ids.get(item.frameId!) ?? constNull(),
    groupIds: (item.groupIds ?? []).map(copyGroup.bind(groups)),
    id: ids.get(item.id)!,
    index: constNull(),
    x: item.x + DUPLICATE_OFFSET,
    y: item.y + DUPLICATE_OFFSET,
    ...match(Boolean(item.containerId), {
      onFalse: constant({}),
      onTrue: constant({ containerId: ids.get(item.containerId!) ?? constNull() }),
    }),
    ...match(Boolean(item.boundElements), {
      onFalse: constant({}),
      onTrue: constant({ boundElements }),
    }),
    ...match(Boolean(item.startBinding), {
      onFalse: constant({}),
      onTrue: constant({ startBinding: remap({ binding: item.startBinding, ids }) }),
    }),
    ...match(Boolean(item.endBinding), {
      onFalse: constant({}),
      onTrue: constant({ endBinding: remap({ binding: item.endBinding, ids }) }),
    }),
  };
}

function imageIds(item: Item) {
  return match(item.type === "image", { onFalse: constant([]), onTrue: constant([item.fileId]) });
}

function clipboardData({ text }: { text: string }): unknown {
  try {
    return parseJson({ text });
  } catch {
    return text;
  }
}

function readFileId(item: Item) {
  return item.fileId;
}

function fillText(this: { text: string }, { field }: { field: HTMLTextAreaElement }) {
  setValue({ field, value: this.text });
  field.blur();
}

function isArrowKey(key: string): key is `arrow${string}` {
  return key.startsWith("arrow");
}

function groupItem(this: { group: string; shiftKey: boolean }, item: Item) {
  const groups = item.groupIds ?? [];

  return {
    ...item,
    groupIds: match(this.shiftKey, {
      onFalse: constant([...groups, this.group]),
      onTrue: constant(groups.slice(FIRST, LAST)),
    }),
  };
}

function changeInput({
  change,
  node,
}: {
  change: ({ value }: { value: string }) => void;
  node: HTMLInputElement;
}) {
  change({ value: node.value });
}

function measureLabel(
  this: { ctx: Context; scene: Scene; patch: Partial<Typography> },
  item: Item,
) {
  const { ctx, scene, patch } = this;

  return measure({ box: scene.get({ id: item.containerId }), ctx, shape: { ...item, ...patch } });
}

function togglePanel({ display, panel }: { display: string; panel: HTMLElement }) {
  panel.style.setProperty(
    "display",
    match(panel.style.display === "none", { onFalse: constant("none"), onTrue: constant(display) }),
  );
}

function rotateItem(item: Item) {
  return { ...item, angle: (item.angle || NO_ROTATION) + Math.PI / ROTATION_STEPS };
}

function helpText(this: string[], key: string, index: number) {
  const name = match(key === "k", { onFalse: constant(this[index]), onTrue: constant("Laser") });

  return `${key.toUpperCase()} ${name}`;
}

function versionChanged(this: Scene, item: Item) {
  const latest = this.get({ id: item.id });

  return !latest || latest.version !== item.version || latest.versionNonce !== item.versionNonce;
}

function start({ ...host }: Host) {
  new DrawingSurface({ host: prepare(host) }).open();
}

function editKey(this: TextEdit, { inputEvent }: KeyDownInput) {
  return { edit: this, inputEvent };
}

function withId(this: { id: number }, { path }: { path?: Path }) {
  return { id: this.id, path };
}

function removeLabel({ old, scene }: { old?: Item | null; scene: Scene }) {
  match(Boolean(old), {
    onFalse: constVoid,
    onTrue: scene.commit.bind(scene, { elements: [{ ...old!, isDeleted: true }] }),
  });
}

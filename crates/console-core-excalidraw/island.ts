import type { Drawing, Endpoints, Gestures, Handle, Item, MountOptions, Pair, Path, Person, Picture, Point, Pointer, Selection, Style, Typography } from "./types.ts";
import { reject } from "./reject.ts";
import { font, loadFont, measure, families } from "./text.ts";
// The browser owns presentation, storage callbacks and input. Geometry for newly
// drawn shapes comes from the same transactional editor as Notes.
import { paintSelection, handleAt, transform, aligned, relatedSelection } from "./selection.ts";
import { bindArrow, containers, editVertex, link, connected } from "./links.ts";
import { gestures } from "./gestures.ts";
import { Scene, element, identity, nonce, drawable } from "./scene.ts";
import { bounds, head, hit, paint, picture } from "./canvas.ts";
import { embed } from "./sketch.ts";
export { read } from "./sketch.ts";
export { fromDiagram } from "./diagram.ts";

type Interaction = { preview?: Item[]; original?: Item[]; id?: number } & (
  | { kind: "idle" }
  | { kind: "pinch"; cx: number; cy: number; distance: number }
  | { kind: "laser"; id: number }
  | ({ kind: "pan"; id: number } & Point)
  | { kind: "erase"; id: number; preview: Item[] }
  | { kind: "draw"; id: number; at: Point; tool: string; style: Style; path?: Path }
  | { kind: "move"; id: number; at: Point; original: Item[] }
  | { kind: "marquee"; id: number; at: Point; end: Point }
  | (Handle & Selection & { id: number })
);

const keys: Record<string, string> = {
  v: "select",
  h: "hand",
  r: "rectangle",
  d: "diamond",
  o: "ellipse",
  a: "arrow",
  l: "line",
  p: "pen",
  t: "text",
  f: "frame",
  e: "erase",
  k: "laser",
};
const tools = Object.values(keys);
const labels: Record<string, string> = {
  en: "Select Hand Rectangle Diamond Ellipse Arrow Line Pen Text Frame Eraser Undo Redo Image Clear Search Help",
  de: "Auswahl Hand Rechteck Raute Ellipse Pfeil Linie Stift Text Rahmen Radierer Rückgängig Wiederholen Bild Leeren Suche Hilfe",
  fr: "Sélection Main Rectangle Losange Ellipse Flèche Ligne Crayon Texte Cadre Gomme Annuler Rétablir Image Effacer Rechercher Aide",
  nl: "Selecteren Hand Rechthoek Ruit Ellips Pijl Lijn Pen Tekst Kader Gum Ongedaan Opnieuw Afbeelding Wissen Zoeken Hulp",
};

export function mount(options: MountOptions) {
  const events = new AbortController();
  const { signal } = events;
  const root = document.createElement("section");
  root.style.cssText =
    "position:relative;width:100%;height:100%;overflow:hidden;isolation:isolate;font:14px system-ui";
  options.element.append(root);
  const unmount = () => {
    events.abort();
    root.remove();
  };
  gestures(options.wasm, signal)
    .then((editor) => {
      if (!signal.aborted) open(options, root, editor, signal, unmount);
    })
    .catch((error) => {
      if (!signal.aborted) {
        root.textContent = error.message;
        options.failed?.(error);
      }
    });
  return unmount;
}

function open(
  options: MountOptions,
  root: HTMLElement,
  editor: Gestures,
  signal: AbortSignal,
  unmount: () => void,
) {
  const writer = options.mode === "drawing";
  const scene = new Scene(options.elements, options.mode);
  const files = new Map<string, Picture>(),
    images = new Map<string, HTMLImageElement>();
  const labelsHere = (labels[options.language?.split("-")[0] ?? "en"] ?? labels.en).split(" ");
  const controls = new Map<string, HTMLButtonElement>();
  function on<K extends keyof HTMLElementEventMap>(
    target: HTMLElement, key: K, fn: (event: HTMLElementEventMap[K]) => void,
  ) {
    target.addEventListener(key, fn, { signal });
  }
  function add<K extends keyof HTMLElementTagNameMap>(tag: K, parent: HTMLElement, css: string) {
    const node = document.createElement(tag);
    node.style.cssText = css;
    parent.append(node);
    return node;
  }
  const canvas = add(
    "canvas",
    root,
    "position:absolute;inset:0;width:100%;height:100%;touch-action:none;outline:none",
  );
  canvas.tabIndex = 0;
  canvas.className = "interactive";
  canvas.setAttribute("aria-label", "Drawing");
  const ctx = canvas.getContext("2d")!;
  // The drawing's dark-mode filter must leave the host's UI colors intact.
  const overlay = add("canvas", root, "position:absolute;inset:0;width:100%;height:100%;pointer-events:none");
  overlay.setAttribute("aria-hidden", "true");
  const ui = overlay.getContext("2d")!;
  const chrome = "background:var(--panel,Canvas);color:var(--text,CanvasText)";
  const warning = add(
    "output",
    root,
    "position:absolute;bottom:10px;right:10px;" + chrome,
  );
  const strip =
    "position:absolute;display:flex;align-items:center;gap:4px;padding:5px;border:1px solid var(--edge,ButtonBorder);border-radius:10px;overflow-x:auto;" + chrome;
  const bar = add(
    "div",
    root,
    strip + ";top:10px;left:50%;transform:translateX(-50%);width:max-content;max-width:95%",
  );
  bar.setAttribute("role", "toolbar");
  const properties = add("div", root, strip + ";bottom:62px;left:10px;max-width:92%;display:none");
  const navigation = add("div", root, strip + ";bottom:10px;left:10px;max-width:92%");
  let panel = bar;
  let space = false;
  const touches = new Map<number, Point>();
  const popup = add(
    "div",
    root,
    "display:none;position:absolute;top:62px;left:10px;padding:10px;border-radius:6px;max-width:90%;" + chrome,
  );
  let tool = writer ? "select" : "hand",
    state: Interaction = { kind: "idle" },
    selected = new Set<string>();
  let laser: Point | null = null;
  let people: Person[] = [],
    background = "#ffffff",
    zoom = 1,
    x = 0,
    y = 0,
    theme = options.theme;
  let editing: HTMLTextAreaElement | null = null;
  const typography: Typography = { fontFamily: 5, fontSize: 20, textAlign: "left" };
  const requested = new Set<number>();
  function request(id = 1) {
    if (requested.has(id)) return;
    requested.add(id);
    loadFont(id)?.then(() => {
      if (!signal.aborted) render();
    });
  }
  const endpoints: Endpoints = { startArrowhead: null, endArrowhead: "arrow" };
  const endpointFields = new Map<keyof Endpoints, HTMLSelectElement>();
  const style = {
    strokeColor: "#1e1e1e",
    strokeWidth: 2,
    backgroundColor: "transparent",
    fillStyle: "solid",
    strokeStyle: "solid",
    opacity: 100,
  };
  const point = (e: MouseEvent) => {
    const rect = canvas.getBoundingClientRect();
    return {
      x: Math.round((e.clientX - rect.left - x) / zoom),
      y: Math.round((e.clientY - rect.top - y) / zoom),
    };
  };
  const chosen = () => reject(scene.visible, (e) => !drawable(e) || !selected.has(e.id) || e.locked);
  const containerAt = (at: Point) =>
    scene.visible.findLast(
      (shape) => drawable(shape) && !shape.locked && containers.includes(shape.type) &&
        hit(ctx, shape, at, 8 / zoom),
    );
  const target = (p: Point) =>
    scene.visible.findLast((e) => drawable(e) && !e.locked && hit(ctx, e, p, 5 / zoom));
  const changed = (patch: Partial<Item>) => {
    scene.commit(chosen().map((e) => ({ ...e, ...patch })));
    render();
  };
  function fit(items = scene.visible) {
    const box = bounds(reject(items, (e) => !drawable(e)));
    zoom = Math.min(
      1,
      Math.max(
        0.01,
        Math.min((canvas.clientWidth - 60) / box.w, (canvas.clientHeight - 110) / box.h),
      ),
    );
    x = canvas.clientWidth / 2 - (box.x + box.w / 2) * zoom;
    y = canvas.clientHeight / 2 + 25 - (box.y + box.h / 2) * zoom;
    render();
  }
  function magnify(factor: number, cx = canvas.clientWidth / 2, cy = canvas.clientHeight / 2) {
    const next = Math.min(30, Math.max(0.01, zoom * factor));
    x = cx - ((cx - x) * next) / zoom;
    y = cy - ((cy - y) * next) / zoom;
    zoom = next;
    render();
  }
  function spotlight(p: Point, color: string) {
    ui.fillStyle = color;
    ui.beginPath();
    ui.arc(p.x, p.y, 5 / zoom, 0, Math.PI * 2);
    ui.fill();
  }

  function render() {
    const ratio = window.devicePixelRatio || 1;
    const width = Math.round(canvas.clientWidth * ratio),
      height = Math.round(canvas.clientHeight * ratio);
    if (canvas.width !== width || canvas.height !== height) {
      overlay.width = canvas.width = width;
      overlay.height = canvas.height = height;
    }
    ctx.resetTransform();
    ctx.fillStyle = background;
    ctx.fillRect(0, 0, width, height);
    ctx.scale(ratio, ratio);
    ctx.translate(x, y);
    ctx.scale(zoom, zoom);
    const updated = state.preview?.length
      ? connected(reject(scene.visible, (e) => !drawable(e)), state.preview)
      : [];
    const preview = new Map(updated.map((e) => [e.id, e]));
    const items = reject(
      reject(scene.visible, (e) => !drawable(e)).map((e) => preview.get(e.id) ?? e),
      (e) => e.isDeleted,
    );
    warning.textContent = scene.visible.some((e) => !drawable(e))
      ? "Unsupported elements preserved but hidden"
      : "";
    for (const item of items) if (item.type === "text") request(item.fontFamily);
    paint(ctx, items, images);
    const arrow = items.find((e) => e.type === "arrow" && selected.has(e.id) && !e.locked);
    for (const [name, field] of endpointFields) {
      field.hidden = !arrow && tool !== "arrow";
      field.value = (arrow ?? endpoints)[name] ?? "";
    }
    root.style.colorScheme = theme;
    const css = getComputedStyle(root);
    const accent = css.getPropertyValue("--pink").trim() || "Highlight";
    const ink = css.getPropertyValue("--night").trim() || "HighlightText";
    const laserColor = css.getPropertyValue("--coral").trim() || accent;
    ui.resetTransform();
    ui.clearRect(0, 0, width, height);
    ui.setTransform(ctx.getTransform());
    ui.strokeStyle = accent;
    ui.lineWidth = 1 / zoom;
    paintSelection(
      ui,
      reject(items, (e) => !selected.has(e.id) || e.locked),
      zoom,
      ink,
    );
    if (state.kind === "marquee") {
      const { at, end } = state;
      ui.strokeRect(at.x, at.y, end.x - at.x, end.y - at.y);
    }
    if (state.kind === "draw" && state.path) {
      const { points } = state.path;
      const previewStyle = state.style;
      ctx.save();
      ctx.lineWidth = previewStyle.strokeWidth;
      ctx.strokeStyle = previewStyle.strokeColor;
      ctx.globalAlpha = previewStyle.opacity / 100;
      if (previewStyle.strokeStyle === "dashed") ctx.setLineDash([9, 7]);
      if (previewStyle.strokeStyle === "dotted") ctx.setLineDash([1, 5]);
      ctx.beginPath();
      if (state.tool === "arrow" && points.length >= 2) {
        const [a, b] = points.map<Pair>((p) => [p.x, p.y]);
        ctx.moveTo(...a);
        ctx.lineTo(...b);
        ctx.stroke();
        head(ctx, previewStyle.startArrowhead, a, b);
        head(ctx, previewStyle.endArrowhead, b, a);
      } else {
        for (const p of points) ctx.lineTo(p.x, p.y);
        ctx.stroke();
      }
      ctx.restore();
    }
    if (laser) spotlight(laser, laserColor);
    for (const { pointer, name } of people) {
      if (pointer.tool === "laser") {
        spotlight(pointer, laserColor);
        continue;
      }
      ui.fillStyle = accent;
      ui.beginPath();
      ui.arc(pointer.x, pointer.y, (pointer.button === "down" ? 7 : 4) / zoom, 0, Math.PI * 2);
      ui.fill();
      ui.font = 13 / zoom + "px sans-serif";
      ui.fillText(name, pointer.x + 8 / zoom, pointer.y);
    }
    canvas.style.filter = theme === "dark" ? "invert(93%) hue-rotate(180deg)" : "";
    for (const [name, button] of controls) {
      button.setAttribute("aria-pressed", String(name === tool));
      button.style.background = name === tool ? "var(--pink,Highlight)" : "transparent";
      button.style.color = name === tool ? "var(--night,HighlightText)" : "inherit";
    }
  }

  function cancel() {
    laser = null;
    if (state.kind === "draw") editor.cancel();
    state = { kind: "idle" };
    render();
  }
  function showMessage(message: string) {
    popup.textContent = message;
    popup.style.display = "block";
  }
  function choose(name: string) {
    cancel();
    tool = name;
    if (name === "text") request(typography.fontFamily);
    selected.clear();
    canvas.style.cursor = name === "hand" ? "grab" : name === "select" ? "default" : "crosshair";
    popup.style.display = "none";
    canvas.focus();
    render();
  }
  function added({ pictures }: { pictures: Picture[] }) {
    for (const file of pictures) {
      if (
        typeof file?.id !== "string" ||
        typeof file.dataURL !== "string" ||
        !/^data:image\/(png|jpeg|gif|webp|svg\+xml|avif)[;,]/i.test(file.dataURL)
      )
        continue;
      files.set(file.id, file);
      const image = new Image();
      on(image, "load", render);
      image.src = file.dataURL;
      images.set(file.id, image);
    }
  }
  async function insert(file: File | undefined, at: Point) {
    if (!writer || !file?.type.startsWith("image/")) return;
    const reader = new FileReader();
    const url = await new Promise<string>((resolve, reject) => {
      reader.onload = () => resolve(reader.result as string);
      reader.onerror = () => reject(reader.error);
      reader.readAsDataURL(file);
    });
    if (signal.aborted) return;
    const id = identity();
    added({ pictures: [{ id, dataURL: url, mimeType: file.type, created: Date.now() }] });
    const image = images.get(id);
    if (!image) return;
    await image.decode();
    if (signal.aborted) return;
    const scale = Math.min(1, 600 / Math.max(image.naturalWidth, image.naturalHeight));
    scene.commit([
      element("image", at.x, at.y, image.naturalWidth * scale, image.naturalHeight * scale, {
        fileId: id,
        status: "saved",
        scale: [1, 1],
        crop: null,
        strokeColor: "transparent",
      }),
    ]);
    render();
  }

  function label(at: Point, old?: Item | null, container?: Item | null) {
    if (!writer) return;
    const pos = old ?? at;
    const input = add(
      "textarea",
      root,
      "position:absolute;min-width:120px;min-height:44px;resize:both",
    );
    editing = input;
    input.style.left = pos.x * zoom + x + "px";
    input.style.top = pos.y * zoom + y + "px";
    request(old?.fontFamily ?? typography.fontFamily);
    input.style.font = font(old ?? typography, zoom);
    input.style.textAlign = old?.textAlign ?? typography.textAlign;
    input.value = old?.originalText ?? old?.text ?? "";
    function finish(save: boolean) {
      if (editing !== input) return;
      editing = null;
      input.remove();
      if (save && (!old || scene.get(old.id) === old)) {
        const text = input.value;
        if (text.trim()) {
          const shape =
            old ??
            element("text", pos.x, pos.y, 1, 1, {
              ...typography,
              textAlign: container ? "center" : typography.textAlign,
              verticalAlign: "top",
              autoResize: true,
              containerId: null,
              lineHeight: 1.25,
              strokeColor: style.strokeColor,
              opacity: style.opacity,
            });
          const item = measure(
            ctx,
            { ...shape, text, originalText: text },
            container ?? scene.get(shape.containerId),
          );
          if (container && scene.get(container.id) !== container) return;
          scene.commit(container ? [item, link(container, item)] : [item]);
        } else if (old) scene.commit([{ ...old, isDeleted: true }]);
      }
      canvas.focus();
      render();
    }
    input.onblur = () => finish(true);
    input.onkeydown = (e) => {
      if (e.isComposing) return;
      if (e.key === "Escape" || (e.key === "Enter" && !e.shiftKey)) {
        e.preventDefault();
        finish(e.key !== "Escape");
      }
    };
    input.focus();
    input.select();
  }

  function pointer(e: PointerEvent, button: Pointer["button"]) {
    const p = point(e);
    options.pointed({ pointer: { ...p, button, tool: tool === "laser" ? "laser" : "pointer" } });
    return p;
  }
  on(canvas, "pointerdown", (e) => {
    if (e.pointerType === "touch") {
      touches.set(e.pointerId, { x: e.clientX, y: e.clientY });
      if (touches.size > 1) {
        e.preventDefault();
        canvas.setPointerCapture(e.pointerId);
        cancel();
        state = { kind: "pinch", ...pinch() };
        return;
      }
    }
    if (state.kind !== "idle" || e.button === 2) return;
    e.preventDefault();
    canvas.focus();
    canvas.setPointerCapture(e.pointerId);
    const at = pointer(e, "down"),
      id = e.pointerId;
    if (tool === "laser") {
      laser = at;
      state = { kind: "laser", id };
    } else if (!writer || tool === "hand" || e.button === 1 || space) {
      state = { kind: "pan", id, x: x - e.clientX, y: y - e.clientY };
    } else if (tool === "text") {
      const current = target(at);
      label(at, current?.type === "text" ? current : null);
    } else if (tool === "erase") {
      state = { kind: "erase", id, preview: [] };
      move(e);
    } else if (tool === "select") {
      const touched = target(at);
      const current = scene.get(touched?.containerId) ?? touched;
      const handle = handleAt(chosen(), at, zoom);
      if (handle) {
        state = { ...handle, id };
      } else if (current) {
        if (!selected.has(current.id) && !e.shiftKey) selected.clear();
        const toggle = e.shiftKey && selected.has(current.id);
        for (const key of relatedSelection(reject(scene.visible, (e) => !drawable(e)), [current.id])) {
          if (toggle) selected.delete(key);
          else selected.add(key);
        }
        state = { kind: "move", id, at, original: chosen() };
      } else {
        if (!e.shiftKey) selected.clear();
        state = { kind: "marquee", id, at, end: at };
      }
    } else {
      state = {
        kind: "draw",
        tool,
        id,
        at,
        style: tool === "arrow" ? { ...style, ...endpoints } : { ...style },
      };
      editor.start(
        tool,
        {
          stroke: parseInt(style.strokeColor.slice(1), 16),
          fill:
            style.backgroundColor === "transparent"
              ? null
              : parseInt(style.backgroundColor.slice(1), 16),
          width: Math.round(style.strokeWidth),
        },
        at,
        (path) => {
          if (state.kind !== "draw" || state.id !== id) return;
          state.path = path;
          render();
        },
      );
    }
    render();
  });

  function pinch() {
    const [a, b] = touches.values();
    const rect = canvas.getBoundingClientRect();
    return {
      cx: (a.x + b.x) / 2 - rect.x,
      cy: (a.y + b.y) / 2 - rect.y,
      distance: Math.max(1, Math.hypot(a.x - b.x, a.y - b.y)),
    };
  }

  function move(e: PointerEvent) {
    if (touches.has(e.pointerId)) touches.set(e.pointerId, { x: e.clientX, y: e.clientY });
    if (state.kind === "pinch") {
      const current = pinch();
      x += current.cx - state.cx;
      y += current.cy - state.cy;
      magnify(current.distance / state.distance, current.cx, current.cy);
      state = { kind: "pinch", ...current };
      return;
    }
    if (state.kind === "idle") {
      const at = pointer(e, "up");
      if (tool === "select")
        canvas.style.cursor =
          handleAt(chosen(), at, zoom)?.cursor ?? (target(at) ? "move" : "default");
      return;
    }
    if (state.id !== e.pointerId) return;
    const p = pointer(e, "down");
    if (state.kind === "laser") laser = p;
    else if (state.kind === "pan") {
      x = state.x + e.clientX;
      y = state.y + e.clientY;
    } else if (state.kind === "erase") {
      const item = target(p);
      if (item && !state.preview.some((other) => other.id === item.id))
        state.preview.push({ ...item, isDeleted: true });
    } else if (state.kind === "marquee") {
      state.end = p;
    } else {
      const dx = p.x - state.at.x,
        dy = p.y - state.at.y;
      if (state.kind === "draw") {
        if (e.shiftKey && ["ellipse", "rectangle", "diamond"].includes(tool)) {
          p.y = state.at.y + (Math.sign(dy) || 1) * Math.abs(dx);
        }
        editor.move(p);
      } else if (state.kind === "move") {
        state.preview =
          dx || dy
            ? state.original.map((item) => ({ ...item, x: item.x + dx, y: item.y + dy }))
            : [];
      } else if (state.kind === "vertex" || state.kind === "bend") {
        state.preview = editVertex(state, p, scene, containerAt(p));
      } else if (state.kind === "resize" || state.kind === "rotate") {
        state.preview = transform(state, p, e);
      }
    }
    render();
  }
  on(canvas, "pointermove", move);
  on(canvas, "pointerup", (e) => {
    touches.delete(e.pointerId);
    if (state.kind === "pinch") {
      if (touches.size < 2) cancel();
      return;
    }
    if (state.id !== undefined && state.id !== e.pointerId) return;
    if (state.kind !== "idle") move(e);
    pointer(e, "up");
    laser = null;
    if (state.kind === "draw") {
      const gesture = state;
      const end = point(e);
      canvas.setAttribute("aria-busy", "true");
      editor
        .finish()
        .then((created) => {
          if (!created || signal.aborted) return;
          const item = { ...created, ...gesture.style, id: identity(), seed: nonce() };
          const frame = scene.visible.findLast(
            (f) =>
              f.type === "frame" &&
              item.type !== "frame" &&
              item.x >= f.x &&
              item.y >= f.y &&
              item.x < f.x + f.width &&
              item.y < f.y + f.height,
          );
          if (frame) item.frameId = frame.id;
          if (item.type === "arrow")
            scene.commit(bindArrow(item, containerAt(gesture.at), containerAt(end)));
          else scene.commit([item]);
          render();
        })
        .catch((error) => {
          if (!signal.aborted) showMessage(error instanceof Error ? error.message : String(error));
        })
        .finally(() => {
          if (!editor.busy) canvas.removeAttribute("aria-busy");
        });
    } else if (state.kind === "marquee") {
      const { at, end } = state;
      const available = reject(scene.visible, (e) => !drawable(e));
      const enclosed = [];
      for (const item of available) {
        const box = bounds([item]);
        if (
          !item.locked &&
          box.x >= Math.min(at.x, end.x) &&
          box.y >= Math.min(at.y, end.y) &&
          box.x + box.w <= Math.max(at.x, end.x) &&
          box.y + box.h <= Math.max(at.y, end.y)
        )
          enclosed.push(item.id);
      }
      for (const key of relatedSelection(available, enclosed)) selected.add(key);
    } else if (state.preview?.length) {
      scene.commit(state.preview);
    }
    state = { kind: "idle" };
    render();
  });
  on(canvas, "pointercancel", (e) => {
    touches.clear();
    pointer(e, "up");
    cancel();
  });
  on(canvas, "keyup", (e) => {
    if (e.key === " ") space = false;
  });
  on(canvas, "blur", () => {
    space = false;
  });
  on(canvas, "lostpointercapture", (e) => {
    if (state.id === e.pointerId) cancel();
  });
  on(canvas, "dblclick", (e) => {
    if (tool !== "select") return;
    const at = point(e),
      item = target(at);
    if (!item || item.type === "text") label(at, item);
    else if (containers.includes(item.type)) {
      const existing = scene.visible.find((e) => e.containerId === item.id);
      label(at, existing, existing ? null : item);
    }
  });
  on(canvas, "wheel", (e) => {
    e.preventDefault();
    if (e.ctrlKey || e.metaKey) magnify(Math.exp(-e.deltaY / 300), e.offsetX, e.offsetY);
    else {
      x -= e.deltaX;
      y -= e.deltaY;
      render();
    }
  });
  on(canvas, "dragover", (e) => e.preventDefault());
  on(canvas, "drop", (e) => {
    e.preventDefault();
    void insert(e.dataTransfer?.files[0], point(e)).catch((err) => showMessage(err.message));
  });
  function duplicate(items: Item[]) {
    const ids = new Map(items.map((item) => [item.id, identity()]));
    const groups = new Map<string, string>();
    const copies = items.map((item) => {
      const copy: Item = {
        ...item,
        id: ids.get(item.id)!,
        index: null,
        x: item.x + 20,
        y: item.y + 20,
        frameId: ids.get(item.frameId!) ?? null,
        groupIds: (item.groupIds ?? []).map((id) => {
          if (!groups.has(id)) groups.set(id, identity());
          return groups.get(id)!;
        }),
      };
      if (item.containerId) copy.containerId = ids.get(item.containerId) ?? null;
      if (item.boundElements)
        copy.boundElements = reject(item.boundElements, (b) => !ids.has(b.id))
          .map((b) => ({ ...b, id: ids.get(b.id)! }));
      for (const end of ["startBinding", "endBinding"] as const) {
        const binding = item[end];
        if (binding)
          copy[end] = ids.has(binding.elementId)
            ? { ...binding, elementId: ids.get(binding.elementId)! }
            : null;
      }
      return copy;
    });
    scene.commit(copies);
    selected = new Set(ids.values());
    render();
  }
  async function history(direction: "undo" | "redo") {
    cancel();
    try {
      await editor.settled();
    } catch (error) {
      if (!signal.aborted) showMessage(error instanceof Error ? error.message : String(error));
      return;
    }
    if (signal.aborted) return;
    scene.history(direction);
    selected.clear();
    render();
  }
  function search() {
    popup.replaceChildren();
    popup.style.display = "block";
    const field = add("input", popup, "font:inherit");
    field.type = "search";
    field.placeholder = labelsHere[15];
    on(field, "input", () => {
      const matches = reject(scene.visible, (e) =>
        !String(e.text ?? e.name ?? "")
          .toLowerCase()
          .includes(field.value.toLowerCase()),
      );
      if (matches.length) fit(matches);
    });
    on(field, "keydown", (e) => {
      if (e.key === "Escape") choose(tool);
    });
    field.focus();
  }
  function usedFiles(items: Item[]) {
    const ids = new Set(items.flatMap((e) => (e.type === "image" ? [e.fileId] : [])));
    return Object.fromEntries(reject([...files], ([id]) => !ids.has(id)));
  }
  function copy(e: ClipboardEvent) {
    if (!writer || !selected.size || !e.clipboardData) return;
    e.preventDefault();
    const copied = chosen();
    e.clipboardData.setData(
      "text/plain",
      JSON.stringify({ type: "excalidraw/clipboard", elements: copied, files: usedFiles(copied) }),
    );
    if (e.type === "cut") changed({ isDeleted: true });
  }
  on(canvas, "copy", copy);
  on(canvas, "cut", copy);
  on(canvas, "paste", (e) => {
    if (!writer || !e.clipboardData) return;
    if (e.clipboardData.files.length) {
      e.preventDefault();
      void insert(e.clipboardData.files[0], { x: -x / zoom + 40, y: -y / zoom + 80 }).catch((err) =>
        showMessage(err.message),
      );
      return;
    }
    const text = e.clipboardData.getData("text/plain");
    if (!text) return;
    e.preventDefault();
    let data: (Drawing & { type: string }) | null;
    try {
      data = JSON.parse(text);
    } catch {
      data = null;
    }
    if (data?.type === "excalidraw/clipboard") {
      if (!Array.isArray(data.elements) || !data.elements.every(drawable)) {
        showMessage("Unsupported clipboard drawing");
        return;
      }
      const needed = new Set(data.elements.map((item) => item.fileId));
      added({
        pictures: reject(
          Object.values(data.files ?? {}),
          (file) => !needed.has(file?.id) || files.has(file?.id),
        ),
      });
      duplicate(data.elements);
      return;
    }
    label({ x: (canvas.clientWidth / 2 - x) / zoom, y: (canvas.clientHeight / 2 - y) / zoom });
    if (!editing) return;
    editing.value = text;
    editing.blur();
  });
  on(canvas, "keydown", (e) => {
    const key = e.key.toLowerCase(),
      mod = e.metaKey || e.ctrlKey;
    if (key === " ") space = true;
    else if (key === "escape") choose(writer ? "select" : "hand");
    else if (key === "+" || key === "=") magnify(1.2);
    else if (key === "-") magnify(1 / 1.2);
    else if (e.shiftKey && e.code === "Digit1") fit();
    else if (e.shiftKey && e.code === "Digit2" && chosen().length) fit(chosen());
    else if (mod && key === "0") magnify(1 / zoom);
    else if (mod && key === "f") search();
    else if (key === "k" && !mod) choose("laser");
    else if (!writer) return;
    else if (mod && key === "a")
      selected = new Set(reject(scene.visible, (e) => e.locked).map((e) => e.id));
    else if (mod && key === "z") history(e.shiftKey ? "redo" : "undo");
    else if (mod && key === "y") history("redo");
    else if (mod && key === "d") duplicate(chosen());
    else if (mod && (key === "c" || key === "x")) return;
    else if (mod && (e.code === "BracketLeft" || e.code === "BracketRight")) {
      const raise = e.code === "BracketRight";
      scene.layer(chosen(), e.shiftKey ? (raise ? "front" : "back") : (raise ? "forward" : "backward"));
    } else if (mod && key === "g") {
      const group = identity();
      scene.commit(
        chosen().map((item) => ({
          ...item,
          groupIds: e.shiftKey
            ? (item.groupIds ?? []).slice(0, -1)
            : [...(item.groupIds ?? []), group],
        })),
      );
    } else if (key === "delete" || key === "backspace") changed({ isDeleted: true });
    else if (key.startsWith("arrow")) {
      const step = e.shiftKey ? 10 : 1;
      scene.commit(
        chosen().map((item) => ({
          ...item,
          x: item.x + (key === "arrowright" ? step : key === "arrowleft" ? -step : 0),
          y: item.y + (key === "arrowdown" ? step : key === "arrowup" ? -step : 0),
        })),
      );
    } else if (!mod && Object.hasOwn(keys, key)) choose(keys[key]);
    else return;
    e.preventDefault();
    render();
  });

  function button(name: string, text: string, action: () => void) {
    const node = add(
      "button",
      panel,
      "border:0;border-radius:6px;min-height:32px;min-width:max-content;padding:0 7px;font:inherit;cursor:pointer;background:transparent;color:inherit",
    );
    node.type = "button";
    node.textContent = text;
    node.dataset.action = name;
    on(node, "click", () => {
      canvas.focus();
      action();
    });
    return node;
  }
  function input(title: string, type: string, value: string, change: (value: string) => void) {
    const node = add("input", properties, "width:34px;flex-shrink:0");
    node.type = type;
    node.title = title;
    node.setAttribute("aria-label", title);
    node.value = value;
    on(node, "change", () => change(node.value));
    return node;
  }
  async function textProperty<K extends keyof Typography>(key: K, value: Typography[K]) {
    typography[key] = value;
    const labels = reject(chosen(), (item) => item.type !== "text");
    if (key === "fontFamily") await loadFont(typography.fontFamily);
    if (signal.aborted || typography[key] !== value) return;
    scene.commit(
      reject(labels, (item) => scene.get(item.id) !== item)
        .map((item) => measure(ctx, { ...item, [key]: value }, scene.get(item.containerId))),
    );
    render();
  }
  function property<K extends keyof typeof style>(name: K, value: typeof style[K]) {
    style[name] = value;
    changed({ [name]: value });
  }
  if (writer) {
    tools.forEach((name, i) =>
      controls.set(
        name,
        button(name, name === "laser" ? "Laser" : labelsHere[i], () => choose(name)),
      ),
    );
    button("undo", labelsHere[11], () => history("undo"));
    button("redo", labelsHere[12], () => history("redo"));
    const picker = add("input", root, "display:none");
    picker.type = "file";
    picker.accept = "image/png,image/jpeg,image/gif,image/webp,image/svg+xml";
    on(picker, "change", () => {
      void insert(picker.files?.[0], { x: (40 - x) / zoom, y: (80 - y) / zoom }).catch((err) =>
        showMessage(err.message),
      );
      picker.value = "";
    });
    button("image", labelsHere[13], () => picker.click());
    button("properties", "⚙", () => {
      properties.style.display = properties.style.display === "none" ? "flex" : "none";
    }).setAttribute("aria-label", "Style");
    panel = properties;
    input("Stroke", "color", style.strokeColor, (value) => property("strokeColor", value));
    input("Fill", "color", "#ffffff", (value) => property("backgroundColor", value));
    button("transparent", "∅", () => property("backgroundColor", "transparent"));
    const width = input("Width", "number", "2", (value) =>
      property("strokeWidth", Math.max(1, Math.min(20, Number(value)))),
    );
    width.min = "1";
    width.max = "20";
    input("Opacity", "range", "100", (value) => property("opacity", Number(value)));
    for (const [name, values] of [
      ["strokeStyle", ["solid", "dashed", "dotted"]],
      ["fillStyle", ["solid", "hachure", "cross-hatch"]],
    ] as const) {
      const field = add("select", properties, "font:inherit");
      field.setAttribute("aria-label", name);
      for (const value of values) field.add(new Option(value, value));
      on(field, "change", () => property(name, field.value));
    }
    for (const [name, label] of [
      ["startArrowhead", "Start"],
      ["endArrowhead", "End"],
    ] as const) {
      const field = add("select", properties, "font:inherit");
      endpointFields.set(name, field);
      field.setAttribute("aria-label", label + " arrowhead");
      for (const value of [
        "", "arrow", "bar", "circle", "circle_outline", "triangle", "triangle_outline",
        "diamond", "diamond_outline",
      ] as const) {
        field.add(new Option(label + " (" + (value || "none").replace("_", " ") + ")", value));
      }
      on(field, "change", () => {
        endpoints[name] = field.value || null;
        const arrows = reject(chosen(), (e) => e.type !== "arrow");
        if (arrows.length) scene.commit(arrows.map((e) => ({ ...e, [name]: endpoints[name] })));
        render();
      });
    }
    const family = add("select", properties, "font:inherit");
    family.setAttribute("aria-label", "Font");
    for (const [id, [name]] of families) family.add(new Option(name, String(id)));
    on(family, "change", () => textProperty("fontFamily", Number(family.value)));
    const size = input("Font size", "number", "20", (value) =>
      textProperty("fontSize", Math.max(1, Math.min(512, Number(value)))),
    );
    size.min = "1";
    size.max = "512";
    size.style.width = "4em";
    const alignText = add("select", properties, "font:inherit");
    alignText.setAttribute("aria-label", "Text alignment");
    for (const name of ["left", "center", "right"]) alignText.add(new Option(name, name));
    on(alignText, "change", () => textProperty("textAlign", alignText.value as CanvasTextAlign));
    const alignment = add("select", properties, "font:inherit");
    alignment.setAttribute("aria-label", "Align");
    for (const action of ["Align", "left", "center", "right", "top", "middle", "bottom"])
      alignment.add(new Option(action, action));
    on(alignment, "change", () => {
      if (alignment.selectedIndex && chosen().length > 1)
        scene.commit(aligned(chosen(), alignment.value));
      alignment.selectedIndex = 0;
      render();
    });
    button("rotate", "↻", () => {
      scene.commit(chosen().map((e) => ({ ...e, angle: (e.angle || 0) + Math.PI / 12 })));
      render();
    });
    for (const [action, label, title] of [
      ["back", "⇊", "Send to back"],
      ["backward", "↓", "Send backward"],
      ["forward", "↑", "Bring forward"],
      ["front", "⇈", "Bring to front"],
    ] as const) {
      const layer = button(action, label, () => {
        scene.layer(chosen(), action);
        render();
      });
      layer.title = title;
      layer.setAttribute("aria-label", title);
    }
    input("Canvas", "color", background, (value) => {
      background = value;
      render();
    });
    button("clear", labelsHere[14], () => {
      if (window.confirm(labelsHere[14] + "?")) {
        scene.commit(scene.visible.map((e) => ({ ...e, isDeleted: true })));
        render();
      }
    });
  }
  if (!writer) {
    controls.set(
      "hand",
      button("hand", labelsHere[1], () => choose("hand")),
    );
    controls.set(
      "laser",
      button("laser", "Laser", () => choose("laser")),
    );
  }
  panel = navigation;
  button("out", "−", () => magnify(1 / 1.2));
  button("in", "+", () => magnify(1.2));
  button("fit", "⛶", () => fit());
  button("search", labelsHere[15], search);
  button("help", labelsHere[16], () => {
    popup.style.display = popup.style.display === "none" ? "block" : "none";
    popup.textContent = Object.keys(keys)
      .map((key, i) => key.toUpperCase() + " " + (key === "k" ? "Laser" : labelsHere[i]))
      .join(", ");
  });

  added(options);
  const observer = new ResizeObserver(render);
  observer.observe(canvas);
  signal.addEventListener("abort", () => observer.disconnect(), { once: true });
  fit();
  options.opened({
    island: {
      added,
      unmount,
      pictures: () => Array.from(files.values()),
      elements: () => scene.all,
      collaborated({ people: next }) {
        people = next;
        render();
      },
      reconciled({ elements }) {
        scene.receive(elements);
        if (
          (state.original ?? state.preview)?.some((e) => {
            const latest = scene.get(e.id);
            return latest?.version !== e.version || latest.versionNonce !== e.versionNonce;
          })
        )
          cancel();
        render();
      },
      rethemed({ theme: next }) {
        theme = next;
        render();
      },
      async picture({ side }) {
        await editor.settled();
        return picture(scene.visible, images, background, side);
      },
      async sketch() {
        await editor.settled();
        const elements = scene.visible;
        const appState = { viewBackgroundColor: background };
        const data = {
          type: "excalidraw",
          version: 2,
          source: "legion-go",
          elements,
          appState,
          files: usedFiles(elements),
        };
        return embed(await picture(elements, images, background), data);
      },
    },
  });
}

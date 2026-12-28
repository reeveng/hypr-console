/** This module runs in the intercepted test page so Playwright can share the same drawing across actions. */
import type { Island, Item, MountOptions, Picture, Pointer } from "../types.ts";
import type { mount as mountDrawing, fromDiagram, read } from "../island.ts";

type Adapter = { mount: typeof mountDrawing; fromDiagram: typeof fromDiagram; read: typeof read };
type AdapterName = "legion" | "orbit";
type Snapshot = { elements: Item[]; pictures: Picture[] };
type Mount = { lib: Adapter; initial?: Partial<Snapshot>; mode?: MountOptions["mode"] };
const MOUNT_TIMEOUT_MS = 15_000;

function load({ url }: { url: string }): Promise<Adapter> {
  return import(url);
}

const legion = await load({ url: "/island.mjs" });
const orbit = await load({ url: "/orbit/drawing-island.js" });
const adapters = { legion, orbit };
const peers = { legion: orbit, orbit: legion };
let lastPointer: Partial<Pointer> = {};
let roundtrip: Snapshot = { elements: [], pictures: [] };
let current = await openIsland({ lib: legion });

function opened(this: PromiseWithResolvers<Island>, { island }: { island: Island }) {
  this.resolve(island);
}

function pointed({ pointer }: { pointer: Pointer }) {
  lastPointer = pointer;
}

function expired({ reject }: PromiseWithResolvers<Island>) {
  reject(new Error("mount timeout"));
}

async function openIsland({ lib, initial = {}, mode = "drawing" }: Mount) {
  const pending = Promise.withResolvers<Island>();
  const timer = setTimeout(expired, MOUNT_TIMEOUT_MS, pending);

  lastPointer = {};

  try {
    lib.mount({
      element: document.querySelector<HTMLElement>("#draw")!,
      elements: [],
      pictures: [],
      ...initial,
      failed: pending.reject,
      language: "en",
      mode,
      opened: opened.bind(pending),
      pointed,
      theme: "light",
    });

    return await pending.promise;
  } finally {
    clearTimeout(timer);
  }
}

async function mount({ lib, initial, mode }: Mount) {
  current = await openIsland({ initial, lib, mode });
}

function readType({ type }: Item) {
  return type;
}

function size({ height, width }: Item) {
  return [Math.round(width), Math.round(height)];
}

function deleted({ isDeleted }: Item) {
  return isDeleted;
}

function textItem({ type }: Item) {
  return type === "text";
}

function imageItem({ type }: Item) {
  return type === "image";
}

function matchesLabel({ text }: Item) {
  return text === "A --> B";
}

function snapshotReport({ elements, pictures }: Snapshot) {
  const { text, fontFamily } = elements.find(textItem) ?? {};

  return [elements.map(readType), text, pictures.length, fontFamily];
}

async function readCaption({ lib, sketch }: { lib: Adapter; sketch: Blob }) {
  const { elements } = await lib.read({ sketch });
  const { text } = elements.find(textItem) ?? {};

  return text;
}

function deletionStatus({ isDeleted }: Item) {
  return String(isDeleted);
}

function visible({ elements }: { elements: Item[] }) {
  const groups = Object.groupBy(elements, deletionStatus);

  return (groups.false ?? []).map(readType);
}

function canvasIdle() {
  return document.querySelector("canvas.interactive:not([aria-busy=true])");
}

function elementTypes() {
  return current.elements().map(readType);
}

function dimensions() {
  return current.elements().map(size);
}

function resizeUndone() {
  const originalWidth = 110;
  const [rectangle] = current.elements();

  return Number(rectangle.width === originalWidth);
}

async function peerUpdate() {
  const [before] = current.elements();
  const revisions = 2;
  const side = 128;

  current.reconciled({ elements: [{ ...before, version: before.version + revisions, x: 800 }] });
  current.reconciled({ elements: [before] });
  current.collaborated({
    people: [
      { id: "peer", name: "Bram", pointer: { button: "down", tool: "pointer", x: 50, y: 50 } },
    ],
  });
  current.rethemed({ theme: "dark" });
  const result = await current.picture({ side });

  const [updated] = current.elements();

  const { button } = lastPointer;

  return [updated.x, button, result.width <= side, result.height <= side];
}

function deletions() {
  return current.elements().map(deleted);
}

function focusedElement() {
  const { tagName } = document.activeElement ?? {};

  return tagName;
}

async function dropImage() {
  const surface = document.querySelector("canvas.interactive")!;
  const png = document.createElement("canvas");

  png.setAttribute("width", "20");
  png.setAttribute("height", "20");
  const dt = new DataTransfer();
  const encoded = Promise.withResolvers<Blob | null>();

  png.toBlob(encoded.resolve, "image/png");
  const blob = await encoded.promise;
  const file = new File([blob!], "orbit.png", { type: "image/png" });

  dt.items.add(file);
  surface.dispatchEvent(
    new DragEvent("drop", { bubbles: true, clientX: 480, clientY: 200, dataTransfer: dt }),
  );
}

function hasImage() {
  return current.elements().find(imageItem);
}

async function roundTripImage() {
  const png = await current.sketch();
  const result = await orbit.read({ sketch: png });

  current.unmount();
  await mount({ initial: result, lib: orbit });
  const exported = await current.sketch();

  roundtrip = await legion.read({ sketch: exported });
  current.unmount();

  return [result, roundtrip].map(snapshotReport);
}

async function readSvg() {
  const scene = JSON.stringify({
    elements: roundtrip.elements,
    files: {},
    type: "excalidraw",
    version: 2,
  });
  const bytes = await new Response(
    new Blob([scene]).stream().pipeThrough(new CompressionStream("deflate")),
  ).arrayBuffer();
  const encoded = String.fromCodePoint(...new Uint8Array(bytes));
  const content = btoa(
    JSON.stringify({
      compressed: true,
      encoded,
      encoding: "bstring",
      version: "1",
    }),
  );
  const sketch = new Blob(
    [
      '<svg xmlns="http://www.w3.org/2000/svg"><metadata><!-- payload-type:application/vnd.excalidraw+json --><!-- payload-version:2 --><!-- payload-start -->',
      content,
      "<!-- payload-end --></metadata></svg>",
    ],
    { type: "image/svg+xml" },
  );

  return Promise.all([readCaption({ lib: legion, sketch }), readCaption({ lib: orbit, sketch })]);
}

function openReader() {
  return mount({ initial: roundtrip, lib: legion, mode: "reading" });
}

function elementCount() {
  return current.elements().length;
}

function unmount(): undefined {
  current.unmount();
}

function simpleDiagram() {
  return legion.fromDiagram({ source: "flowchart LR\nDoor --> Hall" });
}

async function roundTripSelection({ elements }: { elements: Item[] }) {
  await mount({ initial: { elements }, lib: orbit });
  const reopened = await legion.read({ sketch: await current.sketch() });

  current.unmount();

  return reopened.elements;
}

function compareText(first: string | undefined, second: string | undefined) {
  return String(first).localeCompare(String(second));
}

function caption({ originalText, text }: Item) {
  return originalText ?? text;
}

function diagramReport({ elements, pictures }: Snapshot) {
  const { text = [] } = Object.groupBy(elements, readType);
  const captions = text.map(caption).toSorted(compareText);

  return [elements.map(readType).toSorted(), captions, pictures.length];
}

async function summarize({ lib, sources }: { lib: Adapter; sources: string[] }) {
  const jobs = [];

  for (const source of sources) {
    jobs.push(lib.fromDiagram({ source }));
  }

  const results = await Promise.all(jobs);

  return results.map(diagramReport);
}

function diagramSummary() {
  const sources = [
    "flowchart LR\nDoor --> Hall",
    "flowchart TD\nA[Start] --> B{Check}\nB -->|yes| C[Done]\nB -->|no| D[Retry]",
    "sequenceDiagram\nAlice->>Bob: Hello\nBob-->>Alice: Hello",
  ];

  return Promise.all([summarize({ lib: legion, sources }), summarize({ lib: orbit, sources })]);
}

async function embeddedDiagram({ diagramSource }: { diagramSource: string }) {
  const chart = await legion.fromDiagram({ source: diagramSource });

  await mount({ initial: chart, lib: legion });
  const imported = await orbit.read({ sketch: await current.sketch() });

  current.unmount();
  await mount({ initial: imported, lib: orbit });
  const reopened = await legion.read({ sketch: await current.sketch() });

  current.unmount();

  const [picture] = reopened.pictures;
  const [first] = reopened.elements;

  const { mermaid } = first.customData ?? {};

  return [reopened.elements.map(readType), picture.mimeType, mermaid];
}

async function convertFlow() {
  const flow = await legion.fromDiagram({ source: 'flowchart LR\nA["A --> B"] --> B((Done))' });

  await mount({ initial: flow, lib: legion });
  const reopened = await orbit.read({ sketch: await current.sketch() });

  current.unmount();

  return [reopened.elements.map(readType).toSorted(), reopened.elements.some(matchesLabel)];
}

function openDrawing() {
  return mount({ lib: legion });
}

function hasArrow() {
  const expectedArrows = 1;

  const items = current.elements();

  return Number(items.length === expectedArrows);
}

async function readArrow() {
  const imported = await orbit.read({ sketch: await current.sketch() });

  current.unmount();
  const [arrow] = imported.elements;

  return [arrow.startArrowhead, arrow.endArrowhead, arrow.strokeStyle, arrow.points];
}

function openAdapter({ adapterName }: { adapterName: AdapterName }) {
  return mount({ lib: adapters[adapterName] });
}

function visibleTypes() {
  return visible({ elements: current.elements() });
}

async function reopenWithPeer({ adapterName }: { adapterName: AdapterName }) {
  const peer = peers[adapterName];
  const snapshot = await peer.read({ sketch: await current.sketch() });

  current.unmount();
  await mount({ initial: snapshot, lib: peer });
  const back = await adapters[adapterName].read({ sketch: await current.sketch() });

  current.unmount();

  return visible({ elements: back.elements });
}

export const probes = {
  canvasIdle,
  convertFlow,
  deletions,
  diagramSummary,
  dimensions,
  dropImage,
  elementCount,
  elementTypes,
  embeddedDiagram,
  focusedElement,
  hasArrow,
  hasImage,

  openAdapter,
  openDrawing,
  openReader,
  peerUpdate,
  readArrow,
  readSvg,
  reopenWithPeer,
  resizeUndone,
  roundTripImage,
  roundTripSelection,
  simpleDiagram,
  unmount,
  visibleTypes,
};

/** Run on a fresh page supplied by Orbit's browser test environment. All requests are intercepted locally. No Orbit account or server is used. */
import { promise, all, runPromise } from "effect/Effect";
import type { UnionToIntersection } from "effect/Types";
import { value, when, exhaustive } from "effect/Match";
import { isUnknown } from "effect/Predicate";
import { match } from "effect/Boolean";
import { drawing, parseJson } from "../sketch.ts";
import { decision, differentType, reject } from "../reject.ts";
import { constant, type FunctionN, constNull } from "effect/Function";
import path from "node:path";
import { access, readFile } from "node:fs/promises";
import { stripTypeScriptTypes } from "node:module";
import assert from "node:assert/strict";
import { createEditor } from "../editor.ts";

import { withInput } from "../inputs.ts";
import type { probes } from "./browser.ts";
import type { Item, Point } from "../types.ts";

type PageErrorEvent = "pageerror";
type ButtonRole = "button";
declare global {
  var drawingProbes: typeof probes;
}
type BrowserCall<Args extends unknown[] = [], Output = void> = FunctionN<Args, Promise<Output>>;
type Locator = {
  click: BrowserCall<[options?: { position: Point }]>;
  dragTo: BrowserCall<[target: Locator, options: { sourcePosition: Point; targetPosition: Point }]>;
  selectOption: BrowserCall<[value: string], unknown>;
};
type Route = {
  request: () => { url: () => string };
  abort: BrowserCall;
  fulfill: BrowserCall<
    [
      response: {
        path?: string;
        body?: string;
        contentType?: string;
        headers?: Record<string, string>;
      },
    ]
  >;
};
type Probes = typeof probes;
type Evaluation = {
  [Key in keyof Probes]: BrowserCall<
    [fn: Probes[Key], ...args: Parameters<Probes[Key]>],
    Awaited<ReturnType<Probes[Key]>>
  >;
};
type Evaluate = UnionToIntersection<Evaluation[keyof Evaluation]>;
export type Page = {
  setViewportSize: BrowserCall<[size: { width: number; height: number }]>;
  setDefaultTimeout: FunctionN<[ms: number], void>;
  on: FunctionN<[event: PageErrorEvent, listener: FunctionN<[Error], void>], void>;
  context: () => { route: BrowserCall<[pattern: string, handler: BrowserCall<[Route]>]> };
  goto: BrowserCall<[url: string], unknown>;
  evaluate: Evaluate;
  waitForFunction: BrowserCall<[fn: () => unknown], unknown>;
  locator: FunctionN<[selector: string], Locator>;
  getByLabel: FunctionN<[label: string], Locator>;
  getByRole: FunctionN<[role: ButtonRole, options: { name: string; exact: boolean }], Locator>;
  keyboard: { press: BrowserCall<[key: string]>; insertText: BrowserCall<[text: string]> };
};

const TIMEOUT_MS = 15_000;
const ORBIT_PATH = "/orbit/";
const START_X = 240;
const START_Y = 220;
const WIDTH = 110;
const HEIGHT = 90;
const RESIZED_WIDTH = 150;
const RESIZED_HEIGHT = 110;
const PEER_X = 800;
const PICTURE_COUNT = 1;
const EXCALIFONT = 5;
const ELEMENT_COUNT = 4;
const CORNERS = 2;
const COPIES = 2;
const FIRST = 0;
const SECOND = 1;
const LAST = -1;
const COLUMNS = 4;
const GRID_LEFT = 280;
const GRID_TOP = 180;
const GRID_BOTTOM = 410;
const GRID_STEP = 170;

type Assets = { assets: string; wasm: string };

function errorMessage(this: string[], { message }: Error) {
  this.push(message);
}

function testDocument({ route }: { route: Route }) {
  return route.fulfill({
    body: '<!doctype html><link rel="stylesheet" href="/orbit/index.css"><style>body{margin:0}#draw{height:700px;width:1100px}</style><div id="draw"></div><script nonce="ZHJhd2luZw==">var EXCALIDRAW_ASSET_PATH="/orbit/";</script><script type="module" nonce="ZHJhd2luZw==">import {probes} from "/browser.mjs";globalThis.drawingProbes=probes;</script>',
    contentType: "text/html",
    headers: {
      "Content-Security-Policy":
        "default-src 'self'; base-uri 'self'; frame-ancestors 'self'; img-src 'self' data: blob:; media-src 'self' blob:; object-src 'none'; script-src 'self' 'nonce-ZHJhd2luZw=='; style-src 'self' 'unsafe-inline'",
    },
  });
}

async function testModule({ route }: { route: Route }) {
  const source = await readFile(new URL("browser.ts", import.meta.url), "utf8");

  return route.fulfill({ body: stripTypeScriptTypes(source), contentType: "text/javascript" });
}

async function localAsset({ route, file, assets, wasm }: Assets & { route: Route; file: string }) {
  const base = path.dirname(wasm);
  const mermaid = path.join(base, "console_core_excalidraw_mermaid.wasm");
  const src = value(file).pipe(
    when("/console_core_excalidraw.wasm", constant(wasm)),
    when("/console_core_excalidraw_mermaid.wasm", constant(mermaid)),
    when(isUnknown, resolveModule.bind(globalThis, { assets, base, file })),
    exhaustive,
  );

  try {
    await access(src);
  } catch {
    return route.abort();
  }

  const options = match(file.endsWith(".mjs"), {
    onFalse: constant({}),
    onTrue: constant({ contentType: "text/javascript" }),
  });

  return route.fulfill({ ...options, path: src });
}

function resolveModule({ file, base, assets }: { file: string; base: string; assets: string }) {
  const local = file.startsWith(ORBIT_PATH);
  const root = match(local, { onFalse: constant(base), onTrue: constant(assets) });
  const prefix = match(local, { onFalse: constant("/"), onTrue: constant(ORBIT_PATH) });

  return path.resolve(root, file.slice(prefix.length));
}

function routeRequest(this: Assets, { route }: { route: Route }) {
  const { hostname, pathname: file } = new URL(route.request().url());

  return value({ file, local: hostname === "test.local" }).pipe(
    when({ local: false }, route.abort.bind(route)),
    when({ file: "/" }, testDocument.bind(globalThis, { route })),
    when({ file: "/browser.mjs" }, testModule.bind(globalThis, { route })),
    when(isUnknown, localAsset.bind(globalThis, { ...this, file, route })),
    exhaustive,
  );
}

async function drawShape(
  this: { canvas: Locator; page: Page },
  { key, x = START_X, y = START_Y }: { key: string; x?: number; y?: number },
) {
  const { canvas, page } = this;

  await canvas.click();
  await page.keyboard.press(key);
  await canvas.dragTo(canvas, {
    sourcePosition: { x, y },
    targetPosition: { x: x + WIDTH, y: y + HEIGHT },
  });
  await page.waitForFunction(canvasIdle);
}

export async function compareDrawing({ page, assets, wasm }: Assets & { page: Page }) {
  await page.setViewportSize({ height: 800, width: 1200 });
  const errors: string[] = [];

  page.setDefaultTimeout(TIMEOUT_MS);
  page.on("pageerror", errorMessage.bind(errors));
  const run = routeRequest.bind({ assets, wasm });

  await page.context().route("**/*", withInput({ key: "route", run }));
  await page.goto("https://test.local/");
  await page.waitForFunction(probesReady);
  const canvas = page.locator("canvas.interactive");
  const draw = drawShape.bind({ canvas, page });

  await draw({ key: "r" });
  await draw({ key: "o", x: 500 });
  assert.deepEqual(await page.evaluate(elementTypes), ["rectangle", "ellipse"]);
  await page.keyboard.press("v");
  await canvas.click({ position: { x: 280, y: 260 } });
  await canvas.dragTo(canvas, {
    sourcePosition: { x: 350, y: 310 },
    targetPosition: { x: 390, y: 330 },
  });
  assert.deepEqual(await page.evaluate(dimensions), [
    [RESIZED_WIDTH, RESIZED_HEIGHT],
    [WIDTH, HEIGHT],
  ]);
  await page.keyboard.press("Control+z");
  await page.waitForFunction(resizeUndone);
  const check = await page.evaluate(peerUpdate);

  assert.deepEqual(check, [PEER_X, "up", true, true]);
  await page.keyboard.press("Control+z");
  assert.deepEqual(await page.evaluate(deletions), [false, true]);
  await page.keyboard.press("Control+y");
  await page.keyboard.press("t");
  await canvas.click({ position: { x: 160, y: 450 } });
  assert.equal(await page.evaluate(focusedElement), "TEXTAREA");
  await page.keyboard.insertText("café 🖋");
  await page.keyboard.press("Enter");
  await page.evaluate(dropImage);
  await page.waitForFunction(hasImage);
  const data = await page.evaluate(roundTripImage);

  for (const output of data) {
    assert.deepEqual(output, [
      ["rectangle", "ellipse", "text", "image"],
      "café 🖋",
      PICTURE_COUNT,
      EXCALIFONT,
    ]);
  }

  const svgText = await page.evaluate(readSvg);

  assert.deepEqual(svgText, ["café 🖋", "café 🖋"]);
  await page.evaluate(openReader);
  await draw({ key: "r" });
  assert.equal(await page.evaluate(elementCount), ELEMENT_COUNT);
  await page.evaluate(unmount);
  const source = await page.evaluate(simpleDiagram);
  const editor = await createEditor(
    await readFile(wasm),
    JSON.stringify({ elements: source.elements, type: "excalidraw", version: 2 }),
  );
  const selected = editor.edit({ selection: "all" });

  assert.equal(selected.effect, "repaint");
  assert.equal(selected.scene, constNull());
  assert.equal(selected.selection!.length, CORNERS);
  editor.edit({ selection: "group" });
  const copied = editor.edit({ selection: "duplicate" });

  assert.equal(copied.effect, "save");
  const marked = editor.edit({ selection: { end_arrowhead: "diamond_outline" } });
  const moved = editor.edit({ selection: { nudge: { x: 0, y: 180 } } });

  assert.equal(editor.edit("undo").scene, marked.scene);
  assert.equal(editor.edit("undo").scene, copied.scene);
  assert.equal(editor.edit("redo").scene, marked.scene);
  assert.equal(editor.edit("redo").scene, moved.scene);
  editor.close();
  const restored = await page.evaluate(roundTripSelection, {
    elements: drawing({ scene: parseJson({ text: moved.scene! }) }).elements,
  });

  checkSelection({ restored, source: source.elements });
  const summary = await page.evaluate(diagramSummary);

  assert.deepEqual(summary[FIRST], summary[SECOND]);

  const examples = [
    'pie title Languages\n"Rust" : 8\n"Other" : 2',
    "classDiagram\nAnimal <|-- Duck\nAnimal : +int age\nAnimal : +run()\nDuck : +String name",
    "erDiagram\nCUSTOMER ||--o{ ORDER : places\nCUSTOMER {\n string name\n int id PK\n}\nORDER {\n int id PK\n}",
    "stateDiagram-v2\n[*] --> Still\nStill --> Moving : Run\nMoving --> [*]",
  ];

  const checks = examples.map(diagramCheck.bind(page));

  await runPromise(all(checks, { concurrency: 1, discard: true }));

  const converted = await page.evaluate(convertFlow);

  assert.deepEqual(converted, [["arrow", "ellipse", "rectangle", "text", "text"], true]);
  await page.evaluate(openDrawing);
  await canvas.click();
  await page.keyboard.press("a");
  await page.getByRole("button", { exact: true, name: "Style" }).click();
  await page.getByLabel("Start arrowhead").selectOption("circle_outline");
  await page.getByLabel("End arrowhead").selectOption("diamond");
  await page.getByLabel("strokeStyle").selectOption("dashed");
  await canvas.dragTo(canvas, {
    sourcePosition: { x: 300, y: 200 },
    targetPosition: { x: 500, y: 300 },
  });
  await page.waitForFunction(hasArrow);
  await page.keyboard.press("v");
  await canvas.click({ position: { x: 400, y: 250 } });
  await canvas.dragTo(canvas, {
    sourcePosition: { x: 400, y: 250 },
    targetPosition: { x: 400, y: 180 },
  });
  await canvas.dragTo(canvas, {
    sourcePosition: { x: 500, y: 300 },
    targetPosition: { x: 520, y: 330 },
  });
  const ends = await page.evaluate(readArrow);

  const start = { x: 0, y: 0 };
  const bend = { x: 100, y: -20 };
  const end = { x: 220, y: 130 };

  assert.deepEqual(ends, [
    "circle_outline",
    "diamond",
    "dashed",
    [
      [start.x, start.y],
      [bend.x, bend.y],
      [end.x, end.y],
    ],
  ]);
  const drawings = [
    await drawTools({ adapterName: "legion", canvas, page }),
    await drawTools({ adapterName: "orbit", canvas, page }),
  ];

  assert.deepEqual(drawings[FIRST], [
    "rectangle",
    "ellipse",
    "diamond",
    "arrow",
    "line",
    "freedraw",
    "freedraw",
    "frame",
  ]);
  assert.deepEqual(drawings[FIRST], drawings[SECOND]);
  assert.deepEqual(errors, []);
}

function checkSelection({ restored, source }: { restored: Item[]; source: Item[] }) {
  assert.equal(restored.length, source.length * COPIES);
  assert.deepEqual(
    reject({
      discard: differentType({ type: "arrow" }),
      items: restored,
    })
      .map(readArrowhead)
      .toSorted(compareArrowheads),
    ["arrow", "diamond_outline"],
  );
  const groups = new Set(restored.map(outerGroup));

  assert.equal(groups.size, COPIES);

  for (const group of groups) {
    const members = reject({
      discard: outsideGroup.bind({ group }),
      items: restored,
    });
    const ids = new Set(members.map(itemId));
    const arrow = members.find(isArrow);

    assert.ok(arrow);

    for (const binding of [arrow.startBinding, arrow.endBinding]) {
      assert.ok(binding);
      assert.ok(ids.has(binding.elementId));
    }

    for (const label of reject({
      discard: differentType({ type: "text" }),
      items: members,
    })) {
      assert.ok(ids.has(label.containerId!));
    }
  }
}

function outsideGroup(this: { group?: string }, { item }: { item: Item }) {
  return decision({ when: (item.groupIds ?? []).at(LAST) !== this.group });
}

function itemId({ id }: Item) {
  return id;
}

function readArrowhead({ endArrowhead }: Item) {
  return endArrowhead;
}

function compareArrowheads(left: Item["endArrowhead"], right: Item["endArrowhead"]) {
  return String(left).localeCompare(String(right));
}

function outerGroup({ groupIds = [] }: Item) {
  return groupIds.at(LAST);
}

function isArrow({ type }: Item) {
  return type === "arrow";
}

function canvasIdle() {
  return globalThis.drawingProbes.canvasIdle();
}

function elementTypes() {
  return globalThis.drawingProbes.elementTypes();
}

function dimensions() {
  return globalThis.drawingProbes.dimensions();
}

function resizeUndone() {
  return globalThis.drawingProbes.resizeUndone();
}

function peerUpdate() {
  return globalThis.drawingProbes.peerUpdate();
}

function deletions() {
  return globalThis.drawingProbes.deletions();
}

function focusedElement() {
  return globalThis.drawingProbes.focusedElement();
}

function dropImage() {
  return globalThis.drawingProbes.dropImage();
}

function hasImage() {
  return globalThis.drawingProbes.hasImage();
}

function roundTripImage() {
  return globalThis.drawingProbes.roundTripImage();
}

function readSvg() {
  return globalThis.drawingProbes.readSvg();
}

function openReader() {
  return globalThis.drawingProbes.openReader();
}

function elementCount() {
  return globalThis.drawingProbes.elementCount();
}

function unmount(): undefined {
  globalThis.drawingProbes.unmount();
}

function simpleDiagram() {
  return globalThis.drawingProbes.simpleDiagram();
}

function roundTripSelection({ elements }: Parameters<typeof probes.roundTripSelection>[number]) {
  return globalThis.drawingProbes.roundTripSelection({ elements });
}

function diagramSummary() {
  return globalThis.drawingProbes.diagramSummary();
}

function embeddedDiagram({ diagramSource }: Parameters<typeof probes.embeddedDiagram>[number]) {
  return globalThis.drawingProbes.embeddedDiagram({ diagramSource });
}

function convertFlow() {
  return globalThis.drawingProbes.convertFlow();
}

function openDrawing() {
  return globalThis.drawingProbes.openDrawing();
}

function hasArrow() {
  return globalThis.drawingProbes.hasArrow();
}

function readArrow() {
  return globalThis.drawingProbes.readArrow();
}

function openAdapter({ adapterName }: Parameters<typeof probes.openAdapter>[number]) {
  return globalThis.drawingProbes.openAdapter({ adapterName });
}

function visibleTypes() {
  return globalThis.drawingProbes.visibleTypes();
}

function reopenWithPeer({ adapterName }: Parameters<typeof probes.reopenWithPeer>[number]) {
  return globalThis.drawingProbes.reopenWithPeer({ adapterName });
}

function probesReady() {
  return Number(Boolean(globalThis.drawingProbes));
}

async function drawTools({
  adapterName,
  canvas,
  page,
}: {
  adapterName: Parameters<typeof probes.openAdapter>[number]["adapterName"];
  canvas: Locator;
  page: Page;
}) {
  await page.evaluate(openAdapter, { adapterName });

  const shapes = ["r", "o", "d", "a", "l", "p", "f"].map(shapeCheck.bind({ canvas, page }));

  await runPromise(all(shapes, { concurrency: 1, discard: true }));

  const types = await page.evaluate(visibleTypes);
  const reopened = await page.evaluate(reopenWithPeer, { adapterName });

  assert.deepEqual(reopened, types);

  return types;
}

function diagramCheck(this: Page, example: string) {
  return promise(checkDiagram.bind(this, { example }));
}

async function checkDiagram(this: Page, { example }: { example: string }) {
  const embedded = await this.evaluate(embeddedDiagram, { diagramSource: example });

  assert.deepEqual(embedded, [["image"], "image/svg+xml", example]);
}

function shapeCheck(this: { page: Page; canvas: Locator }, key: string, offset: number) {
  const x = GRID_LEFT + (offset % COLUMNS) * GRID_STEP;
  const y = match(offset < COLUMNS, { onFalse: constant(GRID_BOTTOM), onTrue: constant(GRID_TOP) });

  return promise(drawShape.bind(this, { key, x, y }));
}

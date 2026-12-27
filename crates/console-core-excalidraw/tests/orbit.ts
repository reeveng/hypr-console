import { reject } from "../reject.ts";
// Run on a fresh page supplied by Orbit's browser test environment. All
// requests are intercepted locally. No Orbit account or server is used.
import path from "node:path";
import fs from "node:fs";
import assert from "node:assert/strict";
import { createEditor } from "../editor.ts";

import type { Island, Item, MountOptions, Picture, Point, Pointer } from "../types.ts";

type Adapter = typeof import("../island.ts");
type Snapshot = { elements: Item[]; pictures: Picture[] };

// These bindings exist only on the intercepted test page.
declare global {
  var legion: Adapter;
  var orbit: Adapter;
  var current: Island;
  var roundtrip: Snapshot;
  var lastPointer: Pointer | null;
  var mount: (lib: Adapter, initial?: Partial<Snapshot>, mode?: MountOptions["mode"]) => Promise<void>;
}

interface Locator {
  click(options?: { position: Point }): Promise<void>;
  dragTo(target: Locator, options: { sourcePosition: Point; targetPosition: Point }): Promise<void>;
  selectOption(value: string): Promise<unknown>;
  evaluate(fn: (canvas: HTMLElement) => void): Promise<void>;
}
interface Route {
  request(): { url(): string };
  abort(): Promise<void>;
  fulfill(response: { path?: string; body?: string; contentType?: string; headers?: Record<string, string> }): Promise<void>;
}
interface Page {
  setViewportSize(size: { width: number; height: number }): Promise<void>;
  setDefaultTimeout(ms: number): void;
  on(event: "pageerror", listener: (error: Error) => void): void;
  context(): { route(pattern: string, handler: (route: Route) => Promise<void>): Promise<void> };
  goto(url: string): Promise<unknown>;
  evaluate<R>(fn: () => R): Promise<Awaited<R>>;
  evaluate<T, R>(fn: (value: T) => R, value: T): Promise<Awaited<R>>;
  waitForFunction(fn: () => boolean): Promise<unknown>;
  locator(selector: string): Locator;
  getByLabel(label: string): Locator;
  getByRole(role: "button", options: { name: string; exact: boolean }): Locator;
  keyboard: { press(key: string): Promise<void>; insertText(text: string): Promise<void> };
}

export async function compare(page: Page, assets: string, wasm: string) {
  await page.setViewportSize({ width: 1200, height: 800 });
  const errors: string[] = [];
  page.setDefaultTimeout(15000);
  page.on("pageerror", (err) => {
    errors.push(err.message);
    console.log("ERROR", err.message);
  });

  await page.context().route("**/*", async (r) => {
    const url = new URL(r.request().url());
    if (url.hostname !== "test.local") return r.abort();
    const file = url.pathname;
    if (file === "/")
      return r.fulfill({
        contentType: "text/html",
        headers: {
          "Content-Security-Policy":
            "default-src 'self'; base-uri 'self'; frame-ancestors 'self'; img-src 'self' data: blob:; media-src 'self' blob:; object-src 'none'; script-src 'self' 'nonce-ZHJhd2luZw=='; style-src 'self' 'unsafe-inline'",
        },
        body: '<!doctype html><link rel="stylesheet" href="/orbit/index.css"><style>body{margin:0}#draw{height:700px;width:1100px}</style><div id="draw"></div>',
      });
    const src =
      file === "/console_core_excalidraw_mermaid.wasm"
        ? path.join(path.dirname(wasm), "console_core_excalidraw_mermaid.wasm")
        : file === "/console_core_excalidraw.wasm"
          ? wasm
          : file.startsWith("/orbit/")
            ? path.resolve(assets, file.slice(7))
            : path.resolve(path.dirname(wasm), file.slice(1));
    if (!fs.existsSync(src)) return r.abort();
    return r.fulfill({
      path: src,
      contentType: file.endsWith(".mjs") ? "text/javascript" : undefined,
    });
  });
  await page.goto("https://test.local/");
  await page.evaluate(async () => {
    window.EXCALIDRAW_ASSET_PATH = "/orbit/";
    const load = (url: string): Promise<Adapter> => import(url);
    window.legion = await load("/island.mjs");
    window.orbit = await load("/orbit/drawing-island.js");
    window.mount = (lib, initial = {}, mode = "drawing") =>
      new Promise<void>((resolve, reject) => {
        window.lastPointer = null;
        const id = setTimeout(() => reject(new Error("mount timeout")), 15000);
        lib.mount({
          element: document.getElementById("draw")!,
          elements: [],
          pictures: [],
          ...initial,
          mode,
          language: "en",
          theme: "light",
          pointed: ({ pointer }) => (window.lastPointer = pointer),
          failed: reject,
          opened: ({ island }) => {
            window.current = island;
            clearTimeout(id);
            resolve();
          },
        });
      });
    await mount(legion);
  });
  const canvas = page.locator("canvas.interactive");
  async function draw(key: string, x = 240, y = 220) {
    await canvas.click();
    await page.keyboard.press(key);
    await canvas.dragTo(canvas, {
      sourcePosition: { x, y },
      targetPosition: { x: x + 110, y: y + 90 },
    });
    await page.waitForFunction(() => !document.querySelector("canvas.interactive[aria-busy=true]"));
  }
  await draw("r");
  await draw("o", 500);
  assert.deepEqual(await page.evaluate(() => current.elements().map((e) => e.type)), [
    "rectangle",
    "ellipse",
  ]);
  await page.keyboard.press("v");
  await canvas.click({ position: { x: 280, y: 260 } });
  await canvas.dragTo(canvas, {
    sourcePosition: { x: 350, y: 310 },
    targetPosition: { x: 390, y: 330 },
  });
  assert.deepEqual(
    await page.evaluate(() => current.elements().map((e) => [e.width, e.height].map(Math.round))),
    [
      [150, 110],
      [110, 90],
    ],
  );
  await page.keyboard.press("Control+z");
  await page.waitForFunction(() => current.elements()[0].width === 110);
  const check = await page.evaluate(async () => {
    const before = current.elements()[0];
    current.reconciled({ elements: [{ ...before, x: 800, version: before.version + 2 }] });
    current.reconciled({ elements: [before] });
    current.collaborated({
      people: [
        { id: "peer", name: "Bram", pointer: { x: 50, y: 50, tool: "pointer", button: "down" } },
      ],
    });
    current.rethemed({ theme: "dark" });
    const result = await current.picture({ side: 128 });
    return [current.elements()[0].x, lastPointer?.button, result.width <= 128, result.height <= 128];
  });
  assert.deepEqual(check, [800, "up", true, true]);
  await page.keyboard.press("Control+z");
  assert.deepEqual(await page.evaluate(() => current.elements().map((e) => e.isDeleted)), [
    false,
    true,
  ]);
  await page.keyboard.press("Control+y");
  await page.keyboard.press("t");
  await canvas.click({ position: { x: 160, y: 450 } });
  assert.equal(await page.evaluate(() => document.activeElement?.tagName), "TEXTAREA");
  await page.keyboard.insertText("café 🖋");
  await page.keyboard.press("Enter");
  await canvas.evaluate((canvas) => {
    const png = document.createElement("canvas");
    png.width = 20;
    png.height = 20;
    const dt = new DataTransfer();
    dt.items.add(
      new File(
        [Uint8Array.from(atob(png.toDataURL().split(",")[1]), (c) => c.charCodeAt(0))],
        "orbit.png",
        { type: "image/png" },
      ),
    );
    canvas.dispatchEvent(
      new DragEvent("drop", { dataTransfer: dt, clientX: 480, clientY: 200, bubbles: true }),
    );
  });
  await page.waitForFunction(() => current.elements().some((e) => e.type === "image"));
  const data = await page.evaluate(async () => {
    const png = await current.sketch();
    const result = await orbit.read({ sketch: png });
    current.unmount();
    await mount(orbit, result);
    const exported = await current.sketch();
    const roundtrip = await legion.read({ sketch: exported });
    current.unmount();
    window.roundtrip = roundtrip;
    return [result, roundtrip].map((s) => [
      s.elements.map((e) => e.type),
      s.elements.find((e) => e.type === "text")?.text,
      s.pictures.length,
      s.elements.find((e) => e.type === "text")?.fontFamily,
    ]);
  });
  for (const output of data)
    assert.deepEqual(output, [["rectangle", "ellipse", "text", "image"], "café 🖋", 1, 5]);
  const svgText = await page.evaluate(async () => {
    const scene = JSON.stringify({
      type: "excalidraw",
      version: 2,
      elements: roundtrip.elements,
      files: {},
    });
    const bytes = await new Response(
      new Blob([scene]).stream().pipeThrough(new CompressionStream("deflate")),
    ).arrayBuffer();
    const content = btoa(
      JSON.stringify({
        version: "1",
        encoding: "bstring",
        compressed: true,
        encoded: String.fromCharCode(...new Uint8Array(bytes)),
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
    return Promise.all(
      [legion, orbit].map(
        async (lib) => (await lib.read({ sketch })).elements.find((e) => e.type === "text")?.text,
      ),
    );
  });
  assert.deepEqual(svgText, ["café 🖋", "café 🖋"]);
  await page.evaluate(() => mount(legion, roundtrip, "reading"));
  await draw("r");
  assert.equal(await page.evaluate(() => current.elements().length), 4);
  await page.evaluate(() => current.unmount());
  // Exercise the same Rust requests Notes sends, then round-trip the result
  // through Orbit's installed editor and PNG reader.
  const source = await page.evaluate(() =>
    legion.fromDiagram({ source: "flowchart LR\nDoor --> Hall" }),
  );
  const editor = await createEditor(
    fs.readFileSync(wasm),
    JSON.stringify({ type: "excalidraw", version: 2, elements: source.elements }),
  );
  const selected = editor.edit({ selection: "all" });
  assert.equal(selected.effect, "repaint");
  assert.equal(selected.scene, null);
  assert.equal(selected.selection?.length, 2);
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
  const restored = await page.evaluate(async (elements: Item[]) => {
    await mount(orbit, { elements });
    const reopened = await legion.read({ sketch: await current.sketch() });
    current.unmount();
    return reopened.elements;
  }, JSON.parse(moved.scene!).elements);
  assert.equal(restored.length, source.elements.length * 2);
  assert.deepEqual(
    reject(restored, (e) => e.type !== "arrow").map((e) => e.endArrowhead).sort(),
    ["arrow", "diamond_outline"],
  );
  const groups = new Set(restored.map((e) => e.groupIds.at(-1)));
  assert.equal(groups.size, 2);
  for (const group of groups) {
    const members = reject(restored, (e) => e.groupIds.at(-1) !== group);
    const arrow = members.find((e) => e.type === "arrow");
    assert.ok(arrow);
    for (const binding of [arrow.startBinding, arrow.endBinding]) {
      assert.ok(binding);
      assert.ok(members.some((e) => e.id === binding.elementId));
    }
    for (const label of reject(members, (e) => e.type !== "text")) {
      assert.ok(members.some((e) => e.id === label.containerId));
    }
  }

  const summary = await page.evaluate(async () => {
    const output: unknown[][] = [[], []];
    for (const source of [
      "flowchart LR\nDoor --> Hall",
      "flowchart TD\nA[Start] --> B{Check}\nB -->|yes| C[Done]\nB -->|no| D[Retry]",
      "sequenceDiagram\nAlice->>Bob: Hello\nBob-->>Alice: Hello",
    ]) {
      const report = [];
      for (const lib of [legion, orbit]) {
        const result = await lib.fromDiagram({ source });
        report.push([
          result.elements.map((e) => e.type).sort(),
          result.elements
            .flatMap((e) => e.type === "text" ? [e] : [])
            .map((e) => e.originalText ?? e.text)
            .sort(),
          result.pictures.length,
        ]);
      }
      output[0].push(report[0]);
      output[1].push(report[1]);
    }
    return output;
  });
  assert.deepEqual(summary[0], summary[1]);
  for (const source of [
    'pie title Languages\n"Rust" : 8\n"Other" : 2',
    "classDiagram\nAnimal <|-- Duck\nAnimal : +int age\nAnimal : +run()\nDuck : +String name",
    "erDiagram\nCUSTOMER ||--o{ ORDER : places\nCUSTOMER {\n string name\n int id PK\n}\nORDER {\n int id PK\n}",
    "stateDiagram-v2\n[*] --> Still\nStill --> Moving : Run\nMoving --> [*]",
  ]) {
    const embedded = await page.evaluate(async (source) => {
      const chart = await legion.fromDiagram({ source });
      await mount(legion, chart);
      const imported = await orbit.read({ sketch: await current.sketch() });
      current.unmount();
      await mount(orbit, imported);
      const reopened = await legion.read({ sketch: await current.sketch() });
      current.unmount();
      return [
        reopened.elements.map((e) => e.type),
        reopened.pictures[0]?.mimeType,
        reopened.elements[0]?.customData?.mermaid,
      ];
    }, source);
    assert.deepEqual(embedded, [["image"], "image/svg+xml", source]);
  }
  const converted = await page.evaluate(async () => {
    const flow = await legion.fromDiagram({ source: 'flowchart LR\nA["A --> B"] --> B((Done))' });
    await mount(legion, flow);
    const reopened = await orbit.read({ sketch: await current.sketch() });
    current.unmount();
    return [
      reopened.elements.map((e) => e.type).sort(),
      reopened.elements.some((e) => e.text === "A --> B"),
    ];
  });
  assert.deepEqual(converted, [["arrow", "ellipse", "rectangle", "text", "text"], true]);
  await page.evaluate(() => mount(legion));
  await canvas.click();
  await page.keyboard.press("a");
  await page.getByRole("button", { name: "Style", exact: true }).click();
  await page.getByLabel("Start arrowhead").selectOption("circle_outline");
  await page.getByLabel("End arrowhead").selectOption("diamond");
  await page.getByLabel("strokeStyle").selectOption("dashed");
  await canvas.dragTo(canvas, {
    sourcePosition: { x: 300, y: 200 },
    targetPosition: { x: 500, y: 300 },
  });
  await page.waitForFunction(() => current.elements().length === 1);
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
  const ends = await page.evaluate(async () => {
    const imported = await orbit.read({ sketch: await current.sketch() });
    current.unmount();
    const [arrow] = imported.elements;
    return [arrow.startArrowhead, arrow.endArrowhead, arrow.strokeStyle, arrow.points];
  });
  assert.deepEqual(ends, [
    "circle_outline", "diamond", "dashed", [[0, 0], [100, -20], [220, 130]],
  ]);
  const drawings = [];
  for (const name of ["legion", "orbit"] as const) {
    await page.evaluate((name: "legion" | "orbit") => mount(window[name]), name);
    for (const [i, key] of ["r", "o", "d", "a", "l", "p", "f"].entries()) {
      await draw(key, 280 + (i % 4) * 170, i < 4 ? 180 : 410);
    }
    drawings.push(
      await page.evaluate(() =>
        current
          .elements()
          .flatMap((e) => e.isDeleted ? [] : [e.type]),
      ),
    );
    const reopened = await page.evaluate(async (name: "legion" | "orbit") => {
      const peer = name === "legion" ? orbit : legion;
      const snapshot = await peer.read({ sketch: await current.sketch() });
      current.unmount();
      await mount(peer, snapshot);
      const back = await window[name].read({ sketch: await current.sketch() });
      current.unmount();
      return back.elements.flatMap((e) => e.isDeleted ? [] : [e.type]);
    }, name);
    assert.deepEqual(reopened, drawings.at(-1));
  }
  assert.deepEqual(drawings[0], [
    "rectangle",
    "ellipse",
    "diamond",
    "arrow",
    "line",
    "freedraw",
    "freedraw",
    "frame",
  ]);
  assert.deepEqual(drawings[0], drawings[1]);
  assert.deepEqual(errors, []);
}

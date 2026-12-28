import { ensure } from "./inputs.ts";
import { trim } from "effect/String";
import { fromNullishOr, getOrThrowWith } from "effect/Option";
import { match } from "effect/Boolean";
import { isString, isNotUndefined, isUnknown } from "effect/Predicate";
import { constNull, constVoid, constant } from "effect/Function";
import { value, when, exhaustive } from "effect/Match";
import { HALF, ORIGIN, UNIT_SCALE } from "./geometry.ts";
import type { Drawing, Diagram, Item, Pair, WorkerReply } from "./types.ts";
import { decision, reject } from "./reject.ts";
import { after, element } from "./scene.ts";

const CAPTION_OFFSET = 10;
const CHARACTER_WIDTH = 12;
const COLUMN_GAP = 108;
const CONVERSION_TIMEOUT_MS = 30_000;
const EDGE_STEP = 2;
const EMPTY = 0;
const FIRST = 0;
const FIRST_MESSAGE_Y = 109;
const FORWARD = 1;
const HALF_LINE_HEIGHT = 12.5;
const LABEL_OFFSET = 15;
const LIFELINE_MARGIN = 85;
const MAX_UNITS_PER_POINT = 2;
const MESSAGE_STRIDE = 54;
const MIN_NODE_WIDTH = 120;
const NEXT = 1;
const NODE_CHARACTER_WIDTH = 16;
const NODE_PADDING = 64;
const NORMAL_STROKE = 2;
const PARTICIPANT_CENTER = 75;
const PARTICIPANT_HEIGHT = 65;
const PARTICIPANT_MIDLINE = 32.5;
const PARTICIPANT_STRIDE = 200;
const PREVIOUS = 1;
const REVERSE = -1;
const ROW_STRIDE = 192;
const SELF_MESSAGE_HEIGHT = 24;
const SELF_MESSAGE_WIDTH = 55;
const THICK_STROKE = 4;

const MAX_CODE_POINTS = 50_000;
const MAX_CODE_UNITS = MAX_CODE_POINTS * MAX_UNITS_PER_POINT;

type Conversion = { pending: PromiseWithResolvers<WorkerReply> };

function expireConversion({ reject: fail }: PromiseWithResolvers<WorkerReply>) {
  fail(new Error("Mermaid conversion timed out"));
}

type ConversionInput = { source: string; wasm?: BufferSource; signal: AbortSignal };

function cancelConversion({ pending, signal }: Conversion & { signal: AbortSignal }) {
  pending.reject(signal.reason ?? new DOMException("Conversion canceled", "AbortError"));
}

function conversionError({ pending }: Conversion, { message }: ErrorEvent) {
  pending.reject(new Error(message || "Cannot load Mermaid converter"));
}

function converted({ scene }: { scene: Diagram }) {
  return scene;
}

function failed({ message }: { message: string }): never {
  throw new Error(message);
}

function receiveConversion({ pending }: Conversion, { data }: MessageEvent<WorkerReply>) {
  pending.resolve(data);
}

function hasWasm(bytes: BufferSource | undefined): bytes is BufferSource {
  return isNotUndefined(bytes);
}

async function convertInWorker({ signal, source, wasm }: ConversionInput) {
  const worker = new Worker(new URL("gesture-worker.mjs", import.meta.url), { type: "module" });
  const pending = Promise.withResolvers<WorkerReply>();
  const abort = cancelConversion.bind(globalThis, { pending, signal });
  const timeout = setTimeout(expireConversion, CONVERSION_TIMEOUT_MS, pending);
  const send = worker.postMessage.bind(worker);

  try {
    signal.addEventListener("abort", abort, { once: true });
    worker.addEventListener("error", conversionError.bind(globalThis, { pending }));
    worker.addEventListener("message", receiveConversion.bind(globalThis, { pending }));
    send({ kind: "diagram", source, wasm });

    const reply = await pending.promise;

    return value(reply).pipe(
      when({ kind: "converted" }, converted),
      when({ kind: "failed" }, failed),
      when(isUnknown, failed.bind(globalThis, { message: "Diagram conversion failed" })),
      exhaustive,
    );
  } finally {
    clearTimeout(timeout);
    signal.removeEventListener("abort", abort);
    worker.terminate();
  }
}

async function convertLocally({ source, wasm }: { source: string; wasm: BufferSource }) {
  const { createEditor } = await import("./editor.ts");
  const converter = await createEditor(wasm);

  try {
    return converter.diagram(source);
  } finally {
    converter.close();
  }
}

function snapshot({ elements, files }: Drawing) {
  return { elements, pictures: Object.values(files) };
}

/** Each conversion has its own worker, timeout and cancellation signal. */
export async function convertDiagram({ source, wasm, signal }: ConversionInput) {
  ensure({
    condition:
      isString(source) &&
      source.length <= MAX_CODE_UNITS &&
      [...source[Symbol.iterator]()].length <= MAX_CODE_POINTS,
    message: "Invalid diagram size",
  });
  signal.throwIfAborted();
  const scene: Diagram = await value({
    signal,
    source,
    wasm,
    worker: typeof Worker !== "undefined",
  }).pipe(
    when({ worker: true }, convertInWorker),
    when({ wasm: hasWasm }, convertLocally),
    when(isUnknown, constant({ unavailable: "mermaid" } as const)),
    exhaustive,
  );

  return value(scene).pipe(
    when({ unavailable: "mermaid" }, basic.bind(globalThis, { source })),
    when({ elements: isNotUndefined }, snapshot),
    exhaustive,
  );
}

/** Accept only diagrams we can account for in full. An unsupported statement rejects the conversion so the host can retain the original Mermaid source. */
type FlowNode = {
  type: string;
  text: string;
};
type Edge = {
  start: string;
  end: string;
  edge: string;
  label?: string;
};

function invalidNode(): never {
  throw new Error("Unsupported flowchart node");
}

function node({ nodes, token }: { nodes: Map<string, FlowNode>; token: string }) {
  const parsed =
    /^(?<id>[\w-]+)(?:\[(?<box>[^\]]*)\]|\((?<oval>[^)]*)\)|\{(?<diamond>[^}]*)\})?$/u.exec(
      token.trim(),
    );
  const captures = getOrThrowWith(fromNullishOr(parsed), invalidNode);
  const [, id] = captures;
  const groups = new Map(Object.entries(captures.groups!));
  const box = groups.get("box");
  const oval = groups.get("oval");
  const diamond = groups.get("diamond");
  const name = box ?? oval ?? diamond;
  const type = value({ diamond: isString(diamond), oval: isString(oval) }).pipe(
    when({ oval: true }, constant("ellipse")),
    when({ diamond: true }, constant("diamond")),
    when(isUnknown, constant("rectangle")),
    exhaustive,
  );
  const entry = { text: (name ?? id).replaceAll(/^"|"$/gu, ""), type };

  match(!nodes.has(id) || isNotUndefined(name), {
    onFalse: constVoid,
    onTrue: nodes.set.bind(nodes, id, entry),
  });

  return id;
}

function invalidDirection(): never {
  throw new Error("Expected a directed flowchart");
}

function basic({ source }: { source: string }) {
  const lines = reject({ discard: ignoredLine, items: source.split(/[\n;]/u).map(trim) });
  const [header = "", ...statements] = lines;

  return match(header === "sequenceDiagram", {
    onFalse: flowchart.bind(globalThis, { header, lines: statements }),
    onTrue: sequence.bind(globalThis, { lines: statements }),
  });
}

function flowchart({ header, lines }: { header: string; lines: string[] }) {
  const parsed = /^(?:graph|flowchart)\s+(?<orientation>TB|TD|BT|RL|LR)$/iu.exec(header);
  const [, orientation] = getOrThrowWith(fromNullishOr(parsed), invalidDirection);
  const direction = orientation.toUpperCase();
  const { nodes, links } = parseFlow({ lines });

  return renderFlow({ direction, links, nodes });
}

function parseFlow({ lines }: { lines: string[] }) {
  const nodes = new Map<string, FlowNode>();
  const links: Edge[] = [];

  for (const line of lines) {
    const parts = line.split(/\s*(?<operator>-->|---|==>|-\.->)\s*/u);
    let start = node({ nodes, token: parts[FIRST] });

    for (let index = 1; index < parts.length; index += EDGE_STEP) {
      const [prefix = "", label] = /^\|(?<label>[^|]*)\|\s*/u.exec(parts[index + NEXT]) ?? [];
      const end = node({
        nodes,
        token: parts[index + NEXT].slice(prefix.length),
      });

      links.push({ edge: parts[index], end, label, start });
      start = end;
    }
  }

  ensure({ condition: nodes.size > EMPTY, message: "No flowchart nodes" });

  return { links, nodes };
}

function renderFlow({
  direction,
  nodes,
  links,
}: {
  direction: string;
  nodes: Map<string, FlowNode>;
  links: Edge[];
}) {
  const horizontal = direction === "LR" || direction === "RL";
  const sign = match(direction === "RL" || direction === "BT", {
    onFalse: constant(FORWARD),
    onTrue: constant(REVERSE),
  });
  const elements: Item[] = [];
  const { layers, positions } = layout({ links, nodes });
  const shapes = new Map<string, Item>();
  let widest = MIN_NODE_WIDTH;

  for (const { text: captionText } of nodes.values()) {
    widest = Math.max(widest, captionText.length * NODE_CHARACTER_WIDTH + NODE_PADDING);
  }

  const stride = widest + COLUMN_GAP;

  for (const [id, item] of nodes) {
    const { slot, level } = positions.get(id)!;
    const itemWidth = Math.max(
      MIN_NODE_WIDTH,
      item.text.length * NODE_CHARACTER_WIDTH + NODE_PADDING,
    );
    const itemHeight = 84;
    const siblings = layers.get(level)!;
    const lane = slot - (siblings - PREVIOUS) * HALF;
    const x =
      match(horizontal, { onFalse: constant(lane), onTrue: constant(sign * level) }) * stride -
      itemWidth * HALF;
    const y =
      match(horizontal, { onFalse: constant(sign * level), onTrue: constant(lane) }) * ROW_STRIDE -
      itemHeight * HALF;
    const shape = element({ height: itemHeight, type: item.type, width: itemWidth, x, y });
    const label = text({ cx: x + itemWidth * HALF, cy: y + itemHeight * HALF, value: item.text });

    const box = { ...shape, boundElements: [{ id: label.id, type: "text" }] };

    shapes.set(id, box);
    elements.push(box, { ...label, containerId: shape.id });
  }

  for (const { start, end, edge, label } of links) {
    const first = shapes.get(start)!;
    const second = shapes.get(end)!;

    ensure({ condition: first !== second, message: "Unsupported self link" });
    const sideX = match(horizontal, {
      onFalse: constant(HALF),
      onTrue: constant(Number(first.x < second.x)),
    });
    const sideY = match(horizontal, {
      onFalse: constant(Number(first.y < second.y)),
      onTrue: constant(HALF),
    });
    const x = first.x + first.width * sideX;
    const y = first.y + first.height * sideY;
    const dx = second.x + second.width * (UNIT_SCALE - sideX) - x;
    const dy = second.y + second.height * (UNIT_SCALE - sideY) - y;
    const arrow = element({
      fields: {
        elbowed: false,
        endArrowhead: match(edge === "---", { onFalse: constant("arrow"), onTrue: constNull }),
        endBinding: { elementId: second.id, focus: 0, gap: 1 },
        lastCommittedPoint: constNull(),
        points: [
          [ORIGIN, ORIGIN],
          [dx, dy],
        ],
        startArrowhead: constNull(),
        startBinding: { elementId: first.id, focus: 0, gap: 1 },
        strokeStyle: match(edge === "-.->", {
          onFalse: constant("solid"),
          onTrue: constant("dotted"),
        }),
        strokeWidth: match(edge === "==>", {
          onFalse: constant(NORMAL_STROKE),
          onTrue: constant(THICK_STROKE),
        }),
      },
      height: Math.abs(dy),
      type: "arrow",
      width: Math.abs(dx),
      x,
      y,
    });

    for (const shape of [first, second]) {
      shape.boundElements!.push({ id: arrow.id, type: "arrow" });
    }

    elements.push(arrow);

    match(Boolean(label), {
      onFalse: constVoid,
      onTrue: edgeLabel.bind(globalThis, {
        cx: x + dx * HALF,
        cy: y + dy * HALF - LABEL_OFFSET,
        elements,
        label: label ?? "",
      }),
    });
  }

  return ordered({ elements });
}

function edgeLabel({
  elements,
  cx,
  cy,
  label,
}: {
  elements: Item[];
  cx: number;
  cy: number;
  label: string;
}) {
  elements.push(text({ cx, cy, value: label }));
}

function ordered({ elements }: { elements: Item[] }) {
  const orderedElements: Item[] = [];
  let key = after();

  for (const item of elements) {
    orderedElements.push({ ...item, index: key });
    key = after({ key });
  }

  return { elements: orderedElements, pictures: [] };
}

function text({ value: content, cx, cy }: { value: string; cx: number; cy: number }) {
  const width = Math.max(CHARACTER_WIDTH, content.length * CHARACTER_WIDTH);

  return element({
    fields: {
      autoResize: true,
      containerId: constNull(),
      fontFamily: 1,
      fontSize: 20,
      lineHeight: 1.25,
      originalText: content,
      text: content,
      textAlign: "center",
      verticalAlign: "middle",
    },
    height: 25,
    type: "text",
    width,
    x: cx - width * HALF,
    y: cy - HALF_LINE_HEIGHT,
  });
}

function layout({ nodes, links }: { nodes: Map<string, FlowNode>; links: Edge[] }) {
  const incoming = new Map<string, number>();
  const outgoing = new Map<string, string[]>();
  const levels = new Map<string, number>();
  const queue: string[] = [];

  for (const id of nodes.keys()) {
    outgoing.set(id, []);
  }

  for (const { start, end } of links) {
    outgoing.get(start)!.push(end);
    incoming.set(end, (incoming.get(end) ?? EMPTY) + NEXT);
  }

  for (const id of nodes.keys()) {
    match(incoming.has(id), { onFalse: queue.push.bind(queue, id), onTrue: constVoid });
  }

  for (const id of queue) {
    for (const next of outgoing.get(id)!) {
      const level = (levels.get(id) ?? ORIGIN) + NEXT;

      levels.set(next, Math.max(levels.get(next) ?? ORIGIN, level));
      const remaining = incoming.get(next)! - PREVIOUS;

      incoming.set(next, remaining);
      match(remaining === EMPTY, { onFalse: constVoid, onTrue: queue.push.bind(queue, next) });
    }
  }

  return positionsFor({ incoming, levels, nodes, queue });
}

function positionsFor({
  incoming,
  levels,
  nodes,
  queue,
}: {
  incoming: Map<string, number>;
  levels: Map<string, number>;
  nodes: Map<string, FlowNode>;
  queue: string[];
}) {
  const layers = new Map<number, number>();
  const positions = new Map<string, { level: number; slot: number }>();

  for (const id of nodes.keys()) {
    const level = match((incoming.get(id) ?? EMPTY) > EMPTY, {
      onFalse: constant(levels.get(id) ?? ORIGIN),
      onTrue: queue.push.bind(queue, id),
    });
    const slot = layers.get(level) ?? ORIGIN;

    positions.set(id, { level, slot });
    layers.set(level, slot + NEXT);
  }

  return { layers, positions };
}

type Actor = { name: string; x: number };
type Participants = Map<string, Actor>;
type SequenceMessage = { from: Actor; to: Actor; kind: string; name: string };

function participant({ id, name, people }: { id: string; name?: string; people: Participants }) {
  const actor = people.get(id) ?? {
    name: name ?? id,
    x: PARTICIPANT_CENTER + people.size * PARTICIPANT_STRIDE,
  };

  people.set(id, actor);

  return actor;
}

function invalidStatement(): never {
  throw new Error("Unsupported sequence statement");
}

function parseMessage({
  line,
  messages,
  people,
}: {
  line: string;
  messages: SequenceMessage[];
  people: Participants;
}) {
  const message = /^(?<from>[\w-]+?)\s*(?<kind>--?>>?)\s*(?<to>[\w-]+)\s*:\s*(?<name>.*)$/u.exec(
    line,
  );
  const [, from, kind, to, name] = getOrThrowWith(fromNullishOr(message), invalidStatement);
  const sender = participant({ id: from, people });

  messages.push({ from: sender, kind, name, to: participant({ id: to, people }) });
}

function caption({
  elements,
  value: captionText,
  x,
  y,
  shape,
}: {
  elements: Item[];
  value: string;
  x: number;
  y: number;
  shape: Item;
}) {
  const label = {
    ...text({ cx: x, cy: y, value: captionText }),
    containerId: shape.id,
    fontFamily: 2,
    fontSize: 16,
    height: 20,
    y: y - CAPTION_OFFSET,
  };

  elements.push({ ...shape, boundElements: [{ id: label.id, type: "text" }] }, label);
}

function sequence({ lines }: { lines: string[] }) {
  const people: Participants = new Map();
  const messages: SequenceMessage[] = [];

  for (const line of lines) {
    const declaration = /^participant\s+(?<id>[\w-]+)(?:\s+as\s+(?<alias>.+))?$/u.exec(line);
    const [, id, name] = declaration ?? [];

    match(Boolean(declaration), {
      onFalse: parseMessage.bind(globalThis, { line, messages, people }),
      onTrue: participant.bind(globalThis, { id, name, people }),
    });
  }

  ensure({ condition: people.size > EMPTY, message: "No sequence participants" });
  const elements: Item[] = [];
  const bottom = LIFELINE_MARGIN + messages.length * MESSAGE_STRIDE;

  for (const { name, x } of people.values()) {
    for (const y of [ORIGIN, bottom]) {
      caption({
        elements,
        shape: element({ height: 65, type: "rectangle", width: 150, x: x - PARTICIPANT_CENTER, y }),
        value: name,
        x,
        y: y + PARTICIPANT_MIDLINE,
      });
    }

    elements.push(
      element({
        fields: {
          endArrowhead: constNull(),
          endBinding: constNull(),
          lastCommittedPoint: constNull(),
          points: [
            [ORIGIN, ORIGIN],
            [ORIGIN, bottom - PARTICIPANT_HEIGHT],
          ],
          startArrowhead: constNull(),
          startBinding: constNull(),
          strokeWidth: 1,
        },
        height: bottom - PARTICIPANT_HEIGHT,
        type: "line",
        width: 0,
        x,
        y: 65,
      }),
    );
  }

  for (const [index, { from, to, kind, name }] of messages.entries()) {
    const dx = to.x - from.x;
    const y = FIRST_MESSAGE_Y + index * MESSAGE_STRIDE;
    const points = match(dx === ORIGIN, {
      onFalse: straightLine.bind(globalThis, { dx }),
      onTrue: selfLoop,
    });
    const arrow = element({
      fields: {
        elbowed: false,
        endArrowhead: match(kind.endsWith(">>"), {
          onFalse: constNull,
          onTrue: constant("triangle"),
        }),
        endBinding: constNull(),
        lastCommittedPoint: constNull(),
        points,
        startArrowhead: constNull(),
        startBinding: constNull(),
        strokeStyle: match(kind.startsWith("--"), {
          onFalse: constant("solid"),
          onTrue: constant("dashed"),
        }),
      },
      height: match(dx === ORIGIN, {
        onFalse: constant(ORIGIN),
        onTrue: constant(SELF_MESSAGE_HEIGHT),
      }),
      type: "arrow",
      width: Math.abs(dx) || SELF_MESSAGE_WIDTH,
      x: from.x,
      y,
    });

    match(Boolean(name), {
      onFalse: elements.push.bind(elements, arrow),
      onTrue: caption.bind(globalThis, {
        elements,
        shape: arrow,
        value: name,
        x: from.x + (dx * HALF || SELF_MESSAGE_WIDTH),
        y,
      }),
    });
  }

  return ordered({ elements });
}

function straightLine({ dx }: { dx: number }): Pair[] {
  return [
    [ORIGIN, ORIGIN],
    [dx, ORIGIN],
  ];
}

function selfLoop(): Pair[] {
  return [
    [ORIGIN, ORIGIN],
    [SELF_MESSAGE_WIDTH, ORIGIN],
    [SELF_MESSAGE_WIDTH, SELF_MESSAGE_HEIGHT],
    [ORIGIN, SELF_MESSAGE_HEIGHT],
  ];
}

function ignoredLine({ item }: { item: string }) {
  return decision({ when: !item || item.startsWith("%%") });
}

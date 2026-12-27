import type { Diagram, Item, Pair, WorkerReply } from "./types.ts";
import { reject } from "./reject.ts";
import { after, element } from "./scene.ts";

// Isolate each conversion from the active editor, including timeouts and
// malformed input. Hosts with a light editor build can pass a separate Wasm.
export async function fromDiagram({ source, wasm, signal }: { source: string; wasm?: BufferSource; signal?: AbortSignal }) {
  if (typeof source !== "string" || source.length > 100000 || Array.from(source).length > 50000)
    throw new Error("Invalid diagram size");
  signal?.throwIfAborted();
  if (typeof Worker === "undefined" && !wasm) return basic(source);
  let scene: Diagram;
  if (typeof Worker === "undefined") {
    const { createEditor } = await import("./editor.ts");
    const converter = await createEditor(wasm!);
    try {
      scene = converter.diagram(source);
    } finally {
      converter.close();
    }
  } else {
    const worker = new Worker(new URL("./gesture-worker.mjs", import.meta.url), { type: "module" });
    let timeout: ReturnType<typeof setTimeout> | undefined;
    let abort: (() => void) | undefined;
    try {
      scene = await new Promise<Diagram>((resolve, reject) => {
        abort = () => reject(signal?.reason);
        signal?.addEventListener("abort", abort, { once: true });
        timeout = setTimeout(() => reject(new Error("Mermaid conversion timed out")), 30000);
        worker.onerror = (event) =>
          reject(new Error(event.message || "Cannot load Mermaid converter"));
        worker.onmessage = ({ data }: MessageEvent<WorkerReply>) => {
          if (data.kind === "converted") resolve(data.scene);
          else reject(new Error(data.kind === "failed" ? data.message : "Diagram conversion failed"));
        };
        worker.postMessage({ kind: "diagram", source, wasm });
      });
    } finally {
      clearTimeout(timeout);
      if (abort) signal?.removeEventListener("abort", abort);
      worker.terminate();
    }
  }
  if ("unavailable" in scene) return basic(source);
  return { elements: scene.elements, pictures: Object.values(scene.files) };
}

// Accept only diagrams we can account for in full. An unsupported statement
// rejects the conversion so the host can retain the original Mermaid source.
interface FlowNode {
  type: string;
  text: string;
  level: number;
  incoming: number;
  outgoing: FlowNode[];
  slot: number;
  shape?: Item;
}
interface Edge { start: string; end: string; edge: string; label?: string }

async function basic(source: string) {
  const trimmed = source.split(/[\n;]/).map((s) => s.trim());
  const lines = reject(trimmed, (s) => !s || s.startsWith("%%"));
  if (lines[0] === "sequenceDiagram") return sequence(lines.slice(1));
  const direction = /^(?:graph|flowchart)\s+(TB|TD|BT|RL|LR)$/i
    .exec(lines.shift() ?? "")?.[1]
    ?.toUpperCase();
  if (!direction) throw new Error("Expected a directed flowchart");
  const nodes = new Map<string, FlowNode>(),
    links: Edge[] = [];
  function node(token: string) {
    const match = /^([\w-]+)(?:\[([^\]]*)\]|\(([^)]*)\)|\{([^}]*)\})?$/.exec(token.trim());
    if (!match) throw new Error("Unsupported flowchart node");
    const [, id, box, oval, decision] = match;
    const name = box ?? oval ?? decision;
    if (!nodes.has(id) || name !== undefined)
      nodes.set(id, {
        level: 0, incoming: 0, outgoing: [], slot: 0,
        type: oval !== undefined ? "ellipse" : decision !== undefined ? "diamond" : "rectangle",
        text: (name ?? id).replace(/^"|"$/g, ""),
      });
    return id;
  }
  for (const line of lines) {
    const parts = line.split(/\s*(-->|---|==>|-\.->)\s*/);
    let start = node(parts[0]);
    for (let i = 1; i < parts.length; i += 2) {
      const label = /^\|([^|]*)\|\s*/.exec(parts[i + 1]);
      const end = node(parts[i + 1].slice(label?.[0].length ?? 0));
      links.push({ start, end, edge: parts[i], label: label?.[1] });
      start = end;
    }
  }
  if (!nodes.size) throw new Error("No flowchart nodes");
  const horizontal = direction === "LR" || direction === "RL";
  const sign = direction === "RL" || direction === "BT" ? -1 : 1;
  const elements: Item[] = [];
  const layers = layout(nodes, links);
  const stride =
    [...nodes.values()].reduce((w, item) => Math.max(w, item.text.length * 16 + 64), 120) + 108;
  for (const item of nodes.values()) {
    const w = Math.max(120, item.text.length * 16 + 64),
      h = 84;
    const siblings = layers.get(item.level)!;
    const lane = item.slot - (siblings - 1) / 2;
    const x = (horizontal ? sign * item.level : lane) * stride - w / 2;
    const y = (horizontal ? lane : sign * item.level) * 192 - h / 2;
    const shape = element(item.type, x, y, w, h);
    const label = text(item.text, x + w / 2, y + h / 2);
    item.shape = shape;
    label.containerId = shape.id;
    shape.boundElements = [{ type: "text", id: label.id }];
    elements.push(shape, label);
  }
  for (const { start, end, edge, label } of links) {
    const a = nodes.get(start)!.shape!,
      b = nodes.get(end)!.shape!;
    if (a === b) throw new Error("Unsupported self link");
    const x = horizontal ? a.x + (a.x < b.x ? a.width : 0) : a.x + a.width / 2;
    const y = horizontal ? a.y + a.height / 2 : a.y + (a.y < b.y ? a.height : 0);
    const dx = (horizontal ? b.x + (a.x < b.x ? 0 : b.width) : b.x + b.width / 2) - x;
    const dy = (horizontal ? b.y + b.height / 2 : b.y + (a.y < b.y ? 0 : b.height)) - y;
    const arrow = element("arrow", x, y, Math.abs(dx), Math.abs(dy), {
      points: [
        [0, 0],
        [dx, dy],
      ],
      lastCommittedPoint: null,
      elbowed: false,
      startArrowhead: null,
      endArrowhead: edge === "---" ? null : "arrow",
      strokeWidth: edge === "==>" ? 4 : 2,
      strokeStyle: edge === "-.->" ? "dotted" : "solid",
      startBinding: { elementId: a.id, gap: 1, focus: 0 },
      endBinding: { elementId: b.id, gap: 1, focus: 0 },
    });
    for (const shape of [a, b]) shape.boundElements!.push({ id: arrow.id, type: "arrow" });
    elements.push(arrow);
    if (label) elements.push(text(label, x + dx / 2, y + dy / 2 - 15));
  }
  return ordered(elements);
}

function ordered(elements: Item[]) {
  let last;
  for (const item of elements) item.index = last = after(last);
  return { elements, pictures: [] };
}

function text(value: string, cx: number, cy: number) {
  const width = Math.max(12, value.length * 12);
  return element("text", cx - width / 2, cy - 12.5, width, 25, {
    text: value,
    originalText: value,
    fontSize: 20,
    fontFamily: 1,
    lineHeight: 1.25,
    autoResize: true,
    textAlign: "center",
    verticalAlign: "middle",
    containerId: null,
  });
}

function layout(nodes: Map<string, FlowNode>, links: Edge[]) {
  for (const { start, end } of links) {
    nodes.get(start)!.outgoing.push(nodes.get(end)!);
    nodes.get(end)!.incoming++;
  }
  const queue = reject([...nodes.values()], (item) => item.incoming !== 0);
  for (const item of queue) {
    for (const next of item.outgoing) {
      next.level = Math.max(next.level, item.level + 1);
      if (--next.incoming === 0) queue.push(next);
    }
  }
  const layers = new Map<number, number>();
  for (const item of nodes.values()) {
    if (item.incoming > 0) item.level = queue.push(item);
    item.slot = layers.get(item.level) ?? 0;
    layers.set(item.level, item.slot + 1);
  }
  return layers;
}

function sequence(lines: string[]) {
  const people = new Map<string, { name: string; x: number }>(),
    messages = [];
  function participant(id: string, name?: string) {
    if (!people.has(id)) people.set(id, { name: name ?? id, x: 75 + people.size * 200 });
    return people.get(id)!;
  }
  for (const line of lines) {
    const declaration = /^participant\s+([\w-]+)(?:\s+as\s+(.+))?$/.exec(line);
    if (declaration) {
      participant(declaration[1], declaration[2]);
      continue;
    }
    const message = /^([\w-]+?)\s*(--?>>?)\s*([\w-]+)\s*:\s*(.*)$/.exec(line);
    if (!message) throw new Error("Unsupported sequence statement");
    const [, from, kind, to, name] = message;
    messages.push({ from: participant(from), to: participant(to), kind, name });
  }
  if (!people.size) throw new Error("No sequence participants");
  const elements: Item[] = [],
    bottom = 85 + messages.length * 54;
  function caption(value: string, x: number, y: number, shape: Item) {
    const label = text(value, x, y);
    label.fontFamily = 2;
    label.fontSize = 16;
    label.height = 20;
    label.y = y - 10;
    label.containerId = shape.id;
    shape.boundElements = [{ type: "text", id: label.id }];
    elements.push(shape, label);
  }
  for (const { name, x } of people.values()) {
    for (const y of [0, bottom])
      caption(name, x, y + 32.5, element("rectangle", x - 75, y, 150, 65));
    elements.push(
      element("line", x, 65, 0, bottom - 65, {
        points: [
          [0, 0],
          [0, bottom - 65],
        ],
        startBinding: null,
        endBinding: null,
        startArrowhead: null,
        endArrowhead: null,
        lastCommittedPoint: null,
        strokeWidth: 1,
      }),
    );
  }
  for (const [i, { from, to, kind, name }] of messages.entries()) {
    const dx = to.x - from.x,
      y = 109 + i * 54;
    const points: Pair[] = dx
      ? [
          [0, 0],
          [dx, 0],
        ]
      : [
          [0, 0],
          [55, 0],
          [55, 24],
          [0, 24],
        ];
    const arrow = element("arrow", from.x, y, Math.abs(dx) || 55, dx ? 0 : 24, {
      points,
      lastCommittedPoint: null,
      elbowed: false,
      startBinding: null,
      endBinding: null,
      startArrowhead: null,
      endArrowhead: kind.endsWith(">>") ? "triangle" : null,
      strokeStyle: kind.startsWith("--") ? "dashed" : "solid",
    });
    if (name) caption(name, from.x + (dx / 2 || 55), y, arrow);
    else elements.push(arrow);
  }
  return ordered(elements);
}

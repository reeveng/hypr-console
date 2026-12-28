import { withInput } from "./inputs.ts";
import { match } from "effect/Boolean";
import { constNull, constVoid, type FunctionN } from "effect/Function";
import { exhaustive, type, value, when } from "effect/Match";
import {
  match as optionMatch,
  contains,
  flatMapNullishOr,
  fromNullishOr,
  getOrNull,
  getOrThrowWith,
  none,
  some,
} from "effect/Option";
import { isError, isUnknown } from "effect/Predicate";
import { createEditor } from "./editor.ts";
import { drawing, parseJson } from "./sketch.ts";
import type { WorkerCommands, WorkerRequest, WorkerReply } from "./types.ts";

const FIRST = 0;
const LAST = -1;
const NOT_FOUND = 404;
const ENGINE_TIMEOUT_MS = 30_000;
const ENGINE = "console_core_excalidraw.wasm";
const MERMAID = "console_core_excalidraw_mermaid.wasm";

type Editor = Awaited<ReturnType<typeof createEditor>>;
let editor = none<Editor>();
let active = none<number>();

const reply: FunctionN<[WorkerReply], void> = globalThis.postMessage.bind(globalThis);

function missingEngine(): never {
  throw new Error("Missing drawing engine");
}

function currentEditor() {
  return getOrThrowWith(editor, missingEngine);
}

async function convert({ source, wasm }: WorkerCommands["diagram"]) {
  const bytes = wasm ?? (await load({ name: MERMAID }));

  const run = convertSource.bind({ source });

  await fromNullishOr(bytes).pipe(
    optionMatch({
      onNone: unavailable,
      onSome: withInput({ key: "bytes", run }),
    }),
  );
}

function unavailable() {
  reply({ kind: "converted", scene: { unavailable: "mermaid" } });
}

async function convertSource(this: { source: string }, { bytes }: { bytes: BufferSource }) {
  const converter = await createEditor(bytes);

  try {
    reply({ kind: "converted", scene: converter.diagram(this.source) });
  } finally {
    converter.close();
  }
}

async function openDrawing({ wasm }: WorkerCommands["open"]) {
  const bytes = wasm ?? (await load({ name: ENGINE }));
  const engine = getOrThrowWith(fromNullishOr(bytes), missingEngine);

  editor = some(await createEditor(engine));
  reply({ kind: "ready" });
}

function start({ style, tool, at, id }: WorkerCommands["start"]) {
  const drawingEditor = currentEditor();

  drawingEditor.reset();
  drawingEditor.edit({ style });
  drawingEditor.edit({ choose: tool });
  drawingEditor.edit({ down: at });
  active = some(id);
}

function preview(this: WorkerCommands["move"]) {
  const path = currentEditor().edit({ move: this.at }).paths.at(LAST);

  reply({ id: this.id, kind: "preview", path });
}

function move({ id, at }: WorkerCommands["move"]) {
  match(contains(active, id), { onFalse: constVoid, onTrue: preview.bind({ at, id }) });
}

function cancelActive() {
  currentEditor().edit("cancel");
  active = none();
}

function cancel({ id }: WorkerCommands["cancel"]) {
  match(contains(active, id), { onFalse: constVoid, onTrue: cancelActive });
}

function firstElement({ text }: { text: string }) {
  return drawing({ scene: parseJson({ text }) }).elements.at(FIRST);
}

function releasedItem() {
  return fromNullishOr(currentEditor().edit("up").scene).pipe(
    flatMapNullishOr(withInput({ key: "text", run: firstElement })),
    getOrNull,
  );
}

function finish({ id }: WorkerCommands["finish"]) {
  const item = match(contains(active, id), { onFalse: constNull, onTrue: releasedItem });

  active = none();
  reply({ id, item, kind: "finished" });
}

function errorMessage({ message }: Error) {
  return message;
}

const dispatch = type<WorkerRequest>().pipe(
  when({ kind: "diagram" }, convert),
  when({ kind: "open" }, openDrawing),
  when({ kind: "start" }, start),
  when({ kind: "move" }, move),
  when({ kind: "cancel" }, cancel),
  when({ kind: "finish" }, finish),
  exhaustive,
);

async function receive({ data }: { data: WorkerRequest }) {
  try {
    await dispatch(data);
  } catch (error) {
    active = none();
    const message = value(error).pipe(
      when(isError, errorMessage),
      when(isUnknown, String),
      exhaustive,
    );

    reply({ kind: "failed", message });
  }
}

function handleMessage({ data }: MessageEvent<WorkerRequest>) {
  void receive({ data });
}

globalThis.addEventListener("message", handleMessage);

function failedLoad(): never {
  throw new Error("Cannot load drawing engine");
}

async function load({ name }: { name: string }) {
  const response = await fetch(new URL(name, import.meta.url), {
    signal: AbortSignal.timeout(ENGINE_TIMEOUT_MS),
  });

  return value({ name, ok: response.ok, status: response.status }).pipe(
    when({ name: MERMAID, status: NOT_FOUND }, constNull),
    when({ ok: true }, response.arrayBuffer.bind(response)),
    when(isUnknown, failedLoad),
    exhaustive,
  );
}

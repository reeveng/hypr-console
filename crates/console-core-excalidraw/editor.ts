import { withInput } from "./inputs.ts";
import { untupled, constant, identity, type FunctionN } from "effect/Function";
import { exhaustive, value, when } from "effect/Match";
import { fromNullishOr, getOrThrowWith, liftPredicate, match } from "effect/Option";
import { isFunction, isObject, isUnknown } from "effect/Predicate";
import type { Diagram, Edit, EditResult } from "./types.ts";

type Engine = WebAssembly.Exports & {
  memory: WebAssembly.Memory;
  excalidraw_reserve: FunctionN<[number], number>;
  excalidraw_dispatch: () => number;
  excalidraw_reply: () => number;
};
type EditCommand = "new" | { open: string } | { edit: Edit };
type DiagramCommand = { diagram: string };
type CloseCommand = "close";
type Request<Command> = { api: Engine; command: Command };

const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true });
const NO_BUFFER = 0;

function isEditor(api: WebAssembly.Exports): api is Engine {
  return (
    api.memory instanceof WebAssembly.Memory &&
    isFunction(api.excalidraw_reserve) &&
    isFunction(api.excalidraw_dispatch) &&
    isFunction(api.excalidraw_reply)
  );
}

function missingEngine(): never {
  throw new TypeError("Missing drawing engine exports");
}

function invalidReply(): never {
  throw new TypeError("Invalid drawing engine reply");
}

function engineError({ error }: { error: unknown }): never {
  throw new Error(String(error));
}

function tooLarge(): never {
  throw new RangeError("Drawing request exceeds the transfer limit");
}

function send({ api, command }: Request<EditCommand>): EditResult;
function send({ api, command }: Request<DiagramCommand>): Diagram;
function send({ api, command }: Request<CloseCommand>): { closed: true };

function send({ api, command }: Request<unknown>): unknown {
  const bytes = encoder.encode(JSON.stringify(command));
  const offset = value(api.excalidraw_reserve(bytes.length)).pipe(
    when(NO_BUFFER, tooLarge),
    when(isUnknown, identity<number>),
    exhaustive,
  );

  new Uint8Array(api.memory.buffer, offset, bytes.length).set(bytes);
  const length = api.excalidraw_dispatch();
  const reply = new Uint8Array(api.memory.buffer, api.excalidraw_reply(), length);
  const result: unknown = JSON.parse(decoder.decode(reply));

  return value(result).pipe(
    when({ error: isUnknown }, engineError),
    when(isObject, constant(result)),
    when(isUnknown, invalidReply),
    exhaustive,
  );
}

function openScene({ scene }: { scene: string }): EditCommand {
  return { open: scene };
}

function diagramCommand(this: Engine, { diagram }: { diagram: string }) {
  return send({ api: this, command: { diagram } });
}

function editCommand(this: Engine, { edit }: { edit: Edit }) {
  return send({ api: this, command: { edit } });
}

function closeEditor(this: Engine) {
  return send({ api: this, command: "close" });
}

function resetEditor(this: Engine) {
  return send({ api: this, command: "new" });
}

const WASM_ARGUMENT = 0;
const SCENE_ARGUMENT = 1;

export const createEditor = untupled(openEditor);
type EditorArguments = [wasm: BufferSource, scene?: string];

async function openEditor({ [WASM_ARGUMENT]: wasm, [SCENE_ARGUMENT]: scene }: EditorArguments) {
  const { instance } = await WebAssembly.instantiate(wasm);
  const api = getOrThrowWith(liftPredicate(isEditor)(instance.exports), missingEngine);

  const command: EditCommand = match(fromNullishOr(scene), {
    onNone: constant("new" as const),
    onSome: withInput({ key: "scene", run: openScene }),
  });

  return {
    close: closeEditor.bind(api),
    diagram: withInput({ key: "diagram", run: diagramCommand.bind(api) }),
    edit: withInput({ key: "edit", run: editCommand.bind(api) }),
    initial: send({ api, command }),
    reset: resetEditor.bind(api),
  };
}

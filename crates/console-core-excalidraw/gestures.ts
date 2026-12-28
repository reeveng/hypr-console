import { withInput } from "./inputs.ts";
import { match as matchBoolean } from "effect/Boolean";
import { constVoid } from "effect/Function";
import { exhaustive, type, when } from "effect/Match";
import { get, getAndSet, incrementAndGet, make, set } from "effect/MutableRef";
import { match, none, some, fromNullishOr } from "effect/Option";
import type {
  Gestures,
  Item,
  Path,
  Point,
  Press,
  Preview,
  WorkerReply,
  WorkerRequest,
} from "./types.ts";

const EMPTY = 0;

type Active = { id: number; preview: Preview };
type Delivery = PromiseWithResolvers<Item | null>;
type Opening = { wasm?: BufferSource; signal: AbortSignal };

function readPromise({ promise }: Delivery) {
  return promise;
}

function noGesture(): Promise<never> {
  return Promise.reject(new Error("No active gesture"));
}

function fail({ error }: { error: Error }): never {
  throw error;
}

function deliver(this: { item: Item | null }, { resolve }: Delivery) {
  resolve(this.item);
}

function movePointer(this: { at: Point; post: Worker["postMessage"] }, { id }: Active) {
  this.post({ at: this.at, id, kind: "move" } satisfies WorkerRequest);
}

function showPreview(this: { id: number; path?: Path }, { id, preview }: Active) {
  matchBoolean(this.id === id, {
    onFalse: constVoid,
    onTrue: preview.bind(this, { path: this.path }),
  });
}

/** Releases can overlap the next press. Keep their promises independent and show only the current preview. */
class GestureSession implements Gestures {
  readonly #worker = new Worker(new URL("gesture-worker.mjs", import.meta.url), { type: "module" });
  readonly #post = this.#worker.postMessage.bind(this.#worker);
  readonly #opening = Promise.withResolvers<Gestures>();
  readonly #current = make(none<Active>());
  readonly #fault = make(none<Error>());
  readonly #next = make(EMPTY);
  readonly #pending = new Map<number, Delivery>();

  open({ wasm, signal }: Opening) {
    signal.addEventListener("abort", this.#close.bind(this), { once: true });
    this.#worker.addEventListener("error", this.#error.bind(this));
    this.#worker.addEventListener("message", this.#message.bind(this));
    this.#send({ message: { kind: "open", wasm } });

    return this.#opening.promise;
  }

  #send({ message }: { message: WorkerRequest }) {
    this.#post(message);
  }

  #close() {
    this.#stop({ error: new DOMException("Drawing closed", "AbortError") });
  }

  #error({ message }: ErrorEvent) {
    this.#failed({ message: message || "Drawing engine stopped" });
  }

  #failed({ message }: { message: string }) {
    this.#stop({ error: new Error(message) });
  }

  #stop({ error }: { error: Error }) {
    this.#worker.terminate();
    set(this.#fault, some(error));
    set(this.#current, none());
    this.#opening.reject(error);

    for (const delivery of this.#pending.values()) {
      delivery.reject(error);
    }

    this.#pending.clear();
  }

  #ready() {
    this.#opening.resolve(this);
  }

  #preview({ id, path }: { id: number; path?: Path }) {
    const current = get(this.#current);

    match(current, { onNone: constVoid, onSome: showPreview.bind({ id, path }) });
  }

  #finished({ id, item }: { id: number; item: Item | null }) {
    match(fromNullishOr(this.#pending.get(id)), {
      onNone: constVoid,
      onSome: deliver.bind({ item }),
    });
    this.#pending.delete(id);
  }

  readonly #dispatch = type<WorkerReply>().pipe(
    when({ kind: "ready" }, this.#ready.bind(this)),
    when({ kind: "failed" }, this.#failed.bind(this)),
    when({ kind: "preview" }, this.#preview.bind(this)),
    when({ kind: "finished" }, this.#finished.bind(this)),
    when({ kind: "converted" }, constVoid),
    exhaustive,
  );

  #message({ data }: MessageEvent<WorkerReply>) {
    this.#dispatch(data);
  }

  get pending() {
    return this.#pending.size;
  }

  #cancel({ id }: Active) {
    this.#send({ message: { id, kind: "cancel" } });
  }

  cancel() {
    match(getAndSet(this.#current, none()), { onNone: constVoid, onSome: this.#cancel.bind(this) });
  }

  #release({ id }: Active) {
    const delivery = Promise.withResolvers<Item | null>();

    this.#pending.set(id, delivery);
    this.#send({ message: { id, kind: "finish" } });

    return delivery.promise;
  }

  finish() {
    return match(get(this.#fault), {
      onNone: this.#finish.bind(this),
      onSome: Promise.reject.bind(Promise),
    });
  }

  #finish() {
    return match(getAndSet(this.#current, none()), {
      onNone: noGesture,
      onSome: this.#release.bind(this),
    });
  }

  move({ at }: { at: Point }) {
    match(get(this.#current), {
      onNone: constVoid,
      onSome: movePointer.bind({ at, post: this.#post }),
    });
  }

  async settled() {
    match(get(this.#fault), { onNone: constVoid, onSome: withInput({ key: "error", run: fail }) });
    await Promise.all([...this.#pending.values()].map(readPromise));
  }

  start({ tool, style, at, preview }: Press) {
    const id = incrementAndGet(this.#next);

    set(this.#current, some({ id, preview }));
    this.#send({ message: { at, id, kind: "start", style, tool } });
  }
}

export function gestures({ wasm, signal }: Opening): Promise<Gestures> {
  signal.throwIfAborted();

  return new GestureSession().open({ signal, wasm });
}

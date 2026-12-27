import type { Gestures, Item, Path, WorkerReply, WorkerRequest } from "./types.ts";
// A new press can already be in progress when the preceding release arrives.
// Keep releases in order and allow only the current gesture to repaint a draft.
export function gestures(wasm: BufferSource | undefined, signal: AbortSignal): Promise<Gestures> {
  return new Promise((resolve, reject) => {
    const worker = new Worker(new URL("./gesture-worker.mjs", import.meta.url), { type: "module" });
    const send = (message: WorkerRequest) => worker.postMessage(message);
    let next = 0,
      current: { id: number; preview(path?: Path): void } | undefined,
      fault: Error | undefined;
    const pending = new Map<number, PromiseWithResolvers<Item | null>>();

    function stop(error: Error) {
      worker.terminate();
      fault = error;
      current = undefined;
      reject(error);
      for (const delivery of pending.values()) delivery.reject(error);
      pending.clear();
    }
    signal.addEventListener("abort", () => stop(new DOMException("Drawing closed", "AbortError")), {
      once: true,
    });
    worker.onerror = (event) => stop(new Error(event.message || "Drawing engine stopped"));
    worker.onmessage = ({ data }: MessageEvent<WorkerReply>) => {
      switch (data.kind) {
        case "ready":
          resolve(api);
          break;
        case "failed":
          stop(new Error(data.message));
          break;
        case "preview":
          if (current?.id === data.id) current.preview(data.path);
          break;
        case "finished":
          pending.get(data.id)?.resolve(data.item);
          pending.delete(data.id);
          break;
      }
    };
    const api: Gestures = {
      start(tool, style, at, preview) {
        const id = ++next;
        current = { id, preview };
        send({ kind: "start", id, tool, style, at });
      },
      move(at) {
        if (current) send({ kind: "move", id: current.id, at });
      },
      cancel() {
        if (current) send({ kind: "cancel", id: current.id });
        current = undefined;
      },
      finish() {
        if (fault) return Promise.reject(fault);
        if (!current) return Promise.reject(new Error("No active gesture"));
        const { id } = current;
        current = undefined;
        const delivery = Promise.withResolvers<Item | null>();
        pending.set(id, delivery);
        send({ kind: "finish", id });
        return delivery.promise;
      },
      get busy() {
        return pending.size > 0;
      },
      async settled() {
        if (fault) throw fault;
        await Promise.all([...pending.values()].map((item) => item.promise));
      },
    };
    send({ kind: "open", wasm });
  });
}

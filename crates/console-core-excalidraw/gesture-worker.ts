import type { WorkerRequest, WorkerReply } from "./types.ts";
// A single drawing owns this worker, its Wasm memory and its active gesture.
// The host sends events in order. Only release can return a durable edit.
import { createEditor } from "./editor.ts";

let editor: Awaited<ReturnType<typeof createEditor>>;
let active: number | undefined;
const reply = (message: WorkerReply) => self.postMessage(message);

self.onmessage = async ({ data: message }: MessageEvent<WorkerRequest>) => {
  const { kind } = message;
  const id = "id" in message ? message.id : undefined;
  try {
    switch (kind) {
      case "diagram": {
        const bytes = message.wasm ?? (await load("console_core_excalidraw_mermaid.wasm"));
        if (!bytes) {
          reply({ kind: "converted", scene: { unavailable: "mermaid" } });
          return;
        }
        const converter = await createEditor(bytes);
        const scene = converter.diagram(message.source);
        converter.close();
        reply({ kind: "converted", scene });
        return;
      }
      case "open": {
        const bytes = message.wasm ?? (await load());
        if (!bytes) throw new Error("Missing drawing engine");
        editor = await createEditor(bytes);
        reply({ kind: "ready" });
        return;
      }
      case "start":
        editor.reset();
        editor.edit({ style: message.style });
        editor.edit({ choose: message.tool });
        editor.edit({ down: message.at });
        active = id;
        return;
      case "move":
        if (active !== id) return;
        reply({
          kind: "preview",
          id: message.id,
          path: editor.edit({ move: message.at }).paths.at(-1),
        });
        return;
      case "cancel":
        if (active === id) {
          editor.edit("cancel");
          active = undefined;
        }
        return;
      case "finish": {
        const scene = active === id ? editor.edit("up").scene : null;
        active = undefined;
        const item = scene ? JSON.parse(scene).elements[0] : null;
        reply({ kind: "finished", id: message.id, item });
        return;
      }
    }
  } catch (error) {
    active = undefined;
    reply({ kind: "failed", message: error instanceof Error ? error.message : String(error) });
  }
};

async function load(name = "console_core_excalidraw.wasm") {
  const url = new URL(name, import.meta.url);
  const response = await fetch(url);
  if (response.status === 404 && name === "console_core_excalidraw_mermaid.wasm") return null;
  if (!response.ok) throw new Error("Cannot load drawing engine");
  return response.arrayBuffer();
}

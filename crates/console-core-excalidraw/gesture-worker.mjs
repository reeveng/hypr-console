// A single drawing owns this worker, its Wasm memory and its active gesture.
// The host sends events in order. Only release can return a durable edit.
import { createEditor } from "./editor.mjs";

let editor;
let active;

self.onmessage = async ({ data: message }) => {
  const { kind, id } = message;
  try {
    switch (kind) {
      case "diagram": {
        const bytes = message.wasm ?? (await load("console_core_excalidraw_mermaid.wasm"));
        if (!bytes) {
          self.postMessage({ kind: "converted", scene: { unavailable: "mermaid" } });
          return;
        }
        const converter = await createEditor(bytes);
        const scene = converter.diagram(message.source);
        converter.close();
        self.postMessage({ kind: "converted", scene });
        return;
      }
      case "open": {
        const bytes = message.wasm ?? (await load());
        editor = await createEditor(bytes);
        self.postMessage({ kind: "ready" });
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
        self.postMessage({
          kind: "preview",
          id,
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
        self.postMessage({ kind: "finished", id, item });
        return;
      }
    }
  } catch (error) {
    active = undefined;
    self.postMessage({ kind: "failed", id, message: error.message });
  }
};

async function load(name = "console_core_excalidraw.wasm") {
  const url = new URL(name, import.meta.url);
  const response = await fetch(url);
  if (response.status === 404 && name === "console_core_excalidraw_mermaid.wasm") return null;
  if (!response.ok) throw new Error("Cannot load drawing engine");
  return response.arrayBuffer();
}

// One module instance per open drawing. The host chooses how to paint and save.
export async function createEditor(wasm, scene) {
  const { instance } = await WebAssembly.instantiate(wasm);
  const api = instance.exports;
  const encoder = new TextEncoder();
  const decoder = new TextDecoder("utf-8", { fatal: true });

  function send(command) {
    const bytes = encoder.encode(JSON.stringify(command));
    const offset = api.excalidraw_reserve(bytes.length);
    if (!offset) throw new RangeError("Drawing request exceeds the transfer limit");
    new Uint8Array(api.memory.buffer, offset, bytes.length).set(bytes);
    const length = api.excalidraw_dispatch();
    const reply = new Uint8Array(api.memory.buffer, api.excalidraw_reply(), length);
    const result = JSON.parse(decoder.decode(reply));
    if (result.error) throw new Error(result.error);
    return result;
  }

  return {
    initial: send(scene === undefined ? "new" : { open: scene }),
    reset: () => send("new"),
    diagram: (diagram) => send({ diagram }),
    edit: (edit) => send({ edit }),
    close: () => send("close"),
  };
}

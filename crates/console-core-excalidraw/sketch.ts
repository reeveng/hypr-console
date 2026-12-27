import type { Drawing } from "./types.ts";
// Excalidraw stores a byte string in a PNG tEXt chunk. PNG text is Latin-1,
// including the bytes above 127 that a Windows-1252 decoder would reinterpret.
const keyword = "application/vnd.excalidraw+json\0";
const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true });
const limit = 16 * 1024 * 1024;

function bytes(text: string) {
  return Uint8Array.from(text, (c) => c.charCodeAt(0));
}

function latin1(data: Uint8Array) {
  let text = "";
  for (let i = 0; i < data.length; i += 8192) {
    text += String.fromCharCode(...data.subarray(i, i + 8192));
  }
  return text;
}

function crc(data: Uint8Array) {
  let sum = 0xffffffff;
  for (const byte of data) {
    sum ^= byte;
    for (let i = 0; i < 8; i++) sum = (sum >>> 1) ^ (sum & 1 ? 0xedb88320 : 0);
  }
  return (sum ^ 0xffffffff) >>> 0;
}

async function transform(data: Uint8Array<ArrayBuffer>, stream: CompressionStream | DecompressionStream) {
  const reader = new Blob([data]).stream().pipeThrough(stream).getReader();
  const parts = [];
  let length = 0;
  for (;;) {
    const { value, done } = await reader.read();
    if (done) return new Uint8Array(await new Blob(parts).arrayBuffer());
    length += value.length;
    if (length > limit) {
      await reader.cancel();
      throw new RangeError("Sketch exceeds 16 MiB");
    }
    parts.push(value);
  }
}

export async function embed(canvas: HTMLCanvasElement, scene: Drawing) {
  const raw = encoder.encode(JSON.stringify(scene));
  if (raw.length > limit) throw new RangeError("Sketch exceeds 16 MiB");
  const compressed = await transform(raw, new CompressionStream("deflate"));
  const text =
    keyword +
    JSON.stringify({
      version: "1",
      encoding: "bstring",
      compressed: true,
      encoded: latin1(compressed),
    });
  const chunk = new Uint8Array(text.length + 12);
  const view = new DataView(chunk.buffer);
  view.setUint32(0, text.length);
  chunk.set(bytes("tEXt" + text), 4);
  view.setUint32(chunk.length - 4, crc(chunk.subarray(4, -4)));
  const png = await new Promise<Blob | null>((resolve) => canvas.toBlob(resolve, "image/png"));
  if (!png) throw new Error("Cannot encode picture");
  return new Blob([png.slice(0, -12), chunk, png.slice(-12)], { type: "image/png" });
}

function unpack(scene: Partial<Drawing> & { type?: string }) {
  if (scene?.type !== "excalidraw" || !Array.isArray(scene.elements)) {
    throw new Error("Invalid drawing");
  }
  return { elements: scene.elements, pictures: Object.values(scene.files ?? {}) };
}

async function decodeEntry(entry: Partial<Drawing> & { type?: string; encoding?: string; encoded?: string; compressed?: boolean }) {
  if (entry.type === "excalidraw") return unpack(entry);
  if (entry.encoding !== "bstring" || typeof entry.encoded !== "string") {
    throw new Error("Unknown sketch encoding");
  }
  const raw = bytes(entry.encoded);
  const json = entry.compressed ? await transform(raw, new DecompressionStream("deflate")) : raw;
  return unpack(JSON.parse(decoder.decode(json)));
}

// Only inspect metadata as text. Never mount or execute an imported SVG.
function readSvg(xml: string) {
  const marker = "<!-- payload-start -->";
  const start = xml.indexOf(marker);
  const end = xml.indexOf("<!-- payload-end -->", start + marker.length);
  if (start < 0 || end < 0 || !xml.includes("payload-type:application/vnd.excalidraw+json"))
    throw new Error("SVG has no embedded drawing");
  const data = atob(xml.slice(start + marker.length, end));
  const version = /<!-- payload-version:(\d+) -->/.exec(xml)?.[1] ?? "1";
  const json = version === "1" ? decoder.decode(bytes(data)) : data;
  return decodeEntry(JSON.parse(json));
}

export async function read({ sketch }: { sketch: Blob }) {
  if (sketch.size > 64 * 1024 * 1024) throw new RangeError("Sketch too large");
  const data = new Uint8Array(await sketch.arrayBuffer());
  if (latin1(data.subarray(0, 8)) !== "\x89PNG\r\n\x1a\n") {
    const source = decoder.decode(data);
    return source.trimStart().startsWith("<") ? readSvg(source) : unpack(JSON.parse(source));
  }
  const view = new DataView(data.buffer);
  for (let i = 8; i + 12 <= data.length;) {
    const end = i + 8 + view.getUint32(i);
    if (end + 4 > data.length) throw new Error("Truncated PNG");
    if (
      latin1(data.subarray(i + 4, i + 8)) === "tEXt" &&
      latin1(data.subarray(i + 8, i + 8 + keyword.length)) === keyword
    ) {
      if (crc(data.subarray(i + 4, end)) !== view.getUint32(end)) throw new Error("Damaged sketch");
      const entry = JSON.parse(latin1(data.subarray(i + 8 + keyword.length, end)));
      return decodeEntry(entry);
    }
    i = end + 4;
  }
  throw new Error("Picture has no embedded drawing");
}

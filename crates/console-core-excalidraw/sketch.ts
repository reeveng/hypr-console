/** Excalidraw stores a byte string in a PNG tEXt chunk. PNG text is Latin-1, including the bytes above 127 that a Windows-1252 decoder would reinterpret. */
import { compute } from "effect/encoding/Crc32";
import { match } from "effect/Boolean";
import { constant, constVoid } from "effect/Function";
import { value, when, exhaustive } from "effect/Match";
import { fromNullishOr, getOrThrowWith, liftPredicate } from "effect/Option";
import { type MutableRef, get, make, set } from "effect/MutableRef";
import { ensure, withInput } from "./inputs.ts";
import { isUnknown, isObject, isString, isNumber, isNullish } from "effect/Predicate";
import type { Drawing, Item, Picture } from "./types.ts";

const CHARACTER_CHUNK = 8192;
const BYTE_STEP = 1;
const KIB = 1024;
const MAX_IMAGE_MIB = 64;
const MAX_SCENE_MIB = 16;
const NOT_FOUND = -1;

const PNG_SIGNATURE_BYTES = 8;

const START = 0;
const WORD_BYTES = Uint32Array.BYTES_PER_ELEMENT;
const CHUNK_HEADER = WORD_BYTES + WORD_BYTES;
const CHUNK_OVERHEAD = CHUNK_HEADER + WORD_BYTES;

const keyword = "application/vnd.excalidraw+json\0";
const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true });
const limit = MAX_SCENE_MIB * KIB * KIB;

function bytes({ text }: { text: string }) {
  const buffer = new Uint8Array(text.length);
  const view = new DataView(buffer.buffer);

  for (let index = START; index < text.length; index += BYTE_STEP) {
    view.setUint8(index, text.codePointAt(index)!);
  }

  return buffer;
}

function latin1({ data }: { data: Uint8Array }) {
  let text = "";

  for (let index = 0; index < data.length; index += CHARACTER_CHUNK) {
    text += String.fromCodePoint(...data.subarray(index, index + CHARACTER_CHUNK));
  }

  return text;
}

async function transform({
  data,
  stream,
}: {
  data: Uint8Array<ArrayBuffer>;
  stream: CompressionStream | DecompressionStream;
}) {
  const parts: Uint8Array<ArrayBuffer>[] = [];
  const run = collect.bind({ length: make(START), parts });
  const output = new WritableStream<Uint8Array<ArrayBuffer>>({
    write: withInput({ key: "part", run }),
  });

  await new Blob([data]).stream().pipeThrough(stream).pipeTo(output);

  const blob = new Blob(parts);

  return new Uint8Array(await blob.arrayBuffer());
}

function collect(
  this: { length: MutableRef<number>; parts: Uint8Array<ArrayBuffer>[] },
  { part }: { part: Uint8Array<ArrayBuffer> },
) {
  const length = get(this.length) + part.length;

  checkSize({ length });
  set(this.length, length);
  this.parts.push(part);
}

function tooLarge(): never {
  throw new RangeError("Sketch exceeds 16 MiB");
}

function checkSize({ length }: { length: number }) {
  match(length > limit, { onFalse: constVoid, onTrue: tooLarge });
}

function encodingFailed(): never {
  throw new Error("Cannot encode picture");
}

export async function embed({ canvas, scene }: { canvas: HTMLCanvasElement; scene: Drawing }) {
  const raw = encoder.encode(JSON.stringify(scene));

  checkSize({ length: raw.length });
  const compressed = await transform({ data: raw, stream: new CompressionStream("deflate") });
  const text =
    keyword +
    JSON.stringify({
      compressed: true,
      encoded: latin1({ data: compressed }),
      encoding: "bstring",
      version: "1",
    });
  const chunk = new Uint8Array(text.length + CHUNK_OVERHEAD);
  const view = new DataView(chunk.buffer);

  view.setUint32(START, text.length);
  chunk.set(bytes({ text: `tEXt${text}` }), WORD_BYTES);
  view.setUint32(chunk.length - WORD_BYTES, compute(chunk.subarray(WORD_BYTES, -WORD_BYTES)));
  const encoding = Promise.withResolvers<Blob | null>();

  canvas.toBlob(encoding.resolve, "image/png");
  const png = getOrThrowWith(fromNullishOr(await encoding.promise), encodingFailed);

  return new Blob([png.slice(START, -CHUNK_OVERHEAD), chunk, png.slice(-CHUNK_OVERHEAD)], {
    type: "image/png",
  });
}

export function parseJson({ text }: { text: string }): unknown {
  const result: unknown = JSON.parse(text);

  return result;
}

function validGroups(groups: unknown): groups is string[] | null | undefined {
  return isNullish(groups) || (Array.isArray(groups) && groups.every(isString));
}

function validBinding(binding: unknown): binding is { id: string; type: string } {
  return isObject(binding) && isString(binding.id) && isString(binding.type);
}

function validBindings(entries: unknown): entries is Item["boundElements"] | undefined {
  return isNullish(entries) || (Array.isArray(entries) && entries.every(validBinding));
}

function hasIdentity(input: unknown): input is Item {
  return (
    isObject(input) &&
    isString(input.id) &&
    isString(input.type) &&
    isNumber(input.x) &&
    isNumber(input.y) &&
    isNumber(input.width) &&
    isNumber(input.height) &&
    validGroups(input.groupIds) &&
    validBindings(input.boundElements)
  );
}

export function isPicture(input: unknown): input is Picture {
  return (
    isObject(input) &&
    isString(input.id) &&
    isString(input.dataURL) &&
    isString(input.mimeType) &&
    isNumber(input.created)
  );
}

function isFiles(input: unknown): input is Drawing["files"] {
  return isObject(input) && Object.values(input).every(isPicture);
}

function hasElements(scene: unknown): scene is { elements: Item[]; files?: unknown } {
  return isObject(scene) && Array.isArray(scene.elements) && scene.elements.every(hasIdentity);
}

function invalidElements(): never {
  throw new TypeError("Invalid drawing elements");
}

function invalidPictures(): never {
  throw new TypeError("Invalid drawing pictures");
}

/** Keep unfamiliar element types so older editors can round-trip newer drawings. */
export function drawing({ scene }: { scene: unknown }): Drawing {
  const { elements, files } = getOrThrowWith(liftPredicate(hasElements)(scene), invalidElements);

  return { elements, files: getOrThrowWith(liftPredicate(isFiles)(files ?? {}), invalidPictures) };
}

function unpack({ scene }: { scene: unknown }) {
  ensure({ condition: isObject(scene) && scene.type === "excalidraw", message: "Invalid drawing" });
  const { elements, files } = drawing({ scene });

  return { elements, pictures: Object.values(files) };
}

function invalidEntry(): never {
  throw new TypeError("Invalid sketch entry");
}

function unknownEncoding(): never {
  throw new Error("Unknown sketch encoding");
}

function decompress({ data }: { data: Uint8Array<ArrayBuffer> }) {
  return transform({ data, stream: new DecompressionStream("deflate") });
}

async function decodeBytes({ encoded, compressed }: { encoded: string; compressed?: unknown }) {
  const data = bytes({ text: encoded });
  const json = await match(compressed === true, {
    onFalse: constant(data),
    onTrue: decompress.bind(globalThis, { data }),
  });

  return unpack({ scene: parseJson({ text: decoder.decode(json) }) });
}

function isEncoded(entry: unknown): entry is { encoded: string; compressed?: unknown } {
  return isObject(entry) && entry.encoding === "bstring" && isString(entry.encoded);
}

function decodeEntry({ entry }: { entry: unknown }) {
  return value(entry).pipe(
    when({ type: "excalidraw" }, unpack.bind(globalThis, { scene: entry })),
    when(isEncoded, decodeBytes),
    when(isObject, unknownEncoding),
    when(isUnknown, invalidEntry),
    exhaustive,
  );
}

function byteString({ text }: { text: string }) {
  return decoder.decode(bytes({ text }));
}

/** Only inspect metadata as text. Never mount or execute an imported SVG. */
function readSvg({ xml }: { xml: string }) {
  const marker = "<!-- payload-start -->";
  const start = xml.indexOf(marker);
  const end = xml.indexOf("<!-- payload-end -->", start + marker.length);

  ensure({
    condition:
      start !== NOT_FOUND &&
      end !== NOT_FOUND &&
      xml.includes("payload-type:application/vnd.excalidraw+json"),
    message: "SVG has no embedded drawing",
  });
  const data = atob(xml.slice(start + marker.length, end));
  const [, version = "1"] = /<!-- payload-version:(?<version>\d+) -->/u.exec(xml) ?? [];
  const json = match(version === "1", {
    onFalse: constant(data),
    onTrue: byteString.bind(globalThis, { text: data }),
  });

  return decodeEntry({ entry: parseJson({ text: json }) });
}

function readText({ data }: { data: Uint8Array }) {
  const source = decoder.decode(data);

  return match(source.trimStart().startsWith("<"), {
    onFalse: readJson.bind(globalThis, { text: source }),
    onTrue: readSvg.bind(globalThis, { xml: source }),
  });
}

function readJson({ text }: { text: string }) {
  return unpack({ scene: parseJson({ text }) });
}

function imageTooLarge(): never {
  throw new RangeError("Sketch too large");
}

export async function readSketch({ sketch }: { sketch: Blob }) {
  match(sketch.size > MAX_IMAGE_MIB * KIB * KIB, { onFalse: constVoid, onTrue: imageTooLarge });
  const data = new Uint8Array(await sketch.arrayBuffer());
  const magic = latin1({ data: data.subarray(START, PNG_SIGNATURE_BYTES) });

  return match(magic === "\u0089PNG\r\n\u001A\n", {
    onFalse: readText.bind(globalThis, { data }),
    onTrue: readPng.bind(globalThis, { data }),
  });
}

function readPng({ data }: { data: Uint8Array }) {
  const view = new DataView(data.buffer, data.byteOffset, data.byteLength);
  let index = PNG_SIGNATURE_BYTES;
  let found = false;
  let end = START;

  for (; !found && index + CHUNK_OVERHEAD <= data.length;) {
    end = index + CHUNK_HEADER + view.getUint32(index);
    ensure({ condition: end + WORD_BYTES <= data.length, message: "Truncated PNG" });
    found =
      latin1({ data: data.subarray(index + WORD_BYTES, index + CHUNK_HEADER) }) === "tEXt" &&
      latin1({
        data: data.subarray(index + CHUNK_HEADER, index + CHUNK_HEADER + keyword.length),
      }) === keyword;
    index = match(found, { onFalse: constant(end + WORD_BYTES), onTrue: constant(index) });
  }

  ensure({ condition: found, message: "Picture has no embedded drawing" });
  ensure({
    condition: compute(data.subarray(index + WORD_BYTES, end)) === view.getUint32(end),
    message: "Damaged sketch",
  });
  const text = latin1({ data: data.subarray(index + CHUNK_HEADER + keyword.length, end) });

  return decodeEntry({ entry: parseJson({ text }) });
}

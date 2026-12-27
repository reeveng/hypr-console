export type Pair = [number, number];
export interface Point { x: number; y: number }
export interface Box extends Point { w: number; h: number }
export interface Binding { elementId: string; gap: number; focus: number }
export interface Endpoints {
  startArrowhead?: string | null;
  endArrowhead?: string | null;
}
export interface Style extends Endpoints {
  strokeColor: string;
  strokeWidth: number;
  backgroundColor: string;
  fillStyle: string;
  strokeStyle: string;
  opacity: number;
}
export interface Typography {
  fontFamily: number;
  fontSize: number;
  textAlign: CanvasTextAlign;
}

// Keep unrecognised fields when editing a scene received from another host.
export interface Item extends Point, Partial<Style>, Partial<Typography> {
  id: string;
  type: string;
  width: number;
  height: number;
  index?: string | null;
  version: number;
  versionNonce: number;
  updated: number;
  isDeleted: boolean;
  locked: boolean;
  angle: number;
  groupIds: string[];
  frameId: string | null;
  containerId?: string | null;
  boundElements: { id: string; type: string }[] | null;
  points?: Pair[];
  startBinding?: Binding | null;
  endBinding?: Binding | null;
  elbowed?: boolean;
  text?: string;
  originalText?: string;
  lineHeight?: number;
  verticalAlign?: string;
  fileId?: string;
  name?: string;
  customData?: Record<string, unknown>;
  scale?: Pair;
  crop?: (Point & { width: number; height: number }) | null;
  [field: string]: unknown;
}

export interface Picture {
  id: string;
  dataURL: string;
  mimeType: string;
  created: number;
}
export interface Drawing {
  elements: Item[];
  files: Record<string, Picture>;
}
export type Images = Map<string, HTMLImageElement>;
export type Path = { points: Point[] };
export type Ink = { stroke: number; fill: number | null; width: number };
type SelectionEdit =
  | "all" | "group" | "ungroup" | "duplicate" | "delete" | "clear"
  | { nudge: Point }
  | { end_arrowhead: string | null }
  | { start_arrowhead: string | null };
export type Edit =
  | "undo" | "redo" | "cancel" | "up" | "backspace" | "finish"
  | { selection: SelectionEdit }
  | { style: Ink }
  | { choose: string }
  | { down: Point }
  | { move: Point }
  | { type: string };
export interface EditResult {
  scene: string | null;
  paths: Path[];
  effect: "save" | "repaint" | null;
  selection: [Point, Point] | null;
  tool: string;
  omitted: number;
  typing: string | null;
}
export type Diagram = Drawing | { unavailable: "mermaid" };
export type WorkerRequest =
  | { kind: "open"; wasm?: BufferSource }
  | { kind: "diagram"; source: string; wasm?: BufferSource }
  | { kind: "start"; id: number; style: Ink; tool: string; at: Point }
  | { kind: "move"; id: number; at: Point }
  | { kind: "cancel" | "finish"; id: number };
export type WorkerReply =
  | { kind: "ready" }
  | { kind: "failed"; message: string }
  | { kind: "converted"; scene: Diagram }
  | { kind: "preview"; id: number; path?: Path }
  | { kind: "finished"; id: number; item: Item | null };
export interface Gestures {
  start(tool: string, style: Ink, at: Point, preview: (path?: Path) => void): void;
  move(at: Point): void;
  cancel(): void;
  finish(): Promise<Item | null>;
  readonly busy: boolean;
  settled(): Promise<void>;
}
export type Vertex = { kind: "vertex" | "bend"; index: number; edge: Item };
export type Transform = { kind: "rotate" } | { kind: "resize"; sx: number; sy: number };
export type Handle = Point & { cursor: string } & (Transform | Vertex);
export type Selection = { box: Box; original: Item[]; at: Point };

export interface Pointer extends Point { tool: "laser" | "pointer"; button: "down" | "up" }
export interface Person { id?: string; pointer: Pointer; name: string }
export interface Island {
  added(data: { pictures: Picture[] }): void;
  unmount(): void;
  elements(): Item[];
  pictures(): Picture[];
  collaborated(update: { people: Person[] }): void;
  reconciled(update: { elements: Item[] }): void;
  rethemed(update: { theme: string }): void;
  picture(options: { side?: number }): Promise<HTMLCanvasElement>;
  sketch(): Promise<Blob>;
}
export interface MountOptions {
  element: HTMLElement;
  wasm?: BufferSource;
  elements: Item[];
  pictures: Picture[];
  mode: "drawing" | "reading";
  language?: string;
  theme: string;
  opened(event: { island: Island }): void;
  pointed(event: { pointer: Pointer }): void;
  failed?(error: Error): void;
}

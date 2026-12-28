import type { FunctionN } from "effect/Function";

export type HistoryDirection = "undo" | "redo";
export type LayerDirection = "back" | "front" | "backward" | "forward";
type EditEffect = "save" | "repaint";
type DiagramEngine = "mermaid";
type VertexKind = "vertex" | "bend";
type PointerTool = "laser" | "pointer";
type PointerButton = "down" | "up";
type DrawingMode = "drawing" | "reading";
export type Pair = [number, number];
export type Point = {
  x: number;
  y: number;
};
export type Box = {
  width: number;
  height: number;
} & Point;
export type Binding = {
  elementId: string;
  gap: number;
  focus: number;
};
export type Endpoints = {
  startArrowhead?: string | null;
  endArrowhead?: string | null;
};
export type Style = {
  strokeColor: string;
  strokeWidth: number;
  backgroundColor: string;
  fillStyle: string;
  strokeStyle: string;
  opacity: number;
} & Endpoints;
export type Typography = {
  fontFamily: number;
  fontSize: number;
  textAlign: CanvasTextAlign;
};

type Revision = { version: number; versionNonce: number; updated: number; isDeleted: boolean };
type Placement = Point & { width: number; height: number; angle: number; locked: boolean };
type LineGeometry = { points: Pair[]; elbowed: boolean };
type ArrowBindings = { startBinding?: Binding | null; endBinding?: Binding | null };
type TextContent = {
  text?: string;
  originalText?: string;
  lineHeight?: number;
  verticalAlign?: string;
};
type PictureGeometry = {
  fileId?: string;
  scale?: Pair;
  crop?: (Point & { width: number; height: number }) | null;
};
/** Keep unrecognised fields when editing a scene received from another host. */
export type Item = {
  id: string;
  type: string;
  index?: string | null;
  groupIds?: string[];
  frameId: string | null;
  containerId?: string | null;
  boundElements: { id: string; type: string }[] | null;
  name?: string;
  customData?: Record<string, unknown>;
  [field: string]: unknown;
} & Placement &
  Revision &
  Partial<LineGeometry> &
  ArrowBindings &
  TextContent &
  PictureGeometry &
  Partial<Style> &
  Partial<Typography>;

export type Picture = {
  id: string;
  dataURL: string;
  mimeType: string;
  created: number;
};
export type Drawing = {
  elements: Item[];
  files: Record<string, Picture>;
};
export type Images = Map<string, HTMLImageElement>;
export type Path = { points: Point[] };
export type Ink = { stroke: number; fill: number | null; width: number };
type SelectionEdit =
  | "all"
  | "group"
  | "ungroup"
  | "duplicate"
  | "delete"
  | "clear"
  | { nudge: Point }
  | { end_arrowhead: string | null }
  | { start_arrowhead: string | null };
export type Edit =
  | HistoryDirection
  | "cancel"
  | "up"
  | "backspace"
  | "finish"
  | { selection: SelectionEdit }
  | { style: Ink }
  | { choose: string }
  | { down: Point }
  | { move: Point }
  | { type: string };
export type EditResult = {
  scene: string | null;
  paths: Path[];
  effect: EditEffect | null;
  selection: [Point, Point] | null;
  tool: string;
  omitted: number;
  typing: string | null;
};
export type Diagram = Drawing | { unavailable: DiagramEngine };
export type Tagged<Variants> = {
  [Kind in keyof Variants]: { kind: Kind } & Variants[Kind];
}[keyof Variants];
export type WorkerCommands = {
  open: { wasm?: BufferSource };
  diagram: { source: string; wasm?: BufferSource };
  start: { id: number; style: Ink; tool: string; at: Point };
  move: { id: number; at: Point };
  cancel: { id: number };
  finish: { id: number };
};
export type WorkerRequest = Tagged<WorkerCommands>;
export type WorkerReply = Tagged<{
  ready: unknown;
  failed: { message: string };
  converted: { scene: Diagram };
  preview: { id: number; path?: Path };
  finished: { id: number; item: Item | null };
}>;
export type Preview = ({ path }: { path?: Path }) => void;
export type Press = { tool: string; style: Ink; at: Point; preview: Preview };
export type Gestures = {
  start: ({ tool, style, at, preview }: Press) => void;
  move: ({ at }: { at: Point }) => void;
  cancel: () => void;
  finish: () => Promise<Item | null>;
  readonly pending: number;
  settled: () => Promise<void>;
};
export type Vertex = Tagged<Record<VertexKind, { index: number; edge: Item }>>;
export type Transform = Tagged<{ rotate: unknown; resize: { sx: number; sy: number } }>;
export type Handle = Point & { cursor: string } & (Transform | Vertex);
export type Selection = { box: Box; original: Item[]; at: Point };

export type Pointer = {
  tool: PointerTool;
  button: PointerButton;
} & Point;
export type Person = {
  id?: string;
  pointer: Pointer;
  name: string;
};
export type Island = {
  added: ({ pictures }: { pictures: Picture[] }) => void;
  unmount: () => void;
  elements: () => Item[];
  pictures: () => Picture[];
  collaborated: ({ people }: { people: Person[] }) => void;
  reconciled: ({ elements }: { elements: Item[] }) => void;
  rethemed: ({ theme }: { theme: string }) => void;
  picture: ({ side }: { side?: number }) => Promise<HTMLCanvasElement>;
  sketch: () => Promise<Blob>;
};
export type MountOptions = {
  element: HTMLElement;
  wasm?: BufferSource;
  elements: Item[];
  pictures: Picture[];
  mode: DrawingMode;
  language?: string;
  theme: string;
  opened: ({ island }: { island: Island }) => void;
  pointed: ({ pointer }: { pointer: Pointer }) => void;
  failed?: FunctionN<[Error], void>;
};

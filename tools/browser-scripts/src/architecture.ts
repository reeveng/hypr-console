import { constant, type FunctionN } from "effect/Function";
import { isObject } from "effect/Predicate";
import { liftPredicate, getOrThrowWith } from "effect/Option";
import { perform } from "./decision.ts";

type Collection = {
  addClass: FunctionN<[name: string], Collection>;
  removeClass: FunctionN<[name: string], Collection>;
  edges: () => Collection;
};
type Tap = "tap";
type NodeSelector = "node";
type TapTarget = { target: { closedNeighborhood: () => Collection } };
type Graph = {
  elements: () => Collection;
  on: FunctionN<
    [event: Tap, selector: NodeSelector, callback: FunctionN<[TapTarget], void>],
    void
  > &
    FunctionN<[event: Tap, callback: FunctionN<[{ target: unknown }], void>], void>;
};
type GraphElements = { nodes: unknown[]; edges: unknown[] };
declare function cytoscape({
  ...options
}: {
  container: HTMLElement;
  elements: GraphElements;
  layout: {
    name: string;
    animate: boolean;
    nodeRepulsion: () => number;
    idealEdgeLength: () => number;
  };
  style: { selector: string; style: Record<string, string | number> }[];
}): Graph;

function ink({ name }: { name: string }) {
  return getComputedStyle(document.documentElement).getPropertyValue(`--${name}`).trim();
}

function painted({ kind, shape, color }: { kind: string; shape: string; color: string }) {
  return {
    selector: `node[type = "${kind}"]`,
    style: { "background-color": ink({ name: color }), shape },
  };
}

function isGraph(candidate: unknown): candidate is GraphElements {
  return isObject(candidate) && Array.isArray(candidate.nodes) && Array.isArray(candidate.edges);
}

function graphElements() {
  const candidate: unknown = JSON.parse(
    document.querySelector<HTMLElement>("#elements")!.textContent,
  );

  return getOrThrowWith(liftPredicate(candidate, isGraph), invalidGraph);
}

function invalidGraph() {
  return new Error("Invalid graph elements");
}

const REPULSION = 40_000;
const EDGE_LENGTH = 80;
const map = cytoscape({
  container: document.querySelector<HTMLElement>("#map")!,
  elements: graphElements(),
  layout: {
    animate: false,
    idealEdgeLength: constant(EDGE_LENGTH),
    name: "cose",
    nodeRepulsion: constant(REPULSION),
  },
  style: [
    {
      selector: "node",
      style: {
        color: ink({ name: "text" }),
        "font-size": 9,
        height: 14,
        label: "data(label)",
        "text-margin-y": 3,
        "text-valign": "bottom",
        "text-wrap": "wrap",
        width: 14,
      },
    },
    painted({ color: "pink", kind: "crate", shape: "ellipse" }),
    painted({ color: "sky", kind: "unit", shape: "round-rectangle" }),
    painted({ color: "lilac", kind: "internal", shape: "round-rectangle" }),
    painted({ color: "butter", kind: "binary", shape: "rectangle" }),
    painted({ color: "mint", kind: "program", shape: "hexagon" }),
    painted({ color: "peach", kind: "event-group", shape: "tag" }),
    painted({ color: "mauve", kind: "compositor", shape: "barrel" }),
    painted({ color: "mauve", kind: "socket", shape: "diamond" }),
    {
      selector: "edge",
      style: {
        "arrow-scale": 0.6,
        "curve-style": "bezier",
        "line-color": ink({ name: "edge" }),
        "target-arrow-color": ink({ name: "edge" }),
        "target-arrow-shape": "triangle",
        width: 1,
      },
    },
    { selector: 'edge[type = "ordering"]', style: { "line-style": "dashed" } },
    { selector: ".faded", style: { opacity: 0.12 } },
    {
      selector: "edge.lit",
      style: {
        color: ink({ name: "soft" }),
        "font-size": 8,
        label: "data(label)",
        "text-rotation": "autorotate",
      },
    },
  ],
});

function highlight({ target }: TapTarget) {
  const near = target.closedNeighborhood();

  map.elements().addClass("faded").removeClass("lit");
  near.removeClass("faded");
  near.edges().addClass("lit");
}

function resetGraph() {
  map.elements().removeClass("faded").removeClass("lit");
}

function clearSelection({ target }: { target: unknown }) {
  perform({ condition: target === map, run: resetGraph });
}

map.on("tap", "node", highlight);
map.on("tap", clearSelection);

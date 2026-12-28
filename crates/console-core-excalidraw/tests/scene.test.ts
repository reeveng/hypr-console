import { fromDiagram } from "../island.ts";
import { handleAt, relatedSelection, transform } from "../selection.ts";
import { bindArrow, editVertex } from "../links.ts";
import { worldPoints } from "../geometry.ts";
import { constNull } from "effect/Function";
import { getOrUndefined, none, fromNullishOr, map } from "effect/Option";
import type { Item, Pair } from "../types.ts";
import { test } from "node:test";
import assert from "node:assert/strict";
import { Scene, element, after } from "../scene.ts";

const FIRST = 0;
const NEXT = 1;
const ORIGIN = 0;
const ENDPOINTS = 2;

function readX({ x }: Item) {
  return x;
}

function readId({ id }: Item) {
  return id;
}

function sync({ author, peer, previous }: { peer: Scene; author: Scene; previous: number }) {
  peer.receive({ elements: author.all });
  assert.deepEqual(peer.all, author.all);
  const [revision] = peer.all;

  assert.ok(revision.version > previous);

  return revision.version;
}

type ArrowType = "arrow";

function isArrow(item: Item): item is Item & { type: ArrowType } {
  return item.type === "arrow";
}

function rounded(pair: Pair) {
  return pair.map(Math.round);
}

function positions({ arrow, scene }: { scene: Scene; arrow: Item }) {
  return worldPoints({ item: scene.get({ id: arrow.id })! }).map(rounded);
}

function checkOrder(
  this: { author: Scene; peer: Scene; box: Item; original: Item | undefined },
  { expected }: { expected: Item[] },
) {
  const { peer, author, box, original } = this;

  peer.receive({ elements: author.all });
  assert.deepEqual(peer.visible.map(readId), expected.map(readId));
  assert.deepEqual(peer.all, author.all);
  assert.equal(author.get({ id: box.id }), original);
}

await test("undo and redo are newer revisions, including deletes, across two editors", function sharedHistory() {
  const author = new Scene({ elements: [], mode: "drawing" });
  const peer = new Scene({ elements: [], mode: "reading" });
  const initialX = 12;
  const movedX = 20;
  const item = element({
    fields: { customData: { owner: "A" } },
    height: 40,
    type: "rectangle",
    width: 50,
    x: initialX,
    y: 0,
  });
  let previous = 0;

  author.commit({ elements: [item] });
  previous = sync({ author, peer, previous });
  author.commit({ elements: [{ ...author.all[FIRST], x: movedX }] });
  previous = sync({ author, peer, previous });

  for (const [command, x] of [
    ["undo", initialX],
    ["undo", getOrUndefined(none<number>())],
    ["redo", initialX],
    ["redo", movedX],
  ] as const) {
    author.history({ direction: command });
    previous = sync({ author, peer, previous });
    assert.equal(fromNullishOr(peer.visible.at(FIRST)).pipe(map(readX), getOrUndefined), x);
  }

  peer.commit({ elements: [{ ...item, x: 90 }] });
  assert.equal(peer.visible[FIRST].x, movedX);
  assert.deepEqual(peer.visible[FIRST].customData, item.customData);
});

await test("remote revisions and lower nonce ties survive undo of a local batch", function remoteEdits() {
  const first = element({ height: 1, type: "ellipse", width: 1, x: 1, y: 1 });
  const second = element({ height: 10, type: "frame", width: 10, x: 1, y: 1 });
  const scene = new Scene({ elements: [], mode: "drawing" });

  scene.commit({ elements: [first, second] });
  const winningX = 40;
  const newer = { ...scene.get({ id: first.id })!, version: 3, versionNonce: 7, x: 70 };

  scene.receive({ elements: [newer, { ...newer, versionNonce: 4, x: winningX }, newer] });
  scene.history({ direction: "undo" });
  assert.equal(scene.get({ id: first.id })!.x, winningX);
  assert.ok(scene.get({ id: second.id })!.isDeleted);
  scene.history({ direction: "redo" });
  assert.equal(scene.get({ id: first.id })!.x, winningX);
  assert.equal(scene.visible.length, [first, second].length);
});

await test("new fractional positions stay in drawing order across integer boundaries", function fractionalPositions() {
  let last = "Zz";

  const iterations = 20_000;

  for (let index = FIRST; index < iterations; index += NEXT) {
    const next = after({ key: last });

    assert.ok(next > last);
    last = next;
  }
});

await test("a converted diagram keeps labels and arrows attached through move, delete and undo", async function diagramBindings() {
  const { elements } = await fromDiagram({ source: "flowchart LR\nDoor --> Hall" });
  const scene = new Scene({ elements, mode: "drawing" });
  const [door, label] = scene.visible;
  const arrow = scene.visible.find(isArrow);
  const distance = 14;

  assert.ok(arrow);
  scene.commit({ elements: [{ ...door, x: door.x + distance }] });
  assert.equal(scene.get({ id: label.id })!.x, label.x + distance);
  assert.equal(scene.get({ id: arrow.id })!.x, arrow.x + distance);
  assert.equal(scene.get({ id: arrow.id })!.width, arrow.width - distance);
  scene.commit({ elements: [{ ...scene.get({ id: door.id })!, isDeleted: true }] });
  assert.ok(scene.get({ id: label.id })!.isDeleted);
  assert.equal(scene.get({ id: arrow.id })!.startBinding, constNull());
  scene.history({ direction: "undo" });
  assert.equal(scene.get({ id: arrow.id })!.startBinding!.elementId, door.id);
  assert.equal(scene.get({ id: label.id })!.isDeleted, false);
});

await test("group transforms and undo keep a bound arrow attached, including a reversed line", function groupTransforms() {
  const side = 40;
  const halfSide = 20;
  const gapEnd = 80;
  const centerX = 120;
  const scaledStart = 160;
  const half = 0.5;
  const rightAngle = Math.PI * half;
  const left = element({ height: 40, type: "rectangle", width: 40, x: 0, y: 0 });
  const right = element({ height: 40, type: "rectangle", width: 40, x: 80, y: 0 });
  const arrow = element({
    fields: {
      points: [
        [ORIGIN, ORIGIN],
        [-side, ORIGIN],
      ],
    },
    height: 0,
    type: "arrow",
    width: 40,
    x: 80,
    y: 20,
  });
  const scene = new Scene({ elements: [], mode: "drawing" });

  scene.commit({ elements: bindArrow({ end: left, item: arrow, start: right }) });

  const corner = handleAt({ at: { x: 120, y: 40 }, items: scene.visible, zoom: 1 });

  assert.ok(corner);
  assert.equal(corner.kind, "resize");
  scene.commit({
    elements: transform({
      gesture: corner,
      modifiers: { shiftKey: true },
      point: { x: 240, y: 80 },
    }),
  });
  assert.deepEqual(positions({ arrow, scene }), [
    [scaledStart, side],
    [gapEnd, side],
  ]);
  const handle = handleAt({ at: { x: 120, y: -24 }, items: scene.visible, zoom: 1 });

  assert.ok(handle);
  assert.equal(handle.kind, "rotate");
  scene.commit({
    elements: transform({
      gesture: handle,
      modifiers: { shiftKey: true },
      point: { x: 184, y: 40 },
    }),
  });
  assert.deepEqual(positions({ arrow, scene }), [
    [centerX, gapEnd],
    [centerX, ORIGIN],
  ]);
  assert.equal(scene.get({ id: right.id })!.angle, rightAngle);
  scene.history({ direction: "undo" });
  scene.history({ direction: "undo" });
  assert.deepEqual(positions({ arrow, scene }), [
    [gapEnd, halfSide],
    [side, halfSide],
  ]);
});

await test("a marquee around a label selects its group and related frame contents", function marqueeSelection() {
  const items = [
    { containerId: "box", id: "label" },
    { groupIds: ["group"], id: "box" },
    { groupIds: ["group"], id: "frame" },
    { frameId: "frame", id: "child" },
    { containerId: "child", id: "caption" },
    { frameId: "frame", id: "fixed", locked: true },
    { id: "outside" },
  ];

  assert.deepEqual(
    relatedSelection({ initial: ["label"], items }),
    new Set(["box", "label", "frame", "child", "caption"]),
  );
});

await test("layer moves keep labels together and preserve independent peer revisions", function layerMoves() {
  const author = new Scene({ elements: [], mode: "drawing" });
  const peer = new Scene({ elements: [], mode: "reading" });
  const box = element({ height: 40, type: "rectangle", width: 40, x: 0, y: 0 });
  const label = element({
    fields: { containerId: box.id, text: "A" },
    height: 20,
    type: "text",
    width: 20,
    x: 10,
    y: 10,
  });
  const first = element({ height: 30, type: "ellipse", width: 30, x: 0, y: 0 });
  const second = element({ height: 20, type: "line", width: 20, x: 0, y: 0 });

  author.commit({ elements: [box, label, first, second] });
  const original = author.get({ id: box.id });

  const order = checkOrder.bind({ author, box, original, peer });

  author.layer({ direction: "backward", items: [first] });
  order({ expected: [first, box, label, second] });
  author.layer({ direction: "backward", items: [second] });
  order({ expected: [first, second, box, label] });
  author.layer({ direction: "forward", items: [first] });
  order({ expected: [second, first, box, label] });
  author.layer({ direction: "front", items: [first, second] });
  order({ expected: [box, label, second, first] });
  author.history({ direction: "undo" });
  order({ expected: [second, first, box, label] });
  author.history({ direction: "redo" });
  order({ expected: [box, label, second, first] });
  author.layer({ direction: "back", items: [first, second] });
  order({ expected: [second, first, box, label] });
  author.layer({ direction: "front", items: [second] });
  order({ expected: [first, box, label, second] });
});

await test("dragging an endpoint rebinds both sides and undo preserves the bend", function rebindEndpoint() {
  const boxSize = 20;
  const midline = 10;
  const secondX = 100;
  const thirdX = 200;
  const span = 80;
  const bend = { x: 55, y: 35 };
  const boxes = [];

  for (const x of [ORIGIN, secondX, thirdX]) {
    boxes.push(element({ height: boxSize, type: "rectangle", width: boxSize, x, y: ORIGIN }));
  }

  const [first, second, third] = boxes;
  const arrow = element({
    fields: {
      points: [
        [ORIGIN, ORIGIN],
        [span, ORIGIN],
      ],
    },
    height: 0,
    type: "arrow",
    width: 80,
    x: 20,
    y: 10,
  });
  const scene = new Scene({ elements: boxes, mode: "drawing" });

  scene.commit({ elements: bindArrow({ end: second, item: arrow, start: first }) });

  const midpoint = handleAt({
    at: { x: 60, y: 10 },
    items: [scene.get({ id: arrow.id })!],
    zoom: 1,
  });

  assert.ok(midpoint);
  assert.equal(midpoint.kind, "bend");
  scene.commit({ elements: editVertex({ gesture: midpoint, point: bend, scene }) });
  const end = handleAt({ at: { x: 100, y: 10 }, items: [scene.get({ id: arrow.id })!], zoom: 1 });

  assert.ok(end);
  assert.equal(end.kind, "vertex");
  scene.commit({
    elements: editVertex({ gesture: end, point: { x: 200, y: 10 }, scene, target: third }),
  });
  assert.deepEqual(worldPoints({ item: scene.get({ id: arrow.id })! }), [
    [boxSize, midline],
    [bend.x, bend.y],
    [thirdX, midline],
  ]);
  assert.equal(scene.get({ id: arrow.id })!.endBinding!.elementId, third.id);
  assert.equal(scene.get({ id: third.id })!.boundElements![FIRST].id, arrow.id);
  assert.deepEqual(scene.get({ id: second.id })!.boundElements, []);
  scene.history({ direction: "undo" });
  assert.deepEqual(worldPoints({ item: scene.get({ id: arrow.id })! }), [
    [boxSize, midline],
    [bend.x, bend.y],
    [secondX, midline],
  ]);
  assert.equal(scene.get({ id: second.id })!.boundElements![FIRST].id, arrow.id);
  assert.equal(scene.get({ id: arrow.id })!.endBinding!.elementId, second.id);
  assert.equal(scene.get({ id: third.id })!.boundElements, constNull());
  scene.history({ direction: "undo" });
  assert.equal(scene.get({ id: arrow.id })!.points!.length, ENDPOINTS);
});

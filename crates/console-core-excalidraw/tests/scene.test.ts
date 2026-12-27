import type { Item } from "../types.ts";
import { test } from "node:test";
import assert from "node:assert/strict";
import { Scene, element, after } from "../scene.ts";

test("undo and redo are newer revisions, including deletes, across two editors", () => {
  const a = new Scene([], "drawing"),
    b = new Scene([], "reading");
  const item = element("rectangle", 12, 0, 50, 40, { customData: { owner: "A" } });
  let previous = 0;
  function sync() {
    b.receive(a.all);
    assert.deepEqual(b.all, a.all);
    assert.ok(b.all[0].version > previous);
    previous = b.all[0].version;
  }
  a.commit([item]);
  sync();
  a.commit([{ ...a.all[0], x: 20 }]);
  sync();
  for (const [command, x] of [
    ["undo", 12],
    ["undo", undefined],
    ["redo", 12],
    ["redo", 20],
  ] as const) {
    a.history(command);
    sync();
    assert.equal(b.visible[0]?.x, x);
  }
  b.commit([{ ...item, x: 90 }]);
  assert.equal(b.visible[0].x, 20);
  assert.deepEqual(b.visible[0].customData, item.customData);
});

test("remote revisions and lower nonce ties survive undo of a local batch", () => {
  const a = element("ellipse", 1, 1, 1, 1),
    b = element("frame", 1, 1, 10, 10);
  const scene = new Scene([], "drawing");
  scene.commit([a, b]);
  const newer = { ...scene.get(a.id)!, version: 3, versionNonce: 7, x: 70 };
  scene.receive([newer, { ...newer, versionNonce: 4, x: 40 }, newer]);
  scene.history("undo");
  assert.equal(scene.get(a.id)!.x, 40);
  assert.ok(scene.get(b.id)!.isDeleted);
  scene.history("redo");
  assert.equal(scene.get(a.id)!.x, 40);
  assert.equal(scene.visible.length, 2);
});

test("new fractional positions stay in drawing order across integer boundaries", () => {
  let last = "Zz";
  for (let n = 0; n < 20000; n++) {
    const next = after(last);
    assert.ok(next > last);
    last = next;
  }
});

test("a converted diagram keeps labels and arrows attached through move, delete and undo", async () => {
  const { fromDiagram } = await import("../diagram.ts");
  const { elements } = await fromDiagram({ source: "flowchart LR\nDoor --> Hall" });
  const scene = new Scene(elements, "drawing");
  const [door, label] = scene.visible;
  const arrow = scene.visible.find((item) => item.type === "arrow");
  assert.ok(arrow);
  scene.commit([{ ...door, x: door.x + 14 }]);
  assert.equal(scene.get(label.id)!.x, label.x + 14);
  assert.equal(scene.get(arrow.id)!.x, arrow.x + 14);
  assert.equal(scene.get(arrow.id)!.width, arrow.width - 14);
  scene.commit([{ ...scene.get(door.id)!, isDeleted: true }]);
  assert.ok(scene.get(label.id)!.isDeleted);
  assert.equal(scene.get(arrow.id)!.startBinding, null);
  scene.history("undo");
  assert.equal(scene.get(arrow.id)!.startBinding?.elementId, door.id);
  assert.equal(scene.get(label.id)!.isDeleted, false);
});

test("group transforms and undo keep a bound arrow attached, including a reversed line", async () => {
  const { handleAt, transform } = await import("../selection.ts");
  const { worldPoints } = await import("../geometry.ts");
  const { bindArrow } = await import("../links.ts");
  const left = element("rectangle", 0, 0, 40, 40);
  const right = element("rectangle", 80, 0, 40, 40);
  const arrow = element("arrow", 80, 20, 40, 0, {
    points: [
      [0, 0],
      [-40, 0],
    ],
  });
  const scene = new Scene([], "drawing");
  scene.commit(bindArrow(arrow, right, left));
  const positions = () => worldPoints(scene.get(arrow.id)!).map((pair) => pair.map(Math.round));
  const corner = handleAt(scene.visible, { x: 120, y: 40 }, 1);
  assert.ok(corner?.kind === "resize");
  scene.commit(transform(corner, { x: 240, y: 80 }, { shiftKey: true }));
  assert.deepEqual(positions(), [
    [160, 40],
    [80, 40],
  ]);
  const handle = handleAt(scene.visible, { x: 120, y: -24 }, 1);
  assert.ok(handle?.kind === "rotate");
  scene.commit(transform(handle, { x: 184, y: 40 }, { shiftKey: true }));
  assert.deepEqual(positions(), [
    [120, 80],
    [120, 0],
  ]);
  assert.equal(scene.get(right.id)!.angle, Math.PI / 2);
  scene.history("undo");
  scene.history("undo");
  assert.deepEqual(positions(), [
    [80, 20],
    [40, 20],
  ]);
});

test("a marquee around a label selects its group and related frame contents", async () => {
  const { relatedSelection } = await import("../selection.ts");
  const items = [
    { id: "label", containerId: "box" },
    { id: "box", groupIds: ["group"] },
    { id: "frame", groupIds: ["group"] },
    { id: "child", frameId: "frame" },
    { id: "caption", containerId: "child" },
    { id: "fixed", frameId: "frame", locked: true },
    { id: "outside" },
  ];
  assert.deepEqual(
    relatedSelection(items, ["label"]),
    new Set(["box", "label", "frame", "child", "caption"]),
  );
});

test("layer moves keep labels together and preserve independent peer revisions", () => {
  const author = new Scene([], "drawing");
  const peer = new Scene([], "reading");
  const box = element("rectangle", 0, 0, 40, 40);
  const label = element("text", 10, 10, 20, 20, { containerId: box.id, text: "A" });
  const a = element("ellipse", 0, 0, 30, 30);
  const b = element("line", 0, 0, 20, 20);
  author.commit([box, label, a, b]);
  const original = author.get(box.id);
  const order = (expected: Item[]) => {
    peer.receive(author.all);
    assert.deepEqual(peer.visible.map((item) => item.id), expected.map((item) => item.id));
    assert.deepEqual(peer.all, author.all);
    assert.equal(author.get(box.id), original);
  };
  author.layer([a], "backward");
  order([a, box, label, b]);
  author.layer([b], "backward");
  order([a, b, box, label]);
  author.layer([a], "forward");
  order([b, a, box, label]);
  author.layer([a, b], "front");
  order([box, label, b, a]);
  author.history("undo");
  order([b, a, box, label]);
  author.history("redo");
  order([box, label, b, a]);
  author.layer([a, b], "back");
  order([b, a, box, label]);
  author.layer([b], "front");
  order([a, box, label, b]);
});

test("dragging an endpoint rebinds both sides and undo preserves the bend", async () => {
  const { handleAt } = await import("../selection.ts");
  const { bindArrow, editVertex } = await import("../links.ts");
  const { worldPoints } = await import("../geometry.ts");
  const boxes = [0, 100, 200].map((x) => element("rectangle", x, 0, 20, 20));
  const [a, b, c] = boxes;
  const arrow = element("arrow", 20, 10, 80, 0, { points: [[0, 0], [80, 0]] });
  const scene = new Scene(boxes, "drawing");
  scene.commit(bindArrow(arrow, a, b));
  const edge = () => scene.get(arrow.id)!;
  const midpoint = handleAt([edge()], { x: 60, y: 10 }, 1);
  assert.ok(midpoint?.kind === "bend");
  scene.commit(editVertex(midpoint, { x: 55, y: 35 }, scene));
  const end = handleAt([edge()], { x: 100, y: 10 }, 1);
  assert.ok(end?.kind === "vertex");
  scene.commit(editVertex(end, { x: 200, y: 10 }, scene, c));
  assert.deepEqual(worldPoints(edge()), [[20, 10], [55, 35], [200, 10]]);
  assert.equal(edge().endBinding?.elementId, c.id);
  assert.equal(scene.get(c.id)!.boundElements?.[0].id, arrow.id);
  assert.deepEqual(scene.get(b.id)!.boundElements, []);
  scene.history("undo");
  assert.deepEqual(worldPoints(edge()), [[20, 10], [55, 35], [100, 10]]);
  assert.equal(scene.get(b.id)!.boundElements?.[0].id, arrow.id);
  assert.equal(edge().endBinding?.elementId, b.id);
  assert.equal(scene.get(c.id)!.boundElements, null);
  scene.history("undo");
  assert.equal(edge().points?.length, 2);
});

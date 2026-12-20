// Run: npm test
import { test } from "node:test";
import assert from "node:assert/strict";
import {
  arrowBendTo,
  arrowElbowPoints,
  arrowHandleAt,
  arrowMidpoint,
  avgLuma,
  clearDarkCache,
  DARK_LUMA,
  isTiny,
  markRect,
  moved,
  noteAt,
  noteBox,
  type ArrowNote,
  type Note,
} from "./annotate.ts";

// Text width = 10px per character, enough to test text boxes without a real canvas.
const c = { font: "", measureText: (t: string) => ({ width: t.length * 10 }) } as unknown as CanvasRenderingContext2D;
const red = "#ef4444";

test("hit-testing picks the topmost note, arrows by distance, boxes by edge", () => {
  const notes: Note[] = [
    { kind: "rect", color: red, r: { x: 0, y: 0, w: 200, h: 200 } },
    { kind: "arrow", color: red, a: { x: 0, y: 300 }, b: { x: 100, y: 300 } },
    { kind: "step", color: red, at: { x: 150, y: 150 } },
    { kind: "text", color: red, at: { x: 400, y: 0 }, text: "hi\nlonger" },
  ];
  assert.equal(noteAt(c, notes, { x: 1, y: 100 }, 1), 0, "on the box edge");
  assert.equal(noteAt(c, notes, { x: 100, y: 100 }, 1), -1, "inside the box, away from its edge");
  assert.equal(noteAt(c, notes, { x: 50, y: 305 }, 1), 1, "near the arrow line");
  assert.equal(noteAt(c, notes, { x: 50, y: 330 }, 1), -1, "far from the arrow");
  assert.equal(noteAt(c, notes, { x: 150, y: 150 }, 1), 2, "step inside the box wins (on top)");
  assert.equal(noteAt(c, notes, { x: 455, y: 30 }, 1), 3, "second, longer text line");
});

test("pen strokes are hit near the ink only, and move with their points", () => {
  // An L stroke, 5 px thick at 200% scaling.
  const pen: Note = { kind: "pen", color: red, size: 5, pts: [[0, 0, 0.5], [0, 100, 0.5], [100, 100, 0.5]], pen: false };
  assert.equal(noteAt(c, [pen], { x: 15, y: 50 }, 2), 0, "within reach of the ink (8*2 + 5)");
  assert.equal(noteAt(c, [pen], { x: 60, y: 50 }, 2), -1, "inside its bounds, away from the ink");
  assert.deepEqual(noteBox(c, pen, 2), { x: -5, y: -5, w: 110, h: 110 });
  assert.deepEqual(moved(pen, 3, 4), { ...pen, pts: [[3, 4, 0.5], [3, 104, 0.5], [103, 104, 0.5]] });
  assert.equal(isTiny({ ...pen, pts: [[5, 5, 0.5]] }, 1), false, "a single click leaves a dot");
});

test("text box grows with lines and longest line", () => {
  assert.deepEqual(noteBox(c, { kind: "text", color: red, at: { x: 5, y: 5 }, text: "ab\nabcd" }, 2), { x: 5, y: 5, w: 40, h: 90 });
});

test("moving and tiny checks", () => {
  const a: Note = { kind: "arrow", color: red, a: { x: 0, y: 0 }, b: { x: 10, y: 0 } };
  assert.deepEqual(moved(a, 5, 7), { ...a, a: { x: 5, y: 7 }, b: { x: 15, y: 7 } });
  assert.equal(isTiny(a, 1), false);
  assert.equal(isTiny(a, 2), true, "10px is too short at 200% scaling");
  assert.equal(isTiny({ kind: "mark", color: red, r: { x: 0, y: 0, w: 50, h: 2 } }, 1), true);
});

test("highlighter: dark-mode backgrounds count as dark, white pages as light", () => {
  const fill = (r: number, g: number, b: number) => new Uint8ClampedArray(Array(64).fill([r, g, b, 255]).flat());
  assert.ok(avgLuma(fill(0x0d, 0x11, 0x17)) < DARK_LUMA); // GitHub dark
  assert.ok(avgLuma(fill(0x1e, 0x1e, 0x1e)) < DARK_LUMA); // VS Code dark
  assert.ok(avgLuma(fill(255, 255, 255)) >= DARK_LUMA);
  assert.ok(avgLuma(fill(0xf3, 0xf4, 0xf6)) >= DARK_LUMA); // light grey UI
  clearDarkCache();
});

test("single-axis highlighter drags expand to a usable band without breaking accidental-click drops", () => {
  const bounds = { x: 10, y: 20, w: 400, h: 300 };
  const horiz = markRect({ x: 50, y: 100 }, { x: 200, y: 100 }, bounds, 1);
  assert.equal(horiz.x, 50);
  assert.equal(horiz.w, 150);
  assert.equal(horiz.h, 18);
  assert.equal(isTiny({ kind: "mark", color: red, r: horiz }, 1), false);

  const vert = markRect({ x: 120, y: 40 }, { x: 120, y: 180 }, bounds, 1);
  assert.equal(vert.y, 40);
  assert.equal(vert.h, 140);
  assert.equal(vert.w, 18);
  assert.equal(isTiny({ kind: "mark", color: red, r: vert }, 1), false);

  const edge = markRect({ x: 50, y: 21 }, { x: 180, y: 21 }, bounds, 1);
  assert.equal(edge.y, bounds.y);
  assert.equal(edge.h, 18);

  const click = markRect({ x: 100, y: 100 }, { x: 102, y: 100 }, bounds, 1);
  assert.equal(isTiny({ kind: "mark", color: red, r: click }, 1), true);
});

test("curved arrows bend through midpoint, snap straight, hit-test, and move cleanly", () => {
  const straight: ArrowNote = { kind: "arrow", color: red, a: { x: 0, y: 100 }, b: { x: 200, y: 100 } };
  assert.deepEqual(arrowMidpoint(straight), { x: 100, y: 100 });

  // Dragging midpoint to (100, 40) bends the curve so its on-curve midpoint IS (100, 40).
  const curved = arrowBendTo(straight, { x: 100, y: 40 }, 1);
  assert.ok(curved.c);
  assert.deepEqual(arrowMidpoint(curved), { x: 100, y: 40 });
  assert.equal(arrowHandleAt(curved, { x: 100, y: 40 }, 1), "m");

  // Exact bounding box reaches y=40 (curve apex), not y=-20 (control point).
  const box = noteBox(c, curved, 1);
  assert.equal(box.y, 40);
  assert.equal(box.h, 60);

  // Hit-testing hits the curved apex, misses the straight chord.
  assert.equal(noteAt(c, [curved], { x: 100, y: 40 }, 1), 0);
  assert.equal(noteAt(c, [curved], { x: 100, y: 100 }, 1), -1);

  // Dragging near the straight chord snaps cleanly back to straight (c cleared).
  const snapped = arrowBendTo(curved, { x: 100, y: 97 }, 1);
  assert.equal(snapped.c, undefined);

  // Moving translates a, b, and c together.
  const shifted = moved(curved, 10, 20) as ArrowNote;
  assert.deepEqual(arrowMidpoint(shifted), { x: 110, y: 60 });
});

test("elbow arrows compute 90-degree waypoints, bend, hit-test, and move", () => {
  const elbow: ArrowNote = { kind: "arrow", color: red, a: { x: 0, y: 0 }, b: { x: 200, y: 100 }, style: "elbow" };
  const pts = arrowElbowPoints(elbow);
  assert.equal(pts.length, 4);
  assert.deepEqual(pts[1], { x: 100, y: 0 });
  assert.deepEqual(pts[2], { x: 100, y: 100 });
  assert.deepEqual(arrowMidpoint(elbow), { x: 100, y: 50 });

  const bent = arrowBendTo(elbow, { x: 140, y: 50 }, 1);
  assert.equal(bent.elbow, 140);
  assert.equal(noteAt(c, [bent], { x: 140, y: 50 }, 1), 0);
  assert.equal(noteAt(c, [bent], { x: 50, y: 50 }, 1), -1);

  const shifted = moved(bent, 25, 10) as ArrowNote;
  assert.equal(shifted.elbow, 165);
});

test("auto multi-bend arrows hit-test, bound, handle, and move all waypoints", () => {
  const pts = [{ x: 100, y: 0 }, { x: 100, y: 100 }, { x: 0, y: 100 }, { x: 0, y: 200 }];
  const auto: ArrowNote = { kind: "arrow", color: red, a: pts[0], b: pts[3], style: "auto", pts };
  assert.equal(isTiny(auto, 1), false);
  assert.deepEqual(noteBox(c, auto, 1), { x: 0, y: 0, w: 100, h: 200 });
  assert.equal(noteAt(c, [auto], { x: 50, y: 100 }, 1), 0);
  assert.equal(noteAt(c, [auto], { x: 50, y: 50 }, 1), -1);
  assert.equal(arrowHandleAt(auto, { x: 100, y: 100 }, 1), 1);

  const shifted = moved(auto, 10, 20) as ArrowNote;
  assert.deepEqual(shifted.pts?.[1], { x: 110, y: 120 });
});

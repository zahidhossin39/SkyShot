// Run: npm test
import { test } from "node:test";
import assert from "node:assert/strict";
import { beautifyPolyline, OneEuroFilter, recognize, resized, smoothStroke, snapAngle, strokePath } from "./ink.ts";

type P = { x: number; y: number };
// Repeatable hand wobble: up to ±amp px.
let seed = 7;
const wobble = (amp: number) => ((seed = (seed * 16807) % 2147483647) / 2147483647 - 0.5) * 2 * amp;
const along = (a: P, b: P, n: number, amp: number): P[] =>
  Array.from({ length: n }, (_, i) => ({ x: a.x + ((b.x - a.x) * i) / n + wobble(amp), y: a.y + ((b.y - a.y) * i) / n + wobble(amp) }));
const MIN = 30;

test("a wobbly near-level stroke snaps to a level line", () => {
  const s = recognize(along({ x: 10, y: 100 }, { x: 310, y: 112 }, 60, 2), MIN);
  assert.equal(s?.kind, "line");
  assert.ok(Math.abs(s!.pts[1].y - s!.pts[0].y) < 0.001, "2° off level gets straightened");
  const steep = recognize(along({ x: 0, y: 0 }, { x: 200, y: 120 }, 60, 2), MIN);
  assert.equal(steep?.kind, "line");
  assert.ok(Math.abs(steep!.pts[1].y - 120) < 5, "a clearly sloped line keeps its slope");
});

test("a rough box snaps to a box, a rough circle to an ellipse", () => {
  const c = [{ x: 0, y: 0 }, { x: 300, y: 0 }, { x: 300, y: 150 }, { x: 0, y: 150 }];
  const box = [...along(c[0], c[1], 40, 3), ...along(c[1], c[2], 20, 3), ...along(c[2], c[3], 40, 3), ...along(c[3], { x: 4, y: 6 }, 20, 3)];
  const r = recognize(box, MIN);
  assert.equal(r?.kind, "rect");
  assert.equal(r!.pts.length, 5, "closed: back to the first corner");

  const ring = Array.from({ length: 90 }, (_, i) => {
    const t = (i / 90) * Math.PI * 2 * 0.97; // ends a little short of where it started
    return { x: 200 + 120 * Math.cos(t) + wobble(3), y: 200 + 80 * Math.sin(t) + wobble(3) };
  });
  const e = recognize(ring, MIN);
  assert.equal(e?.kind, "ellipse");
  const xs = e!.pts.map((p) => p.x);
  assert.ok(Math.abs(Math.max(...xs) - Math.min(...xs) - 240) < 10, "keeps its width");
});

test("open curves, scribbles and tiny strokes stay as ink", () => {
  const arc = Array.from({ length: 50 }, (_, i) => ({ x: 100 * Math.cos((i / 50) * Math.PI), y: 100 * Math.sin((i / 50) * Math.PI) }));
  assert.equal(recognize(arc, MIN), null, "a U shape isn't closed");
  const scribble = Array.from({ length: 120 }, (_, i) => ({ x: 100 + 60 * Math.sin(i * 0.9) + wobble(30), y: 100 + 60 * Math.cos(i * 1.7) + wobble(30) }));
  assert.equal(recognize(scribble, MIN), null);
  assert.equal(recognize(along({ x: 0, y: 0 }, { x: 10, y: 0 }, 5, 0), MIN), null, "too short");
});

test("Shift snaps to 45°, and a snapped shape resizes as you drag on", () => {
  const p = snapAngle({ x: 0, y: 0 }, { x: 100, y: 90 });
  assert.ok(Math.abs(p.x - p.y) < 0.001, "100,90 is closest to the 45° diagonal");
  const box = { kind: "rect" as const, pts: [{ x: 0, y: 0 }, { x: 100, y: 0 }, { x: 100, y: 100 }, { x: 0, y: 100 }, { x: 0, y: 0 }] };
  const big = resized(box, { x: 100, y: 100 }, { x: 150, y: 150 });
  assert.deepEqual(big[2], { x: 150, y: 150 }, "corner follows the pointer");
  assert.deepEqual(big[0], { x: -50, y: -50 }, "scaled about the centre");
});

test("a stroke and a single click both give an outline", () => {
  assert.match(strokePath([[0, 0, 0.5], [50, 10, 0.5], [100, 0, 0.5]], 8, false), /^M.*Z$/);
  assert.match(strokePath([[5, 5, 0.5]], 8, false), /^M.*Z$/, "a dot");
  assert.match(strokePath([[0, 0, 0.5], [50, 10, 0.5]], 8, false, "steady", false), /^M.*Z$/, "steady live stroke");
});

test("OneEuroFilter damps slow jitter while tracking fast moves", () => {
  const f = new OneEuroFilter(false);
  f.filter(100, 100, 0);
  // Slow jitter (+/- 4 px every 16 ms): filtered output should stay much quieter than raw input.
  let maxDev = 0;
  for (let i = 1; i <= 20; i++) {
    const raw = 100 + (i % 2 ? 4 : -4);
    const out = f.filter(raw, 100, i * 16);
    maxDev = Math.max(maxDev, Math.abs(out.x - 100));
  }
  assert.ok(maxDev < 2.2, `expected damped jitter < 2.2px, got ${maxDev}`);
  // Fast jump: filter should catch up rapidly (high speed raises cutoff).
  const fast = f.filter(500, 100, 21 * 16);
  assert.ok(fast.x > 250, `expected fast catch-up > 250, got ${fast.x}`);
});

test("beautifyPolyline cleans a wobbly down-left-down-right path into crisp 90° turns", () => {
  const seg = (a: P, b: P) => along(a, b, 15, 3);
  const raw = [
    ...seg({ x: 300, y: 100 }, { x: 304, y: 200 }), // down
    ...seg({ x: 304, y: 200 }, { x: 150, y: 205 }), // left
    ...seg({ x: 150, y: 205 }, { x: 146, y: 400 }), // down
    ...seg({ x: 146, y: 400 }, { x: 260, y: 396 }), // right
  ];
  const clean = beautifyPolyline(raw, 1);
  assert.equal(clean.length, 5, `expected 5 waypoints (4 straight turns), got ${clean.length}: ${JSON.stringify(clean)}`);
  assert.equal(clean[1].x, clean[0].x, "first segment snapped vertical");
  assert.equal(clean[2].y, clean[1].y, "second segment snapped horizontal");
  assert.equal(clean[3].x, clean[2].x, "third segment snapped vertical");
  assert.equal(clean[4].y, clean[3].y, "fourth segment snapped horizontal");
});

test("recognize with allowPolyline snaps sloppy circles and multi-bend paths, keeps waves freehand", () => {
  // Slightly open hand-drawn circle (gap ~20% of diameter) still snaps to a clean circle.
  const openCircle = Array.from({ length: 48 }, (_, i) => {
    const t = (i / 52) * Math.PI * 2;
    return { x: 200 + 60 * Math.cos(t) + wobble(3), y: 200 + 58 * Math.sin(t) + wobble(3) };
  });
  assert.equal(recognize(openCircle, MIN, true)?.kind, "ellipse");

  // Clean L-turn snaps to polyline.
  const lTurn = [...along({ x: 0, y: 0 }, { x: 150, y: 2 }, 15, 2), ...along({ x: 150, y: 2 }, { x: 152, y: 150 }, 15, 2)];
  assert.equal(recognize(lTurn, MIN, true)?.kind, "polyline");

  // Gentle 45°, quarter 90°, and wide 135° sweeping arcs all snap to silky curves (never straight lines or jagged polygons).
  const mkArc = (deg: number, r: number, n: number) =>
    Array.from({ length: n }, (_, i) => {
      const t = (i / (n - 1)) * ((deg * Math.PI) / 180);
      return { x: 100 + r * Math.cos(t) + wobble(2), y: 260 - r * Math.sin(t) + wobble(2) };
    });
  for (const [deg, r, n] of [
    [45, 220, 25],
    [90, 160, 32],
    [135, 140, 35],
    [90, 160, 5],
  ] as const) {
    const curved = recognize(mkArc(deg, r, n), MIN, true);
    assert.equal(curved?.kind, "curve", `${deg}° arc (${n} pts) should snap to a smooth curve`);
    assert.ok((curved?.pts.length ?? 0) > 20, "smooth curve should be densely sampled");
  }

  // Semicircle and smooth S-curve are never chopped into jagged polylines.
  assert.notEqual(recognize(mkArc(180, 120, 40), MIN, true)?.kind, "polyline");
  const sCurve = Array.from({ length: 40 }, (_, i) => ({ x: i * 6, y: 100 + Math.sin((i / 39) * Math.PI * 2) * 50 }));
  assert.equal(recognize(sCurve, MIN, true), null);

  // Multi-turn staircase (down -> left -> down -> right) still snaps to crisp polyline.
  const stair = [
    ...along({ x: 300, y: 100 }, { x: 302, y: 200 }, 12, 2),
    ...along({ x: 302, y: 200 }, { x: 150, y: 202 }, 12, 2),
    ...along({ x: 150, y: 202 }, { x: 148, y: 340 }, 12, 2),
    ...along({ x: 148, y: 340 }, { x: 260, y: 338 }, 12, 2),
  ];
  assert.equal(recognize(stair, MIN, true)?.kind, "polyline");

  // Multi-hump sine wave stays raw freehand (null) in recognize, and smoothStroke removes jitter cleanly.
  const wave = Array.from({ length: 60 }, (_, i) => ({ x: i * 5, y: 100 + Math.sin(i * 0.45) * 40 }));
  assert.equal(recognize(wave, MIN, true), null);

  const jitteryWave = wave.map((p) => ({ x: p.x + wobble(3), y: p.y + wobble(3) }));
  const silky = smoothStroke(jitteryWave, 1);
  assert.ok(silky.length >= 10 && silky.every((p) => Number.isFinite(p.x) && Number.isFinite(p.y)));
  // Endpoints stay near the user's stroke.
  assert.ok(Math.hypot(silky[0].x - jitteryWave[0].x, silky[0].y - jitteryWave[0].y) < 15);

  // Mouse click-down hook (8 px sharp 90° flick at the start) is trimmed away cleanly.
  const hooked = [{ x: 0, y: 8 }, { x: 0, y: 0 }, ...along({ x: 0, y: 0 }, { x: 180, y: 40 }, 24, 0.5)];
  const unhooked = smoothStroke(hooked, 1);
  assert.ok(unhooked[0].y < 5, `start click hook should be trimmed, got y=${unhooked[0].y}`);

  // Irregular closed loop (peanut/cloud) wraps smoothly with matching start and end.
  const loop = Array.from({ length: 48 }, (_, i) => {
    const t = (i / 47) * Math.PI * 2;
    const r = 70 + 25 * Math.cos(3 * t);
    return { x: 200 + r * Math.cos(t), y: 200 + r * Math.sin(t) };
  });
  const smoothLoop = smoothStroke(loop, 1);
  assert.ok(
    Math.hypot(smoothLoop[0].x - smoothLoop[smoothLoop.length - 1].x, smoothLoop[0].y - smoothLoop[smoothLoop.length - 1].y) < 1,
    "closed loop should close seamlessly without a seam gap",
  );

  // Open 330° "C" curve (36 px gap) stays open instead of being sealed shut.
  const openC = Array.from({ length: 48 }, (_, i) => {
    const t = (i / 47) * ((330 * Math.PI) / 180);
    return { x: 200 + 70 * Math.cos(t), y: 200 + 70 * Math.sin(t) };
  });
  const smoothC = smoothStroke(openC, 1);
  assert.ok(
    Math.hypot(smoothC[0].x - smoothC[smoothC.length - 1].x, smoothC[0].y - smoothC[smoothC.length - 1].y) > 25,
    "open C curve should stay open",
  );
});

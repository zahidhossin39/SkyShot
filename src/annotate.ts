// Annotations: pen strokes, arrows, boxes, highlighter, text and numbered steps, drawn over the
// screenshot (always above redactions). Geometry is physical pixels like the rest of the
// overlay; `s` is physical px per CSS px, so strokes look the same at any display scaling.
// Pure apart from the canvas it's given, so hit-testing is unit-tested (annotate.test.ts).

import { strokeToPath2D, type InkPoint, type PenStyle } from "./ink.ts";

export type Point = { x: number; y: number };
export type Rect = { x: number; y: number; w: number; h: number };
export type ArrowStyle = "auto" | "curved" | "elbow";
export type ArrowHandle = "a" | "m" | "b" | number;
export type ArrowNote = {
  kind: "arrow";
  color: string;
  a: Point;
  b: Point;
  /** Optional quadratic Bézier control point (undefined = straight). */
  c?: Point;
  /** "auto" (freehand multi-bend), "curved" (3-handle Bézier), or "elbow" (single 90° bend). */
  style?: ArrowStyle;
  /** Elbow bend coordinate along the dominant axis (auto-centered when omitted). */
  elbow?: number;
  /** Cleaned multi-bend waypoints for "auto" arrows (e.g. down -> left -> down -> right). */
  pts?: Point[];
};
export type Note =
  | ArrowNote
  | { kind: "rect" | "mark"; color: string; r: Rect }
  | { kind: "text"; color: string; at: Point; text: string }
  | { kind: "step"; color: string; at: Point }
  // size: CSS px. alpha: opacity (1 if unset). pen: real stylus pressure. shape: snapped to a
  // clean line/box/ellipse. style: "ink" (tapered) or "steady" (uniform fineliner).
  | { kind: "pen"; color: string; size: number; alpha?: number; style?: PenStyle; pts: InkPoint[]; pen: boolean; shape?: boolean };
export type NoteKind = Note["kind"];

// Red first (the default). Ordered round the colour wheel, then white, grey, black.
export const COLORS = [
  "#ef4444", "#f97316", "#facc15", "#22c55e", "#14b8a6", "#3b82f6",
  "#8b5cf6", "#ec4899", "#ffffff", "#9ca3af", "#18181b", "#78350f",
];

/** Light colours (yellow, white…) need dark text on top. */
export function isLight(hex: string) {
  const n = parseInt(hex.slice(1), 16);
  const [r, g, b] = [n >> 16, (n >> 8) & 255, n & 255];
  return 0.299 * r + 0.587 * g + 0.114 * b > 160;
}
export const FONT_PX = 18;
const LINE = 1.25;
const STEP_R = 13;
export const FONT_STACK = 'system-ui, -apple-system, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif';
export const textFont = (s: number) => `600 ${FONT_PX * s}px ${FONT_STACK}`;

// Outline per stroke, reused across redraws: re-outlining 40 strokes took ~14 ms a frame, so
// any drag got laggy. Keyed by the points array (moving or snapping makes a new one); the live
// stroke grows in place, so its point count and `last` flag are part of the key.
const inkCache = new WeakMap<InkPoint[], { len: number; size: number; style: PenStyle; last: boolean; path: Path2D }>();
function inkPath(pts: InkPoint[], size: number, pen: boolean, style: PenStyle, last: boolean): Path2D {
  const hit = inkCache.get(pts);
  if (hit && hit.len === pts.length && hit.size === size && hit.style === style && hit.last === last) return hit.path;
  const path = strokeToPath2D(pts, size, pen, style, last);
  inkCache.set(pts, { len: pts.length, size, style, last, path });
  return path;
}

const lerp = (a: number, b: number, t: number) => a + (b - a) * t;
const lerpPt = (a: Point, b: Point, t: number): Point => ({ x: lerp(a.x, b.x, t), y: lerp(a.y, b.y, t) });

/** Evaluate quadratic Bézier (a, c, b) at t in [0, 1]. */
function quadAt(a: Point, c: Point, b: Point, t: number): Point {
  const mt = 1 - t;
  return {
    x: mt * mt * a.x + 2 * mt * t * c.x + t * t * b.x,
    y: mt * mt * a.y + 2 * mt * t * c.y + t * t * b.y,
  };
}

/** Waypoints for a 90° elbow arrow (horizontal-first when wider than tall, else vertical-first). */
export function arrowElbowPoints(n: ArrowNote): Point[] {
  const { a, b } = n;
  const horiz = Math.abs(b.x - a.x) >= Math.abs(b.y - a.y);
  if (horiz) {
    const midX = n.elbow ?? (a.x + b.x) / 2;
    return [a, { x: midX, y: a.y }, { x: midX, y: b.y }, b];
  }
  const midY = n.elbow ?? (a.y + b.y) / 2;
  return [a, { x: a.x, y: midY }, { x: b.x, y: midY }, b];
}

/** Position of the draggable middle bend handle (always ON the arrow shaft). */
export function arrowMidpoint(n: ArrowNote): Point {
  if (n.style === "elbow") {
    const [, p1, p2] = arrowElbowPoints(n);
    return lerpPt(p1, p2, 0.5);
  }
  if (!n.c) return lerpPt(n.a, n.b, 0.5);
  return quadAt(n.a, n.c, n.b, 0.5);
}

/** Move the middle bend handle to `m`. For curved arrows, snaps back to straight within 6*s. */
export function arrowBendTo(n: ArrowNote, m: Point, s: number): ArrowNote {
  if (n.style === "elbow") {
    const horiz = Math.abs(n.b.x - n.a.x) >= Math.abs(n.b.y - n.a.y);
    return { ...n, elbow: horiz ? m.x : m.y };
  }
  if (distToSegment(m, n.a, n.b) < 6 * s) {
    const { c: _drop, ...rest } = n;
    void _drop;
    return rest;
  }
  const c = { x: 2 * m.x - 0.5 * (n.a.x + n.b.x), y: 2 * m.y - 0.5 * (n.a.y + n.b.y) };
  return { ...n, c };
}

/** Hit-test arrow handles: endpoints & bend dot for curved/elbow, or vertex indices for auto. */
export function arrowHandleAt(n: ArrowNote, p: Point, s: number): ArrowHandle | null {
  const reach = 10 * s;
  if (n.style === "auto" && n.pts && n.pts.length >= 2) {
    for (let i = n.pts.length - 1; i >= 0; i--) {
      if (Math.hypot(p.x - n.pts[i].x, p.y - n.pts[i].y) <= reach) return i;
    }
    return null;
  }
  if (Math.hypot(p.x - n.b.x, p.y - n.b.y) <= reach) return "b";
  if (Math.hypot(p.x - n.a.x, p.y - n.a.y) <= reach) return "a";
  const m = arrowMidpoint(n);
  if (Math.hypot(p.x - m.x, p.y - m.y) <= reach) return "m";
  return null;
}

/** Draw handles on a selected arrow (endpoints + bend dot, or vertices for auto multi-bend). */
export function drawArrowHandles(c: CanvasRenderingContext2D, n: ArrowNote, s: number, accent: string) {
  const pts: [Point, boolean][] =
    n.style === "auto" && n.pts && n.pts.length >= 2
      ? n.pts.map((pt, i) => [pt, i > 0 && i < n.pts!.length - 1])
      : [[n.a, false], [arrowMidpoint(n), true], [n.b, false]];
  c.save();
  for (const [pt, isMid] of pts) {
    const r = (isMid ? 5.5 : 5) * s;
    c.beginPath();
    c.arc(pt.x, pt.y, r, 0, Math.PI * 2);
    c.fillStyle = isMid ? accent : "#fff";
    c.fill();
    c.lineWidth = Math.max(1.5, 1.8 * s);
    c.strokeStyle = isMid ? "#fff" : accent;
    c.stroke();
  }
  c.restore();
}

/** Average brightness (0-255) of RGBA pixels. */
export function avgLuma(px: Uint8ClampedArray) {
  let sum = 0;
  for (let i = 0; i < px.length; i += 4) sum += 0.299 * px[i] + 0.587 * px[i + 1] + 0.114 * px[i + 2];
  return sum / (px.length / 4);
}
export const DARK_LUMA = 110;

// Brightness under a highlight, cached per rect: notes redraw on every mouse move, and a
// rect is never changed in place (dragging or moving makes a new one). Cleared when redaction
// `ops` change so moved/added/removed redactions update highlighter contrast immediately.
let darkCache = new WeakMap<Rect, boolean>();
export function clearDarkCache() {
  darkCache = new WeakMap<Rect, boolean>();
}
let probeCtx: CanvasRenderingContext2D | undefined; // made on first use: node tests import this file
const probeOf = () => (probeCtx ??= Object.assign(document.createElement("canvas"), { width: 32, height: 32 })
  .getContext("2d", { willReadFrequently: true })!);
function darkUnder(c: CanvasRenderingContext2D, r: Rect): boolean {
  const hit = darkCache.get(r);
  if (hit !== undefined) return hit;
  // Clamp both edges to the screen, so a mark hanging off it measures only what it covers.
  const x = Math.max(0, Math.round(Math.min(r.x, r.x + r.w)));
  const y = Math.max(0, Math.round(Math.min(r.y, r.y + r.h)));
  const w = Math.min(c.canvas.width, Math.round(Math.max(r.x, r.x + r.w))) - x;
  const h = Math.min(c.canvas.height, Math.round(Math.max(r.y, r.y + r.h))) - y;
  let dark = false;
  if (w > 0 && h > 0) {
    // Shrink to 32x32 first: reading the full area cost ~30 ms per move on a 4K-wide mark.
    const probe = probeOf();
    probe.clearRect(0, 0, 32, 32);
    probe.drawImage(c.canvas, x, y, w, h, 0, 0, 32, 32);
    dark = avgLuma(probe.getImageData(0, 0, 32, 32).data) < DARK_LUMA;
  }
  darkCache.set(r, dark);
  return dark;
}

/** Draws one note. `step` is its number among step badges (they renumber on delete). */
export function drawNote(
  c: CanvasRenderingContext2D,
  n: Note,
  s: number,
  step: number,
  opts?: { last?: boolean; predicted?: InkPoint[] },
) {
  c.save();
  c.strokeStyle = c.fillStyle = n.color;
  c.lineWidth = 3 * s;
  c.lineCap = c.lineJoin = "round";
  // A soft shadow keeps marks readable on both light and dark screenshots.
  c.shadowColor = "rgba(0, 0, 0, 0.35)";
  c.shadowBlur = 3 * s;
  switch (n.kind) {
    case "rect":
      c.strokeRect(n.r.x, n.r.y, n.r.w, n.r.h);
      break;
    case "mark":
      c.shadowColor = "transparent";
      // Multiply is a real highlighter on light pages, but on dark ones it only tints the text.
      // There, screen lifts the background toward the colour and white text stays white.
      if (darkUnder(c, n.r)) {
        c.globalCompositeOperation = "screen";
        c.globalAlpha = 0.6;
      } else {
        c.globalCompositeOperation = "multiply";
        c.globalAlpha = 0.45;
      }
      c.fillRect(n.r.x, n.r.y, n.r.w, n.r.h);
      break;
    case "arrow": {
      const { a, b } = n;
      const drawHead = (tip: Point, ang: number, head: number) => {
        const back = (d: number, da: number) => ({ x: tip.x - d * Math.cos(ang + da), y: tip.y - d * Math.sin(ang + da) });
        const l = back(head, 0.45);
        const r = back(head, -0.45);
        c.beginPath();
        c.moveTo(tip.x, tip.y);
        c.lineTo(l.x, l.y);
        c.lineTo(r.x, r.y);
        c.closePath();
        c.fill();
      };
      if (n.style === "auto" && n.pts && n.pts.length >= 2) {
        const pts = n.pts;
        const tip = pts[pts.length - 1];
        let prev = pts[pts.length - 2];
        for (let k = pts.length - 2; k >= 0; k--) {
          if (Math.hypot(tip.x - pts[k].x, tip.y - pts[k].y) >= 1) {
            prev = pts[k];
            break;
          }
        }
        let totalLen = 0;
        for (let k = 1; k < pts.length; k++) totalLen += Math.hypot(pts[k].x - pts[k - 1].x, pts[k].y - pts[k - 1].y);
        const segLen = Math.hypot(tip.x - prev.x, tip.y - prev.y);
        const ang = Math.atan2(tip.y - prev.y, tip.x - prev.x);
        const head = Math.min(18 * s, totalLen * 0.6);
        const neck = segLen > 1 ? { x: tip.x - Math.min(head * 0.7, segLen) * Math.cos(ang), y: tip.y - Math.min(head * 0.7, segLen) * Math.sin(ang) } : tip;
        const rad = 10 * s;
        c.beginPath();
        c.moveTo(pts[0].x, pts[0].y);
        for (let k = 1; k < pts.length - 1; k++) {
          const next = k === pts.length - 2 ? neck : pts[k + 1];
          const d1 = Math.hypot(pts[k].x - pts[k - 1].x, pts[k].y - pts[k - 1].y);
          const d2 = Math.hypot(next.x - pts[k].x, next.y - pts[k].y);
          const r = Math.min(rad, d1 * 0.45, d2 * 0.45);
          if (r > 0.5) c.arcTo(pts[k].x, pts[k].y, next.x, next.y, r);
          else c.lineTo(pts[k].x, pts[k].y);
        }
        c.lineTo(neck.x, neck.y);
        c.stroke();
        drawHead(tip, ang, head);
        break;
      }
      if (n.style === "elbow") {
        const pts = arrowElbowPoints(n);
        // Find last non-zero segment for arrowhead direction.
        let prev = pts[2];
        if (Math.hypot(b.x - prev.x, b.y - prev.y) < 1) prev = pts[1];
        if (Math.hypot(b.x - prev.x, b.y - prev.y) < 1) prev = pts[0];
        const segLen = Math.hypot(b.x - prev.x, b.y - prev.y);
        const totalLen =
          Math.hypot(pts[1].x - pts[0].x, pts[1].y - pts[0].y) +
          Math.hypot(pts[2].x - pts[1].x, pts[2].y - pts[1].y) +
          Math.hypot(pts[3].x - pts[2].x, pts[3].y - pts[2].y);
        const ang = Math.atan2(b.y - prev.y, b.x - prev.x);
        const head = Math.min(18 * s, totalLen * 0.6);
        const neck = segLen > 1 ? { x: b.x - Math.min(head * 0.7, segLen) * Math.cos(ang), y: b.y - Math.min(head * 0.7, segLen) * Math.sin(ang) } : b;
        const rad = 10 * s;
        c.beginPath();
        c.moveTo(pts[0].x, pts[0].y);
        c.arcTo(pts[1].x, pts[1].y, pts[2].x, pts[2].y, rad);
        c.arcTo(pts[2].x, pts[2].y, neck.x, neck.y, rad);
        c.lineTo(neck.x, neck.y);
        c.stroke();
        drawHead(b, ang, head);
        break;
      }
      if (n.c) {
        const ctrl = n.c;
        const tx = b.x - ctrl.x;
        const ty = b.y - ctrl.y;
        const ang = Math.hypot(tx, ty) > 1e-3 ? Math.atan2(ty, tx) : Math.atan2(b.y - a.y, b.x - a.x);
        const chord = Math.hypot(b.x - a.x, b.y - a.y);
        const approxLen = (chord + Math.hypot(ctrl.x - a.x, ctrl.y - a.y) + Math.hypot(b.x - ctrl.x, b.y - ctrl.y)) / 2;
        const head = Math.min(18 * s, approxLen * 0.6);
        // Shorten shaft cleanly via de Casteljau subdivision so the curve meets inside the arrowhead.
        const tNeck = Math.max(0.05, 1 - (head * 0.7) / Math.max(1, approxLen));
        const q0 = lerpPt(a, ctrl, tNeck);
        const q1 = lerpPt(ctrl, b, tNeck);
        const neck = lerpPt(q0, q1, tNeck);
        c.beginPath();
        c.moveTo(a.x, a.y);
        c.quadraticCurveTo(q0.x, q0.y, neck.x, neck.y);
        c.stroke();
        drawHead(b, ang, head);
        break;
      }
      const ang = Math.atan2(b.y - a.y, b.x - a.x);
      const head = Math.min(18 * s, Math.hypot(b.x - a.x, b.y - a.y) * 0.6);
      const neck = { x: b.x - head * 0.7 * Math.cos(ang), y: b.y - head * 0.7 * Math.sin(ang) };
      c.beginPath();
      c.moveTo(a.x, a.y);
      c.lineTo(neck.x, neck.y);
      c.stroke();
      drawHead(b, ang, head);
      break;
    }
    case "step":
      c.beginPath();
      c.arc(n.at.x, n.at.y, STEP_R * s, 0, Math.PI * 2);
      c.fill();
      c.shadowColor = "transparent";
      c.fillStyle = isLight(n.color) ? "#18181b" : "#fff"; // dark number on light badges
      c.font = `700 ${14 * s}px "Segoe UI", sans-serif`;
      c.textAlign = "center";
      c.textBaseline = "middle";
      c.fillText(String(step), n.at.x, n.at.y + s);
      break;
    case "pen":
      if ((n.alpha ?? 1) < 1) {
        c.globalAlpha = n.alpha!;
        c.shadowColor = "transparent"; // a shadow under see-through ink just looks muddy
      }
      if (n.shape) {
        c.lineWidth = n.size * s * 0.8; // matches mouse ink, which thins a little with speed
        c.beginPath();
        const isOpenPoly =
          n.pts.length >= 3 &&
          n.pts.length <= 7 &&
          Math.hypot(n.pts[0][0] - n.pts[n.pts.length - 1][0], n.pts[0][1] - n.pts[n.pts.length - 1][1]) > 4 * s;
        if (isOpenPoly) {
          const rad = 8 * s;
          c.moveTo(n.pts[0][0], n.pts[0][1]);
          for (let k = 1; k < n.pts.length - 1; k++) {
            const p0 = n.pts[k - 1], p1 = n.pts[k], p2 = n.pts[k + 1];
            const r = Math.min(rad, Math.hypot(p1[0] - p0[0], p1[1] - p0[1]) * 0.45, Math.hypot(p2[0] - p1[0], p2[1] - p1[1]) * 0.45);
            if (r > 0.5) c.arcTo(p1[0], p1[1], p2[0], p2[1], r);
            else c.lineTo(p1[0], p1[1]);
          }
          c.lineTo(n.pts[n.pts.length - 1][0], n.pts[n.pts.length - 1][1]);
        } else {
          n.pts.forEach(([x, y], i) => (i ? c.lineTo(x, y) : c.moveTo(x, y)));
        }
        c.stroke();
      } else {
        const last = opts?.last ?? true;
        const style = n.style ?? "ink";
        const pts = opts?.predicted?.length ? [...n.pts, ...opts.predicted] : n.pts;
        const path = opts?.predicted?.length
          ? strokeToPath2D(pts, n.size * s, n.pen, style, last)
          : inkPath(n.pts, n.size * s, n.pen, style, last);
        c.fill(path);
      }
      break;
    case "text":
      c.font = textFont(s);
      c.textBaseline = "top";
      // Same line spacing as the CSS textarea it was typed in (half-leading above each line).
      n.text.split("\n").forEach((line, i) => c.fillText(line, n.at.x, n.at.y + (i * LINE + (LINE - 1) / 2) * FONT_PX * s));
      break;
  }
  c.restore();
}

/** Bounding box, for hit-testing and the selection outline. */
export function noteBox(c: CanvasRenderingContext2D, n: Note, s: number): Rect {
  switch (n.kind) {
    case "arrow": {
      if (n.style === "auto" && n.pts && n.pts.length >= 2) {
        let x0 = Infinity, x1 = -Infinity, y0 = Infinity, y1 = -Infinity;
        for (const p of n.pts) {
          if (p.x < x0) x0 = p.x;
          if (p.x > x1) x1 = p.x;
          if (p.y < y0) y0 = p.y;
          if (p.y > y1) y1 = p.y;
        }
        return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
      }
      if (n.style === "elbow") {
        const pts = arrowElbowPoints(n);
        let x0 = Infinity, x1 = -Infinity, y0 = Infinity, y1 = -Infinity;
        for (const p of pts) {
          if (p.x < x0) x0 = p.x;
          if (p.x > x1) x1 = p.x;
          if (p.y < y0) y0 = p.y;
          if (p.y > y1) y1 = p.y;
        }
        return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
      }
      let x0 = Math.min(n.a.x, n.b.x), x1 = Math.max(n.a.x, n.b.x);
      let y0 = Math.min(n.a.y, n.b.y), y1 = Math.max(n.a.y, n.b.y);
      if (n.c) {
        // Exact quadratic Bézier extrema per axis: B'(t) = 0 -> t = (a - c) / (a - 2c + b).
        const denomX = n.a.x - 2 * n.c.x + n.b.x;
        if (Math.abs(denomX) > 1e-6) {
          const tx = (n.a.x - n.c.x) / denomX;
          if (tx > 0 && tx < 1) {
            const px = quadAt(n.a, n.c, n.b, tx).x;
            if (px < x0) x0 = px;
            if (px > x1) x1 = px;
          }
        }
        const denomY = n.a.y - 2 * n.c.y + n.b.y;
        if (Math.abs(denomY) > 1e-6) {
          const ty = (n.a.y - n.c.y) / denomY;
          if (ty > 0 && ty < 1) {
            const py = quadAt(n.a, n.c, n.b, ty).y;
            if (py < y0) y0 = py;
            if (py > y1) y1 = py;
          }
        }
      }
      return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
    }
    case "rect":
    case "mark":
      return n.r;
    case "step": {
      const r = STEP_R * s;
      return { x: n.at.x - r, y: n.at.y - r, w: 2 * r, h: 2 * r };
    }
    case "pen": {
      const r = (n.size * s) / 2;
      let x0 = Infinity, x1 = -Infinity, y0 = Infinity, y1 = -Infinity;
      for (const p of n.pts) {
        if (p[0] < x0) x0 = p[0];
        if (p[0] > x1) x1 = p[0];
        if (p[1] < y0) y0 = p[1];
        if (p[1] > y1) y1 = p[1];
      }
      return { x: x0 - r, y: y0 - r, w: x1 - x0 + 2 * r, h: y1 - y0 + 2 * r };
    }
    case "text": {
      c.font = textFont(s);
      const lines = n.text.split("\n");
      const w = Math.max(...lines.map((l) => c.measureText(l).width));
      return { x: n.at.x, y: n.at.y, w, h: lines.length * FONT_PX * LINE * s };
    }
  }
}

function distToSegment(p: Point, a: Point, b: Point) {
  const dx = b.x - a.x;
  const dy = b.y - a.y;
  const t = dx || dy ? Math.max(0, Math.min(1, ((p.x - a.x) * dx + (p.y - a.y) * dy) / (dx * dx + dy * dy))) : 0;
  return Math.hypot(p.x - (a.x + t * dx), p.y - (a.y + t * dy));
}

/** Index of the topmost note under `p`, or -1. Box outlines only grab near their edge, so
 * clicks inside a box still reach whatever is under it. */
export function noteAt(c: CanvasRenderingContext2D, notes: Note[], p: Point, s: number): number {
  const t = 8 * s;
  for (let i = notes.length - 1; i >= 0; i--) {
    const n = notes[i];
    if (n.kind === "arrow") {
      if (n.style === "auto" && n.pts && n.pts.length >= 2) {
        for (let k = 1; k < n.pts.length; k++) {
          if (distToSegment(p, n.pts[k - 1], n.pts[k]) <= t) return i;
        }
        continue;
      }
      if (n.style === "elbow") {
        const pts = arrowElbowPoints(n);
        for (let k = 1; k < pts.length; k++) {
          if (distToSegment(p, pts[k - 1], pts[k]) <= t) return i;
        }
        continue;
      }
      if (n.c) {
        let prev = n.a;
        const steps = 20;
        for (let k = 1; k <= steps; k++) {
          const cur = quadAt(n.a, n.c, n.b, k / steps);
          if (distToSegment(p, prev, cur) <= t) return i;
          prev = cur;
        }
        continue;
      }
      if (distToSegment(p, n.a, n.b) <= t) return i;
      continue;
    }
    if (n.kind === "pen") {
      // Near the ink itself, not anywhere in its bounding box (a circle shouldn't swallow clicks).
      const at = (k: number) => ({ x: n.pts[k][0], y: n.pts[k][1] });
      const reach = t + (n.size * s) / 2;
      for (let k = 0; k < n.pts.length; k++) {
        if (distToSegment(p, at(Math.max(0, k - 1)), at(k)) <= reach) return i;
      }
      continue;
    }
    const r = noteBox(c, n, s);
    const inOuter = p.x >= r.x - t && p.x <= r.x + r.w + t && p.y >= r.y - t && p.y <= r.y + r.h + t;
    const inInner = p.x > r.x + t && p.x < r.x + r.w - t && p.y > r.y + t && p.y < r.y + r.h - t;
    if (inOuter && !(n.kind === "rect" && inInner)) return i;
  }
  return -1;
}

export function moved(n: Note, dx: number, dy: number): Note {
  const t = (p: Point) => ({ x: p.x + dx, y: p.y + dy });
  switch (n.kind) {
    case "arrow": {
      const horiz = Math.abs(n.b.x - n.a.x) >= Math.abs(n.b.y - n.a.y);
      return {
        ...n,
        a: t(n.a),
        b: t(n.b),
        ...(n.c ? { c: t(n.c) } : {}),
        ...(n.elbow !== undefined ? { elbow: n.elbow + (horiz ? dx : dy) } : {}),
        ...(n.pts ? { pts: n.pts.map(t) } : {}),
      };
    }
    case "rect":
    case "mark":
      return { ...n, r: { ...n.r, x: n.r.x + dx, y: n.r.y + dy } };
    case "pen":
      return { ...n, pts: n.pts.map(([x, y, p]) => [x + dx, y + dy, p]) };
    default:
      return { ...n, at: t(n.at) };
  }
}

/** Highlighter rect from drag points: single-axis swipes expand to a readable line thickness
 * so horizontal/vertical text highlights aren't dropped as tiny, while accidental clicks stay < 4*s. */
export function markRect(origin: Point, q: Point, bounds: Rect, s: number): Rect {
  const x0 = Math.max(bounds.x, Math.min(bounds.x + bounds.w, origin.x));
  const y0 = Math.max(bounds.y, Math.min(bounds.y + bounds.h, origin.y));
  const x1 = Math.max(bounds.x, Math.min(bounds.x + bounds.w, q.x));
  const y1 = Math.max(bounds.y, Math.min(bounds.y + bounds.h, q.y));
  let x = Math.min(x0, x1);
  let y = Math.min(y0, y1);
  let w = Math.abs(x1 - x0);
  let h = Math.abs(y1 - y0);
  const dragMin = 6 * s;
  const minThick = Math.max(4 * s, Math.round(FONT_PX * s));
  if (w >= dragMin && h < minThick) {
    const thick = Math.min(bounds.h, minThick);
    const cy = (y0 + y1) / 2;
    y = Math.max(bounds.y, Math.min(bounds.y + bounds.h - thick, Math.round(cy - thick / 2)));
    h = thick;
  } else if (h >= dragMin && w < minThick) {
    const thick = Math.min(bounds.w, minThick);
    const cx = (x0 + x1) / 2;
    x = Math.max(bounds.x, Math.min(bounds.x + bounds.w - thick, Math.round(cx - thick / 2)));
    w = thick;
  }
  return { x, y, w, h };
}

/** Too small to keep (an accidental click with a drag tool). */
export function isTiny(n: Note, s: number) {
  if (n.kind === "arrow") {
    if (n.style === "auto" && n.pts && n.pts.length >= 2) {
      let len = 0;
      for (let k = 1; k < n.pts.length; k++) len += Math.hypot(n.pts[k].x - n.pts[k - 1].x, n.pts[k].y - n.pts[k - 1].y);
      return len < 6 * s;
    }
    return Math.hypot(n.b.x - n.a.x, n.b.y - n.a.y) < 6 * s;
  }
  if (n.kind === "rect" || n.kind === "mark") return n.r.w < 4 * s || n.r.h < 4 * s;
  return false;
}

// Pen helpers: One Euro Filter stabilization, filled stroke outlines (perfect-freehand, the
// algorithm behind tldraw and Excalidraw), and hold-to-snap shape recognition (draw a rough
// line, circle or box, hold still, and it becomes a clean one, like Apple Markup / QuickShape).
// Pure, so stabilization & recognition are unit-tested (ink.test.ts).

import { getStroke } from "perfect-freehand";

type Point = { x: number; y: number };
/** [x, y, pressure] in physical pixels. */
export type InkPoint = [number, number, number];
export type PenStyle = "ink" | "steady";
export type Shape = { kind: "line" | "rect" | "ellipse" | "curve" | "polyline"; pts: Point[] };

/** Adaptive low-pass filter (Casiez et al.): damps slow hand wobble without lagging fast moves. */
class LowPass {
  private y = 0;
  private init = false;
  filter(x: number, alpha: number): number {
    this.y = this.init ? alpha * x + (1 - alpha) * this.y : x;
    this.init = true;
    return this.y;
  }
  last() {
    return this.y;
  }
}

export class OneEuroFilter {
  private readonly x = new LowPass();
  private readonly y = new LowPass();
  private readonly dx = new LowPass();
  private readonly dy = new LowPass();
  private lastT: number | null = null;
  private readonly minCutoff: number;
  private readonly beta: number;
  private readonly dcutoff: number;

  constructor(pen: boolean) {
    // Stylus hardware already has clean signal; mice/trackpads benefit from stronger slow damping.
    this.minCutoff = pen ? 2.0 : 1.3;
    this.beta = pen ? 0.04 : 0.02;
    this.dcutoff = 1.0;
  }

  private alpha(cutoff: number, dt: number): number {
    const tau = 1 / (2 * Math.PI * cutoff);
    return 1 / (1 + tau / dt);
  }

  filter(px: number, py: number, tMs: number): Point {
    if (this.lastT === null) {
      this.lastT = tMs;
      return { x: this.x.filter(px, 1), y: this.y.filter(py, 1) };
    }
    const dt = Math.max(1e-3, Math.min(0.1, (tMs - this.lastT) / 1000));
    this.lastT = tMs;
    const da = this.alpha(this.dcutoff, dt);
    const vx = this.dx.filter((px - this.x.last()) / dt, da);
    const vy = this.dy.filter((py - this.y.last()) / dt, da);
    const speed = Math.hypot(vx, vy);
    const a = this.alpha(this.minCutoff + this.beta * speed, dt);
    return { x: this.x.filter(px, a), y: this.y.filter(py, a) };
  }
}

/** Outline polygon points from perfect-freehand. `style = "steady"` keeps uniform fineliner width. */
export function strokeOutline(
  pts: InkPoint[],
  size: number,
  pen: boolean,
  style: PenStyle = "ink",
  last = true,
): number[][] {
  return getStroke(pts, {
    size,
    thinning: style === "steady" ? 0 : 0.35,
    smoothing: style === "steady" ? 0.6 : 0.55,
    streamline: 0.5,
    simulatePressure: !pen && style !== "steady",
    last,
  });
}

/** Direct Path2D construction (avoids formatting + re-parsing an SVG string every frame). */
export function strokeToPath2D(
  pts: InkPoint[],
  size: number,
  pen: boolean,
  style: PenStyle = "ink",
  last = true,
): Path2D {
  const outline = strokeOutline(pts, size, pen, style, last);
  const path = new Path2D();
  const len = outline.length;
  if (len < 3) return path;
  const first = outline[0];
  const second = outline[1];
  path.moveTo((first[0] + second[0]) / 2, (first[1] + second[1]) / 2);
  for (let i = 1; i < len; i++) {
    const cur = outline[i];
    const next = outline[(i + 1) % len];
    path.quadraticCurveTo(cur[0], cur[1], (cur[0] + next[0]) / 2, (cur[1] + next[1]) / 2);
  }
  path.closePath();
  return path;
}

/** Filled outline of a freehand stroke as an SVG path (used by tests / exports). */
export function strokePath(pts: InkPoint[], size: number, pen: boolean, style: PenStyle = "ink", last = true): string {
  const points = strokeOutline(pts, size, pen, style, last);
  if (points.length < 4) return "";
  const mid = (a: number[], b: number[]) => `${((a[0] + b[0]) / 2).toFixed(2)},${((a[1] + b[1]) / 2).toFixed(2)}`;
  const [a, b, c] = points;
  let d = `M${a[0].toFixed(2)},${a[1].toFixed(2)} Q${b[0].toFixed(2)},${b[1].toFixed(2)} ${mid(b, c)} T`;
  for (let i = 2; i < points.length - 1; i++) d += `${mid(points[i], points[i + 1])} `;
  return d + "Z";
}

const dist = (a: Point, b: Point) => Math.hypot(a.x - b.x, a.y - b.y);

function boundsOf(pts: Point[]): [number, number, number, number] {
  let x0 = Infinity, x1 = -Infinity, y0 = Infinity, y1 = -Infinity;
  for (const p of pts) {
    if (p.x < x0) x0 = p.x;
    if (p.x > x1) x1 = p.x;
    if (p.y < y0) y0 = p.y;
    if (p.y > y1) y1 = p.y;
  }
  return [x0, x1, y0, y1];
}

/** End point moved onto the nearest multiple of `step` radians from `a` (Shift = 45°). */
export function snapAngle(a: Point, b: Point, step = Math.PI / 4): Point {
  const r = dist(a, b);
  const ang = Math.round(Math.atan2(b.y - a.y, b.x - a.x) / step) * step;
  return { x: a.x + r * Math.cos(ang), y: a.y + r * Math.sin(ang) };
}

/** A near-level or near-upright line gets straightened (an underline that's 8° off looks sloppy). */
function level(a: Point, b: Point): Point {
  const ang = Math.atan2(b.y - a.y, b.x - a.x);
  const off = Math.abs(ang - Math.round(ang / (Math.PI / 2)) * (Math.PI / 2));
  return off < (8 * Math.PI) / 180 ? snapAngle(a, b, Math.PI / 2) : b;
}

function perpDist(p: Point, a: Point, b: Point): number {
  const dx = b.x - a.x;
  const dy = b.y - a.y;
  const len2 = dx * dx + dy * dy;
  if (len2 < 1e-6) return dist(p, a);
  const t = Math.max(0, Math.min(1, ((p.x - a.x) * dx + (p.y - a.y) * dy) / len2));
  return Math.hypot(p.x - (a.x + t * dx), p.y - (a.y + t * dy));
}

/** Ramer-Douglas-Peucker simplification: strips hand wobble while preserving real bends. */
function rdp(pts: Point[], eps: number): Point[] {
  if (pts.length <= 2) return pts;
  let maxD = 0;
  let idx = 0;
  const first = pts[0];
  const last = pts[pts.length - 1];
  for (let i = 1; i < pts.length - 1; i++) {
    const d = perpDist(pts[i], first, last);
    if (d > maxD) {
      maxD = d;
      idx = i;
    }
  }
  if (maxD > eps) {
    const left = rdp(pts.slice(0, idx + 1), eps);
    const right = rdp(pts.slice(idx), eps);
    return [...left.slice(0, -1), ...right];
  }
  return [first, last];
}

/** Turn a freehand multi-bend path (e.g. down -> left -> down -> right) into a crisp
 * orthogonal/angled polyline with zero wiggles. Works both live while dragging and on release. */
export function beautifyPolyline(raw: Point[], s: number): Point[] {
  if (raw.length < 2) return raw;
  let total = 0;
  for (let i = 1; i < raw.length; i++) total += dist(raw[i - 1], raw[i]);
  if (total < 6 * s) return [raw[0], raw[raw.length - 1]];

  const eps = Math.max(10 * s, Math.min(24 * s, total * 0.045));
  let pts = rdp(raw, eps);

  // Drop tiny micro-kinks (keep first & last endpoints, and drop a noisy stub right before the tip).
  const minSeg = 16 * s;
  if (pts.length > 2) {
    const filtered: Point[] = [pts[0]];
    for (let i = 1; i < pts.length - 1; i++) {
      if (dist(filtered[filtered.length - 1], pts[i]) >= minSeg) filtered.push(pts[i]);
    }
    const lastPt = pts[pts.length - 1];
    if (filtered.length >= 2 && dist(filtered[filtered.length - 1], lastPt) < minSeg) {
      filtered[filtered.length - 1] = lastPt;
    } else {
      filtered.push(lastPt);
    }
    pts = filtered;
  }

  // Snap near-horizontal and near-vertical segments (within ±15°) to exact 0°/90°, keeping
  // consecutive turns aligned into crisp 90° corners.
  const orthoRad = (15 * Math.PI) / 180;
  const snapped: Point[] = [{ ...pts[0] }];
  for (let i = 1; i < pts.length; i++) {
    const prev = snapped[snapped.length - 1];
    const cur = { ...pts[i] };
    const dx = cur.x - prev.x;
    const dy = cur.y - prev.y;
    const ang = Math.atan2(dy, dx);
    const nearest = Math.round(ang / (Math.PI / 2)) * (Math.PI / 2);
    if (Math.abs(ang - nearest) <= orthoRad) {
      if (Math.abs(Math.cos(nearest)) > 0.5) cur.y = prev.y; // horizontal
      else cur.x = prev.x; // vertical
    }
    snapped.push(cur);
  }

  // Collapse short rounded-corner chamfers (e.g. vertical -> tiny diagonal -> horizontal)
  // into a single crisp 90° intersection vertex.
  const isHoriz = (p: Point, q: Point) => Math.abs(p.y - q.y) < 0.5 && Math.abs(p.x - q.x) >= 1;
  const isVert = (p: Point, q: Point) => Math.abs(p.x - q.x) < 0.5 && Math.abs(p.y - q.y) >= 1;
  let sharp = snapped;
  for (let pass = 0; pass < 2 && sharp.length >= 4; pass++) {
    const next: Point[] = [sharp[0]];
    let i = 1;
    while (i < sharp.length - 1) {
      const a = next[next.length - 1];
      const b = sharp[i];
      const c = sharp[i + 1];
      if (i + 2 < sharp.length && dist(b, c) < Math.max(42 * s, eps * 2)) {
        const d = sharp[i + 2];
        if (isHoriz(a, b) && isVert(c, d)) {
          next.push({ x: c.x, y: a.y });
          i += 2;
          continue;
        }
        if (isVert(a, b) && isHoriz(c, d)) {
          next.push({ x: a.x, y: c.y });
          i += 2;
          continue;
        }
      }
      next.push(b);
      i++;
    }
    next.push(sharp[sharp.length - 1]);
    sharp = next;
  }

  // Merge consecutive segments that point in nearly the same direction (< 18° bend).
  const merged: Point[] = [sharp[0]];
  for (let i = 1; i < sharp.length - 1; i++) {
    const a = merged[merged.length - 1];
    const b = sharp[i];
    const c = sharp[i + 1];
    if (dist(a, b) < 4 * s) continue;
    const a1 = Math.atan2(b.y - a.y, b.x - a.x);
    const a2 = Math.atan2(c.y - b.y, c.x - b.x);
    let diff = Math.abs(a2 - a1);
    if (diff > Math.PI) diff = 2 * Math.PI - diff;
    if (diff > (18 * Math.PI) / 180) merged.push(b);
  }
  const end = sharp[sharp.length - 1];
  if (dist(merged[merged.length - 1], end) >= 1) merged.push(end);
  return merged.length >= 2 ? merged : [raw[0], raw[raw.length - 1]];
}

/** Closed-form least-squares fit of a single smooth quadratic Bézier curve B(t) through `pts`,
 * anchored at `pts[0]` and `pts[last]`. Returns sampled smooth points and mean fit error (px). */
function fitQuadCurve(pts: Point[]): { pts: Point[]; err: number } | null {
  if (pts.length < 4) return null;
  const n = pts.length;
  const cum = new Float64Array(n);
  for (let i = 1; i < n; i++) cum[i] = cum[i - 1] + dist(pts[i - 1], pts[i]);
  const total = cum[n - 1];
  if (total < 1) return null;

  const p0 = pts[0];
  const p2 = pts[n - 1];
  let numX = 0;
  let numY = 0;
  let denom = 0;
  for (let i = 1; i < n - 1; i++) {
    const t = cum[i] / total;
    const mt = 1 - t;
    const w = 2 * mt * t;
    const rx = pts[i].x - mt * mt * p0.x - t * t * p2.x;
    const ry = pts[i].y - mt * mt * p0.y - t * t * p2.y;
    numX += w * rx;
    numY += w * ry;
    denom += w * w;
  }
  if (denom < 1e-6) return null;
  const ctrl = { x: numX / denom, y: numY / denom };
  // Reject wild control points (self-looping scribbles).
  const mid = { x: (p0.x + p2.x) / 2, y: (p0.y + p2.y) / 2 };
  if (dist(ctrl, mid) > total * 1.5) return null;

  let errSum = 0;
  for (let i = 0; i < n; i++) {
    const t = cum[i] / total;
    const mt = 1 - t;
    const bx = mt * mt * p0.x + 2 * mt * t * ctrl.x + t * t * p2.x;
    const by = mt * mt * p0.y + 2 * mt * t * ctrl.y + t * t * p2.y;
    errSum += Math.hypot(pts[i].x - bx, pts[i].y - by);
  }
  const steps = 36;
  const sampled: Point[] = [];
  for (let i = 0; i <= steps; i++) {
    const t = i / steps;
    const mt = 1 - t;
    sampled.push({
      x: mt * mt * p0.x + 2 * mt * t * ctrl.x + t * t * p2.x,
      y: mt * mt * p0.y + 2 * mt * t * ctrl.y + t * t * p2.y,
    });
  }
  return { pts: sampled, err: errSum / n };
}

/** True when every interior vertex of `poly` is a real sharp corner in `pts` (straight legs
 * meeting at a concentrated bend) rather than chords approximating a smooth arc or S-curve. */
function hasSharpCorners(pts: Point[], poly: Point[]): boolean {
  if (poly.length < 3) return false;
  // Map each polyline vertex to its nearest monotonic index in `pts`.
  const idxs: number[] = [0];
  let cursor = 0;
  for (let k = 1; k < poly.length - 1; k++) {
    let bestI = cursor;
    let bestD = Infinity;
    for (let i = cursor; i < pts.length; i++) {
      const d = dist(pts[i], poly[k]);
      if (d < bestD) {
        bestD = d;
        bestI = i;
      }
    }
    idxs.push(bestI);
    cursor = bestI;
  }
  idxs.push(pts.length - 1);

  const turnAngle = (a: Point, b: Point, c: Point) => {
    const a1 = Math.atan2(b.y - a.y, b.x - a.x);
    const a2 = Math.atan2(c.y - b.y, c.x - b.x);
    let d = Math.abs(a2 - a1);
    if (d > Math.PI) d = 2 * Math.PI - d;
    return d;
  };

  let sharpCount = 0;
  for (let k = 1; k < poly.length - 1; k++) {
    const i0 = idxs[k - 1];
    const ik = idxs[k];
    const i1 = idxs[k + 1];
    const fullTurn = turnAngle(poly[k - 1], poly[k], poly[k + 1]);
    if (fullTurn < (32 * Math.PI) / 180) return false;
    // Compare the turn over the inner 35% of each adjacent leg against the full leg-to-leg turn:
    // on a sharp corner the legs are straight (~0.85-1.0); on a smooth arc/S-curve it's ~0.25-0.45.
    const preI = Math.max(i0, Math.round(ik - (ik - i0) * 0.35));
    const postI = Math.min(i1, Math.round(ik + (i1 - ik) * 0.35));
    if (preI === ik || postI === ik) {
      sharpCount++;
      continue;
    }
    const localTurn = turnAngle(pts[preI], pts[ik], pts[postI]);
    if (localTurn >= fullTurn * 0.65) sharpCount++;
  }
  return sharpCount === poly.length - 2;
}

/** Clean shape for a rough stroke, or null if it doesn't look like one. `min` = shortest stroke
 * worth snapping (physical px).
 * - Line: the ends are nearly as far apart as the path is long.
 * - Closed (ends meet within 38% of size): box/square if near all 4 corners, circle/ellipse if round.
 * - Open curve or multi-bend polyline (when `allowPolyline` is true): compares a smooth quadratic
 *   Bézier curve against a crisp straight-corner polyline and picks whichever truly fits your stroke. */
export function recognize(pts: Point[], min: number, allowPolyline = false): Shape | null {
  if (pts.length < 2) return null;
  let len = 0;
  let last = pts[0];
  for (const p of pts) {
    const d = dist(last, p);
    if (d >= min / 8 || p === pts[pts.length - 1]) {
      len += d;
      last = p;
    }
  }
  const a = pts[0];
  const b = pts[pts.length - 1];
  if (len < min) return null;
  let maxLineDev = 0;
  for (const p of pts) {
    const d = perpDist(p, a, b);
    if (d > maxLineDev) maxLineDev = d;
  }
  const straightEnough = !allowPolyline || maxLineDev <= Math.max(8, 0.055 * len);
  if (dist(a, b) / len > 0.9 && straightEnough) return { kind: "line", pts: [a, level(a, b)] };

  const [x0, x1, y0, y1] = boundsOf(pts);
  const w = x1 - x0;
  const h = y1 - y0;
  const small = Math.min(w, h);
  const big = Math.max(w, h);

  if (small >= min / 6 && dist(a, b) <= 0.38 * big) {
    const cx = (x0 + x1) / 2;
    const cy = (y0 + y1) / 2;
    const corners = [{ x: x0, y: y0 }, { x: x1, y: y0 }, { x: x1, y: y1 }, { x: x0, y: y1 }];
    let cornerSum = 0;
    for (const c of corners) {
      let best = Infinity;
      for (const p of pts) {
        const d = dist(p, c);
        if (d < best) best = d;
      }
      cornerSum += best;
    }
    const cornerMiss = cornerSum / 4 / small;
    if (cornerMiss < 0.16) {
      const off = pts.reduce((sum, p) => sum + Math.min(p.x - x0, x1 - p.x, p.y - y0, y1 - p.y), 0) / pts.length / small;
      if (off < 0.11) {
        // Nearly square -> snap to a crisp square.
        const square = Math.abs(w - h) / big < 0.12;
        const hw = square ? (w + h) / 4 : w / 2;
        const hh = square ? (w + h) / 4 : h / 2;
        const box = [
          { x: cx - hw, y: cy - hh },
          { x: cx + hw, y: cy - hh },
          { x: cx + hw, y: cy + hh },
          { x: cx - hw, y: cy + hh },
        ];
        return { kind: "rect", pts: [...box, box[0]] };
      }
    }
    const off = pts.reduce((sum, p) => sum + Math.abs(Math.hypot((p.x - cx) / (w / 2), (p.y - cy) / (h / 2)) - 1), 0) / pts.length;
    if (off <= 0.22) {
      // Nearly circular -> snap to a true circle.
      const circle = Math.abs(w - h) / big < 0.18;
      const rx = circle ? (w + h) / 4 : w / 2;
      const ry = circle ? (w + h) / 4 : h / 2;
      const ring = Array.from({ length: 73 }, (_, i) => {
        const t = (i / 72) * Math.PI * 2;
        return { x: cx + rx * Math.cos(t), y: cy + ry * Math.sin(t) };
      });
      return { kind: "ellipse", pts: ring };
    }
  }

  if (allowPolyline) {
    const s = Math.max(0.5, min / 40);
    const poly = beautifyPolyline(pts, s);
    let polyErr = Infinity;
    if (poly.length >= 3 && poly.length <= 7) {
      let errSum = 0;
      for (const p of pts) {
        let best = Infinity;
        for (let k = 1; k < poly.length; k++) {
          const d = perpDist(p, poly[k - 1], poly[k]);
          if (d < best) best = d;
        }
        errSum += best;
      }
      polyErr = errSum / pts.length;
    }

    const curve = fitQuadCurve(pts);
    const curveOk = curve !== null && curve.err < Math.max(0.22 * min, Math.min(0.4 * min, 0.028 * len));
    const polyOk = polyErr < 0.22 * min && hasSharpCorners(pts, poly);

    if (curveOk && polyOk) {
      // Smooth continuous arc vs deliberate sharp corner(s).
      const curveBias = poly.length === 3 ? 1.15 : 0.75;
      if (curve.err <= polyErr * curveBias) return { kind: "curve", pts: curve.pts };
      return { kind: "polyline", pts: poly };
    }
    if (curveOk) return { kind: "curve", pts: curve.pts };
    if (polyOk) return { kind: "polyline", pts: poly };
  }

  return null;
}

/** Resample a path at roughly uniform arc-length spacing so slow/fast mouse speed doesn't bias smoothing. */
function resample(pts: Point[], step: number): Point[] {
  if (pts.length < 2) return pts;
  const out: Point[] = [pts[0]];
  let carry = 0;
  for (let i = 1; i < pts.length; i++) {
    let a = pts[i - 1];
    const b = pts[i];
    let seg = dist(a, b);
    while (carry + seg >= step && seg > 1e-6) {
      const t = (step - carry) / seg;
      a = { x: a.x + (b.x - a.x) * t, y: a.y + (b.y - a.y) * t };
      out.push(a);
      seg = dist(a, b);
      carry = 0;
    }
    carry += seg;
  }
  const last = pts[pts.length - 1];
  if (dist(out[out.length - 1], last) > 0.5) out.push(last);
  return out;
}

/** Centripetal Catmull-Rom point between p1 and p2 at u in [0, 1]. Never overshoots or loops. */
function catmullRomPoint(p0: Point, p1: Point, p2: Point, p3: Point, u: number): Point {
  const alpha = 0.5;
  const dt = (a: Point, b: Point) => Math.max(1e-4, Math.pow(dist(a, b), alpha));
  const t0 = 0;
  const t1 = t0 + dt(p0, p1);
  const t2 = t1 + dt(p1, p2);
  const t3 = t2 + dt(p2, p3);
  const t = t1 + u * (t2 - t1);
  const lerp = (a: Point, b: Point, ta: number, tb: number): Point => {
    const f = (t - ta) / Math.max(1e-6, tb - ta);
    return { x: a.x + (b.x - a.x) * f, y: a.y + (b.y - a.y) * f };
  };
  const a1 = lerp(p0, p1, t0, t1);
  const a2 = lerp(p1, p2, t1, t2);
  const a3 = lerp(p2, p3, t2, t3);
  const b1 = lerp(a1, a2, t0, t2);
  const b2 = lerp(a2, a3, t1, t3);
  return lerp(b1, b2, t1, t2);
}

/** Trim tiny mouse click-down / lift-up hooks (<= 14*s px turning > 55° right at the ends). */
function trimEndHooks(pts: Point[], s: number): Point[] {
  if (pts.length < 6) return pts;
  const maxHook = 14 * s;
  const turn = (a: Point, b: Point, c: Point) => {
    const a1 = Math.atan2(b.y - a.y, b.x - a.x);
    const a2 = Math.atan2(c.y - b.y, c.x - b.x);
    let d = Math.abs(a2 - a1);
    if (d > Math.PI) d = 2 * Math.PI - d;
    return d;
  };
  let start = 0;
  let end = pts.length;
  // Find a sharp flick within `maxHook` px of the start.
  let acc = 0;
  for (let i = 1; i < end - 3; i++) {
    acc += dist(pts[i - 1], pts[i]);
    if (acc > maxHook) break;
    if (turn(pts[0], pts[i], pts[i + 2]) > (55 * Math.PI) / 180) {
      start = i;
      break;
    }
  }
  // Find a sharp flick within `maxHook` px of the end.
  acc = 0;
  for (let i = end - 2; i > start + 2; i--) {
    acc += dist(pts[i], pts[i + 1]);
    if (acc > maxHook) break;
    if (turn(pts[i - 2], pts[i], pts[end - 1]) > (55 * Math.PI) / 180) {
      end = i + 1;
      break;
    }
  }
  return pts.slice(start, end);
}

/** Gentle 2-pass [0.25, 0.5, 0.25] smoothing on interior non-corner points to remove slow-mouse wobble. */
function relaxPoints(pts: Point[], closed: boolean): Point[] {
  if (pts.length < 4) return pts;
  const n = pts.length;
  const turn = (a: Point, b: Point, c: Point) => {
    const a1 = Math.atan2(b.y - a.y, b.x - a.x);
    const a2 = Math.atan2(c.y - b.y, c.x - b.x);
    let d = Math.abs(a2 - a1);
    if (d > Math.PI) d = 2 * Math.PI - d;
    return d;
  };
  let cur = pts;
  for (let pass = 0; pass < 2; pass++) {
    const next = cur.map((p) => ({ ...p }));
    const from = closed ? 0 : 1;
    const to = closed ? n : n - 1;
    for (let i = from; i < to; i++) {
      const prev = cur[(i - 1 + n) % n];
      const self = cur[i];
      const after = cur[(i + 1) % n];
      // Preserve sharp deliberate corners.
      if (turn(prev, self, after) > (75 * Math.PI) / 180) continue;
      next[i] = {
        x: 0.25 * prev.x + 0.5 * self.x + 0.25 * after.x,
        y: 0.25 * prev.y + 0.5 * self.y + 0.25 * after.y,
      };
    }
    cur = next;
  }
  return cur;
}

/** Smooth any freehand stroke (waves, S-curves, swoops, closed loops) into a silky centripetal
 * Catmull-Rom spline while trimming tiny mouse click hooks and keeping sharp corners (> 75°) crisp. */
export function smoothStroke(pts: Point[], s: number): Point[] {
  if (pts.length < 4) return pts;
  let total = 0;
  for (let i = 1; i < pts.length; i++) total += dist(pts[i - 1], pts[i]);
  if (total < 12 * s) return pts;

  const closed = dist(pts[0], pts[pts.length - 1]) <= Math.min(22 * s, total * 0.08) && total >= 40 * s;

  // 1. Uniformly resample, trim tiny mouse click-down/lift hooks on open strokes, and run a
  //    2-pass corner-preserving relaxation to remove slow-mouse wobble.
  let even = resample(pts, Math.max(5 * s, 4));
  if (!closed) even = trimEndHooks(even, s);
  else if (even.length > 3 && dist(even[0], even[even.length - 1]) < 6 * s) even = even.slice(0, -1);
  const relaxed = relaxPoints(even, closed);

  // 2. Strip micro-jitter bumps with RDP.
  const eps = Math.max(4.5 * s, Math.min(9.5 * s, total * 0.014));
  let ctrl = rdp(closed ? [...relaxed, relaxed[0]] : relaxed, eps);
  if (closed && ctrl.length > 3 && dist(ctrl[0], ctrl[ctrl.length - 1]) < 8 * s) {
    ctrl = ctrl.slice(0, -1);
  }
  if (ctrl.length < 3) return closed ? [...ctrl, ctrl[0]] : ctrl;

  // 3. Detect sharp deliberate corners so we don't round them off.
  const m = ctrl.length;
  const isCorner = new Array<boolean>(m).fill(false);
  const from = closed ? 0 : 1;
  const to = closed ? m : m - 1;
  for (let i = from; i < to; i++) {
    const prev = ctrl[(i - 1 + m) % m];
    const self = ctrl[i];
    const after = ctrl[(i + 1) % m];
    const a1 = Math.atan2(self.y - prev.y, self.x - prev.x);
    const a2 = Math.atan2(after.y - self.y, after.x - self.x);
    let diff = Math.abs(a2 - a1);
    if (diff > Math.PI) diff = 2 * Math.PI - diff;
    if (diff > (75 * Math.PI) / 180) isCorner[i] = true;
  }

  // 4. Sample silky centripetal Catmull-Rom spans (wrapping smoothly if closed).
  const out: Point[] = [ctrl[0]];
  const spans = closed ? m : m - 1;
  for (let i = 0; i < spans; i++) {
    const i1 = i;
    const i2 = (i + 1) % m;
    const p1 = ctrl[i1];
    const p2 = ctrl[i2];
    const p0 =
      (!closed && i1 === 0) || isCorner[i1]
        ? { x: 2 * p1.x - p2.x, y: 2 * p1.y - p2.y }
        : ctrl[(i1 - 1 + m) % m];
    const p3 =
      (!closed && i2 === m - 1) || isCorner[i2]
        ? { x: 2 * p2.x - p1.x, y: 2 * p2.y - p1.y }
        : ctrl[(i2 + 1) % m];
    const steps = Math.max(4, Math.min(20, Math.ceil(dist(p1, p2) / (5 * s))));
    for (let k = 1; k <= steps; k++) {
      out.push(catmullRomPoint(p0, p1, p2, p3, k / steps));
    }
  }
  return out;
}

/** A snapped shape, resized by dragging on after the snap: a line's end follows the pointer;
 * a box or ellipse scales about its centre. */
export function resized(shape: Shape, from: Point, to: Point): Point[] {
  if (shape.kind === "line") return [shape.pts[0], level(shape.pts[0], to)];
  const [x0, x1, y0, y1] = boundsOf(shape.pts);
  const c = { x: (x0 + x1) / 2, y: (y0 + y1) / 2 };
  const k = dist(c, to) / Math.max(1, dist(c, from));
  return shape.pts.map((p) => ({ x: c.x + (p.x - c.x) * k, y: c.y + (p.y - c.y) * k }));
}

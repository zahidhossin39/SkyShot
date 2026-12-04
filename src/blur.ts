/**
 * Deterministic software RGBA blur fallback for WebViews where `CanvasRenderingContext2D.filter`
 * is missing or ignored (e.g. macOS WKWebView on Safari < 18 or older WebKitGTK builds).
 * A blurred redaction must never silently export crisp unredacted pixels.
 */

type ProbeContext = Pick<
  CanvasRenderingContext2D,
  "fillStyle" | "fillRect" | "drawImage" | "getImageData"
> & { filter?: string };

interface ProbeCanvas {
  width: number;
  height: number;
  getContext(id: "2d"): ProbeContext | null;
}

/** Probe whether 2D canvas `filter = "blur(...)"` actually spreads pixels across neighbours. */
export function probeCssBlur(createCanvas: () => ProbeCanvas): boolean {
  const src = createCanvas();
  const dst = createCanvas();
  src.width = dst.width = 5;
  src.height = dst.height = 1;
  const sctx = src.getContext("2d");
  const dctx = dst.getContext("2d");
  if (!sctx || !dctx || typeof dctx.filter !== "string") return false;

  sctx.fillStyle = "#ffffff";
  sctx.fillRect(0, 0, 5, 1);
  sctx.fillStyle = "#ff0000";
  sctx.fillRect(2, 0, 1, 1);

  dctx.fillStyle = "#ffffff";
  dctx.fillRect(0, 0, 5, 1);
  dctx.filter = "blur(2px)";
  if (dctx.filter !== "blur(2px)") return false;
  dctx.drawImage(src as unknown as CanvasImageSource, 0, 0);

  // Without blur, pixel (1, 0) stays pure white (#ffffff). With blur, red bleeds into it.
  const data = dctx.getImageData(0, 0, 5, 1).data;
  return data[5] < 250 || data[9] > 5;
}

let cachedDesc: PropertyDescriptor | undefined | null = null;
let cachedCssBlur: boolean | null = null;

/** Cached CSS canvas blur capability check; re-probes only if the prototype descriptor changes. */
export function supportsCssBlur(ctx: { filter?: unknown }): boolean {
  if (typeof ctx.filter !== "string") return false;
  if (Object.prototype.hasOwnProperty.call(ctx, "filter")) {
    return probeCssBlur(() => document.createElement("canvas"));
  }
  const proto = typeof CanvasRenderingContext2D !== "undefined" ? CanvasRenderingContext2D.prototype : null;
  const desc = proto ? Object.getOwnPropertyDescriptor(proto, "filter") : undefined;
  if (cachedCssBlur !== null && desc === cachedDesc) return cachedCssBlur;
  cachedDesc = desc;
  cachedCssBlur = probeCssBlur(() => document.createElement("canvas"));
  return cachedCssBlur;
}

/** 3-pass separable sliding-window box blur approximating a Gaussian blur with clamped edges. */
export function blurRgba(data: Uint8ClampedArray, w: number, h: number, radius: number): void {
  const r = Math.round(radius);
  if (w <= 0 || h <= 0 || r <= 0 || data.length < w * h * 4) return;
  const tmp = new Uint8ClampedArray(w * h * 4);
  for (let pass = 0; pass < 3; pass++) {
    boxBlurH(data, tmp, w, h, r);
    boxBlurV(tmp, data, w, h, r);
  }
}

function boxBlurH(src: Uint8ClampedArray, dst: Uint8ClampedArray, w: number, h: number, r: number) {
  const d = 2 * r + 1;
  const maxX = w - 1;
  for (let y = 0; y < h; y++) {
    const row = y * w * 4;
    let sr = 0;
    let sg = 0;
    let sb = 0;
    let sa = 0;
    for (let k = -r; k <= r; k++) {
      const i = row + (k < 0 ? 0 : k > maxX ? maxX : k) * 4;
      sr += src[i];
      sg += src[i + 1];
      sb += src[i + 2];
      sa += src[i + 3];
    }
    for (let x = 0; x < w; x++) {
      const out = row + x * 4;
      dst[out] = (sr / d + 0.5) | 0;
      dst[out + 1] = (sg / d + 0.5) | 0;
      dst[out + 2] = (sb / d + 0.5) | 0;
      dst[out + 3] = (sa / d + 0.5) | 0;
      if (x + 1 < w) {
        const left = row + (x - r < 0 ? 0 : x - r) * 4;
        const right = row + (x + 1 + r > maxX ? maxX : x + 1 + r) * 4;
        sr += src[right] - src[left];
        sg += src[right + 1] - src[left + 1];
        sb += src[right + 2] - src[left + 2];
        sa += src[right + 3] - src[left + 3];
      }
    }
  }
}

function boxBlurV(src: Uint8ClampedArray, dst: Uint8ClampedArray, w: number, h: number, r: number) {
  const d = 2 * r + 1;
  const stride = w * 4;
  const maxY = h - 1;
  for (let x = 0; x < w; x++) {
    const col = x * 4;
    let sr = 0;
    let sg = 0;
    let sb = 0;
    let sa = 0;
    for (let k = -r; k <= r; k++) {
      const i = (k < 0 ? 0 : k > maxY ? maxY : k) * stride + col;
      sr += src[i];
      sg += src[i + 1];
      sb += src[i + 2];
      sa += src[i + 3];
    }
    for (let y = 0; y < h; y++) {
      const out = y * stride + col;
      dst[out] = (sr / d + 0.5) | 0;
      dst[out + 1] = (sg / d + 0.5) | 0;
      dst[out + 2] = (sb / d + 0.5) | 0;
      dst[out + 3] = (sa / d + 0.5) | 0;
      if (y + 1 < h) {
        const top = (y - r < 0 ? 0 : y - r) * stride + col;
        const bot = (y + 1 + r > maxY ? maxY : y + 1 + r) * stride + col;
        sr += src[bot] - src[top];
        sg += src[bot + 1] - src[top + 1];
        sb += src[bot + 2] - src[top + 2];
        sa += src[bot + 3] - src[top + 3];
      }
    }
  }
}

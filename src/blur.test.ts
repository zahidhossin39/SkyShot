import { describe, it } from "node:test";
import assert from "node:assert/strict";
import { blurRgba, probeCssBlur } from "./blur.ts";

describe("blurRgba", () => {
  it("preserves a uniform solid RGBA region without rounding drift", () => {
    const w = 16;
    const h = 12;
    const px = new Uint8ClampedArray(w * h * 4);
    for (let i = 0; i < px.length; i += 4) {
      px[i] = 58;
      px[i + 1] = 123;
      px[i + 2] = 213;
      px[i + 3] = 255;
    }
    blurRgba(px, w, h, 8);
    for (let i = 0; i < px.length; i += 4) {
      assert.deepEqual([px[i], px[i + 1], px[i + 2], px[i + 3]], [58, 123, 213, 255]);
    }
  });

  it("destroys high-contrast detail across the blurred region", () => {
    const w = 32;
    const h = 32;
    const px = new Uint8ClampedArray(w * h * 4);
    px.fill(255);
    // Sharp 4px black vertical bar down the middle.
    for (let y = 0; y < h; y++) {
      for (let x = 14; x < 18; x++) {
        const i = (y * w + x) * 4;
        px[i] = px[i + 1] = px[i + 2] = 0;
      }
    }
    const beforeCenter = px[(16 * w + 16) * 4];
    const beforeNeighbor = px[(16 * w + 12) * 4];
    assert.equal(beforeCenter, 0);
    assert.equal(beforeNeighbor, 255);

    blurRgba(px, w, h, 8);

    const afterCenter = px[(16 * w + 16) * 4];
    const afterNeighbor = px[(16 * w + 12) * 4];
    assert.ok(afterCenter > 100, `center stayed too dark: ${afterCenter}`);
    assert.ok(afterNeighbor < 245, `neighbor did not receive blur: ${afterNeighbor}`);
  });

  it("clamps edges safely when radius exceeds image dimensions", () => {
    const px = new Uint8ClampedArray([
      0, 0, 0, 255, 255, 255, 255, 255,
      255, 0, 0, 255, 0, 255, 0, 255,
    ]);
    blurRgba(px, 2, 2, 12);
    for (let i = 3; i < px.length; i += 4) {
      assert.equal(px[i], 255, "alpha must not bleed to transparent near edges");
    }
    assert.ok(px[0] > 50 && px[0] < 220);
  });

  it("handles degenerate dimensions cleanly without throwing", () => {
    const px = new Uint8ClampedArray([10, 20, 30, 255]);
    blurRgba(px, 1, 1, 8);
    assert.deepEqual([...px], [10, 20, 30, 255]);
    blurRgba(px, 0, 1, 8);
    blurRgba(px, 1, 1, 0);
  });
});

describe("probeCssBlur", () => {
  it("returns false when filter property is absent", () => {
    const ok = probeCssBlur(() => ({
      width: 0,
      height: 0,
      getContext: () => ({
        fillStyle: "",
        fillRect: () => {},
        drawImage: () => {},
        getImageData: () => ({ data: new Uint8ClampedArray(5 * 4) }) as unknown as ImageData,
      }),
    }));
    assert.equal(ok, false);
  });

  it("returns false when filter is ignored during drawImage", () => {
    const ok = probeCssBlur(() => {
      const buf = new Uint8ClampedArray(5 * 4).fill(255);
      return {
        width: 0,
        height: 0,
        getContext: () => ({
          filter: "none",
          fillStyle: "",
          fillRect: () => {},
          drawImage: () => {
            buf[8] = 255;
            buf[9] = 0;
            buf[10] = 0;
          },
          getImageData: () => ({ data: buf }) as unknown as ImageData,
        }),
      };
    });
    assert.equal(ok, false);
  });

  it("returns true when blurred pixels spread into neighbours", () => {
    const ok = probeCssBlur(() => {
      const buf = new Uint8ClampedArray(5 * 4).fill(255);
      return {
        width: 0,
        height: 0,
        getContext: () => ({
          filter: "none",
          fillStyle: "",
          fillRect: () => {},
          drawImage: () => {
            buf[4] = 255;
            buf[5] = 190;
            buf[6] = 190;
          },
          getImageData: () => ({ data: buf }) as unknown as ImageData,
        }),
      };
    });
    assert.equal(ok, true);
  });
});

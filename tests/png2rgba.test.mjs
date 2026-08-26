import { describe, expect, it } from "vitest";
import { chunk, encodePng } from "../src-tauri/tools/build_icons.mjs";
import {
  decodePngRgba,
  paeth,
  parsePng,
  renderRustConst,
  rgbaStats,
  unfilter,
} from "../src-tauri/tools/png2rgba.mjs";

const SIG = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);

function filteredStream(rows) {
  const parts = [];
  for (const [ft, bytes] of rows) {
    parts.push(Buffer.from([ft]), Buffer.from(bytes));
  }
  return Buffer.concat(parts);
}

describe("paeth", () => {
  it("picks predictor closest to p = a+b-c with left priority on ties", () => {
    expect(paeth(0, 0, 0)).toBe(0);
    expect(paeth(10, 20, 5)).toBe(20);
    expect(paeth(20, 10, 5)).toBe(20);
    expect(paeth(1, 2, 3)).toBe(1);
    expect(paeth(1, 1, 1)).toBe(1);
    expect(paeth(5, 1, 1)).toBe(5);
    expect(paeth(13, 5, 10)).toBe(10);
    expect(paeth(250, 250, 4)).toBe(250);
  });
});

describe("unfilter", () => {
  it("filter 0 copies scanlines verbatim", () => {
    const raw = filteredStream([[0, [1, 2, 3, 4, 5, 6, 7, 8]], [0, [9, 9, 9, 9, 8, 8, 8, 8]]]);
    expect(Array.from(unfilter(raw, 2, 2, 4))).toEqual([1, 2, 3, 4, 5, 6, 7, 8, 9, 9, 9, 9, 8, 8, 8, 8]);
  });

  it("filter 1 accumulates left neighbours", () => {
    const raw = filteredStream([[1, [10, 0, 0, 0, 5, 0, 0, 0]]]);
    expect(Array.from(unfilter(raw, 2, 1, 4))).toEqual([10, 0, 0, 0, 15, 0, 0, 0]);
  });

  it("filter 1 wraps modulo 256", () => {
    const raw = filteredStream([[1, [250, 250, 250, 250, 10, 10, 10, 10]]]);
    expect(Array.from(unfilter(raw, 2, 1, 4))).toEqual([250, 250, 250, 250, 4, 4, 4, 4]);
  });

  it("filter 2 adds previous row", () => {
    const raw = filteredStream([[0, [1, 2, 3, 4]], [2, [1, 1, 1, 1]], [2, [1, 1, 1, 1]]]);
    expect(Array.from(unfilter(raw, 1, 3, 4))).toEqual([1, 2, 3, 4, 2, 3, 4, 5, 3, 4, 5, 6]);
  });

  it("filter 3 averages current and previous", () => {
    const raw = filteredStream([
      [0, [10, 10, 10, 10, 10, 10, 10, 10]],
      [3, [9, 0, 0, 0, 6, 0, 0, 0]],
    ]);
    expect(Array.from(unfilter(raw, 2, 2, 4))).toEqual([
      10, 10, 10, 10, 10, 10, 10, 10,
      14, 5, 5, 5, 18, 7, 7, 7,
    ]);
  });

  it("filter 4 applies paeth across left/up/upleft", () => {
    const raw = filteredStream([
      [1, [1, 1, 1, 1, 1, 1, 1, 1]],
      [4, [0, 0, 0, 0, 4, 0, 0, 0]],
    ]);
    expect(Array.from(unfilter(raw, 2, 2, 4))).toEqual([
      1, 1, 1, 1, 2, 2, 2, 2,
      1, 1, 1, 1, 6, 2, 2, 2,
    ]);
  });

  it("rejects unknown filter types", () => {
    expect(() => unfilter(filteredStream([[5, [0, 0, 0, 0]]]), 1, 1, 4)).toThrowError("unknown filter 5");
  });
});

describe("parsePng", () => {
  it("reads IHDR and collects IDAT chunks from encoder output", () => {
    const rgba = new Uint8Array(2 * 2 * 4).fill(7);
    const png = encodePng(rgba, 2, 2);
    const { ihdr, idat } = parsePng(png);
    expect(ihdr).toEqual({ w: 2, h: 2, bit: 8, ct: 6 });
    expect(idat.length).toBeGreaterThan(0);
  });

  it("throws when IHDR is missing", () => {
    const iend = Buffer.alloc(12);
    iend.write("IEND", 4, "ascii");
    expect(() => parsePng(Buffer.concat([SIG, iend]))).toThrowError("no IHDR");
  });

  it("throws for unsupported color type", () => {
    const ihdr = Buffer.alloc(13);
    ihdr.writeUInt32BE(4, 0);
    ihdr.writeUInt32BE(4, 4);
    ihdr[8] = 8;
    ihdr[9] = 2;
    const head = Buffer.concat([SIG, chunk("IHDR", ihdr)]);
    expect(() => parsePng(head)).toThrowError(/only RGBA 8-bit supported/);
  });

  it("throws for unsupported bit depth", () => {
    const ihdr = Buffer.alloc(13);
    ihdr.writeUInt32BE(4, 0);
    ihdr.writeUInt32BE(4, 4);
    ihdr[8] = 16;
    ihdr[9] = 6;
    const head = Buffer.concat([SIG, chunk("IHDR", ihdr)]);
    expect(() => parsePng(head)).toThrowError(/only RGBA 8-bit supported/);
  });
});

describe("decodePngRgba", () => {
  it("round-trips encoder output preserving every pixel", () => {
    const w = 5, h = 3;
    const rgba = new Uint8Array(w * h * 4);
    for (let i = 0; i < rgba.length; i++) rgba[i] = (i * 37 + 11) & 0xff;
    const { ihdr, rgba: decoded } = decodePngRgba(encodePng(rgba, w, h));
    expect(ihdr.w).toBe(w);
    expect(ihdr.h).toBe(h);
    expect(Buffer.from(decoded).equals(Buffer.from(rgba))).toBe(true);
  });

  it("decodes the real bundle icon as 256x256 RGBA8", async () => {
    const { readFileSync } = await import("node:fs");
    const path = new URL("../src-tauri/icons/icon.png", import.meta.url);
    const { ihdr, rgba } = decodePngRgba(readFileSync(path));
    expect(ihdr).toEqual({ w: 256, h: 256, bit: 8, ct: 6 });
    expect(rgba.length).toBe(256 * 256 * 4);
  });
});

describe("rgbaStats", () => {
  it("counts opaque/nonBlack/colored and averages rgb over all pixels", () => {
    const stats = rgbaStats(new Uint8Array([
      255, 0, 0, 255,
      0, 0, 0, 0,
      255, 0, 0, 0,
      10, 10, 10, 255,
    ]));
    expect(stats.opaque).toBe(2);
    expect(stats.nonBlack).toBe(3);
    expect(stats.colored).toBe(2);
    expect(stats.avgRGB).toBeCloseTo(45, 5);
  });

  it("colored requires maxv > 20 and channel spread > 30", () => {
    const stats = rgbaStats(new Uint8Array([
      30, 0, 0, 255,
      25, 0, 0, 255,
      100, 80, 0, 255,
    ]));
    expect(stats.colored).toBe(1);
  });
});

describe("renderRustConst", () => {
  it("emits header, dims and grouped byte lines", () => {
    const rgba = Uint8Array.from({ length: 26 }, (_, i) => i);
    const out = renderRustConst("WHALE", 3, 2, rgba, "dir\\whale.png");
    const lines = out.split("\n");
    expect(lines[0]).toContain("Auto-generated from whale.png (3x2)");
    expect(lines[0]).toContain("tools/png2rgba.mjs");
    expect(lines[2]).toBe("const WHALE_W: u32 = 3;");
    expect(lines[3]).toBe("const WHALE_H: u32 = 2;");
    expect(lines[4]).toBe("const WHALE: &[u8] = &[");
    expect(lines.slice(5, -2).join("\n").split("\n").every((l) => l.startsWith("  ") && l.endsWith(","))).toBe(true);
    expect(lines.at(-2)).toBe("];");
    expect(out.endsWith("\n")).toBe(true);
    const nums = out.match(/\d+/g).map(Number).slice(-26);
    expect(nums).toEqual(Array.from(rgba));
  });
});

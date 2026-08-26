import zlib from "node:zlib";
import { describe, expect, it } from "vitest";
import {
  SIZES,
  chunk,
  crc32,
  encodeIco,
  encodePng,
  extractWhale,
  scaleNearest,
} from "../src-tauri/tools/build_icons.mjs";
import { decodePngRgba } from "../src-tauri/tools/png2rgba.mjs";

const SIG = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);

describe("crc32", () => {
  it("matches standard check vectors", () => {
    expect(crc32(Buffer.alloc(0))).toBe(0);
    expect(crc32(Buffer.from("123456789", "ascii"))).toBe(0xcbf43926);
    expect(crc32(Buffer.from("The quick brown fox jumps over the lazy dog", "ascii"))).toBe(0x414fa339);
    expect(crc32(Buffer.from("IEND", "ascii"))).toBe(0xae426082);
  });

  it("returns unsigned 32-bit values", () => {
    for (let i = 0; i < 200; i++) {
      const v = crc32(Buffer.from([i, i ^ 0xff, i + 1]));
      expect(v).toBeGreaterThanOrEqual(0);
      expect(v).toBeLessThanOrEqual(0xffffffff);
    }
  });
});

describe("chunk", () => {
  it("writes length, type, data and CRC of type+data", () => {
    const c = chunk("IHDR", Buffer.from([1, 2, 3]));
    expect(c.length).toBe(12 + 3);
    expect(c.readUInt32BE(0)).toBe(3);
    expect(c.subarray(4, 8).toString("ascii")).toBe("IHDR");
    expect(Array.from(c.subarray(8, 11))).toEqual([1, 2, 3]);
    const expectedCrc = crc32(Buffer.concat([Buffer.from("IHDR", "ascii"), Buffer.from([1, 2, 3])]));
    expect(c.readUInt32BE(11)).toBe(expectedCrc);
  });

  it("produces the canonical IEND chunk", () => {
    const c = chunk("IEND", Buffer.alloc(0));
    expect(Array.from(c)).toEqual([0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130]);
  });
});

describe("encodePng", () => {
  it("starts with signature and declares RGBA 8-bit in IHDR", () => {
    const png = encodePng(new Uint8Array(16), 2, 2);
    expect(png.subarray(0, 8).equals(SIG)).toBe(true);
    expect(png.readUInt32BE(16)).toBe(2);
    expect(png.readUInt32BE(20)).toBe(2);
    expect(png[24]).toBe(8);
    expect(png[25]).toBe(6);
  });

  it("inflated IDAT is scanlines with zero filter bytes", () => {
    const w = 3, h = 2;
    const rgba = new Uint8Array(w * h * 4);
    for (let i = 0; i < rgba.length; i++) rgba[i] = (i * 13) & 0xff;
    const png = encodePng(rgba, w, h);
    let p = 8;
    let idat = [];
    while (p < png.length) {
      const len = png.readUInt32BE(p);
      const type = png.subarray(p + 4, p + 8).toString("ascii");
      if (type === "IDAT") idat.push(png.subarray(p + 8, p + 8 + len));
      p += 12 + len;
    }
    const raw = zlib.inflateSync(Buffer.concat(idat));
    expect(raw.length).toBe(h * (w * 4 + 1));
    for (let y = 0; y < h; y++) expect(raw[y * (w * 4 + 1)]).toBe(0);
    for (let y = 0; y < h; y++) {
      expect(Buffer.from(raw.subarray(y * (w * 4 + 1) + 1, (y + 1) * (w * 4 + 1))).equals(Buffer.from(rgba.subarray(y * w * 4, (y + 1) * w * 4)))).toBe(true);
    }
  });

  it("round-trips through the independent decoder", () => {
    const w = 4, h = 5;
    const rgba = new Uint8Array(w * h * 4);
    for (let i = 0; i < rgba.length; i++) rgba[i] = (i * 91 + 7) & 0xff;
    const { ihdr, rgba: decoded } = decodePngRgba(encodePng(rgba, w, h));
    expect({ w: ihdr.w, h: ihdr.h }).toEqual({ w, h });
    expect(Buffer.from(decoded).equals(Buffer.from(rgba))).toBe(true);
  });
});

describe("scaleNearest", () => {
  const px = (r, g, b, a = 255) => [r, g, b, a];

  it("is identity for same dimensions", () => {
    const src = Uint8Array.from([1, 2, 3, 4, 5, 6, 7, 8]);
    expect(Array.from(scaleNearest(src, 2, 1, 2, 1))).toEqual([1, 2, 3, 4, 5, 6, 7, 8]);
  });

  it("replicates pixels on integer upscale", () => {
    const src = Uint8Array.from(px(9, 8, 7));
    expect(Array.from(scaleNearest(src, 1, 1, 2, 2))).toEqual([...px(9, 8, 7), ...px(9, 8, 7), ...px(9, 8, 7), ...px(9, 8, 7)]);
  });

  it("maps blocks by floor(px * sw / dw)", () => {
    const src = Uint8Array.from([
      ...px(1, 0, 0), ...px(2, 0, 0),
      ...px(3, 0, 0), ...px(4, 0, 0),
    ]);
    expect(Array.from(scaleNearest(src, 2, 2, 4, 4)).filter((_, i) => i % 4 === 0)).toEqual([
      1, 1, 2, 2,
      1, 1, 2, 2,
      3, 3, 4, 4,
      3, 3, 4, 4,
    ]);
  });

  it("top-left samples on downscale and clamps at borders", () => {
    const src = Uint8Array.from([
      ...px(10, 0, 0), ...px(20, 0, 0), ...px(30, 0, 0), ...px(40, 0, 0),
      ...px(50, 0, 0), ...px(60, 0, 0), ...px(70, 0, 0), ...px(80, 0, 0),
      ...px(90, 0, 0), ...px(100, 0, 0), ...px(110, 0, 0), ...px(120, 0, 0),
      ...px(130, 0, 0), ...px(140, 0, 0), ...px(150, 0, 0), ...px(160, 0, 0),
    ]);
    expect(Array.from(scaleNearest(src, 4, 4, 2, 2)).filter((_, i) => i % 4 === 0)).toEqual([10, 30, 90, 110]);
  });
});

describe("encodeIco", () => {
  const fakePng = (seed) => Buffer.from([0x89, 0x50, seed, seed + 1]);

  it("emits header with reserved=0 type=1 and entry count", () => {
    const ico = encodeIco([
      { size: 16, data: fakePng(1) },
      { size: 32, data: fakePng(2) },
    ]);
    expect(ico.readUInt16LE(0)).toBe(0);
    expect(ico.readUInt16LE(2)).toBe(1);
    expect(ico.readUInt16LE(4)).toBe(2);
    expect(ico.length).toBe(6 + 2 * 16 + 4 + 4);
  });

  it("stores sizes below 256 as bytes and clamps 256 to 0", () => {
    const ico = encodeIco([
      { size: 16, data: fakePng(1) },
      { size: 256, data: fakePng(2) },
    ]);
    expect(ico[6]).toBe(16);
    expect(ico[7]).toBe(16);
    expect(ico[6 + 16]).toBe(0);
    expect(ico[7 + 16]).toBe(0);
  });

  it("sets planes=1 bitcount=32 and sequential offsets", () => {
    const d1 = fakePng(1), d2 = Buffer.alloc(10, 9);
    const ico = encodeIco([{ size: 24, data: d1 }, { size: 48, data: d2 }]);
    expect(ico.readUInt16LE(6 + 4)).toBe(1);
    expect(ico.readUInt16LE(6 + 6)).toBe(32);
    expect(ico.readUInt32LE(6 + 8)).toBe(d1.length);
    expect(ico.readUInt32LE(6 + 12)).toBe(6 + 2 * 16);
    expect(ico.readUInt32LE(6 + 16 + 8)).toBe(d2.length);
    expect(ico.readUInt32LE(6 + 16 + 12)).toBe(6 + 2 * 16 + d1.length);
    expect(ico.subarray(6 + 2 * 16, 6 + 2 * 16 + d1.length).equals(d1)).toBe(true);
    expect(ico.subarray(6 + 2 * 16 + d1.length).equals(d2)).toBe(true);
  });
});

describe("extractWhale", () => {
  const rustSrc = (w, h, nums) =>
    `const WHALE_ICON_W: u32 = ${w};\nconst WHALE_ICON_H: u32 = ${h};\nstatic WHALE_ICON: &[u8] = &[${nums.join(",")}];`;

  it("parses dims and byte array from rust source", () => {
    const { w, h, rgba } = extractWhale(rustSrc(1, 2, [1, 2, 3, 4, 5, 6, 7, 8]));
    expect(w).toBe(1);
    expect(h).toBe(2);
    expect(Array.from(rgba)).toEqual([1, 2, 3, 4, 5, 6, 7, 8]);
  });

  it("rejects length mismatch", () => {
    expect(() => extractWhale(rustSrc(2, 2, [1, 2, 3, 4]))).toThrowError(/rgba len mismatch: 4 vs 16/);
  });
});

describe("SIZES", () => {
  it("covers the conventional icon set", () => {
    expect(SIZES).toEqual([16, 24, 32, 48, 64, 128, 256]);
  });
});

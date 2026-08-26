import zlib from "node:zlib";
import { describe, expect, it } from "vitest";
import { inflateIdat, parsePng } from "../src-tauri/tools/pngprobe.mjs";
import { chunk, encodePng } from "../src-tauri/tools/build_icons.mjs";

const SIG = Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]);

describe("parsePng (pngprobe)", () => {
  it("walks chunks of synthetic png and reports IHDR fields", () => {
    const png = encodePng(new Uint8Array(2 * 2 * 4).fill(1), 2, 2);
    const { ihdr, idat } = parsePng(png);
    expect(ihdr).toEqual({ w: 2, h: 2, bit: 8, ct: 6 });
    expect(idat.length).toBeGreaterThan(0);
    expect(png.subarray(0, 8).equals(SIG)).toBe(true);
  });

  it("concatenates multiple IDAT chunks", () => {
    const ihdrData = Buffer.alloc(13);
    ihdrData.writeUInt32BE(1, 0);
    ihdrData.writeUInt32BE(1, 4);
    ihdrData[8] = 8;
    ihdrData[9] = 6;
    const png = Buffer.concat([
      SIG,
      chunk("IHDR", ihdrData),
      chunk("IDAT", Buffer.from([1, 2])),
      chunk("IDAT", Buffer.from([3])),
      chunk("IEND", Buffer.alloc(0)),
    ]);
    const { idat } = parsePng(png);
    expect(Buffer.concat(idat)).toEqual(Buffer.from([1, 2, 3]));
  });

  it("returns null ihdr when signature is followed by IEND only", () => {
    const { ihdr } = parsePng(Buffer.concat([SIG, chunk("IEND", Buffer.alloc(0))]));
    expect(ihdr).toBeNull();
  });

  it("parses the real bundle icon as 256x256 RGBA8 with non-empty IDAT", async () => {
    const { readFileSync } = await import("node:fs");
    const png = readFileSync(new URL("../src-tauri/icons/icon.png", import.meta.url));
    const { ihdr, idat } = parsePng(png);
    expect(ihdr).toEqual({ w: 256, h: 256, bit: 8, ct: 6 });
    expect(idat.length).toBeGreaterThan(0);
  });
});

describe("inflateIdat", () => {
  it("inflates deflated payload round-trip style", () => {
    const payload = zlib.deflateSync(Buffer.alloc(64 * 4 + 64, 7));
    const raw = inflateIdat([payload]);
    expect(raw.length).toBe(64 * 5);
    expect(raw[0]).toBe(7);
  });

  it("throws combined error on garbage input", () => {
    expect(() => inflateIdat([Buffer.from([1, 2, 3, 4])])).toThrowError(/inflate failed/);
  });
});

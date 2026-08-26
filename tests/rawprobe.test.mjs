import { describe, expect, it } from "vitest";
import { analyzeRaw } from "../src-tauri/tools/rawprobe.mjs";

const px = (r, g, b, a) => [r, g, b, a];

describe("analyzeRaw", () => {
  it("counts alpha > 10 as opaque and tracks bbox of visible pixels", () => {
    const buf = Uint8Array.from([
      ...px(0, 0, 0, 10),
      ...px(255, 0, 0, 255),
      ...px(0, 0, 0, 11),
      ...px(0, 0, 0, 0),
    ]);
    const { opaque, bbox, avgRGB } = analyzeRaw(buf, 2);
    expect(opaque).toBe(2);
    expect(bbox).toEqual([0, 1, 0, 1]);
    expect(avgRGB).toEqual([128, 0, 0]);
  });

  it("nonBlack requires a channel strictly above 40", () => {
    const buf = Uint8Array.from([
      ...px(40, 40, 40, 255),
      ...px(41, 0, 0, 255),
      ...px(0, 41, 0, 255),
      ...px(0, 0, 41, 255),
      ...px(39, 39, 39, 255),
    ]);
    const { opaque, nonBlack } = analyzeRaw(buf, 5, 1);
    expect(opaque).toBe(5);
    expect(nonBlack).toBe(3);
  });

  it("colored requires |r-g| > 30 or |g-b| > 30", () => {
    const buf = Uint8Array.from([
      ...px(100, 70, 100, 255),
      ...px(100, 69, 100, 255),
      ...px(100, 100, 131, 255),
      ...px(100, 100, 130, 255),
      ...px(100, 60, 90, 255),
    ]);
    const { colored } = analyzeRaw(buf, 5, 1);
    expect(colored).toBe(3);
  });

  it("returns null average and empty bbox for fully transparent input", () => {
    const { opaque, nonBlack, colored, avgRGB, bbox } = analyzeRaw(new Uint8Array(16 * 4), 4);
    expect(opaque).toBe(0);
    expect(nonBlack).toBe(0);
    expect(colored).toBe(0);
    expect(avgRGB).toBeNull();
    expect(bbox).toEqual([4, -1, 4, -1]);
  });

  it("averages per-channel with rounding", () => {
    const buf = Uint8Array.from([...px(10, 20, 30, 255), ...px(11, 21, 31, 255)]);
    expect(analyzeRaw(buf, 2, 1).avgRGB).toEqual([11, 21, 31]);
    const odd = Uint8Array.from([...px(10, 0, 0, 255), ...px(11, 0, 0, 255)]);
    expect(analyzeRaw(odd, 2, 1).avgRGB).toEqual([11, 0, 0]);
  });
});

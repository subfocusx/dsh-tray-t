import { describe, expect, it } from "vitest";
import { analyzeRgba, classifyColor } from "../src-tauri/tools/colorcat.mjs";

const rgbaOf = (pixels) => Uint8Array.from(pixels.flatMap(([r, g, b, a = 255]) => [r, g, b, a]));

describe("classifyColor", () => {
  it("classifies black when max < 35 (strict)", () => {
    expect(classifyColor(34, 34, 34)).toBe("black");
    expect(classifyColor(0, 0, 0)).toBe("black");
  });

  it("max == 35 falls through to saturated/gray", () => {
    expect(classifyColor(35, 35, 35)).toBe("gray");
    expect(classifyColor(35, 0, 0)).toBe("saturated");
  });

  it("classifies white when min > 215 (strict)", () => {
    expect(classifyColor(255, 255, 255)).toBe("white");
    expect(classifyColor(216, 230, 240)).toBe("white");
    expect(classifyColor(215, 215, 215)).not.toBe("white");
  });

  it("classifies blue only above thresholds b>r+10, b>g+5, b>100", () => {
    expect(classifyColor(100, 90, 150)).toBe("blue");
    expect(classifyColor(100, 90, 100)).toBe("gray");
    expect(classifyColor(140, 130, 150)).toBe("gray");
    expect(classifyColor(60, 50, 110)).toBe("blue");
  });

  it("classifies red/amber for warm bright pixels with low blue", () => {
    expect(classifyColor(200, 150, 80)).toBe("red/amber");
    expect(classifyColor(200, 99, 80)).toBe("saturated");
    expect(classifyColor(200, 150, 90)).toBe("saturated");
  });

  it("blue wins over saturated by precedence", () => {
    expect(classifyColor(0, 0, 255)).toBe("blue");
  });

  it("classifies saturated vs gray by channel spread > 20", () => {
    expect(classifyColor(200, 200, 100)).toBe("saturated");
    expect(classifyColor(128, 128, 128)).toBe("gray");
  });
});

describe("analyzeRgba", () => {
  it("ignores fully transparent pixels everywhere", () => {
    const { cats, samples, bbox } = analyzeRgba(new Uint8Array(4 * 4), 2);
    expect(cats).toEqual({});
    expect(samples).toEqual([]);
    expect(bbox).toEqual([9999, 9999, -1, -1]);
  });

  it("counts categories and computes bbox over opaque pixels only", () => {
    const { cats, bbox } = analyzeRgba(rgbaOf([
      [0, 0, 0, 0],
      [128, 128, 128],
      [128, 128, 128],
      [0, 0, 0, 0],
      [34, 34, 34],
      [255, 255, 255],
    ]), 3);
    expect(cats).toEqual({ gray: 2, black: 1, white: 1 });
    expect(bbox).toEqual([1, 0, 2, 1]);
  });

  it("collects at most 14 samples and never samples white", () => {
    const pixels = [];
    for (let i = 0; i < 20; i++) pixels.push([10 + i, 20, 30]);
    pixels.splice(2, 0, [250, 250, 250]);
    const { samples } = analyzeRgba(rgbaOf(pixels), pixels.length);
    expect(samples.length).toBe(14);
    expect(samples.every((s) => !s.startsWith("white"))).toBe(true);
    expect(samples[0]).toBe("black:10,20,30");
    expect(samples[1]).toBe("black:11,20,30");
  });

  it("maps pixel index to x,y using the width argument", () => {
    const { bbox } = analyzeRgba(rgbaOf([
      [0, 0, 0, 0], [0, 0, 0, 0],
      [0, 0, 0, 0], [50, 50, 50],
    ]), 2);
    expect(bbox).toEqual([1, 1, 1, 1]);
  });
});

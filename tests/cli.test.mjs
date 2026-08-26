import { execFile } from "node:child_process";
import { cp, mkdir, mkdtemp, readFile, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";
import { decodePngRgba } from "../src-tauri/tools/png2rgba.mjs";
import { extractWhale, scaleNearest } from "../src-tauri/tools/build_icons.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const tool = (name) => path.join(root, "src-tauri", "tools", name);

function run(args, opts = {}) {
  return new Promise((resolve, reject) => {
    execFile(process.execPath, args, opts, (err, stdout, stderr) => {
      if (err) reject(Object.assign(err, { stdout, stderr }));
      else resolve({ stdout, stderr });
    });
  });
}

describe("tools CLI smoke", () => {
  it("importing a tool module does not execute its CLI main", async () => {
    const mod = await import("../src-tauri/tools/colorcat.mjs");
    expect(typeof mod.analyzeRgba).toBe("function");
  });

  it("colorcat reports whale categories and bbox", async () => {
    const { stdout } = await run([tool("colorcat.mjs"), path.join(root, "src-tauri/src/whale_icon.rs"), "32"]);
    expect(stdout).toContain('categories: {"white":740,"blue":72,"gray":42,"black":137,"saturated":9}');
    expect(stdout).toContain("bbox: 0,0,31,31");
  });

  it("pngprobe reports dims, bit depth and DONE", async () => {
    const { stdout } = await run([tool("pngprobe.mjs"), path.join(root, "src-tauri/icons/icon.png")]);
    expect(stdout).toContain("size 256x256");
    expect(stdout).toContain("biteDepth 8");
    expect(stdout).toContain("colorType 6");
    expect(stdout.trim().endsWith("DONE")).toBe(true);
  });

  it("png2rgba writes rust source matching the renderer", async () => {
    const dir = await mkdtemp(path.join(tmpdir(), "dsh-png2rgba-"));
    const outRs = path.join(dir, "out.rs");
    const src = path.join(root, "src-tauri/icons/icon.png");
    const { stdout } = await run([tool("png2rgba.mjs"), src, outRs, "WHALE_TEST"], { cwd: root });
    const txt = await readFile(outRs, "utf8");
    const { ihdr, rgba } = decodePngRgba(await readFile(src));
    const nums = txt.match(/\d+/g).map(Number);
    expect(stdout).toContain(`decoded ${ihdr.w}x${ihdr.h} rgba=${rgba.length}`);
    expect(nums.slice(-4)).toEqual(Array.from(rgba.subarray(rgba.length - 4)));
    expect(txt).toContain(`const WHALE_TEST_W: u32 = ${ihdr.w};`);
    expect(txt).toContain(`const WHALE_TEST: &[u8] = &[`);
    expect(txt.endsWith("];\n")).toBe(true);
  });

  it("rawprobe prints stats line and avgRGB", async () => {
    const dir = await mkdtemp(path.join(tmpdir(), "dsh-rawprobe-"));
    const raw = path.join(dir, "icon.raw");
    await writeFile(raw, Uint8Array.from([
      255, 0, 0, 255,
      0, 0, 0, 11,
      0, 0, 0, 10,
      0, 0, 0, 0,
    ]));
    const { stdout } = await run([tool("rawprobe.mjs"), raw, "2"]);
    expect(stdout).toContain("size 2x2 opaque 2 nonBlack 1 colored 1 bbox 0..1 x 0..0");
    expect(stdout).toContain("avgRGB 128 0 0");
  });

  it("build_icons regenerates icon set in an isolated directory", async () => {
    const dir = await mkdtemp(path.join(tmpdir(), "dsh-icons-"));
    await mkdir(path.join(dir, "src"), { recursive: true });
    await mkdir(path.join(dir, "icons"), { recursive: true });
    await cp(path.join(root, "src-tauri/src/whale_icon.rs"), path.join(dir, "src/whale_icon.rs"));
    const { stdout } = await run([tool("build_icons.mjs")], { cwd: dir });
    expect(stdout).toContain("whale 32x32 rgba=4096");
    expect(stdout).toContain("sizes=16/24/32/48/64/128/256");

    const whale = extractWhale(await readFile(path.join(dir, "src/whale_icon.rs"), "utf8"));
    const iconPng = await readFile(path.join(dir, "icons/icon.png"));
    const { ihdr, rgba } = decodePngRgba(iconPng);
    expect({ w: ihdr.w, h: ihdr.h }).toEqual({ w: 256, h: 256 });
    expect(Buffer.from(rgba).equals(Buffer.from(scaleNearest(whale.rgba, whale.w, whale.h, 256, 256)))).toBe(true);

    const ico = await readFile(path.join(dir, "icons/icon.ico"));
    expect(ico.readUInt16LE(0)).toBe(0);
    expect(ico.readUInt16LE(2)).toBe(1);
    expect(ico.readUInt16LE(4)).toBe(7);
    expect(ico[6]).toBe(16);
    for (let i = 0; i < 7; i++) {
      const off = ico.readUInt32LE(6 + i * 16 + 12);
      expect(ico.subarray(off, off + 8).equals(iconPng.subarray(0, 8))).toBe(true);
    }
  });
});

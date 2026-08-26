import { cp, mkdir, mkdtemp, readFile, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { afterEach, describe, expect, it, vi } from "vitest";
import { main as colorcatMain } from "../src-tauri/tools/colorcat.mjs";
import { main as rawprobeMain } from "../src-tauri/tools/rawprobe.mjs";
import { main as pngprobeMain } from "../src-tauri/tools/pngprobe.mjs";
import { main as png2rgbaMain } from "../src-tauri/tools/png2rgba.mjs";
import { main as buildIconsMain } from "../src-tauri/tools/build_icons.mjs";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const whaleRs = path.join(root, "src-tauri", "src", "whale_icon.rs");
const iconPng = path.join(root, "src-tauri", "icons", "icon.png");

let logs = [];
const savedArgv = process.argv;
const savedCwd = process.cwd();

afterEach(() => {
  process.argv = savedArgv;
  vi.restoreAllMocks();
  if (process.cwd() !== savedCwd) process.chdir(savedCwd);
});

function runTool(fn, args) {
  logs = [];
  const spy = vi.spyOn(console, "log").mockImplementation((...a) => logs.push(a.join(" ")));
  process.argv = [savedArgv[0], "tool.mjs", ...args];
  fn();
  return spy;
}

describe("in-process tool mains", () => {
  it("colorcat.main prints whale categories", () => {
    const spy = runTool(colorcatMain, [whaleRs, "32"]);
    expect(logs[0]).toBe('categories: {"white":740,"blue":72,"gray":42,"black":137,"saturated":9}');
    expect(logs[1]).toBe("bbox: 0,0,31,31");
    expect(spy).toHaveBeenCalledTimes(3);
  });

  it("rawprobe.main prints stats for a crafted raw file", async () => {
    const dir = await mkdtemp(path.join(tmpdir(), "dsh-main-"));
    const raw = path.join(dir, "icon.raw");
    await writeFile(raw, Uint8Array.from([
      255, 0, 0, 255,
      0, 0, 0, 11,
      0, 0, 0, 10,
      0, 0, 0, 0,
    ]));
    runTool(rawprobeMain, [raw, "2"]);
    expect(logs[0]).toContain("size 2x2 opaque 2 nonBlack 1 colored 1 bbox 0..1 x 0..0");
    expect(logs[1]).toBe("avgRGB 128 0 0");
  });

  it("png2rgba.main writes a rust file and reports decode stats", async () => {
    const dir = await mkdtemp(path.join(tmpdir(), "dsh-main-"));
    const outRs = path.join(dir, "out.rs");
    runTool(png2rgbaMain, [iconPng, outRs, "WHALE_MAIN"]);
    expect(logs[0]).toContain("decoded 256x256 rgba=262144");
    expect(logs[1]).toContain("wrote ");
    const txt = await readFile(outRs, "utf8");
    expect(txt).toContain("const WHALE_MAIN_W: u32 = 256;");
    expect(txt.endsWith("];\n")).toBe(true);
  });

  it("png2rgba.main rejects a size mismatch request", async () => {
    const dir = await mkdtemp(path.join(tmpdir(), "dsh-main-"));
    logs = [];
    vi.spyOn(console, "log").mockImplementation(() => {});
    process.argv = [savedArgv[0], "tool.mjs", iconPng, path.join(dir, "x.rs"), "N", "64"];
    expect(() => png2rgbaMain()).toThrowError(/resize not implemented/);
  });

  it("pngprobe.main reports bit depth of the bundle icon", () => {
    runTool(pngprobeMain, [iconPng]);
    expect(logs[0]).toContain("size 256x256");
    expect(logs[0]).toContain("biteDepth 8");
    expect(logs.at(-1)).toBe("DONE");
  });

  it("build_icons.main regenerates icons relative to cwd", async () => {
    const dir = await mkdtemp(path.join(tmpdir(), "dsh-main-icons-"));
    await mkdir(path.join(dir, "src"), { recursive: true });
    await mkdir(path.join(dir, "icons"), { recursive: true });
    await cp(whaleRs, path.join(dir, "src", "whale_icon.rs"));
    process.chdir(dir);
    runTool(buildIconsMain, []);
    expect(logs[0]).toBe("whale 32x32 rgba=4096");
    expect(logs[2]).toContain("(8415 B, sizes=16/24/32/48/64/128/256)");
  });
});

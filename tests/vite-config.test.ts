import { describe, expect, it } from "vitest";
import config from "../vite.config";

describe("vite.config.ts", () => {
  it("pins the fixed Tauri dev server port", () => {
    expect(config.clearScreen).toBe(false);
    expect(config.server?.port).toBe(1420);
    expect(config.server?.strictPort).toBe(true);
  });

  it("excludes src-tauri from the dev file watcher", () => {
    expect(config.server?.watch?.ignored).toContain("**/src-tauri/**");
  });

  it("builds es2021 into dist", () => {
    expect(config.build?.target).toBe("es2021");
    expect(config.build?.outDir).toBe("dist");
  });
});

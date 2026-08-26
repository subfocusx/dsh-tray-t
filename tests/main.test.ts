// @vitest-environment happy-dom
import { describe, expect, it } from "vitest";

describe("src/main.ts", () => {
  it("sets document.title to DeepTray on DOMContentLoaded", async () => {
    document.title = "";
    await import("../src/main.ts");
    window.dispatchEvent(new Event("DOMContentLoaded"));
    expect(document.title).toBe("DeepTray");
  });
});

import { defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    environment: "node",
    include: ["tests/**/*.test.{ts,mts,mjs}"],
    coverage: {
      provider: "v8",
      reporter: ["text", "json-summary"],
      include: ["src/**/*.ts", "src-tauri/tools/**/*.mjs", "*.ts"],
      exclude: ["vitest.config.ts"],
      thresholds: {
        statements: 95,
        branches: 85,
        functions: 100,
        lines: 97,
      },
    },
  },
});

import { defineConfig } from "vitest/config";

export default defineConfig({
  test: {
    projects: [
      { test: { name: "packages", environment: "node", include: ["packages/{format,api-client}/src/**/*.test.ts"] } },
      {
        test: {
          name: "ui",
          environment: "jsdom",
          include: ["{apps,packages/ui}/**/src/**/*.test.{ts,tsx}", "packages/ui/src/**/*.test.tsx"],
          setupFiles: ["./vitest.setup.ts"],
        },
      },
    ],
  },
});

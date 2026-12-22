/// <reference types="vitest/config" />
import { fileURLToPath } from "node:url";
import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

const at = (path: string) => fileURLToPath(new URL(path, import.meta.url));

// `--mode public` builds the read-only website. It swaps the data client and the list of
// workspaces, so the code for boards, missions, keys and settings never enters that bundle.
export default defineConfig(({ mode }) => {
  const variant = mode === "public" ? "public" : "private";
  return {
    base: "./",
    plugins: [react()],
    resolve: {
      alias: { "#reader": at(`./src/data/${variant}.ts`), "#workspaces": at(`./src/workspaces/${variant}.tsx`) },
    },
    build: {
      outDir: variant === "public" ? "dist-public" : "dist",
      target: "es2022",
      chunkSizeWarningLimit: 1200,
      rolldownOptions: {
        output: {
          // The worker of the map comes as `.mjs`, which many web servers do not send as JavaScript.
          assetFileNames: (file) => `assets/[name]-[hash]${file.names[0]?.endsWith(".mjs") ? ".js" : "[extname]"}`,
        },
      },
    },
    server: {
      proxy: {
        "/api": {
          target: process.env.ATLAS_URL ?? "http://127.0.0.1:8787",
          changeOrigin: true,
          // The development page has another origin, which the server would rightly refuse.
          configure: (proxy) => proxy.on("proxyReq", (r) => r.removeHeader("origin")),
        },
      },
    },
    test: { environment: "jsdom", include: ["src/**/*.test.ts?(x)"] },
  };
});

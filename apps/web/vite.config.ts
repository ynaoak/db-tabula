import react from "@vitejs/plugin-react";
import { type Plugin, defineConfig } from "vite";

/**
 * Drop onnxruntime-web's bundled `ort-wasm-*.wasm` from the build output.
 *
 * `onnxruntime-web/webgpu` (pulled in by transformers.js in the LLM worker)
 * references its ~26 MB runtime via `new URL(..., import.meta.url)`, so Vite
 * emits it as an asset. That file is never fetched: transformers.js points
 * `env.backends.onnx.wasm.wasmPaths` at the version-matched jsDelivr copy at
 * runtime. It also exceeds Cloudflare Workers' 25 MiB per-asset limit, which
 * would break the `pnpm build` deploy.
 */
function dropOrtWasm(): Plugin {
  return {
    name: "db-tabula:drop-ort-wasm",
    apply: "build",
    generateBundle(_options, bundle) {
      for (const file of Object.keys(bundle)) {
        if (/(^|\/)ort-wasm[^/]*\.wasm$/.test(file)) delete bundle[file];
      }
    },
  };
}

export default defineConfig({
  plugins: [react()],

  worker: {
    // ES modules required for WASM imports inside workers
    format: "es",
    plugins: () => [dropOrtWasm()],
  },

  optimizeDeps: {
    // wasm-pack output and transformers.js (WASM/WebGPU runtime, loaded only in the
    // LLM worker) must not be pre-bundled by Vite
    exclude: ["@db-tabula/core-wasm", "@huggingface/transformers"],
  },

  server: {
    host: "0.0.0.0",
    port: 5173,
    headers: {
      // Required for SharedArrayBuffer (not needed in Phase 1, but good practice)
      "Cross-Origin-Embedder-Policy": "require-corp",
      "Cross-Origin-Opener-Policy": "same-origin",
    },
  },

  build: {
    target: "es2022",
    rollupOptions: {
      output: {
        // Split heavy, rarely-changing dependencies into their own chunks so
        // the app shell stays small and these cache independently across
        // deploys. PixiJS (the WebGL renderer) is the largest single dep.
        manualChunks: {
          pixi: ["pixi.js"],
          monaco: ["monaco-editor"],
          react: ["react", "react-dom", "react-router-dom"],
        },
      },
    },
  },
});

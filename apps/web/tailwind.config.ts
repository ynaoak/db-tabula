import type { Config } from "tailwindcss";

// Design tokens are the source of truth in DESIGN.md (repo root). Keep these
// values in sync with that file; `pnpm design:export` prints the canonical
// Tailwind theme derived from it.
export default {
  content: ["./index.html", "./src/**/*.{ts,tsx}"],
  darkMode: "class",
  theme: {
    extend: {
      colors: {
        // Primary — "Signal Blue" (DESIGN.md `primary`). Full scale so the
        // lighter accent steps (brand-200/300/400) actually render.
        brand: {
          50: "#f0f9ff",
          100: "#e0f2fe",
          200: "#bae6fd",
          300: "#7dd3fc",
          400: "#38bdf8",
          500: "#0ea5e9",
          600: "#0284c7",
          700: "#0369a1",
          800: "#075985",
          900: "#0c4a6e",
          950: "#082f49",
        },
        // Layered near-black slate surfaces (DESIGN.md `surface-*`).
        surface: {
          base: "#030712",
          raised: "#0d1117",
          panel: "#111827",
          overlay: "#1f2937",
        },
        // Status + schema-semantic accents (DESIGN.md). Reserved for their
        // documented roles — status messaging and PK/FK/enum markers.
        success: "#34d399",
        warning: "#eab308",
        danger: "#f87171",
        pk: "#facc15",
        fk: "#60a5fa",
        enum: "#c084fc",
      },
      fontFamily: {
        mono: ["JetBrains Mono", "Fira Code", "Cascadia Code", "monospace"],
      },
    },
  },
  plugins: [],
} satisfies Config;

import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import tailwindcss from '@tailwindcss/vite';
import { resolve } from 'node:path';

// Noevia UI overhaul, Phase 1 shell (src/v2). Its own config so the legacy client build
// (vite.config.ts, `npm run build`) stays byte-for-byte what it was: no Tailwind plugin there,
// no shared chunks, and nothing from src/v2 in the shipped image until the owner signs off.
//   npm run dev:v2      -> http://localhost:5174/ui-v2.html
//   npm run build:v2    -> dist-v2/ (then `npm run preview:v2`)
//   npm run build       -> also writes ui-v2.html + v2-assets/ into dist/, so the image serves v2 at
//                          /ui-v2.html beside the unchanged legacy client (NOEVIA_SKIP_V2=1 skips it).
export default defineConfig({
  plugins: [react(), tailwindcss()],
  server: {
    port: 5174,
    proxy: {
      '/api': { target: process.env.UI_PROXY_TARGET || 'http://localhost:8021', changeOrigin: true },
    },
  },
  preview: { port: 5174 },
  // public/ belongs to the legacy build (stamped icons, manifest); v2 ships none of it.
  publicDir: false,
  build: {
    outDir: 'dist-v2',
    // Its own folder, so a v2 build written into the legacy dist/ (scripts/build.cjs) never
    // shares or replaces a legacy asset.
    assetsDir: 'v2-assets',
    rollupOptions: { input: { v2: resolve(import.meta.dirname, 'ui-v2.html') } },
  },
});

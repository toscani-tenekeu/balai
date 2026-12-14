// Builds the web interface: SolidJS compiled by vite-plugin-solid, one chunk per page.
// scripts/finish.ts then gzips the output, which build.rs embeds in the Rust binary.
import { defineConfig } from 'vite'
import solid from 'vite-plugin-solid'

export default defineConfig({
  plugins: [solid()],
  build: {
    target: 'es2022',
    outDir: 'dist',
    emptyOutDir: true,
    modulePreload: { polyfill: false },
    reportCompressedSize: false,
  },
  // `bun run dev` with Balai running on this machine (or BALAI_API=http://host:7070).
  server: {
    proxy: { '/api': { target: process.env.BALAI_API || 'http://localhost:7070', changeOrigin: false } },
  },
})

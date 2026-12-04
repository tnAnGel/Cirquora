/// <reference types="vitest/config" />
import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';
import tailwindcss from '@tailwindcss/vite';
import { fileURLToPath } from 'node:url';

// Tauri loads the built UI from disk, so relative asset paths are required.
export default defineConfig({
  base: './',
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: {
      '@': fileURLToPath(new URL('./src', import.meta.url)),
      // CSP: the original injects a nonce-less <style>; see src/lib/removeScrollShim.tsx and docs/csp.md.
      'react-remove-scroll': fileURLToPath(new URL('./src/lib/removeScrollShim.tsx', import.meta.url)),
    },
  },
  server: { port: 1420, strictPort: true },
  clearScreen: false,
  build: {
    target: 'es2022',
    sourcemap: false,
    chunkSizeWarningLimit: 800,
    // Flag SVGs stay separate files (fetched only when shown) instead of base64 in the JS bundle.
    assetsInlineLimit: (file) => (file.includes('/assets/flags/') ? false : undefined),
  },
  test: {
    environment: 'jsdom',
    globals: true,
    setupFiles: ['./src/test/setup.ts'],
    css: false,
  },
});

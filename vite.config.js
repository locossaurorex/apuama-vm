import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  // no-store: WebKit otherwise reuses cached .svelte modules across dev-server restarts,
  // so the plugin never compiles them and their virtual CSS modules fail to load
  server: {
    port: 1420,
    strictPort: true,
    headers: { 'Cache-Control': 'no-store' },
    // cargo writes thousands of files under src-tauri/target; watching them overflows
    // the inotify queue and silently drops events for the frontend sources
    watch: { ignored: ['**/src-tauri/**'] },
  },
  // vitest resolves Svelte's server build unless told these are browser components
  resolve: process.env.VITEST ? { conditions: ['browser'] } : undefined,
  build: { target: 'es2022', chunkSizeWarningLimit: 2000 },
});

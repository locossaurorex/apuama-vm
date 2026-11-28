import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';

export default defineConfig({
  plugins: [svelte()],
  clearScreen: false,
  // no-store: WebKit otherwise reuses cached .svelte modules across dev-server restarts,
  // so the plugin never compiles them and their virtual CSS modules fail to load
  server: { port: 1420, strictPort: true, headers: { 'Cache-Control': 'no-store' } },
  build: { target: 'es2022' },
});

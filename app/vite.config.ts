import react from '@vitejs/plugin-react';
import { defineConfig } from 'vitest/config';

export default defineConfig({
  plugins: [react()],
  build: { rollupOptions: { input: ['index.html', 'phone.html', 'pill.html'] } },
  // the exercises' tests are not Slave's
  test: { dir: 'src' },
  // devserve (src-tauri/src/bin/devserve.rs) stands behind /api when the page is open in a browser
  server: { port: 5190, strictPort: true, proxy: { '/api': 'http://127.0.0.1:5191' } },
  preview: { proxy: { '/api': 'http://127.0.0.1:5191' } },
});

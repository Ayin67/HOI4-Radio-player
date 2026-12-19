import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

const gateway = process.env.AERO_GATEWAY_URL || 'http://127.0.0.1:47820';

export default defineConfig({
  plugins: [react()],
  server: {
    host: '127.0.0.1',
    port: 5173,
    strictPort: false,
    proxy: {
      '/api': { target: gateway, changeOrigin: false },
    },
  },
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    target: 'es2022',
    chunkSizeWarningLimit: 1600,
    sourcemap: false,
  },
});

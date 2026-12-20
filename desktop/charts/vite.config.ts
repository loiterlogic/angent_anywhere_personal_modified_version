import path from 'node:path';
import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: {
      '@': path.resolve(__dirname, 'src'),
    },
  },
  define: {
    'process.env.NODE_ENV': JSON.stringify('production'),
    'process.env': '{}',
  },
  build: {
    outDir: '../ui/charts',
    emptyOutDir: true,
    lib: {
      entry: path.resolve(__dirname, 'src/mount.tsx'),
      name: 'AACharts',
      formats: ['iife'],
      fileName: () => 'charts.js',
      cssFileName: 'charts',
    },
  },
});

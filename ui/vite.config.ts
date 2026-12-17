import { defineConfig } from 'vitest/config'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'

export default defineConfig({
  plugins: [react(), tailwindcss()],
  // Development only. Keep the Rust service's same-origin checks in force.
  server: {
    host: '127.0.0.1',
    port: 5173,
    strictPort: true,
    cors: false,
    proxy: {
      '/api/': {
        target: 'http://127.0.0.1:8080',
        changeOrigin: true,
        bypass(req) {
          const { host, origin } = req.headers
          if (host !== '127.0.0.1:5173' || (origin && origin !== `http://${host}`)) return false
          if (origin) req.headers.origin = 'http://127.0.0.1:8080'
        },
      },
    },
  },
  build: { target: 'es2022', assetsInlineLimit: 0 },
  test: { environment: 'jsdom', setupFiles: './src/setup.ts', restoreMocks: true },
})

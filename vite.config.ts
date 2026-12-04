import { defineConfig } from 'vite';
import { resolve } from 'path';
import { readFileSync } from 'fs';

// Versión real del proyecto (única fuente): package.json. Se inyecta en
// index.html para que la UI nunca muestre un número viejo hardcodeado.
const pkg = JSON.parse(readFileSync(resolve(__dirname, 'package.json'), 'utf-8'));
const appVersion: string = pkg.version || '0.0.0';

export default defineConfig({
  clearScreen: false,
  base: "./",
  server: {
    port: 5173,
    strictPort: true,
    watch: {
      ignored: ['**/src-tauri/**'],
    },
  },
  define: {
    __APP_VERSION__: JSON.stringify(appVersion),
  },
  plugins: [
    {
      name: 'uifipill-inject-version',
      transformIndexHtml(html: string) {
        return html.replaceAll('__APP_VERSION__', appVersion);
      },
    },
  ],
  resolve: {
    alias: {
      '$': resolve(__dirname, 'src'),
    },
  },
});

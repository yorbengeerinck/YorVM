// Kopieert noVNC uit node_modules naar ui/vendor, zodat de app zonder bundler
// werkt en Dependabot noVNC gewoon via package.json up-to-date houdt.
// Draait automatisch vóór elke `tauri dev` en `tauri build`.
import { cpSync, rmSync, existsSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const app = join(dirname(fileURLToPath(import.meta.url)), '..');
const src = join(app, 'node_modules', '@novnc', 'novnc');
const dst = join(app, 'ui', 'vendor', 'novnc');

if (!existsSync(src)) {
  console.error('noVNC ontbreekt: voer eerst `npm install` (of `npm ci`) uit in app/.');
  process.exit(1);
}
rmSync(dst, { recursive: true, force: true });
for (const part of ['core', 'vendor', 'LICENSE.txt']) {
  cpSync(join(src, part), join(dst, part), { recursive: true });
}
console.log('noVNC gekopieerd naar ui/vendor/novnc');

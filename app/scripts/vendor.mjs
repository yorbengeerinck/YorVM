// Kopieert noVNC uit node_modules naar ui/vendor, zodat de app zonder bundler
// werkt en Dependabot noVNC gewoon via package.json up-to-date houdt.
// Draait automatisch vóór elke `tauri dev` en `tauri build`.
import { cpSync, rmSync, existsSync, mkdirSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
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

// Linux: yorvm-wifibridge (bridged via wifi) meebouwen als extra programma.
// Tauri verwacht het als binaries/yorvm-wifibridge-<doelplatform>.
if (process.platform === 'linux') {
  const triple = process.env.TAURI_ENV_TARGET_TRIPLE
    || execFileSync('rustc', ['-vV']).toString().match(/^host: (.+)$/m)[1];
  const root = join(app, '..');
  const args = ['build', '--release', '-p', 'yorvm-core', '--bin', 'yorvm-wifibridge'];
  if (process.env.TAURI_ENV_TARGET_TRIPLE) args.push('--target', triple);
  execFileSync('cargo', args, { cwd: root, stdio: 'inherit' });
  const built = process.env.TAURI_ENV_TARGET_TRIPLE
    ? join(root, 'target', triple, 'release', 'yorvm-wifibridge')
    : join(root, 'target', 'release', 'yorvm-wifibridge');
  const dir = join(app, 'src-tauri', 'binaries');
  mkdirSync(dir, { recursive: true });
  cpSync(built, join(dir, `yorvm-wifibridge-${triple}`));
  console.log(`yorvm-wifibridge klaar voor ${triple}`);
}

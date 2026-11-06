// Zet het versienummer van YorVM op één plek gelijk overal.
// Gebruik:  node scripts/set-version.mjs v0.1.1   (of 0.1.1)
// De release-workflow roept dit automatisch aan met de naam van de tag.
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const raw = (process.argv[2] ?? '').trim();
const version = raw.replace(/^v/, '');
// Alleen geldige semver (b.v. 1.2.3 of 1.2.3-beta.1); al het andere weigeren.
if (!/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(version)) {
  console.error(`Ongeldige versie "${raw}". Gebruik een tag zoals v0.1.1.`);
  process.exit(1);
}

const app = join(dirname(fileURLToPath(import.meta.url)), '..');
const root = join(app, '..');

function json(file) {
  const data = JSON.parse(readFileSync(file, 'utf8'));
  data.version = version;
  writeFileSync(file, JSON.stringify(data, null, 2) + '\n');
}

function cargo(file) {
  const text = readFileSync(file, 'utf8');
  // Alleen de eerste `version = "..."` (die van [package]), niet die van afhankelijkheden.
  const updated = text.replace(/^version = ".*"$/m, `version = "${version}"`);
  if (updated === text && !text.includes(`version = "${version}"`)) {
    console.error(`Geen versieregel gevonden in ${file}`);
    process.exit(1);
  }
  writeFileSync(file, updated);
}

json(join(app, 'src-tauri', 'tauri.conf.json'));
json(join(app, 'package.json'));
cargo(join(app, 'src-tauri', 'Cargo.toml'));
cargo(join(root, 'core', 'Cargo.toml'));
console.log(`Versie gezet op ${version}`);

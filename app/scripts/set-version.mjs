// Sets the version number of YorVM to the same value everywhere in one go.
// Gebruik:  node scripts/set-version.mjs v0.1.1   (of 0.1.1)
// The release workflow calls this automatically with the name of the tag.
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const raw = (process.argv[2] ?? '').trim();
const version = raw.replace(/^v/, '');
// Only valid semver (e.g. 1.2.3 or 1.2.3-beta.1); refuse anything else.
if (!/^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$/.test(version)) {
  console.error(`Invalid version "${raw}". Use a tag such as v0.1.1.`);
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
  // Only the first `version = "..."` (the one of [package]), not that of dependencies.
  const updated = text.replace(/^version = ".*"$/m, `version = "${version}"`);
  if (updated === text && !text.includes(`version = "${version}"`)) {
    console.error(`No version line found in ${file}`);
    process.exit(1);
  }
  writeFileSync(file, updated);
}

json(join(app, 'src-tauri', 'tauri.conf.json'));
json(join(app, 'package.json'));
cargo(join(app, 'src-tauri', 'Cargo.toml'));
cargo(join(root, 'core', 'Cargo.toml'));
console.log(`Versie gezet op ${version}`);

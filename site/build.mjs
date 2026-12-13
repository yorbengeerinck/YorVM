// Builds the documentation site: wraps every fragment in pages/ with the shared
// header and navigation, and fails on a broken internal link. Node only.
import assert from 'node:assert/strict';
import { cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const out = join(here, 'dist');
const repo = 'https://github.com/yorbengeerinck/YorVM';

const nav = [
  ['Start', [['index.html', 'Overview']]],
  ['Install', [['install.html', 'Windows, macOS, Linux'], ['updates.html', 'Updates']]],
  ['Guides', [
    ['first-vm.html', 'Your first VM'], ['windows-11.html', 'Windows 11'], ['linux-vm.html', 'Linux helper tools'],
    ['import.html', 'Import a VM'], ['shared-folders.html', 'Shared folders'], ['networking.html', 'Set up networking'],
    ['remote-access.html', 'Remote access'], ['troubleshooting.html', 'Troubleshooting'],
  ]],
  ['Features', [
    ['vms.html', 'Managing VMs'], ['snapshots.html', 'Snapshots'], ['disks.html', 'Import and export'],
    ['network.html', 'Networking'], ['devices.html', 'USB, PCI, sound'], ['display.html', 'Display'],
    ['integration.html', 'Working with the guest'], ['automation.html', 'Automation'],
  ]],
  ['Reference', [
    ['settings.html', 'Settings'], ['cli.html', 'Command line'], ['rest-api.html', 'REST API'],
    ['files.html', 'Files and variables'], ['security.html', 'Security'], ['building.html', 'Build from source'],
  ]],
  ['Limits', [['limits.html', 'Known limits']]],
];

// Returns the internal links that point to a missing file or anchor.
function brokenLinks(pages, assets) {
  const ids = Object.fromEntries(Object.entries(pages).map(([name, html]) =>
    [name, new Set([...html.matchAll(/\sid="([^"]+)"/g)].map((m) => m[1]))]));
  const broken = [];
  for (const [name, html] of Object.entries(pages)) {
    for (const [, url] of html.matchAll(/\s(?:href|src)="([^"]*)"/g)) {
      if (/^(https?:|mailto:)/.test(url)) continue;
      const [file, hash] = url.split('#');
      const target = file || name;
      if (!(target in pages) && !assets.includes(target)) broken.push(`${name}: ${url}`);
      else if (hash && !ids[target]?.has(hash)) broken.push(`${name}: ${url}`);
    }
  }
  return broken;
}
assert.deepEqual(
  brokenLinks({ 'a.html': '<a href="#x"></a><a href="a.html#y"></a><a href="b.html"></a><p id="y">' }, []),
  ['a.html: #x', 'a.html: b.html'],
);

const layout = (file, title, body) => `<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>${file === 'index.html' ? '' : `${title} - `}YorVM documentation</title>
<link rel="stylesheet" href="style.css">
<link rel="icon" href="icon.png">
</head>
<body>
<a class="skip" href="#content">Skip to content</a>
<header>
<a class="brand" href="index.html"><img src="icon.png" alt="" width="28" height="28"> YorVM</a>
<a class="menu" href="#menu">Menu</a>
<a href="${repo}">Source on GitHub</a>
</header>
<div class="frame">
<main id="content">
${body}</main>
<nav id="menu" aria-label="Pages">
${nav.map(([group, items]) => `<h2>${group}</h2>
<ul>
${items.map(([href, label]) => `<li><a href="${href}"${href === file ? ' aria-current="page"' : ''}>${label}</a></li>`).join('\n')}
</ul>`).join('\n')}
</nav>
</div>
</body>
</html>
`;

const pages = {};
for (const [file] of nav.flatMap(([, items]) => items)) {
  const body = readFileSync(join(here, 'pages', file), 'utf8');
  const title = body.match(/<h1[^>]*>(.*?)<\/h1>/)?.[1];
  assert(title, `${file} has no <h1>`);
  pages[file] = layout(file, title, body);
}

const broken = brokenLinks(pages, ['style.css', 'icon.png']);
if (broken.length) {
  console.error(`Broken links:\n${broken.join('\n')}`);
  process.exit(1);
}

rmSync(out, { recursive: true, force: true });
mkdirSync(out);
for (const [file, html] of Object.entries(pages)) writeFileSync(join(out, file), html);
cpSync(join(here, 'style.css'), join(out, 'style.css'));
cpSync(join(here, '..', 'app', 'src-tauri', 'icons', '128x128.png'), join(out, 'icon.png'));
console.log(`${Object.keys(pages).length} pages, internal links ok: ${out}`);

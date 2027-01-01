import { promises as fs } from 'node:fs';
import path from 'node:path';

const ALLOWED = new Set([
  'MIT', 'Apache-2.0', 'BSD-2-Clause', 'BSD-3-Clause', 'ISC', 'MPL-2.0',
  'Unlicense', '0BSD', 'CC0-1.0', 'WTFPL', 'Zlib', 'Python-2.0', 'BlueOak-1.0.0',
  'CC-BY-3.0', 'CC-BY-4.0',
]);

function allowed(license) {
  if (!license) return false;
  return license.split(/\s+(?:OR|AND)\s+/).some((part) => {
    const p = part.replace(/[()]/g, '').trim();
    return ALLOWED.has(p) || p.startsWith('BSD-') || p.startsWith('MIT') || p.startsWith('Apache-2.0');
  });
}

async function* packages(dir) {
  let entries;
  try { entries = await fs.readdir(dir, { withFileTypes: true }); } catch { return; }
  for (const entry of entries) {
    if (!entry.isDirectory()) continue;
    const full = path.join(dir, entry.name);
    if (entry.name.startsWith('@')) {
      yield* packages(full);
    } else {
      yield full;
    }
  }
}

const bad = [];
let count = 0;
for (const dir of await Array.fromAsync(packages(path.join(process.cwd(), 'node_modules')))) {
  try {
    const pkg = JSON.parse(await fs.readFile(path.join(dir, 'package.json'), 'utf8'));
    count++;
    if (!allowed(pkg.license)) bad.push(`${pkg.name}@${pkg.version}: ${pkg.license ?? 'MISSING'}`);
  } catch { /* package without manifest */ }
}
console.log(`Licence audit: ${count} packages checked, ${bad.length} outside allowlist`);
if (bad.length) {
  console.error(bad.join('\n'));
  process.exitCode = 1;
}
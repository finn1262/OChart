import { execFileSync } from 'node:child_process';
import { promises as fs } from 'node:fs';

const tracked = execFileSync('git', ['ls-files'], { encoding: 'utf8' }).trim().split(/\r?\n/);
const patterns = [
  /gh[pousr]_[A-Za-z0-9]{20,}/,
  /github_pat_[A-Za-z0-9_]{20,}/,
  /AKIA[0-9A-Z]{16}/,
  /-----BEGIN (?:RSA |EC |OPENSSH )?PRIVATE KEY-----/,
  /(?:api[_-]?key|secret|token)\s*[:=]\s*['"][A-Za-z0-9_-]{24,}['"]/i,
];
const hits = [];
for (const file of tracked) {
  if (!/\.(ts|js|mjs|cjs|json|yml|yaml|md|css|html)$/.test(file)) continue;
  let text;
  try { text = await fs.readFile(file, 'utf8'); } catch { continue; }
  for (const [i, line] of text.split(/\r?\n/).entries()) {
    if (patterns.some((p) => p.test(line))) hits.push(`${file}:${i + 1}`);
  }
}
console.log(`Secret scan: ${tracked.length} tracked files checked, ${hits.length} hits`);
if (hits.length) {
  console.error(hits.join('\n'));
  process.exitCode = 1;
}
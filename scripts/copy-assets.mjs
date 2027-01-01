import { promises as fs } from 'node:fs';
import path from 'node:path';

const root = process.cwd();
const pairs = [
  ['src/renderer/index.html', 'dist/renderer/index.html'],
  ['src/ui/theme.css', 'dist/renderer/theme.css'],
  ['src/ui/theme.css', 'dist/ui/theme.css'],
];
for (const [from, to] of pairs) {
  const dest = path.join(root, to);
  await fs.mkdir(path.dirname(dest), { recursive: true });
  await fs.copyFile(path.join(root, from), dest);
}
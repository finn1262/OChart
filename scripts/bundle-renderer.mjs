import { build } from 'esbuild';
import { promises as fs } from 'node:fs';
import path from 'node:path';

const root = process.cwd();
const outDir = path.join(root, 'dist/renderer');
await fs.mkdir(outDir, { recursive: true });

await build({
  entryPoints: [path.join(root, 'src/renderer/index.ts')],
  bundle: true,
  format: 'esm',
  platform: 'browser',
  target: 'chrome130',
  outfile: path.join(outDir, 'bundle.js'),
  loader: { '.wasm': 'file' },
  external: ['node:*', 'ws'],
  logLevel: 'info',
});

// Copy QuickJS release-sync WASM next to bundle.js (resolved by `new URL('emscripten-module.wasm', import.meta.url)`).
await fs.copyFile(
  path.join(root, 'node_modules/@jitl/quickjs-wasmfile-release-sync/dist/emscripten-module.wasm'),
  path.join(outDir, 'emscripten-module.wasm'),
);

// Copy Pyodide runtime assets required by loadPyodide({ indexURL: new URL('pyodide/', ...) }).
const pyodideDir = path.join(root, 'node_modules/pyodide');
const targetPyodide = path.join(outDir, 'pyodide');
await fs.mkdir(targetPyodide, { recursive: true });
for (const name of ['pyodide.asm.mjs', 'pyodide.asm.wasm', 'pyodide-lock.json', 'python_stdlib.zip', 'pyodide.mjs', 'pyodide.js', 'pyodide.d.ts', 'ffi.d.ts', 'package.json']) {
  try {
    await fs.copyFile(path.join(pyodideDir, name), path.join(targetPyodide, name));
  } catch { /* optional asset */ }
}
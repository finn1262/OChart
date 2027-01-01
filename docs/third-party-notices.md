# Third-party notices

O-Chart is licensed under AGPL-3.0-only ([LICENSE](../LICENSE)). Runtime and build dependencies are verified against the permissive allowlist by `npm run audit:licenses` (MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, ISC, MPL-2.0, Unlicense, 0BSD, CC0-1.0, WTFPL, Zlib, Python-2.0, BlueOak-1.0.0, CC-BY-3.0, CC-BY-4.0).

| Package | Licence | Use |
|---|---|---|
| Electron 45.8.3 | MIT | Cross-platform desktop shell and sandboxed renderer |
| quickjs-emscripten 0.32.0 | MIT | WASM sandbox for TypeScript/JavaScript and Pine subset indicator scripts |
| pyodide 314.0.8 | MPL-2.0 (unmodified separate package) | WASM sandbox for Python indicator scripts |
| electron-builder 26.18.0 | MIT | Windows/macOS/Linux installer packaging (build-time) |
| TypeScript 5.9.3 | Apache-2.0 | Strict type checking (build-time) |
| Vitest 5.1.2 | MIT | Unit and property tests (dev) |
| ESLint 10.17.0 / typescript-eslint 8.79.0 | MIT | Static analysis (dev) |

A full machine-generated dependency inventory is recorded by `npm run audit:licenses` and `package-lock.json`. Third-party runtime packages are redistributed unmodified with their own licence texts in `node_modules` and the packaged application.
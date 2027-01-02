# O-Chart Indicator & Sandboxed Script Reference

Canonical specification for the indicator plugin contract and the three sandboxed script languages. See also ADR 0005 (`docs/adr/0005-script-sandbox.md`) and `docs/PLAN.md`.

## 1. Single plugin contract

Built-ins, TypeScript/JavaScript scripts, Pine v5 subset scripts and Python scripts all implement the same contract from `src/shared/contracts.ts` and `src/shared/types.ts`:

```ts
export interface IndicatorPlugin {
  readonly id: string;
  readonly name: string;
  readonly inputs: readonly IndicatorInputDef[];
  readonly styles: readonly IndicatorStyleDef[];
  readonly pane: 'overlay' | 'pane';
  readonly description?: string;
}

export interface IndicatorExecutor {
  readonly plugin: IndicatorPlugin;
  compute(bars: readonly Bar[], inputs: IndicatorInputs): IndicatorResult;
}
```

`createIndicatorService(): IndicatorService` (`src/shared/controller.ts`) exposes:

- `compute(pluginId, bars, inputs): Promise<readonly Plot[]>` — a script error throws `Error('<message> (line N) [unsupported: X]')` so the renderer can show it.
- `registerScript(source, language, name?): Promise<{ id?: string; error?: string }>` — returns a deterministic `script-<language>-<hash>` / `pine-<hash>` / `python-<hash>` id or a structured error string.
- `listPlugins(): readonly { id, name, pane }[]`.

`inputs` carries declared input values; style overrides use the key `style.<styleKey>` (for example `{ period: 10, 'style.line': '#ff0000' }`). Bars are `{ time, open, high, low, close, volume, forming? }` with UTC epoch-ms `time`, strictly ascending unique times and finite OHLCV. Plot values are index-aligned with the input `bars` array; `null` means no value (warmup). Non-finite numbers inside scripts become `null` at the host boundary.

`Plot`: `{ id, name, kind: 'line' | 'histogram' | 'dots' | 'band', color, lineWidth?, values, values2? }`. `band` uses `values` as upper and `values2` as lower.

## 2. Built-in indicators (9)

All have editable numeric inputs and editable colour styles.

| id | Inputs (defaults) | Plots |
|---|---|---|
| `sma` | `period` (20) | SMA line |
| `ema` | `period` (20) | EMA line (SMA-seeded, alpha = 2/(period+1)) |
| `vwap` | — | Cumulative typical-price × volume / cumulative volume |
| `bollinger` | `period` (20), `stdDev` (2) | `bollinger-basis` line, `bollinger-band` band (`values` = upper, `values2` = lower, population std dev) |
| `rsi` | `period` (14) | Wilder RSI line |
| `macd` | `fast` (12), `slow` (26), `signal` (9) | `macd`, `macd-signal` lines, `macd-histogram` |
| `atr` | `period` (14) | Wilder average true range |
| `stochastic` | `kPeriod` (14), `dPeriod` (3) | `%K`, `%D` lines (flat range = 50) |
| `volume` | — | `volume-up`, `volume-down` histograms |

Computations are pure functions of the bar array, so any prefix + appended bar reproduces the same values for prior indices (incremental equals batch within 1e-9).

## 3. TypeScript / JavaScript scripts (QuickJS WASM)

Engine: `quickjs-emscripten` 0.32.0 (`getQuickJS()` / `getQuickJSSync()`, which load the shared QuickJS WASM module; this version does not export a function named `getQuickJSWASMModule`). Entry: `src/indicators/quickjs-worker.ts`; testable core: `executeScript`, `executeScriptSync`, `compileScript`, `createScriptExecutor` in `src/indicators/quickjs-core.ts`.

### Plugin API

Declare metadata once at top level using a literal object. The `defineStudy` argument expression is evaluated in a separate, bounded QuickJS runtime (500 ms CPU / 4 MiB memory / 4,096-character metadata limit, interrupt handler, no `eval`/`Function`/constructor-chain escape) so loops or oversized expressions cannot hang registration:

```js
defineStudy({
  name: 'My EMA',
  pane: 'overlay', // or 'pane'
  inputs: [{ key: 'period', label: 'Length', type: 'integer', default: 20, min: 1, max: 500 }],
  styles: [{ key: 'line', label: 'Line color', default: '#26a69a' }],
});
```

Input `type` is one of `number`, `integer`, `boolean`, `string`, `color`. Globals available inside the script:

| Name | Shape |
|---|---|
| `bars` | frozen array of frozen `{ time, open, high, low, close, volume, forming }` |
| `inputs` | frozen object of resolved input values |
| `styles` | frozen object of resolved style strings |
| `plot(name, values, style?)` | host callback; `style` is a colour string or `{ color, kind, lineWidth, values2 }`; at most 16 plots |
| `input(key, defaultValue?)` | returns `inputs[key]` or `defaultValue` |
| `defineStudy(...)` | metadata declaration (no-op at execution) |

TypeScript support (`stripTypeScript` in `src/indicators/ts-strip.ts`) erases `interface` / `type` declarations, variable/parameter/return annotations, `<T>` generic parameter lists, `as Type` casts and `!` non-null assertions, preserving line numbers. Unsupported: `class`, `enum`, `namespace`, `declare`, `abstract`, decorators, `import`, `export`.

Limits: 64,000 source characters, default 1,000 ms CPU (max 5,000 ms) enforced by QuickJS interrupt handler (50M ticks cap), default 32 MiB memory (max 128 MiB), at most 16 plots, values length <= `bars.length`. `SANDBOX_BOOTSTRAP` deletes `eval`, `Function` and `constructor` properties on built-in globals/prototypes to block the `({}).constructor.constructor` escape chain.

## 4. Pine Script v5 documented subset (original transpiler)

`src/indicators/pine/transpiler.ts` is an original implementation of a documented subset. It does **not** use TradingView source, Pine stdlib or branding. `transpilePine(source)` returns `{ ok: true, code, module }` or `{ ok: false, error: { message, line, unsupported } }`; `createPineRuntime()` implements `ScriptRuntime` and executes the emitted JavaScript in the same QuickJS sandbox.

### Supported syntax

- First non-empty line must be `//@version=5`. Exactly one `indicator(title, shorttitle?, overlay?)` declaration (`timeframe` unsupported).
- Inputs: `input.int`, `input.float`, `input.bool`, `input.string`, `input.color`, `input.source` with positional or named `defval`, `title`, `minval`, `maxval`.
- Built-in series: `open`, `high`, `low`, `close`, `volume`, `hl2`, `hlc3`, `ohlc4`, `bar_index`, `na`, `true`, `false`; history reference `[n]` for non-negative `n`.
- Assignment `=` (declare), `:=` (reassign declared series), tuple `[macd, signal, histogram] = ta.macd(...)`.
- Operators: `+ - * / % == != > >= < <= and or not`, ternary `? :` (null-propagating arithmetic and comparisons).
- Functions: `ta.sma`, `ta.ema`, `ta.rsi` (Wilder), `ta.macd`, `ta.highest`, `ta.lowest`, `ta.tr`, `ta.crossover`; `math.max`, `min`, `abs`, `sqrt`, `pow`, `round`, `floor`, `ceil`, `log`, `exp`, `sign`, `avg`; `color.*` constants (red, green, blue, orange, yellow, purple, white, gray, aqua, teal, lime, navy, maroon, black, silver).
- Statements: `if` / `else if` / `else` and `for i = start to end [by step]` (indentation-based blocks); `plot(series, title?, color?, linewidth?)`, `plotshape(series, title?, color?, style?, location?)`, `hline(price, title?, color?)`, `bgcolor(condition, title?)`. `bgcolor` emits a `Background` line plot with `1` on true bars and `null` otherwise; `plotshape` emits a `dots` plot.
- `ta.*` first arguments must be series identifiers or another hoisted `ta.*` call; lengths must be numeric literals or scalar input variables.

### Unsupported (clear structured error)

Other `//@version=` values, `strategy()`, `library()`, `study()`, multiple `indicator()` declarations, `indicator.timeframe`, `security()`, `request.*`, `alert*`, `plot.style`, any `ta.*` or `math.*` function not listed above, unknown identifiers, negative/lookahead offsets, multiline expressions, `switch`, `while`, user-defined functions, `import`/`export`, type annotations. Every error includes `{ message, line, unsupported }`.

## 5. Python scripts (Pyodide WASM)

Entry: `src/indicators/python-worker.ts`; static guard: `src/indicators/python-guard.ts`.

### Plugin API

```python
STUDY = {
    'name': 'Python EMA',
    'pane': 'overlay',  # or 'pane'
    'inputs': [{'key': 'period', 'label': 'Length', 'type': 'integer', 'default': 3, 'min': 1, 'max': 100}],
    'styles': [{'key': 'line', 'label': 'Line color', 'default': '#26a69a'}],
}

def compute(bars, inputs):
    alpha = 2.0 / (int(inputs['period']) + 1)
    prev = None
    values = []
    for bar in bars:
        prev = bar['close'] if prev is None else alpha * bar['close'] + (1 - alpha) * prev
        values.append(prev)
    ochart_plot('Python EMA', values, {'color': styles['line'], 'kind': 'line'})
```

`bars` is a Python `list[dict]`, `inputs`/`styles` are `dict`s, and `ochart_plot(name, values, style=None)` is the single host callback (same `Plot` fields as JS, at most 16 plots). If `compute` is absent, top-level statements may call `ochart_plot` directly.

### Sandbox limits

Pyodide 314.0.8 (Python 3.14, MPL-2.0, kept as an unmodified separate package with its own notices) is loaded with `jsglobals: Object.create(null)` (no `js` bridge), an `fsInit` guard that unmounts anything other than MEMFS, and a Python bootstrap (`PYTHON_SANDBOX_BOOTSTRAP`) installing a `sys.meta_path` blocker and removing forbidden modules. Static validation rejects `import`/`from` of `js`, `pyodide`, `os`, `subprocess`, `socket`, `urllib`, `http`, `sys`, `ctypes`, `importlib`, `micropip`, `pathlib`, `shutil`, `ssl`, `ftplib`, `requests`, `tempfile`, `webbrowser`, plus `open`, `__import__`, `exec`, `eval`, `compile`, `breakpoint` and direct `js.*`/`pyodide.*` access before any Python runs. Runtime stubs replace `open`, `exec`, `breakpoint` (always raise `PermissionError`), `__import__` (guards every import root against the blocked list, including obfuscated builtins lookups), and `eval`/`compile` (allowed only when the calling frame belongs to Pyodide/stdlib under `/lib/python`, denied for user script frames); `sys.meta_path` also blocks forbidden modules and user `import sys`. CPU time is bounded (default 1,000 ms, max 5,000 ms) by a SIGINT interrupt buffer (`Uint8Array` backed by `SharedArrayBuffer`; host thread writes `2` into the byte, or terminates the worker). A same-thread timer cannot interrupt a tight Python loop, so the host must drive the shared byte or terminate the worker; `executePythonScript({ interruptBuffer })` accepts a host-owned buffer. Python scripts are evaluated synchronously (no top-level `await`; `asyncio` is blocked); source limit is 64,000 characters; 16 plots maximum.

## 6. Sandbox boundary (honest statement)

QuickJS and Pyodide are **WASM capability sandboxes, not hardened OS isolation**. The worker hosting them must run in a Chromium-sandboxed Electron renderer (`sandbox: true`, `contextIsolation: true`, `nodeIntegration: false`, `webSecurity: true`, `connect-src 'self' ochart:` scoped to `ochart://renderer/` (bundled WASM assets only; `file://` and external hosts blocked), with `worker-src 'self'`. No `require`, `process`, `fetch`, `WebSocket`, `fs` or DOM globals are provided to scripts, and QuickJS prototype constructor chains are removed; the host passes only pure bar/input/style data and receives validated plot arrays. Adversarial scripts should still be considered a CPU/memory risk within the configured limits, and the host should terminate the worker if it exceeds them. Pyodide does not load third-party wheels or packages from the network; only the bundled standard library is available.

## 7. Settings editor, oscillator panes, script persistence and worker execution

- **Descriptor-driven settings** (`src/indicators/settings.ts`): `resolveIndicatorInputs(plugin, overrides)`, `normalizeIndicatorStyles(plugin, overrides)`, `resolveIndicatorConfiguration(plugin, overrides)`, `validateIndicatorInputs` and `validateIndicatorInput` resolve every declared input and style of all 24 built-ins and user scripts from defaults plus validated overrides. Styles accept both bare keys and `style.<key>` (colour styles and whole-number 1..6 line-width styles); invalid colours and out-of-range/non-finite numbers fall back to defaults. `src/indicators/picker.ts` implements the categorized picker model (search, overlay/pane metadata, favorites, recents, usage) persisted in `indicator-prefs.json` via `IndicatorPreferencesStore`; `openIndicatorManagerDialog` renders it with keyboard navigation and accessible roles. `createIndicatorSettingsEditor` / `openIndicatorSettingsDialog` (`src/ui/indicator-dialog.ts`) render a modal editor for all declared inputs and styles, and emit validated `IndicatorInputs` plus an `IndicatorStyles` map on save (with cancel/reset).
- **Separate oscillator panes** (`src/indicators/panes.ts`): `computeStudyPanes(studies, { plugins, plotsByStudy })` returns `overlayPlots` for price-rect studies plus `panes` for `pane: 'pane'` studies, each with its own `low`/`high` range, `heightFraction`, `index` (1-based) and `normalizedValues` (0 = pane bottom, 1 = pane top; `null` preserved). `studyPaneIndex`, `studyPaneKind`, `paneHeight`, `plotsForStudy` and `studyPaneRects` provide grouping and stacked rect layout. The integrator passes `overlayPlots` to `ChartController.setPlots` and draws each `panes[i]` in its own rect.
- **Structured errors** (`src/indicators/errors.ts`): `ScriptError` carries `message`, `line` and `unsupported`. `computeResult` returns `{ plots, error? }`; `compute` throws `ScriptComputeError` with `detail: ScriptError` (formatted string preserved for existing callers). Register failures include a `detail` field alongside `error`.
- **Script persistence** (`src/indicators/index.ts`): `persistScript(id)`, `deleteScript(id)`, `getScriptSource(id)`, `restoreScripts({ knownIds })` and `getPlugin(id)` are exported on the object returned by `createIndicatorService`. Scripts are saved to `scripts/<id>.<ext>` with a `scripts/index.json` manifest of deterministic `{ id, language, name, file }` entries. On startup `restoreScripts` re-registers them with their original IDs so saved `StudyInstance.pluginId` references resolve; workspaces saved before the manifest existed are recovered from `knownIds` (the saved study plugin ids). Because the preload bridge exposes only read/write, `deleteScript` removes the manifest entry (stale source files become inert) and removes the in-memory registration. Corrupt manifests are quarantined to `scripts/index.corrupt.<ts>.json` with visible warnings on both read and write paths; recoverable entries are preserved.
- **Web Worker execution** (`src/indicators/worker-runtime.ts`, `src/indicators/bootstrap.ts`): `mountIndicatorWorker()` mounts the channel-tagged worker loop when `src/renderer/index.ts` is loaded in a Web Worker (the same bundled `bundle.js` serves both renderer and worker, so CSP `worker-src 'self'` is satisfied). `bootstrapIndicatorService()` probes worker creation with `probeIndicatorWorker()` before selecting worker runtimes and awaits `restoreScripts()` so the shell only mounts after saved studies resolve. `createIndicatorWorkerRuntimes()` provides QuickJS (JS/TS and transpiled Pine) and Pyodide (Python) `ScriptRuntime` adapters backed by lazily spawned workers with runtime-tagged request correlation, 15 s timeout and crash/timeout `ScriptError` reporting. On async worker load/execution errors, the affected runtime family switches to the main-thread sandbox (`createMainThreadScriptRuntime`, `createPineRuntime`, `createPythonRuntime`), re-compiling already registered sources with the same deterministic IDs.

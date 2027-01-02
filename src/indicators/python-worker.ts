/// <reference lib="webworker" />
import { loadPyodide } from 'pyodide';
import type { PyodideInterface } from 'pyodide';
import type { PyProxy } from 'pyodide/ffi';
import type {
  Bar,
  IndicatorInputs,
  IndicatorResult,
  Plot,
  PlotKind,
  ScriptCompileError,
  ScriptModule,
} from '../shared/types.js';
import type { ScriptRuntime } from '../shared/contracts.js';
import { fnv1a, normalizeScriptMetadata } from './metadata.js';
import { PYTHON_SANDBOX_BOOTSTRAP, validatePythonSource } from './python-guard.js';
import { normalizeIndicatorStyles, resolveIndicatorInputs } from './settings.js';

export const DEFAULT_PYTHON_TIMEOUT_MS = 1_000;
export const MAX_PYTHON_TIMEOUT_MS = 5_000;
export const MAX_PYTHON_PLOTS = 16;

export interface PythonExecutionOptions {
  readonly source: string;
  readonly bars?: readonly Bar[];
  readonly inputs?: IndicatorInputs;
  readonly styles?: Readonly<Record<string, string>>;
  readonly name?: string;
  readonly cpuTimeoutMs?: number;
  /** Directory containing pyodide.asm.wasm, python_stdlib.zip and pyodide-lock.json. */
  readonly indexURL?: string;
  /** SharedArrayBuffer-backed byte; host thread writes 2 (SIGINT) to bound CPU. */
  readonly interruptBuffer?: Uint8Array;
}

const PLOT_KINDS = new Set<PlotKind>(['line', 'histogram', 'dots', 'band']);
const pyodideCache = new Map<string, Promise<PyodideInterface>>();

function defaultIndexURL(): string {
  return new URL('pyodide/', import.meta.url).href;
}

/** Unmounts every non-MEMFS filesystem, including any host mount at '/'. */
export function enforceMemFsOnly(FS: unknown): void {
  const fs = FS as {
    readonly mounts: readonly { readonly type: string; readonly mountpoint: string }[];
    unmount(mountpoint: string): void;
  };
  for (const mount of [...fs.mounts]) {
    if (mount.type !== 'MEMFS') fs.unmount(mount.mountpoint);
  }
}

/** MEMFS-only Pyodide with empty jsglobals, no host filesystem mounts and import guards. */
export function loadSandboxPyodide(indexURL = defaultIndexURL()): Promise<PyodideInterface> {
  const existing = pyodideCache.get(indexURL);
  if (existing) return existing;
  const promise = loadPyodide({
    indexURL,
    jsglobals: Object.create(null),
    stdout: () => undefined,
    stderr: () => undefined,
    fsInit: async (FS) => {
      enforceMemFsOnly(FS);
    },
  }).then((pyodide) => {
    pyodide.runPython(PYTHON_SANDBOX_BOOTSTRAP);
    return pyodide;
  });
  pyodideCache.set(indexURL, promise);
  promise.catch(() => pyodideCache.delete(indexURL));
  return promise;
}

function pythonError(error: unknown): { message: string; line?: number } {
  const text = error instanceof Error ? error.message : String(error);
  // Use the deepest user-script frame so wrapper call sites do not mask the raising line.
  const lineMatches = [...text.matchAll(/File "user\.py", line (\d+)/g)];
  const lineMatch = lineMatches[lineMatches.length - 1];
  const meaningful = text.split('\n').filter((line) => line.trim().length > 0 && !line.startsWith('Traceback') && !line.startsWith('  File') && !line.startsWith('    '));
  const last = meaningful[meaningful.length - 1] ?? 'Python script failed';
  return { message: last.slice(0, 400), ...(lineMatch ? { line: Number(lineMatch[1]) } : {}) };
}

/** Extract a literal `STUDY = {...}` declaration for compile-time metadata. */
function extractStudyLiteral(source: string): string | undefined {
  const match = /^[ \t]*STUDY[ \t]*=[ \t]*\{/m.exec(source);
  if (!match) return undefined;
  let i = match.index + match[0].length - 1;
  let depth = 0;
  let quote: string | null = null;
  while (i < source.length) {
    const ch = source[i] as string;
    if (quote !== null) {
      if (ch === '\\') {
        i += 2;
        continue;
      }
      if (ch === quote) quote = null;
    } else if (ch === "'" || ch === '"') {
      quote = ch;
    } else if (ch === '{' || ch === '(' || ch === '[') depth++;
    else if (ch === '}' || ch === ')' || ch === ']') {
      depth--;
      if (depth === 0) return source.slice(match.index + match[0].length - 1, i + 1);
    }
    i++;
  }
  return undefined;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

async function evaluateStudyLiteral(pyodide: PyodideInterface, literal: string): Promise<{ ok: true; value: unknown } | { ok: false; error: ScriptCompileError }> {
  pyodide.globals.set('__ochart_study_src', literal);
  try {
    const raw: unknown = pyodide.runPython('__import__("json").dumps(__import__("ast").literal_eval(__ochart_study_src))');
    if (typeof raw !== 'string') return { ok: false, error: { message: 'Invalid STUDY metadata', line: 1, unsupported: 'STUDY' } };
    return { ok: true, value: JSON.parse(raw) as unknown };
  } catch (failure) {
    return { ok: false, error: { message: `Invalid STUDY metadata: ${pythonError(failure).message}`, line: 1, unsupported: 'STUDY' } };
  } finally {
    pyodide.globals.delete('__ochart_study_src');
  }
}

export async function compilePythonScript(
  source: string,
  name?: string,
  indexURL?: string,
): Promise<{ module?: ScriptModule; error?: ScriptCompileError }> {
  const guard = validatePythonSource(source);
  if (!guard.ok) return guard.error ? { error: guard.error } : {};
  let meta: unknown = {};
  const literal = extractStudyLiteral(source);
  if (literal !== undefined) {
    const pyodide = await loadSandboxPyodide(indexURL);
    const evaluated = await evaluateStudyLiteral(pyodide, literal);
    if (!evaluated.ok) return { error: evaluated.error };
    meta = evaluated.value;
  }
  const moduleName = name ?? (isRecord(meta) && typeof meta['name'] === 'string' ? meta['name'] : 'Python Script');
  return {
    module: normalizeScriptMetadata(meta, {
      name: moduleName,
      language: 'python',
      id: `python-${fnv1a(`python\u0000${moduleName}\u0000${source}`)}`,
    }),
  };
}

function toArray(value: unknown): unknown[] | undefined {
  if (Array.isArray(value)) return value;
  if (typeof value === 'object' && value !== null && Symbol.iterator in value) {
    try {
      return Array.from(value as Iterable<unknown>);
    } catch {
      return undefined;
    }
  }
  return undefined;
}

function convertPlot(nameHandle: unknown, valuesHandle: unknown, styleHandle: unknown, expectedLength: number, index: number): Plot | string {
  if (typeof nameHandle !== 'string' || nameHandle.length === 0 || nameHandle.length > 64) {
    return 'ochart_plot(name, values, style?) expects a string name';
  }
  const rawValues = toArray(valuesHandle);
  if (rawValues === undefined) {
    return `ochart_plot '${nameHandle}' values must be a list`;
  }
  if (rawValues.length > expectedLength) {
    return `ochart_plot '${nameHandle}' values exceed bars length ${expectedLength}`;
  }
  const values: (number | null)[] = new Array<number | null>(expectedLength).fill(null);
  for (let i = 0; i < rawValues.length; i++) {
    const item: unknown = rawValues[i];
    values[i] = typeof item === 'number' && Number.isFinite(item) ? item : null;
  }
  let style: Record<string, unknown> = {};
  if (typeof styleHandle === 'string') style = { color: styleHandle };
  else if (isRecord(styleHandle)) {
    for (const key of Object.keys(styleHandle)) {
      const value: unknown = styleHandle[key];
      if (typeof value === 'number' || typeof value === 'string' || typeof value === 'boolean' || value === null) {
        style[key] = value;
      }
    }
  } else if (styleHandle !== null && styleHandle !== undefined) {
    return `ochart_plot '${nameHandle}' style must be a dict or color string`;
  }
  const rawValues2 = toArray(style['values2']);
  const kind = typeof style['kind'] === 'string' && PLOT_KINDS.has(style['kind'] as PlotKind)
    ? style['kind'] as PlotKind
    : rawValues2 !== undefined ? 'band' : 'line';
  let values2: (number | null)[] | undefined;
  if (rawValues2 !== undefined) {
    if (rawValues2.length > expectedLength) return `ochart_plot '${nameHandle}' values2 exceeds bars length`;
    values2 = new Array<number | null>(expectedLength).fill(null);
    for (let i = 0; i < rawValues2.length; i++) {
      const item: unknown = rawValues2[i];
      values2[i] = typeof item === 'number' && Number.isFinite(item) ? item : null;
    }
  } else if (kind === 'band') {
    return `ochart_plot '${nameHandle}' kind 'band' requires values2`;
  }
  const color = typeof style['color'] === 'string' && style['color'].length > 0 && style['color'].length <= 64
    ? style['color']
    : '#4f9cff';
  const lineWidth = typeof style['lineWidth'] === 'number' && Number.isFinite(style['lineWidth']) && style['lineWidth'] > 0 && style['lineWidth'] <= 20
    ? style['lineWidth']
    : 2;
  const id = `python-${index}-${nameHandle.toLowerCase().replace(/[^a-z0-9]+/g, '-')}`;
  return {
    id, name: nameHandle, kind, color, lineWidth, values,
    ...(values2 !== undefined ? { values2 } : {}),
  };
}

/** Execute one Python script in the isolated Pyodide WASM sandbox. */
export async function executePythonScript(options: PythonExecutionOptions): Promise<IndicatorResult> {
  const guard = validatePythonSource(options.source);
  if (!guard.ok) {
    const message = guard.error?.message ?? 'Blocked Python script';
    const line = guard.error?.line;
    return { plots: [], error: { message, ...(line === undefined ? {} : { line }) } };
  }
  const bars = options.bars ?? [];
  const inputs = options.inputs ?? {};
  const styles = options.styles ?? {};
  const timeoutMs = Math.min(MAX_PYTHON_TIMEOUT_MS, Math.max(10, options.cpuTimeoutMs ?? DEFAULT_PYTHON_TIMEOUT_MS));
  const plots: Plot[] = [];
  let plotError: string | undefined;

  const pyodide = await loadSandboxPyodide(options.indexURL);
  const interruptBuffer = options.interruptBuffer ?? new Uint8Array(1);
  pyodide.setInterruptBuffer(interruptBuffer);
  // A same-thread timer cannot interrupt a tight Python loop; hard CPU bounds need a
  // SharedArrayBuffer interrupt byte driven by the host thread (or worker termination).
  const timer = options.interruptBuffer === undefined
    ? setTimeout(() => {
        interruptBuffer[0] = 2; // SIGINT
      }, timeoutMs)
    : undefined;

  let data: PyProxy | undefined;
  let ns: PyProxy | undefined;
  try {
    pyodide.globals.set('ochart_plot', (name: unknown, values: unknown, style?: unknown) => {
      if (plotError !== undefined) return undefined;
      if (plots.length >= MAX_PYTHON_PLOTS) {
        plotError = `At most ${MAX_PYTHON_PLOTS} plots per script`;
        return undefined;
      }
      const plot = convertPlot(name, values, style, bars.length, plots.length);
      if (typeof plot === 'string') {
        plotError = plot;
        return undefined;
      }
      plots.push(plot);
      return undefined;
    });
    data = pyodide.toPy({ bars, inputs, styles });
    pyodide.globals.set('_ochart_data', data);
    ns = pyodide.runPython('dict(ochart_plot=ochart_plot, **_ochart_data)') as PyProxy;
    pyodide.globals.delete('_ochart_data');

    pyodide.runPython(options.source, { globals: ns, filename: 'user.py' });
    const hasCompute = pyodide.runPython('"compute" in globals() and callable(compute)', { globals: ns });
    if (hasCompute === true) {
      pyodide.runPython('compute(bars, inputs)', { globals: ns, filename: 'user.py' });
    }
    if (interruptBuffer[0] === 2) return { plots: [], error: { message: `Python execution limit exceeded (${timeoutMs} ms)` } };
    if (plotError !== undefined) return { plots: [], error: { message: plotError } };
    return { plots };
  } catch (failure) {
    const error = pythonError(failure);
    if (interruptBuffer[0] === 2) {
      return { plots: [], error: { message: `Python execution limit exceeded (${timeoutMs} ms)` } };
    }
    return { plots: [], error };
  } finally {
    if (timer !== undefined) clearTimeout(timer);
    interruptBuffer[0] = 0;
    ns?.destroy();
    data?.destroy();
    if (pyodide.globals.has('ochart_plot')) pyodide.globals.delete('ochart_plot');
    if (pyodide.globals.has('_ochart_data')) pyodide.globals.delete('_ochart_data');
  }
}

/** ScriptRuntime adapter implementing the shared plugin contract for Python scripts. */
export function createPythonRuntime(options?: { readonly indexURL?: string }): ScriptRuntime {
  const sources = new Map<string, string>();
  return {
    language: 'python',
    async compile(source, name) {
      const result = await compilePythonScript(source, name, options?.indexURL);
      if (result.error) return { error: result.error };
      if (result.module) sources.set(result.module.id, source);
      return result.module ? { module: result.module } : {};
    },
    async execute(module, bars, inputs) {
      const source = sources.get(module.id);
      if (!source) return { plots: [], error: { message: 'Python script has not been compiled' } };
      const resolved = resolveIndicatorInputs(module, inputs);
      const styles = normalizeIndicatorStyles(module, inputs);
      return executePythonScript({ source, bars, inputs: resolved, styles, ...(options?.indexURL === undefined ? {} : { indexURL: options.indexURL }) });
    },
    dispose() {
      sources.clear();
    },
  };
}

export type PythonWorkerRequest =
  | { readonly id: number; readonly type: 'compile'; readonly source: string; readonly name?: string; readonly indexURL?: string }
  | { readonly id: number; readonly type: 'execute'; readonly source: string; readonly bars: readonly Bar[]; readonly inputs: IndicatorInputs; readonly styles?: Readonly<Record<string, string>>; readonly cpuTimeoutMs?: number; readonly indexURL?: string; readonly interruptBuffer?: Uint8Array }
  | { readonly id: number; readonly type: 'dispose' };

export type PythonWorkerResponse =
  | { readonly id: number; readonly ok: true; readonly module?: ScriptModule; readonly plots?: readonly Plot[] }
  | { readonly id: number; readonly ok: false; readonly error: ScriptCompileError };

/** Web Worker entry point: handles compile/execute without any host fs/network bridge. */
export async function handlePythonMessage(request: PythonWorkerRequest): Promise<PythonWorkerResponse> {
  if (request.type === 'dispose') return { id: request.id, ok: true };
  if (request.type === 'compile') {
    const result = await compilePythonScript(request.source, request.name, request.indexURL);
    if (result.error) return { id: request.id, ok: false, error: result.error };
    return { id: request.id, ok: true, ...(result.module ? { module: result.module } : {}) };
  }
  const result = await executePythonScript({
    source: request.source,
    bars: request.bars,
    inputs: request.inputs,
    ...(request.styles === undefined ? {} : { styles: request.styles }),
    ...(request.cpuTimeoutMs === undefined ? {} : { cpuTimeoutMs: request.cpuTimeoutMs }),
    ...(request.indexURL === undefined ? {} : { indexURL: request.indexURL }),
    ...(request.interruptBuffer === undefined ? {} : { interruptBuffer: request.interruptBuffer }),
  });
  if (result.error) return { id: request.id, ok: false, error: result.error };
  return { id: request.id, ok: true, plots: result.plots };
}

const worker = globalThis as unknown as DedicatedWorkerGlobalScope;
if (typeof worker.addEventListener === 'function') {
  worker.addEventListener('message', (event: MessageEvent<PythonWorkerRequest>) => {
    const request = event.data;
    if (request && (request as { channel?: unknown }).channel !== undefined) return;
    void handlePythonMessage(request).then(
      (response) => worker.postMessage(response),
      (failure: unknown) => {
        worker.postMessage({ id: request.id, ok: false, error: { message: failure instanceof Error ? failure.message : String(failure) } } satisfies PythonWorkerResponse);
      },
    );
  });
}

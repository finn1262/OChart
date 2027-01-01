import { DefaultIntrinsics, getQuickJS, getQuickJSSync } from 'quickjs-emscripten';
import type { QuickJSContext, QuickJSHandle, QuickJSRuntime, QuickJSWASMModule } from 'quickjs-emscripten';
import type {
  Bar,
  IndicatorInputs,
  IndicatorPlugin,
  IndicatorStyleDef,
  Plot,
  PlotKind,
  ScriptCompileError,
  ScriptModule,
} from '../shared/types.js';
import type { IndicatorExecutor } from '../shared/contracts.js';
import { stripTypeScript } from './ts-strip.js';
import { fnv1a, normalizeScriptMetadata } from './metadata.js';

export const DEFAULT_CPU_TIMEOUT_MS = 1_000;
export const MAX_CPU_TIMEOUT_MS = 5_000;
export const DEFAULT_MEMORY_LIMIT_BYTES = 32 * 1024 * 1024;
export const MAX_MEMORY_LIMIT_BYTES = 128 * 1024 * 1024;
export const MAX_PLOTS = 16;
export const MAX_SCRIPT_CHARS = 64_000;
export const MAX_METADATA_CHARS = 4_096;
export const METADATA_TIMEOUT_MS = 500;

/** Removes eval/Function and prototype constructor chains that lead back to Function. */
export const SANDBOX_BOOTSTRAP = `(() => {
  delete globalThis.eval;
  delete globalThis.Function;
  const fnPrototype = Object.getPrototypeOf(function () {});
  const roots = [globalThis, Object, Array, Number, String, Boolean, Error, Map, Set, RegExp, JSON, Math, fnPrototype];
  for (const root of roots) {
    if (root && Object.getOwnPropertyDescriptor(root, 'constructor')) delete root.constructor;
  }
  const samples = [{}, [], 0, '', true, /a/, new Map(), new Set(), new Error(), function () {}];
  for (const sample of samples) {
    const proto = Object.getPrototypeOf(sample);
    if (proto && Object.getOwnPropertyDescriptor(proto, 'constructor')) delete proto.constructor;
  }
})();`;

export interface ScriptExecutionOptions {
  readonly source: string;
  readonly language: 'javascript' | 'typescript';
  readonly name?: string;
  readonly bars?: readonly Bar[];
  readonly inputs?: IndicatorInputs;
  readonly styles?: Readonly<Record<string, string>>;
  readonly cpuTimeoutMs?: number;
  readonly memoryLimitBytes?: number;
}

export interface ScriptErrorDetail {
  readonly message: string;
  readonly line?: number;
}

export interface ScriptRunResult {
  readonly plots: readonly Plot[];
  readonly error?: ScriptErrorDetail;
}

const PLOT_KINDS = new Set<PlotKind>(['line', 'histogram', 'dots', 'band']);
let cachedModule: QuickJSWASMModule | undefined;

function optionalLine(line: number | undefined): { readonly line?: number } {
  return line === undefined ? {} : { line };
}

export async function ensureQuickJSModule(): Promise<QuickJSWASMModule> {
  if (cachedModule === undefined) cachedModule = await getQuickJS();
  return cachedModule;
}

function parseError(raw: unknown, fallbackLine?: number): ScriptErrorDetail {
  if (typeof raw === 'string') return { message: raw, ...optionalLine(fallbackLine) };
  if (typeof raw !== 'object' || raw === null) return { message: 'Script execution failed', ...optionalLine(fallbackLine) };
  const obj = raw as Record<string, unknown>;
  const message = typeof obj['message'] === 'string' && obj['message'].length > 0 ? obj['message'] : 'Script execution failed';
  const stack = typeof obj['stack'] === 'string' ? obj['stack'] : '';
  const match = /user\.js:(\d+):(\d+)/.exec(stack);
  const line = typeof obj['lineNumber'] === 'number' ? obj['lineNumber'] : match ? Number(match[1]) : fallbackLine;
  if (message === 'interrupted') {
    return { message: `Script execution limit exceeded (${line ?? '?'}): infinite loop or time limit`, ...optionalLine(line) };
  }
  if (message === 'out of memory') {
    return { message: `Script memory limit exceeded (${line ?? '?'})`, ...optionalLine(line) };
  }
  return { message: `${String(obj['name'] ?? 'Error')}: ${message}`, ...optionalLine(line) };
}

function readJson(handle: QuickJSHandle, context: QuickJSContext): unknown {
  const dumped: unknown = context.dump(handle);
  return dumped;
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

/** Extract `defineStudy({...})` literal arguments without executing user code. */
function extractMetadata(source: string): { meta: unknown } | { error: ScriptCompileError } {
  const match = /\bdefineStudy\s*\(/.exec(source);
  if (match === null) return { meta: {} };
  const start = match.index + match[0].length;
  let depth = 1;
  let quote: string | null = null;
  let i = start;
  while (i < source.length && depth > 0) {
    const ch = source[i] as string;
    if (quote !== null) {
      if (ch === '\\') {
        i += 2;
        continue;
      }
      if (ch === quote) quote = null;
    } else if (ch === '"' || ch === "'" || ch === '`') {
      quote = ch;
    } else if (ch === '(' || ch === '{' || ch === '[') {
      depth++;
    } else if (ch === ')' || ch === '}' || ch === ']') {
      depth--;
    }
    i++;
  }
  if (depth !== 0) {
    return { error: { message: 'Unterminated defineStudy(...) call', line: 1, unsupported: 'defineStudy' } };
  }
  return { meta: source.slice(start, i - 1) };
}

function prepareSource(language: 'javascript' | 'typescript', source: string): { code?: string; error?: ScriptCompileError } {
  if (source.length === 0 || source.length > MAX_SCRIPT_CHARS) {
    return { error: { message: `Script source must be 1..${MAX_SCRIPT_CHARS} characters`, line: 1, unsupported: 'size-limit' } };
  }
  if (language === 'typescript') {
    const stripped = stripTypeScript(source);
    return stripped.error ? { error: stripped.error } : stripped.code === undefined ? {} : { code: stripped.code };
  }
  return { code: source };
}

/** Compile a JS/TS script into a ScriptModule with typed inputs, styles and pane. */
export async function compileScript(
  source: string,
  language: 'javascript' | 'typescript',
  name?: string,
): Promise<{ module?: ScriptModule; error?: ScriptCompileError }> {
  const prepared = prepareSource(language, source);
  if (prepared.error || prepared.code === undefined) return prepared.error ? { error: prepared.error } : {};

  const quickjs = await ensureQuickJSModule();
  const extracted = extractMetadata(prepared.code);
  if ('error' in extracted) return { error: extracted.error };
  let meta: unknown = {};
  if (typeof extracted.meta === 'string') {
    if (extracted.meta.length > MAX_METADATA_CHARS) {
      return { error: { message: `defineStudy metadata exceeds ${MAX_METADATA_CHARS} characters`, line: 1, unsupported: 'metadata-size-limit' } };
    }
    const { runtime, expired } = newBoundedRuntime(quickjs, METADATA_TIMEOUT_MS, 4 * 1024 * 1024);
    const context = runtime.newContext({ intrinsics: { ...DefaultIntrinsics, Promise: false, Proxy: false, Date: false, BigInt: false, BigFloat: false, BigDecimal: false } });
    const bootstrap = context.evalCode(SANDBOX_BOOTSTRAP, 'bootstrap.js');
    if (bootstrap.error) bootstrap.error.dispose();
    bootstrap.dispose();
    const fn = context.newFunction('defineStudy', (arg: QuickJSHandle) => arg);
    context.setProp(context.global, 'defineStudy', fn);
    fn.dispose();
    const result = context.evalCode(`JSON.stringify(defineStudy(${extracted.meta}))`, 'meta.js');
    let error: ScriptErrorDetail | undefined;
    let text: unknown;
    if (result.error) {
      error = parseError(readJson(result.error, context), 1);
    } else if (expired()) {
      error = { message: 'defineStudy metadata evaluation exceeded CPU limit' };
    } else {
      text = context.dump(result.value);
    }
    result.dispose();
    context.dispose();
    runtime.dispose();
    if (error) {
      return error.message.includes('CPU limit') || error.message.includes('interrupted')
        ? { error: { message: 'defineStudy metadata evaluation exceeded CPU limit', line: 1, unsupported: 'defineStudy-timeout' } }
        : { error: { message: `Invalid defineStudy metadata: ${error.message}`, ...optionalLine(error.line), unsupported: 'defineStudy' } };
    }
    if (typeof text === 'string') {
      try {
        meta = JSON.parse(text) as unknown;
      } catch {
        return { error: { message: 'Invalid defineStudy metadata object', line: 1, unsupported: 'defineStudy' } };
      }
    }
  } else if (isRecord(extracted.meta)) {
    meta = extracted.meta;
  }

  const moduleName = name ?? (isRecord(meta) && typeof meta['name'] === 'string' ? meta['name'] : 'User script');
  return {
    module: normalizeScriptMetadata(meta, {
      name: moduleName,
      language,
      id: `script-${language}-${fnv1a(`${language}\u0000${moduleName}\u0000${source}`)}`,
    }),
  };
}

function newBoundedRuntime(module: QuickJSWASMModule, cpuTimeoutMs: number, memoryLimitBytes: number) {
  const runtime: QuickJSRuntime = module.newRuntime();
  runtime.setMemoryLimit(memoryLimitBytes);
  const deadline = Date.now() + cpuTimeoutMs;
  let ticks = 0;
  let interrupted = false;
  runtime.setInterruptHandler(() => {
    ticks++;
    if (ticks > 50_000_000 || Date.now() > deadline) {
      interrupted = true;
      return true;
    }
    return false;
  });
  return { runtime, expired: () => interrupted };
}

function readSeries(context: QuickJSContext, handle: QuickJSHandle, expectedLength: number): (number | null)[] | string {
  const length = context.getLength(handle);
  if (length === undefined) return 'plot values must be an array';
  if (length > expectedLength) return `plot values length ${length} exceeds bars length ${expectedLength}`;
  const out: (number | null)[] = new Array<number | null>(expectedLength).fill(null);
  for (let i = 0; i < length; i++) {
    const item = context.getProp(handle, i);
    const kind = context.typeof(item);
    if (kind === 'number') {
      const value = context.getNumber(item);
      out[i] = Number.isFinite(value) ? value : null;
    } else if (kind === 'undefined' || kind === 'object') {
      if (kind === 'object' && !context.eq(item, context.null)) {
        item.dispose();
        return `plot values[${i}] must be a finite number or null`;
      }
    } else {
      item.dispose();
      return `plot values[${i}] must be a finite number or null`;
    }
    item.dispose();
  }
  return out;
}

interface ParsedStyle {
  color?: string;
  kind?: PlotKind;
  lineWidth?: number;
  values2?: (number | null)[];
}

function readProperty(context: QuickJSContext, handle: QuickJSHandle, key: string): QuickJSHandle {
  return context.getProp(handle, key);
}

function readStyle(context: QuickJSContext, handle: QuickJSHandle, expectedLength: number): ParsedStyle | string {
  const kind = context.typeof(handle);
  if (kind === 'undefined' || (kind === 'object' && context.eq(handle, context.null))) return {};
  if (kind === 'string') {
    const color = context.getString(handle);
    return color.length > 0 && color.length <= 64 ? { color } : 'invalid plot color';
  }
  if (kind !== 'object') return 'plot style must be a color string or options object';
  const result: ParsedStyle = {};

  const colorProp = readProperty(context, handle, 'color');
  if (context.typeof(colorProp) === 'string') {
    const color = context.getString(colorProp);
    if (color.length === 0 || color.length > 64) {
      colorProp.dispose();
      return 'invalid plot color';
    }
    result.color = color;
  }
  colorProp.dispose();

  const kindProp = readProperty(context, handle, 'kind');
  if (context.typeof(kindProp) === 'string') {
    const value = context.getString(kindProp);
    if (!PLOT_KINDS.has(value as PlotKind)) {
      kindProp.dispose();
      return `unsupported plot kind '${value}'`;
    }
    result.kind = value as PlotKind;
  }
  kindProp.dispose();

  const widthProp = readProperty(context, handle, 'lineWidth');
  if (context.typeof(widthProp) === 'number') {
    const value = context.getNumber(widthProp);
    if (!Number.isFinite(value) || value <= 0 || value > 20) {
      widthProp.dispose();
      return 'invalid lineWidth';
    }
    result.lineWidth = value;
  }
  widthProp.dispose();

  const values2Prop = readProperty(context, handle, 'values2');
  const values2Kind = context.typeof(values2Prop);
  if (values2Kind !== 'undefined' && !(values2Kind === 'object' && context.eq(values2Prop, context.null))) {
    const series = readSeries(context, values2Prop, expectedLength);
    if (typeof series === 'string') {
      values2Prop.dispose();
      return `values2: ${series}`;
    }
    result.values2 = series;
  }
  values2Prop.dispose();
  return result;
}

/**
 * Core of the QuickJS WASM capability sandbox. Exposes only pure bar/input/style data and
 * a plot callback; removes eval, Function, Promise, Proxy, Date and all host globals.
 */
function runQuickJS(module: QuickJSWASMModule, options: ScriptExecutionOptions): ScriptRunResult {
  const prepared = prepareSource(options.language, options.source);
  if (prepared.error || prepared.code === undefined) {
    return { plots: [], error: { message: prepared.error?.message ?? 'Invalid script', ...optionalLine(prepared.error?.line) } };
  }
  const cpuTimeoutMs = Math.min(MAX_CPU_TIMEOUT_MS, Math.max(10, options.cpuTimeoutMs ?? DEFAULT_CPU_TIMEOUT_MS));
  const memoryLimitBytes = Math.min(MAX_MEMORY_LIMIT_BYTES, Math.max(1024 * 1024, options.memoryLimitBytes ?? DEFAULT_MEMORY_LIMIT_BYTES));
  const bars = options.bars ?? [];
  const inputs = options.inputs ?? {};
  const styles = options.styles ?? {};
  const plots: Plot[] = [];
  let plotError: string | undefined;

  const { runtime, expired } = newBoundedRuntime(module, cpuTimeoutMs, memoryLimitBytes);
  const context = runtime.newContext({
    intrinsics: {
      ...DefaultIntrinsics,
      Promise: false,
      Proxy: false,
      Date: false,
      BigInt: false,
      BigFloat: false,
      BigDecimal: false,
    },
  });

  const bootstrap = context.evalCode(SANDBOX_BOOTSTRAP, 'bootstrap.js');
  if (bootstrap.error) bootstrap.error.dispose();
  bootstrap.dispose();

  const plotFn = context.newFunction('plot', (nameHandle: QuickJSHandle, valuesHandle: QuickJSHandle, styleHandle?: QuickJSHandle) => {
    if (plotError !== undefined) return context.undefined;
    if (plots.length >= MAX_PLOTS) {
      plotError = `At most ${MAX_PLOTS} plots per script`;
      return context.undefined;
    }
    if (context.typeof(nameHandle) !== 'string' || valuesHandle === undefined) {
      plotError = 'plot(name, values, style?) expects a string name and an array of values';
      return context.undefined;
    }
    const name = context.getString(nameHandle);
    if (name.length === 0 || name.length > 64) {
      plotError = 'plot name must be 1..64 characters';
      return context.undefined;
    }
    const values = readSeries(context, valuesHandle, bars.length);
    if (typeof values === 'string') {
      plotError = values;
      return context.undefined;
    }
    const style = styleHandle === undefined ? {} : readStyle(context, styleHandle, bars.length);
    if (typeof style === 'string') {
      plotError = style;
      return context.undefined;
    }
    const kind: PlotKind = style.kind ?? (style.values2 !== undefined ? 'band' : 'line');
    if (kind === 'band' && style.values2 === undefined) {
      plotError = `plot '${name}' with kind 'band' requires style.values2`;
      return context.undefined;
    }
    const id = `script-${plots.length}-${name.toLowerCase().replace(/[^a-z0-9]+/g, '-')}`;
    plots.push({
      id,
      name,
      kind,
      color: style.color ?? '#4f9cff',
      lineWidth: style.lineWidth ?? 2,
      values,
      ...(style.values2 !== undefined ? { values2: style.values2 } : {}),
    });
    return context.undefined;
  });
  context.setProp(context.global, 'plot', plotFn);
  plotFn.dispose();

  const inputFn = context.newFunction('input', (keyHandle: QuickJSHandle, defaultHandle?: QuickJSHandle) => {
    if (context.typeof(keyHandle) !== 'string') return defaultHandle ?? context.undefined;
    const key = context.getString(keyHandle);
    const value = inputs[key];
    if (typeof value === 'number') return context.newNumber(value);
    if (typeof value === 'boolean') return value ? context.true : context.false;
    if (typeof value === 'string') return context.newString(value);
    return defaultHandle ?? context.undefined;
  });
  context.setProp(context.global, 'input', inputFn);
  inputFn.dispose();

  const defineFn = context.newFunction('defineStudy', () => context.undefined);
  context.setProp(context.global, 'defineStudy', defineFn);
  defineFn.dispose();

  const safeInputs = Object.fromEntries(Object.entries(inputs).filter(([, v]) => typeof v === 'number' || typeof v === 'boolean' || typeof v === 'string'));
  const payload = JSON.stringify({ bars, inputs: safeInputs, styles });
  const payloadHandle = context.newString(payload);
  context.setProp(context.global, '__ochart_payload', payloadHandle);
  payloadHandle.dispose();

  const setup = context.evalCode(`
    const __ochart_data = JSON.parse(__ochart_payload);
    const bars = Object.freeze(__ochart_data.bars.map(Object.freeze));
    const inputs = Object.freeze(__ochart_data.inputs);
    const styles = Object.freeze(__ochart_data.styles);
    delete globalThis.__ochart_payload;
  `, 'bootstrap.js');
  if (setup.error) {
    const error = parseError(readJson(setup.error, context));
    setup.dispose();
    context.dispose();
    runtime.dispose();
    return { plots: [], error };
  }
  setup.dispose();

  const result = context.evalCode(prepared.code, 'user.js');
  let error: ScriptErrorDetail | undefined;
  if (result.error) {
    error = parseError(readJson(result.error, context));
  } else if (plotError !== undefined) {
    error = { message: plotError };
  } else if (expired()) {
    error = { message: 'Script execution limit exceeded' };
  }
  result.dispose();
  context.dispose();
  runtime.dispose();
  return { plots: error ? [] : plots, ...(error ? { error } : {}) };
}

/** Async core (initialises the WASM module on first use). */
export async function executeScript(options: ScriptExecutionOptions): Promise<ScriptRunResult> {
  return runQuickJS(await ensureQuickJSModule(), options);
}

/** Synchronous core for IndicatorExecutor.compute after compileScript has initialized WASM. */
export function executeScriptSync(options: ScriptExecutionOptions): ScriptRunResult {
  return runQuickJS(getQuickJSSync(), options);
}

/** Build an IndicatorExecutor from a compiled ScriptModule using the QuickJS sandbox. */
export function createScriptExecutor(module: ScriptModule, source: string): IndicatorExecutor {
  const defaults = Object.fromEntries(module.inputs.map((input) => [input.key, input.default]));
  const styleDefaults = Object.fromEntries(module.styles.map((style) => [style.key, style.default]));
  const plugin: IndicatorPlugin = {
    id: module.id,
    name: module.name,
    inputs: module.inputs,
    styles: module.styles as readonly IndicatorStyleDef[],
    pane: module.pane,
    description: `${module.language} indicator script (QuickJS WASM sandbox)`,
  };
  return {
    plugin,
    compute(bars: readonly Bar[], inputs: IndicatorInputs) {
      const merged = {
        ...defaults,
        ...Object.fromEntries(Object.entries(inputs).filter(([key]) => !key.startsWith('style.'))),
      };
      const styles = { ...styleDefaults };
      for (const style of module.styles) {
        const override = inputs[`style.${style.key}`];
        if (typeof override === 'string') styles[style.key] = override;
      }
      const result = executeScriptSync({
        source,
        language: module.language === 'typescript' ? 'typescript' : 'javascript',
        bars,
        inputs: merged,
        styles,
      });
      return { plots: result.plots, ...(result.error ? { error: result.error } : {}) };
    },
  };
}

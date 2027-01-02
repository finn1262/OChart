import type {
  Bar, IndicatorInputs, IndicatorPlugin, IndicatorResult, Plot, ScriptLanguage, ScriptModule,
} from '../shared/types.js';
import type { ScriptRuntime } from '../shared/contracts.js';
import type { IndicatorExecutor } from '../shared/contracts.js';
import type { IndicatorService } from '../shared/controller.js';
import { BUILTIN_EXECUTORS } from './builtins.js';
import { compileScript, createScriptExecutor } from './quickjs-core.js';
import { createPineRuntime } from './pine/transpiler.js';
import { createPythonRuntime } from './python-worker.js';
import { ScriptComputeError, formatScriptError, toScriptError, type ScriptError } from './errors.js';

export { BUILTIN_EXECUTORS, builtinPlugins } from './builtins.js';
export { compileScript, createScriptExecutor, executeScript } from './quickjs-core.js';
export { handleQuickJSMessage } from './quickjs-worker.js';
export { createPineRuntime, transpilePine } from './pine/transpiler.js';
export { compilePythonScript, createPythonRuntime, executePythonScript, handlePythonMessage, loadSandboxPyodide } from './python-worker.js';
export { validatePythonSource, PYTHON_SANDBOX_BOOTSTRAP, BLOCKED_PYTHON_MODULES } from './python-guard.js';
export { stripTypeScript } from './ts-strip.js';
export { resolveIndicatorInputs, normalizeIndicatorStyles, resolveIndicatorConfiguration, styleInputsFromStyles, validateIndicatorInput, validateIndicatorInputs, parseLineWidth } from './settings.js';
export { buildPickerGroups, filterPickerPlugins, pluginCategory, parseIndicatorPreferences, serializeIndicatorPreferences, toggleFavorite, recordUsage, IndicatorPreferencesStore, INDICATOR_CATEGORY_ORDER, INDICATOR_PREFS_FILE, SCRIPT_CATEGORY } from './picker.js';
export type { IndicatorPreferences, IndicatorPrefsBridge, IndicatorPickerPlugin, IndicatorPickerGroup } from './picker.js';
export { computeStudyPanes, studyPaneIndex, studyPaneKind, studyPaneRects, paneHeight, plotsForStudy } from './panes.js';
export type { StudyPane, StudyPaneLayout, StudyPanePlot, RectLike } from './panes.js';
export { ScriptComputeError, formatScriptError, toScriptError } from './errors.js';
export type { ScriptError } from './errors.js';
export {
  handleIndicatorWorkerMessage, mountIndicatorWorker, probeIndicatorWorker,
  createIndicatorWorkerRuntimes, createMainThreadScriptRuntime, IndicatorWorkerBridge,
} from './worker-runtime.js';
export type { IndicatorWorkerRuntimes } from './worker-runtime.js';
export { bootstrapIndicatorService } from './bootstrap.js';
export type { IndicatorBootstrapOptions } from './bootstrap.js';
export type { IndicatorExecutor } from '../shared/contracts.js';
export type { IndicatorService } from '../shared/controller.js';

const SCRIPT_LANGUAGES = new Set<ScriptLanguage>(['javascript', 'typescript', 'pine', 'python']);
const SCRIPT_EXTENSIONS: Record<ScriptLanguage, string> = {
  javascript: 'js', typescript: 'ts', pine: 'pine', python: 'py',
};
const FALLBACK_NAMES: Record<ScriptLanguage, string> = {
  javascript: 'User script', typescript: 'User script', pine: 'Pine Script', python: 'Python Script',
};
export const DEFAULT_SCRIPT_DIRECTORY = 'scripts';

/** Subset of window.ochart used to persist sanitized user script records. */
export interface WorkspaceFileBridge {
  readWorkspaceFile(relativePath: string): Promise<string>;
  writeWorkspaceFile(relativePath: string, content: string): Promise<void>;
}

export interface PersistedScriptEntry {
  readonly id: string;
  readonly language: ScriptLanguage;
  readonly name: string;
  readonly file: string;
}

export interface ScriptRestoreReport {
  readonly restored: readonly string[];
  readonly failed: readonly { readonly id?: string; readonly error: string }[];
}

export interface ScriptWriteResult {
  readonly ok: boolean;
  readonly error?: string;
  readonly warnings?: readonly string[];
}

export interface RestoreScriptsOptions {
  readonly bridge?: WorkspaceFileBridge;
  /** Study plugin ids from a saved workspace, used to recover scripts saved without a manifest. */
  readonly knownIds?: readonly string[];
}

export interface IndicatorRegistryOptions {
  readonly javascriptRuntime?: ScriptRuntime;
  readonly typescriptRuntime?: ScriptRuntime;
  readonly pineRuntime?: ScriptRuntime;
  readonly pythonRuntime?: ScriptRuntime;
  readonly bridge?: WorkspaceFileBridge;
  readonly scriptDirectory?: string;
}

/** Extra APIs exposed by createIndicatorService beyond the shared IndicatorService contract. */
export interface IndicatorScriptApi {
  readonly registerScript: (
    source: string, language: ScriptLanguage, name?: string, expectedId?: string,
  ) => Promise<ScriptRegistrationResult>;
  readonly getPlugin: (id: string) => IndicatorPlugin | undefined;
  readonly getScriptSource: (id: string) => string | undefined;
  readonly persistScript: (id: string, bridge?: WorkspaceFileBridge) => Promise<{ ok: boolean; error?: string }>;
  readonly deleteScript: (id: string, bridge?: WorkspaceFileBridge) => Promise<{ ok: boolean; error?: string }>;
  readonly restoreScripts: (options?: RestoreScriptsOptions) => Promise<ScriptRestoreReport>;
  readonly computeResult: (pluginId: string, bars: readonly Bar[], inputs: IndicatorInputs) => Promise<IndicatorResult>;
}

export interface ScriptRegistrationResult {
  readonly id?: string;
  readonly error?: string;
  readonly detail?: ScriptError;
}

interface CompiledPlugin {
  readonly module: ScriptModule;
  readonly executor: (bars: readonly Bar[], inputs: IndicatorInputs) => Promise<IndicatorResult>;
}

function defaultBridge(): WorkspaceFileBridge | undefined {
  return typeof window !== 'undefined' && window.ochart ? window.ochart : undefined;
}

function safeScriptPath(directory: string, file: string): boolean {
  if (!file || file.includes('\\') || file.startsWith('/')) return false;
  const parts = file.split('/');
  if (parts.some((p) => p === '..' || p === '.' || p === '')) return false;
  return parts[0] === directory && parts.length === 2;
}

function languageFromId(id: string): ScriptLanguage | undefined {
  if (id.startsWith('script-javascript-')) return 'javascript';
  if (id.startsWith('script-typescript-')) return 'typescript';
  if (id.startsWith('pine-')) return 'pine';
  if (id.startsWith('python-')) return 'python';
  return undefined;
}

/** Name candidates to reproduce deterministic IDs for scripts saved without a manifest. */
function nameCandidates(source: string, language: ScriptLanguage, savedName: string): readonly string[] {
  const inferred = inferScriptName(source, language);
  const out: string[] = [];
  for (const name of [savedName, inferred, FALLBACK_NAMES[language]]) {
    if (name && !out.includes(name)) out.push(name);
  }
  return out;
}

/** Best-effort name recovery for legacy scripts saved without scripts/index.json. */
function inferScriptName(source: string, language: ScriptLanguage): string {
  if (language === 'javascript' || language === 'typescript') {
    const match = /\bdefineStudy\s*\(\s*\{[\s\S]*?\bname\s*:\s*['"]([^'"]{1,80})['"]/.exec(source);
    return match?.[1] ?? FALLBACK_NAMES[language];
  }
  if (language === 'pine') {
    const named = /\b(?:title|shorttitle)\s*=\s*"([^"]{1,80})"/.exec(source);
    if (named?.[1]) return named[1];
    const positional = /\bindicator\s*\(\s*"([^"]{1,80})"/.exec(source);
    return positional?.[1] ?? FALLBACK_NAMES.pine;
  }
  const match = /['"]name['"]\s*:\s*['"]([^'"]{1,80})['"]/.exec(source);
  return match?.[1] ?? FALLBACK_NAMES.python;
}

/** Registry of built-ins and user scripts behind one IndicatorPlugin / IndicatorExecutor contract. */
export class IndicatorRegistry {
  private readonly executors = new Map<string, IndicatorExecutor>();
  private readonly scripts = new Map<string, CompiledPlugin>();
  private readonly runtimes: Partial<Record<ScriptLanguage, ScriptRuntime>>;
  private readonly textSources = new Map<string, string>();
  private readonly bridge: WorkspaceFileBridge | undefined;
  private readonly scriptDirectory: string;

  constructor(options: IndicatorRegistryOptions = {}) {
    for (const executor of BUILTIN_EXECUTORS) {
      this.executors.set(executor.plugin.id, executor);
    }
    this.runtimes = { pine: options.pineRuntime ?? createPineRuntime() };
    if (options.javascriptRuntime) this.runtimes.javascript = options.javascriptRuntime;
    if (options.typescriptRuntime) this.runtimes.typescript = options.typescriptRuntime;
    if (options.pythonRuntime) this.runtimes.python = options.pythonRuntime;
    this.bridge = options.bridge ?? defaultBridge();
    this.scriptDirectory = options.scriptDirectory ?? DEFAULT_SCRIPT_DIRECTORY;
  }

  registerExecutor(executor: IndicatorExecutor): void {
    this.executors.set(executor.plugin.id, executor);
  }

  getPlugin(id: string): IndicatorPlugin | undefined {
    return this.executors.get(id)?.plugin ?? this.scripts.get(id)?.module;
  }

  listPlugins(): readonly { id: string; name: string; pane: 'overlay' | 'pane' }[] {
    const out: { id: string; name: string; pane: 'overlay' | 'pane' }[] = [];
    for (const executor of this.executors.values()) {
      out.push({ id: executor.plugin.id, name: executor.plugin.name, pane: executor.plugin.pane });
    }
    for (const plugin of this.scripts.values()) {
      out.push({ id: plugin.module.id, name: plugin.module.name, pane: plugin.module.pane });
    }
    return out;
  }

  async registerScript(
    source: string,
    language: ScriptLanguage,
    name?: string,
    expectedId?: string,
  ): Promise<ScriptRegistrationResult> {
    if (!SCRIPT_LANGUAGES.has(language)) {
      const detail: ScriptError = { message: `Unsupported script language '${String(language)}'`, unsupported: 'language' };
      return { error: detail.message, detail };
    }
    try {
      let module: ScriptModule | undefined;
      let executor: (bars: readonly Bar[], inputs: IndicatorInputs) => Promise<IndicatorResult>;
      if (language === 'javascript' || language === 'typescript') {
        const runtime = this.runtimes[language];
        if (runtime) {
          const compiled = await runtime.compile(source, name);
          if (compiled.error || !compiled.module) {
            return compileFailure(compiled.error ?? { message: 'Script compilation failed' });
          }
          module = compiled.module;
          executor = (bars, inputs) => runtime.execute(module as ScriptModule, bars, inputs);
        } else {
          const compiled = await compileScript(source, language, name);
          if (compiled.error || !compiled.module) {
            return compileFailure(compiled.error ?? { message: 'Script compilation failed' });
          }
          module = compiled.module;
          const sync = createScriptExecutor(compiled.module, source);
          executor = (bars, inputs) => Promise.resolve(sync.compute(bars, inputs));
        }
      } else {
        const runtime = this.runtimes[language] ?? (language === 'pine' ? createPineRuntime() : createPythonRuntime());
        this.runtimes[language] = runtime;
        const compiled = await runtime.compile(source, name);
        if (compiled.error || !compiled.module) {
          return compileFailure(compiled.error ?? { message: 'Script compilation failed' });
        }
        module = compiled.module;
        executor = (bars, inputs) => runtime.execute(module as ScriptModule, bars, inputs);
      }

      if (expectedId !== undefined && module.id !== expectedId) {
        return compileFailure({
          message: `Restored script id mismatch: expected '${expectedId}', compiled '${module.id}'`,
          unsupported: 'script-id-mismatch',
        });
      }
      this.textSources.set(module.id, source);
      this.scripts.set(module.id, { module, executor });
      return { id: module.id };
    } catch (failure) {
      return compileFailure(toScriptError(failure));
    }
  }

  /** Returns the original source of a registered user script (undefined for built-ins). */
  getScriptSource(id: string): string | undefined {
    return this.scripts.has(id) ? this.textSources.get(id) : undefined;
  }

  registeredSource(id: string): string | undefined {
    return this.getScriptSource(id);
  }

  /** Writes a registered user script and updates the scripts/index.json manifest. */
  async persistScript(id: string, bridge = this.bridge): Promise<ScriptWriteResult> {
    const source = this.getScriptSource(id);
    const plugin = this.scripts.get(id)?.module;
    if (source === undefined || !plugin) return { ok: false, error: `Unknown user script '${id}'` };
    if (!bridge) return { ok: false, error: 'Workspace file bridge unavailable' };
    const file = `${this.scriptDirectory}/${id}.${SCRIPT_EXTENSIONS[plugin.language]}`;
    const warnings: string[] = [];
    try {
      await bridge.writeWorkspaceFile(file, source);
      const { entries } = await this.readManifest(bridge, warnings);
      const updated = [...entries.filter((entry) => entry.id !== id), {
        id, language: plugin.language, name: plugin.name, file,
      }];
      await bridge.writeWorkspaceFile(`${this.scriptDirectory}/index.json`, JSON.stringify({ version: 1, entries: updated }));
      return warnings.length > 0 ? { ok: true, warnings } : { ok: true };
    } catch (failure) {
      const error = failure instanceof Error ? failure.message : String(failure);
      return warnings.length > 0 ? { ok: false, error, warnings } : { ok: false, error };
    }
  }

  /** Removes a user script from the registry and from the reload manifest. */
  async deleteScript(id: string, bridge = this.bridge): Promise<ScriptWriteResult> {
    if (!this.scripts.has(id)) return { ok: false, error: `Unknown user script '${id}'` };
    this.scripts.delete(id);
    this.textSources.delete(id);
    if (!bridge) return { ok: true };
    const warnings: string[] = [];
    try {
      const { entries } = await this.readManifest(bridge, warnings);
      await bridge.writeWorkspaceFile(
        `${this.scriptDirectory}/index.json`,
        JSON.stringify({ version: 1, entries: entries.filter((entry) => entry.id !== id) }),
      );
      return warnings.length > 0 ? { ok: true, warnings } : { ok: true };
    } catch (failure) {
      const error = failure instanceof Error ? failure.message : String(failure);
      return warnings.length > 0 ? { ok: false, error, warnings } : { ok: false, error };
    }
  }

  /** Reloads persisted user scripts with their deterministic IDs so saved studies resolve. */
  async restoreScripts(options: RestoreScriptsOptions = {}): Promise<ScriptRestoreReport> {
    const bridge = options.bridge ?? this.bridge;
    const restored: string[] = [];
    const failed: { readonly id?: string; readonly error: string }[] = [];
    if (!bridge) {
      return { restored, failed: [{ error: 'Workspace file bridge unavailable' }] };
    }
    const manifestWarnings: string[] = [];
    const manifestResult = await this.readManifest(bridge, manifestWarnings);
    for (const warning of manifestWarnings) failed.push({ error: warning });
    let entries = manifestResult.entries;
    const known = new Set(entries.map((entry) => entry.id));
    for (const id of options.knownIds ?? []) {
      if (known.has(id) || this.scripts.has(id)) continue;
      const language = languageFromId(id);
      if (!language) continue;
      known.add(id);
      entries = [...entries, {
        id, language, name: FALLBACK_NAMES[language],
        file: `${this.scriptDirectory}/${id}.${SCRIPT_EXTENSIONS[language]}`,
      }];
    }

    for (const entry of entries) {
      if (this.scripts.has(entry.id)) continue;
      if (!SCRIPT_LANGUAGES.has(entry.language) || !safeScriptPath(this.scriptDirectory, entry.file)) {
        failed.push({ id: entry.id, error: `Invalid persisted script record '${entry.file}'` });
        continue;
      }
      try {
        const source = await bridge.readWorkspaceFile(entry.file);
        const candidates = nameCandidates(source, entry.language, entry.name);
        let lastError = 'Script compilation failed';
        let restoredId: string | undefined;
        for (const candidate of candidates) {
          const result = await this.registerScript(source, entry.language, candidate, entry.id);
          if (result.id) {
            restoredId = result.id;
            break;
          }
          lastError = result.error ?? lastError;
        }
        if (restoredId) restored.push(restoredId);
        else failed.push({ id: entry.id, error: lastError });
      } catch (failure) {
        failed.push({ id: entry.id, error: failure instanceof Error ? failure.message : String(failure) });
      }
    }
    return { restored, failed };
  }

  private async quarantineManifest(
    bridge: WorkspaceFileBridge,
    raw: string,
    warnings: string[],
  ): Promise<string | undefined> {
    const file = `${this.scriptDirectory}/index.corrupt.${Date.now()}.json`;
    try {
      await bridge.writeWorkspaceFile(file, raw);
      warnings.push(`Corrupt script manifest quarantined at ${file}`);
      return file;
    } catch (failure) {
      warnings.push(`Could not quarantine corrupt script manifest: ${failure instanceof Error ? failure.message : String(failure)}`);
      return undefined;
    }
  }

  private async readManifest(
    bridge: WorkspaceFileBridge,
    warnings: string[],
  ): Promise<{ readonly entries: PersistedScriptEntry[]; readonly warnings: readonly string[] }> {
    let raw: string;
    try {
      raw = await bridge.readWorkspaceFile(`${this.scriptDirectory}/index.json`);
    } catch (failure) {
      // A missing manifest is normal on first launch; surface read errors explicitly.
      const message = failure instanceof Error ? failure.message : String(failure);
      if (!/ENOENT|not found|does not exist/i.test(message)) {
        warnings.push(`Cannot read script manifest: ${message}`);
      }
      return { entries: [], warnings };
    }
    let parsed: unknown;
    try {
      parsed = JSON.parse(raw);
    } catch (failure) {
      warnings.push(`Invalid script manifest JSON: ${failure instanceof Error ? failure.message : String(failure)}`);
      await this.quarantineManifest(bridge, raw, warnings);
      return { entries: [], warnings };
    }
    const rawEntries = parsed && typeof parsed === 'object'
      ? (parsed as Record<string, unknown>)['entries']
      : undefined;
    if (!Array.isArray(rawEntries)) {
      warnings.push('Script manifest is missing an entries array');
      await this.quarantineManifest(bridge, raw, warnings);
      return { entries: [], warnings };
    }
    const out: PersistedScriptEntry[] = [];
    for (let i = 0; i < Math.min(rawEntries.length, 200); i++) {
      const item = rawEntries[i];
      if (!item || typeof item !== 'object') {
        warnings.push(`Skipped malformed script manifest entry #${i + 1}`);
        continue;
      }
      const obj = item as Record<string, unknown>;
      if (typeof obj['id'] !== 'string' || typeof obj['file'] !== 'string' ||
          typeof obj['language'] !== 'string' || !SCRIPT_LANGUAGES.has(obj['language'] as ScriptLanguage)) {
        warnings.push(`Skipped malformed script manifest entry #${i + 1} (${String(obj['id'] ?? 'unknown')})`);
        continue;
      }
      out.push({
        id: obj['id'].slice(0, 120),
        language: obj['language'] as ScriptLanguage,
        name: typeof obj['name'] === 'string' ? obj['name'].slice(0, 80) : '',
        file: obj['file'].slice(0, 240),
      });
    }
    return { entries: out, warnings };
  }

  /** Structured compute result; never swallows script errors. */
  async computeResult(pluginId: string, bars: readonly Bar[], inputs: IndicatorInputs): Promise<IndicatorResult> {
    const builtin = this.executors.get(pluginId);
    if (builtin) return { plots: builtin.compute(bars, inputs).plots };
    const script = this.scripts.get(pluginId);
    if (!script) {
      throw new ScriptComputeError({ message: `Unknown indicator plugin '${pluginId}'`, unsupported: 'unknown-plugin' });
    }
    const result = await script.executor(bars, inputs);
    if (result.error) return { plots: [], error: toScriptError(result.error) };
    return { plots: result.plots };
  }

  async compute(pluginId: string, bars: readonly Bar[], inputs: IndicatorInputs): Promise<readonly Plot[]> {
    const result = await this.computeResult(pluginId, bars, inputs);
    if (result.error) throw new ScriptComputeError(toScriptError(result.error));
    return result.plots;
  }

  dispose(): void {
    for (const runtime of Object.values(this.runtimes)) runtime?.dispose();
    this.scripts.clear();
    this.textSources.clear();
  }
}

function compileFailure(error: ScriptError): ScriptRegistrationResult {
  return { error: formatScriptError(error), detail: error };
}

/** Creates the IndicatorService used by the renderer shell (src/shared/controller.ts). */
export function createIndicatorService(
  options?: IndicatorRegistryOptions,
): IndicatorService & IndicatorScriptApi {
  const registry = new IndicatorRegistry(options);
  return {
    compute(pluginId, bars, inputs) {
      return registry.compute(pluginId, bars, inputs);
    },
    registerScript(source: string, language: ScriptLanguage, name?: string, expectedId?: string) {
      return registry.registerScript(source, language, name, expectedId);
    },
    listPlugins() {
      return registry.listPlugins();
    },
    getPlugin(id) {
      return registry.getPlugin(id);
    },
    getScriptSource(id) {
      return registry.getScriptSource(id);
    },
    persistScript(id, bridge) {
      return registry.persistScript(id, bridge);
    },
    deleteScript(id, bridge) {
      return registry.deleteScript(id, bridge);
    },
    restoreScripts(restoreOptions) {
      return registry.restoreScripts(restoreOptions);
    },
    computeResult(pluginId, bars, inputs) {
      return registry.computeResult(pluginId, bars, inputs);
    },
  };
}

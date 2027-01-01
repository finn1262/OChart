import type {
  Bar,
  IndicatorInputs,
  IndicatorPlugin,
  IndicatorResult,
  Plot,
  ScriptLanguage,
  ScriptModule,
} from '../shared/types.js';
import type { ScriptRuntime } from '../shared/contracts.js';
import type { IndicatorExecutor } from '../shared/contracts.js';
import type { IndicatorService } from '../shared/controller.js';
import { BUILTIN_EXECUTORS } from './builtins.js';
import { compileScript, createScriptExecutor } from './quickjs-core.js';
import { createPineRuntime } from './pine/transpiler.js';
import { createPythonRuntime } from './python-worker.js';

export { BUILTIN_EXECUTORS, builtinPlugins } from './builtins.js';
export { compileScript, createScriptExecutor, executeScript } from './quickjs-core.js';
export { handleQuickJSMessage } from './quickjs-worker.js';
export { createPineRuntime, transpilePine } from './pine/transpiler.js';
export { compilePythonScript, createPythonRuntime, executePythonScript, handlePythonMessage, loadSandboxPyodide } from './python-worker.js';
export { validatePythonSource, PYTHON_SANDBOX_BOOTSTRAP, BLOCKED_PYTHON_MODULES } from './python-guard.js';
export { stripTypeScript } from './ts-strip.js';
export type { IndicatorExecutor } from '../shared/contracts.js';
export type { IndicatorService } from '../shared/controller.js';

const SCRIPT_LANGUAGES = new Set<ScriptLanguage>(['javascript', 'typescript', 'pine', 'python']);

interface CompiledPlugin {
  readonly module: ScriptModule;
  readonly executor: (bars: readonly Bar[], inputs: IndicatorInputs) => Promise<IndicatorResult>;
}

/** Registry of built-ins and user scripts behind one IndicatorPlugin / IndicatorExecutor contract. */
export class IndicatorRegistry {
  private readonly executors = new Map<string, IndicatorExecutor>();
  private readonly scripts = new Map<string, CompiledPlugin>();
  private readonly runtimes: Partial<Record<ScriptLanguage, ScriptRuntime>>;
  private readonly textSources = new Map<string, string>();

  constructor(options?: {
    readonly pineRuntime?: ScriptRuntime;
    readonly pythonRuntime?: ScriptRuntime;
  }) {
    for (const executor of BUILTIN_EXECUTORS) {
      this.executors.set(executor.plugin.id, executor);
    }
    this.runtimes = {
      pine: options?.pineRuntime ?? createPineRuntime(),
      ...(options?.pythonRuntime ? { python: options.pythonRuntime } : {}),
    };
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
  ): Promise<{ id?: string; error?: string }> {
    if (!SCRIPT_LANGUAGES.has(language)) {
      return { error: `Unsupported script language '${String(language)}'` };
    }
    try {
      if (language === 'javascript' || language === 'typescript') {
        const compiled = await compileScript(source, language, name);
        if (compiled.error || !compiled.module) {
          return { error: formatScriptError(compiled.error?.message ?? 'Script compilation failed', compiled.error?.line) };
        }
        const executor = createScriptExecutor(compiled.module, source);
        this.textSources.set(compiled.module.id, source);
        this.scripts.set(compiled.module.id, {
          module: compiled.module,
          executor: (bars, inputs) => Promise.resolve(executor.compute(bars, inputs)),
        });
        return { id: compiled.module.id };
      }
      if (language === 'pine') {
        const runtime = this.runtimes.pine ?? createPineRuntime();
        this.runtimes.pine = runtime;
        const compiled = await runtime.compile(source, name);
        if (compiled.error || !compiled.module) {
          return { error: formatScriptError(compiled.error?.message ?? 'Pine compilation failed', compiled.error?.line, compiled.error?.unsupported) };
        }
        this.textSources.set(compiled.module.id, source);
        this.scripts.set(compiled.module.id, {
          module: compiled.module,
          executor: (bars, inputs) => runtime.execute(compiled.module as ScriptModule, bars, inputs),
        });
        return { id: compiled.module.id };
      }
      const runtime = this.runtimes.python ?? createPythonRuntime();
      this.runtimes.python = runtime;
      const compiled = await runtime.compile(source, name);
      if (compiled.error || !compiled.module) {
        return { error: formatScriptError(compiled.error?.message ?? 'Python compilation failed', compiled.error?.line, compiled.error?.unsupported) };
      }
      this.textSources.set(compiled.module.id, source);
      this.scripts.set(compiled.module.id, {
        module: compiled.module,
        executor: (bars, inputs) => runtime.execute(compiled.module as ScriptModule, bars, inputs),
      });
      return { id: compiled.module.id };
    } catch (failure) {
      return { error: failure instanceof Error ? failure.message : String(failure) };
    }
  }

  async compute(pluginId: string, bars: readonly Bar[], inputs: IndicatorInputs): Promise<readonly Plot[]> {
    const builtin = this.executors.get(pluginId);
    if (builtin) return builtin.compute(bars, inputs).plots;
    const script = this.scripts.get(pluginId);
    if (!script) throw new Error(`Unknown indicator plugin '${pluginId}'`);
    const result = await script.executor(bars, inputs);
    if (result.error) {
      throw new Error(formatScriptError(result.error.message, result.error.line));
    }
    return result.plots;
  }

  registeredSource(id: string): string | undefined {
    return this.textSources.get(id);
  }

  dispose(): void {
    for (const runtime of Object.values(this.runtimes)) runtime?.dispose();
    this.scripts.clear();
    this.textSources.clear();
  }
}

function formatScriptError(message: string, line?: number, unsupported?: string): string {
  const suffix = line === undefined ? '' : ` (line ${line})`;
  const detail = unsupported === undefined ? '' : ` [unsupported: ${unsupported}]`;
  return `${message}${suffix}${detail}`;
}

/** Creates the IndicatorService used by the renderer shell (src/shared/controller.ts). */
export function createIndicatorService(options?: ConstructorParameters<typeof IndicatorRegistry>[0]): IndicatorService {
  const registry = new IndicatorRegistry(options);
  return {
    compute(pluginId, bars, inputs) {
      return registry.compute(pluginId, bars, inputs);
    },
    registerScript(source, language, name) {
      return registry.registerScript(source, language, name);
    },
    listPlugins() {
      return registry.listPlugins();
    },
  };
}

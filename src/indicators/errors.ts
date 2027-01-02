import type { ScriptCompileError } from '../shared/types.js';

/** Structured script error surfaced by compile and compute paths. */
export interface ScriptError {
  readonly message: string;
  readonly line?: number;
  readonly unsupported?: string;
}

/** Human-readable one-line rendering of a structured script error. */
export function formatScriptError(error: ScriptError): string {
  const suffix = error.line === undefined ? '' : ` (line ${error.line})`;
  const detail = error.unsupported === undefined ? '' : ` [unsupported: ${error.unsupported}]`;
  return `${error.message}${suffix}${detail}`;
}

/** Normalizes an unknown failure (throw or ScriptResult.error) into a ScriptError. */
export function toScriptError(failure: unknown): ScriptError {
  if (typeof failure === 'string') return { message: failure };
  if (failure instanceof ScriptComputeError) return failure.detail;
  if (failure && typeof failure === 'object') {
    const obj = failure as Record<string, unknown>;
    const message = typeof obj['message'] === 'string' && obj['message'].length > 0
      ? obj['message']
      : 'Script execution failed';
    const line = typeof obj['line'] === 'number' && Number.isFinite(obj['line']) ? obj['line'] : undefined;
    const unsupported = typeof obj['unsupported'] === 'string' && obj['unsupported'].length > 0
      ? obj['unsupported']
      : undefined;
    return { message, ...(line === undefined ? {} : { line }), ...(unsupported === undefined ? {} : { unsupported }) };
  }
  return { message: failure === undefined ? 'Script execution failed' : String(failure) };
}

export function toCompileError(error: ScriptCompileError): ScriptError {
  return {
    message: error.message,
    ...(error.line === undefined ? {} : { line: error.line }),
    ...(error.unsupported === undefined ? {} : { unsupported: error.unsupported }),
  };
}

/** Thrown by IndicatorService.compute when a compiled script fails during evaluation. */
export class ScriptComputeError extends Error {
  readonly detail: ScriptError;

  constructor(detail: ScriptError) {
    super(formatScriptError(detail));
    this.name = 'ScriptComputeError';
    this.detail = detail;
  }
}

import type { Bar, IndicatorInputs, Plot, ScriptLanguage, ScriptModule } from '../shared/types.js';
import type { ScriptError } from './errors.js';

/** Channel tag distinguishing unified indicator worker traffic from legacy worker messages. */
export const INDICATOR_WORKER_CHANNEL = 'ochart:indicator-worker';

export interface IndicatorWorkerCompileRequest {
  readonly channel: typeof INDICATOR_WORKER_CHANNEL;
  readonly id: number;
  readonly runtime: 'quickjs' | 'python';
  readonly kind: 'compile';
  readonly source: string;
  readonly language: ScriptLanguage;
  readonly name?: string;
  readonly indexURL?: string;
}

export interface IndicatorWorkerExecuteRequest {
  readonly channel: typeof INDICATOR_WORKER_CHANNEL;
  readonly id: number;
  readonly runtime: 'quickjs' | 'python';
  readonly kind: 'execute';
  readonly source: string;
  readonly language: ScriptLanguage;
  readonly bars: readonly Bar[];
  readonly inputs: IndicatorInputs;
  readonly styles?: Readonly<Record<string, string>>;
  readonly indexURL?: string;
  readonly interruptBuffer?: Uint8Array;
}

export interface IndicatorWorkerProbeRequest {
  readonly channel: typeof INDICATOR_WORKER_CHANNEL;
  readonly id: number;
  readonly runtime: 'quickjs' | 'python';
  readonly kind: 'probe';
}

export type IndicatorWorkerRequest =
  | IndicatorWorkerCompileRequest
  | IndicatorWorkerExecuteRequest
  | IndicatorWorkerProbeRequest;

export type IndicatorWorkerResponse =
  | { readonly channel: typeof INDICATOR_WORKER_CHANNEL; readonly id: number; readonly ok: true; readonly module?: ScriptModule; readonly plots?: readonly Plot[] }
  | { readonly channel: typeof INDICATOR_WORKER_CHANNEL; readonly id: number; readonly ok: false; readonly error: ScriptError };

export function isIndicatorWorkerRequest(value: unknown): value is IndicatorWorkerRequest {
  if (!value || typeof value !== 'object') return false;
  const obj = value as Record<string, unknown>;
  return obj['channel'] === INDICATOR_WORKER_CHANNEL &&
    typeof obj['id'] === 'number' &&
    (obj['runtime'] === 'quickjs' || obj['runtime'] === 'python') &&
    (obj['kind'] === 'compile' || obj['kind'] === 'execute' || obj['kind'] === 'probe');
}

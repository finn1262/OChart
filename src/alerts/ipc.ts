import type { Bar } from '../shared/types.js';
import { AlertManager } from './manager.js';
import type { AlertRule } from './types.js';

type IpcHandler = (...args: unknown[]) => unknown;
type IpcRegister = (channel: string, listener: IpcHandler) => void;

function validateRule(raw: unknown): AlertRule {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) throw new Error('Invalid alert rule');
  const rule = raw as Record<string, unknown>;
  if (typeof rule.id !== 'string' || !rule.series || typeof rule.series !== 'object') throw new Error('Invalid alert rule');
  const series = rule.series as Record<string, unknown>;
  if (typeof series.venue !== 'string' || typeof series.symbol !== 'string' || typeof series.timeframe !== 'string') {
    throw new Error('Invalid alert series');
  }
  if (!Number.isFinite(rule.level) || (rule.level as number) <= 0) throw new Error('Invalid alert level');
  if (!['crossing_up', 'crossing_down', 'crossing_either'].includes(String(rule.condition))
    || !['once', 'every_crossing'].includes(String(rule.frequency))) throw new Error('Invalid alert condition or frequency');
  return {
    id: rule.id,
    series: { venue: series.venue, symbol: series.symbol, timeframe: series.timeframe },
    level: rule.level as number,
    condition: rule.condition as AlertRule['condition'],
    frequency: rule.frequency as AlertRule['frequency'],
    enabled: rule.enabled !== false,
    ...(typeof rule.webhookUrl === 'string' ? { webhookUrl: rule.webhookUrl } : {}),
    ...(typeof rule.secretId === 'string' ? { secretId: rule.secretId } : {}),
  };
}

function validateBarInput(raw: unknown): Bar {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) throw new Error('Invalid bar');
  const bar = raw as Record<string, unknown>;
  if (bar.forming === true) throw new Error('Forming bars cannot trigger alerts');
  if (!Number.isFinite(bar.time) || !Number.isFinite(bar.open) || !Number.isFinite(bar.high)
    || !Number.isFinite(bar.low) || !Number.isFinite(bar.close) || !Number.isFinite(bar.volume)) {
    throw new Error('Invalid OHLCV values');
  }
  return {
    time: bar.time as number,
    open: bar.open as number,
    high: bar.high as number,
    low: bar.low as number,
    close: bar.close as number,
    volume: bar.volume as number,
  };
}

/** Registers additive alert IPC handlers; sender validation is supplied by main. */
export function bindAlertIpc(
  register: IpcRegister,
  assertSender: (event: unknown) => void,
  manager: AlertManager,
): void {
  register('alerts:state', (event) => { assertSender(event); return manager.stateJson; });
  register('alerts:log', (event) => { assertSender(event); return manager.log; });
  register('alerts:add-rule', (event, raw) => { assertSender(event); manager.addRule(validateRule(raw)); });
  register('alerts:remove-rule', (event, id) => {
    assertSender(event);
    if (typeof id !== 'string') throw new Error('Invalid rule id');
    manager.removeRule(id);
  });
  register('alerts:set-enabled', (event, id, enabled) => {
    assertSender(event);
    if (typeof id !== 'string' || typeof enabled !== 'boolean') throw new Error('Invalid arguments');
    manager.setEnabled(id, enabled);
  });
  register('alerts:rearm', (event, id) => {
    assertSender(event);
    if (typeof id !== 'string') throw new Error('Invalid rule id');
    manager.rearmRule(id);
  });
  register('alerts:set-secret', (event, id, secret) => {
    assertSender(event);
    if (typeof id !== 'string' || typeof secret !== 'string') throw new Error('Invalid secret arguments');
    manager.setSecret(id, secret);
  });
  register('alerts:evaluate', async (event, rawBar) => {
    assertSender(event);
    return manager.evaluateClosed(validateBarInput(rawBar));
  });
}
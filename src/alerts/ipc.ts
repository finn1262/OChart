import type { Bar } from '../shared/types.js';
import { AlertManager } from './manager.js';
import { parseAlertRule, parseAlertSeriesKey } from './validation.js';

type IpcHandler = (...args: unknown[]) => unknown;
type IpcRegister = (channel: string, listener: IpcHandler) => void;

function validateBarInput(raw: unknown): Bar {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) throw new Error('Invalid bar');
  const bar = raw as Record<string, unknown>;
  if (bar.forming === true) throw new Error('Forming bars cannot trigger alerts');
  for (const key of ['time', 'open', 'high', 'low', 'close', 'volume']) {
    const value = bar[key];
    if (typeof value !== 'number' || !Number.isFinite(value)) throw new Error('Invalid OHLCV values');
  }
  if (!Number.isInteger(bar.time) || (bar.time as number) < 0) throw new Error('Invalid bar time');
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
  register('alerts:add-rule', (event, raw) => { assertSender(event); manager.addRule(parseAlertRule(raw)); });
  register('alerts:remove-rule', (event, id) => {
    assertSender(event);
    if (typeof id !== 'string' || id.length === 0 || id.length > 64) throw new Error('Invalid rule id');
    manager.removeRule(id);
  });
  register('alerts:set-enabled', (event, id, enabled) => {
    assertSender(event);
    if (typeof id !== 'string' || id.length === 0 || id.length > 64 || typeof enabled !== 'boolean') {
      throw new Error('Invalid arguments');
    }
    manager.setEnabled(id, enabled);
  });
  register('alerts:rearm', (event, id) => {
    assertSender(event);
    if (typeof id !== 'string' || id.length === 0 || id.length > 64) throw new Error('Invalid rule id');
    manager.rearmRule(id);
  });
  register('alerts:set-secret', (event, id, secret) => {
    assertSender(event);
    if (typeof id !== 'string' || typeof secret !== 'string') throw new Error('Invalid secret arguments');
    manager.setSecret(id, secret);
  });
  register('alerts:evaluate', async (event, rawBar, rawSeries) => {
    assertSender(event);
    return manager.evaluateClosed(validateBarInput(rawBar), parseAlertSeriesKey(rawSeries));
  });
}
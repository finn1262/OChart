import { mkdirSync, mkdtempSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { afterEach, describe, expect, it } from 'vitest';
import { alertRuntimeWarnings, createAlertManager, loadAlertStateFromDisk } from '../../src/alerts/manager.js';

const dirs: string[] = [];
afterEach(() => {
  for (const dir of dirs.splice(0)) rmSync(dir, { recursive: true, force: true });
});

function tempDir(): string {
  const dir = mkdtempSync(path.join(tmpdir(), 'ochart-alerts-'));
  dirs.push(dir);
  return dir;
}

describe('alert state startup resilience', () => {
  it('createAlertManager survives corrupt alerts.json, quarantines it and surfaces a warning', () => {
    const dir = tempDir();
    writeFileSync(path.join(dir, 'alerts.json'), '{"schemaVersion":99,"rules":"corrupt"}');
    const manager = createAlertManager(dir);
    expect(manager.stateJson).toContain('"rules":[]');
    const quarantined = readdirSync(dir).filter((name) => name.startsWith('alerts.corrupt.') && name.endsWith('.json'));
    expect(quarantined).toHaveLength(1);
    expect(alertRuntimeWarnings().some((w) => w.includes(quarantined[0] as string))).toBe(true);
  });

  it('loadAlertStateFromDisk ignores missing files and keeps valid state', () => {
    const dir = tempDir();
    expect(loadAlertStateFromDisk(dir)).toEqual({ initialStateJson: null, warnings: [] });
    const valid = JSON.stringify({ schemaVersion: 1, rules: [], statuses: {}, dedupeKeys: [], log: [] });
    writeFileSync(path.join(dir, 'alerts.json'), valid);
    expect(loadAlertStateFromDisk(dir)).toEqual({ initialStateJson: valid, warnings: [] });
  });

  it('records a visible warning when alert persistence fails', () => {
    const dir = tempDir();
    // A directory at alerts.json blocks atomic rename so persistence fails visibly.
    mkdirSync(path.join(dir, 'alerts.json'));
    const manager = createAlertManager(dir);
    manager.addRule({
      id: 'r1', series: { venue: 'BINANCE', symbol: 'BTCUSDT', timeframe: '1m' },
      level: 100, condition: 'crossing_up', frequency: 'once', enabled: true,
    });
    expect(alertRuntimeWarnings().some((w) => w.startsWith('Failed to persist alert state:'))).toBe(true);
  });
});
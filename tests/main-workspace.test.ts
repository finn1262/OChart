import { afterEach, describe, expect, it, vi } from 'vitest';
import { createHash } from 'node:crypto';
import {
  existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, utimesSync, writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

vi.mock('electron', () => ({
  app: { getPath: () => '' },
  BrowserWindow: class {},
  dialog: { showOpenDialog: vi.fn(), showSaveDialog: vi.fn() },
  ipcMain: { handle: vi.fn() },
}));

import {
  STALE_TEMP_MAX_AGE_MS, archiveQuarantineFiles, atomicWrite, cleanupStaleTempFiles,
  loadWorkspaceSnapshot, workspaceQuarantineWarnings, writeQuarantineFile,
} from '../src/main/ipc.js';
import { loadAlertStateFromDisk } from '../src/alerts/manager.js';

const dirs: string[] = [];
afterEach(() => {
  for (const dir of dirs.splice(0)) rmSync(dir, { recursive: true, force: true });
});

function tempDir(): string {
  const dir = mkdtempSync(path.join(tmpdir(), 'ochart-main-ws-'));
  dirs.push(dir);
  return dir;
}

const validDoc = {
  version: 1,
  activeLayoutId: 'layout-main',
  layouts: [{
    id: 'layout-main', name: 'Main', kind: '1', syncCrosshair: false,
    panes: [{
      id: 'p1',
      symbol: { symbol: 'BTCUSDT', description: 'BTC', venue: 'binance', market: 'spot' },
      timeframe: { id: '1m', value: 1, unit: 'minutes' },
      chartType: 'candles', volume: true,
      priceScale: { mode: 'regular', auto: true, invert: false },
      studies: [], drawings: [],
    }],
  }],
  watchlists: [],
  preferences: { theme: 'dark', feedStateVisible: true, showWatchlist: true, showDrawingToolbar: true },
};

function envelope(document: unknown): string {
  return JSON.stringify({
    version: 1,
    checksum: createHash('sha256').update(JSON.stringify(document)).digest('hex'),
    document,
  });
}

describe('workspace atomic persistence', () => {
  it('serializes concurrent atomicWrite calls and removes temp files on failure', async () => {
    const dir = tempDir();
    const target = path.join(dir, 'workspace.json');
    const writes = Array.from({ length: 12 }, (_, i) => `value-${i}`);
    await Promise.all(writes.map((value) => atomicWrite(target, value)));
    expect(readFileSync(target, 'utf8')).toBe('value-11');
    expect(readdirSync(dir).filter((name) => name.endsWith('.tmp'))).toEqual([]);

    // Renaming over a directory fails; the partially written temp file must not leak.
    const blocked = path.join(dir, 'blocked.json');
    mkdirSync(blocked);
    await expect(atomicWrite(blocked, 'x')).rejects.toThrow();
    expect(readdirSync(dir).filter((name) => name.endsWith('.tmp'))).toEqual([]);

    const nested = path.join(dir, 'cache', 'binance', 'btcusdt', '1m.json');
    await atomicWrite(nested, '{"bars":[]}');
    expect(readFileSync(nested, 'utf8')).toBe('{"bars":[]}');
  });

  it('cleans only stale managed temp files, including nested cache temps', async () => {
    const dir = tempDir();
    const oldWorkspace = path.join(dir, 'workspace.json.111.1000.1.tmp');
    const oldAlert = path.join(dir, 'alerts.json.111.1000.tmp');
    const fresh = path.join(dir, 'appearance.json.111.2000.2.tmp');
    const unrelated = path.join(dir, 'notes.tmp');
    const nestedDir = path.join(dir, 'cache', 'binance');
    mkdirSync(nestedDir, { recursive: true });
    const nestedOld = path.join(nestedDir, '1m.json.1.2.3.tmp');
    for (const file of [oldWorkspace, oldAlert, fresh, unrelated, nestedOld]) writeFileSync(file, 'x');
    const now = Date.now();
    const oldTime = new Date(now - STALE_TEMP_MAX_AGE_MS - 1000);
    for (const file of [oldWorkspace, oldAlert, nestedOld]) utimesSync(file, oldTime, oldTime);

    const removed = await cleanupStaleTempFiles(dir, { now });
    expect(removed).toHaveLength(3);
    expect(existsSync(oldWorkspace)).toBe(false);
    expect(existsSync(oldAlert)).toBe(false);
    expect(existsSync(nestedOld)).toBe(false);
    expect(existsSync(fresh)).toBe(true);
    expect(existsSync(unrelated)).toBe(true);
  });

  it('allocates unique quarantine filenames for same-millisecond bursts', async () => {
    const dir = tempDir();
    const names = await Promise.all(Array.from({ length: 24 }, () =>
      writeQuarantineFile(dir, 'workspace.corrupt.', '{corrupt')));
    expect(new Set(names).size).toBe(24);
    for (const name of names) {
      expect(name.startsWith('workspace.corrupt.')).toBe(true);
      expect(name.endsWith('.json')).toBe(true);
      expect(readFileSync(path.join(dir, name), 'utf8')).toBe('{corrupt');
    }
  });
});

describe('workspace load, quarantine and warning lifecycle', () => {
  it('loads valid snapshots and rewrites migrated legacy documents without quarantining', async () => {
    const dir = tempDir();
    const valid = envelope(validDoc);
    writeFileSync(path.join(dir, 'workspace.json'), valid);
    const before = workspaceQuarantineWarnings().length;
    expect(await loadWorkspaceSnapshot(dir)).toEqual(validDoc);
    expect(readFileSync(path.join(dir, 'workspace.json'), 'utf8')).toBe(valid);
    expect(workspaceQuarantineWarnings().length).toBe(before);

    const legacy = {
      activeLayoutId: 'layout-main',
      layouts: validDoc.layouts,
      watchlists: [],
      preferences: { feedStateVisible: true, showWatchlist: true, showDrawingToolbar: true },
    };
    writeFileSync(path.join(dir, 'workspace.json'), envelope(legacy));
    const migrated = await loadWorkspaceSnapshot(dir);
    expect(migrated?.version).toBe(1);
    expect(migrated?.preferences.theme).toBe('dark');
    expect(workspaceQuarantineWarnings().length).toBe(before);
    const persisted = JSON.parse(readFileSync(path.join(dir, 'workspace.json'), 'utf8')) as {
      version: number; checksum: string; document: unknown;
    };
    expect(persisted.version).toBe(1);
    expect(persisted.checksum).toBe(createHash('sha256').update(JSON.stringify(persisted.document)).digest('hex'));
    expect(readdirSync(dir).filter((name) => name.endsWith('.tmp'))).toEqual([]);
  });

  it('quarantines checksum mismatches and invalid schemas, then leaves a clean profile', async () => {
    const dir = tempDir();
    const before = workspaceQuarantineWarnings().length;
    writeFileSync(path.join(dir, 'workspace.json'), JSON.stringify({ version: 1, checksum: 'bad', document: validDoc }));
    expect(await loadWorkspaceSnapshot(dir)).toBeNull();
    const afterChecksum = workspaceQuarantineWarnings();
    expect(afterChecksum.length).toBe(before + 1);
    expect(afterChecksum[afterChecksum.length - 1]).toMatch(/quarantined/i);
    expect(existsSync(path.join(dir, 'workspace.json'))).toBe(false);

    const invalidDoc = { ...validDoc, layouts: 'bad' };
    writeFileSync(path.join(dir, 'workspace.json'), envelope(invalidDoc));
    expect(await loadWorkspaceSnapshot(dir)).toBeNull();
    expect(workspaceQuarantineWarnings().length).toBe(before + 2);
    expect(existsSync(path.join(dir, 'workspace.json'))).toBe(false);
  });

  it('warns once for a corrupt snapshot, removes the active file and archives it on the next load', async () => {
    const dir = tempDir();
    writeFileSync(path.join(dir, 'workspace.json'), '{corrupt');
    const before = workspaceQuarantineWarnings().length;
    expect(await loadWorkspaceSnapshot(dir)).toBeNull();
    const warningsAfter = workspaceQuarantineWarnings();
    expect(warningsAfter.length).toBe(before + 1);
    const quarantined = readdirSync(dir).filter((name) => name.startsWith('workspace.corrupt.') && name.endsWith('.json'));
    expect(quarantined).toHaveLength(1);
    expect(readFileSync(path.join(dir, quarantined[0] as string), 'utf8')).toBe('{corrupt');
    expect(warningsAfter[warningsAfter.length - 1]).toContain(quarantined[0] as string);
    expect(existsSync(path.join(dir, 'workspace.json'))).toBe(false);

    // Second load: the corrupt active file is gone; no repeat warning and the fresh file is archived.
    expect(await loadWorkspaceSnapshot(dir)).toBeNull();
    expect(workspaceQuarantineWarnings().length).toBe(before + 1);
    expect(readdirSync(dir).filter((name) => name.startsWith('workspace.corrupt.'))).toEqual([]);
    expect(readdirSync(path.join(dir, 'quarantine-archive'))).toEqual(quarantined);
  });

  it('archives historical quarantine files at load without re-reporting them and cleans stale temps', async () => {
    const dir = tempDir();
    writeFileSync(path.join(dir, 'workspace.corrupt.123.json'), '{old');
    writeFileSync(path.join(dir, 'alerts.corrupt.456.json'), '{old');
    const stale = path.join(dir, 'appearance.json.99.1000.1.tmp');
    writeFileSync(stale, '{}');
    const past = new Date(Date.now() - STALE_TEMP_MAX_AGE_MS - 5000);
    utimesSync(stale, past, past);
    const before = workspaceQuarantineWarnings();
    expect(await loadWorkspaceSnapshot(dir)).toBeNull();
    expect(workspaceQuarantineWarnings()).toEqual(before);
    expect(before.some((warning) => warning.includes('workspace.corrupt.123.json') || warning.includes('alerts.corrupt.456.json'))).toBe(false);
    expect(readdirSync(dir).filter((name) => name.includes('.corrupt.'))).toEqual([]);
    expect(readdirSync(path.join(dir, 'quarantine-archive')).sort())
      .toEqual(['alerts.corrupt.456.json', 'workspace.corrupt.123.json']);
    expect(existsSync(stale)).toBe(false);
  });

  it('reports unreadable workspace snapshots without crashing', async () => {
    const dir = tempDir();
    mkdirSync(path.join(dir, 'workspace.json'));
    const before = workspaceQuarantineWarnings().length;
    expect(await loadWorkspaceSnapshot(dir)).toBeNull();
    const warnings = workspaceQuarantineWarnings();
    expect(warnings.length).toBe(before + 1);
    expect(warnings[warnings.length - 1]).toMatch(/Could not read workspace snapshot/i);
  });

  it('archiveQuarantineFiles resolves archive name collisions without overwriting', async () => {
    const dir = tempDir();
    const archive = path.join(dir, 'quarantine-archive');
    mkdirSync(archive, { recursive: true });
    writeFileSync(path.join(archive, 'workspace.corrupt.1.json'), 'older');
    writeFileSync(path.join(dir, 'workspace.corrupt.1.json'), 'newer');
    const moved = await archiveQuarantineFiles(dir);
    expect(moved).toEqual(['workspace.corrupt.1.1.json']);
    expect(readFileSync(path.join(archive, 'workspace.corrupt.1.json'), 'utf8')).toBe('older');
    expect(readFileSync(path.join(archive, 'workspace.corrupt.1.1.json'), 'utf8')).toBe('newer');
    expect(readdirSync(dir).filter((name) => name.startsWith('workspace.corrupt.'))).toEqual([]);
  });
});

describe('alert quarantine hardening', () => {
  it('uses unique quarantine filenames for repeated corrupt alert state', () => {
    const dir = tempDir();
    const names: string[] = [];
    for (let i = 0; i < 5; i++) {
      writeFileSync(path.join(dir, 'alerts.json'), '{"schemaVersion":99,"rules":"corrupt"}');
      const result = loadAlertStateFromDisk(dir);
      expect(result.initialStateJson).toBeNull();
      const quarantined = readdirSync(dir).filter((name) => name.startsWith('alerts.corrupt.') && name.endsWith('.json'));
      expect(quarantined).toHaveLength(i + 1);
      names.push(quarantined[quarantined.length - 1] as string);
      expect(existsSync(path.join(dir, 'alerts.json'))).toBe(false);
    }
    expect(new Set(names).size).toBe(5);
    expect(readdirSync(dir).filter((name) => name.endsWith('.tmp'))).toEqual([]);
  });
});

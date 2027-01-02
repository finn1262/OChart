import { afterAll, beforeAll, describe, expect, it, vi } from 'vitest';
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';

const state = vi.hoisted(() => ({
  userData: '',
  openResult: { canceled: false, filePaths: [] as string[] },
  saveResult: { canceled: false, filePath: '' },
}));
const handlers = vi.hoisted(() => new Map<string, (...args: unknown[]) => unknown>());

vi.mock('electron', () => ({
  app: { getPath: () => state.userData },
  BrowserWindow: class {},
  dialog: {
    showOpenDialog: async () => state.openResult,
    showSaveDialog: async () => state.saveResult,
  },
  ipcMain: {
    handle: (channel: string, listener: (...args: unknown[]) => unknown) => {
      handlers.set(channel, listener);
    },
  },
}));

import { bindIpcOwner, migrateWorkspaceDocument, registerIpc } from '../src/main/ipc.js';

const FRAME_URL = 'ochart://renderer/index.html';
const fakeEvent = { sender: { id: 7, isDestroyed: () => false }, senderFrame: { url: FRAME_URL } };

function handler(channel: string): (...args: unknown[]) => unknown {
  const fn = handlers.get(channel);
  if (!fn) throw new Error(`Missing handler ${channel}`);
  return fn;
}

const layout = {
  id: 'layout-main',
  name: 'Main',
  kind: '1',
  syncCrosshair: true,
  panes: [{
    id: 'p1',
    symbol: { symbol: 'BTCUSDT', description: 'BTC', venue: 'BINANCE', market: 'spot' },
    timeframe: { id: '1m', value: 1, unit: 'minutes' },
    chartType: 'candles',
    volume: true,
    priceScale: { mode: 'regular', auto: true, invert: false },
    studies: [],
    drawings: [],
  }],
};

let dir = '';
let openPath = '';
let savePath = '';

beforeAll(() => {
  dir = mkdtempSync(path.join(tmpdir(), 'ochart-main-ipc-'));
  state.userData = dir;
  openPath = path.join(dir, 'import.csv');
  savePath = path.join(dir, 'export.csv');
  writeFileSync(openPath, 'time,open,high,low,close,volume\n1,1,1,1,1,1\n');
  registerIpc();
  const fakeWindow = {
    webContents: {
      id: 7, getURL: () => FRAME_URL, on: () => undefined, isDestroyed: () => false, send: () => undefined,
    },
    on: () => undefined,
  };
  bindIpcOwner(fakeWindow as unknown as Parameters<typeof bindIpcOwner>[0]);
});

afterAll(() => {
  try { rmSync(dir, { recursive: true, force: true }); } catch { /* best effort */ }
});

describe('main workspace migration validation', () => {
  const preferences = { theme: 'dark', feedStateVisible: true, showWatchlist: true, showDrawingToolbar: true };

  it('falls back to the first layout id for legacy documents with missing or unknown activeLayoutId', () => {
    const missing = migrateWorkspaceDocument({ layouts: [layout], watchlists: [], preferences });
    expect(missing.document?.activeLayoutId).toBe('layout-main');
    expect(missing.warnings[0]).toContain('version 0');
    const unknown = migrateWorkspaceDocument({ activeLayoutId: 'nope', layouts: [layout], watchlists: [], preferences });
    expect(unknown.document?.activeLayoutId).toBe('layout-main');
  });

  it('rejects v1 documents whose activeLayoutId does not match a layout', () => {
    const result = migrateWorkspaceDocument({
      version: 1, activeLayoutId: 'missing', layouts: [layout], watchlists: [], preferences,
    });
    expect(result.document).toBeNull();
    expect(result.warnings.join(' ')).toContain('activeLayoutId');
  });

  it('rejects prototype-key timeframe units such as toString/constructor', () => {
    for (const unit of ['toString', 'constructor', 'valueOf', '__proto__']) {
      const result = migrateWorkspaceDocument({
        version: 1,
        activeLayoutId: 'layout-main',
        layouts: [{ ...layout, panes: [{ ...layout.panes[0], timeframe: { id: 'x', value: 1, unit } }] }],
        watchlists: [],
        preferences,
      });
      expect(result.document, unit).toBeNull();
      expect(result.warnings.join(' '), unit).toContain('outside supported bounds');
    }
  });
});

describe('main dialog path provenance', () => {
  it('requires dialog-selected paths for import:read and export:write and consumes grants once', async () => {
    const open = handler('dialog:open');
    const read = handler('import:read');
    const save = handler('dialog:save');
    const write = handler('export:write');

    await expect(read(fakeEvent, openPath)).rejects.toThrow(/not selected through the file dialog/);

    state.openResult = { canceled: false, filePaths: [openPath] };
    expect(await open(fakeEvent)).toEqual({ canceled: false, filePaths: [openPath] });
    expect(await read(fakeEvent, openPath)).toContain('time,open,high,low,close,volume');
    await expect(read(fakeEvent, openPath)).rejects.toThrow(/not selected through the file dialog/);

    const unapprovedSave = path.join(dir, 'unapproved.csv');
    await expect(write(fakeEvent, unapprovedSave, 'x')).rejects.toThrow(/not selected through the file dialog/);
    state.saveResult = { canceled: false, filePath: savePath };
    expect(await save(fakeEvent, 'export.csv')).toEqual({ canceled: false, filePath: savePath });
    await write(fakeEvent, savePath, 'hello');
    expect(readFileSync(savePath, 'utf8')).toBe('hello');
    await expect(write(fakeEvent, savePath, 'again')).rejects.toThrow(/not selected through the file dialog/);
  });
});

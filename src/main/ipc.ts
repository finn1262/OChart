import { BrowserWindow, app, dialog, ipcMain } from 'electron';
import { createHash } from 'node:crypto';
import { promises as fs, readdirSync } from 'node:fs';
import path from 'node:path';
import {
  MAX_SOCKET_MESSAGE_BYTES, MAX_SOCKETS_PER_WINDOW,
  sanitizeRelativePath, validateOutboundUrl,
} from './security.js';
import type { WorkspaceDocument } from '../shared/types.js';
import { validateFetchInit, validateWorkspaceDocument } from './validation.js';
import { alertRuntimeWarnings, createAlertManager } from '../alerts/manager.js';
import { bindAlertIpc } from '../alerts/ipc.js';
import { sanitizeDetail } from '../alerts/redact.js';
import { RANGE_BOUNDS, TIMEFRAME_BOUNDS } from '../data/timeframes.js';
import type { TimeframeUnit } from '../shared/types.js';

const MAX_RESPONSE_BYTES = 8 * 1024 * 1024;
const MAX_FILE_BYTES = 32 * 1024 * 1024;
const MAX_REDIRECTS = 3;
const MOCK_SOCKET_ID = 'mock-latency';
const MOCK_INTERVAL_MS: Readonly<Record<string, number>> = Object.freeze({
  '1s': 1000,
  '1m': 60_000,
  '5m': 300_000,
});
let expectedFrameUrl = '';
let ownerWebContentsId = -1;
const sockets = new Map<string, { ws: WebSocket; owner: number }>();
const mockBuckets = new Map<number, number>();
let socketSequence = 0;

const IMPORT_EXTENSIONS: ReadonlySet<string> = new Set(['.csv', '.json', '.txt']);
const EXPORT_EXTENSIONS: ReadonlySet<string> = new Set(['.csv', '.json']);
const QUARANTINE_PREFIXES: readonly string[] = ['workspace.corrupt.', 'alerts.corrupt.'];
const runtimeWorkspaceWarnings: string[] = [];

/** Validates an absolute file path chosen through the OS file dialog. */
export function validateExternalFile(filePath: unknown, extensions: ReadonlySet<string>): string {
  if (typeof filePath !== 'string' || filePath.length === 0 || filePath.length > 4096
    || filePath.includes('\0') || !path.isAbsolute(filePath)) {
    throw new Error('Invalid file path');
  }
  if (!extensions.has(path.extname(filePath).toLowerCase())) throw new Error('Unsupported file extension');
  return filePath;
}


function pushWorkspaceWarning(warning: string): void {
  runtimeWorkspaceWarnings.push(sanitizeDetail(warning));
  while (runtimeWorkspaceWarnings.length > 16) runtimeWorkspaceWarnings.shift();
}

function validateWorkspaceDocumentAndTimeframes(document: WorkspaceDocument): void {
  validateWorkspaceDocument(document);
  for (const layout of document.layouts) {
    for (const pane of layout.panes) {
      const tf = pane.timeframe;
      const bounds = tf.unit === 'ranges' ? RANGE_BOUNDS : TIMEFRAME_BOUNDS[tf.unit as TimeframeUnit];
      if (!bounds || !Number.isInteger(tf.value) || tf.value < bounds.min || tf.value > bounds.max) {
        throw new Error(`Workspace timeframe ${tf.id} is outside supported bounds`);
      }
    }
  }
}

/**
 * Forward migration hook for legacy workspace records (version 0 -> version 1).
 * Validates the resulting v1 document against the workspace and timeframe schemas;
 * invalid documents are rejected so `workspace:load` can quarantine them.
 */
export function migrateWorkspaceDocument(raw: unknown): { document: WorkspaceDocument | null; warnings: readonly string[] } {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
    return { document: null, warnings: ['Workspace root is not an object'] };
  }
  const d = raw as Record<string, unknown>;
  const version = d.version === undefined ? 0 : d.version;
  let candidate: WorkspaceDocument;
  let warnings: string[];
  if (version === 0) {
    if (!Array.isArray(d.layouts) || d.layouts.length === 0) {
      return { document: null, warnings: ['Legacy workspace has no layouts'] };
    }
    const prefs = d.preferences && typeof d.preferences === 'object' && !Array.isArray(d.preferences)
      ? d.preferences as Record<string, unknown> : {};
    candidate = {
      version: 1,
      activeLayoutId: typeof d.activeLayoutId === 'string' && d.activeLayoutId.length > 0
        ? d.activeLayoutId : 'layout-imported',
      layouts: d.layouts as WorkspaceDocument['layouts'],
      watchlists: Array.isArray(d.watchlists) ? d.watchlists as WorkspaceDocument['watchlists'] : [],
      preferences: {
        theme: 'dark',
        feedStateVisible: prefs.feedStateVisible !== false,
        showWatchlist: prefs.showWatchlist !== false,
        showDrawingToolbar: prefs.showDrawingToolbar !== false,
      },
    };
    warnings = ['Migrated workspace from version 0 to version 1'];
  } else if (version === 1) {
    candidate = raw as WorkspaceDocument;
    warnings = [];
  } else {
    return { document: null, warnings: [`Unsupported workspace version ${String(version)}`] };
  }
  try {
    validateWorkspaceDocumentAndTimeframes(candidate);
  } catch (error) {
    return { document: null, warnings: [`Invalid workspace: ${String(error)}`] };
  }
  return { document: candidate, warnings };
}

/** Lists quarantined corrupt workspace/alert snapshots and runtime failures for a visible UI warning. */
export function workspaceQuarantineWarnings(dir = workspaceDir()): readonly string[] {
  const files: string[] = [];
  try {
    files.push(...readdirSync(dir)
      .filter((name) => QUARANTINE_PREFIXES.some((prefix) => name.startsWith(prefix)) && name.endsWith('.json'))
      .sort()
      .slice(-8)
      .map((name) => `A corrupt local file was quarantined as ${name}; the last valid state was loaded instead.`));
  } catch {
    // Directory may not exist yet.
  }
  return [...files, ...runtimeWorkspaceWarnings, ...alertRuntimeWarnings()].slice(-16);
}
/** Epoch-aligned monotonic timestamp: comparable with `performance.timeOrigin + performance.now()` in the renderer. */
function monotonicEpochMs(): number {
  return performance.timeOrigin + performance.now();
}

/** Reads the timeframe bucket from either a REST `interval=` query or a WS `@kline_<interval>` stream. */
function parseMockBucketMs(rawUrl: string): number | undefined {
  try {
    const url = new URL(rawUrl);
    const interval = url.searchParams.get('interval') ?? /@kline_([0-9]+[sm])/.exec(url.pathname)?.[1] ?? null;
    const bucket = interval === null ? undefined : MOCK_INTERVAL_MS[interval];
    if (bucket !== undefined) return bucket;
  } catch {
    // No recognizable kline interval (for example a trade-channel or malformed URL).
  }
  return undefined;
}

/** Deterministic synthetic Binance-shaped klines used only by the env-gated latency test bridge. */
function mockKlines(limit: number, endTime: number, bucketMs: number): string {
  const count = Math.max(1, Math.min(Math.trunc(limit), 1000));
  const lastOpen = Math.floor(endTime / bucketMs) * bucketMs;
  const rows: (number | string)[][] = [];
  for (let i = count - 1; i >= 0; i--) {
    const t = lastOpen - i * bucketMs;
    const open = 100 + Math.sin(t / bucketMs / 17) * 4;
    const close = 100 + Math.sin((t / bucketMs + 1) / 17) * 4;
    const high = Math.max(open, close) + 0.5;
    const low = Math.min(open, close) - 0.5;
    rows.push([t, open.toFixed(2), high.toFixed(2), low.toFixed(2), close.toFixed(2), '10.0']);
  }
  return JSON.stringify(rows);
}

export function bindIpcOwner(win: BrowserWindow): void {
  const contentsId = win.webContents.id;
  expectedFrameUrl = win.webContents.getURL();
  ownerWebContentsId = contentsId;
  win.webContents.on('did-navigate', () => {
    expectedFrameUrl = win.webContents.getURL();
  });
  win.on('closed', () => {
    for (const [id, entry] of sockets) {
      if (entry.owner === ownerWebContentsId) {
        entry.ws.close();
        sockets.delete(id);
      }
    }
    ownerWebContentsId = -1;
    expectedFrameUrl = '';
    mockBuckets.delete(contentsId);
  });
}

function assertSender(event: Electron.IpcMainInvokeEvent): Electron.WebContents {
  if (event.sender.isDestroyed()) throw new Error('Sender is destroyed');
  const frameUrl = event.senderFrame?.url ?? '';
  if (ownerWebContentsId < 0 || event.sender.id !== ownerWebContentsId || !frameUrl.startsWith('ochart://renderer/') || frameUrl !== expectedFrameUrl) {
    throw new Error('Invalid IPC sender');
  }
  return event.sender;
}

function checksum(content: string): string {
  return createHash('sha256').update(content).digest('hex');
}

const writeQueues = new Map<string, Promise<void>>();
let writeSequence = 0;

/** Serializes writes per target so rapid appearance changes cannot reorder or collide. */
function atomicWrite(target: string, content: string): Promise<void> {
  const previous = writeQueues.get(target) ?? Promise.resolve();
  const next = previous.catch(() => undefined).then(async () => {
    await fs.mkdir(path.dirname(target), { recursive: true });
    const temp = `${target}.${process.pid}.${Date.now()}.${++writeSequence}.tmp`;
    await fs.writeFile(temp, content, 'utf8');
    const handle = await fs.open(temp, 'r+');
    try {
      await handle.sync();
    } finally {
      await handle.close();
    }
    await fs.rename(temp, target);
  });
  writeQueues.set(target, next);
  // Consume the rejection before cleanup so .then() never creates a derived
  // unhandled rejection when an atomic write fails.
  void next.then(() => undefined, () => undefined).then(() => {
    if (writeQueues.get(target) === next) writeQueues.delete(target);
  });
  return next;
}

function workspaceDir(): string {
  return path.join(app.getPath('userData'), 'workspace');
}

async function fetchAllowed(rawUrl: string, init: RequestInit): Promise<string> {
  let current = validateOutboundUrl(rawUrl, 'https').toString();
  for (let redirect = 0; redirect <= MAX_REDIRECTS; redirect++) {
    const response = await fetch(current, { ...init, redirect: 'manual', signal: AbortSignal.timeout(20000) });
    if (response.status >= 300 && response.status < 400) {
      const location = response.headers.get('location');
      if (!location) throw new Error('Redirect without location');
      current = validateOutboundUrl(new URL(location, current).toString(), 'https').toString();
      continue;
    }
    const array = await response.arrayBuffer();
    if (array.byteLength > MAX_RESPONSE_BYTES) throw new Error('Response exceeds limit');
    return new TextDecoder().decode(array);
  }
  throw new Error('Too many redirects');
}

export function registerIpc(): void {
  const registerAlert = (channel: string, listener: (...args: unknown[]) => unknown): void => {
    ipcMain.handle(channel, (event, ...args: unknown[]) => listener(event, ...args));
  };
  bindAlertIpc(registerAlert, (event) => assertSender(event as Electron.IpcMainInvokeEvent), createAlertManager(workspaceDir()));
  // Narrowly scoped deterministic mock bridge for E2E latency tests. Never registered in normal runs.
  if (process.env.OCHART_LATENCY_TEST === '1') {
    ipcMain.handle('latency:mock:open', (event, rawUrl: string) => {
      const sender = assertSender(event);
      // Only the kline socket advertises an interval; trade sockets must not overwrite the bucket.
      const bucket = typeof rawUrl === 'string' ? parseMockBucketMs(rawUrl) : undefined;
      if (bucket !== undefined) mockBuckets.set(sender.id, bucket);
      sender.send('net:socket:status', MOCK_SOCKET_ID, 'OPEN');
      return MOCK_SOCKET_ID;
    });
    ipcMain.handle('latency:mock:history', (event, rawUrl: string) => {
      assertSender(event);
      if (typeof rawUrl !== 'string') throw new Error('Invalid mock history URL');
      const url = new URL(rawUrl);
      const limit = Number(url.searchParams.get('limit') ?? '500');
      const endTime = Number(url.searchParams.get('endTime') ?? Date.now());
      return mockKlines(
        Number.isFinite(limit) ? limit : 500,
        Number.isFinite(endTime) ? endTime : Date.now(),
        parseMockBucketMs(rawUrl) ?? 60_000,
      );
    });
    ipcMain.handle('latency:mock:emit', (event, text: string) => {
      const sender = assertSender(event);
      if (typeof text !== 'string' || Buffer.byteLength(text) > MAX_SOCKET_MESSAGE_BYTES) {
        throw new Error('Invalid mock message');
      }
      // Verify the injected kline matches the interval advertised on the mock WS URL.
      const bucketMs = mockBuckets.get(sender.id) ?? 60_000;
      try {
        const parsed = JSON.parse(text) as { k?: { t?: unknown } };
        const barTime = parsed.k?.t;
        if (typeof barTime !== 'number' || !Number.isFinite(barTime) || barTime % bucketMs !== 0) {
          throw new Error('Mock message bucket does not match WS interval');
        }
      } catch {
        throw new Error(`Invalid mock kline message (bucketMs=${bucketMs})`);
      }
      const receivedAt = monotonicEpochMs();
      sender.send('net:socket:message', MOCK_SOCKET_ID, text, receivedAt);
      return receivedAt;
    });
  }

  ipcMain.handle('net:fetch', async (event, rawUrl: string, initJson?: string) => {
    assertSender(event);
    if (typeof rawUrl !== 'string' || (initJson !== undefined && typeof initJson !== 'string')) {
      throw new Error('Invalid fetch arguments');
    }
    return fetchAllowed(rawUrl, validateFetchInit(initJson));
  });

  ipcMain.handle('net:socket:open', (event, rawUrl: string, protocols?: readonly string[]) => {
    const sender = assertSender(event);
    if (typeof rawUrl !== 'string') throw new Error('Invalid socket URL');
    validateOutboundUrl(rawUrl, 'wss');
    const owned = [...sockets.values()].filter((s) => s.owner === sender.id).length;
    if (owned >= MAX_SOCKETS_PER_WINDOW) throw new Error('Socket limit reached');
    const id = `sock-${++socketSequence}`;
    const ws = new WebSocket(rawUrl, protocols ? [...protocols] : undefined);
    sockets.set(id, { ws, owner: sender.id });
    const sendStatus = (status: string): void => {
      if (!sender.isDestroyed()) sender.send('net:socket:status', id, status);
    };
    ws.addEventListener('message', (msg) => {
      // Capture receipt before any decoding or size validation so the timestamp marks the true message event.
      const receivedAt = monotonicEpochMs();
      const text = String(msg.data);
      if (Buffer.byteLength(text) > MAX_SOCKET_MESSAGE_BYTES) {
        ws.close();
        sendStatus('ERROR');
        return;
      }
      if (!sender.isDestroyed()) sender.send('net:socket:message', id, text, receivedAt);
    });
    ws.addEventListener('open', () => sendStatus('OPEN'));
    ws.addEventListener('close', () => {
      sockets.delete(id);
      sendStatus('CLOSED');
    });
    ws.addEventListener('error', () => sendStatus('ERROR'));
    return id;
  });

  ipcMain.handle('net:socket:send', (event, id: string, payload: string) => {
    const sender = assertSender(event);
    const entry = sockets.get(id);
    if (!entry || entry.owner !== sender.id) throw new Error('Unknown socket');
    if (Buffer.byteLength(payload) > MAX_SOCKET_MESSAGE_BYTES) throw new Error('Payload exceeds limit');
    if (entry.ws.readyState !== WebSocket.OPEN) throw new Error('Socket is not open');
    entry.ws.send(payload);
  });

  ipcMain.handle('net:socket:close', (event, id: string) => {
    const sender = assertSender(event);
    const entry = sockets.get(id);
    if (entry && entry.owner === sender.id) {
      entry.ws.close();
      sockets.delete(id);
    }
  });

  ipcMain.handle('workspace:load', async (event) => {
    assertSender(event);
    const dir = workspaceDir();
    const file = path.join(dir, 'workspace.json');
    let raw: string | null = null;
    try {
      raw = await fs.readFile(file, 'utf8');
      const parsed: unknown = JSON.parse(raw);
      if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
        throw new Error('Invalid workspace envelope');
      }
      const envelope = parsed as { checksum?: unknown; document?: unknown };
      if (typeof envelope.checksum !== 'string' || envelope.document === undefined
        || envelope.checksum !== checksum(JSON.stringify(envelope.document))) {
        throw new Error('Workspace checksum mismatch');
      }
      const migrated = migrateWorkspaceDocument(envelope.document);
      if (migrated.document === null) throw new Error(migrated.warnings.join('; '));
      if (migrated.warnings.length > 0) {
        const updated = JSON.stringify({
          version: 1, checksum: checksum(JSON.stringify(migrated.document)), document: migrated.document,
        });
        await atomicWrite(file, updated);
      }
      return migrated.document;
    } catch (error) {
      if (raw !== null) {
        await fs.mkdir(dir, { recursive: true });
        await fs.writeFile(path.join(dir, `workspace.corrupt.${Date.now()}.json`), raw);
        pushWorkspaceWarning(`Corrupt workspace quarantined: ${String(error)}`);
      }
      return null;
    }
  });  ipcMain.handle('workspace:status', async (event) => {
    assertSender(event);
    return { warnings: workspaceQuarantineWarnings() };
  });

  ipcMain.handle('import:read', async (event, filePath: string) => {
    assertSender(event);
    const target = validateExternalFile(filePath, IMPORT_EXTENSIONS);
    const stat = await fs.stat(target);
    if (stat.size > MAX_FILE_BYTES) throw new Error('File exceeds limit');
    return fs.readFile(target, 'utf8');
  });

  ipcMain.handle('export:write', async (event, filePath: string, content: string) => {
    assertSender(event);
    if (typeof content !== 'string') throw new Error('Invalid content');
    const target = validateExternalFile(filePath, EXPORT_EXTENSIONS);
    if (Buffer.byteLength(content) > MAX_FILE_BYTES) throw new Error('Content exceeds limit');
    await atomicWrite(target, content);
  });

  ipcMain.handle('workspace:save', async (event, document: WorkspaceDocument) => {
    assertSender(event);
    validateWorkspaceDocumentAndTimeframes(document);
    const dir = workspaceDir();
    await fs.mkdir(dir, { recursive: true });
    const payload = JSON.stringify({ version: 1, checksum: checksum(JSON.stringify(document)), document });
    await fs.appendFile(path.join(dir, 'journal.jsonl'), `${JSON.stringify({ time: Date.now(), document })}\n`, 'utf8');
    await atomicWrite(path.join(dir, 'workspace.json'), payload);
  });

  ipcMain.handle('workspace:journal', async (event, entry: unknown) => {
    assertSender(event);
    await fs.mkdir(workspaceDir(), { recursive: true });
    await fs.appendFile(path.join(workspaceDir(), 'journal.jsonl'), `${JSON.stringify({ time: Date.now(), entry })}\n`, 'utf8');
  });

  ipcMain.handle('workspace:read', async (event, relative: string) => {
    assertSender(event);
    if (typeof relative !== 'string') throw new Error('Invalid path');
    const target = path.join(workspaceDir(), sanitizeRelativePath(relative));
    const stat = await fs.stat(target);
    if (stat.size > MAX_FILE_BYTES) throw new Error('File exceeds limit');
    return fs.readFile(target, 'utf8');
  });

  ipcMain.handle('workspace:write', async (event, relative: string, content: string) => {
    assertSender(event);
    if (typeof relative !== 'string' || typeof content !== 'string') throw new Error('Invalid arguments');
    if (Buffer.byteLength(content) > MAX_FILE_BYTES) throw new Error('File exceeds limit');
    await atomicWrite(path.join(workspaceDir(), sanitizeRelativePath(relative)), content);
  });

  ipcMain.handle('dialog:open', async (event, filters?: readonly { name: string; extensions: readonly string[] }[]) => {
    assertSender(event);
    const result = await dialog.showOpenDialog({
      properties: ['openFile'],
      ...(filters ? { filters: filters.map((f) => ({ name: f.name, extensions: [...f.extensions] })) } : {}),
    });
    return { canceled: result.canceled, filePaths: result.filePaths };
  });

  ipcMain.handle('dialog:save', async (event, defaultName?: string) => {
    assertSender(event);
    const result = await dialog.showSaveDialog(defaultName ? { defaultPath: defaultName } : {});
    return { canceled: result.canceled, filePath: result.filePath };
  });
}
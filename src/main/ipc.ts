import { BrowserWindow, app, dialog, ipcMain } from 'electron';
import { createHash, randomBytes } from 'node:crypto';
import { promises as fs } from 'node:fs';
import path from 'node:path';
import {
  DialogPathGrants, MAX_SOCKET_MESSAGE_BYTES, MAX_SOCKETS_PER_WINDOW,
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
const QUARANTINE_ARCHIVE_DIR = 'quarantine-archive';
/** Atomic-write temp files older than this are safe to delete at startup/load. */
export const STALE_TEMP_MAX_AGE_MS = 5 * 60_000;
// Matches `${target}.${pid}.${timestamp}.${sequence}.tmp` and `${target}.${pid}.${timestamp}.tmp`.
const TEMP_FILE_PATTERN = /\.\d+\.\d+(?:\.\d+)?\.tmp$/;
const runtimeWorkspaceWarnings: string[] = [];
const writeQueues = new Map<string, Promise<void>>();
let writeSequence = 0;
let quarantineSequence = 0;
const openDialogGrants = new DialogPathGrants();
const saveDialogGrants = new DialogPathGrants();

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
  if (!document.layouts.some((layout) => layout.id === document.activeLayoutId)) {
    throw new Error('Workspace activeLayoutId does not match any layout');
  }
  for (const layout of document.layouts) {
    for (const pane of layout.panes) {
      const tf = pane.timeframe;
      const unit = tf.unit as string;
      const bounds = unit === 'ranges'
        ? RANGE_BOUNDS
        : (typeof unit === 'string' && Object.hasOwn(TIMEFRAME_BOUNDS, unit) ? TIMEFRAME_BOUNDS[unit as TimeframeUnit] : undefined);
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
    const layouts = d.layouts as WorkspaceDocument['layouts'];
    const requestedLayoutId = typeof d.activeLayoutId === 'string' && d.activeLayoutId.length > 0 ? d.activeLayoutId : '';
    const layoutIds = new Set<string>();
    for (const layout of layouts) {
      if (layout && typeof layout === 'object' && typeof (layout as { id?: unknown }).id === 'string') {
        layoutIds.add((layout as { id: string }).id);
      }
    }
    const first = layouts[0] as { id?: unknown } | undefined;
    const firstLayoutId = first && typeof first === 'object' && typeof first.id === 'string' ? first.id : '';
    // Prefer an explicit valid id, otherwise fall back to the first layout so the
    // migrated document stays valid in the renderer instead of being silently reset.
    const activeLayoutId = layoutIds.has(requestedLayoutId) ? requestedLayoutId : firstLayoutId;
    candidate = {
      version: 1,
      activeLayoutId,
      layouts,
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

/**
 * Loads and validates `workspace.json` from `dir`, quarantining corrupt snapshots
 * under a unique name and removing the corrupt active file so the next launch is clean.
 */
export async function loadWorkspaceSnapshot(dir: string): Promise<WorkspaceDocument | null> {
  // Historical quarantine files belong to previous sessions; archive them before this
  // load so only fresh corruption in the current session is surfaced as a warning.
  await archiveQuarantineFiles(dir).catch(() => undefined);
  await cleanupStaleTempFiles(dir).catch(() => undefined);
  const file = path.join(dir, 'workspace.json');
  let raw: string | null = null;
  let document: WorkspaceDocument;
  let needsMigrationRewrite: boolean;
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
    document = migrated.document;
    needsMigrationRewrite = migrated.warnings.length > 0;
  } catch (error) {
    if (raw !== null) {
      try {
        const name = await writeQuarantineFile(dir, 'workspace.corrupt.', raw);
        await fs.rm(file, { force: true }).catch(() => undefined);
        pushWorkspaceWarning(`Corrupt workspace quarantined as ${name}: ${sanitizeDetail(String(error))}`);
      } catch (quarantineError) {
        // Keep the original snapshot if it could not be preserved for inspection.
        pushWorkspaceWarning(`Corrupt workspace could not be quarantined: ${sanitizeDetail(String(quarantineError))}`);
      }
    } else if ((error as NodeJS.ErrnoException).code !== 'ENOENT') {
      pushWorkspaceWarning(`Could not read workspace snapshot: ${sanitizeDetail(String(error))}`);
    }
    return null;
  }
  if (needsMigrationRewrite) {
    try {
      const updated = JSON.stringify({
        version: 1, checksum: checksum(JSON.stringify(document)), document,
      });
      await atomicWrite(file, updated);
    } catch {
      // The migrated document is valid in memory; a failed rewrite must not quarantine it.
    }
  }
  return document;
}

/**
 * Warnings for fresh corruption and runtime failures recorded in this session.
 * Historical quarantine files are archived by `workspace:load` and are intentionally
 * not re-reported on every launch; only current-session recovery events surface.
 */
export function workspaceQuarantineWarnings(): readonly string[] {
  return [...runtimeWorkspaceWarnings, ...alertRuntimeWarnings()].slice(-16);
}

/** Serializes async filesystem tasks per key so writes to the same target cannot interleave. */
export function serializeWrite(key: string, task: () => Promise<void>): Promise<void> {
  const previous = writeQueues.get(key) ?? Promise.resolve();
  const next = previous.catch(() => undefined).then(task);
  writeQueues.set(key, next);
  // Consume the rejection before cleanup so .then() never creates a derived
  // unhandled rejection when a write fails.
  void next.then(() => undefined, () => undefined).then(() => {
    if (writeQueues.get(key) === next) writeQueues.delete(key);
  });
  return next;
}

/** Writes via temp file + fsync + rename, removing the temp file if any step fails. */
export function atomicWrite(target: string, content: string): Promise<void> {
  return serializeWrite(target, async () => {
    await fs.mkdir(path.dirname(target), { recursive: true });
    const temp = `${target}.${process.pid}.${Date.now()}.${++writeSequence}.tmp`;
    try {
      await fs.writeFile(temp, content, 'utf8');
      const handle = await fs.open(temp, 'r+');
      try {
        await handle.sync();
      } finally {
        await handle.close();
      }
      await fs.rename(temp, target);
    } catch (error) {
      await fs.rm(temp, { force: true }).catch(() => undefined);
      throw error;
    }
  });
}

/** Removes abandoned atomic-write temp files older than `maxAgeMs` below `dir`. */
export async function cleanupStaleTempFiles(
  dir: string,
  options: { maxAgeMs?: number; now?: number } = {},
): Promise<readonly string[]> {
  const maxAgeMs = options.maxAgeMs ?? STALE_TEMP_MAX_AGE_MS;
  const now = options.now ?? Date.now();
  const removed: string[] = [];
  const walk = async (current: string, depth: number): Promise<void> => {
    if (depth > 8) return;
    let entries;
    try {
      entries = await fs.readdir(current, { withFileTypes: true });
    } catch {
      return;
    }
    for (const entry of entries) {
      const full = path.join(current, entry.name);
      if (entry.isDirectory()) {
        if (entry.name === QUARANTINE_ARCHIVE_DIR) continue;
        await walk(full, depth + 1);
        continue;
      }
      if (!entry.isFile() || !TEMP_FILE_PATTERN.test(entry.name)) continue;
      try {
        const stat = await fs.stat(full);
        if (now - stat.mtimeMs < maxAgeMs) continue;
        await fs.unlink(full);
        removed.push(path.relative(dir, full));
      } catch {
        // Best effort; the next load retries.
      }
    }
  };
  await walk(dir, 0);
  return removed;
}

/** Writes a corrupt snapshot under a collision-proof quarantine filename. */
export async function writeQuarantineFile(dir: string, prefix: string, raw: string): Promise<string> {
  await fs.mkdir(dir, { recursive: true });
  for (let attempt = 0; attempt < 8; attempt++) {
    quarantineSequence += 1;
    const name = `${prefix}${Date.now()}.${process.pid}.${quarantineSequence}.${randomBytes(4).toString('hex')}.json`;
    try {
      await fs.writeFile(path.join(dir, name), raw, { encoding: 'utf8', flag: 'wx' });
      return name;
    } catch (error) {
      if ((error as NodeJS.ErrnoException).code !== 'EEXIST') throw error;
    }
  }
  throw new Error('Could not allocate a unique quarantine filename');
}

async function pathExists(target: string): Promise<boolean> {
  try {
    await fs.access(target);
    return true;
  } catch {
    return false;
  }
}

/**
 * Moves previously quarantined snapshots into `quarantine-archive/` so the active
 * workspace only reports corruption that happens in the current session.
 */
export async function archiveQuarantineFiles(dir: string): Promise<readonly string[]> {
  let names: string[];
  try {
    names = await fs.readdir(dir);
  } catch {
    return [];
  }
  const quarantined = names.filter((name) => QUARANTINE_PREFIXES.some((prefix) => name.startsWith(prefix)) && name.endsWith('.json'));
  if (quarantined.length === 0) return [];
  const archiveDir = path.join(dir, QUARANTINE_ARCHIVE_DIR);
  const moved: string[] = [];
  try {
    await fs.mkdir(archiveDir, { recursive: true });
  } catch {
    return [];
  }
  for (const name of quarantined.sort()) {
    let destination = path.join(archiveDir, name);
    if (await pathExists(destination)) {
      const stem = name.endsWith('.json') ? name.slice(0, -'.json'.length) : name;
      let suffix = 1;
      while (await pathExists(path.join(archiveDir, `${stem}.${suffix}.json`))) suffix += 1;
      destination = path.join(archiveDir, `${stem}.${suffix}.json`);
    }
    try {
      await fs.rename(path.join(dir, name), destination);
      moved.push(path.basename(destination));
    } catch {
      // Leave the file in place if another process holds it; it stays preserved.
    }
  }
  return moved;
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
    openDialogGrants.clear();
    saveDialogGrants.clear();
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
    openDialogGrants.clear();
    saveDialogGrants.clear();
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
    return loadWorkspaceSnapshot(workspaceDir());
  });
  ipcMain.handle('workspace:status', async (event) => {
    assertSender(event);
    return { warnings: workspaceQuarantineWarnings() };
  });

  ipcMain.handle('import:read', async (event, filePath: string) => {
    assertSender(event);
    const target = validateExternalFile(filePath, IMPORT_EXTENSIONS);
    if (!openDialogGrants.consume(target)) throw new Error('File was not selected through the file dialog');
    const stat = await fs.stat(target);
    if (stat.size > MAX_FILE_BYTES) throw new Error('File exceeds limit');
    return fs.readFile(target, 'utf8');
  });

  ipcMain.handle('export:write', async (event, filePath: string, content: string) => {
    assertSender(event);
    if (typeof content !== 'string') throw new Error('Invalid content');
    const target = validateExternalFile(filePath, EXPORT_EXTENSIONS);
    if (!saveDialogGrants.consume(target)) throw new Error('File was not selected through the file dialog');
    if (Buffer.byteLength(content) > MAX_FILE_BYTES) throw new Error('Content exceeds limit');
    await atomicWrite(target, content);
  });

  ipcMain.handle('workspace:save', async (event, document: WorkspaceDocument) => {
    assertSender(event);
    validateWorkspaceDocumentAndTimeframes(document);
    const dir = workspaceDir();
    await fs.mkdir(dir, { recursive: true });
    const payload = JSON.stringify({ version: 1, checksum: checksum(JSON.stringify(document)), document });
    // Serialize the journal append and snapshot rename as one save so concurrent
    // saves (debounced shell save + close flush) cannot reorder journal and snapshot.
    await serializeWrite(`workspace-save:${path.resolve(dir)}`, async () => {
      await fs.appendFile(path.join(dir, 'journal.jsonl'), `${JSON.stringify({ time: Date.now(), document })}\n`, 'utf8');
      await atomicWrite(path.join(dir, 'workspace.json'), payload);
    });
  });

  ipcMain.handle('workspace:journal', async (event, entry: unknown) => {
    assertSender(event);
    const journal = path.join(workspaceDir(), 'journal.jsonl');
    await fs.mkdir(path.dirname(journal), { recursive: true });
    await serializeWrite(journal, async () => {
      await fs.appendFile(journal, `${JSON.stringify({ time: Date.now(), entry })}\n`, 'utf8');
    });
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
    if (!result.canceled) {
      for (const filePath of result.filePaths) openDialogGrants.grant(filePath);
    }
    return { canceled: result.canceled, filePaths: result.filePaths };
  });

  ipcMain.handle('dialog:save', async (event, defaultName?: string) => {
    assertSender(event);
    const result = await dialog.showSaveDialog(defaultName ? { defaultPath: defaultName } : {});
    if (!result.canceled) saveDialogGrants.grant(result.filePath);
    return { canceled: result.canceled, filePath: result.filePath };
  });
}
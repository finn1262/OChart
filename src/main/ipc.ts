import { app, dialog, ipcMain } from 'electron';
import { createHash } from 'node:crypto';
import { promises as fs } from 'node:fs';
import path from 'node:path';
import { sanitizeRelativePath, validateOutboundUrl } from './security.js';
import type { WorkspaceDocument } from '../shared/types.js';

const MAX_RESPONSE_BYTES = 8 * 1024 * 1024;
const MAX_FILE_BYTES = 32 * 1024 * 1024;
const sockets = new Map<string, WebSocket>();
let socketSequence = 0;

function workspaceDir(): string {
  return path.join(app.getPath('userData'), 'workspace');
}

function checksum(content: string): string {
  return createHash('sha256').update(content).digest('hex');
}

async function atomicWrite(target: string, content: string): Promise<void> {
  await fs.mkdir(path.dirname(target), { recursive: true });
  const temp = `${target}.${process.pid}.${Date.now()}.tmp`;
  await fs.writeFile(temp, content, 'utf8');
  const handle = await fs.open(temp, 'r+');
  try {
    await handle.sync();
  } finally {
    await handle.close();
  }
  await fs.rename(temp, target);
}

function assertSender(event: Electron.IpcMainInvokeEvent): void {
  const url = event.senderFrame?.url ?? '';
  if (!url.startsWith('file://')) throw new Error('Invalid IPC sender');
}

export function registerIpc(): void {
  ipcMain.handle('net:fetch', async (event, rawUrl: string, initJson?: string) => {
    assertSender(event);
    validateOutboundUrl(rawUrl, 'https');
    const init = initJson ? (JSON.parse(initJson) as RequestInit) : {};
    const response = await fetch(rawUrl, { ...init, signal: AbortSignal.timeout(20000) });
    const array = await response.arrayBuffer();
    if (array.byteLength > MAX_RESPONSE_BYTES) throw new Error('Response exceeds limit');
    return new TextDecoder().decode(array);
  });

  ipcMain.handle('net:socket:open', (event, rawUrl: string, protocols?: readonly string[]) => {
    assertSender(event);
    validateOutboundUrl(rawUrl, 'wss');
    const id = `sock-${++socketSequence}`;
    const ws = new WebSocket(rawUrl, protocols ? [...protocols] : undefined);
    sockets.set(id, ws);
    ws.addEventListener('message', (msg) => {
      if (!event.sender.isDestroyed()) event.sender.send('net:socket:message', id, String(msg.data));
    });
    ws.addEventListener('open', () => event.sender.send('net:socket:status', id, 'OPEN'));
    ws.addEventListener('close', () => {
      sockets.delete(id);
      if (!event.sender.isDestroyed()) event.sender.send('net:socket:status', id, 'CLOSED');
    });
    ws.addEventListener('error', () => {
      if (!event.sender.isDestroyed()) event.sender.send('net:socket:status', id, 'ERROR');
    });
    return id;
  });

  ipcMain.handle('net:socket:send', (event, id: string, payload: string) => {
    assertSender(event);
    const ws = sockets.get(id);
    if (!ws || ws.readyState !== WebSocket.OPEN) throw new Error('Socket is not open');
    ws.send(payload);
  });

  ipcMain.handle('net:socket:close', (event, id: string) => {
    assertSender(event);
    sockets.get(id)?.close();
    sockets.delete(id);
  });

  ipcMain.handle('workspace:load', async (event) => {
    assertSender(event);
    const file = path.join(workspaceDir(), 'workspace.json');
    try {
      const raw = await fs.readFile(file, 'utf8');
      const parsed = JSON.parse(raw) as { checksum?: string; document?: WorkspaceDocument };
      if (parsed.checksum !== checksum(JSON.stringify(parsed.document))) {
        await fs.writeFile(path.join(workspaceDir(), `workspace.corrupt.${Date.now()}.json`), raw);
        return null;
      }
      return parsed.document ?? null;
    } catch {
      return null;
    }
  });

  ipcMain.handle('workspace:save', async (event, document: WorkspaceDocument) => {
    assertSender(event);
    if (document.version !== 1) throw new Error('Unsupported workspace version');
    const dir = workspaceDir();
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
    const target = path.join(workspaceDir(), sanitizeRelativePath(relative));
    const stat = await fs.stat(target);
    if (stat.size > MAX_FILE_BYTES) throw new Error('File exceeds limit');
    return fs.readFile(target, 'utf8');
  });

  ipcMain.handle('workspace:write', async (event, relative: string, content: string) => {
    assertSender(event);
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
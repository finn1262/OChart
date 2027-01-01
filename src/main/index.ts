import { app, BrowserWindow, protocol, session, shell } from 'electron';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
import { CSP, WEB_PREFERENCES } from './security.js';
import { bindIpcOwner, registerIpc } from './ipc.js';

protocol.registerSchemesAsPrivileged([{
  scheme: 'ochart',
  privileges: { standard: true, secure: true, supportFetchAPI: true, corsEnabled: true, stream: true },
}]);

const rendererDir = fileURLToPath(new URL('../renderer/', import.meta.url));
const rendererIndex = 'ochart://renderer/index.html';

function createWindow(): void {
  const win = new BrowserWindow({
    title: 'O-Chart',
    width: 1440,
    height: 900,
    minWidth: 900,
    minHeight: 600,
    backgroundColor: '#0e1117',
    show: false,
    webPreferences: { ...WEB_PREFERENCES, preload: fileURLToPath(new URL('../preload/main/preload.js', import.meta.url)) },
  });
  win.once('ready-to-show', () => win.show());
  win.webContents.on('will-navigate', (event, url) => {
    if (url !== win.webContents.getURL()) event.preventDefault();
  });
  win.webContents.setWindowOpenHandler(({ url }) => {
    if (url.startsWith('https://www.tradingview.com/')) {
      void shell.openExternal(url);
    }
    return { action: 'deny' };
  });
  bindIpcOwner(win);
  void win.loadURL(rendererIndex);
}

app.whenReady().then(() => {
  // Serve the renderer from a dedicated scheme so CSP connect-src 'self' is
  // scoped to bundled app assets rather than all file:// URLs on the machine.
  protocol.registerFileProtocol('ochart', (request, callback) => {
    let url: URL;
    try { url = new URL(request.url); } catch { callback({ error: -6 }); return; }
    if (url.hostname !== 'renderer') { callback({ error: -6 }); return; }
    const rel = decodeURIComponent(url.pathname).replace(/^\/+/, '') || 'index.html';
    if (rel.includes('\\') || rel.split('/').includes('..')) { callback({ error: -6 }); return; }
    const target = path.resolve(rendererDir, rel);
    if (!target.startsWith(path.resolve(rendererDir) + path.sep) && target !== path.resolve(rendererDir)) {
      callback({ error: -6 });
      return;
    }
    callback({ path: target });
  });
  session.defaultSession.webRequest.onHeadersReceived((details, callback) => {
    callback({ responseHeaders: { ...details.responseHeaders, 'Content-Security-Policy': [CSP] } });
  });
  registerIpc();
  createWindow();
  app.on('activate', () => {
    if (BrowserWindow.getAllWindows().length === 0) createWindow();
  });
});

app.on('window-all-closed', () => {
  if (process.platform !== 'darwin') app.quit();
});
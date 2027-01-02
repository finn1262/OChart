import { app, BrowserWindow, protocol, session, shell } from 'electron';
import { realpathSync } from 'node:fs';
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
const FLUSH_ON_CLOSE_TIMEOUT_MS = 1500;
let quitRequested = false;

/**
 * Safety guard for automated tests: when OCHART_E2E_USER_DATA_DIR is set, refuse
 * to run unless Electron actually resolved userData to that isolated temp folder,
 * so a test launch can never touch the real user's workspace data.
 */
function assertIsolatedTestUserData(): void {
  const expectedDir = process.env.OCHART_E2E_USER_DATA_DIR;
  if (!expectedDir) return;
  const normalize = (value: string): string => {
    const real = realpathSync.native(value);
    return process.platform === 'win32' ? real.toLowerCase() : real;
  };
  let matches: boolean;
  try {
    matches = normalize(app.getPath('userData')) === normalize(expectedDir);
  } catch {
    matches = false;
  }
  if (!matches) {
    console.error(`O-Chart E2E isolation guard: expected userData at ${expectedDir} but Electron used ${app.getPath('userData')}`);
    app.exit(1);
    throw new Error('O-Chart E2E userData isolation guard failed');
  }
}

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
  // Give the renderer a short chance to flush a pending debounced workspace save
  // before the window is destroyed; the timeout prevents a hung renderer from blocking close.
  let closeAllowed = false;
  let closePending = false;
  win.on('close', (event) => {
    if (closeAllowed) return;
    event.preventDefault();
    if (closePending) return;
    closePending = true;
    let finished = false;
    const finish = (): void => {
      if (finished) return;
      finished = true;
      closeAllowed = true;
      if (win.isDestroyed()) return;
      // If the close came from app.quit(), resume quitting after the flush so
      // macOS/Linux shutdown paths cannot strand a headless app with no windows.
      if (quitRequested) app.quit();
      else win.close();
    };
    const timer = setTimeout(finish, FLUSH_ON_CLOSE_TIMEOUT_MS);
    const flush = win.webContents.isDestroyed()
      ? Promise.resolve(undefined)
      : win.webContents.executeJavaScript('window.__ochartFlushBeforeClose ? window.__ochartFlushBeforeClose() : true')
        .catch(() => undefined);
    void Promise.resolve(flush).finally(() => {
      clearTimeout(timer);
      finish();
    });
  });
  bindIpcOwner(win);
  void win.loadURL(rendererIndex);
}

app.whenReady().then(() => {
  assertIsolatedTestUserData();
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

app.on('before-quit', () => {
  quitRequested = true;
});

app.on('window-all-closed', () => {
  if (process.platform !== 'darwin') app.quit();
});
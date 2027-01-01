import { app, BrowserWindow, session, shell } from 'electron';
import { fileURLToPath } from 'node:url';
import { CSP, WEB_PREFERENCES } from './security.js';
import { bindIpcOwner, registerIpc } from './ipc.js';

const htmlPath = fileURLToPath(new URL('../renderer/index.html', import.meta.url));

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
  void win.loadFile(htmlPath);
}

app.whenReady().then(() => {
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
import { contextBridge, ipcRenderer } from 'electron';
import type { OChartBridge } from '../shared/contracts.js';

const bridge: OChartBridge = {
  platform: process.platform,
  version: process.env.npm_package_version ?? '0.2.0',
  fetchJson: (url, initJson) => ipcRenderer.invoke('net:fetch', url, initJson),
  openSocket: (url, protocols) => ipcRenderer.invoke('net:socket:open', url, protocols),
  sendSocket: (id, payload) => ipcRenderer.invoke('net:socket:send', id, payload),
  closeSocket: (id) => ipcRenderer.invoke('net:socket:close', id),
  onSocketMessage: (listener) => {
    const handler = (_event: unknown, socketId: string, data: string): void => listener(socketId, data);
    ipcRenderer.on('net:socket:message', handler);
    return () => ipcRenderer.removeListener('net:socket:message', handler);
  },
  onSocketStatus: (listener) => {
    const handler = (_event: unknown, socketId: string, status: string): void => listener(socketId, status);
    ipcRenderer.on('net:socket:status', handler);
    return () => ipcRenderer.removeListener('net:socket:status', handler);
  },
  loadWorkspace: () => ipcRenderer.invoke('workspace:load'),
  saveWorkspace: (document) => ipcRenderer.invoke('workspace:save', document),
  appendJournal: (entry) => ipcRenderer.invoke('workspace:journal', entry),
  readWorkspaceFile: (relativePath) => ipcRenderer.invoke('workspace:read', relativePath),
  writeWorkspaceFile: (relativePath, content) => ipcRenderer.invoke('workspace:write', relativePath, content),
  showOpenDialog: (filters) => ipcRenderer.invoke('dialog:open', filters),
  showSaveDialog: (defaultName) => ipcRenderer.invoke('dialog:save', defaultName),
};

contextBridge.exposeInMainWorld('ochart', Object.freeze(bridge));
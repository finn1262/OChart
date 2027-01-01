import { readFileSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import type { OChartBridge, Unsubscribe } from '../../src/shared/contracts.js';
import { parseJson, type JsonValue } from '../../src/data/adapters/support.js';

const fixturesDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../../fixtures/providers');

/** Loads a synthetic provider-shaped fixture as safe JSON. */
export function loadFixture(venue: string, name: string): JsonValue {
  return parseJson(readFileSync(path.join(fixturesDir, venue, `${name}.json`), 'utf8'));
}

export interface MockBridgeState {
  readonly requests: { url: string; initJson?: string }[];
  readonly sockets: { url: string; sent: string[]; closed: boolean }[];
  readonly responses: Map<string, string>;
  emitMessage(socketIndex: number, data: string): void;
  emitStatus(socketIndex: number, status: string): void;
  bridge: OChartBridge;
}

/** Minimal in-memory OChartBridge for deterministic adapter and engine tests. */
export function createMockBridge(responses: Record<string, string> = {}): MockBridgeState {
  const requests: { url: string; initJson?: string }[] = [];
  const sockets: { url: string; sent: string[]; closed: boolean }[] = [];
  const responseMap = new Map(Object.entries(responses));
  const messageListeners: ((socketId: string, data: string) => void)[] = [];
  const statusListeners: ((socketId: string, status: string) => void)[] = [];
  let socketSeq = 0;

  const bridge: OChartBridge = {
    platform: 'win32',
    version: '0.2.0',
    fetchJson: async (url, initJson) => {
      requests.push(initJson === undefined ? { url } : { url, initJson });
      const matching = [...responseMap].sort((a, b) => b[0].length - a[0].length);
      for (const [key, body] of matching) {
        const hash = key.indexOf('#');
        if (hash >= 0) {
          const prefix = key.slice(0, hash);
          const initNeedle = key.slice(hash + 1);
          const haystack = (initJson ?? '').replace(/\\"/g, '"');
          if (url.startsWith(prefix) && haystack.includes(initNeedle)) return body;
        } else if (url.startsWith(key)) return body;
      }
      throw new Error(`No mock response for ${url}`);
    },
    openSocket: async (url) => {
      const index = socketSeq++;
      sockets.push({ url, sent: [], closed: false });
      return `sock-${index}`;
    },
    sendSocket: async (id, payload) => {
      const index = Number(id.replace('sock-', ''));
      sockets[index]?.sent.push(payload);
    },
    closeSocket: async (id) => {
      const index = Number(id.replace('sock-', ''));
      const entry = sockets[index];
      if (entry) entry.closed = true;
    },
    onSocketMessage: (listener): Unsubscribe => {
      messageListeners.push(listener);
      return () => {
        const i = messageListeners.indexOf(listener);
        if (i >= 0) messageListeners.splice(i, 1);
      };
    },
    onSocketStatus: (listener): Unsubscribe => {
      statusListeners.push(listener);
      return () => {
        const i = statusListeners.indexOf(listener);
        if (i >= 0) statusListeners.splice(i, 1);
      };
    },
    loadWorkspace: async () => null,
    saveWorkspace: async () => undefined,
    appendJournal: async () => undefined,
    readWorkspaceFile: async () => '',
    writeWorkspaceFile: async () => undefined,
    showOpenDialog: async () => ({ canceled: true }),
    showSaveDialog: async () => ({ canceled: true }),
  };

  return {
    requests,
    sockets,
    responses: responseMap,
    emitMessage: (index, data) => {
      for (const listener of [...messageListeners]) listener(`sock-${index}`, data);
    },
    emitStatus: (index, status) => {
      for (const listener of [...statusListeners]) listener(`sock-${index}`, status);
    },
    bridge,
  };
}
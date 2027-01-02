import type { BrowserWindowConstructorOptions } from 'electron';
import path from 'node:path';

/** Hardened renderer configuration required by the OChart security policy. */
export const WEB_PREFERENCES: BrowserWindowConstructorOptions['webPreferences'] = Object.freeze({
  contextIsolation: true,
  sandbox: true,
  nodeIntegration: false,
  webSecurity: true,
  preload: '',
});

export const CSP = [
  "default-src 'self' ochart:",
  "script-src 'self' ochart: 'wasm-unsafe-eval'",
  "worker-src 'self' ochart:",
  "connect-src 'self' ochart:",
  "img-src 'self' ochart: data:",
  "style-src 'self' ochart:",
  "font-src 'self' ochart:",
  "object-src 'none'",
  "base-uri 'none'",
  "form-action 'none'",
].join('; ');

/** Keyless wave-1 venue hosts (REST + WS). No other outbound host is permitted. */
export const ALLOWED_HOSTS: ReadonlySet<string> = new Set([
  'data-api.binance.vision', 'data-stream.binance.vision',
  'fapi.binance.com', 'fstream.binance.com', 'dapi.binance.com', 'dstream.binance.com',
  'api.bybit.com', 'stream.bybit.com',
  'www.okx.com', 'ws.okx.com',
  'api.coinbase.com', 'advanced-trade-ws.coinbase.com',
  'api.kraken.com', 'futures.kraken.com', 'ws.kraken.com', 'uws.kraken.com',
  'api.hyperliquid.xyz',
  'www.deribit.com',
]);

export type SocketKind = 'https' | 'wss';
export const MAX_SOCKETS_PER_WINDOW = 16;
export const MAX_SOCKET_MESSAGE_BYTES = 1024 * 1024;

export function validateOutboundUrl(raw: string, kind: SocketKind): URL {
  let url: URL;
  try {
    url = new URL(raw);
  } catch {
    throw new Error('Invalid URL');
  }
  if (url.protocol !== `${kind}:`) throw new Error(`Only ${kind} URLs are permitted`);
  if (url.username || url.password) throw new Error('Credentials in URL are forbidden');
  if (!ALLOWED_HOSTS.has(url.hostname)) throw new Error(`Host not in venue allowlist: ${url.hostname}`);
  return url;
}

export function sanitizeRelativePath(relative: string): string {
  if (!relative || relative.includes('\\') || relative.startsWith('/')) throw new Error('Invalid relative path');
  const parts = relative.split('/');
  if (parts.some((p) => p === '..' || p === '.' || p === '')) throw new Error('Invalid relative path');
  return parts.join('/');
}

/**
 * Bounded, one-shot grants for paths returned by the OS open/save dialogs.
 * import:read/export:write only accept a path previously granted here and consume it.
 */
export class DialogPathGrants {
  private readonly granted = new Set<string>();
  private readonly limit: number;

  constructor(limit = 64) {
    this.limit = limit;
  }

  private key(filePath: string): string {
    const resolved = path.resolve(filePath);
    return process.platform === 'win32' ? resolved.toLowerCase() : resolved;
  }

  grant(filePath: unknown): void {
    if (typeof filePath !== 'string' || filePath.length === 0 || filePath.length > 4096
      || filePath.includes('\0') || !path.isAbsolute(filePath)) return;
    const key = this.key(filePath);
    if (!this.granted.has(key) && this.granted.size >= this.limit) {
      const oldest = this.granted.values().next().value;
      if (oldest !== undefined) this.granted.delete(oldest);
    }
    this.granted.add(key);
  }

  consume(filePath: unknown): boolean {
    if (typeof filePath !== 'string') return false;
    return this.granted.delete(this.key(filePath));
  }

  clear(): void {
    this.granted.clear();
  }
}

/** Resolves an ochart://renderer path safely; returns null for malformed or escaping paths. */
export function resolveRendererRequestPath(pathname: string, rendererDir: string): string | null {
  let decoded: string;
  try {
    decoded = decodeURIComponent(pathname);
  } catch {
    return null;
  }
  for (let i = 0; i < decoded.length; i++) {
    const code = decoded.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) return null;
  }
  const rel = decoded.replace(/^\/+/, '') || 'index.html';
  if (rel.includes('\\') || rel.split('/').includes('..')) return null;
  const root = path.resolve(rendererDir);
  const target = path.resolve(root, rel);
  if (!target.startsWith(root + path.sep) && target !== root) return null;
  return target;
}
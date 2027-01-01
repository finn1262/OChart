import type { BrowserWindowConstructorOptions } from 'electron';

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
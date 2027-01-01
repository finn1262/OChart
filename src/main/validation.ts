import type { WorkspaceDocument } from '../shared/types.js';

const MAX_INIT_BYTES = 64 * 1024;
const MAX_BODY_BYTES = 1024 * 1024;

export function validateFetchInit(initJson?: string): RequestInit {
  if (initJson === undefined) return { method: 'GET' };
  if (Buffer.byteLength(initJson) > MAX_INIT_BYTES) throw new Error('Fetch init exceeds limit');
  const parsed: unknown = JSON.parse(initJson);
  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) throw new Error('Invalid fetch init');
  const raw = parsed as Record<string, unknown>;
  const allowed = new Set(['method', 'headers', 'body']);
  for (const key of Object.keys(raw)) {
    if (!allowed.has(key)) throw new Error(`Disallowed fetch option: ${key}`);
  }
  const method = raw.method === undefined ? 'GET' : String(raw.method).toUpperCase();
  if (method !== 'GET' && method !== 'POST') throw new Error('Only GET and POST are permitted');
  let body: string | undefined;
  if (raw.body !== undefined) {
    if (typeof raw.body !== 'string' || Buffer.byteLength(raw.body) > MAX_BODY_BYTES) {
      throw new Error('Invalid fetch body');
    }
    body = raw.body;
  }
  let headers: Record<string, string> | undefined;
  if (raw.headers !== undefined) {
    if (!raw.headers || typeof raw.headers !== 'object' || Array.isArray(raw.headers)) {
      throw new Error('Invalid fetch headers');
    }
    headers = {};
    for (const [k, v] of Object.entries(raw.headers as Record<string, unknown>)) {
      if (typeof v !== 'string' || v.length > 4096) throw new Error('Invalid header value');
      headers[k] = v;
    }
  }
  return { method, ...(headers ? { headers } : {}), ...(body !== undefined ? { body } : {}) };
}

export function validateWorkspaceDocument(doc: unknown): asserts doc is WorkspaceDocument {
  if (!doc || typeof doc !== 'object') throw new Error('Invalid workspace');
  const d = doc as Record<string, unknown>;
  if (d.version !== 1) throw new Error('Unsupported workspace version');
  if (typeof d.activeLayoutId !== 'string' || d.activeLayoutId.length > 128) throw new Error('Invalid activeLayoutId');
  if (!Array.isArray(d.layouts) || d.layouts.length > 32) throw new Error('Invalid layouts');
  for (const layout of d.layouts) {
    if (!layout || typeof layout !== 'object') throw new Error('Invalid layout');
    const l = layout as Record<string, unknown>;
    if (typeof l.id !== 'string' || !['1', '2-v', '2-h', '2x2'].includes(String(l.kind))) {
      throw new Error('Invalid layout fields');
    }
    if (!Array.isArray(l.panes) || l.panes.length > 4) throw new Error('Invalid panes');
    for (const pane of l.panes) {
      if (!pane || typeof pane !== 'object') throw new Error('Invalid pane');
      const p = pane as Record<string, unknown>;
      const sym = p.symbol as Record<string, unknown> | undefined;
      const tf = p.timeframe as Record<string, unknown> | undefined;
      if (!sym || typeof sym.symbol !== 'string' || typeof sym.venue !== 'string') throw new Error('Invalid symbol');
      if (!tf || typeof tf.id !== 'string' || typeof tf.value !== 'number') throw new Error('Invalid timeframe');
    }
  }
  if (!Array.isArray(d.watchlists) || d.watchlists.length > 32) throw new Error('Invalid watchlists');
  if (!d.preferences || typeof d.preferences !== 'object') throw new Error('Invalid preferences');
}
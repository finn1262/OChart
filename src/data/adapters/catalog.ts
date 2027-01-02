import type { Bar, SymbolInfo } from '../../shared/types.js';
import type { DataAdapter } from '../../shared/contracts.js';
import { DataValidationError, validateBar } from '../aggregation.js';

/** Column names recognised when importing CSV/JSON bar data. */
export interface ColumnMapping {
  readonly time: string;
  readonly open: string;
  readonly high: string;
  readonly low: string;
  readonly close: string;
  readonly volume: string;
}

export interface ImportOptions {
  readonly mapping?: Partial<ColumnMapping>;
  readonly delimiter?: string;
  readonly symbol?: string;
  readonly venue?: string;
  readonly maxRows?: number;
}

export interface ImportResult {
  readonly bars: readonly Bar[];
  readonly skipped: number;
  readonly warnings: readonly string[];
}

const ALIASES: Record<keyof ColumnMapping, readonly string[]> = {
  time: ['time', 'timestamp', 'date', 'datetime', 't', 'open_time', 'opentime'],
  open: ['open', 'o', 'open_price'],
  high: ['high', 'h', 'high_price'],
  low: ['low', 'l', 'low_price'],
  close: ['close', 'c', 'close_price'],
  volume: ['volume', 'v', 'vol', 'qty', 'size'],
};

const DEFAULT_MAPPING: ColumnMapping = {
  time: 'time', open: 'open', high: 'high', low: 'low', close: 'close', volume: 'volume',
};

/** Infers a case-insensitive column mapping from CSV/JSON object keys. */
export function inferColumnMapping(headers: readonly string[]): ColumnMapping {
  const normalized = new Map(headers.map((h) => [h.trim().toLowerCase(), h]));
  const out: Record<keyof ColumnMapping, string> = { ...DEFAULT_MAPPING };
  for (const key of Object.keys(ALIASES) as (keyof ColumnMapping)[]) {
    for (const alias of ALIASES[key]) {
      const actual = normalized.get(alias);
      if (actual !== undefined) {
        out[key] = actual;
        break;
      }
    }
  }
  return out;
}

function parseTimeField(value: unknown): number | null {
  if (typeof value === 'number') {
    if (!Number.isFinite(value)) return null;
    return value < 1e12 ? Math.round(value * 1000) : Math.round(value);
  }
  if (typeof value !== 'string' || value.trim() === '') return null;
  if (/^\d+(\.\d+)?$/.test(value.trim())) return parseTimeField(Number(value));
  const parsed = Date.parse(value);
  return Number.isNaN(parsed) ? null : parsed;
}

function parseNumberField(value: unknown): number | null {
  if (typeof value === 'number') return Number.isFinite(value) ? value : null;
  if (typeof value === 'string' && value.trim() !== '') {
    const parsed = Number(value);
    return Number.isFinite(parsed) ? parsed : null;
  }
  return null;
}

function splitCsvRows(text: string, delimiter: string, maxRows: number): string[][] {
  const rows: string[][] = [];
  let row: string[] = [];
  let cell = '';
  let quoted = false;
  const pushRow = (): void => {
    if (!row.some((value) => value !== '')) return;
    rows.push(row);
    // Header + maxRows data rows allowed; stop before materializing millions of rows.
    if (rows.length > maxRows + 1) throw new DataValidationError(`Import exceeds ${maxRows} row limit`);
  };
  for (let i = 0; i < text.length; i++) {
    const ch = text[i] as string;
    if (quoted) {
      if (ch === '"' && text[i + 1] === '"') { cell += '"'; i++; }
      else if (ch === '"') quoted = false;
      else cell += ch;
    } else if (ch === '"') quoted = true;
    else if (ch === delimiter) { row.push(cell.trim()); cell = ''; }
    else if (ch === '\n' || ch === '\r') {
      if (ch === '\r' && text[i + 1] === '\n') i++;
      row.push(cell.trim());
      pushRow();
      row = [];
      cell = '';
    } else cell += ch;
  }
  row.push(cell.trim());
  pushRow();
  return rows;
}

function buildBars(records: readonly Record<string, unknown>[], options: ImportOptions): ImportResult {
  const maxRows = options.maxRows ?? 200_000;
  if (records.length > maxRows) throw new DataValidationError(`Import exceeds ${maxRows} row limit`);
  // Collect keys from all non-empty records (bounded) so a leading null/{} or
  // heterogeneous JSON objects do not hide valid alias columns.
  const headerSet = new Set<string>();
  for (const record of records) {
    for (const key of Object.keys(record)) {
      if (headerSet.size < 128) headerSet.add(key);
    }
    if (headerSet.size >= 128) break;
  }
  const headers = [...headerSet];
  const mapping = options.mapping !== undefined
    ? { ...inferColumnMapping(headers), ...options.mapping }
    : inferColumnMapping(headers);
  const bars: Bar[] = [];
  const warnings: string[] = [];
  let skipped = 0;
  let lastTime = -1;

  for (let i = 0; i < records.length; i++) {
    const record = records[i] as Record<string, unknown>;
    const time = parseTimeField(record[mapping.time]);
    const open = parseNumberField(record[mapping.open]);
    const high = parseNumberField(record[mapping.high]);
    const low = parseNumberField(record[mapping.low]);
    const close = parseNumberField(record[mapping.close]);
    const rawVolume = record[mapping.volume];
    const volume = rawVolume === undefined || rawVolume === null
      || (typeof rawVolume === 'string' && rawVolume.trim() === '')
      ? 0
      : parseNumberField(rawVolume);
    if (time === null || open === null || high === null || low === null || close === null || volume === null) {
      skipped++;
      if (warnings.length < 20) warnings.push(`Row ${i + 1}: missing or non-numeric fields`);
      continue;
    }
    const bar: Bar = { time, open, high, low, close, volume };
    try {
      validateBar(bar, i);
    } catch {
      skipped++;
      if (warnings.length < 20) warnings.push(`Row ${i + 1}: invalid OHLCV values`);
      continue;
    }
    if (time <= lastTime) {
      skipped++;
      if (warnings.length < 20) warnings.push(`Row ${i + 1}: duplicate or out-of-order timestamp ${time}`);
      continue;
    }
    bars.push(bar);
    lastTime = time;
  }
  return { bars, skipped, warnings };
}

/** Imports CSV text with header-based or explicitly mapped columns; bad rows are quarantined. */
export function parseCsvImport(text: string, options: ImportOptions = {}): ImportResult {
  if (text.length > 32 * 1024 * 1024) throw new DataValidationError('CSV too large');
  const delimiter = options.delimiter ?? ',';
  const maxRows = options.maxRows ?? 200_000;
  const rows = splitCsvRows(text, delimiter, maxRows);
  if (rows.length < 2) return { bars: [], skipped: 0, warnings: ['CSV has no header or data rows'] };
  if (rows.length - 1 > maxRows) throw new DataValidationError(`Import exceeds ${maxRows} row limit`);
  const header = rows[0] as string[];
  const records = rows.slice(1).map((cells) => Object.fromEntries(header.map((key, i) => [key, cells[i] ?? ''])));
  return buildBars(records, options);
}

/** Imports JSON bar arrays, `{bars:[...]}` or `{data:[...]}` objects, or positional rows. */
export function parseJsonImport(text: string, options: ImportOptions = {}): ImportResult {
  if (text.length > 32 * 1024 * 1024) throw new DataValidationError('JSON too large');
  let parsed: unknown;
  try {
    parsed = JSON.parse(text);
  } catch {
    throw new DataValidationError('Malformed JSON import');
  }
  const root = parsed !== null && typeof parsed === 'object' && !Array.isArray(parsed)
    ? parsed as Record<string, unknown>
    : null;
  const list = Array.isArray(parsed)
    ? parsed
    : root !== null && Array.isArray(root.bars) ? root.bars
      : root !== null && Array.isArray(root.data) ? root.data : null;
  if (list === null) return { bars: [], skipped: 0, warnings: ['JSON does not contain a bar array'] };
  const maxRows = options.maxRows ?? 200_000;
  if (list.length > maxRows) throw new DataValidationError(`Import exceeds ${maxRows} row limit`);

  const objects = list.map((entry) => {
    if (entry !== null && typeof entry === 'object' && !Array.isArray(entry)) {
      return entry as Record<string, unknown>;
    }
    if (Array.isArray(entry) && entry.length >= 6) {
      return {
        time: entry[0], open: entry[1], high: entry[2], low: entry[3], close: entry[4], volume: entry[5],
      };
    }
    return {};
  });
  return buildBars(objects, options);
}

/** In-memory symbol catalogue supporting up to 10,000 symbols per venue. */
export class SymbolCatalog {
  private readonly byVenue = new Map<string, Map<string, SymbolInfo>>();
  private readonly limitPerVenue = 10_000;

  upsert(symbols: readonly SymbolInfo[], venue?: string): void {
    for (const symbol of symbols) {
      const rawVenue = venue ?? symbol.venue;
      const key = rawVenue.trim().toLowerCase();
      let table = this.byVenue.get(key);
      if (table === undefined) {
        table = new Map();
        this.byVenue.set(key, table);
      }
      if (!table.has(symbol.symbol) && table.size >= this.limitPerVenue) continue;
      // Expose canonical uppercase venue labels consistently with workspace symbols
      // so live discovery never creates BINANCE/binance duplicates in search results.
      table.set(symbol.symbol, { ...symbol, venue: rawVenue.trim().toUpperCase() });
    }
  }

  get size(): number {
    let total = 0;
    for (const table of this.byVenue.values()) total += table.size;
    return total;
  }

  bySource(venue: string): readonly SymbolInfo[] {
    return [...(this.byVenue.get(venue.toLowerCase())?.values() ?? [])];
  }

  /** Case-insensitive prefix-first search across all venues, or one venue when specified. */
  search(query: string, limit = 100, venue?: string): readonly SymbolInfo[] {
    const needle = query.trim().toLowerCase();
    const pool = venue === undefined
      ? [...this.byVenue.values()].flatMap((table) => [...table.values()])
      : this.bySource(venue);
    if (needle === '') return pool.slice(0, limit);
    const scored: { symbol: SymbolInfo; score: number }[] = [];
    for (const symbol of pool) {
      const sym = symbol.symbol.toLowerCase();
      const desc = symbol.description.toLowerCase();
      let score = -1;
      if (sym === needle) score = 0;
      else if (sym.startsWith(needle)) score = 1;
      else if (desc.startsWith(needle)) score = 2;
      else if (sym.includes(needle)) score = 3;
      else if (desc.includes(needle)) score = 4;
      if (score >= 0) scored.push({ symbol, score });
    }
    scored.sort((a, b) => a.score - b.score || a.symbol.symbol.localeCompare(b.symbol.symbol));
    return scored.slice(0, limit).map((entry) => entry.symbol);
  }

  async refresh(adapter: DataAdapter): Promise<void> {
    const symbols = await adapter.discoverSymbols();
    this.upsert(symbols, adapter.id);
  }
}
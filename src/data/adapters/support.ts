import type { Bar, SymbolInfo, Timeframe, Trade } from '../../shared/types.js';
import type {
  AdapterCapabilities, DataAdapter, FeedStatusListener, HistoryRequest, OChartBridge, Unsubscribe,
} from '../../shared/contracts.js';
import { aggregateBars, aggregateTrades, DataValidationError, validateBar } from '../aggregation.js';
import { bucketEndMs, bucketOpenMs, formatTimeframe, timeframeMs } from '../timeframes.js';

/** Safe JSON value representation for untrusted provider payloads. */
export type JsonValue = null | boolean | number | string | JsonValue[] | { readonly [key: string]: JsonValue };

export function parseJson(text: string): JsonValue {
  try {
    return JSON.parse(text) as JsonValue;
  } catch {
    throw new DataValidationError('Malformed JSON payload');
  }
}

export function asObject(value: JsonValue | undefined): Record<string, JsonValue> | null {
  return value !== null && typeof value === 'object' && !Array.isArray(value)
    ? value as Record<string, JsonValue>
    : null;
}

export function asArray(value: JsonValue | undefined): JsonValue[] | null {
  return Array.isArray(value) ? value : null;
}

export function field(obj: Record<string, JsonValue>, key: string): JsonValue | undefined {
  return obj[key];
}

export function num(value: JsonValue | undefined): number | null {
  if (typeof value === 'number' && Number.isFinite(value)) return value;
  if (typeof value === 'string' && value.trim() !== '') {
    const parsed = Number(value);
    return Number.isFinite(parsed) ? parsed : null;
  }
  return null;
}

export function str(value: JsonValue | undefined): string | null {
  return typeof value === 'string' ? value : null;
}

export function bool(value: JsonValue | undefined): boolean | null {
  return typeof value === 'boolean' ? value : null;
}

/** Constructs and validates a bar from provider numbers. */
export function toBar(
  time: number, open: number, high: number, low: number, close: number, volume: number,
  forming = false,
): Bar {
  const bar: Bar = forming
    ? { time, open, high, low, close, volume, forming: true }
    : { time, open, high, low, close, volume };
  validateBar(bar, 0);
  return bar;
}

/** Sorts provider bars ascending and removes duplicate open times (first wins). */
export function normalizeBars(bars: readonly Bar[]): Bar[] {
  const sorted = [...bars].sort((a, b) => a.time - b.time);
  const out: Bar[] = [];
  for (const bar of sorted) {
    const prev = out[out.length - 1];
    if (prev === undefined || prev.time !== bar.time) out.push(bar);
  }
  return out;
}

/** Sorts provider trades ascending and removes duplicate timestamps (first wins). */
export function normalizeTrades(trades: readonly Trade[]): Trade[] {
  const sorted = [...trades].sort((a, b) => a.time - b.time);
  const out: Trade[] = [];
  for (const trade of sorted) {
    const prev = out[out.length - 1];
    if (prev === undefined || prev.time !== trade.time) out.push(trade);
  }
  return out;
}

/** Marks the final historical bar as forming when its UTC bucket has not closed yet. */
export function markHistoryForming(bars: readonly Bar[], timeframe: Timeframe, now = Date.now()): Bar[] {
  if (bars.length === 0) return [];
  const result = bars.map((b) => (b.forming ? b : { ...b }));
  const last = result[result.length - 1] as Bar;
  const aligned = timeframeMs(timeframe) !== null ? bucketOpenMs(last.time, timeframe) : last.time;
  if (timeframeMs(timeframe) !== null && bucketEndMs(aligned, timeframe) > now) {
    result[result.length - 1] = { ...last, forming: true };
  }
  return result;
}

/** Returns the renderer bridge, failing explicitly when called outside the OChart sandbox. */
export function requireBridge(explicit?: OChartBridge): OChartBridge {
  const bridge = explicit ?? (typeof window === 'undefined' ? undefined : window.ochart);
  if (!bridge) throw new DataValidationError('OChart bridge is unavailable');
  return bridge;
}

/** Thin wrapper around the bridge WebSocket IPC with status buffering across open(). */
export class BridgeSocket {
  private readonly bridge: OChartBridge;
  private id: string | null = null;
  private readonly unsubs: Unsubscribe[] = [];
  private readonly earlyStatuses = new Map<string, string[]>();

  constructor(bridge?: OChartBridge) {
    this.bridge = requireBridge(bridge);
  }

  get socketId(): string | null { return this.id; }

  async open(
    url: string,
    onMessage: (data: string) => void,
    onStatus: (status: string) => void,
    protocols?: readonly string[],
  ): Promise<string> {
    this.unsubs.push(this.bridge.onSocketMessage((socketId, data) => {
      if (this.id === socketId) onMessage(data);
    }));
    this.unsubs.push(this.bridge.onSocketStatus((socketId, status) => {
      if (this.id === socketId) {
        onStatus(status);
      } else {
        const queue = this.earlyStatuses.get(socketId) ?? [];
        queue.push(status);
        this.earlyStatuses.set(socketId, queue);
      }
    }));
    const id = await this.bridge.openSocket(url, protocols ? [...protocols] : undefined);
    this.id = id;
    for (const status of this.earlyStatuses.get(id) ?? []) onStatus(status);
    this.earlyStatuses.delete(id);
    return id;
  }

  async send(payload: string): Promise<void> {
    if (this.id === null) throw new DataValidationError('Socket is not open');
    await this.bridge.sendSocket(this.id, payload);
  }

  close(): void {
    for (const unsub of this.unsubs) unsub();
    this.unsubs.length = 0;
    const id = this.id;
    this.id = null;
    if (id !== null) void this.bridge.closeSocket(id).catch(() => undefined);
  }
}

/** Interval code plus its duration in ms used to fetch native history for a venue. */
export interface NativeInterval {
  readonly code: string;
  readonly timeframe: Timeframe;
}

/** Pure parser functions for one venue's REST and WebSocket payloads. */
export interface VenueParsers {
  readonly history: (json: JsonValue, requested: Timeframe, native: NativeInterval) => readonly Bar[];
  readonly trades: (json: JsonValue) => readonly Trade[];
  readonly symbols: (json: JsonValue) => readonly SymbolInfo[];
  readonly candleMessage: (json: JsonValue) => readonly Bar[];
  readonly tradeMessage: (json: JsonValue) => readonly Trade[];
}

export interface VenueSubscription {
  readonly channel: 'trades' | 'bars';
  readonly messages: readonly string[];
}

/** Declarative description of one keyless venue. */
export interface VenueSpec {
  readonly id: string;
  readonly name: string;
  readonly restBase: string;
  readonly wsBase: string;
  readonly capabilities: AdapterCapabilities;
  /** Picks the finest venue-native interval no larger than the requested timeframe. */
  readonly nativeInterval: (timeframe: Timeframe) => NativeInterval | null;
  readonly historyRequest: (symbol: string, native: NativeInterval, request: HistoryRequest) => { url: string; initJson?: string };
  readonly tradesRequest?: (symbol: string, limit: number) => { url: string; initJson?: string };
  readonly symbolsRequest: () => { url: string; initJson?: string };
  readonly socketUrl: (symbol: string, channel: 'trades' | 'bars', native: NativeInterval | null) => string;
  readonly subscription: (symbol: string, channel: 'trades' | 'bars', native: NativeInterval | null) => VenueSubscription;
  readonly parsers: VenueParsers;
  readonly defaultSymbols: readonly SymbolInfo[];
}

function throwIfAborted(signal?: AbortSignal): void {
  if (signal?.aborted) throw new DataValidationError('Request aborted');
}

/**
 * Reusable DataAdapter backed by the renderer IPC bridge and a venue's pure parsers.
 * REST history is always fetched from bars <= the requested timeframe; larger candles
 * are never subdivided into invented smaller bars.
 */
export class BridgeVenueAdapter implements DataAdapter {
  readonly id: string;
  readonly name: string;
  readonly capabilities: AdapterCapabilities;
  private readonly spec: VenueSpec;
  private readonly bridge: OChartBridge;

  constructor(spec: VenueSpec, bridge?: OChartBridge) {
    this.spec = spec;
    this.id = spec.id;
    this.name = spec.name;
    this.capabilities = spec.capabilities;
    this.bridge = requireBridge(bridge);
  }

  async fetchHistory(request: HistoryRequest, signal?: AbortSignal): Promise<Bar[]> {
    throwIfAborted(signal);
    if (request.limit <= 0) return [];
    const native = this.spec.nativeInterval(request.timeframe);
    if (native === null) {
      throw new DataValidationError(`${this.name} cannot serve ${formatTimeframe(request.timeframe)} history`);
    }
    const req = this.spec.historyRequest(request.symbol, native, request);
    const raw = await this.bridge.fetchJson(req.url, req.initJson);
    throwIfAborted(signal);
    const parsed = normalizeBars(this.spec.parsers.history(parseJson(raw), request.timeframe, native));
    let bars = parsed;
    if (native.timeframe.id !== request.timeframe.id) {
      const aggregated = aggregateBars(parsed, request.timeframe, {
        sourceTimeframe: native.timeframe,
        now: Number.POSITIVE_INFINITY,
      });
      bars = [...aggregated.closed, ...(aggregated.forming === null ? [] : [aggregated.forming])];
    }
    const sliced = bars.slice(-request.limit);
    return markHistoryForming(sliced, request.timeframe);
  }

  async fetchTrades(symbol: string, limit: number, signal?: AbortSignal): Promise<Trade[]> {
    throwIfAborted(signal);
    if (!this.capabilities.trades || this.spec.tradesRequest === undefined) {
      throw new DataValidationError(`${this.name} does not provide public trade history`);
    }
    const req = this.spec.tradesRequest(symbol, limit);
    const raw = await this.bridge.fetchJson(req.url, req.initJson);
    throwIfAborted(signal);
    return normalizeTrades(this.spec.parsers.trades(parseJson(raw))).slice(-limit);
  }

  subscribeTrades(symbol: string, onTrade: (trade: Trade) => void, onStatus: FeedStatusListener): Unsubscribe {
    return this.openFeed(symbol, 'trades', null, (data) => {
      for (const trade of this.spec.parsers.tradeMessage(parseJson(data))) onTrade(trade);
    }, onStatus);
  }

  subscribeBars(symbol: string, timeframe: Timeframe, onBar: (bar: Bar) => void, onStatus: FeedStatusListener): Unsubscribe {
    if (!this.capabilities.bars) {
      return this.aggregateFromTrades(symbol, timeframe, onBar, onStatus);
    }
    const native = this.spec.nativeInterval(timeframe);
    if (native === null) {
      return this.aggregateFromTrades(symbol, timeframe, onBar, onStatus);
    }
    return this.openFeed(symbol, 'bars', native, (data) => {
      for (const bar of this.spec.parsers.candleMessage(parseJson(data))) {
        onBar(native.timeframe.id === timeframe.id
          ? bar
          : this.convertLiveBar(bar, timeframe, native.timeframe));
      }
    }, onStatus);
  }

  async discoverSymbols(signal?: AbortSignal): Promise<SymbolInfo[]> {
    throwIfAborted(signal);
    const req = this.spec.symbolsRequest();
    try {
      const raw = await this.bridge.fetchJson(req.url, req.initJson);
      throwIfAborted(signal);
      const parsed = this.spec.parsers.symbols(parseJson(raw));
      if (parsed.length > 0) return parsed.slice(0, 10_000);
    } catch (error) {
      if (signal?.aborted) throw error;
      // Discovery is best-effort: fall back to curated synthetic defaults when unavailable.
    }
    return [...this.spec.defaultSymbols];
  }

  private openFeed(
    symbol: string,
    channel: 'trades' | 'bars',
    native: NativeInterval | null,
    onData: (data: string) => void,
    onStatus: FeedStatusListener,
  ): Unsubscribe {
    const socket = new BridgeSocket(this.bridge);
    const url = this.spec.socketUrl(symbol, channel, native);
    let closed = false;
    const emitStatus = (status: string): void => {
      if (closed) return;
      if (status === 'OPEN') onStatus('LIVE');
      else if (status === 'CLOSED') onStatus('RECONNECTING');
      else if (status === 'ERROR') onStatus('ERROR');
    };
    void socket.open(url, (data) => {
      if (!closed) onData(data);
    }, emitStatus).then(() => {
      if (closed) return;
      const sub = this.spec.subscription(symbol, channel, native);
      for (const message of sub.messages) void socket.send(message).catch(() => onStatus('ERROR'));
    }).catch(() => {
      if (!closed) onStatus('ERROR');
    });
    return () => {
      closed = true;
      socket.close();
    };
  }

  /** Incremental local aggregation when a venue streams trades but no candle channel. */
  private aggregateFromTrades(
    symbol: string,
    timeframe: Timeframe,
    onBar: (bar: Bar) => void,
    onStatus: FeedStatusListener,
  ): Unsubscribe {
    let current: Bar | null = null;
    let count = 0;
    const ms = timeframeMs(timeframe);
    return this.subscribeTrades(symbol, (trade) => {
      if (ms !== null) {
        const open = Math.floor(trade.time / ms) * ms;
        if (current === null || current.time !== open) {
          if (current !== null) onBar({ ...current, forming: false });
          current = { time: open, open: trade.price, high: trade.price, low: trade.price, close: trade.price, volume: trade.size, forming: true };
        } else {
          current = {
            ...current,
            high: Math.max(current.high, trade.price),
            low: Math.min(current.low, trade.price),
            close: trade.price,
            volume: current.volume + trade.size,
            forming: true,
          };
        }
        onBar(current);
      } else if (timeframe.unit === 'ticks') {
        count++;
        if (current === null) {
          current = { time: trade.time, open: trade.price, high: trade.price, low: trade.price, close: trade.price, volume: trade.size, forming: true };
        } else {
          current = {
            ...current,
            high: Math.max(current.high, trade.price),
            low: Math.min(current.low, trade.price),
            close: trade.price,
            volume: current.volume + trade.size,
            forming: true,
          };
        }
        if (count >= timeframe.value) {
          onBar({ ...current, forming: false });
          current = null;
          count = 0;
        } else {
          onBar(current);
        }
      }
    }, onStatus);
  }

  /** Aggregates a native WebSocket candle into a larger requested timeframe bucket. */
  private convertLiveBar(bar: Bar, target: Timeframe, native: Timeframe): Bar {
    const result = aggregateBars([{ ...bar, forming: false }], target, {
      sourceTimeframe: native,
      now: Number.POSITIVE_INFINITY,
    });
    const emitted = result.forming ?? result.closed[result.closed.length - 1];
    if (emitted === undefined) throw new DataValidationError('Live bar aggregation produced no bar');
    return bar.forming ? { ...emitted, forming: true } : emitted;
  }
}

/** Default helper for venues whose REST history endpoint is a plain GET returning bars. */
export function getHistory(symbol: string, native: NativeInterval, request: HistoryRequest, path: string, query: Record<string, string>): { url: string } {
  const params = new URLSearchParams(query);
  if (request.endTime !== undefined) params.set('endTime', String(request.endTime));
  return { url: `${path}?${params.toString()}` };
}

/** Converts raw numeric trade fields into a validated Trade. */
export function toTrade(time: number, price: number, size: number): Trade {
  if (!Number.isFinite(time) || !Number.isFinite(price) || !Number.isFinite(size)) {
    throw new DataValidationError('Trade fields must be finite');
  }
  if (price <= 0 || size < 0) throw new DataValidationError('Trade price must be positive and size non-negative');
  return Object.freeze({ time: Math.trunc(time), price, size });
}

/** Picks the coarsest native interval whose duration divides `targetMs` exactly. */
export function chooseNativeInterval(
  candidates: readonly { readonly code: string; readonly timeframe: Timeframe }[],
  targetMs: number,
): NativeInterval | null {
  let best: NativeInterval | null = null;
  for (const candidate of candidates) {
    const ms = timeframeMs(candidate.timeframe);
    if (ms === null || ms > targetMs || targetMs % ms !== 0) continue;
    if (best === null || ms > (timeframeMs(best.timeframe) ?? 0)) best = candidate;
  }
  return best;
}

/** Re-export aggregation so venue modules can use forming-aware trade aggregation in tests. */
export { aggregateTrades };
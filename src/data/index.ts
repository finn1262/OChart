import type { Bar, SymbolInfo, Timeframe } from '../shared/types.js';
import type { DataEngine, StartLiveOptions } from '../shared/controller.js';
import type { DataAdapter, OChartBridge, Unsubscribe } from '../shared/contracts.js';
import { createAdapter, VENUE_IDS, VENUE_SPECS } from './adapters/index.js';
import { DEMO_SYMBOLS } from './adapters/demo.js';
import { SymbolCatalog } from './adapters/catalog.js';
import { LiveFeed } from './LiveFeed.js';
import { BarCache } from './cache.js';

export { BarCache, barCachePath, BAR_CACHE_VERSION } from './cache.js';
export {
  parseTimeframe, tryParseTimeframe, formatTimeframe, timeframeMs, bucketOpenMs, bucketEndMs, bucketOpens,
  TIMEFRAME_PRESETS, RANGE_BOUNDS, parseRangeTimeframe, formatRangeTimeframe,
} from './timeframes.js';
export type { RangeTimeframe } from './timeframes.js';
export { aggregateTrades, aggregateBars, DataValidationError, validateBar, validateTrade } from './aggregation.js';
export { SeriesStore, barsEqual } from './series.js';
export { detectGaps, mergeBackfill } from './gap.js';
export { LiveFeed } from './LiveFeed.js';
export { SymbolCatalog, parseCsvImport, parseJsonImport, inferColumnMapping } from './adapters/catalog.js';
export { createAdapter, VENUE_IDS, VENUE_SPECS } from './adapters/index.js';
export { generateDemoBars, generateDemoTrades, DEMO_SYMBOLS } from './adapters/demo.js';

/** Creates the renderer-side data engine wired to the keyless venue registry and bridge. */
export function createDataEngine(bridge?: OChartBridge): DataEngine {
  const catalog = new SymbolCatalog();
  const adapters = new Map<string, DataAdapter>();
  let activeVenue = 'demo';
  let activeFeed: LiveFeed | null = null;
  let lastLive: Parameters<DataEngine['startLive']> | null = null;
  const cache = bridge === undefined ? new BarCache() : new BarCache({ bridge });

  for (const id of VENUE_IDS) {
    const adapter = createAdapter(id, bridge);
    adapters.set(id, adapter);
    catalog.upsert(adapter.id === 'demo' ? DEMO_SYMBOLS : (VENUE_SPECS[id]?.defaultSymbols ?? []), id);
  }

  function adapterFor(symbol?: SymbolInfo): DataAdapter {
    // A symbol's declared venue is authoritative: the default workspace symbol
    // (Binance BTCUSDT) must never fall back to the demo adapter when activeVenue
    // has not been set explicitly. activeVenue is used only when the symbol has
    // no recognised venue.
    const requested = symbol?.venue.trim().toLowerCase();
    const id = requested !== undefined && requested.length > 0 && adapters.has(requested)
      ? requested
      : activeVenue;
    return adapters.get(id) ?? (adapters.get('demo') as DataAdapter);
  }

  return {
    async loadHistory(symbol: SymbolInfo, timeframe: Timeframe, limit = 500): Promise<readonly Bar[]> {
      const adapter = adapterFor(symbol);
      const key = { venue: adapter.id, symbol: symbol.symbol, timeframe: timeframe.id };
      if (adapter.id !== 'demo') {
        const cached = await cache.getEntry(key);
        if (cached !== null && (cached.bars.length >= limit || cached.requestedLimit >= limit)) {
          return cached.bars.length > limit ? cached.bars.slice(-limit) : cached.bars;
        }
      }
      const history = await adapter.fetchHistory({ symbol: symbol.symbol, timeframe, limit });
      if (adapter.id !== 'demo') cache.set(key, history, limit);
      return history;
    },
    startLive(
      symbol: SymbolInfo,
      timeframe: Timeframe,
      onBar: (bar: Bar) => void,
      onState: (state: 'DEMO' | 'CONNECTING' | 'LIVE' | 'RECONNECTING' | 'STALE' | 'DELAYED' | 'OFFLINE' | 'ERROR') => void,
      preload?: readonly Bar[] | StartLiveOptions,
    ): Unsubscribe {
      activeFeed?.stop();
      lastLive = [symbol, timeframe, onBar, onState, preload];
      const adapter = adapterFor(symbol);
      const history = preload === undefined ? undefined
        : Array.isArray(preload) ? (preload as readonly Bar[])
          : (preload as StartLiveOptions).history;
      activeFeed = new LiveFeed(adapter);
      return activeFeed.start(symbol, timeframe, onBar, onState, history === undefined ? {} : { history });
    },
    setVenue(venue: string): void {
      const id = venue.trim().toLowerCase();
      if (!adapters.has(id)) throw new Error(`Unknown venue: ${venue}`);
      activeVenue = id;
      // Restart the active stream if its symbol has no explicit venue; otherwise
      // the symbol's declared venue remains authoritative and the feed is unchanged.
      if (lastLive !== null) {
        const [symbol, timeframe, onBar, onState, preload] = lastLive;
        const declared = symbol.venue.trim().toLowerCase();
        if (declared.length === 0 || !adapters.has(declared)) {
          this.startLive(symbol, timeframe, onBar, onState, preload);
        }
      }
    },
    async searchSymbols(query: string, limit = 100): Promise<readonly SymbolInfo[]> {
      const local = catalog.search(query, limit, activeVenue);
      return local.length > 0 ? local : catalog.search(query, limit);
    },
    async refreshCatalog(): Promise<void> {
      // Discover symbols from every keyless live venue, never from the synthetic
      // DEMO adapter; one failing venue must not block the others.
      await Promise.allSettled(
        VENUE_IDS.filter((id) => id !== 'demo').map((id) => catalog.refresh(adapters.get(id) as DataAdapter)),
      );
    },
  };
}
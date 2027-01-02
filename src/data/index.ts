import type { AnyTimeframe, Bar, SymbolInfo } from '../shared/types.js';
import type { DataEngine, StartLiveOptions } from '../shared/controller.js';
import type { DataAdapter, OChartBridge, Unsubscribe } from '../shared/contracts.js';
import { createAdapter, VENUE_IDS, VENUE_SPECS } from './adapters/index.js';
import { isRangeTimeframe } from './timeframes.js';
import { rangeMinTick } from './LiveFeed.js';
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
  const discoveredVenues = new Set<string>();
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

  async function loadHistory(symbol: SymbolInfo, timeframe: AnyTimeframe, limit = 500): Promise<readonly Bar[]> {
    const adapter = adapterFor(symbol);
    const key = { venue: adapter.id, symbol: symbol.symbol, timeframe: timeframe.id };
    if (adapter.id !== 'demo' && !isRangeTimeframe(timeframe)) {
      const cached = await cache.getEntry(key);
      if (cached !== null && (cached.bars.length >= limit || cached.requestedLimit >= limit)) {
        return cached.bars.length > limit ? cached.bars.slice(-limit) : cached.bars;
      }
    }
    const minTick = isRangeTimeframe(timeframe) ? rangeMinTick(symbol) : undefined;
    const history = await adapter.fetchHistory({
      symbol: symbol.symbol, timeframe, limit,
      ...(minTick !== undefined ? { minTick } : {}),
    });
    if (adapter.id !== 'demo' && !isRangeTimeframe(timeframe)) cache.set(key, history, limit);
    return history;
  }

  function startLive(
    symbol: SymbolInfo,
    timeframe: AnyTimeframe,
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
    const unsubscribe = activeFeed.start(symbol, timeframe, onBar, onState, history === undefined ? {} : { history });
    return () => {
      lastLive = null;
      unsubscribe();
    };
  }

  return {
    loadHistory,
    startLive,
    setVenue(venue: string): void {
      const id = venue.trim().toLowerCase();
      if (!adapters.has(id)) throw new Error(`Unknown venue: ${venue}`);
      activeVenue = id;
      // Restart only a venue-agnostic live feed, and never replay bars preloaded
      // from a different adapter into the new one (they would be labeled LIVE).
      if (lastLive !== null) {
        const [symbol, timeframe, onBar, onState] = lastLive;
        const declared = symbol.venue.trim().toLowerCase();
        if (declared.length === 0 || !adapters.has(declared)) {
          startLive(symbol, timeframe, onBar, onState);
        }
      }
    },
    async searchSymbols(query: string, limit = 100): Promise<readonly SymbolInfo[]> {
      // Always search the full multi-venue catalogue: scoping to activeVenue
      // (default 'demo') would hide discovered live symbols behind synthetic hits.
      // Discover full venue symbol lists lazily on the first real query (once per
      // venue), rather than firing seven REST calls on every app launch.
      const local = catalog.search(query, limit);
      // Discover full venue lists only when the curated local catalogue has no
      // match, so ordinary symbol switches never fire seven REST discovery calls.
      if (query.trim().length > 0 && local.length === 0) {
        for (const id of VENUE_IDS) {
          if (id === 'demo' || discoveredVenues.has(id)) continue;
          discoveredVenues.add(id);
          void catalog.refresh(adapters.get(id) as DataAdapter).catch(() => undefined);
        }
      }
      return local;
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

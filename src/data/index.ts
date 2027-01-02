import type { AnyTimeframe, Bar, SymbolInfo } from '../shared/types.js';
import type { DataEngine, StartLiveOptions } from '../shared/controller.js';
import type { DataAdapter, OChartBridge, Unsubscribe } from '../shared/contracts.js';
import { createAdapter, VENUE_IDS, VENUE_SPECS } from './adapters/index.js';
import { BridgeVenueAdapter } from './adapters/support.js';
import { formatTimeframe, isRangeTimeframe } from './timeframes.js';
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

interface ActiveLiveFeed {
  feed: LiveFeed;
  unsubscribe: Unsubscribe;
  readonly symbol: SymbolInfo;
  readonly timeframe: AnyTimeframe;
  readonly onBar: (bar: Bar) => void;
  readonly onState: Parameters<DataEngine['startLive']>[3];
  readonly preload: readonly Bar[] | StartLiveOptions | undefined;
}

/** Creates the renderer-side data engine wired to the keyless venue registry and bridge. */
export function createDataEngine(bridge?: OChartBridge): DataEngine {
  const catalog = new SymbolCatalog();
  const adapters = new Map<string, DataAdapter>();
  let activeVenue = 'demo';
  // One independent feed per startLive call so multi-pane layouts can stream
  // different symbols/timeframes concurrently (#245).
  const activeFeeds = new Set<ActiveLiveFeed>();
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
    // has not been set explicitly, and an unknown venue must fail explicitly
    // instead of serving synthetic DEMO bars under a real-looking venue label (#254).
    const requested = symbol?.venue.trim().toLowerCase();
    if (requested !== undefined && requested.length > 0) {
      const declared = adapters.get(requested);
      if (declared === undefined) throw new Error(`Unsupported venue: ${symbol?.venue.trim() ?? ''}`);
      return declared;
    }
    const fallback = adapters.get(activeVenue) ?? adapters.get('demo');
    if (fallback === undefined) throw new Error('Unsupported venue: ' + activeVenue);
    return fallback;
  }

  async function loadHistory(symbol: SymbolInfo, timeframe: AnyTimeframe, limit = 500): Promise<readonly Bar[]> {
    const adapter = adapterFor(symbol);
    const key = { venue: adapter.id, symbol: symbol.symbol, timeframe: formatTimeframe(timeframe) };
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
    if (adapter.id !== 'demo' && !isRangeTimeframe(timeframe)) {
      const closedCount = history.filter((bar) => !bar.forming).length;
      // Never cache a page-capped short result as if it satisfied a larger limit;
      // a complete result (satisfied, venue-exhausted, or bounded tick budget) may.
      const complete = adapter instanceof BridgeVenueAdapter ? adapter.historyComplete : closedCount >= limit;
      cache.set(key, history, complete ? limit : closedCount);
    }
    return history;
  }

  function startLive(
    symbol: SymbolInfo,
    timeframe: AnyTimeframe,
    onBar: (bar: Bar) => void,
    onState: (state: 'DEMO' | 'CONNECTING' | 'LIVE' | 'RECONNECTING' | 'STALE' | 'DELAYED' | 'OFFLINE' | 'ERROR', detail?: string) => void,
    preload?: readonly Bar[] | StartLiveOptions,
  ): Unsubscribe {
    let adapter: DataAdapter;
    try {
      adapter = adapterFor(symbol);
    } catch (error) {
      const detail = error instanceof Error ? error.message : String(error);
      onState('ERROR', detail);
      return () => undefined;
    }
    const history = preload === undefined ? undefined
      : Array.isArray(preload) ? (preload as readonly Bar[])
        : (preload as StartLiveOptions).history;
    const feed = new LiveFeed(adapter);
    const entry: ActiveLiveFeed = {
      feed,
      symbol,
      timeframe,
      onBar,
      onState,
      preload,
      unsubscribe: () => undefined,
    };
    const stopFeed = (): void => {
      if (!activeFeeds.delete(entry)) return;
      entry.unsubscribe();
      entry.feed.stop();
    };
    const unsubscribe = feed.start(symbol, timeframe, onBar, onState, history === undefined ? {} : { history });
    entry.unsubscribe = unsubscribe;
    activeFeeds.add(entry);
    return stopFeed;
  }

  return {
    loadHistory,
    startLive,
    setVenue(venue: string): void {
      const id = venue.trim().toLowerCase();
      if (!adapters.has(id)) throw new Error(`Unknown venue: ${venue}`);
      activeVenue = id;
      // Restart only venue-agnostic live feeds, and never replay bars preloaded
      // from a different adapter into the new one (they would be labeled LIVE).
      for (const entry of [...activeFeeds]) {
        const declared = entry.symbol.venue.trim().toLowerCase();
        if (declared.length > 0 && adapters.has(declared)) continue;
        activeFeeds.delete(entry);
        entry.unsubscribe();
        entry.feed.stop();
        startLive(entry.symbol, entry.timeframe, entry.onBar, entry.onState, entry.preload);
      }
    },
    async searchSymbols(query: string, limit = 100): Promise<readonly SymbolInfo[]> {
      // Always search the full multi-venue catalogue: scoping to activeVenue
      // (default 'demo') would hide discovered live symbols behind synthetic hits.
      // Discover full venue symbol lists lazily on the first real query (once per
      // venue), rather than firing seven REST calls on every app launch. Lazy
      // discovery is fire-and-forget here; awaiting it for first-query results
      // (issue #241) is scheduled for the follow-up data PR after #229 merges.
      const local = catalog.search(query, limit);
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

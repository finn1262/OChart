import type { DataAdapter, OChartBridge } from '../../shared/contracts.js';
import { binanceSpec } from './binance.js';
import { bybitSpec } from './bybit.js';
import { okxSpec } from './okx.js';
import { coinbaseSpec } from './coinbase.js';
import { krakenSpec } from './kraken.js';
import { hyperliquidSpec } from './hyperliquid.js';
import { deribitSpec } from './deribit.js';
import { DemoAdapter } from './demo.js';
import { BridgeVenueAdapter, type VenueSpec } from './support.js';

/** All synthetic/live venue specifications, keyed by adapter id. */
export const VENUE_SPECS: Readonly<Record<string, VenueSpec>> = Object.freeze({
  binance: binanceSpec,
  bybit: bybitSpec,
  okx: okxSpec,
  coinbase: coinbaseSpec,
  kraken: krakenSpec,
  hyperliquid: hyperliquidSpec,
  deribit: deribitSpec,
});

export const VENUE_IDS: readonly string[] = Object.freeze(['demo', ...Object.keys(VENUE_SPECS)]);

/** Creates one adapter by id using the renderer's network bridge. */
export function createAdapter(id: string, bridge?: OChartBridge): DataAdapter {
  const normalized = id.trim().toLowerCase();
  if (normalized === 'demo') return new DemoAdapter();
  const spec = VENUE_SPECS[normalized];
  if (spec === undefined) throw new Error(`Unknown venue adapter: ${id}`);
  return new BridgeVenueAdapter(spec, bridge);
}
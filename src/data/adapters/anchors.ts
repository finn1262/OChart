import type { Timeframe } from '../../shared/types.js';
import type { BucketAnchor } from '../timeframes.js';

const HOUR_MS = 3_600_000;

/** OKX daily/weekly/monthly candles open at 00:00 UTC+8 (16:00 UTC the previous UTC day). */
const OKX_ANCHOR: BucketAnchor = Object.freeze({ timezoneOffsetMs: 8 * HOUR_MS });
/** Deribit daily candles open at 08:00 UTC, so its local calendar midnight is 08:00 UTC (UTC-8). */
const DERIBIT_DAILY_ANCHOR: BucketAnchor = Object.freeze({ timezoneOffsetMs: -8 * HOUR_MS });
/** Kraken's native weekly interval (10080) opens Thursday 00:00 UTC (epoch-aligned weeks). */
const KRAKEN_WEEK_ANCHOR: BucketAnchor = Object.freeze({ weekAnchorMs: 0 });

/**
 * Calendar bucket anchor for one venue and timeframe. Intraday timeframes are
 * always UTC-aligned; day/week/month boundaries follow the venue's native
 * candle anchor where it differs from UTC/Monday.
 */
export function venueBucketAnchor(venueId: string, timeframe: Timeframe): BucketAnchor | undefined {
  if (timeframe.unit !== 'days' && timeframe.unit !== 'weeks' && timeframe.unit !== 'months') return undefined;
  switch (venueId) {
    case 'okx':
      return OKX_ANCHOR;
    case 'deribit':
      // Weekly and monthly Deribit history is aggregated from UTC-aligned 2h candles, not the 08:00 UTC daily bars.
      return timeframe.unit === 'days' ? DERIBIT_DAILY_ANCHOR : undefined;
    case 'kraken':
      return timeframe.unit === 'weeks' ? KRAKEN_WEEK_ANCHOR : undefined;
    default:
      return undefined;
  }
}

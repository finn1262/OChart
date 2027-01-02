import { describe, expect, it } from 'vitest';
import { AlertEngine } from '../../src/alerts/engine.js';
import type { AlertRule, AlertSeriesKey, Bar } from '../../src/alerts/types.js';

const SERIES: AlertSeriesKey = { venue: 'BINANCE', symbol: 'BTCUSDT', timeframe: '1m' };

function rule(overrides: Partial<AlertRule> = {}): AlertRule {
  return {
    id: 'r1', series: SERIES, level: 100, condition: 'crossing_up', frequency: 'every_crossing', enabled: true,
    ...overrides,
  };
}

function bar(time: number, close: number): Bar {
  return { time, open: close, high: close + 1, low: close - 1, close, volume: 1 };
}

describe('closed-bar alert engine', () => {
  it('bootstraps on the first closed bar and rejects forming bars', () => {
    const engine = new AlertEngine();
    engine.addRule(rule());
    expect(() => engine.evaluateClosed({ ...bar(1000, 99), forming: true }, SERIES)).toThrow(/Forming bars/);
    expect(engine.evaluateClosed(bar(1000, 99), SERIES)).toEqual([]);
    expect(engine.evaluateClosed(bar(60_000, 101), SERIES)).toHaveLength(1);
  });

  it('detects true crosses but not touches, and respects up/down/either', () => {
    const engine = new AlertEngine();
    engine.addRule(rule({ id: 'up', condition: 'crossing_up' }));
    engine.addRule(rule({ id: 'down', condition: 'crossing_down' }));
    engine.addRule(rule({ id: 'either', condition: 'crossing_either' }));
    engine.evaluateClosed(bar(1000, 100), SERIES);
    expect(engine.evaluateClosed(bar(60_000, 100), SERIES).map((e) => e.ruleId)).toEqual([]); // touch
    expect(engine.evaluateClosed(bar(120_000, 101), SERIES).map((e) => e.ruleId)).toEqual(['up', 'either']);
    expect(engine.evaluateClosed(bar(180_000, 100), SERIES).map((e) => e.ruleId)).toEqual([]); // back to level = no cross
    expect(engine.evaluateClosed(bar(240_000, 99), SERIES).map((e) => e.ruleId)).toEqual(['down', 'either']);
  });

  it('persists dedupe and once/rearm semantics across restarts', () => {
    const engine = new AlertEngine();
    engine.addRule(rule({ frequency: 'once' }));
    engine.evaluateClosed(bar(1000, 99), SERIES);
    const first = engine.evaluateClosed(bar(60_000, 101), SERIES, 500);
    expect(first).toHaveLength(1);
    expect(first[0]).toMatchObject({ barTime: 60_000, close: 101, previousClose: 99, triggeredAt: 500 });

    // Duplicate delivery and subsequent crosses are suppressed while once is armed.
    expect(engine.evaluateClosed(bar(60_000, 101), SERIES)).toEqual([]);
    expect(engine.evaluateClosed(bar(120_000, 102), SERIES)).toEqual([]);
    const restored = AlertEngine.fromJSON(engine.toJSON());
    expect(Object.keys(JSON.parse(restored.toJSON()).statuses)).toEqual(['r1@binance|BTCUSDT|1m']);
    expect(JSON.parse(restored.toJSON()).statuses['r1@binance|BTCUSDT|1m']).toMatchObject({ onceTriggered: true, lastBarTime: 120_000, lastClose: 102 });
    expect(restored.evaluateClosed(bar(150_000, 99), SERIES)).toEqual([]);
    // A new cross after restart must still be suppressed while once-mode remains triggered.
    expect(restored.evaluateClosed(bar(180_000, 103), SERIES)).toEqual([]);
    restored.rearmRule('r1');
    expect(restored.evaluateClosed(bar(240_000, 100), SERIES)).toEqual([]); // back to level, no cross
    expect(restored.evaluateClosed(bar(300_000, 104), SERIES)).toHaveLength(1);
  });

  it('suppresses disabled rules while warming their baseline, and keeps log bounded', () => {
    const engine = new AlertEngine();
    engine.addRule(rule({ enabled: false }));
    engine.evaluateClosed(bar(1000, 99), SERIES);
    expect(engine.evaluateClosed(bar(60_000, 101), SERIES)).toEqual([]);
    expect(engine.log.some((e) => e.kind === 'disabled')).toBe(true);
    engine.setEnabled('r1', true);
    expect(engine.evaluateClosed(bar(120_000, 100), SERIES)).toEqual([]); // baseline back to level
    expect(engine.evaluateClosed(bar(180_000, 102), SERIES)).toHaveLength(1);
    // Older bars and repeated configurations never trigger again.
    expect(engine.evaluateClosed(bar(90_000, 105), SERIES)).toEqual([]);
    expect(engine.evaluateClosed(bar(180_000, 102), SERIES)).toEqual([]);
    expect(AlertEngine.fromJSON(engine.toJSON()).rules).toHaveLength(1);
    expect(() => AlertEngine.fromJSON('{"schemaVersion":99}')).toThrow(/Unsupported/);
  });

  it('scopes rules, baselines and dedupe strictly per venue/symbol/timeframe', () => {
    const engine = new AlertEngine();
    engine.addRule(rule({ id: 'btc-1m', series: SERIES }));
    engine.addRule(rule({ id: 'eth-1m', series: { venue: 'BINANCE', symbol: 'ETHUSDT', timeframe: '1m' } }));
    engine.addRule(rule({ id: 'btc-5m', series: { venue: 'BINANCE', symbol: 'BTCUSDT', timeframe: '5m' } }));
    engine.addRule(rule({ id: 'bybit-btc', series: { venue: 'BYBIT', symbol: 'BTCUSDT', timeframe: '1m' } }));

    expect(engine.evaluateClosed(bar(1000, 99), SERIES)).toEqual([]);
    expect(engine.evaluateClosed(bar(60_000, 101), SERIES).map((e) => e.ruleId)).toEqual(['btc-1m']);
    // Same bar time/price on another symbol or timeframe must not fire the BTC 1m rule.
    const eth: AlertSeriesKey = { venue: 'BINANCE', symbol: 'ETHUSDT', timeframe: '1m' };
    expect(engine.evaluateClosed(bar(1000, 99), eth)).toEqual([]);
    expect(engine.evaluateClosed(bar(60_000, 101), eth).map((e) => e.ruleId)).toEqual(['eth-1m']);
    const btc5m: AlertSeriesKey = { venue: 'BINANCE', symbol: 'BTCUSDT', timeframe: '5m' };
    expect(engine.evaluateClosed(bar(1000, 99), btc5m)).toEqual([]);
    expect(engine.evaluateClosed(bar(60_000, 101), btc5m).map((e) => e.ruleId)).toEqual(['btc-5m']);
    // Uppercase hour suffix and case-insensitive venue/symbol canonicalize to the same series.
    const uppercaseHour: AlertSeriesKey = { venue: 'binance', symbol: 'btcusdt', timeframe: '1H' };
    engine.addRule(rule({ id: 'hourly', series: uppercaseHour }));
    expect(engine.evaluateClosed(bar(1000, 99), { venue: 'BINANCE', symbol: 'BTCUSDT', timeframe: '1h' })).toEqual([]);
    expect(engine.evaluateClosed(bar(60_000, 101), { venue: 'BINANCE', symbol: 'BTCUSDT', timeframe: '1h' }).map((e) => e.ruleId)).toEqual(['hourly']);
    // Persisted state preserves per-series dedupe/scoping.
    expect(AlertEngine.fromJSON(engine.toJSON()).evaluateClosed(bar(60_000, 101), SERIES)).toEqual([]);
  });

  it('whitelists and bounds rule fields on import', () => {
    expect(() => engineAddWithExtra()).toThrow(/Disallowed rule field/);
    expect(() => new AlertEngine().addRule(rule({ id: 'bad id!' }))).toThrow(/Invalid alert rule id/);
    for (const timeframe of ['1000m', '999s', '1000M', '1000D', '5h', '46m', '13M']) {
      expect(() => new AlertEngine().addRule(rule({ series: { ...SERIES, timeframe } })), timeframe).toThrow(/Invalid alert series timeframe/);
    }
    for (const timeframe of ['1000T', '45s', '45m', '4H', '4h', '365D', '52W', '12M']) {
      expect(() => new AlertEngine().addRule(rule({ id: `ok-${timeframe}`, series: { ...SERIES, timeframe } })), timeframe).not.toThrow();
    }
  });
});

function engineAddWithExtra(): void {
  const engine = new AlertEngine();
  engine.addRule({ ...rule(), unexpected: 'payload' } as unknown as AlertRule);
}
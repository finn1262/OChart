#!/usr/bin/env python3
"""Independent Python reference implementations for the nine OChart built-in studies.

This script is deliberately separate from the Rust implementation: it computes every study
from the formulas documented in docs/studies.md and writes deterministic golden JSON fixtures
under fixtures/indicators/. The Rust tests load those fixtures and require agreement within
1e-8 relative tolerance.

Run from the app/ directory:
    python scripts/reference_indicators.py
"""

from __future__ import annotations

import json
import math
import os

NAN = float("nan")
MILLIS_PER_UTC_DAY = 86_400_000


# --- deterministic synthetic OHLCV generation (own LCG, independent of Python random) -------


class Lcg:
    """64-bit LCG (Knuth MMIX constants) producing floats in [0, 1)."""

    def __init__(self, seed: int) -> None:
        self.state = seed & 0xFFFFFFFFFFFFFFFF

    def next_f64(self) -> float:
        self.state = (self.state * 6364136223846793005 + 1442695040888963407) & 0xFFFFFFFFFFFFFFFF
        return (self.state >> 11) / float(1 << 53)


def make_bars(seed: int, count: int, start_time: int, *, gap_every: int = 0,
              zero_volume_every: int = 0, mode: str = "random") -> list[list[float]]:
    rng = Lcg(seed)
    bars: list[list[float]] = []
    price = 100.0
    time = start_time
    for i in range(count):
        if mode == "flat":
            open_ = high = low = close = 100.0
            volume = 0.0
        elif mode == "rising_zero_volume":
            open_ = price
            close = price * 1.002
            high = close * 1.0005
            low = open_ * 0.9995
            volume = 0.0
            price = close
        elif mode == "ramp":
            open_ = float(i + 1)
            close = open_ + 1.0
            high = close + 0.5
            low = open_ - 0.5
            volume = 100.0 * (i + 1)
            price = close
        else:
            open_ = price
            change = (rng.next_f64() - 0.5) * 0.02 * price
            close = max(1.0, open_ + change)
            spread = 0.004 * price
            high = max(open_, close) + rng.next_f64() * spread
            low = min(open_, close) - rng.next_f64() * spread
            volume = round(rng.next_f64() * 1000.0, 4)
            if zero_volume_every and i % zero_volume_every == 0:
                volume = 0.0
            price = close
        bars.append([time, open_, high, low, close, volume])
        step = 60_000
        if gap_every and (i + 1) % gap_every == 0:
            step *= 6
        time += step
    return bars


# --- indicator reference implementations ----------------------------------------------------


def _clean(value: float) -> float | None:
    if value is None or math.isnan(value):
        return None
    return value


def _sma_series(values: list[float], period: int) -> list[float]:
    out: list[float] = []
    window: list[float] = []
    for value in values:
        window.append(value)
        if len(window) > period:
            window.pop(0)
        if len(window) < period:
            out.append(NAN)
        else:
            out.append(sum(window) / period)
    return out


class Ema:
    def __init__(self, period: int) -> None:
        self.period = period
        self.alpha = 2.0 / (period + 1.0)
        self.seed_sum = 0.0
        self.seed_count = 0
        self.value = NAN
        self.ready = False

    def push(self, value: float) -> float:
        if self.ready:
            self.value = self.alpha * value + (1.0 - self.alpha) * self.value
            return self.value
        self.seed_sum += value
        self.seed_count += 1
        if self.seed_count == self.period:
            self.value = self.seed_sum / self.period
            self.ready = True
        return self.value


class Wilder:
    def __init__(self, period: int) -> None:
        self.period = period
        self.seed_sum = 0.0
        self.seed_count = 0
        self.value = NAN
        self.ready = False

    def push(self, value: float) -> float:
        if self.ready:
            self.value = (self.value * (self.period - 1.0) + value) / self.period
            return self.value
        self.seed_sum += value
        self.seed_count += 1
        if self.seed_count == self.period:
            self.value = self.seed_sum / self.period
            self.ready = True
        return self.value


def indicator_sma(bars: list[list[float]], settings: dict) -> dict[str, list[float]]:
    closes = [bar[4] for bar in bars]
    return {"sma": _sma_series(closes, settings["period"])}


def indicator_ema(bars: list[list[float]], settings: dict) -> dict[str, list[float]]:
    ema = Ema(settings["period"])
    return {"ema": [ema.push(bar[4]) for bar in bars]}


def indicator_vwap(bars: list[list[float]], settings: dict) -> dict[str, list[float]]:
    anchor = settings["anchor"]
    session_day = None
    cumulative_pv = 0.0
    cumulative_volume = 0.0
    out: list[float] = []
    for time, _open, high, low, close, volume in bars:
        if anchor == "utc_day":
            day = int(time) // MILLIS_PER_UTC_DAY
            if session_day != day:
                session_day = day
                cumulative_pv = 0.0
                cumulative_volume = 0.0
        typical = (high + low + close) / 3.0
        cumulative_pv += typical * volume
        cumulative_volume += volume
        out.append(typical if cumulative_volume == 0.0 else cumulative_pv / cumulative_volume)
    return {"vwap": out}


def indicator_bollinger(bars: list[list[float]], settings: dict) -> dict[str, list[float]]:
    period = settings["period"]
    multiplier = settings["multiplier"]
    window: list[float] = []
    middle: list[float] = []
    upper: list[float] = []
    lower: list[float] = []
    for bar in bars:
        window.append(bar[4])
        if len(window) > period:
            window.pop(0)
        if len(window) < period:
            middle.append(NAN)
            upper.append(NAN)
            lower.append(NAN)
            continue
        mean = sum(window) / period
        variance = sum((value - mean) ** 2 for value in window) / period
        deviation = math.sqrt(max(variance, 0.0))
        middle.append(mean)
        upper.append(mean + multiplier * deviation)
        lower.append(mean - multiplier * deviation)
    return {"middle": middle, "upper": upper, "lower": lower}


def _rsi_value(avg_gain: float, avg_loss: float) -> float:
    if avg_gain == 0.0 and avg_loss == 0.0:
        return 50.0
    if avg_loss == 0.0:
        return 100.0
    if avg_gain == 0.0:
        return 0.0
    rs = avg_gain / avg_loss
    return 100.0 - 100.0 / (1.0 + rs)


def indicator_rsi(bars: list[list[float]], settings: dict) -> dict[str, list[float]]:
    period = settings["period"]
    gains = Wilder(period)
    losses = Wilder(period)
    prev_close: float | None = None
    out: list[float] = []
    for bar in bars:
        close = bar[4]
        if prev_close is None:
            out.append(NAN)
        else:
            delta = close - prev_close
            gain = delta if delta > 0.0 else 0.0
            loss = -delta if delta < 0.0 else 0.0
            gains.push(gain)
            losses.push(loss)
            if gains.ready and losses.ready:
                out.append(_rsi_value(gains.value, losses.value))
            else:
                out.append(NAN)
        prev_close = close
    return {"rsi": out}


def indicator_macd(bars: list[list[float]], settings: dict) -> dict[str, list[float]]:
    fast = Ema(settings["fast_period"])
    slow = Ema(settings["slow_period"])
    signal = Ema(settings["signal_period"])
    macd_out: list[float] = []
    signal_out: list[float] = []
    histogram_out: list[float] = []
    for bar in bars:
        close = bar[4]
        fast_value = fast.push(close)
        slow_value = slow.push(close)
        if fast.ready and slow.ready:
            macd = fast_value - slow_value
            sig = signal.push(macd)
            macd_out.append(macd)
            if signal.ready:
                signal_out.append(sig)
                histogram_out.append(macd - sig)
            else:
                signal_out.append(NAN)
                histogram_out.append(NAN)
        else:
            macd_out.append(NAN)
            signal_out.append(NAN)
            histogram_out.append(NAN)
    return {"macd": macd_out, "signal": signal_out, "histogram": histogram_out}


def indicator_atr(bars: list[list[float]], settings: dict) -> dict[str, list[float]]:
    wilder = Wilder(settings["period"])
    prev_close: float | None = None
    out: list[float] = []
    for _time, _open, high, low, close, _volume in bars:
        if prev_close is None:
            true_range = high - low
        else:
            true_range = max(high - low, abs(high - prev_close), abs(low - prev_close))
        prev_close = close
        out.append(wilder.push(true_range))
    return {"atr": out}


def indicator_stochastic(bars: list[list[float]], settings: dict) -> dict[str, list[float]]:
    k_period = settings["k_period"]
    k_smooth = settings["k_smooth"]
    d_period = settings["d_period"]
    highs: list[float] = []
    lows: list[float] = []
    k_values: list[float] = []
    d_values: list[float] = []
    k_out: list[float] = []
    d_out: list[float] = []
    for _time, _open, high, low, close, _volume in bars:
        highs.append(high)
        lows.append(low)
        if len(highs) > k_period:
            highs.pop(0)
            lows.pop(0)
        if len(highs) < k_period:
            k_out.append(NAN)
            d_out.append(NAN)
            continue
        highest = max(highs)
        lowest = min(lows)
        raw_k = 50.0 if highest == lowest else 100.0 * (close - lowest) / (highest - lowest)
        k_values.append(raw_k)
        if len(k_values) > k_smooth:
            k_values.pop(0)
        if len(k_values) < k_smooth:
            k_out.append(NAN)
            d_out.append(NAN)
            continue
        k = sum(k_values) / k_smooth
        k_out.append(k)
        d_values.append(k)
        if len(d_values) > d_period:
            d_values.pop(0)
        if len(d_values) < d_period:
            d_out.append(NAN)
        else:
            d_out.append(sum(d_values) / d_period)
    return {"k": k_out, "d": d_out}


def indicator_volume(bars: list[list[float]], settings: dict) -> dict[str, list[float]]:
    volumes = [bar[5] for bar in bars]
    return {"volume": volumes, "volume_ma": _sma_series(volumes, settings["ma_period"])}


REFERENCE = {
    "sma": indicator_sma,
    "ema": indicator_ema,
    "vwap": indicator_vwap,
    "bollinger": indicator_bollinger,
    "rsi": indicator_rsi,
    "macd": indicator_macd,
    "atr": indicator_atr,
    "stochastic": indicator_stochastic,
    "volume": indicator_volume,
}

DEFAULT_SETTINGS = {
    "sma": {"period": 20},
    "ema": {"period": 20},
    "vwap": {"anchor": "utc_day"},
    "bollinger": {"period": 20, "multiplier": 2.0},
    "rsi": {"period": 14},
    "macd": {"fast_period": 12, "slow_period": 26, "signal_period": 9},
    "atr": {"period": 14},
    "stochastic": {"k_period": 14, "k_smooth": 3, "d_period": 3},
    "volume": {"ma_period": 20},
}

PLOT_ORDER = {
    "sma": ["sma"],
    "ema": ["ema"],
    "vwap": ["vwap"],
    "bollinger": ["middle", "upper", "lower"],
    "rsi": ["rsi"],
    "macd": ["macd", "signal", "histogram"],
    "atr": ["atr"],
    "stochastic": ["k", "d"],
    "volume": ["volume", "volume_ma"],
}


def make_study(indicator: str, settings: dict, bars: list[list[float]]) -> dict:
    raw = REFERENCE[indicator](bars, settings)
    plots = {plot_id: [_clean(value) for value in raw[plot_id]] for plot_id in PLOT_ORDER[indicator]}
    return {"indicator": indicator, "settings": settings, "plots": plots}


def make_case(name: str, bars: list[list[float]], studies: list[tuple[str, dict]]) -> dict:
    return {
        "name": name,
        "bars": bars,
        "studies": [make_study(indicator, settings, bars) for indicator, settings in studies],
    }


def default_studies() -> list[tuple[str, dict]]:
    return [(indicator, dict(settings)) for indicator, settings in DEFAULT_SETTINGS.items()]


def build_small_vectors() -> dict:
    day_edge = 1_767_225_600_000 - 10 * 60_000  # 23:50 UTC on 2025-12-31
    hand_bars = []
    closes = [10.0, 11.0, 10.5, 12.0, 13.0, 12.5, 14.0, 13.5, 15.0, 16.0, 15.5, 17.0]
    volumes = [100.0, 200.0, 0.0, 150.0, 300.0, 250.0, 400.0, 0.0, 500.0, 450.0, 350.0, 600.0]
    for index, (close, volume) in enumerate(zip(closes, volumes)):
        open_ = closes[index - 1] if index > 0 else 10.0
        high = max(open_, close) + 0.5
        low = min(open_, close) - 0.5
        hand_bars.append([day_edge + index * 60_000, open_, high, low, close, volume])

    small_settings = [
        ("sma", {"period": 3}),
        ("ema", {"period": 4}),
        ("vwap", {"anchor": "utc_day"}),
        ("bollinger", {"period": 4, "multiplier": 2.0}),
        ("rsi", {"period": 3}),
        ("macd", {"fast_period": 3, "slow_period": 6, "signal_period": 2}),
        ("atr", {"period": 3}),
        ("stochastic", {"k_period": 4, "k_smooth": 2, "d_period": 2}),
        ("volume", {"ma_period": 3}),
    ]

    flat_bars = make_bars(9, 30, day_edge, mode="flat")
    rising_zero_bars = make_bars(11, 30, day_edge, mode="rising_zero_volume")
    ramp_bars = make_bars(5, 24, day_edge, mode="ramp")
    insufficient_bars = make_bars(13, 5, day_edge, zero_volume_every=2)
    empty_bars: list[list[float]] = []

    cases = [
        make_case("small_hand_checked", hand_bars, small_settings),
        make_case("flat_zero_volume", flat_bars, default_studies()),
        make_case("rising_zero_volume", rising_zero_bars, default_studies()),
        make_case("ramp_defaults", ramp_bars, default_studies()),
        make_case("insufficient_bars", insufficient_bars, default_studies()),
        make_case("empty_series", empty_bars, default_studies()),
    ]
    return {"generator": "scripts/reference_indicators.py", "format_version": 1, "cases": cases}


def build_synthetic_seeds() -> dict:
    start = 1_767_225_600_000 - 25 * 60_000  # crosses UTC midnight for VWAP resets
    cases = []
    for seed in (101, 202, 303):
        bars = make_bars(seed, 250, start, gap_every=37, zero_volume_every=29)
        cases.append(make_case(f"synthetic_seed_{seed}", bars, default_studies()))
    gap_bars = make_bars(404, 160, start, gap_every=11, zero_volume_every=7)
    cases.append(make_case("synthetic_gaps_zero_volume", gap_bars, default_studies()))
    return {"generator": "scripts/reference_indicators.py", "format_version": 1, "cases": cases}


def build_settings_variants() -> dict:
    start = 1_767_225_600_000 - 17 * 60_000
    bars = make_bars(777, 140, start, gap_every=23, zero_volume_every=13)
    studies = [
        ("sma", {"period": 7}),
        ("ema", {"period": 10}),
        ("vwap", {"anchor": "continuous"}),
        ("bollinger", {"period": 10, "multiplier": 1.5}),
        ("rsi", {"period": 7}),
        ("macd", {"fast_period": 5, "slow_period": 13, "signal_period": 4}),
        ("atr", {"period": 5}),
        ("stochastic", {"k_period": 7, "k_smooth": 2, "d_period": 4}),
        ("volume", {"ma_period": 5}),
    ]
    cases = [make_case("settings_variants_seed_777", bars, studies)]
    return {"generator": "scripts/reference_indicators.py", "format_version": 1, "cases": cases}


def write_fixture(directory: str, filename: str, payload: dict) -> None:
    path = os.path.join(directory, filename)
    with open(path, "w", encoding="utf-8", newline="\n") as handle:
        json.dump(payload, handle, separators=(",", ":"), allow_nan=False)
        handle.write("\n")
    size = os.path.getsize(path)
    cases = len(payload["cases"])
    studies = sum(len(case["studies"]) for case in payload["cases"])
    print(f"wrote {filename}: {cases} cases, {studies} studies, {size} bytes")


def main() -> None:
    script_dir = os.path.dirname(os.path.abspath(__file__))
    app_root = os.path.dirname(script_dir)
    output_dir = os.path.join(app_root, "fixtures", "indicators")
    os.makedirs(output_dir, exist_ok=True)
    write_fixture(output_dir, "small_vectors.json", build_small_vectors())
    write_fixture(output_dir, "synthetic_seeds.json", build_synthetic_seeds())
    write_fixture(output_dir, "settings_variants.json", build_settings_variants())


if __name__ == "__main__":
    main()

# O-Chart Indicator & Sandboxed Script Reference

Canonical specification for the indicator plugin contract, the built-in study library, the picker and the three sandboxed script languages. See also ADR 0005 (`docs/adr/0005-script-sandbox.md`) and `docs/PLAN.md`.

## 1. Single plugin contract

Built-ins, TypeScript/JavaScript scripts, Pine v5 subset scripts and Python scripts all implement the same contract from `src/shared/contracts.ts` and `src/shared/types.ts`:

```ts
export interface IndicatorPlugin {
  readonly id: string;
  readonly name: string;
  readonly inputs: readonly IndicatorInputDef[];
  readonly styles: readonly IndicatorStyleDef[];
  readonly pane: 'overlay' | 'pane';
  readonly description?: string;
  readonly category?: string;
}

export interface IndicatorStyleDef {
  readonly key: string;
  readonly label: string;
  readonly default: string;
  readonly kind?: 'color' | 'width'; // colour (default) or whole-number line width 1..6
}

export interface IndicatorExecutor {
  readonly plugin: IndicatorPlugin;
  compute(bars: readonly Bar[], inputs: IndicatorInputs): IndicatorResult;
}
```

`createIndicatorService(): IndicatorService` (`src/shared/controller.ts`) exposes:

- `compute(pluginId, bars, inputs): Promise<readonly Plot[]>` — a script error throws `Error('<message> (line N) [unsupported: X]')` so the renderer can show it.
- `registerScript(source, language, name?): Promise<{ id?: string; error?: string }>` — returns a deterministic `script-<language>-<hash>` / `pine-<hash>` / `python-<hash>` id or a structured error string.
- `listPlugins(): readonly { id, name, pane }[]`.

`inputs` carries declared input values; style overrides use the key `style.<styleKey>` (for example `{ period: 10, 'style.line': '#ff0000', 'style.lineWidth': '3' }`). `resolveIndicatorConfiguration(plugin, overrides, styleOverrides)` validates and coerces every declared input/style (unknown keys are ignored), clamping numbers to `min`/`max`, rejecting invalid colours and line widths outside the whole number range 1..6. Colour styles accept hex, `rgb()/rgba()` and a small CSS named-colour set; line-width styles accept integers 1..6 (stored as strings in `IndicatorStyles`).

Bars are `{ time, open, high, low, close, volume, forming? }` with UTC epoch-ms `time`, strictly ascending unique times and finite OHLCV. Plot values are index-aligned with the input `bars` array; `null` means no value (warmup). Non-finite numbers inside scripts become `null` at the host boundary.

`Plot`: `{ id, name, kind: 'line' | 'histogram' | 'dots' | 'band', color, lineWidth?, values, values2? }`. `band` uses `values` as upper and `values2` as lower; the renderer fills the band and draws line plots with `lineWidth` (default 1.5/2). The renderer currently draws solid plot lines only; dashed/dotted line-style options are not yet offered for indicator plots.

## 2. Built-in indicators (24)

Every built-in declares a category, pane placement, editable inputs and editable styles. Colour styles resolve per plot; `lineWidth` (kind `width`, default 2) applies to the study's line plots. "Warmup" is the number of leading `null` bars with default inputs (first defined index = warmup).

### Conventions shared by all built-ins

- **Sources:** `close` unless stated; `typical price (TP) = (high + low + close) / 3`; `hl2 = (high + low) / 2`.
- **SMA(n):** arithmetic mean of the last n values; null until n values exist.
- **EMA(n):** seeded with the SMA of the first n values, then `EMA_t = alpha * x_t + (1 - alpha) * EMA_{t-1}` with `alpha = 2 / (n + 1)`.
- **Wilder smoothing (RMA(n)):** seeded with the SMA of the first n values, then `RMA_t = (RMA_{t-1} * (n - 1) + x_t) / n`. Used by RSI, ATR, ADX/DMI and Keltner ATR.
- **True Range (TR):** `max(high - low, |high - prevClose|, |low - prevClose|)`; the first bar uses `high - low` (no previous close).
- **No lookahead:** every value at bar `t` is computed from bars with index `<= t` only. Incremental/prefix computation equals batch computation within 1e-9 relative tolerance (see `tests/indicators/reference.test.ts`).
- **Degenerate inputs:** division by zero never produces `NaN`/`Infinity`; neutral conventions are listed per study and in section 3.
- **Non-finite/missing bar fields:** bars with invalid fields produce `null` for that bar where the study depends on them; negative or non-finite volume is treated as invalid for volume studies.

| id | Category | Pane | Inputs (defaults) | Plots (ids) | Warmup (defaults) |
|---|---|---|---|---|---|
| `sma` | Moving Averages | overlay | `period` 20 | `sma` line | 19 |
| `ema` | Moving Averages | overlay | `period` 20 | `ema` line | 19 |
| `wma` | Moving Averages | overlay | `period` 20 | `wma` line | 19 |
| `hma` | Moving Averages | overlay | `period` 20 | `hma` line | 22 (19 + WMA(4) lag) |
| `vwma` | Moving Averages | overlay | `period` 20 | `vwma` line | 19 |
| `vwap` | Moving Averages | overlay | — | `vwap` line | 0 (null while cumulative volume is 0) |
| `session-vwap` | Moving Averages | overlay | — | `session-vwap` line | 0 (resets each UTC day) |
| `bollinger` | Volatility | overlay | `period` 20, `stdDev` 2 | `bollinger-basis` line, `bollinger-band` band | 19 |
| `keltner` | Volatility | overlay | `period` 20, `multiplier` 2, `atrPeriod` 10 | `keltner-basis` line, `keltner-band` band | 19 (EMA) |
| `donchian` | Volatility | overlay | `period` 20 | `donchian-band` band, `donchian-middle` line | 19 |
| `supertrend` | Volatility | overlay | `atrPeriod` 10, `multiplier` 3 | `supertrend-up` line, `supertrend-down` line | 9 |
| `ichimoku` | Trend | overlay | `conversionPeriod` 9, `basePeriod` 26, `spanBPeriod` 52, `displacement` 26 | `ichimoku-conversion` line, `ichimoku-base` line, `ichimoku-cloud` band | conversion 8, base 25, cloud Span A (upper) 51, Span B (lower) 77 |
| `rsi` | Momentum | pane | `period` 14 | `rsi` line | 14 |
| `macd` | Momentum | pane | `fast` 12, `slow` 26, `signal` 9 | `macd` line, `macd-signal` line, `macd-histogram` histogram | macd 25, signal 33, histogram 33 |
| `stochastic` | Momentum | pane | `kPeriod` 14, `dPeriod` 3 | `stochastic-k` line, `stochastic-d` line | k 13, d 15 |
| `stoch-rsi` | Momentum | pane | `rsiPeriod` 14, `stochPeriod` 14, `kSmooth` 3, `dSmooth` 3 | `stoch-rsi-k` line, `stoch-rsi-d` line | k 29, d 31 |
| `cci` | Momentum | pane | `period` 20 | `cci` line | 19 |
| `williams-r` | Momentum | pane | `period` 14 | `williams-r` line | 13 |
| `roc` | Momentum | pane | `period` 9 | `roc` line | 9 |
| `adx` | Trend | pane | `diLength` 14, `adxSmoothing` 14 | `adx` line, `adx-plus-di` line, `adx-minus-di` line | DI 14, ADX 27 |
| `atr` | Volatility | pane | `period` 14 | `atr` line | 13 |
| `obv` | Volume | pane | — | `obv` line | 0 |
| `mfi` | Volume | pane | `period` 14 | `mfi` line | 14 |
| `volume` | Volume | pane | — | `volume-up` histogram, `volume-down` histogram | 0 |

Overlay studies draw on the price pane; `pane` studies get their own stacked, independently scaled oscillator lane (see section 8).

## 3. Formulas, outputs and edge cases

### Moving averages

- **SMA(n)** — `mean(close[t-n+1..t])`.
- **EMA(n)** — SMA-seeded exponential average (alpha = 2/(n+1)); `ema` plots the line only.
- **WMA(n)** — `sum(close[t-n+k] * (k+1) for k = 0..n-1) / (n*(n+1)/2)`; newest bar has weight `n`.
- **HMA(n)** — `WMA(2 * WMA(n/2) - WMA(n), round(sqrt(n)))` with `n/2 = max(1, floor(n/2))` and `round(sqrt(n)) = max(1, round(sqrt(n)))` (Hull's original definition). `n = 1` returns the source unchanged.
- **VWMA(n)** — `sum(close * volume, n) / sum(volume, n)`; `null` when the window volume sum is zero or any bar in the window has invalid volume/close.
- **VWAP** — cumulative `sum(TP * volume) / sum(volume)` from the first bar; `null` while cumulative volume is zero or on bars with invalid fields (those bars do not update the accumulators).
- **Session VWAP** — identical to VWAP but accumulators reset whenever the UTC date of `bar.time` (`floor(time / 86_400_000)`) changes. Bars with invalid fields do not update the accumulators but still trigger the day reset when their time crosses midnight.

### Volatility

- **Bollinger Bands(period, stdDev)** — `basis = SMA(close, period)`; `sd = population standard deviation` over the same window (`sqrt(sum((x - mean)^2) / n)`); `band.values = basis + stdDev*sd` (upper), `band.values2 = basis - stdDev*sd` (lower).
- **Keltner Channels(period, multiplier, atrPeriod)** — `basis = EMA(close, period)`; `atr = RMA(TR, atrPeriod)`; upper/lower = `basis +/- multiplier * atr`; band is `null` until both EMA and ATR exist. A zero ATR (flat bars) collapses the band to the basis.
- **Donchian Channels(period)** — `upper = max(high, period)`, `lower = min(low, period)` including the current bar, `middle = (upper + lower)/2`; emitted as a band plus a middle line.
- **SuperTrend(atrPeriod, multiplier)**:
  - For each bar with a defined ATR: `basicUpper = hl2 + multiplier*ATR`, `basicLower = hl2 - multiplier*ATR`.
  - First valid bar: `finalUpper = basicUpper`, `finalLower = basicLower`, initial trend is up when `close >= hl2` else down.
  - Later bars: `finalUpper = (basicUpper < prevFinalUpper || prevClose > prevFinalUpper) ? basicUpper : finalUpper`; `finalLower = (basicLower > prevFinalLower || prevClose < prevFinalLower) ? basicLower : finalLower`.
  - Trend flips down when `close < finalLower` (while up) and up when `close > finalUpper` (while down).
  - The active line is `finalLower` while up (`supertrend-up`) and `finalUpper` while down (`supertrend-down`); the inactive plot is `null` so a bar never shows both directions.

### Trend

- **Ichimoku Cloud(conversionPeriod, basePeriod, spanBPeriod, displacement)** — Conversion (`tenkan`) = midpoint of the conversion window's highest high and lowest low; Base (`kijun`) = midpoint of the base window; Leading Span A = `(conversion + base)/2` shifted forward by `displacement` bars; Leading Span B = midpoint of the span B window shifted forward by `displacement` bars. The cloud band plots Span A (upper-ish `values`) against Span B (`values2`).
  - *No lookahead:* the Lagging Span (Chikou, close shifted back by displacement) is intentionally **not** plotted because it would require future closes at bar `t`; forward-displaced spans at bar `t` depend only on bars up to `t - displacement`. No cloud values are projected beyond the last bar.
  - *Warmup with defaults:* conversion first defined at index 8, base at 25, Span A (`cloud.values`, upper) at 25 + 26 = 51 and Span B (`cloud.values2`, lower) at 51 + 26 = 77; each band side is `null` independently until its own first bar.
- **ADX / DMI(diLength, adxSmoothing)** — Wilder's directional system:
  - For bars `i >= 1`: `TR_i` as above; `+DM_i = upMove > downMove && upMove > 0 ? upMove : 0` with `upMove = high_i - high_{i-1}`; `-DM_i = downMove > upMove && downMove > 0 ? downMove : 0` with `downMove = low_{i-1} - low_i`. Bar 0 is excluded (all three series start null at index 0).
  - `+DI = 100 * RMA(+DM, diLength) / RMA(TR, diLength)`, `-DI = 100 * RMA(-DM, diLength) / RMA(TR, diLength)`; when smoothed TR is 0 both DIs are 0.
  - `DX = 100 * |+DI - -DI| / (+DI + -DI)` (0 when both DIs are 0); `ADX = RMA(DX, adxSmoothing)`.
  - Outputs: `adx`, `adx-plus-di`, `adx-minus-di`.

### Momentum

- **RSI(period)** — Wilder's RSI: deltas over closes, gains/losses smoothed with RMA(period); `RSI = 100 - 100 / (1 + avgGain/avgLoss)`; if average loss is 0 the RSI is 100 (or 50 when both averages are 0).
- **MACD(fast, slow, signal)** — `macd = EMA(close, fast) - EMA(close, slow)` (null until both EMAs exist); `signal = EMA(macd, signal)` (seeded from the first `signal` non-null MACD values); `histogram = macd - signal`.
- **Stochastic Oscillator(kPeriod, dPeriod)** — `rawK = (close - lowestLow(k)) / (highestHigh(k) - lowestLow(k)) * 100`; a flat window (high == low) yields 50 (neutral); `%K = rawK`, `%D = SMA(rawK, dPeriod)`. (This is the raw/fast %K plus slow %D; it is not additionally smoothed, so the plugin's existing output stays stable.)
- **Stochastic RSI(rsiPeriod, stochPeriod, kSmooth, dSmooth)** — Wilder RSI(rsiPeriod), then `raw = (RSI - lowest(RSI, stochPeriod)) / (highest(RSI, stochPeriod) - lowest(RSI, stochPeriod)) * 100` (flat RSI window -> 50); `%K = SMA(raw, kSmooth)`, `%D = SMA(%K, dSmooth)`. With defaults RSI(rsiPeriod 14) is first defined at index 14, the 14-bar RSI extrema at index 14 + 14 - 1 = 27, %K at 29 and %D at 31.
- **CCI(period)** — `TP = (high + low + close)/3`; `SMA = SMA(TP, period)`; `meanDeviation = mean(|TP_j - SMA|)` over the window; `CCI = (TP - SMA) / (0.015 * meanDeviation)`, or 0 when meanDeviation is 0 (flat typical prices).
- **Williams %R(period)** — `(highestHigh(period) - close) / (highestHigh(period) - lowestLow(period)) * -100`; flat window yields -50 (neutral midpoint).
- **Rate of Change(period)** — `(close_t - close_{t-period}) / close_{t-period} * 100`; `null` when `close_{t-period}` is 0 (no Infinity).

### Volume

- **Volume** — up (close >= open) and down (close < open) volume histograms; bars with invalid fields are null in both.
- **OBV** — `OBV_0 = 0`; each later bar adds volume when close rises, subtracts when it falls and is unchanged when equal. Bars with invalid close/volume are null and leave the accumulator unchanged.
- **MFI(period)** — typical-price money flow `TP * volume`. A bar's flow is positive when `TP_t > TP_{t-1}`, negative when lower, and contributes to neither when equal. `MFI = 100 * posSum / (posSum + negSum)` over `period` flows; when both sums are 0 the result is 50 (neutral). Warmup is `period` bars (flows start at bar 1). Zero volume produces zero flows, so MFI stays at 50.

## 4. Reference verification and sources

Independent naive implementations (direct formulas, full recomputation, no imports from `src/indicators`) live in `tests/indicators/reference-impl.ts`; `tests/indicators/reference.test.ts` checks every built-in's plots against them:

- All 24 built-ins with default inputs on a deterministic 160-bar synthetic OHLCV series (including zero-volume bars and day boundaries) within 1e-8 relative tolerance (1e-10 absolute floor).
- Non-default input sets for every parameterised built-in (e.g. WMA/HMA/Bollinger/Keltner/Donchian/SuperTrend/Ichimoku/RSI/MACD/Stochastic/Stoch RSI/CCI/Williams %R/ROC/ADX/ATR/MFI with shortened lengths).
- Known vectors:
  - WMA(3) on closes 1..6: 14/6, 20/6, 26/6, 32/6.
  - HMA(4) on a linear series has zero lag (HMA[i] = close[i] for i >= 4); analytic stage values checked.
  - Bollinger Bands(8, 1) on `[2,4,4,4,5,5,7,9]`: basis 5, population standard deviation 2, upper 7, lower 3.
  - Wilder RSI(14) on the widely used StockCharts example closes (`44.34, 44.09, 44.15, 43.61, ...`): exact value at bar 14 = `100 - 100 / (1 + 3.34/1.40) = 70.46413502109705` (published tables that show ~70.53 round intermediate averages).
  - CCI(3) on typical prices 1, 2, 3 = 100.
  - Williams %R(3) on highs 10/11/12, lows 8/9/10, close 11 = -25.
  - ROC(2) on closes 10, 12, 15, 9 = 50%, -25%.
  - OBV on closes `[10,10,11,9,9]` and volumes `[100,200,300,400,500]` = `[0,0,300,-100,-100]`.
  - MFI(2) on typical prices 10, 11, 10, 12 with volumes 100, 200, 300, 400 = 42.3077%, 61.5385%.
  - Donchian(3) channel/middle values; Session VWAP reset across a UTC midnight versus cumulative VWAP.
  - SuperTrend crash/recovery flip behaviour; ADX/DMI flat = 0, steady uptrend +DI > -DI with ADX > 25, steady downtrend -DI > +DI; first ADX value exactly at index diLength + adxSmoothing - 1.
- Edge cases: empty/single-bar inputs, flat constant bars (finite neutral values), zero volume (VWAP/Session VWAP/VWMA null, MFI 50, OBV 0), insufficient warmup, zero previous close for ROC, negative/NaN volumes, plot `lineWidth` range 1..6.
- No-lookahead and incremental-equals-batch: prefix computations (lengths 1, 5, 20, 60, 110) and future-mutated series (bars 100+ changed) match the full series for bars < prefix within 1e-9 relative tolerance for every built-in, plus each built-in's test in `tests/indicators/builtins.test.ts`.

Reference definitions were implemented from public mathematical descriptions: J. Welles Wilder Jr., *New Concepts in Technical Trading Systems* (1978) for RSI, ATR, RMA/ADX/DMI; Gerald Appel for MACD; John Bollinger for Bollinger Bands; Chester Keltner / Linda Bradford Raschke for Keltner Channels; Richard Donchian for Donchian Channels; Alan Hull for the Hull Moving Average; Goichi Hosoda for Ichimoku Kinko Hyo; George Lane for Stochastic; Donald Lambert for CCI; Larry Williams for %R; Tushar Chande for ROC; Gene Quong & Avrum Soudack for MFI; StockCharts ChartSchool formula descriptions for the documented conventions. No TradingView source, assets or branding are used.

## 5. Indicator picker and preferences

The picker lives in `openIndicatorManagerDialog` (`src/ui/indicator-dialog.ts`), mounted by `openIndicatorDialog` (`src/ui/dialogs.ts`). Its model (categories, search, favorites, persistence) is pure and unit-tested in `src/indicators/picker.ts`.

- **Tabs:** `Indicators` (picker), `Active` (studies on the current pane with show/hide, edit settings, script edit/recompile/delete and remove actions), `Script editor` (name, language, source, Compile & add).
- **Search:** the `Filter indicators…` box (`role="searchbox"`) matches every whitespace-separated token (case-insensitive) against plugin id, name, category and description. Search results are grouped by category with favorites ranked first and then by usage/name; unmatched queries show `No indicators match "<query>"`.
- **Categories:** `Moving Averages`, `Volatility`, `Momentum`, `Trend`, `Volume`; scripts always group under `Custom / Scripts`; unknown plugin categories fall before `Custom / Scripts`.
- **Favorites and recents:** with an empty query, groups appear in order `Favorites`, `Recent` (excluding favorites), then categories (remaining plugins sorted by usage count descending, then name). Adding a study records usage (`usage[id] += 1`) and moves it to the front of `recent` (max 8). Each picker row has a star button (`aria-pressed`, ★/☆) that toggles the favorite.
- **Overlay/pane badges:** every option row and Active row shows an `Overlay` or `Pane` badge from plugin metadata (`src/indicators/panes.ts` routes `Pane` studies to stacked oscillator lanes).
- **Keyboard and accessibility:** the search box is `role="searchbox"` with `aria-controls` pointing at the picker `role="list"`; category titles are `role="heading"` (`aria-level="3"`) and each `role="listitem"` row uses the distinct `ochart-picker-row` class (never the Active tab's `ochart-object-row`) and contains two sibling buttons: the select button and the favourite star. The active row carries `is-active` and its select button `aria-current="true"`; ArrowDown/ArrowUp wrap, Home/End jump, Enter opens the active option's settings editor (focus moves to the first input) and Escape closes the dialog from anywhere inside it. Star buttons announce "Add/Remove <name> to/from favorites" with `aria-pressed`.
- **Loading gate:** rows are only built after `IndicatorPreferencesStore.load()` settles (a brief "Loading indicators…" placeholder is shown first), so an asynchronous preference read can never replace a row under the pointer or drop a star click; after toggling a favourite the active row/focus is preserved.
- **Preferences persistence:** `IndicatorPreferencesStore` stores `indicator-prefs.json` in the workspace directory through `window.ochart.readWorkspaceFile/writeWorkspaceFile`:

```json
{ "version": 1, "favorites": ["keltner"], "recent": ["wma", "keltner"], "usage": { "wma": 1, "keltner": 2 } }
```

Missing files start from defaults; corrupt JSON, non-object roots, wrong field types, duplicate/over-long entries and negative usage counts are ignored defensively and fall back to defaults (the next toggle rewrites a clean file). Write failures are swallowed so the dialog keeps working in memory; preferences survive restarts because a new store reads the workspace file on load.

- **Settings editor:** `createIndicatorSettingsEditor` renders every declared input (number, integer, boolean, string, colour) and every declared style for built-ins and user scripts. Colour styles show a colour picker plus text field; width styles (`kind: 'width'`) show a number input constrained to whole numbers 1..6. Save validates every field and emits `computeInputs` + normalized `IndicatorStyles`; Reset restores declared defaults; Cancel discards. `openIndicatorSettingsDialog` wraps the same editor for editing an existing Active study.

## 6. TypeScript / JavaScript scripts (QuickJS WASM)

Engine: `quickjs-emscripten` 0.32.0 (`getQuickJS()` / `getQuickJSSync()`, which load the shared QuickJS WASM module; this version does not export a function named `getQuickJSWASMModule`). Entry: `src/indicators/quickjs-worker.ts`; testable core: `executeScript`, `executeScriptSync`, `compileScript`, `createScriptExecutor` in `src/indicators/quickjs-core.ts`.

### Plugin API

Declare metadata once at top level using a literal object. The `defineStudy` argument expression is evaluated in a separate, bounded QuickJS runtime (500 ms CPU / 4 MiB memory / 4,096-character metadata limit, interrupt handler, no `eval`/`Function`/constructor-chain escape) so loops or oversized expressions cannot hang registration:

```js
defineStudy({
  name: 'My EMA',
  pane: 'overlay', // or 'pane'
  inputs: [{ key: 'period', label: 'Length', type: 'integer', default: 20, min: 1, max: 500 }],
  styles: [{ key: 'line', label: 'Line color', default: '#26a69a' }],
});
```

Input `type` is one of `number`, `integer`, `boolean`, `string`, `color`. Globals available inside the script:

| Name | Shape |
|---|---|
| `bars` | frozen array of frozen `{ time, open, high, low, close, volume, forming }` |
| `inputs` | frozen object of resolved input values |
| `styles` | frozen object of resolved style strings |
| `plot(name, values, style?)` | host callback; `style` is a colour string or `{ color, kind, lineWidth, values2 }`; at most 16 plots |
| `input(key, defaultValue?)` | returns `inputs[key]` or `defaultValue` |
| `defineStudy(...)` | metadata declaration (no-op at execution) |

TypeScript support (`stripTypeScript` in `src/indicators/ts-strip.ts`) erases `interface` / `type` declarations, variable/parameter/return annotations, `<T>` generic parameter lists, `as Type` casts and `! ` non-null assertions, preserving line numbers. Unsupported: `class`, `enum`, `namespace`, `declare`, `abstract`, decorators, `import`, `export`.

Limits: 64,000 source characters, default 1,000 ms CPU (max 5,000 ms) enforced by QuickJS interrupt handler (50M ticks cap), default 32 MiB memory (max 128 MiB), at most 16 plots, values length <= `bars.length`. `SANDBOX_BOOTSTRAP` deletes `eval`, `Function` and `constructor` properties on built-in globals/prototypes to block the `({}).constructor.constructor` escape chain.

## 7. Pine Script v5 documented subset (original transpiler)

`src/indicators/pine/transpiler.ts` is an original implementation of a documented subset. It does **not** use TradingView source, Pine stdlib or branding. `transpilePine(source)` returns `{ ok: true, code, module }` or `{ ok: false, error: { message, line, unsupported } }`; `createPineRuntime()` implements `ScriptRuntime` and executes the emitted JavaScript in the same QuickJS sandbox.

### Supported syntax

- First non-empty line must be `//@version=5`. Exactly one `indicator(title, shorttitle?, overlay?)` declaration (`timeframe` unsupported). `overlay=true` routes to the price pane, otherwise the study gets an oscillator pane.
- Inputs: `input.int`, `input.float`, `input.bool`, `input.string`, `input.color`, `input.source` with positional or named `defval`, `title`, `minval`, `maxval`. `input.color` defaults are normalised to hex (the `color.*` palette below).
- Built-in series: `open`, `high`, `low`, `close`, `volume`, `hl2`, `hlc3`, `ohlc4`, `bar_index`, `na`, `true`, `false`; history reference `[n]` for non-negative `n`.
- Assignment `=` (declare), `:=` (reassign declared series), tuple `[macd, signal, histogram] = ta.macd(...)`.
- Operators: `+ - * / % == != > >= < <= and or not`, ternary `? :` (null-propagating arithmetic and comparisons).
- Functions: `ta.sma`, `ta.ema`, `ta.rsi` (Wilder), `ta.macd`, `ta.highest`, `ta.lowest`, `ta.tr`, `ta.crossover`; `math.max`, `min`, `abs`, `sqrt`, `pow`, `round`, `floor`, `ceil`, `log`, `exp`, `sign`, `avg`; `color.*` constants (red `#ef5350`, green `#26a69a`, blue `#42a5f5`, orange `#ff9800`, yellow `#ffeb3b`, purple `#ab47bc`, white `#ffffff`, gray `#9e9e9e`, aqua `#00bcd4`, teal `#009688`, lime `#cddc39`, navy `#1e3a5f`, maroon `#8b0000`, black `#000000`, silver `#b0bec5`).
- Statements: `if` / `else if` / `else` and `for i = start to end [by step]` (indentation-based blocks); `plot(series, title?, color?, linewidth?)`, `plotshape(series, title?, color?, style?, location?)`, `hline(price, title?, color?)`, `bgcolor(condition, title?)`. `bgcolor` emits a `Background` line plot with `1` on true bars and `null` otherwise; `plotshape` emits a `dots` plot.
- `ta.*` first arguments must be series identifiers or another hoisted `ta.*` call; lengths must be numeric literals or scalar input variables.

### Editable plot styles

Every `plot`, `plotshape` and `hline` whose colour is a static literal or `color.*` constant gets a colour style descriptor in `module.styles` (`key = p0, p1, ...` matching plot order, `label = "<title> color"`, `default` = hex). The emitted code resolves `styles[<key>]` at runtime, so overriding `style.p0` (in the settings editor or through `compute`) changes that plot's colour. Plots coloured by a `input.color` variable keep using that input and have no separate style descriptor. The main-thread `createPineRuntime` and the worker channel (`handleIndicatorWorkerMessage`) both resolve and pass `styles`.

### Unsupported (clear structured error)

Other `//@version=` values, `strategy()`, `library()`, `study()`, multiple `indicator()` declarations, `indicator.timeframe`, `security()`, `request.*`, `alert*`, `plot.style`, any `ta.*` or `math.*` function not listed above, unknown identifiers, negative/lookahead offsets, multiline expressions, `switch`, `while`, user-defined functions, `import`/`export`, type annotations. Every error includes `{ message, line, unsupported }`.

## 8. Python scripts (Pyodide WASM)

Entry: `src/indicators/python-worker.ts`; static guard: `src/indicators/python-guard.ts`.

### Plugin API

```python
STUDY = {
    'name': 'Python EMA',
    'pane': 'overlay',  # or 'pane'
    'inputs': [{'key': 'period', 'label': 'Length', 'type': 'integer', 'default': 3, 'min': 1, 'max': 100}],
    'styles': [{'key': 'line', 'label': 'Line color', 'default': '#26a69a'}],
}

def compute(bars, inputs):
    alpha = 2.0 / (int(inputs['period']) + 1)
    prev = None
    values = []
    for bar in bars:
        prev = bar['close'] if prev is None else alpha * bar['close'] + (1 - alpha) * prev
        values.append(prev)
    ochart_plot('Python EMA', values, {'color': styles['line'], 'kind': 'line'})
```

`bars` is a Python `list[dict]`, `inputs`/`styles` are `dict`s, and `ochart_plot(name, values, style=None)` is the single host callback (same `Plot` fields as JS, at most 16 plots). If `compute` is absent, top-level statements may call `ochart_plot` directly. Runtime error locations report the deepest `user.py` traceback frame, so an exception raised inside `compute` reports its real source line rather than the wrapper call site.

### Sandbox limits

Pyodide 314.0.8 (Python 3.14, MPL-2.0, kept as an unmodified separate package with its own notices) is loaded with `jsglobals: Object.create(null)` (no `js` bridge), an `fsInit` guard that unmounts anything other than MEMFS, and a Python bootstrap (`PYTHON_SANDBOX_BOOTSTRAP`) installing a `sys.meta_path` blocker and removing forbidden modules. Static validation rejects `import`/`from` of `js`, `pyodide`, `os`, `subprocess`, `socket`, `urllib`, `http`, `sys`, `ctypes`, `importlib`, `micropip`, `pathlib`, `shutil`, `ssl`, `ftplib`, `requests`, `tempfile`, `webbrowser`, plus `open`, `__import__`, `exec`, `eval`, `compile`, `breakpoint` and direct `js.*`/`pyodide.*` access before any Python runs. Runtime stubs replace `open`, `exec`, `breakpoint` (always raise `PermissionError`), `__import__` (guards every import root against the blocked list, including obfuscated builtins lookups), and `eval`/`compile` (allowed only when the calling frame belongs to Pyodide/stdlib under `/lib/python`, denied for user script frames); `sys.meta_path` also blocks forbidden modules and user `import sys`. CPU time is bounded (default 1,000 ms, max 5,000 ms) by a SIGINT interrupt buffer (`Uint8Array` backed by `SharedArrayBuffer`; host thread writes `2` into the byte, or terminates the worker). A same-thread timer cannot interrupt a tight Python loop, so the host must drive the shared byte or terminate the worker; `executePythonScript({ interruptBuffer })` accepts a host-owned buffer. Python scripts are evaluated synchronously (no top-level `await`; `asyncio` is blocked); source limit is 64,000 characters; 16 plots maximum.

## 9. Sandbox boundary (honest statement)

QuickJS and Pyodide are **WASM capability sandboxes, not hardened OS isolation**. The worker hosting them must run in a Chromium-sandboxed Electron renderer (`sandbox: true`, `contextIsolation: true`, `nodeIntegration: false`, `webSecurity: true`, `connect-src 'self' ochart:` scoped to `ochart://renderer/` (bundled WASM assets only; `file://` and external hosts blocked), with `worker-src 'self'`. No `require`, `process`, `fetch`, `WebSocket`, `fs` or DOM globals are provided to scripts, and QuickJS prototype constructor chains are removed; the host passes only pure bar/input/style data and receives validated plot arrays. Adversarial scripts should still be considered a CPU/memory risk within the configured limits, and the host should terminate the worker if it exceeds them. Pyodide does not load third-party wheels or packages from the network; only the bundled standard library is available. User scripts cannot read or write workspace files; persistence goes exclusively through the registry (`registerScript`, `persistScript`, `deleteScript`, `restoreScripts` writing `scripts/<id>.<ext>` and `scripts/index.json`).

## 10. Running-app shell integration (Phase 2E)

`src/renderer/index.ts` calls `bootstrapIndicatorService()`, which probes the bundled Web Worker before selecting worker-backed QuickJS/Pyodide runtimes (main-thread sandbox fallback on failure) and awaits `restoreScripts()` so saved study plugin IDs resolve before the shell loads a workspace.

The shell (`src/ui/shell.ts`) wires the plugin contract as follows:

- **Descriptor-driven settings:** `openIndicatorDialog` (`src/ui/dialogs.ts`, delegating to `openIndicatorManagerDialog` in `src/ui/indicator-dialog.ts`) renders `createIndicatorSettingsEditor` for the selected plugin using its declared `inputs` and `styles`; `openIndicatorSettingsDialog` edits existing studies from the Active tab. `resolveIndicatorConfiguration` / `normalizeIndicatorStyles` / `styleInputsFromStyles` produce validated `inputs`, `styles` and `style.<key>` compute inputs (including the `lineWidth` width style), so every declared input and plot style reaches the executor (no hardcoded `{period, source, color}` payload).
- **Error surfacing:** `applyStudies` calls `computeResult` when available and renders `result.error` or thrown `ScriptComputeError` through `formatScriptError(toScriptError(...))` in a visible `.ochart-form-error` alert; a failing study no longer silently drops its plots or corrupts other studies.
- **Separate oscillator panes:** `computeStudyPanes` and `studyPaneRects` assign `pane: 'overlay'` plots to the price rect and `pane: 'pane'` studies to stacked normalized lanes with independent low/high scaling and axis labels; scripts participate through their declared `pane` metadata (JS/TS `defineStudy({ pane })`, Pine `overlay=`, Python `STUDY['pane']`). `ChartControllerImpl.setStudyPanes` propagates the layout to both the renderer and crosshair/drawing coordinate mapping.
- **Script lifecycle:** the Active tab exposes Edit settings, Edit source code, Recompile script and Delete script for user studies. `getScriptSource`, `registerScript`, `persistScript` and `deleteScript` keep `scripts/<id>.<ext>` and `scripts/index.json` in sync with loaded studies; recompilation replaces the study atomically.

# OChart Design Tokens

> **Status:** M0 draft (2026-12-25, issue #7). Normative for the `ochart-ui` theme module (M3, issue #22), the engine/UI golden snapshots and the M8 accessibility pass (issue #27). Values are sRGB hex; `#RRGGBBAA` uses straight (non-premultiplied) alpha, matching `ochart-render::color::Color` and `ochart-gfx` RGBA.
>
> The first implementable target is the plan's M3 item: "style/theme tokens (dark/light, high contrast), DPI scaling, damage-aware repaint". Dark is the default theme.

## 1. How tokens are consumed

- **One theme object.** `ochart_ui::theme::Theme` holds `Color` values grouped as `surfaces`, `borders`, `text`, `accent`, `focus`, `status`, `chart`, `feed`, `series`. Four built-in themes: `Theme::dark()`, `Theme::light()`, `Theme::high_contrast_dark()`, `Theme::high_contrast_light()`. Stored id: `appearance.theme = "dark" | "light" | "hc_dark" | "hc_light"` (default `"dark"`).
- **Doc name to Rust name.** `color.chart.up` is `theme.chart.up`; `color.feed.live.subtle` is `theme.feed.live_subtle`. Hex values below are the single source of truth; the `Theme` constants mirror them exactly.
- **DIP, not raw pixels.** Color tokens are resolution independent. Size tokens are logical DIPs at 100% DPI: layout multiplies them by the window's `dpi_scale` and snaps results to the physical pixel grid. Font sizes use physical px (`size_px = dip * dpi_scale * text_scale`) per the `ochart-text` contract.
- **High-contrast override.** When `appearance.use_system_high_contrast` is on (default) and Windows reports a high-contrast / contrast theme, the matching built-in HC theme replaces the selected dark/light theme. Both HC themes are first-class, self-contained palettes; they are not tinted versions of dark/light.
- **Enforcement.** Contrast claims in [accessibility.md](accessibility.md) are computed from these values. M3 adds a unit test in `ochart-ui` that evaluates the token table and fails on any regression below the recorded ratios.

## 2. Color tokens - Dark and Light

### 2.1 Surfaces, borders, text, accent, focus, status

| Token | Dark | Light | Use |
|---|---|---|---|
| `color.bg.canvas` | `#0D1117` | `#F2F5F8` | Window background behind panels and chart backdrop |
| `color.bg.panel` | `#131920` | `#FFFFFF` | Top bar, watchlist, tool rail, status strip, dialog body |
| `color.bg.raised` | `#1A222C` | `#FFFFFF` | Menus, popovers, palette, tooltips, toasts and other raised surfaces above panels; dialog bodies use `color.bg.panel` |
| `color.bg.input` | `#0F141B` | `#FFFFFF` | Text/numeric inputs, select fields |
| `color.bg.hover` | `#1F2935` | `#EDF2F7` | Hovered rows, buttons, menu items |
| `color.bg.active` | `#283545` | `#E1E8F0` | Pressed buttons, active tool button, on-state toggle track |
| `color.bg.selected` | `#123C49` | `#D3EDF3` | Selected list/tree/palette row, active tab; always paired with a 2px `color.accent.default` bar or underline |
| `color.bg.scrim` | `#05070A9E` | `#0B152066` | Modal scrim over the app (62% / 40%) |
| `color.border.subtle` | `#222C38` | `#E1E7EE` | Row separators, inner hairlines, pane borders |
| `color.border.default` | `#2E3A49` | `#C3CEDA` | Panel/toolbar dividers, raised-surface outline, splitter line |
| `color.border.strong` | `#647A93` | `#768899` | Control boundaries (inputs, selects, checkboxes, radio, toggle), tooltip outline, splitter grip. >= 3:1 against the control surfaces `bg.panel`, `bg.canvas`, `bg.raised` and `bg.hover`; not used as a boundary on `bg.selected` or `bg.active` fills |
| `color.text.primary` | `#E8EEF5` | `#101923` | Default text, values, headings |
| `color.text.secondary` | `#A9B6C6` | `#435267` | Labels, legend names, secondary table columns |
| `color.text.muted` | `#95A4B7` | `#58697D` | Units, timestamps, placeholder text, keyboard hints, helper copy |
| `color.text.disabled` | `#5E6E82` | `#93A1B1` | Disabled labels/icons (exempt from contrast; never the only carrier of information) |
| `color.text.on-accent` | `#04202A` | `#FFFFFF` | Text and icons on `color.accent.default/hover/active` primary fills |
| `color.accent.default` | `#2BB3C7` | `#0D7B8F` | Primary button fill, active indicator bar, toggle-on track, selection bar |
| `color.accent.hover` | `#45C4D6` | `#0A6878` | Primary button hover |
| `color.accent.active` | `#1E9FB2` | `#085866` | Primary button pressed |
| `color.accent.text` | `#5ED0E0` | `#0B6C7E` | Links, accent-colored labels/icons and fuzzy-match highlights on surfaces |
| `color.accent.subtle` | `#12363F` | `#DDF2F6` | Accent-tinted info banner background, active tool background |
| `color.focus.inner` | `#FFFFFF` | `#0B1520` | Inner 2px ring (drawn outside the widget bounds) |
| `color.focus.ring` | `#39B8FF` | `#0D7B8F` | Outer 2px ring; see section 2.3 for the dual-ring rule |
| `color.status.danger` | `#FF6B72` | `#C22633` | Error text/icons, destructive hover fill, invalid field border |
| `color.status.warning` | `#F2B544` | `#9A6200` | Warnings, validation cautions, alert price lines |
| `color.status.success` | `#2FBF8F` | `#0B7C57` | Success text/icons |
| `color.status.info` | `#5EB0FF` | `#0B62B8` | Informational text/icons |

Status banners (inline errors, recovery notices, validation) use `color.bg.panel` + 14% alpha of the status color as fill, a 3px left bar in the status color, `color.text.primary` body text and a status-colored icon; the icon and text carry the meaning.

### 2.2 Chart and series tokens

| Token | Dark | Light | Use |
|---|---|---|---|
| `color.chart.background` | `#0D1117` | `#FFFFFF` | Plot area fill |
| `color.chart.grid.major` | `#2C3B4C` | `#C6D0DB` | Major grid lines (1px) |
| `color.chart.grid.minor` | `#1B2532` | `#E6EBF1` | Minor grid lines (1px); off in HC themes |
| `color.chart.axis.line` | `#2E3A49` | `#C3CEDA` | Axis rules and pane borders |
| `color.chart.axis.text` | `#95A4B6` | `#48586B` | Price and time axis labels |
| `color.chart.crosshair` | `#8FA0B3` | `#5F6F82` | Crosshair lines (1px, dashed 4-3) |
| `color.chart.crosshair.label.bg` | `#E8EEF5` | `#101923` | Axis tags and tooltips for crosshair/cursor readout |
| `color.chart.crosshair.label.text` | `#0D1117` | `#FFFFFF` | Text on the above |
| `color.chart.up` | `#2FBF8F` | `#0B7C57` | Up candle border/wick, up volume, up last-price line and tag fill |
| `color.chart.down` | `#F0616D` | `#C42B3A` | Down candle fill/border/wick, down volume, down last-price line and tag fill |
| `color.chart.neutral` | `#9AA7B8` | `#5A6A7E` | Doji (close == open), flat change, neutral last-price tag |
| `color.chart.up.label` | `#04202A` | `#FFFFFF` | Text/icon on a `color.chart.up` fill (last-price tag) |
| `color.chart.down.label` | `#230507` | `#FFFFFF` | Text/icon on a `color.chart.down` fill (last-price tag) |
| `color.chart.volume.up` | `#2FBF8F73` | `#0B7C5773` | Up volume columns (45% alpha) |
| `color.chart.volume.down` | `#F0616D73` | `#C42B3A73` | Down volume columns (45% alpha) |
| `color.chart.alert` | `#F2B544` | `#9A6200` | Alert price line (1px dashed) and alert tag fill |
| `color.chart.alert.label` | `#231800` | `#FFFFFF` | Text/icon on a `color.chart.alert` fill |
| `color.chart.drawing` | `#A9B6C6` | `#435267` | Default drawing and study line stroke |
| `color.chart.selection` | `#2BB3C7` | `#0D7B8F` | Selected drawing outline, resize handles, active tool preview |
| `color.chart.handle.fill` | `#0D1117` | `#FFFFFF` | Interior of 8x8 resize handles |
| `color.chart.measure.fill` | `#2BB3C72E` | `#0D7B8F2E` | Measure-tool rectangle fill (18% alpha) |
| `color.chart.up.alt` | `#4C9AFF` | `#0B5FC0` | Up color in color-blind-safe (blue/orange) mode; reuses `color.chart.up.label` |
| `color.chart.down.alt` | `#FF9F43` | `#B35200` | Down color in color-blind-safe (blue/orange) mode; reuses `color.chart.down.label` |

**Candlestick shape rule (all themes):** up candles are hollow (body fill = `color.chart.background`, 1px border + wick = up color); down candles are solid (body fill = wick = down color); doji draw a 1px horizontal tick in `color.chart.neutral`. Direction is therefore readable without color.

**Volume:** columns are drawn in the bottom 20% of the pane, aligned to candle bodies, in `volume.up` / `volume.down`; a volume column is solid and never carries direction alone.

**Study / overlay palette (in order, wrap after 8):**

| Slot | Dark | Light |
|---|---|---|
| `color.series.1` | `#4EA8FF` | `#1064C4` |
| `color.series.2` | `#F5A524` | `#9A5B00` |
| `color.series.3` | `#C792EA` | `#6B3FC4` |
| `color.series.4` | `#3FD0C9` | `#0A7C7A` |
| `color.series.5` | `#FF7EB6` | `#B0246E` |
| `color.series.6` | `#A6D15B` | `#4E7A0F` |
| `color.series.7` | `#FF8A4C` | `#B4400F` |
| `color.series.8` | `#9CA9FF` | `#3F4DB8` |

Indicator plot colors come from the study descriptor (`PlotSpec.default_color`) and default to the next free slot of this palette when the descriptor leaves a color unset.

### 2.3 Focus ring rule

Focus is a **dual ring drawn just outside the widget bounds**: 2px `color.focus.inner` followed by 2px `color.focus.ring` (4px total). The ring pixels sit over the surrounding surface, never over the control fill, so their contrast is measured against that surface (see the measured table in [accessibility.md](accessibility.md#3-contrast-targets-and-measured-values)). Layout reserves 4px (`space.xs`) of gutter in scroll containers and toolbars so the ring is never clipped. Selection (`color.bg.selected` + accent bar) and focus are independent and can appear together.

### 2.4 Feed state tokens

Each state has a foreground color (icon + 11px uppercase label), a tinted chip background, a dedicated vector glyph and a fixed text label. Chip = glyph + label; never color alone.

| Token | Dark | Light | Chip bg (Dark / Light) | Glyph (16px) | Label |
|---|---|---|---|---|---|
| `color.feed.live` / `.subtle` | `#2FBF8F` | `#0A7452` | `#173432` / `#E2EEEA` | filled dot with ring | `LIVE` |
| `color.feed.reconnecting` / `.subtle` | `#F5C542` | `#7A5B00` | `#373525` / `#EFEBE0` | two chasing arrows | `RECONNECTING` |
| `color.feed.stale` / `.subtle` | `#F08A3C` | `#A34800` | `#362B24` / `#F4E9E0` | hourglass | `STALE` |
| `color.feed.delayed` / `.subtle` | `#C9A0FF` | `#6336B8` | `#302F44` / `#ECE7F6` | clock with trailing dots | `DELAYED` |
| `color.feed.offline` / `.subtle` | `#FF6B72` | `#BC1F2D` | `#39262D` / `#F7E4E6` | broken link (unplugged) | `OFFLINE` |
| `color.feed.replay` / `.subtle` | `#5EB0FF` | `#0A57A6` | `#1F3144` / `#E2EBF4` | play bar with step notch | `REPLAY` |

## 3. High-contrast themes

Built-in HC palettes. Rules: no gradients, shadows or blur, and no tinted feed chips (chips use `color.bg.panel` fill with a 1px border in the feed color); dialogs and raised surfaces get a 2px `color.border.strong` outline; minor grid lines are disabled (`grid.minor` set equal to `chart.background`); disabled controls remain exempt but stay >= 7:1 in these palettes; series lines and candlestick strokes render at 2px. Solid opaque fills stay for `color.accent.subtle` (checked toggles, info banners), and the only low-alpha fills kept in HC are `color.chart.volume.*` (50%) and `color.chart.measure.fill` (30%), which sit over the opaque chart background.

**HC focus ring is intentionally an outer-ring indicator.** In both HC palettes `color.focus.inner` equals the panel surface (black in HC Dark, white in HC Light). It acts as a 2px separator between a control's outline and the ring, so the visible focus indicator in HC is the 2px `color.focus.ring`: HC Dark `#00E5FF` (13.65:1 on black, 7.96:1 on `bg.selected`), HC Light `#B3001B` (7.16:1 on white, 5.49:1 on `bg.selected`). Geometry matches the standard dual ring (2px + 2px, drawn outside the widget bounds).

| Token | HC Dark | HC Light | Token | HC Dark | HC Light |
|---|---|---|---|---|---|
| `color.bg.canvas` | `#000000` | `#FFFFFF` | `color.text.primary` | `#FFFFFF` | `#000000` |
| `color.bg.panel` | `#000000` | `#FFFFFF` | `color.text.secondary` | `#F2F2F2` | `#1A1A1A` |
| `color.bg.raised` | `#000000` | `#FFFFFF` | `color.text.muted` | `#D6D6D6` | `#3D3D3D` |
| `color.bg.input` | `#000000` | `#FFFFFF` | `color.text.disabled` | `#A6A6A6` | `#595959` |
| `color.bg.hover` | `#1F1F1F` | `#EBEBEB` | `color.text.on-accent` | `#000000` | `#FFFFFF` |
| `color.bg.active` | `#333333` | `#D9D9D9` | `color.accent.default` | `#FFD400` | `#003D99` |
| `color.bg.selected` | `#003B46` | `#CCE5F5` | `color.accent.hover` | `#FFE066` | `#002E73` |
| `color.bg.scrim` | `#000000CC` | `#FFFFFFCC` | `color.accent.active` | `#E6BF00` | `#00265E` |
| `color.border.subtle` | `#8C8C8C` | `#6E6E6E` | `color.accent.text` | `#FFD400` | `#003D99` |
| `color.border.default` | `#FFFFFF` | `#000000` | `color.accent.subtle` | `#3D3300` | `#D9E8F9` |
| `color.border.strong` | `#FFFFFF` | `#000000` | `color.focus.inner` | `#000000` | `#FFFFFF` |
| `color.focus.ring` | `#00E5FF` | `#B3001B` | `color.status.danger` | `#FF8080` | `#A80016` |
| `color.status.warning` | `#FFD400` | `#7A4B00` | `color.status.success` | `#3DFFA8` | `#00623A` |
| `color.status.info` | `#66CCFF` | `#00427A` | `color.chart.background` | `#000000` | `#FFFFFF` |
| `color.chart.grid.major` | `#8C8C8C` | `#6E6E6E` | `color.chart.grid.minor` | `#000000` (off) | `#FFFFFF` (off) |
| `color.chart.axis.line` | `#FFFFFF` | `#000000` | `color.chart.axis.text` | `#FFFFFF` | `#000000` |
| `color.chart.crosshair` | `#FFFFFF` | `#000000` | `color.chart.crosshair.label.bg` | `#FFFFFF` | `#000000` |
| `color.chart.crosshair.label.text` | `#000000` | `#FFFFFF` | `color.chart.alert` | `#FFD400` | `#7A4B00` |
| `color.chart.alert.label` | `#000000` | `#FFFFFF` | `color.chart.up` | `#3DFFA8` | `#006B3C` |
| `color.chart.down` | `#FF7A7A` | `#B3001B` | `color.chart.neutral` | `#FFFFFF` | `#000000` |
| `color.chart.up.label` | `#032117` | `#FFFFFF` | `color.chart.down.label` | `#290505` | `#FFFFFF` |
| `color.chart.volume.up` | `#3DFFA880` | `#006B3C80` | `color.chart.volume.down` | `#FF7A7A80` | `#B3001B80` |
| `color.chart.drawing` | `#FFFFFF` | `#000000` | `color.chart.selection` | `#00E5FF` | `#B3001B` |
| `color.chart.handle.fill` | `#000000` | `#FFFFFF` | `color.chart.measure.fill` | `#00E5FF4D` | `#B3001B4D` |
| `color.chart.up.alt` | `#66CCFF` | `#00427A` | `color.chart.down.alt` | `#FFA24D` | `#8A3B00` |

**HC feed states** (chip bg = `color.bg.panel`, 1px border in the feed color): live `#3DFFA8` / `#00623A`; reconnecting `#FFD400` / `#6B4A00`; stale `#FFA24D` / `#8A3B00`; delayed `#D9B8FF` / `#4B2A8F`; offline `#FF8080` / `#A80016`; replay `#66CCFF` / `#00427A` (HC Dark / HC Light).

**HC series palette:** `#FFD400 #00E5FF #FF8AE2 #7DFF9B #FFA24D #9DB8FF #FF6B6B #FFFFFF` (HC Dark); `#003D99 #8A3B00 #6B1F8A #00623A #B3001B #00427A #5A4600 #3F3F3F` (HC Light).

**System contrast themes (best effort, M3/M8):** when a Windows contrast theme is active, the built-in HC themes above are the primary tested target. If the platform reports system colors, map `bg.canvas/panel` -> `COLOR_WINDOW`, `text.primary/secondary` -> `COLOR_WINDOWTEXT`, `accent.default` -> `COLOR_HIGHLIGHT`, `text.on-accent` -> `COLOR_HIGHLIGHTTEXT`, `text.disabled` -> `COLOR_GRAYTEXT`, `border.strong` -> `COLOR_WINDOWTEXT`, `focus.ring` -> `COLOR_HIGHLIGHT`; chart direction colors keep the HC Dark/Light values so candle semantics stay stable. This mapping is a documented M3/M8 gap until verified with Windows Accessibility Insights.

## 4. Typography

**Families (system fonts only; nothing bundled, no third-party font assets):**

| Token | Stack (primary, fallback) | Use |
|---|---|---|
| `font.ui` | `Segoe UI Variable Text`, `Segoe UI` | All UI text below 20px DIP |
| `font.display` | `Segoe UI Variable Display`, `Segoe UI` | Headings >= 20px DIP only |
| `font.numeric` | `font.ui` with tabular figures (`tnum`) | Prices, change %, axis labels, OHLC readouts, volume |
| `font.mono` | `Cascadia Mono`, `Consolas` | Diagnostics/log text, About build info, copyable identifiers |

DirectWrite applies fallback automatically if the Variable family is missing (Windows 10 uses Segoe UI). `font.numeric` is a shaping request (OpenType `tnum`); until `ochart-text-directwrite` enables features, render numeric columns right-aligned and size their widths from the widest formatted sample in the column so digits still line up.

**Type scale (DIP at 100% DPI / text scale 1.0):**

| Token | Size | Line height | Weight | Use |
|---|---|---|---|---|
| `type.caption` | 11 | 14 | 500 | Axis tick labels, badges, feed labels (uppercase, +0.04em tracking), palette section headers |
| `type.small` | 12 | 16 | 400 | Watchlist rows, status strip, tree rows, helper text, shortcut hints |
| `type.smallStrong` | 12 | 16 | 600 | Panel headers ("Watchlist"), pane title (`BTC/USDT`), selected row symbol, legend names |
| `type.body` | 13 | 18 | 400 | Default: buttons, inputs, menus, dialog body, palette rows |
| `type.bodyStrong` | 13 | 18 | 600 | Button labels, active tab, emphasis in dialogs, dialog default action |
| `type.titleSm` | 15 | 20 | 600 | Small-dialog titles, section headings inside dialogs, first-run card titles |
| `type.title` | 18 | 24 | 600 | Dialog titles (Settings, Import, Alert) |
| `type.heading` | 22 | 28 | 600 | First-run welcome heading, About product name |
| `type.mono` | 12 | 16 | 400 | Diagnostics, third-party notices text, log lines |

Weights: 400 regular, 500 medium, 600 semibold; 700 is reserved for the About product name if needed. Never ship text below 11 DIP.

**Numeric formatting:** prices use tabular figures, grouping separators and the instrument's tick precision; signed changes always include an explicit sign and a direction arrow (`+0.18% ▲`, `-0.42% ▼`); zero change shows `0.00% =` in `color.chart.neutral`. Time axis labels use the selected display timezone; stored data stays UTC.

**Text scale:** Windows text scaling (100-225%) multiplies font size and line height tokens. Control heights are minimums: `height = max(token, line_height + 2 * padding_y)`; rows, bars and dialogs reflow/wrap or ellipsize. Essential text is never clipped without a tooltip and UIA name.

## 5. Spacing, sizes, radii, strokes, icons

**Spacing scale (DIP, 2/4 base grid):**

| Token | Value | Typical use |
|---|---|---|
| `space.xxs` | 2 | Dense icon glyph padding, badge inner gap |
| `space.xs` | 4 | Inline gaps, focus gutter, rail button vertical padding |
| `space.sm` | 8 | Gap between buttons/controls, compact padding |
| `space.md` | 12 | Default horizontal button/input padding, list cell padding |
| `space.lg` | 16 | Panel padding, dialog horizontal padding, card padding |
| `space.xl` | 20 | Dialog body padding |
| `space.2xl` | 24 | Section gaps, empty-state gap |
| `space.3xl` | 32 | Large section gaps |
| `space.4xl` | 48 | First-run hero spacing |

**Shell, control and dialog sizes (DIP):**

| Token | Value | Notes |
|---|---|---|
| `size.topbar.height` | 40 | Also the window caption/drag bar (client-area chrome) |
| `size.topbar.captionButton` | 46 x 40 | Min / max-restore / close hit zones; close hover fill `color.status.danger`, glyph `#FFFFFF` |
| `size.topbar.button` | 28 high | Text buttons pad-x 8; icon buttons 28x28; gap 4; group gap 8 with 1px `border.default` divider |
| `size.replaybar.height` | 36 | Replay control bar under the top bar |
| `size.statusbar.height` | 24 | Status strip |
| `size.rail.width` | 44 | Right drawing/tool rail; buttons 32x32 (icon 20), gap 4, group gap 8 with 8px divider |
| `size.watchlist.width` | 248 (min 180, max 420) | Resizable by splitter; persisted per layout |
| `size.watchlist.header` | 32 | Title row (watchlist selector + add + overflow) |
| `size.watchlist.columnHeader` | 24 | Symbol / Last / Chg% sort headers |
| `size.row.default` | 28 | Watchlist rows, menu items, input height, default buttons |
| `size.row.tree` | 24 | Tree rows, compact sub-rows |
| `size.control.sm` | 24 | Pane-header icon buttons, compact icon buttons |
| `size.control.md` | 28 | Default buttons, inputs, selects, numeric fields |
| `size.control.lg` | 36 | Primary CTAs in empty states / first-run only |
| `size.button.minWidth` | 72 | Text buttons; icon buttons are square |
| `size.checkbox` | 16 | Checkbox/radio glyph; full row is the 28px hit target |
| `size.toggle` | 32 x 18 | Switch, 14px knob |
| `size.tab.height` | 32 | Tab strips; min tab width 80; settings nav rows 32 |
| `size.pane.header` | 28 | Pane title/legend/OHLC/readout row; pane menu button 24x24 |
| `size.pane.splitter` | 6 visual / 8 hit | Horizontal pane splitter; grip 24x4 centered |
| `size.pane.priceAxis.minWidth` | 56 | Grows to widest visible label + 2 x 6 padding, snapped to 4px |
| `size.pane.timeAxis` | 24 | Bottom-most pane only (shared time scale) |
| `size.pane.minPlotHeight` | 72 | Minimum plot height for a pane |
| `size.scrollbar` | 10 | Overlay scrollbar; 6px thumb centered, min thumb length 32; no reserved gutter |
| `size.dialog.sm` | 400 | About |
| `size.dialog.md` | 520 | Create/edit alert |
| `size.dialog.lg` | 680 | Generic/destructive confirms with long copy |
| `size.dialog.xl` | 760 | Settings (760x560 default), Import (760x600 default) |
| `size.dialog.maxHeight` | 85% of window height | Body scrolls; header and footer stay fixed |
| `size.dialog.paddingX` | 20 | Header 52 high, footer min 60 high (buttons right-aligned, primary last) |
| `size.palette.width` | 640 (min 480, max window - 48) | Top offset 12% of window height (48-120); max height 440 |
| `size.palette.inputRow` | 44 | Search input |
| `size.palette.row` | 36 | Result row; section header 28; footer 28 |
| `size.tooltip.maxWidth` | 280 | Padding 8 x 6 |
| `size.toast.width` | 360 | Bottom-right above status strip, 12 offset; max 3 stacked |
| `size.window.min` | 1024 x 640 | Logical minimum window size; layout reflows below 1360 (see wireframes) |

**Radii:** `radius.xs` 2 (badges, tags, scrollbar thumb, swatch), `radius.sm` 4 (buttons, inputs, selects, menu items, palette rows, rail buttons, row highlights), `radius.md` 6 (popovers, menus, palette panel, tooltips, toasts, cards), `radius.lg` 8 (dialogs), `radius.pill` 999 (chips, toggle switches, pills).

**Strokes:** `stroke.hairline` 1 (dividers, input borders, grid, axis rules); `stroke.emphasis` 2 (selection bar, tab underline, focus ring layers, toggle indicator, HC dialog outline); `stroke.series` 1.5 default (study lines, drawings; user-adjustable 1-4, 2 in HC; candles use 1px wick/border in normal themes, 2px in HC). Axis-aligned 1px strokes are snapped to physical-pixel centers after DPI scaling.

**Icons:** `icon.sm` 14 (inline with 11-12px text, chevrons, status strip glyphs), `icon.md` 16 (default: top bar, buttons, menus, pane header, dialog fields), `icon.lg` 20 (tool rail, large icon buttons), `icon.xl` 32 (empty states, first-run). Own vector icon set drawn on a 16px grid (20 = 1.25x, 32 = 2x); stroke 1.5 DIP at 14/16/20, 2.0 at 32; round caps and joins; color = current text/icon token. No icon font, no third-party icon assets. Every icon-only button has a tooltip and an accessible name; decorative icons are hidden from UIA.

## 6. Elevation

| Token | Use | v1 rendering |
|---|---|---|
| `elevation.0` | Panels, bars, rail, inline cards | Flat; separated by `border.subtle` / `border.default` |
| `elevation.1` | Menus, popovers, command palette, toasts, tooltips | 1px `border.default` outline (tooltips: `border.strong`). Optional blur shadow `shadow.1`: dark `rgba(0,0,0,0.40) 0 4 12`, light `rgba(16,25,35,0.14) 0 4 12` |
| `elevation.2` | Dialogs | 1px `border.default` outline over `color.bg.scrim`. Optional blur shadow `shadow.2`: dark `rgba(0,0,0,0.55) 0 12 32`, light `rgba(16,25,35,0.22) 0 12 32` |

The M1 display list has no blur primitive. v1 therefore ships **without blur shadows**: modals rely on the scrim, and menus/popovers/tooltips on their outline. Blur shadows are post-v1 unless the renderer adds a cheap analytic fallback. HC themes never draw shadows; dialogs are separated by the 2px `color.border.strong` outline (the HC scrim `#000000CC`/`#FFFFFFCC` is a backdrop, never the only separation).

## 7. Motion

| Token | Value | Use |
|---|---|---|
| `motion.instant` | 0 ms | Hover/press color changes, tab switches, chart pan/zoom/crosshair/data updates, list scrolling |
| `motion.fast` | 80 ms | Checkbox/radio check, toggle knob, tooltip fade, row tick flash (max 600 ms tint, optional) |
| `motion.normal` | 140 ms | Menu/popover/palette enter-exit: fade + 4px vertical offset; toast fade |
| `motion.slow` | 200 ms | Dialog enter-exit: fade + 98% -> 100% scale; watchlist/tool-rail collapse |
| `motion.emphasis` | 280 ms | Reserved (replay bar entrance, first-run); never used for chart data |
| `ease.standard` | `cubic-bezier(0.2, 0, 0, 1)` | Enter / expand |
| `ease.exit` | `cubic-bezier(0.4, 0, 1, 1)` | Exit / collapse |
| `ease.linear` | linear | Indeterminate progress/spinner only (1 revolution / 900 ms) |
| `motion.tooltip.delay` | 400 ms | Hover-intent delay before a tooltip appears; shows instantly on keyboard focus after 400 ms focus dwell |
| `motion.toast.dwell` | 5000 ms info/success; 8000 ms with Undo; errors with actions persist | Timer pauses while hovered or focused. Dwell is unchanged under reduced motion; only enter/exit become instant |
| `motion.maxFlashHz` | 3 | Nothing in the UI flashes faster than 3 times per second; no blinking carets outside text inputs |

**What animates:** only overlays and small state indicators (menus, palette, dialogs, toasts, toggles, checkboxes, tooltip fade, optional panel collapse, optional 600 ms row tick tint). **What never animates:** chart data, pan/zoom, crosshair, axis rescale, replay stepping, list content (no smooth-scroll momentum in v1), focus ring movement, window layout during resize.

**Reduced motion** (`appearance.reduced_motion = "system" | "always" | "never"`, default `"system"`; system = Windows "Show animations in Windows" / `UISettings.AnimationsEnabled`, live-updated on `WM_SETTINGCHANGE`): every duration becomes 0 ms and every ease becomes a cut; no fade, translate, scale or slide; spinners become a static busy glyph + text ("Working..."); tooltips show after the same delay without fade; toasts appear/disappear without slide; scrolling and keyboard navigation jump (no smooth scrolling); the optional tick tint flash is disabled. Functional feedback is never removed - only its motion.

Reduced motion also covers the OS preference and an explicit in-app override: "System" (follow Windows), "Always reduce", "Never reduce".

# Platform and text foundation (M1, issue #15)

Status: implemented on branch `feat/15-platform-text` for issue #15; supports M0 Spike B (issue #4). This document is the reference for the `ochart-platform`, `ochart-platform-windows`, `ochart-text` and `ochart-text-directwrite` crates: contracts, layout semantics, Windows behaviours, Spike B proof evidence and known deviations.

## 1. Crate map and boundaries

| Crate | Responsibility | Internal deps | External deps | Unsafe |
|---|---|---|---|---|
| `ochart-platform` | Pure OS contracts and input vocabulary: events, window trait, clipboard/clock/image codec traits, image data, dialog options, platform errors, and the UI Automation tree contract (`uia`: `UiaRole`, `UiaNode`, `UiaTree`, `UiaActionRequest`; issue #47/PR #48). No OS calls. | none | none | `#![forbid(unsafe_code)]` |
| `ochart-platform-windows` | Win32/COM/WIC/WinRT implementation: window and input pump, clipboard, PNG/BMP codec, DPAPI, file dialogs, notifications, paths, clock, beep, and the Windows UI Automation server provider bridge (`UiaBridge`, issue #47/PR #48; [docs/uia.md](uia.md)). Keeps the M0 `NativeWindow` API compiling. | `ochart-platform` | `windows 0.101.0` (`default-features = false`, `std` + Win32/WinRT features, incl. `Win32_UI_Accessibility` and `Win32_System_Variant`) | Backend crate; every block has `// SAFETY:` |
| `ochart-text` | Text contracts (`TextStyle`, `TextMetrics`, `RasterizedText`, `TextAlign`, `TextError`, `TextRasterizer`), own pure layout (wrap, ellipsis, alignment, caret/selection geometry) and the deterministic `BitmapTextRasterizer`. No OS calls. | none (allowed `ochart-core`, unused) | none | `#![forbid(unsafe_code)]` |
| `ochart-text-directwrite` | DirectWrite implementation of `TextRasterizer` (`DirectWriteRasterizer`) plus the Spike A `LabelRenderer`/`TextCanvas`/`TextLabel` API on a shared engine. | `ochart-text` | `windows 0.101.0` (`Win32_Foundation`, `Win32_Graphics_DirectWrite`, `Win32_Graphics_Gdi`) | Backend crate; every block has `// SAFETY:` |

Crate dependencies were added only for the allowed internal edges (`ochart-text-directwrite -> ochart-text`, `ochart-platform-windows -> ochart-platform`); `Cargo.lock` records those two workspace path edges. No external crate was added. `cargo xtask check` (including the `cargo metadata` + source boundary scan, `cargo deny` and `gitleaks`) passes.

## 2. ochart-text

### 2.1 Contracts

All items are re-exported at the crate root:

- `TextStyle { family: String, size_px: f32, weight: u16, italic: bool }` - `TextStyle::ui(size_px)` (`Segoe UI`, weight 400), `TextStyle::mono(size_px)` (`Consolas`), `TextStyle::default()` (UI at 13 px), `with_weight`, `with_italic`. Sizes are **physical pixels**; callers multiply logical sizes by the window DPI scale. `Hash` hashes `size_px` via `to_bits()` and normalises `-0.0` so equal styles hash equally.
- `TextMetrics { width, height, ascent, descent, line_height }` - single-line metrics in physical pixels.
- `RasterizedText { width, height, offset_x, offset_y, baseline_y, alpha }` - row-major grayscale coverage (`alpha.len() == width * height`, values `0..=255`). The bitmap top-left is placed at `anchor + (offset_x, offset_y)` where `anchor` is the top-left of the text line box; `baseline_y` is measured from the bitmap top. `is_empty()` reports zero-pixel bitmaps.
- `TextAlign { Left, Center, Right }` (default `Left`), `factor()` returns `0.0 / 0.5 / 1.0`.
- `TextError { FontNotFound(String), InvalidArgument(String), Backend(String), BitmapDataUnavailable }` with `Display`/`Error`. `ochart-text-directwrite` re-exports this type, so the Spike A `TextError` is the same type.
- `pub trait TextRasterizer { fn measure_line(&mut self, text: &str, style: &TextStyle) -> TextMetrics; fn rasterize_line(&mut self, text: &str, style: &TextStyle) -> Result<RasterizedText, TextError>; }`

### 2.2 Layout (`layout_text`, `layout_text_ellipsized`)

```rust
pub fn layout_text(rasterizer: &mut dyn TextRasterizer, text: &str, style: &TextStyle,
                   max_width: Option<f32>, wrap: bool, align: TextAlign) -> TextLayout;
pub fn layout_text_ellipsized(rasterizer: &mut dyn TextRasterizer, text: &str, style: &TextStyle,
                              max_width: Option<f32>, wrap: bool, align: TextAlign,
                              ellipsis: bool) -> TextLayout;
```

`TextLayout` exposes the contract fields `lines: Vec<LayoutLine>`, `width`, `height`, `line_height`, `metrics`, plus private fields holding the source-byte mapping and per-line caret offsets. `LayoutLine { text, x, y, width, height }` holds one visual line (no trailing newline; ends with `…` when truncated). `metrics.width`/`metrics.height` equal the layout bounds; `ascent`, `descent` and `line_height` come from single-line style metrics.

Semantics (identical for every backend):

- **Newlines**: `\n` always starts a new line, including empty lines and a trailing newline (`"a\n"` has two lines). `\r` is treated as an ordinary character; callers normalise CRLF if needed. Empty text yields one empty line of height `line_height`. A layout always has at least one line.
- **Wrapping**: active only when `wrap` is true and `max_width` is a finite positive width. Paragraphs are wrapped greedily at spaces: a break happens right after a space, so the space stays at the end of the line it was read on and the source text is partitioned losslessly across visual lines. A continuation line therefore starts with a space when the breaking space itself started that line, for example `"abcde f"` at 30 px (bitmap 8 px font) becomes `["abcde", " f"]`, and `"a  b"` at 12 px becomes `["a ", " b"]`. Words wider than `max_width` are hard-broken at character boundaries and every line holds at least one character (a single character wider than `max_width` gets its own overflowing line). Non-finite or non-positive widths are ignored.
- **Alignment**: `max_width` (when finite and positive) is the alignment extent; lines are placed inside `0..max_width`. Without a constraint, lines align inside the widest line. Left alignment starts at `x = 0`; center and right compute `(extent - line.width) * factor`, clamped to `x >= 0` so overflowing lines stay left-anchored. `TextLayout::width` is the tight content bound `max(line.x + line.width)`; with right alignment inside `max_width` it equals `max_width`.
- **Ellipsis**: with `ellipsis == true` and a finite positive `max_width`, every visual line wider than `max_width` is truncated to the longest character prefix such that `prefix + "…"` (U+2026) fits; if even `"…"` does not fit, the line becomes `"…"`. Wrapped lines normally already fit, so ellipsis mainly trims single-line labels (`wrap == false`). Without a constraint the flag has no effect.
- **Line boxes**: every line is `line_height` tall and starts at `y = index * line_height`; line text is rasterized by the backend at `(line.x, line.y)`.
- **Linear measurement cost**: the rasterizer contract requires additive advances (the width of a concatenation equals the sum of its character widths). Layout measures each character once into an `AdvanceTable` of prefix sums, then reads line widths, greedy wrap decisions, ellipsis-prefix selection (binary search over prefix sums) and caret x offsets in O(1) per boundary. A paragraph of `n` characters makes `n` `measure_line` calls per pass (plus one empty-string baseline and, when ellipsis is enabled with a width constraint, one `…` measurement) instead of O(n²) cumulative-prefix calls; tests count the calls to guard this.
- **Degenerate metrics**: non-finite or negative backend widths are treated as 0 and a non-positive `line_height` falls back to `metrics.height` or 1.0, so layout output never contains NaN or negative geometry.

**Byte index convention** for `caret_x`, `caret_position`, `hit_test` and `selection_rects`: every index is a UTF-8 byte offset into the **original** `text` passed to the layout function. Indices past the end clamp to the text end; indices inside a multi-byte character snap down to its leading boundary; indices inside an ellipsized-away suffix clamp to the end of the visible prefix. A soft-wrap boundary belongs to the start of the following line; a hard newline (or the text end) belongs to the end of the preceding line.

- `caret_x(byte_index) -> f32` - caret x relative to the layout origin (includes the line's aligned `x`). Advances are measured on the visible prefix, so carets are exact for proportional fonts.
- `caret_position(byte_index) -> (f32, f32)` - caret x and the top `y` of its line.
- `hit_test(x, y) -> usize` - original-text byte offset of the caret boundary nearest to `(x, y)`. `y` selects the line by `floor(y / line_height)`, clamped to the first/last line (negative or non-finite values pick the first line); `x` is compared with every boundary's caret x and the nearest wins, with ties going to the earlier boundary; non-finite `x` is treated as 0. Clicking past the right end of an ellipsized line returns the visible prefix end.
- `selection_rects(start, end) -> Vec<(f32, f32, f32, f32)>` - highlight rectangles `(x, y, width, height)` in layout coordinates for the byte range `start..end` (normalised when reversed, clamped to the text). One rectangle is produced per line with positive selected width; newline characters do not create a rectangle, and hidden ellipsized suffix text never highlights. Ranges that collapse to nothing (e.g. selecting only a newline or reversed out-of-range numbers) return an empty vector.

### 2.3 BitmapTextRasterizer

`BitmapTextRasterizer::new()` is stateless and deterministic, intended for CPU tests and headless rendering without any OS font dependency.

- Built-in readable **5x7 pixel font** for printable ASCII `0x20..=0x7E` (95 glyphs, five column bytes per glyph, bit 0 = top row), a three-dot `…` glyph for U+2026, and a hollow box fallback for every other character or control character.
- Integer scale: `scale = clamp(round(size_px / 8), 1, 64)`; non-finite or non-positive sizes use scale 1. Cell = `6 * scale` wide (5 glyph columns + 1 spacing) by `8 * scale` tall. `ascent = 7 * scale`, `descent = 1 * scale`, `line_height = height = 8 * scale`, `baseline_y = 7 * scale`.
- `measure_line` advances `6 * scale` per Unicode scalar value (including fallback boxes and `…`).
- `rasterize_line` produces `width = chars * 6 * scale`, `height = 8 * scale`, offsets `(0, 0)`, each font pixel expanded to a `scale x scale` block of `255`; all other bytes are 0. Empty text returns an empty bitmap with `baseline_y = ascent`. Lines over 1,000,000 characters or 64,000,000 pixels return `TextError::InvalidArgument`.

## 3. ochart-text-directwrite

### 3.1 Shared engine

`DWriteEngine` (private) owns one shared `IDWriteFactory`, the cached system font collection, default rendering params and a single reusable GDI bitmap render target (`IDWriteBitmapRenderTarget`, resized only when needed). It caches font faces per `(family, weight, italic)` via `GetFirstMatchingFont`, validates family names with `FindFamilyName` (`TextError::FontNotFound` when absent), forces grayscale antialiasing (`DWRITE_TEXT_ANTIALIAS_MODE_GRAYSCALE`) and reads pixels top-down with `GetDIBits`.

### 3.2 DirectWriteRasterizer

`DirectWriteRasterizer::new() -> Result<Self, TextError>` implements `TextRasterizer` with `pixels_per_dip() == 1.0`, so `TextStyle::size_px` is the em size in physical pixels. For crisp 150%/200% rendering, callers style text at `logical_px * dpi_scale` (e.g. 13 px -> 19.5 px at 150%).

- Font faces and per-character `(glyph index, advance width in design units)` are cached (`HashMap<(FontKey, char), CachedGlyph>`), so repeated labels only pay for advance scaling.
- `measure_line` returns advance width (sum of glyph advances, including trailing spaces), `ascent`, `descent`, `line_height = ascent + descent + lineGap` (falling back to `ascent + descent` if non-positive) scaled from design units. Invalid styles (non-finite/non-positive size), empty families or unknown families measure as all-zero `TextMetrics` because the trait cannot report errors.
- `rasterize_line` validates style and text length (max 200,000 characters), resolves glyphs, rejects NaN/negative widths and non-positive/non-finite line heights as `Backend` errors, adds padding `clamp(ceil(size_px * 0.5), 2, 512)` px on every side for italic/side-bearing/antialiasing overhang, and checks the content box in floating point **before** any integer cast: if `width.ceil()` or `line_height.ceil()` is non-finite or exceeds `16,384 - 2 * padding`, it returns `InvalidArgument` ("rasterized line would exceed the bitmap size limit"). This matters because `ceil() as u64` saturates at `u64::MAX` for finite sizes above ~1.8e19: without the pre-cast check, sizes such as `1e20`..`1e35` overflowed when adding padding in debug (panic) or wrapped in release. After the check, `saturating_add`/`saturating_mul` guard the bitmap dimensions (max 16,384 px per side and 32,000,000 pixels). The line is drawn white (`0x00FFFFFF`) on black through `DrawGlyphRun` at baseline `padding + ascent`, and coverage is extracted as `max(B, G, R)` per pixel. Result: `width/height` include padding, `offset_x = offset_y = -padding`, `baseline_y = padding + ascent`. Empty text returns an empty bitmap with `baseline_y = ascent`. Errors: `InvalidArgument` for invalid size/text length/oversized bitmap/empty family, `FontNotFound` for unknown families, `Backend` for DirectWrite/GDI failures or `BitmapDataUnavailable` when `GetDIBits` under-delivers.
- Rasterization is deterministic for identical input; tests assert byte-identical repeat output.

**Shaping note (deviation):** `windows 0.101.0` does not bind `IDWriteTextLayout::Draw`/text-renderer callbacks or a `DrawTextLayout` helper on `IDWriteBitmapRenderTarget`, so the backend shapes lines as per-code-point glyph runs with cached face/glyph metrics instead of `IDWriteTextFormat`/`IDWriteTextLayout` shaping. It therefore does not apply kerning, ligatures, complex-script reordering or per-glyph font fallback; missing glyphs draw the face's `.notdef` box. Latin labels, numeric axis labels and text-input text (v1 scope) render correctly. `measure_line` and `rasterize_line` use the same advances, so layout and rendering agree exactly. Moving to full shaping is a follow-up for the M1 glyph-atlas work.

### 3.3 Spike A label API (kept compiling)

`LabelRenderer::new(family, pixels_per_dip)`, `pixels_per_dip()`, `render_labels(canvas, background, font_size_dip, labels)` together with `TextCanvas` and `TextLabel` keep their Spike A signatures and behaviour (opaque BGRA strip, `anchor_y` = vertical centre of the glyph line box, `anchor_x` aligned by `TextAlign`, font size in DIPs at `pixels_per_dip`). The internals now use the shared engine, and the glyph-run reference is released with `ManuallyDrop::take` followed by a normal drop instead of a manual `ManuallyDrop::drop`, so the COM reference cannot leak on any path. `TextAlign` and `TextError` are re-exported from `ochart-text`. `apps/ochart/src/spike_a.rs` compiles unchanged.

## 4. ochart-platform

Modules (also re-exported at the crate root): `event`, `window`, `services`, plus `PlatformError`/`PlatformErrorKind`.

### 4.1 Input vocabulary (`event`)

- `Modifiers { shift, ctrl, alt }` with `NONE`, `new`, `with_shift/ctrl/alt`, `is_empty`.
- `MouseButton { Left, Right, Middle }`.
- `Key`: `Escape, Enter, Tab, Backspace, Delete, Insert, Left, Right, Up, Down, Home, End, PageUp, PageDown, Space, F1..F12, Char(char)` (`Clone, Copy, Debug, PartialEq, Eq, Hash`). `Key::from_char(c)` maps `' '` to `Key::Space`, lowercases cased characters when the lowercase form is a single character (`'A'`/`'a'` -> `Key::Char('a')`, `'Ä'` -> `Key::Char('ä')`; `'İ'` stays unchanged because it lowercases to two code points) and leaves other characters (digits, punctuation, controls) as `Key::Char(c)`. `Key::char()` returns the carried character, `' '` for `Space`, `None` for named keys.
- `InputEvent`: `Resize { width, height }`, `CloseRequested`, `Focused(bool)`, `KeyDown { key, modifiers, repeat }`, `KeyUp { key, modifiers }`, `ModifiersChanged(Modifiers)`, `TextInput(String)`, `MouseMove { x, y }`, `MouseLeave`, `MouseDown { button, x, y, modifiers }`, `MouseUp { button, x, y, modifiers }`, `Wheel { x, y, delta_x, delta_y, modifiers }`, `DpiChanged { scale }` (`Clone, Debug, PartialEq`). Coordinates are physical client pixels.
- Wheel deltas are logical pixels: `WHEEL_PIXELS_PER_NOTCH = 60.0`, `WHEEL_UNITS_PER_NOTCH = 120.0`, so one standard notch (raw 120) is `60.0`. Positive `delta_y` = wheel rotated away from the user (up / zoom in); positive `delta_x` = wheel tilted right.

### 4.2 Window contract (`window`)

- `Cursor { Arrow (default), IBeam, Crosshair, Hand, SizeHorizontal, SizeVertical, SizeAll, Wait, NotAllowed }`.
- `WindowOptions { title, width, height, borderless, min_size: Option<(u32, u32)> }` with `overlapped(title, w, h)` (`borderless: false`), `popup(title, w, h)` (`borderless: true`) and `with_min_size(client_w, client_h)`. Sizes are physical pixels. (`popup()` replaces Spike A's `popup: bool` field; constructors are unchanged for `spike_a.rs`.)
- `pub trait PlatformWindow { client_size() -> (u32,u32); dpi_scale() -> f32; raw_handle() -> isize; set_title(&str); request_redraw(); pump_events() -> Vec<InputEvent>; set_cursor(Cursor); }`.

### 4.3 Services (`services`, `error`)

- `Clock { now_ms(&self) -> i64 }` (UTC epoch milliseconds).
- `Clipboard { get_text(&mut self) -> Option<String>; set_text(&mut self, text: &str); }`.
- `ImageData { width, height, rgba }` (straight-alpha RGBA8, top-left origin) with `ImageData::new(width, height, rgba)` validating non-zero dimensions, overflow and `rgba.len() == width * height * 4`.
- `ImageCodec { encode_png(&ImageData) -> Result<Vec<u8>, PlatformError>; decode_png(&[u8]) -> Result<ImageData, PlatformError>; }`.
- `FileFilter { name, patterns }`, `FileDialogOptions { title, filters, initial_directory, default_name, default_extension }` with `new(title)` and `with_filter(name, &["*.csv"])`.
- `PlatformError { kind: PlatformErrorKind, message: String }`, `PlatformErrorKind { InvalidArgument, NotFound, Unsupported, Io, Windows, Other }`; constructors `new`, `invalid_argument`, `unsupported`, `windows`, accessors `kind`, `message`, `Display`/`Error`, `From<std::io::Error>`.

### 4.4 UI Automation contract (`uia`)

Added in issue #47/PR #48 (full reference in [docs/uia.md](uia.md)): the pure, OS-free accessibility tree vocabulary `UiaRole`, `UiaRect` (physical client pixels), `UiaAction`, `UiaNode`, `UiaTree` (validated single-root tree, focus consistency, navigation helpers, `hit_test`), `UiaActionRequest` and `UiaTreeError`. The crate still performs no OS calls and stays `#![forbid(unsafe_code)]`.

## 5. ochart-platform-windows

### 5.1 WindowsWindow and NativeWindow

`WindowsWindow::create(&WindowOptions) -> Result<Self, PlatformError>` creates a class `"OChartWindow"` window on the calling thread (the type is `!Send` and must be pumped and dropped on that UI thread). Before creating the window it requests `SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)` (failure ignored when the host already set awareness). Requests clamp to `min_size`; borderless windows are `WS_POPUP` at `(0, 0)` with an exact client size (Spike A's 1920x1080 benchmark popup still covers the primary screen); overlapped windows use `AdjustWindowRectEx` and start centred on the primary monitor. `Drop` destroys the window; `WM_CLOSE` is reported as `CloseRequested` without destroying the window, so the app decides when to drop it.

Message translation in `window_proc`:

| Win32 message | Emitted `InputEvent` / behaviour |
|---|---|
| `WM_SIZE` | `Resize { width, height }` (may be `0x0` while minimised) |
| `WM_CLOSE` | `CloseRequested` |
| `WM_SETFOCUS` / `WM_KILLFOCUS` | `Focused(true)` / `Focused(false)`; `WM_KILLFOCUS` then emits `ModifiersChanged(Modifiers::NONE)` because a held modifier's key-up would never arrive |
| `WM_KEYDOWN` / `WM_SYSKEYDOWN` | `KeyDown { key, modifiers, repeat }` (`repeat` = bit 30 of lParam). Named virtual keys map directly (Esc, Enter, Tab, Backspace, Delete, Insert, arrows, Home, End, PageUp, PageDown, Space, F1-F12). Other keys resolve through `ToUnicodeEx` with the active layout and a peeking flag (`0x4`, no keyboard-state/dead-key mutation) and `Key::from_char` (lowercased); an ASCII fallback covers letters/digits when layout state is unavailable. **Ctrl/Alt + printable keys**: while Ctrl or Alt is held, `ToUnicodeEx` either returns ASCII control characters for printable keys (observed on the reference en-US layout: Ctrl+'[' → `0x1B`, Ctrl+'\\' → `0x1C`, Ctrl+']' → `0x1D`, Ctrl+letters → `0x01..0x1A`) or returns nothing (Ctrl+'-', Ctrl+'='); control units are never used as key characters, so whenever Ctrl or Alt is down in the key state the lookup is repeated with Ctrl and Alt cleared in a private copy of the key state (Shift and Caps Lock are kept). Ctrl+'-' and Ctrl+Shift+'=' (Ctrl+'+' on a US keyboard) therefore emit `KeyDown { key: Key::Char('-') | Key::Char('+'), modifiers: { ctrl: true, .. }, .. }`, and the real modifiers are still reported on the event. Modifier keys (Shift/Ctrl/Alt generic and left/right virtual keys) emit `ModifiersChanged(modifiers)` on key-down (auto-repeat suppressed; the pressed flag is forced set), Windows keys, `VK_PROCESSKEY`, dead keys and unproducible keys emit no event (dead keys/IME deliver text via `TextInput`). `Alt+F4` falls through to `DefWindowProcW`, which posts `WM_CLOSE`. |
| `WM_KEYUP` / `WM_SYSKEYUP` | `KeyUp { key, modifiers }`; modifier keys emit `ModifiersChanged(modifiers)` with the released flag forced clear |
| `WM_CHAR` | `TextInput(String)` for printable UTF-16 units (`>= 0x20`, not `0x7F`); control characters (CR, BS, Tab, Esc, DEL) are suppressed because the keys already arrive as key events. Surrogate pairs combine into one scalar; unpaired surrogates are dropped. Consecutive printable characters merge into one `TextInput` until another event type intervenes. |
| `WM_MOUSEMOVE` | arms a one-shot `TrackMouseEvent(TME_LEAVE)` on the first move of each entry, then emits `MouseMove { x, y }` |
| `WM_MOUSELEAVE` (0x02A3) | emits `MouseLeave` and clears the tracking flag so the next `WM_MOUSEMOVE` re-arms it |
| `WM_LBUTTONDOWN` / `WM_RBUTTONDOWN` / `WM_MBUTTONDOWN` | `SetCapture`, then `MouseDown { button, x, y, modifiers }` (button from the message id) |
| `WM_LBUTTONUP` / `WM_RBUTTONUP` / `WM_MBUTTONUP` | `ReleaseCapture`, then `MouseUp { button, x, y, modifiers }` |
| `WM_MOUSEWHEEL` | screen point converted with `ScreenToClient`; high-word raw delta converted by `wheel_delta_logical(raw) = raw * 60/120`; emits `Wheel { x, y, delta_x: 0, delta_y }` |
| `WM_MOUSEHWHEEL` | same conversion; emits `Wheel { x, y, delta_x, delta_y: 0 }` |
| `WM_DPICHANGED` | emits `DpiChanged { scale: new_dpi / 96.0 }` and applies the suggested window rectangle with `SetWindowPos` (which produces a `Resize` when the size changes); `pump_events` refreshes `dpi_scale()` via `GetDpiForWindow` |
| `WM_GETMINMAXINFO` | `DefWindowProcW` defaults, then raises `ptMinTrackSize` to the `min_size` client size plus the current non-client frame |
| `WM_SETCURSOR` | over `HTCLIENT`, sets the cursor stored by `set_cursor` |
| `WM_PAINT` / `WM_ERASEBKGND` | `BeginPaint`/`EndPaint`; background erasing suppressed (rendering is GPU/composition driven) |
| `WM_NCCREATE` / `WM_NCDESTROY` | attaches/detaches the shared state pointer in `GWLP_USERDATA` |

`WindowsWindow` also has inherent `client_size`, `dpi_scale`, `raw_handle`, `set_title` (`SetWindowTextW`), `request_redraw` (`InvalidateRect`), `pump_events` and `set_cursor` methods so callers do not need the trait in scope; `PlatformWindow` delegates to them.

`NativeWindow` is a thin facade over `WindowsWindow` preserving the Spike A API: `NativeWindow::create(&WindowOptions)`, `raw_handle`, `client_size`, `dpi_scale`, `pump_events() -> Vec<WindowEvent>` with the legacy `WindowEvent` enum (`Resize`, `Wheel { delta, x, y }`, `PointerDown`, `PointerMove { left_button }`, `PointerUp`, `KeyDown { key: VK }`, `CloseRequested`) and `WindowError`. Legacy wheel deltas convert back to raw 120-per-notch units; `left_button` is tracked from left `MouseDown`/`MouseUp`; key presses map Escape to `0x1B` (the only key Spike A inspects). `WindowOptions` is the contract type re-exported from `ochart-platform`.

### 5.2 Services in platform-windows

- **SystemClock** (`SystemClock::new()`, `Default`): `std::time::SystemTime` relative to the Unix epoch; pre-1970 times clamp negative; saturates at `i64::MAX`.
- **WindowsClipboard** (`new()`, `Default`): `get_text`/`set_text` over `CF_UNICODETEXT` with `OpenClipboard` retry (8 attempts, 2..16 ms backoff), `GlobalLock`/`GlobalSize` bounded reads, `EmptyClipboard`, `GlobalAlloc(GMEM_MOVEABLE)` and ownership hand-over to `SetClipboardData` (frees on failure). `try_set_text(&str) -> bool` exposes failure feedback. Never panics on a busy or empty clipboard.
- **WicCodec** (`new()`, `Default`): implements `ImageCodec` for PNG and adds `encode_bmp`/`decode_bmp`. Each call balances `CoInitializeEx(MULTITHREADED)`/`CoUninitialize` (unless the thread was already initialised in another mode), creates `CLSID_WICImagingFactory` in-process, and releases all COM objects before returning. Encoding validates dimensions (`1..=16,384` per side, `<= 33,554,432` pixels, i.e. 32 mepixels) and RGBA length, writes into a `CreateStreamOnHGlobal` memory stream via `IWICBitmapEncoder` with no cache, and negotiates the pixel format: `32bppBGRA` (input swizzled), `32bppRGBA`, or `24bppBGR` (rows packed top-down with 4-byte stride). In practice WIC accepts `32bppBGRA` for both PNG and BMP: a BMP produced by `encode_bmp` is a valid 32-bit `BI_RGB` BMP (DIB bit count 32); the 24bppBGR packing path exists only as a defensive fallback if WIC ever negotiates it. `decode_bmp` returns opaque alpha 255 because `BI_RGB` BMPs carry no alpha, so opaque BMP images round-trip RGB exactly. Decoding rejects empty/oversized (`> 256 MiB`) input and invalid dimensions, decodes frame 0, converts to `32bppBGRA` with `IWICFormatConverter` and swizzles to straight-alpha RGBA8. The 32-megapixel ceiling bounds decoded RGBA to 128 MiB per buffer (about 256 MiB peak because the BGRA conversion buffer is swizzled into the RGBA result), so a tiny compressed PNG cannot trigger unbounded allocation. PNG round-trips alpha bit-exactly and RGB for every visible pixel (a fully transparent pixel's RGB may be zeroed by the encoder).
- **DPAPI**: `protect_secret(&[u8]) -> Result<Vec<u8>, PlatformError>` and `unprotect_secret(&[u8]) -> Result<Vec<u8>, PlatformError>` call `CryptProtectData`/`CryptUnprotectData` with `CRYPTPROTECT_UI_FORBIDDEN` (no prompts), copy the output blob and free it with `LocalFree`. Empty plaintext and empty ciphertext are rejected with `InvalidArgument`; tampered or foreign ciphertext fails with a `Windows` error and never panics.
- **File dialogs**: `open_file_dialog(owner: Option<isize>, options: &FileDialogOptions) -> Option<PathBuf>` and `save_file_dialog(...) -> Option<PathBuf>` use `comdlg32` `GetOpenFileNameW`/`GetSaveFileNameW` with `OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_HIDEREADONLY` plus `OFN_FILEMUSTEXIST` (open) or `OFN_OVERWRITEPROMPT` (save), double-null-terminated filter strings, a 4096-unit file buffer, and return `None` on cancel or dialog failure.
- **Notifications**: `show_notification(title, body) -> Result<(), PlatformError>` tries, in order: (1) a shell notification balloon (`Shell_NotifyIconW` with `NIM_ADD` + `NIM_MODIFY`/`NIF_INFO` on a message-only helper window owned by a detached thread that pumps messages for 6 s and then removes the icon) — this is the path that works for unpackaged Win32 apps on Windows 10/11; (2) a native WinRT toast (`XmlDocument` + `ToastNotification` + `ToastNotificationManager::CreateToastNotifierWithId("OChart.OChart")`, with XML escaping and local `RoInitialize`/`RoUninitialize`), functional once the M8 installer registers a matching Start-menu shortcut AUMID; (3) an informational `MessageBoxW` on a detached thread. `show_notification` never blocks on a modal dialog and returns `Err` only when every path (including spawning the fallback thread) fails. Automated tests cover XML escaping and UTF-16 truncation only; an `#[ignore]` test (`show_notification_delivers_without_blocking`) performs a live delivery.
- **Paths**: `app_data_dir() -> Result<PathBuf, PlatformError>` returns `%LOCALAPPDATA%\OChart` (falling back to `%USERPROFILE%\AppData\Local\OChart`), `ensure_app_data_dir()` creates it with `create_dir_all`.
- **beep()**: `MessageBeep(MB_OK)` mapped to `Result<(), PlatformError>`.

### 5.3 UI Automation bridge (`UiaBridge`, issue #47, PR #48)

Implemented in `ochart-platform-windows/src/uia.rs` and documented in [docs/uia.md](uia.md): `UiaBridge::attach(hwnd)` hooks the `OChartWindow` window procedure for `WM_GETOBJECT` (`UiaRootObjectId` only, answered with `UiaReturnRawElementProvider`; every other object id still falls through to `DefWindowProcW`) and projects the last `UiaTree` passed to `update_tree` onto hand-written server-side COM providers (`IRawElementProviderSimple`, `IRawElementProviderFragment`, `IRawElementProviderFragmentRoot` on the root, `IInvokeProvider`, `IToggleProvider`, `ISelectionItemProvider`, `IValueProvider`). Pattern calls become `UiaActionRequest` values drained by `poll_actions()`; focus-changed and structure-invalidated events are raised best-effort when UIA clients are listening. Two `windows` features were enabled for it (`Win32_UI_Accessibility`, `Win32_System_Variant`); no crate was added and `Cargo.lock` did not change. App wiring is implemented in `apps/ochart` (`uia_app.rs` projects each frame's semantics to `UiaTree`; `gfx_loop.rs` attaches the bridge, pushes changed trees and dispatches polled actions via `App::dispatch_uia_request`; headless `apps/ochart/tests/uia_flows.rs`; manual Narrator/Accessibility Insights pass not yet run).

## 6. Spike B proof (issue #4)

The full widget toolkit and UI Automation bridge were M3 scope (the provider bridge is now implemented, section 5.3); for Spike B this workstream contributes the text-input and primitive proof that does not need a window, plus the real input pump behind it:

- `crates/ochart-text-directwrite/tests/spike_b_proof.rs` drives a small headless UI model over the production text stack (`DirectWriteRasterizer` + `ochart_text` layout) at **100% and 150% DPI**, rendering with a software RGBA canvas:
  - a text input with caret, selection highlight (from `TextLayout::selection_rects`), click-to-caret (from `hit_test`), typing, Backspace/Delete, Home/End, Shift+Right selection extension and selection replacement;
  - clipboard commands Ctrl+A (select all), Ctrl+C (copy), Ctrl+X (cut), Ctrl+V (paste) against a local clipboard buffer;
  - focus order `TextInput -> Button -> Splitter -> TextInput` with Shift+Tab reverse, Escape clearing selection then focus, and focus rings that move with focus (verified by counting focus-ring pixels, including zero rings when unfocused);
  - a button activated by Enter, Space and mouse click, toggling its rendered colour;
  - a splitter moved by Left/Right keys and by mouse drag, verified by the rendered divider position;
  - `layout_text_ellipsized` with DirectWrite metrics staying inside its width and ending in `…`.
- `crates/ochart-platform-windows/src/tests.rs` exercises the real Win32 message pump by sending `WM_CHAR`/`WM_KEYDOWN`/`WM_KEYUP`/modifier-key/mouse/wheel/focus/`WM_DPICHANGED`/`WM_CLOSE` messages to a live `WindowsWindow` and checking every translated `InputEvent` (including `ModifiersChanged` for Ctrl/Shift/Alt transitions), a dedicated `WM_MOUSELEAVE` -> `MouseLeave` test, and the legacy `NativeWindow` mapping, plus the system clipboard roundtrip (ASCII, Unicode, newlines, empty string), DPAPI roundtrip/tamper rejection, and WIC PNG/BMP roundtrips.

Command:

```text
cargo test -p ochart-text-directwrite --test spike_b_proof -- --nocapture
```

Real output on the reference machine (Windows 10 Pro 22H2, 125% host display scaling, Rust 1.100.1 `x86_64-pc-windows-gnu`, debug test profile):

```text
spike-b proof: dpi=100% style_px=13.0 line_height=17.29 advance=82.16 raster=97x32 ink=315 soft=211 clicked_caret=5 selection_px=1161 split=0.63
spike-b proof: dpi=150% style_px=19.5 line_height=25.94 advance=123.25 raster=144x46 ink=663 soft=465 clicked_caret=5 selection_px=2535 split=0.63
```

Crispness evidence at 100% vs 150% DPI (sample `"OChart 123.45"`):

| Metric | 100% (`size_px = 13.0`) | 150% (`size_px = 19.5`) | Ratio |
|---|---|---|---|
| Line height (px) | 17.29 | 25.94 | 1.50 |
| Advance width (px) | 82.16 | 123.25 | 1.50 |
| Bitmap incl. padding (px) | 97 x 32 | 144 x 46 | 1.48 x 1.44 |
| Glyph ink pixels | 315 | 663 | 2.10 |
| Partially covered (antialiased) pixels | 211 | 465 | 2.20 |

At 150% the text is rasterized directly at the physical size of 19.5 px (not scaled from a 13 px bitmap), so strokes and edges carry fresh grayscale antialiasing coverage (465 partial pixels) with 1.5x metrics; nothing clips inside the padded bitmap. The live `WindowsWindow` reports the host monitor's scale (1.25 in the ADR 0002 reference environment) and `DirectWriteRasterizer` integrates with `layout_text`, `caret_position`/`hit_test` roundtrips and ellipsis truncation at both scales (unit and proof tests).

**Not covered by this proof:** the M3 widget toolkit itself, full-screen capture/golden comparison in a GPU window, IME composition/candidate placement, and UI Automation visibility (deferred to M3; the UIA provider bridge is now implemented in `ochart-platform-windows` (section 5.3, issue #47/PR #48) and verified with a demo window, and the app now wires the `ochart-ui` semantics tree into it; the manual Narrator/Accessibility Insights pass against the running app has not been run yet). The Spike B acceptance items this workstream can prove headlessly — caret/selection/clipboard/focus/hit-testing for a text input, button, splitter, focus rings and 100%/150% rendering — are covered by the tests above.

## 7. Gate and test evidence

Commands were run from `app/` in the worktree `<worktree>` with the pinned toolchain (Rust 1.100.1 `x86_64-pc-windows-gnu`).

| Command | Result |
|---|---|
| `cargo test -p ochart-text --locked` | 13 passed, 0 failed |
| `cargo test -p ochart-text-directwrite --locked` | 9 unit tests + 1 Spike B proof test passed, 0 failed |
| `cargo test -p ochart-text-directwrite --release --locked rejects_oversized` | 1 passed, 0 failed (B1 regression also verified in release) |
| `cargo test -p ochart-platform --locked` | 5 passed, 0 failed |
| `cargo test -p ochart-platform-windows --locked` | 17 passed, 0 failed, 1 ignored (live notification) |
| `cargo test -p ochart-text-directwrite --test spike_b_proof -- --nocapture` | 1 passed, 0 failed; output in section 6 (unchanged after the prefix-sum layout refactor) |
| `cargo xtask check` (merged tree) | exit 0: `cargo fmt --all -- --check` clean; `cargo clippy --workspace --all-targets --locked -- -D warnings` clean; `cargo test --workspace --locked` all green (ochart-text 13, ochart-text-directwrite 9 + 1 proof, ochart-platform 5, ochart-platform-windows 17 + 1 ignored, every other workspace crate 0 failed); `crate boundary check passed (20 packages via cargo metadata + source scan)`; `cargo deny check` ("advisories ok, bans ok, licenses ok, sources ok"); gitleaks ("no leaks found"); `xtask check: all gates passed` |

Review fixes were committed on top of the signed-off merge of `origin/main` (`7af02a6`; a clean auto-merge that kept the `ochart-net` backend entry in `xtask/src/boundary.rs` and all path edges in `Cargo.lock`). `cargo xtask check` was run on the merged tree with every fix applied and passed all gates.

## 8. Deviations, limits and follow-ups

1. **DirectWrite shaping**: glyph runs with cached faces/glyph metrics instead of `IDWriteTextFormat`/`IDWriteTextLayout` shaping (see 3.2). No kerning/ligatures/complex scripts/per-glyph fallback yet.
2. **`TextLayout` internals**: the contract fields are public as specified; source mapping and caret offsets are private fields, so `TextLayout` is constructed only by `layout_text`/`layout_text_ellipsized` (struct literals with only the listed fields do not compile). Byte indices everywhere are offsets into the original text.
3. **`layout_text_ellipsized`** adds `ellipsis: bool` as the seventh parameter after `align`.
4. **File dialogs** take `(owner: Option<isize>, options: &FileDialogOptions)` and return `Option<PathBuf>` (`None` = cancel or failure).
5. **DPAPI** rejects empty plaintext/ciphertext with `InvalidArgument`.
6. **PNG/BMP via WIC**: PNG round-trips alpha bit-exactly and RGB for every visible pixel; a fully transparent PNG pixel's RGB may be zeroed by the encoder. BMP encoding negotiates 32bppBGRA in practice (32-bit `BI_RGB` BMP); the 24bppBGR packing path is only a defensive fallback and was not the observed path. `decode_bmp` returns opaque alpha 255, so opaque BMPs round-trip exactly. Both codecs cap images at 16,384 px per side and 33,554,432 pixels.
7. **Notifications**: shell balloon is tried first (works unpackaged), WinRT toast second (needs the M8 AUMID shortcut), detached message box last; live delivery is covered only by the ignored manual test, not by the default gate.
8. **Platform M1 items outside the guide's #15 contract** — timers, power/session events, single-instance handling, IME composition/candidate-window APIs and the UI Automation bridge — were not implemented in this change; they remain M1/M3 follow-ups. The Windows UI Automation bridge is implemented in `ochart-platform-windows` (`UiaBridge`, issue #47/PR #48, section 5.3 and [docs/uia.md](uia.md)), and the app semantics tree is wired into it in `apps/ochart` (`uia_app.rs`, `gfx_loop.rs`, `tests/uia_flows.rs`). The `PlatformWindow` trait matches the agreed guide surface exactly.
9. **`Cargo.lock`** changed only to add the two allowed workspace path dependencies; no external version changed.
10. **PR #35 review follow-ups**: large finite font sizes (`1e20`, `1e30`, `f32::MAX`, ...) are rejected as `InvalidArgument` before any integer cast (regression test `rejects_oversized_finite_font_sizes_without_panicking`); Ctrl/Alt + printable non-alphanumeric keys keep their `Key::Char` on `KeyDown`/`KeyUp` (see 5.1; tested with synthetic key states in `ctrl_punctuation_keeps_its_printable_key`); layout uses per-character prefix sums (linear `measure_line` calls); key tests are locale-independent; the WIC pixel ceiling is 33,554,432 pixels.
11. **UI Automation bridge (issue #47, PR #48)**: `uia` contract and `UiaBridge` as described in sections 4.4 and 5.3; hand-written COM vtables (the `windows` proc-macro feature is not enabled because it would add a second `syn` major version to `Cargo.lock`); patterns limited to Invoke, Toggle, SelectionItem and Value (no RangeValue/ExpandCollapse/Selection-container/Scroll/Text, no MSAA); no AutomationId/ClassName/FrameworkId properties and no property-changed or live-region events (focus-changed and structure-invalidated only); single selection; app wiring of the semantics tree is implemented in `apps/ochart` (`uia_app.rs`, `gfx_loop.rs`, `tests/uia_flows.rs`), with the manual Narrator/Accessibility Insights pass still open. Full list in [docs/uia.md](uia.md) section 7.
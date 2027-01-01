# OChart UI Toolkit (`ochart-ui`)

> **Status:** M3 implementation (issue #22). Owns the declarative element builder, logical layout,
> themes/design tokens, input routing, focus management, shortcuts, command palette, overlays
> (modal dialogs, dropdowns, menus, tooltips, toasts), the semantics tree and display-list output.
> Pure Rust on top of `ochart-core`/`ochart-render`/`ochart-text`/`ochart-platform`; no OS calls and
> no external crates. See also [tokens.md](design/tokens.md), [wireframes.md](design/wireframes.md)
> and [accessibility.md](design/accessibility.md).

## 1. Architecture

The application owns one `Ui` for the lifetime of the window and calls `Ui::frame` once per frame:

```text
ui.frame(FrameInput { bounds, events, clipboard, time_ms, dpi_scale, text }, |ui| {
    // 1. BUILD + LAYOUT (logical DIPs): the closure declares widgets on UiFrame; every call
    //    measures text with `text`, allocates space from the enclosing container and records a
    //    node in the per-frame element tree. Containers run their child closures immediately, so
    //    a widget's absolute logical rectangle is known the moment it is created.
})
// 2. ROUTE INPUT (still logical): pointer hit-testing, hover, press/release clicks, wheel,
//    pointer capture (slider, splitter, scrollbar thumb, text selection), keyboard focus
//    (Tab/Shift+Tab, modal focus trap), text editing/clipboard/undo, command shortcuts and the
//    command palette run against the laid-out tree and persistent per-id state.
// 3. PAINT + SEMANTICS: the tree is converted to a physical-pixel DisplayList (logical * dpi)
//    and an accessibility semantics tree; UiOutput carries both plus the UiActions emitted.
```

`Ui` keeps persistent state keyed by `Id` across frames: focus and focus-ring visibility, pointer
capture, text edit buffers (caret, selection, undo/redo), numeric/slider/splitter effective values,
virtual-list selection and scroll offsets, open popup/palette/modal state and toast timers. Widgets
themselves are rebuilt every frame from application state (immediate-style builder), which makes
layout deterministic and easy to test headlessly.

**Coordinate spaces.** `FrameInput::bounds` is the client area in **physical pixels** — the same
space as mouse coordinates in `InputEvent` — and is normally `Rect::new(0, 0, width_px, height_px)`.
The toolkit divides by `dpi_scale` and does all layout in **logical DIPs** (design tokens at 100%
DPI). Display-list items and semantics bounds are emitted in physical pixels
(`logical * dpi_scale`). `InputEvent::Wheel` deltas are already logical pixels
(`ochart-platform` contract).

**Text measurement.** `FrameInput` carries `text: &mut dyn ochart_text::TextRasterizer`. The same
backend the application uses to paint must be used to measure, so wrapping, ellipsis, caret
positions and hit-testing agree with the rendered glyphs (`BitmapTextRasterizer` in headless
tests, `DirectWriteRasterizer` in the app). Layout uses `ochart_text::layout_text_ellipsized`
(newlines, greedy word wrap, ellipsis, caret/selection geometry). The renderer paints through
`RenderTextBridge`, which adapts any `ochart_text::TextRasterizer` to `ochart_render::TextRasterizer`.

**Identifiers.** `id("save")` hashes a name with 64-bit FNV-1a into an `Id`. Explicit ids are used
exactly as passed; derive hierarchical ids with `Id::child` / `Id::derive` or `id("row1.save")`.
Built-in composites derive internal child ids explicitly (tabs `id.child("tab#i")`, radio options
`id.child("option#i")`, virtual rows `list_id.derive(Id::new("row#i"))`, modal close
`id.child("close")`, toast parts, palette `Id::new("ui.palette")`). Unlabelled elements (plain
labels, custom areas) get deterministic automatic ids scoped to their enclosing container.

## 2. Usage example

```rust
use ochart_platform::{Clipboard, InputEvent};
use ochart_render::{Rect, Renderer};
use ochart_text::BitmapTextRasterizer; // DirectWriteRasterizer in the real app
use ochart_ui::text_bridge::{BorrowedTextRasterizer, RenderTextBridge};
use ochart_ui::{
    BuiltinIcon, CommandSpec, FrameInput, Id, StatusKind, Theme, ThemeKind, Ui, UiAction,
    UiFrame, VirtualListConfig, id,
};

struct App {
    ui: Ui,
    watchlist: Vec<String>,
    selected: Option<usize>,
    theme_kind: ThemeKind,
    settings_open: bool,
    theme: Theme,
}

fn frame(app: &mut App, bounds: Rect, events: &[InputEvent], clipboard: &mut dyn Clipboard,
         time_ms: i64, dpi_scale: f32, text: &mut BitmapTextRasterizer) -> ochart_ui::UiOutput {
    let theme = app.theme.clone();
    let out = app.ui.frame(
        FrameInput { bounds, events, clipboard, time_ms, dpi_scale, text },
        |ui| {
            ui.stack(id("root"), |ui| {
                // page = header at the top, body fills the rest, footer pinned to the bottom.
                ui.page(id("app"), 0.0, |ui| {
                    ui.toolbar(id("topbar"), |ui| {
                        ui.label_strong("OChart");
                        ui.spacer();
                        ui.dropdown_with(id("timeframe"), &["1m", "5m", "15m", "1h", "1d"], 0,
                            ochart_ui::DropdownOptions::new().width(56.0).label("Timeframe"));
                        ui.tooltip("Open settings", |ui| {
                            ui.icon_button(id("settings"), BuiltinIcon::Gear, "Settings");
                        });
                    },
                    |ui| {
                        ui.panel_fill(id("watchlist"), |ui| {
                            ui.row_centered(id("wl.header"), 8.0, |ui| {
                                ui.label_strong("Watchlist");
                                ui.spacer();
                                ui.caption(&format!("{} SYMBOLS", app.watchlist.len()));
                            });
                            if app.watchlist.is_empty() {
                                ui.empty_state(
                                    id("wl.empty"),
                                    ochart_ui::EmptyStateOptions::new(
                                        BuiltinIcon::Chart, "No symbols yet",
                                        "Add a symbol to start tracking markets.",
                                    )
                                    .action(id("wl.add"), "Add symbol"),
                                );
                            } else {
                                let cfg = VirtualListConfig::new(28.0, app.watchlist.len())
                                    .selected(app.selected);
                                let symbols = &app.watchlist;
                                ui.virtual_list(id("wl.list"), cfg, |ui, index| {
                                    ui.label_strong(&symbols[index]);
                                    ui.spacer();
                                    ui.label("64,231.5");
                                });
                            }
                        });
                    },
                    |ui| {
                        ui.status_bar(id("status"), |ui| {
                            ui.styled_text("LIVE", ochart_ui::TypeToken::Caption, theme.status.success);
                            ui.spacer();
                            ui.caption("UTC 14:32:05");
                        });
                    },
                );
                if app.settings_open {
                    ui.modal(id("settings"), "Settings", |ui| {
                        ui.label_secondary("Appearance");
                        ui.checkbox(id("settings.contrast"), true, "Use system high contrast");
                        ui.radio_group(id("settings.theme"), &["Dark", "Light", "System"], 0);
                        ui.row(id("settings.footer"), |ui| {
                            ui.spacer();
                            ui.button(id("settings.cancel"), "Cancel");
                            ui.primary_button(id("settings.apply"), "Apply");
                        });
                    });
                }
            });
        },
    );

    for action in &out.actions {
        match action {
            UiAction::Clicked(id) if *id == id("settings") => app.settings_open = true,
            UiAction::Clicked(id) if *id == id("settings.cancel") || *id == id("settings.apply") => {
                app.settings_open = false;
            }
            UiAction::ModalClosed(id) if *id == id("settings") => app.settings_open = false,
            UiAction::ListSelected { id: list, index } if *list == id("wl.list") => {
                app.selected = Some(*index);
            }
            UiAction::Command(command) => { /* run command */ }
            _ => {}
        }
    }
    out
}

// Register commands once, e.g. for the command palette (Ctrl+K) and global shortcuts:
// ui.register_command(CommandSpec::new("import", "Import data...").with_shortcut_str("Ctrl+Shift+I")?);
// ui.register_command(CommandSpec::new("save", "Save snapshot").with_shortcut_str("Ctrl+S")?);

// Rendering the frame (CPU reference path; the D3D11 path consumes the same DrawFrame):
// let mut renderer = Renderer::new();
// let mut bridge = RenderTextBridge::new(BorrowedTextRasterizer::new(text));
// let frame = renderer.build_frame(&out.display_list, out.size.0, out.size.1, out.clear, &mut bridge);
// let image = ochart_render::rasterize(&frame, out.size.0, out.size.1);
```

Application patterns:

- **App-owned values** (checkbox/switch state, selected tab/radio/dropdown option, text contents)
  are passed into the builder every frame. On interaction the toolkit emits a typed `UiAction`;
  apply it to your state and the next frame shows the new state.
- **Toolkit-owned effective values** (text edit buffer, numeric/slider/splitter value, virtual list
  selection and scroll offset) are stored in `Ui` for immediate feedback and read back with
  `ui.text_value(id)`, `ui.numeric_value(id)`, `ui.slider_value(id)`, `ui.splitter_size(id)`,
  `ui.list_selected(id)`, `ui.scroll_offset(id)`; `ui.set_text(id, text)`,
  `ui.ensure_text(id, initial)`, `ui.set_scroll_offset(id, offset)` synchronise from the app.
  A numeric/step/slider/splitter value is re-synchronised whenever the value passed by the app
  differs from the value it passed last frame.
- **Convenience queries** after the frame: `ui.clicked(id)`, `ui.changed(id)`,
  `ui.last_actions()`, `ui.focused()`, `ui.focus_visible()`, `ui.palette_open()`.
- **Overlays are declarative**: build a modal/context menu only while it should be open; the
  toolkit emits `ModalClosed(id)` / `Clicked(item)` and closes/hides it immediately for the rest of
  the frame. Stop building the modal in response to `ModalClosed` (if it is still built next frame
  it reopens). `ui.open_command_palette()` / `ui.close_command_palette()` and
  `ui.open_context_menu(menu_id, x, y)` (logical coordinates) open overlays programmatically.

## 3. API reference

### 3.1 `Ui` (persistent host, `ochart_ui::Ui`)

| Method | Description |
|---|---|
| `Ui::new()`, `Ui::with_theme(theme)`, `Default` | Dark theme by default. |
| `frame(FrameInput, impl FnOnce(&mut UiFrame)) -> UiOutput` | Runs build → route → paint for one frame. |
| `render_golden(&UiOutput, &mut Renderer, &mut dyn ochart_render::TextRasterizer) -> RgbaImage` | Convenience for CPU renders/tests (builds the frame and rasterizes). |
| `theme()`, `set_theme(Theme)`, `set_theme_kind(ThemeKind)` | Active design tokens. |
| `reduced_motion()`, `set_reduced_motion(bool)` | Spinner becomes a static busy indicator. |
| `text_scale()`, `set_text_scale(f32)` | Windows text scaling (0.5–4.0), multiplies physical font size and line-height tokens. |
| `commands()`, `commands_mut()`, `register_command(CommandSpec)`, `set_command_enabled(id, bool)`, `shortcut_for(id) -> Option<String>` | Command registry. |
| `clicked(id)`, `changed(id)`, `last_actions()` | Post-frame queries. |
| `text_value(id) -> Option<&str>`, `set_text(id, &str)`, `ensure_text(id, &str)` | Text/numeric edit buffers. `set_text` is a no-op when the text is unchanged. |
| `scroll_offset(id)`, `set_scroll_offset(id, f32)` | Scroll areas and virtual lists. |
| `splitter_size(id)`, `slider_value(id)`, `numeric_value(id)`, `list_selected(id)` | Effective widget values. |
| `focused()`, `focus_visible()`, `clear_focus()`, `palette_open()` | Focus and palette state; `clear_focus()` moves keyboard focus off any widget (for example after a canvas right-click) so single-key shortcuts fire again. |
| `open_command_palette()`, `close_command_palette()`, `open_context_menu(id, x, y)`, `close_popup()` | Overlay control. |

### 3.2 `FrameInput`, `UiOutput`, `UiAction`

```rust
pub struct FrameInput<'a> {
    pub bounds: Rect,                 // client area in PHYSICAL pixels
    pub events: &'a [InputEvent],     // platform events, in order
    pub clipboard: &'a mut dyn Clipboard,
    pub time_ms: i64,                 // monotonic frame time (caret, tooltip, toast, spinner)
    pub dpi_scale: f32,               // 1.0 = 96 DPI
    pub text: &'a mut dyn TextRasterizer, // measurement backend (must match the paint backend)
}

pub struct UiOutput {
    pub display_list: DisplayList,    // physical-pixel ochart_render items
    pub semantics: Vec<SemanticsNode>,// single root Window node
    pub actions: Vec<UiAction>,       // in event order
    pub clear: Color,                 // suggested clear colour (theme.surfaces.canvas)
    pub size: (u32, u32),             // physical size
    pub focused: Option<Id>,
    pub palette_open: bool,
    pub active_modal: Option<Id>,
}
// UiOutput helpers: semantics_root(), find(id), has_action(predicate).
```

`UiAction` variants: `Clicked(Id)`, `Toggled { id, value }`, `TextChanged { id, text }`,
`TextSubmitted { id, text }`, `TextCancelled { id, text }`, `TabSelected { id, index }`,
`RadioSelected { id, index }`, `DropdownSelected { id, index }`, `SliderChanged { id, value }`,
`NumericChanged { id, value }`, `ListSelected { id, index }`, `ListItemActivated { id, index }`,
`SplitterChanged { id, value }`, `Scroll { id, offset }`, `Command(String)`, `MenuClosed(Id)`,
`ModalClosed(Id)`, `ToastAction { toast, action }`, `ToastDismissed(Id)`.

### 3.3 Containers (`UiFrame`)

Containers are immediate: each method opens a layout frame, runs the closure and closes it.
Sizes are logical DIPs. `Fill` takes the available width/height; a `Row` distributes remaining width
to flex spacers (and to `Fill`-width children placed as the last child).

| Method | Layout |
|---|---|
| `stack(id, build)` | Overlay stack; children are placed at the stack origin. `Fill`-sized children (the default for containers such as `stack`, `column_fill`, `panel_fill`) receive the full stack area; auto-height widgets hug content. The stack fills its parent. |
| `column(id, build)` | Vertical, gap 8, fills width, hugs height. `column_gap(id, gap, build)`. |
| `column_fill(id, gap, build)` | Vertical, fills remaining height. `Fill`-height children consume the remaining height at placement time, so a fill-height child followed by a footer would push the footer out — use `page` for header/body/footer shells. |
| `page(id, gap, header, body, footer)` | App-shell page: `header` at the top, `footer` pinned to the bottom (measured first and reserved), `body` fills the space between them; children paint in header, body, footer order. |
| `row(id, build)`, `row_gap(id, gap, build)`, `row_centered(id, gap, build)` | Horizontal, fills width, hugs height; `row_centered` vertically centers children. |
| `grid(id, columns, gap, build)` | Equal-width columns, row-major, vertical gap 8/`gap`, hugs height. |
| `floating_row(id, FrameStyle, x, y, width, height, build)` | Absolute base-layer row at logical `(x, y)` with no layout footprint; painted in build order (above earlier shell/chart content) while its interactive children hit-test normally. Used for the draggable favourites toolbar. |
| `frame_box(id, FrameStyle, build)`, `frame_box_fill(id, FrameStyle, build)` | Generic fill/border/radius/padding/gap column. |
| `panel(id, build)`, `panel_fill(id, build)` | `bg.panel`, 1 DIP `border.default` (2 DIP in HC), radius 0, 12 DIP padding, 8 DIP gap. |
| `card(id, build)`, `card_fill(id, build)` | `bg.raised`, `radius.md`, border (2 DIP strong in HC), 12 DIP padding. |
| `toolbar(id, build)` | 40 DIP row, `bg.panel`, bottom divider, centered children, 8 DIP gaps. |
| `status_bar(id, build)` | 24 DIP row, `bg.panel`, top divider, centered children, 12 DIP gaps. |
| `scroll_area(id, build)` | Vertical scroll viewport filling its parent; wheel, scrollbar thumb drag, `set_scroll_offset`. 4 DIP gutter for focus rings. |
| `virtual_list(id, VirtualListConfig, build_row)` | Virtualized fixed-height rows (see 3.8). |
| `split_h(id, size, min, max, first, second)`, `split_v(..)` | Split view with a 6 DIP handle (8 DIP hit); `first` gets `size`, `second` fills the rest. |
| `tooltip(text, build)` | Transparent wrapper: after a 400 ms hover or keyboard-focus dwell shows a tooltip for the wrapped widgets. |
| `with_enabled(enabled, build)`, `disabled(build)` | Disables every widget inside (dimmed, skipped by focus, ignores input, `DISABLED` semantics). |
| `spacer()` | Flex spacer in a row (pushes following children right) or column/stack (consumes remaining space). `space(w, h)` fixed gap. |

`FrameStyle::new().fill(color).border(width, color).radius(r).padding(Insets).gap(g)`.

### 3.4 Widgets (`UiFrame`)

| Method | Behaviour |
|---|---|
| `label`, `label_secondary`, `label_muted`, `label_strong`, `label_ellipsis` | Body 13 DIP labels (wrapping; `label_ellipsis` truncates with `…`). |
| `caption`, `subheading` (15), `title` (18), `heading` (22), `mono` (Consolas 12) | Typography tokens. `styled_text(text, TypeToken, Color)` custom. |
| `button(id, label)`, `primary_button`, `danger_button`, `button_with_icon(id, icon, label)` | 28 DIP high, min width 72; click on release inside, Enter/Space when focused → `Clicked(id)`. |
| `icon_button(id, BuiltinIcon, accessible_name)` | 28×28 square; `name` is the accessible name (pair with `tooltip`). |
| `checkbox(id, checked, label)` | Click or Space → `Toggled { id, value: !checked }`. |
| `toggle(id, on, label)` | 32×18 pill switch (same `Toggled` action, `CHECKED` semantics). |
| `radio_group(id, options, selected)` | Vertical, 24 DIP rows; click or arrows/Home/End → `RadioSelected { id, index }`. |
| `tabs(id, tabs, selected)` | 32 DIP horizontal strip, min tab width 80; click or Left/Right/Home/End → `TabSelected { id, index }`. |
| `tabs_vertical(id, tabs, selected)` | Vertical tab list down the left: 32 DIP rows, min width 80, selected row filled with a 2 DIP accent bar on its left edge and a right divider (used by the Chart settings dialog). Same `TabList`/`Tab` semantics with `SELECTED` state, `TabSelected { id, index }` on click or Up/Down/Left/Right/Home/End. |
| `swatch(id, color, name, selected)` | 28×28 clickable colour swatch button: rounded chip with a border and a 2 DIP accent selection ring when `selected`; `name` is the accessible name (for example a preset's hex value), role `Button` + `SELECTED`, click/Space/Enter → `Clicked(id)`. Used by the colour picker preset grid. |
| `text_input(id, placeholder)`, `text_input_with(id, TextInputOptions)` | Single-line editor (see 3.6). `TextInputOptions::new(placeholder).label(..).width(..)/.fill()`. |
| `numeric_input(id, value)`, `numeric_input_with(id, value, NumericInputOptions)` | Text field + `-`/`+` buttons (24 DIP each) + Up/Down (Shift ×10) stepping, clamping, decimals, Enter commit, Esc revert, blur commit → `NumericChanged { id, value }`, `TextSubmitted`. |
| `dropdown(id, options, selected)`, `dropdown_with(id, options, selected, DropdownOptions)` | ComboBox + popup list; click/Space/Enter/Up/Down opens; arrows/Home/End navigate (disabled items skipped), Enter/Space/click selects → `DropdownSelected { id, index }`; Esc/outside click/Tab closes → `MenuClosed(id)`. |
| `slider(id, value, min, max, step)`, `slider_with(.., SliderOptions)` | 4 DIP track, knob; click/drag with pointer capture, arrows (Shift ×10), PageUp/Down ±10%, Home/End → `SliderChanged { id, value }`. The stored track rectangle follows layout compaction, modal centering and modal body scrolling, so sliders inside dialogs hit-test and paint at their visible position. |
| `menu_button(id, label, build_items)` | Button with popup menu; items declared with `menu_item(id, label, shortcut)`, `menu_item_with(id, MenuItemOptions)`, `menu_separator()`. Keyboard: Space/Enter/Down/Up open, Up/Down/Home/End navigate, Enter/Space activate → `Clicked(item_id)` (disabled items are skipped), Esc → `MenuClosed(id)`. |
| `context_menu(id, build_items)` | Popup menu without layout footprint; shown at logical `(x, y)` from `Ui::open_context_menu(id, x, y)`; same items and actions as menus. |
| `modal(id, title, build)`, `modal_with(id, ModalOptions, build)` | Overlay dialog (see 3.7). |
| `toast(id, ToastOptions)` | Bottom-right stack (max 3 visible, newest last). `ToastOptions::info/success/warning/error(title, message).action(id, label)`. |
| `empty_state(id, EmptyStateOptions)` | Centered 32 DIP icon, heading, wrapped hint and optional primary action button (`EmptyStateOptions::new(icon, title, hint).action(id, label)` — the button uses the raw `action` id). |
| `progress(id, fraction, label)` | Determinate 6 DIP bar + optional percentage label; semantics `ProgressBar`. |
| `spinner(id, label)` | 8-dot spinner, one revolution / 900 ms, static under `set_reduced_motion(true)`; semantics `ProgressBar` + `BUSY`. |
| `custom(width, height, paint)` / `custom_with_id(id, ..)` | Custom paint escape hatch (see 3.5). |

### 3.5 `Painter` (custom paint)

`ui.custom(width, height, |painter| { ... })` allocates a fixed logical area and runs the closure
during the build pass. Painter coordinates are logical DIPs relative to the area's top-left corner.
Items are stored widget-local (physical pixels relative to the widget origin) and offset by the
node's final laid-out rectangle at paint time, so custom art follows row flex/spacer distribution,
splitter resizes, `scroll_area` scrolling and modal centering/body scroll and is clipped by
scroll/modal clips. `painter.size()` returns `(width, height)` (the area size).

| Method | Description |
|---|---|
| `fill_rect(x, y, w, h, color)` | Filled rectangle. |
| `rounded_rect(x, y, w, h, radius, fill: Option<Color>, border: Option<(f32, Color)>)` | Rounded rectangle; border is inset. |
| `line(x1, y1, x2, y2, color, width)` | Line segment (logical). |
| `polyline(&[(f32, f32)], color, width, closed)` | Connected segments. |
| `polygon(&[(f32, f32)], fill: Option<Color>, stroke: Option<(f32, Color)>)` | Polygon fill/stroke. |
| `circle(cx, cy, r, fill, stroke)` | 24-gon circle. |
| `text(x, y, text, TypeToken, color)` | Single line using a typography token (physical size = DIP × dpi × text_scale). |
| `text_with(x, y, max_width: Option<f32>, text, token, color, TextAlign, wrap, ellipsis)` | Text with layout options. |
| `push_clip(x, y, w, h)` / `pop_clip()` | Widget-local clip stack (leftover clips are popped automatically). |

`BuiltinIcon` (28 vector icons on a 16-unit grid, drawn with `painter::paint_icon`): `Check`,
`Close`, `Plus`, `Minus`, `Search`, `ChevronDown/Up/Left/Right`, `Dots`, `Warning`, `Info`,
`Error`, `Success`, `Gear`, `Play`, `Pause`, `Eye`, `Lock`, `Bell`, `Refresh`, `SortAsc`, `SortDesc`,
`Trash`, `Edit`, `Folder`, `List`, `Chart`. `ui.theme() -> &Theme` exposes tokens for app art
(clone it before calling `custom` because `custom` borrows the builder mutably).

### 3.6 Text input editing

- **Focus**: click or Tab. Click places the caret (or extends the selection with Shift); drag
  selects; Shift+click extends from the existing selection/caret. Focused text/numeric inputs show
  a caret that blinks every 530 ms (solid for 500 ms after an edit) and the accent border.
- **Keys**: Left/Right (Ctrl = word), Home/End, Shift extends selection; Backspace/Delete (Ctrl =
  word); Ctrl+A select all; Ctrl+C copy; Ctrl+X cut; Ctrl+V paste (control characters and line
  breaks stripped for single-line fields); Ctrl+Z undo; Ctrl+Y / Ctrl+Shift+Z redo; Enter →
  `TextSubmitted { id, text }` (keeps focus); Esc reverts the buffer to the value recorded when
  focus was gained (or the committed numeric value for numeric inputs) and emits `TextCancelled`
  (plus `TextChanged` when the text changed). Undo history keeps 200 snapshots. Esc is only
  consumed when there is something to revert (an edit session recorded at focus time, or
  uncommitted numeric text): a second Esc without edits is not consumed, so inside a modal dialog
  the first Esc reverts the field and the next Esc closes the dialog; in the base layer it does
  nothing.
- **Text input events**: characters arrive as `InputEvent::TextInput`; `TextChanged { id, text }`
  is emitted for text inputs after every edit (not for numeric inputs, which emit `NumericChanged`
  on commit/step and `TextSubmitted` on Enter).
- **Synchronisation**: `ui.set_text(id, text)` overwrites the buffer when different (caret to end,
  undo cleared); `ui.ensure_text(id, text)` only initialises a missing buffer.
- **Numeric inputs**: only digits, `.`, `-`, `+` are accepted into the edit buffer; Up/Down step by
  `step` (Shift ×10); `+`/`-` buttons step by `step` (Shift ×10); values are clamped to
  `min..=max`; Enter commits (parsing the buffer, reverting to the committed value if invalid);
  losing focus commits the parsed value; Esc restores the committed value. Non-finite
  `NumericInputOptions::range` bounds fall back to the default range (-1e12..=1e12), reversed
  bounds are swapped and non-finite values clamp to the minimum (no panics).
- Long text scrolls horizontally so the caret stays visible; selection is drawn as accent-tinted
  rectangles; the placeholder is shown in `text.muted` while empty.

### 3.7 Modals, palette, tooltips, toasts, menus

- **Modal dialog**: built only while open. Renders `bg.scrim` over the window and a centered
  `bg.panel` with `radius.lg`, 1 DIP border (2 DIP `border.strong` in HC), 52 DIP header (title
  18 DIP semibold + 28×28 close button), body content padded 20×12. Height hugs content and is
  clamped to 85% of window height; overflowing bodies scroll with the wheel and show a scrollbar.
  Initial focus moves to the first focusable inside the dialog; Tab/Shift+Tab cycle inside it
  (focus trap); base widgets do not receive pointer or keyboard input, are hidden from the
  semantics tree and are dimmed by the scrim. Focused text and numeric inputs inside the dialog
  take all editing keys (typing, Backspace/Delete, arrows/Home/End, Ctrl+A/C/X/V/Z/Y, numeric
  Up/Down, Enter submit/commit); Escape reverts the field first if there is something to revert,
  otherwise Escape, the close button and scrim clicks close a `dismissible` dialog
  (`ModalOptions::dismissible(false)` disables all three) and emit `ModalClosed(id)`; focus is
  restored to the invoking widget (inside the outer dialog for nested modals, or the first
  focusable base control when the invoker disappeared). While a modal is open, global command
  shortcuts are suppressed. Dropdowns and menu buttons inside the dialog open their popup above
  the dialog (see Menus / dropdowns).
- **Command palette**: Ctrl+K (or `Ui::open_command_palette()`) opens a modal overlay: scrim,
  panel width `min(640, window - 48)` at 12% of window height (clamped 16–120), search row 44,
  `COMMANDS` section header 28, up to 8 result rows (36 DIP, scrolled window around the selection),
  footer 28 with key hints and result count. It lists enabled registered commands filtered by
  case-insensitive subsequence match on the label. Typing edits the query; Up/Down wrap, PageUp/Down
  move 8, Home/End jump, Enter runs (`UiAction::Command(id)`), Esc closes and restores focus, Tab
  stays in the input; while open no global shortcuts fire, and clicking a row or the scrim runs /
  closes. Empty results show `No commands match "<query>"` and footer `No results`. The palette
  input and results are exposed in semantics as `Window` → `TextInput` + `List`/`ListItem` + footer.
- **Shortcuts**: `Shortcut::parse("Ctrl+Shift+Z")` accepts `Ctrl`/`Control`, `Shift`, `Alt` and a
  final single character or named key (`Enter`, `Esc`, `Tab`, `Space`, `Backspace`, `Delete`,
  `Insert`, arrows, `Home`, `End`, `PageUp`, `PageDown`, `F1`–`F12`). Matching is exact on
  modifiers. A `CommandSpec` may carry alternative bindings for the same command via
  `with_extra_shortcut` / `with_extra_shortcut_str` (duplicates are ignored); the registry matches
  the primary or any alternative, `shortcut_for` reports the primary and `shortcut_hint()` joins
  all hints for the palette (`Del / Backspace`). Disabled commands neither match shortcuts nor
  appear in the palette. While a text or
  numeric input is focused only shortcuts with Ctrl, Alt or an F-key fire (single-key shortcuts are
  suppressed); editing chords (Ctrl+A/C/X/V/Z/Y) are consumed by the field first.
- **Tooltip**: shown for the first wrapper whose 400 ms dwell elapsed while hovered (pointer inside
  the wrapper bounds, no active capture/press) or while a descendant has keyboard focus; hidden on
  press, wheel, Escape, open popup/modal/palette. Suppression lasts for the event frame only; the
  400 ms dwell restarts on the next frame, so a focus-triggered tooltip reappears after Escape
  without pointer movement. `bg.raised`, `radius.md`, `border.strong`, padding 8×6, 12 DIP text
  wrapped to max width 280, centered below the target (flipped above when it would leave the
  window). Semantics `ToolTip` with the text.
- **Toast**: stacked bottom-right above the 24 DIP status strip (12 DIP offset, 360 DIP wide, max 3
  visible). `bg.raised`, `radius.md`, border (2 DIP strong in HC), 3 DIP status bar, status icon,
  title + wrapped message, optional action button. Info/success/warning dwell 5000 ms (8000 ms
  with an action) and pause while hovered with the pointer inside the window, preserving the
  remaining dwell when the pointer leaves; errors persist until the app stops building them.
  Expiry marks the toast dismissed (hidden from then on), emits `ToastDismissed(id)` and does not
  require app cooperation to hide; removing the toast for a frame and reusing the same id later
  restarts it fresh. Action buttons use press-and-release: `ToastAction { toast, action }` fires
  on release inside the action when the press started there (dragging off cancels), and clicks
  inside a toast are consumed before any layer underneath. Semantics: `Group` with
  `LIVE_POLITE` (errors `LIVE_ASSERTIVE`), title/message `Text` and optional action `Button`.
- **Menus / dropdowns**: popup panel `bg.raised`, `radius.md`, border (1 DIP default, 2 DIP strong
  in HC), 4 DIP padding, 28 DIP rows; menus include a check column, shortcut hints right-aligned
  and 9 DIP separators; danger items use `status.danger`, disabled items `text.disabled`.
  Dropdowns open below (above when out of room) and mark the selected option with a check glyph.
  Keyboard navigation covers all options, not just the visible window: Up/Down wrap over the full
  option range, Home/End jump to the first/last option and PageUp/PageDown move by one window,
  scrolling the visible window with the highlight; mouse hover only changes the highlight when the
  pointer actually moves, so keyboard navigation is never overridden by a stationary pointer.
  Menus opened from controls inside an active modal dialog stay open, render above the dialog,
  receive keyboard and pointer input before the dialog, and close with it silently; clicking
  outside the popup but inside the dialog closes only the popup (`MenuClosed`). Menu items are
  not windowed: a menu taller than the window is clamped to the window top but not scrollable.
  Popups owned by the base layer close silently when a modal opens.

### 3.8 Virtual list

`VirtualListConfig::new(row_height, item_count)` with `.overscan(n)` (default 4), `.selected(Option<usize>)`
and `.height(f32)` (default: fill remaining height). Only rows intersecting the viewport ± overscan
are built by the `build_row(index)` closure; each realized row is a 28/24 DIP row with 8 DIP
horizontal padding and 6 DIP right reserve for the overlay scrollbar. Clicking a row or using
Up/Down/PageUp/PageDown/Home/End/Enter updates the effective selection, emits `ListSelected` (and
`ListItemActivated` on Enter or double click within 400 ms) and scrolls it into view; the wheel and
scrollbar drag scroll (`Scroll { id, offset }`). Scrolling into view happens only when the
effective selection or the item count changes (or on the keyboard/click selection action itself),
so wheel and scrollbar scrolling persist with a selected row instead of snapping back. Rows are
keyed by index in ids (`list_id.derive("row#i")` for the row node and automatic ids inside it) and
content looks up by stable key; selection is stored as an index in the toolkit and passed by the
app in `selected`. Semantics: `List` with `ListItem` children for the visible rows only
(overscan rows that are fully clipped are not published; name from descendant labels, `SELECTED`
state, `Select`/`Invoke`/`Realize` actions).

### 3.9 Focus, keyboard and semantics

- **Focus order**: depth-first build order of focusable widgets (`Button`, `IconButton`, `Checkbox`,
  `Toggle`, `RadioGroup`, `Tabs`, `TextInput`, `NumericInput`, `Dropdown`, `Slider`, `VirtualList`,
  `Split`, `MenuButton`); disabled widgets are skipped. Tab / Shift+Tab move to the next / previous
  stop and wrap; Tab is handled before focused-widget keys (so it leaves text inputs and commits
  numeric edits). `ui.focus_visible()` is true when focus arrived by keyboard; only then is the
  dual focus ring drawn: 2 DIP `focus.inner` + 2 DIP `focus.ring` outside the widget bounds
  (`radius.sm` for controls, the switch pill for toggles, rounded for radio glyphs, 0..4 for
  tabs/splitters/rows). In HC themes `focus.inner` equals the panel surface so the visible
  indicator is the outer `focus.ring`. Text inputs still show caret/selection when focused by
  mouse.
- **Widget keys**: Enter/Space activate buttons, Space toggles checkboxes/switches, arrows/Home/End
  move radio groups, tabs, sliders, splitters; Left/Right/Up/Down resize splitters by 8 DIP (Shift
  32), Home/End clamp to min/max, Enter restores the default size; virtual lists support
  Up/Down/PageUp/PageDown/Home/End/Enter; dropdowns and menu buttons open with Space/Enter/Up/Down.
- **Semantics tree** (`UiOutput.semantics`, root `Window` "OChart"): `SemanticsNode { id, role,
  name, value, description, state: StateFlags, actions: Vec<SemanticsAction>, bounds: Rect, children }`.
  Roles: `Group`, `Window`, `Dialog`, `Button`, `CheckBox`, `RadioButton`, `TabList`, `Tab`,
  `TextInput`, `ComboBox`, `List`, `ListItem`, `ToolTip`, `Text`, `Heading`, `Slider`,
  `ProgressBar`, `ToolBar`, `StatusBar`, `Splitter`, `Menu`, `MenuItem`, `Pane`. State flags:
  `DISABLED`, `FOCUSABLE`, `FOCUSED`, `SELECTED`, `CHECKED`, `MIXED`, `EXPANDED`, `PRESSED`,
  `READONLY`, `REQUIRED`, `INVALID`, `BUSY`, `MODAL`, `LIVE_POLITE`, `LIVE_ASSERTIVE`. Actions:
  `Invoke`, `Toggle`, `Select`, `Expand`, `Collapse`, `SetValue`, `Increment`, `Decrement`,
  `Scroll`, `Focus`, `ShowContextMenu`, `Realize`. Bounds are physical pixels; fully clipped nodes
  report an empty rect. While a modal dialog or the command palette is open the base layer is
  hidden from the semantics tree (inert, matching input routing); with nested modals only the
  topmost active dialog is exposed, and a popup opened from inside it is listed after the dialog.
  Virtual lists publish only visible rows; fully clipped nodes report an empty rect.
  `SemanticsNode::find(id)`, `find_all(role, &mut out)`, `visit(..)`, `node_count()`.

### 3.10 Themes and tokens

`ochart_ui::theme::Theme` mirrors `docs/design/tokens.md` exactly: `surfaces`, `borders`, `text`,
`accent`, `focus`, `status`, `chart`, `feed`, `series[8]`, `fonts` (Segoe UI / Consolas system
fallback families), `type_scale` (`TypeToken::Caption..Heading`, `Mono`), `spacing`, `sizes`,
`radii`, `strokes`, `motion`. Four built-in palettes: `Theme::dark()`, `Theme::light()`,
`Theme::high_contrast_dark()`, `Theme::high_contrast_light()`; `ThemeKind::id()` returns
`"dark" | "light" | "hc_dark" | "hc_light"`. Unit tests compute WCAG 2.x contrast ratios for every
pair listed in `docs/design/accessibility.md` and fail below the recorded minimums (normal text
4.5:1, high-contrast text 7:1, non-text 3:1), and check that token values match the design tables.

`Theme::text_style(token, dpi_scale, text_scale)` gives the physical `ochart_text::TextStyle`;
`line_height(token, text_scale)` gives the logical line-height token. High-contrast themes use 2 DIP
outlines on panels, cards, raised overlays (menus, tooltips, palette, toasts, dialogs) and 2 DIP
candle strokes in app chart art; `Theme::is_high_contrast()` lets app painters adapt.

### 3.11 `RenderTextBridge`

```rust
use ochart_ui::text_bridge::{BorrowedTextRasterizer, RenderTextBridge};
let mut bridge = RenderTextBridge::new(BorrowedTextRasterizer::new(&mut dw_rasterizer));
let frame = renderer.build_frame(&out.display_list, out.size.0, out.size.1, out.clear, &mut bridge);
```

`RenderTextBridge<R: ochart_text::TextRasterizer>` implements `ochart_render::TextRasterizer` by
mapping `TextStyle`, `TextRasterizer::measure_line`, `rasterize_line`, metrics, rasterized
coverage and errors field-for-field. `BorrowedTextRasterizer::new(&mut r)` adapts a mutable borrow
so the same backend can measure during `Ui::frame` and paint in `Renderer::build_frame`.
`to_render_style` / `to_text_style` / `to_render_metrics` / `to_render_rasterized` are public for
custom pipelines. Clear the renderer text cache (`Renderer::clear_text_cache()`) when the text
scale or DPI changes.

## 4. Headless testing and goldens

`crates/ochart-ui/tests/common/mod.rs` provides a `Harness` (UI + test clipboard + queued synthetic
`InputEvent`s + logical coordinate helpers `click_at`, `mouse_move`, `wheel`, `key`, `text`,
`render_validated`) and a golden comparator. Integration suites:

- `tests/interaction.rs` — focus order, clicks, disabled states, icon buttons, checkbox/toggle/radio/
  tabs, slider, numeric input, dropdown, menu button/context menu, empty state, progress/spinner,
  custom painter, scroll area, virtual list (1000 rows, visible range + overscan), splitter
  drag/keyboard, tooltip dwell, toast dwell/actions, semantics roles/bounds, high-DPI scaling.
- `tests/text_input.rs` — typing, caret movement/hit-testing, Shift+arrows/drag/Shift+click
  selection, Ctrl+A/C/X/V, undo/redo, Enter/Escape, `set_text`/`ensure_text`, Tab/blur commit,
  Unicode and clipboard sanitising.
- `tests/overlays.rs` — modal initial focus/trap/Escape/restore, close button, scrim, non-dismissible
  modals, opener-disappears fallback, shortcut matching/suppression, command palette filtering,
  navigation, click, paging, programmatic open/close.
- `tests/regressions.rs` — regression tests for review findings: virtual-list
  wheel/scrollbar scrolling with a selected row, custom painter translation inside scrolled
  `scroll_area`s / rows with spacers / modals (centering and body scroll), non-finite numeric and
  splitter bounds, modal text/numeric editing and Escape revert-then-close, long dropdown keyboard
  navigation over 40 options, dropdowns and menus inside modals, semantics inertness under
  palette/nested modals, tooltip reappearing after Escape without mouse movement, batched
  slider/splitter keys, numeric caret hit-testing with horizontal scroll, focus loss releasing
  scrollbar capture, toast pause/reuse/press-release action, `page` layout and list-scoped row
  auto ids.
- `tests/goldens.rs` — 16 CPU goldens under `tests/goldens/` (`shell_dark`, `shell_light`,
  `shell_high_contrast_dark`, `shell_high_contrast_light`, `modal_dialog`, `command_palette`,
  `text_input_selection`, `tabs`, `dropdown_open`, `tooltip`, `virtual_list`, `toast`,
  `empty_state`, `menu`, `scroll_custom`, `modal_dropdown`) compared byte-for-byte and
  pixel-for-pixel. Regenerate intentionally with
  `OCHART_BLESS_GOLDENS=1 cargo test -p ochart-ui --test goldens --locked` and inspect every
  changed image.

The library unit tests cover ids, geometry, commands/shortcuts, text buffer editing/undo, text
bridge, painter, theme tokens/contrast and semantics helpers.

## 5. Deviations and known gaps (M3)

- **`FrameInput.text`**: the frame input carries the measurement rasterizer in addition to
  `bounds`/`events`/`clipboard`/`time_ms`/`dpi_scale`; without it layout cannot measure text with
  the same backend that paints.
- **Toolbar roving focus**: each toolbar control is its own Tab stop (no single-stop roving within
  toolbars). Radio groups, tabs, menus, the palette results and virtual lists already use single tab
  stops with internal arrow navigation.
- **Modal close button**: drawn and click-handled, but not a Tab stop; keyboard users close with
  Escape (content controls trap Tab focus; Escape in a focused text/numeric input reverts the field
  first). Documented in `UiFrame::modal`.
- **Long menus**: dropdown option lists scroll their window for keyboard navigation, but menus
  taller than the window are clamped without scrolling (no menu item windowing yet).
- **Fill-height layout**: eager single-pass layout gives a `Fill`-height child all remaining space
  at placement time; an app shell with a bottom bar must use `page(header, body, footer)` (or place
  the footer before a fill child manually) rather than a plain `column_fill`.
- **Command palette** lists registered commands only (no symbols/settings deep-link sections or
  `>`/`@`/`#` prefix modes yet; those belong to the app round, which can register symbol/setting
  entries as commands or extend the palette).
- **Context menus** open via `Ui::open_context_menu(id, x, y)`; right-click is not auto-wired to a
  menu (the OChart app wires chart right-click to its drawing context menu itself). Submenus, mnemonics (`Alt+F`), checkable toolbar toggles and IME candidate-window placement
  are not implemented (IME text commits through `TextInput` work).
- **Not in `ochart-ui`**: window chrome/caption hit zones and snap behaviour (platform/app), drag
  and drop, tree/list sections, colour/style pickers, damage-aware repaint (a full display list is
  emitted each frame; the renderer caches glyph bitmaps), system high-contrast colour mapping,
  animated overlay enter/exit transitions, tooltip fade and toast slide (reduced motion affects the
  spinner).
- **Font families**: the theme uses the safe system fallbacks `Segoe UI` and `Consolas` (the
  `ochart-text` constants) rather than the variable-font names, so Windows 10 and DirectWrite fall
  back deterministically. Numeric tabular figures are a DirectWrite shaping feature not yet enabled;
  numeric columns are right-aligned as the design allows.
- **Scrollbar visibility**: scrollbars are overlay-only and appear when the container is hovered,
  holds keyboard focus, is being dragged or scrolled within the last 1.2 s.
- **Text input undo** stores one snapshot per edit (no typing-run coalescing) and is bounded to 200
  entries; selection excludes the trailing newline for multi-line clipboard input (fields are
  single-line and strip line breaks on paste).
## 5. Drawing UX toolkit additions (issue #127)

`BuiltinIcon` gained OChart-native vector glyphs (`ArrowRight`, `Magnet`, `Keep`, `EyeOff`,
`Unlock`, `Ruler`, `Eraser`, `TextGlyph`, `Crosshair`, `Group`, `ZoomIn`, `Channel`, `Levels`,
`Gann`, `Shapes`, `Arrow`) drawn on the toolkit's 16-unit vector grid with `painter::paint_icon`;
the unit test in `painter.rs` covers every icon. No TradingView icons or assets are used.

`UiFrame::context_menu` is used declaratively for the 19 category tool flyouts and the Magnets,
Lock, Hide and Remove objects flyouts, with shortcut hints surfaced as menu-item accessibility
descriptions. `Ui::open_context_menu(id, x, y)` opens them programmatically from rail buttons, and
`UiAction::Clicked(item_id)` / `UiAction::MenuClosed(owner_id)` drive the app state.
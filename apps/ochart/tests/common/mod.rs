//! Shared headless harness for OChart integration tests: temporary workspaces, synthetic input,
//! deterministic frame timing and CPU image rendering.
#![allow(dead_code)]

pub mod mocks;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use ochart::app::App;
use ochart::ids;
use ochart::live_feed::AdapterProvider;
use ochart::state::{AppOptions, DEMO_END_TIME_MS};
use ochart::testkit::render_output_cpu;
use ochart_adapters::VenueAdapter;
use ochart_platform::{InputEvent, Key, Modifiers, MouseButton};
use ochart_render::RgbaImage;
use ochart_text::BitmapTextRasterizer;
use ochart_ui::{Id, SemanticsNode, UiOutput, id};

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Adapter provider without any live venue: demo-only tests stay hermetic now that app
/// startup prewarms live symbol catalogs in the background (no real network in tests).
struct NoVenueAdapters;

impl AdapterProvider for NoVenueAdapters {
    fn adapter(&self, _venue: &str) -> Option<Arc<dyn VenueAdapter>> {
        None
    }
}

/// Installs the no-live-venues provider unless the test supplied its own provider.
pub fn no_live_venues(mut options: AppOptions) -> AppOptions {
    if options.adapter_provider.is_none() {
        options.adapter_provider = Some(Arc::new(NoVenueAdapters));
    }
    options
}

/// Fixed deterministic clock: 2026-01-01 14:32:05 UTC.
pub const START_TIME_MS: i64 = DEMO_END_TIME_MS + 14 * 3_600_000 + 32 * 60_000 + 5_000;

/// Temporary directory removed on drop.
pub struct TestRoot {
    path: PathBuf,
}

impl TestRoot {
    /// Creates a fresh unique directory under the OS temporary folder.
    pub fn new() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let index = COUNTER.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join("ochart-app-tests").join(format!(
            "{}-{}-{}",
            std::process::id(),
            index,
            nanos
        ));
        std::fs::create_dir_all(&path).expect("create test root");
        Self { path }
    }

    /// Root directory path.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Workspace directory path.
    pub fn workspace_dir(&self) -> PathBuf {
        self.path.join("workspace")
    }

    /// Datasets directory path.
    pub fn datasets_dir(&self) -> PathBuf {
        self.path.join("datasets")
    }
}

impl Drop for TestRoot {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

/// Headless app harness at 1440x900, DPI 1.0 with queued synthetic input.
pub struct TestApp {
    pub app: App,
    pub events: Vec<InputEvent>,
    pub time_ms: i64,
    pub last: Option<UiOutput>,
}

impl TestApp {
    /// Launches a fresh app at 1440x900 with the given demo bar count and waits until ready.
    pub fn launch(root: &TestRoot, bars: usize) -> Self {
        let options = no_live_venues(AppOptions::headless(root.path()).with_demo_bars(bars));
        let app = App::open(options).expect("open headless app");
        let mut harness = Self::from_app(app, 1440, 900, 1.0);
        harness.wait_ready();
        harness
    }

    /// Launches with explicit options (hook/platform/clipboard) built from `root`.
    pub fn launch_with(_root: &TestRoot, options: AppOptions) -> Self {
        let app = App::open(no_live_venues(options)).expect("open headless app");
        let mut harness = Self::from_app(app, 1440, 900, 1.0);
        harness.wait_ready();
        harness
    }

    /// Wraps an already opened app.
    pub fn from_app(app: App, width: u32, height: u32, dpi: f32) -> Self {
        let mut harness = Self {
            app,
            events: Vec::new(),
            time_ms: START_TIME_MS,
            last: None,
        };
        harness.app.set_viewport(width, height, dpi);
        harness.frame();
        harness
    }

    /// Runs one frame with queued events.
    pub fn frame(&mut self) {
        let events = std::mem::take(&mut self.events);
        let mut text = BitmapTextRasterizer::new();
        let out = self.app.frame(&events, self.time_ms, &mut text);
        self.last = Some(out);
    }

    /// Runs `count` frames without input.
    pub fn frame_n(&mut self, count: usize) {
        for _ in 0..count {
            self.frame();
        }
    }

    /// Advances the deterministic wall clock.
    pub fn advance_ms(&mut self, ms: i64) {
        self.time_ms += ms;
    }

    /// Frame loop waiting until the workspace is loaded and no worker jobs are pending.
    pub fn wait_ready(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            self.frame();
            if self.app.is_ready() {
                self.frame();
                return;
            }
            if Instant::now() > deadline {
                panic!(
                    "app did not become ready: pending jobs={} load0={:?}",
                    self.app.pending_jobs(),
                    self.app.pane_load_state(0)
                );
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Renders frames until the background persistence worker has acknowledged every queued
    /// save/snapshot and the status strip shows `Autosave: Saved`.
    pub fn wait_saved(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            self.frame();
            if !self.app.persistence_pending()
                && *self.app.autosave_state() == ochart::state::AutosaveState::Saved
            {
                self.frame();
                return;
            }
            if Instant::now() > deadline {
                panic!(
                    "persistence did not finish: pending={} state={:?}",
                    self.app.persistence_pending(),
                    self.app.autosave_state()
                );
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Polls frames until `predicate` holds or panics after `timeout`.
    pub fn wait_until(&mut self, timeout: Duration, mut predicate: impl FnMut(&TestApp) -> bool) {
        let deadline = Instant::now() + timeout;
        loop {
            self.frame();
            if predicate(self) {
                self.frame();
                return;
            }
            if Instant::now() > deadline {
                panic!("condition not met within {timeout:?}");
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Returns the latest UI output.
    pub fn output(&self) -> &UiOutput {
        self.last.as_ref().expect("frame rendered")
    }

    /// Returns a semantics node from the latest frame, or None.
    pub fn node(&self, widget: Id) -> Option<SemanticsNode> {
        self.last.as_ref().and_then(|out| out.find(widget)).cloned()
    }

    /// Waits (by rendering frames) until the widget id exists in semantics.
    pub fn ensure_node(&mut self, widget: Id) -> SemanticsNode {
        if self.last.is_none() {
            self.frame();
        }
        if let Some(node) = self.node(widget) {
            return node;
        }
        for _ in 0..4 {
            self.frame();
            if let Some(node) = self.node(widget) {
                return node;
            }
        }
        panic!("widget {widget} not present in semantics");
    }

    /// Concatenates all semantics names and values from the latest frame.
    pub fn semantics_text(&self) -> String {
        let mut text = String::new();
        if let Some(out) = &self.last
            && let Some(root) = out.semantics_root()
        {
            root.visit(&mut |node| {
                text.push_str(&node.name);
                text.push('\n');
                if let Some(value) = &node.value {
                    text.push_str(value);
                    text.push('\n');
                }
            });
        }
        text
    }

    /// Counts semantics nodes whose name equals `name` exactly.
    pub fn count_named(&self, name: &str) -> usize {
        let mut count = 0usize;
        if let Some(out) = &self.last
            && let Some(root) = out.semantics_root()
        {
            root.visit(&mut |node| {
                if node.name == name {
                    count += 1;
                }
            });
        }
        count
    }

    /// Queues a pointer move (physical pixels).
    pub fn mouse_move(&mut self, x: f32, y: f32) {
        self.events.push(InputEvent::MouseMove { x, y });
    }

    /// Queues a left mouse press.
    pub fn mouse_down(&mut self, x: f32, y: f32) {
        self.events.push(InputEvent::MouseDown {
            button: MouseButton::Left,
            x,
            y,
            modifiers: Modifiers::NONE,
        });
    }

    /// Queues a left mouse release.
    pub fn mouse_up(&mut self, x: f32, y: f32) {
        self.events.push(InputEvent::MouseUp {
            button: MouseButton::Left,
            x,
            y,
            modifiers: Modifiers::NONE,
        });
    }

    /// Queues a left mouse press with modifiers.
    pub fn mouse_down_mods(&mut self, x: f32, y: f32, modifiers: Modifiers) {
        self.events.push(InputEvent::MouseDown {
            button: MouseButton::Left,
            x,
            y,
            modifiers,
        });
    }

    /// Queues a left mouse release with modifiers.
    pub fn mouse_up_mods(&mut self, x: f32, y: f32, modifiers: Modifiers) {
        self.events.push(InputEvent::MouseUp {
            button: MouseButton::Left,
            x,
            y,
            modifiers,
        });
    }

    /// Left-drags from `from` to `to` in three rendered frames (press, moves, release).
    pub fn drag(&mut self, from: (f32, f32), to: (f32, f32), modifiers: Modifiers) {
        self.events.push(InputEvent::MouseMove {
            x: from.0,
            y: from.1,
        });
        self.frame();
        self.mouse_down_mods(from.0, from.1, modifiers);
        self.frame();
        for step in 1..=4 {
            let t = step as f32 / 4.0;
            self.events.push(InputEvent::MouseMove {
                x: from.0 + (to.0 - from.0) * t,
                y: from.1 + (to.1 - from.1) * t,
            });
            self.frame();
        }
        self.mouse_up_mods(to.0, to.1, modifiers);
        self.frame();
        self.frame();
    }

    /// Ctrl+click at physical `(x, y)` (multi-selection toggle).
    pub fn ctrl_click_at(&mut self, x: f32, y: f32) {
        let ctrl = Modifiers::NONE.with_ctrl();
        self.mouse_move(x, y);
        self.mouse_down_mods(x, y, ctrl);
        self.mouse_up_mods(x, y, ctrl);
        self.frame();
        self.frame();
    }

    /// Queues a modifier-state change (Ctrl/Shift/Alt press or release) and renders two frames.
    pub fn modifiers_changed(&mut self, modifiers: Modifiers) {
        self.events.push(InputEvent::ModifiersChanged(modifiers));
        self.frame();
        self.frame();
    }

    /// Queues a raw pointer move and renders one frame.
    pub fn mouse_move_frame(&mut self, x: f32, y: f32) {
        self.mouse_move(x, y);
        self.frame();
    }

    /// Queues a mouse wheel event at physical `(x, y)`.
    pub fn wheel_event(&mut self, x: f32, y: f32, delta_y: f32) {
        self.events.push(InputEvent::Wheel {
            x,
            y,
            delta_x: 0.0,
            delta_y,
            modifiers: Modifiers::NONE,
        });
    }

    /// Full left click at physical `(x, y)` followed by two frames.
    pub fn click_at(&mut self, x: f32, y: f32) {
        self.mouse_move(x, y);
        self.mouse_down(x, y);
        self.mouse_up(x, y);
        self.frame();
        self.frame();
    }

    /// Clicks the center of the semantics bounds of `widget`.
    pub fn click_id(&mut self, widget: Id) {
        let node = self.ensure_node(widget);
        let cx = node.bounds.x + node.bounds.w * 0.5;
        let cy = node.bounds.y + node.bounds.h * 0.5;
        self.click_at(cx, cy);
    }

    /// Clicks inside the semantics bounds of `widget` at relative fractions `(fx, fy)`
    /// (`0.0` = left/top edge, `1.0` = right/bottom edge).
    pub fn click_id_at(&mut self, widget: Id, fx: f32, fy: f32) {
        let node = self.ensure_node(widget);
        let x = node.bounds.x + node.bounds.w * fx;
        let y = node.bounds.y + node.bounds.h * fy;
        self.click_at(x, y);
    }

    /// Opens the grouped timeframe menu and applies `timeframe` through the custom interval
    /// textbox (P3-07), matching real keyboard entry.
    pub fn choose_timeframe(&mut self, timeframe: ochart_core::Timeframe) {
        if self.app.timeframe_menu_open() {
            self.key(Key::Escape);
        }
        self.click_id(ids::top_timeframe());
        self.set_text_input(ids::tf_search_input(), &timeframe.display_code());
        self.key(Key::Enter);
    }

    /// Opens a dropdown and selects the option with `index`.
    pub fn choose_dropdown(&mut self, dropdown: Id, index: usize) {
        self.click_id(dropdown);
        let option = dropdown.child(&format!("option#{index}"));
        self.click_id(option);
    }

    /// Switches the active pane to the venue at `index` in the former toolbar order
    /// (`0` = DEMO, then `venue_catalog` order). The venue dropdown was replaced by the
    /// single ticker button and centred symbol search popup.
    pub fn choose_venue(&mut self, index: usize) -> String {
        let code = if index == 0 {
            String::from("DEMO")
        } else {
            self.app
                .venue_catalog()
                .get(index - 1)
                .map(|info| info.code.clone())
                .unwrap_or_else(|| panic!("venue index {index} out of range"))
        };
        let _ = self.app.set_pane_venue(&code);
        self.frame();
        self.frame();
        code
    }

    /// Opens the centred symbol search popup by clicking the single top-bar ticker button.
    pub fn open_ticker_search(&mut self) {
        self.click_id(ids::top_ticker());
        assert!(
            self.app.symbol_search_open(),
            "ticker button opens symbol search"
        );
    }

    /// Selects `symbol` on `venue` through the centred symbol search popup.
    pub fn search_select_symbol(&mut self, venue: &str, symbol: &str) {
        self.open_ticker_search();
        self.set_text_input(ids::symbol_search_input(), symbol);
        let rows = self.app.symbol_search_rows().to_vec();
        let needle = symbol.to_ascii_lowercase();
        let index = rows
            .iter()
            .position(|row| {
                row.primary_hit().is_some_and(|hit| {
                    hit.venue.eq_ignore_ascii_case(venue)
                        && hit.symbol.symbol().to_ascii_lowercase().contains(&needle)
                })
            })
            .unwrap_or_else(|| panic!("no popup row for {venue}:{symbol}"));
        assert!(
            index < 40,
            "popup result row must be in the virtualised window: {index}"
        );
        self.click_id(ids::symbol_search_list().child(&format!("item#{index}")));
        assert!(
            !self.app.symbol_search_open(),
            "popup closes after a row is selected"
        );
    }

    /// Queues a key press/release with modifiers and renders two frames.
    pub fn key_mods(&mut self, key: Key, modifiers: Modifiers) {
        self.events.push(InputEvent::KeyDown {
            key,
            modifiers,
            repeat: false,
        });
        self.events.push(InputEvent::KeyUp { key, modifiers });
        self.frame();
        self.frame();
    }

    /// Queues a key press without modifiers.
    pub fn key(&mut self, key: Key) {
        self.key_mods(key, Modifiers::NONE);
    }

    /// Queues committed text input.
    pub fn type_text(&mut self, text: &str) {
        self.events.push(InputEvent::TextInput(text.to_owned()));
        self.frame();
        self.frame();
    }

    /// Focuses a text input and replaces its content with `text`.
    pub fn set_text_input(&mut self, widget: Id, text: &str) {
        self.click_id(widget);
        self.events.push(InputEvent::KeyDown {
            key: Key::Char('a'),
            modifiers: Modifiers::NONE.with_ctrl(),
            repeat: false,
        });
        self.events.push(InputEvent::KeyUp {
            key: Key::Char('a'),
            modifiers: Modifiers::NONE.with_ctrl(),
        });
        self.events.push(InputEvent::TextInput(text.to_owned()));
        self.frame();
        self.frame();
    }

    /// Renders the last UI output on the CPU reference rasterizer with the bitmap font.
    pub fn render(&self) -> RgbaImage {
        render_output_cpu(self.output())
    }

    /// Convenience `id` re-export used by tests.
    pub fn id(name: &str) -> Id {
        id(name)
    }
}

impl Drop for TestApp {
    fn drop(&mut self) {
        self.app.shutdown();
    }
}

/// Checks a semantics node's description/help text contains `needle`.
pub fn node_text(node: &SemanticsNode) -> String {
    let mut text = node.name.clone();
    if let Some(value) = &node.value {
        text.push(' ');
        text.push_str(value);
    }
    text
}

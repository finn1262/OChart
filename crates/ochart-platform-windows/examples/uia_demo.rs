//! Interactive UI Automation demo window for manual and scripted verification.
//!
//! Creates a real OChart window, attaches a UiaBridge, projects a sample tree (buttons, text
//! input, checkbox, tabs, list, combo box) and applies the actions that arrive through UI
//! Automation. Run it, then inspect the window with any UIA client (for example PowerShell's
//! UIAutomationClient assembly or Accessibility Insights).
//!
//! Usage: cargo run -p ochart-platform-windows --example uia_demo -- [--seconds N] [--title T]
//!
//! The first stdout line is READY HWND=<decimal handle>; every received action is printed as
//! ACTION node=<id> action=<name> value=<text>, and the process exits after the requested
//! duration (default 20 seconds) or when the window receives WM_CLOSE.

use std::io::Write;
use std::time::{Duration, Instant};

use ochart_platform::WindowOptions;
use ochart_platform::uia::{UiaAction, UiaActionRequest, UiaNode, UiaRect, UiaRole, UiaTree};
use ochart_platform_windows::{UiaBridge, WindowsWindow};

const ROOT: u64 = 1;
const SAVE: u64 = 2;
const SYMBOL: u64 = 3;
const STATUS: u64 = 4;
const GRID: u64 = 5;
const TAB_LIST: u64 = 6;
const TAB_GENERAL: u64 = 7;
const TAB_APPEARANCE: u64 = 8;
const TAB_ALERTS: u64 = 9;
const WATCHLIST: u64 = 10;
const ROW_BTC: u64 = 11;
const ROW_ETH: u64 = 12;
const ROW_SOL: u64 = 13;
const TIMEFRAME: u64 = 14;
const DISABLED: u64 = 15;

struct DemoState {
    symbol: String,
    timeframe: String,
    grid: bool,
    active_tab: u64,
    selected_row: u64,
    save_count: u32,
    actions: u32,
    focus: Option<u64>,
}

impl DemoState {
    fn new() -> Self {
        Self {
            symbol: "BTCUSD".to_owned(),
            timeframe: "1m".to_owned(),
            grid: true,
            active_tab: TAB_GENERAL,
            selected_row: ROW_BTC,
            save_count: 0,
            actions: 0,
            focus: Some(SAVE),
        }
    }

    fn tree(&self) -> UiaTree {
        let tab = |id: u64, name: &str, x: f32| {
            UiaNode::new(
                id,
                Some(TAB_LIST),
                UiaRole::Tab,
                name,
                UiaRect::new(x, 70.0, 130.0, 32.0),
            )
            .with_action(UiaAction::Select)
            .with_selected(self.active_tab == id)
            .with_focusable(true)
        };
        let row = |id: u64, name: &str, price: &str, y: f32| {
            UiaNode::new(
                id,
                Some(WATCHLIST),
                UiaRole::ListItem,
                name,
                UiaRect::new(24.0, y, 360.0, 32.0),
            )
            .with_value(price)
            .with_action(UiaAction::Select)
            .with_selected(self.selected_row == id)
            .with_focusable(true)
        };
        let status_name = if self.save_count == 0 {
            "Ready".to_owned()
        } else {
            format!("Saved {} time(s)", self.save_count)
        };
        let nodes = vec![
            UiaNode::new(
                ROOT,
                None,
                UiaRole::Window,
                "OChart UIA Demo",
                UiaRect::new(0.0, 0.0, 820.0, 560.0),
            ),
            UiaNode::new(
                SAVE,
                Some(1),
                UiaRole::Button,
                "Save",
                UiaRect::new(24.0, 20.0, 96.0, 32.0),
            )
            .with_description("Ctrl+S")
            .with_action(UiaAction::Invoke)
            .with_focusable(true)
            .with_focused(self.focus == Some(SAVE)),
            UiaNode::new(
                SYMBOL,
                Some(1),
                UiaRole::TextInput,
                "Symbol",
                UiaRect::new(140.0, 20.0, 180.0, 32.0),
            )
            .with_value(self.symbol.clone())
            .with_action(UiaAction::SetValue)
            .with_focusable(true)
            .with_focused(self.focus == Some(SYMBOL)),
            UiaNode::new(
                STATUS,
                Some(1),
                UiaRole::Text,
                status_name,
                UiaRect::new(340.0, 20.0, 300.0, 32.0),
            ),
            UiaNode::new(
                GRID,
                Some(1),
                UiaRole::CheckBox,
                "Show grid",
                UiaRect::new(24.0, 120.0, 200.0, 28.0),
            )
            .with_action(UiaAction::Toggle)
            .with_checked(self.grid)
            .with_focusable(true)
            .with_focused(self.focus == Some(GRID)),
            UiaNode::new(
                TAB_LIST,
                Some(1),
                UiaRole::TabList,
                "Settings sections",
                UiaRect::new(20.0, 66.0, 420.0, 40.0),
            ),
            tab(TAB_GENERAL, "General", 24.0),
            tab(TAB_APPEARANCE, "Appearance", 158.0),
            tab(TAB_ALERTS, "Alerts", 292.0),
            UiaNode::new(
                WATCHLIST,
                Some(1),
                UiaRole::List,
                "Watchlist",
                UiaRect::new(20.0, 166.0, 368.0, 108.0),
            ),
            row(ROW_BTC, "BTCUSDT", "64,118.0", 168.0),
            row(ROW_ETH, "ETHUSDT", "3,120.5", 200.0),
            row(ROW_SOL, "SOLUSDT", "142.30", 232.0),
            UiaNode::new(
                TIMEFRAME,
                Some(1),
                UiaRole::ComboBox,
                "Timeframe",
                UiaRect::new(420.0, 120.0, 140.0, 32.0),
            )
            .with_value(self.timeframe.clone())
            .with_action(UiaAction::SetValue)
            .with_focusable(true),
            UiaNode::new(
                DISABLED,
                Some(1),
                UiaRole::Button,
                "Disabled action",
                UiaRect::new(420.0, 20.0, 140.0, 32.0),
            )
            .with_action(UiaAction::Invoke)
            .with_enabled(false),
        ];
        UiaTree::with_focused(nodes, self.focus).expect("demo tree is valid")
    }

    fn apply(&mut self, request: &UiaActionRequest) {
        self.actions += 1;
        match (request.node_id, request.action) {
            (SAVE, UiaAction::Invoke) => self.save_count += 1,
            (SYMBOL, UiaAction::SetValue) => {
                if let Some(value) = &request.value {
                    self.symbol = value.clone();
                }
            }
            (TIMEFRAME, UiaAction::SetValue) => {
                if let Some(value) = &request.value {
                    self.timeframe = value.clone();
                }
            }
            (GRID, UiaAction::Toggle) => self.grid = !self.grid,
            (TAB_GENERAL | TAB_APPEARANCE | TAB_ALERTS, UiaAction::Select) => {
                self.active_tab = request.node_id;
            }
            (ROW_BTC | ROW_ETH | ROW_SOL, UiaAction::Select) => {
                self.selected_row = request.node_id;
            }
            (_, UiaAction::Focus) => self.focus = Some(request.node_id),
            _ => {}
        }
    }
}

fn main() {
    let mut seconds = 20u64;
    let mut title = "OChart UIA Demo".to_owned();
    let mut args = std::env::args().skip(1);
    while let Some(argument) = args.next() {
        match argument.as_str() {
            "--seconds" => {
                if let Some(value) = args.next().and_then(|text| text.parse().ok()) {
                    seconds = value;
                }
            }
            "--title" => {
                if let Some(value) = args.next() {
                    title = value;
                }
            }
            other => {
                eprintln!("ignoring unknown argument {other:?}");
            }
        }
    }

    let options = WindowOptions::overlapped(&title, 820, 560);
    let mut window = WindowsWindow::create(&options).expect("demo window is created");
    let bridge = UiaBridge::attach(window.raw_handle()).expect("UIA bridge attaches");
    let mut state = DemoState::new();
    bridge
        .update_tree(state.tree())
        .expect("demo tree is valid");
    println!("READY HWND={}", window.raw_handle());
    let _ = std::io::stdout().flush();

    let started = Instant::now();
    let mut close_requested = false;
    while !close_requested && started.elapsed() < Duration::from_secs(seconds) {
        for event in window.pump_events() {
            if matches!(event, ochart_platform::InputEvent::CloseRequested) {
                close_requested = true;
            }
        }
        let requests = bridge.poll_actions();
        if !requests.is_empty() {
            for request in &requests {
                let value = request.value.as_deref().unwrap_or("-");
                println!(
                    "ACTION node={} action={} value={value}",
                    request.node_id,
                    request.action.as_str()
                );
                state.apply(request);
            }
            let _ = std::io::stdout().flush();
            if let Err(error) = bridge.update_tree(state.tree()) {
                eprintln!("demo tree update failed: {error}");
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    println!("EXIT actions={} saves={}", state.actions, state.save_count);
    let _ = std::io::stdout().flush();
    drop(bridge);
}

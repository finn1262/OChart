//! Deterministic fixtures and temporary directories shared by unit tests.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::workspace::{
    AlertCondition, AlertRecord, DatasetRecord, Drawing, DrawingAnchor, DrawingStyle, Layout,
    LineStyle, Pane, Preferences, SeriesRef, SettingValue, StudyInstance, Theme, Watchlist,
    WorkspaceDocument,
};

static NEXT_DIR_ID: AtomicU64 = AtomicU64::new(0);

/// Self-cleaning temporary directory under the system temp folder.
pub(crate) struct TempDir {
    path: PathBuf,
}

impl TempDir {
    /// Creates a fresh empty directory with a unique name.
    pub(crate) fn new(label: &str) -> Self {
        let id = NEXT_DIR_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "ochart-storage-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temporary test directory");
        Self { path }
    }

    /// Returns the directory path.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// Returns a path inside the directory.
    pub(crate) fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Builds a fully populated, valid workspace document exercising every schema section.
pub(crate) fn sample_document() -> WorkspaceDocument {
    let majors = SeriesRef {
        symbol: "BTCUSDT".into(),
        venue: Some("binance".into()),
        timeframe: "1m".into(),
        dataset_id: None,
        ..SeriesRef::default()
    };
    let eth = SeriesRef {
        symbol: "ETHUSDT".into(),
        venue: Some("binance".into()),
        timeframe: "5m".into(),
        dataset_id: None,
        ..SeriesRef::default()
    };
    let local_sol = SeriesRef {
        symbol: "SOLUSDT".into(),
        venue: None,
        timeframe: "1h".into(),
        dataset_id: Some("ds-sol".into()),
        ..SeriesRef::default()
    };

    let main_layout = Layout {
        id: "main".into(),
        name: "Main".into(),
        active_pane: 1,
        panes: vec![
            Pane {
                id: "price".into(),
                title: Some("BTCUSDT".into()),
                series: Some(majors.clone()),
            },
            Pane {
                id: "indicator".into(),
                title: None,
                series: Some(eth.clone()),
            },
        ],
    };
    let scalp_layout = Layout {
        id: "scalp".into(),
        name: "Scalp".into(),
        active_pane: 0,
        panes: vec![Pane {
            id: "solo".into(),
            title: None,
            series: Some(local_sol.clone()),
        }],
    };

    let mut sma_settings = BTreeMap::new();
    sma_settings.insert("length".into(), SettingValue::Int(20));
    sma_settings.insert("source".into(), SettingValue::Text("close".into()));
    sma_settings.insert("smooth".into(), SettingValue::Bool(true));
    sma_settings.insert("scale".into(), SettingValue::Float(1.5));

    WorkspaceDocument {
        schema_version: 1,
        preferences: Preferences {
            theme: Theme::Light,
            timezone: "America/New_York".into(),
            show_grid: false,
            show_crosshair: true,
            snap_to_ohlc: true,
            default_timeframe: "5m".into(),
            ui_scale: 1.25,
            font_size_px: 14.0,
            recent_symbols: vec!["BTCUSDT".into(), "ETHUSDT".into(), "SOLUSDT".into()],
        },
        watchlists: vec![
            Watchlist {
                id: "majors".into(),
                name: "Majors".into(),
                entries: vec![majors.clone(), eth.clone()],
            },
            Watchlist {
                id: "alts".into(),
                name: "Alts".into(),
                entries: vec![local_sol],
            },
        ],
        layouts: vec![main_layout, scalp_layout],
        active_layout: Some("main".into()),
        studies: vec![
            StudyInstance {
                id: "study-sma".into(),
                indicator_id: "sma".into(),
                layout_id: Some("main".into()),
                pane_id: Some("price".into()),
                label: Some("SMA 20".into()),
                visible: true,
                settings: sma_settings,
            },
            StudyInstance {
                id: "study-rsi".into(),
                indicator_id: "builtin.rsi".into(),
                layout_id: Some("main".into()),
                pane_id: None,
                label: None,
                visible: false,
                settings: BTreeMap::new(),
            },
            StudyInstance {
                id: "study-macd".into(),
                indicator_id: "macd".into(),
                layout_id: None,
                pane_id: None,
                label: None,
                visible: true,
                settings: BTreeMap::new(),
            },
        ],
        drawings: vec![
            Drawing {
                id: "drawing-trend".into(),
                tool: "trend_line".into(),
                layout_id: Some("main".into()),
                pane_id: Some("price".into()),
                venue: Some("DEMO".into()),
                symbol: Some("BTCUSD".into()),
                anchors: vec![
                    DrawingAnchor {
                        time_ms: 1_700_000_000_000,
                        price: 42_000.5,
                    },
                    DrawingAnchor {
                        time_ms: 1_700_086_400_000,
                        price: 43_250.25,
                    },
                ],
                style: DrawingStyle {
                    color: [255, 200, 0, 255],
                    fill: Some([255, 200, 0, 40]),
                    line_width: 2.0,
                    line_style: LineStyle::Dashed,
                    show_labels: true,
                    stroke_alpha: 180,
                    fill_alpha: 40,
                    font_size_px: 14.0,
                },
                text: Some("Ascending trend\nline".into()),
                visible: true,
                locked: false,
                created_at_ms: 1_700_000_000_000,
                ..Drawing::default()
            },
            Drawing {
                id: "drawing-horizontal".into(),
                tool: "horizontal_line".into(),
                layout_id: None,
                pane_id: None,
                venue: None,
                symbol: None,
                anchors: vec![DrawingAnchor {
                    time_ms: 1_700_000_000_000,
                    price: 70_000.0,
                }],
                style: DrawingStyle::default(),
                text: None,
                visible: false,
                locked: true,
                created_at_ms: 1_700_000_100_000,
                ..Drawing::default()
            },
        ],
        alerts: vec![
            AlertRecord {
                id: "alert-above".into(),
                name: "BTC breaks 70k".into(),
                series: majors,
                condition: AlertCondition::PriceCrossAbove { price: 70_000.0 },
                enabled: true,
                once: true,
                note: Some("Watch the weekly close".into()),
                created_at_ms: 1_700_000_200_000,
                ..AlertRecord::default()
            },
            AlertRecord {
                id: "alert-below".into(),
                name: "ETH loses 2.5k".into(),
                series: eth,
                condition: AlertCondition::PriceCrossBelow { price: 2_500.0 },
                enabled: false,
                once: false,
                note: None,
                created_at_ms: 1_700_000_300_000,
                ..AlertRecord::default()
            },
        ],
        datasets: vec![DatasetRecord {
            id: "ds-sol".into(),
            name: "SOL 1h import".into(),
            symbol: Some("SOLUSDT".into()),
            venue: Some("binance".into()),
            timeframe: "1h".into(),
            path: "datasets/sol_1h.ochb".into(),
            bar_count: 10_000,
            first_time_ms: Some(1_600_000_000_000),
            last_time_ms: Some(1_700_000_000_000),
            imported_at_ms: 1_700_000_400_000,
            source: Some("sol-1h.csv".into()),
            checksum_sha256: Some(
                "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".into(),
            ),
        }],
    }
}

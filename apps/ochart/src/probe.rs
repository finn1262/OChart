//! Injected work hooks used to prove that heavy data work never runs on the UI thread.
//!
//! Application data jobs (deterministic demo history generation, quote sampling, CSV/JSON
//! imports, dataset loads, workspace persistence, study computation/swarm runs, PNG renders and
//! export file writes) run on dedicated worker threads. Every job calls a [`WorkHook`] before
//! touching the data layer. The production app installs [`NoopHook`]; tests install a
//! [`BlockingProbe`] that records the calling thread for every job so a regression that moves
//! work onto the UI thread fails the test.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::ThreadId;

/// Kind of background work reported to a [`WorkHook`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WorkKind {
    /// Deterministic demo history generation for a chart pane.
    History,
    /// Watchlist quote sampling.
    Quotes,
    /// CSV or JSON import and dataset save.
    Import,
    /// Import preview/validation on the background worker.
    ImportPreview,
    /// Loading an imported `.ochb` dataset into a pane.
    Dataset,
    /// Workspace journal/snapshot/preferences/export/import file work.
    Persistence,
    /// Indicator computation (runtime or compute swarm).
    Studies,
    /// PNG frame rendering, encoding and export file writes.
    Export,
    /// Venue history fetch on a live-feed history worker thread.
    LiveHistory,
    /// Venue instrument-list discovery and cache write on a symbol-catalog worker thread.
    SymbolCatalog,
    /// Signed webhook delivery attempt on the alert delivery worker thread.
    AlertDelivery,
    /// Webhook URL validation (DNS) or DPAPI secret write/remove on the alert save worker.
    AlertSave,
    /// Venue server-clock sample for the candle-close countdown on a clock worker thread.
    SourceClock,
}

impl WorkKind {
    /// Short stable label used in probe diagnostics and tests.
    pub const fn label(self) -> &'static str {
        match self {
            Self::History => "history",
            Self::Quotes => "quotes",
            Self::Import => "import",
            Self::ImportPreview => "import_preview",
            Self::Dataset => "dataset",
            Self::Persistence => "persistence",
            Self::Studies => "studies",
            Self::Export => "export",
            Self::LiveHistory => "live_history",
            Self::SymbolCatalog => "symbol_catalog",
            Self::AlertDelivery => "alert_delivery",
            Self::AlertSave => "alert_save",
            Self::SourceClock => "source_clock",
        }
    }
}

/// Hook invoked on the worker thread before each background job starts.
///
/// Implementations must be cheap and thread-safe and must never call back into the app.
pub trait WorkHook: Send + Sync {
    /// Called once per background job on the thread that performs the work.
    fn on_work(&self, kind: WorkKind);
}

/// Production hook that does nothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoopHook;

impl WorkHook for NoopHook {
    fn on_work(&self, _kind: WorkKind) {}
}

/// Test probe that records work calls and flags any work observed on the UI thread.
///
/// Construct the probe on the UI thread, pass a clone of the `Arc` into
/// [`AppOptions`](crate::state::AppOptions), then assert [`BlockingProbe::violations`] stays
/// zero while [`BlockingProbe::off_thread_calls`] grows.
#[derive(Debug)]
pub struct BlockingProbe {
    ui_thread: ThreadId,
    violations: AtomicUsize,
    off_thread_calls: AtomicUsize,
    history: AtomicUsize,
    quotes: AtomicUsize,
    import: AtomicUsize,
    import_preview: AtomicUsize,
    dataset: AtomicUsize,
    persistence: AtomicUsize,
    studies: AtomicUsize,
    export: AtomicUsize,
    live_history: AtomicUsize,
    symbol_catalog: AtomicUsize,
    alert_delivery: AtomicUsize,
    alert_save: AtomicUsize,
    source_clock: AtomicUsize,
}

impl BlockingProbe {
    /// Creates a probe bound to the calling thread as the UI thread.
    pub fn new() -> Self {
        Self {
            ui_thread: std::thread::current().id(),
            violations: AtomicUsize::new(0),
            off_thread_calls: AtomicUsize::new(0),
            history: AtomicUsize::new(0),
            quotes: AtomicUsize::new(0),
            import: AtomicUsize::new(0),
            import_preview: AtomicUsize::new(0),
            dataset: AtomicUsize::new(0),
            persistence: AtomicUsize::new(0),
            studies: AtomicUsize::new(0),
            export: AtomicUsize::new(0),
            live_history: AtomicUsize::new(0),
            symbol_catalog: AtomicUsize::new(0),
            alert_delivery: AtomicUsize::new(0),
            alert_save: AtomicUsize::new(0),
            source_clock: AtomicUsize::new(0),
        }
    }

    /// Number of data jobs observed on the UI thread (must be zero in tests).
    pub fn violations(&self) -> usize {
        self.violations.load(Ordering::SeqCst)
    }

    /// Number of data jobs observed on worker threads.
    pub fn off_thread_calls(&self) -> usize {
        self.off_thread_calls.load(Ordering::SeqCst)
    }

    /// Number of history jobs observed on worker threads.
    pub fn history_calls(&self) -> usize {
        self.history.load(Ordering::SeqCst)
    }

    /// Number of quote jobs observed on worker threads.
    pub fn quotes_calls(&self) -> usize {
        self.quotes.load(Ordering::SeqCst)
    }

    /// Number of import jobs observed on worker threads.
    pub fn import_calls(&self) -> usize {
        self.import.load(Ordering::SeqCst)
    }

    /// Number of import preview jobs observed on worker threads.
    pub fn import_preview_calls(&self) -> usize {
        self.import_preview.load(Ordering::SeqCst)
    }

    /// Number of dataset load jobs observed on worker threads.
    pub fn dataset_calls(&self) -> usize {
        self.dataset.load(Ordering::SeqCst)
    }

    /// Number of persistence jobs (journal/snapshot/prefs/transfer) observed on worker threads.
    pub fn persistence_calls(&self) -> usize {
        self.persistence.load(Ordering::SeqCst)
    }

    /// Number of study compute/swarm jobs observed on worker threads.
    pub fn studies_calls(&self) -> usize {
        self.studies.load(Ordering::SeqCst)
    }

    /// Number of export jobs observed on worker threads.
    pub fn export_calls(&self) -> usize {
        self.export.load(Ordering::SeqCst)
    }

    /// Number of live venue history fetches observed on worker threads.
    pub fn live_history_calls(&self) -> usize {
        self.live_history.load(Ordering::SeqCst)
    }

    /// Number of live venue instrument-list discovery jobs observed on worker threads.
    pub fn symbol_catalog_calls(&self) -> usize {
        self.symbol_catalog.load(Ordering::SeqCst)
    }

    /// Number of webhook delivery attempts observed on worker threads.
    pub fn alert_delivery_calls(&self) -> usize {
        self.alert_delivery.load(Ordering::SeqCst)
    }

    /// Number of alert webhook validation / secret-store jobs observed on worker threads.
    pub fn alert_save_calls(&self) -> usize {
        self.alert_save.load(Ordering::SeqCst)
    }

    /// Number of venue server-clock samples observed on worker threads.
    pub fn source_clock_calls(&self) -> usize {
        self.source_clock.load(Ordering::SeqCst)
    }
}

impl Default for BlockingProbe {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkHook for BlockingProbe {
    fn on_work(&self, kind: WorkKind) {
        if std::thread::current().id() == self.ui_thread {
            self.violations.fetch_add(1, Ordering::SeqCst);
        } else {
            self.off_thread_calls.fetch_add(1, Ordering::SeqCst);
        }
        match kind {
            WorkKind::History => &self.history,
            WorkKind::Quotes => &self.quotes,
            WorkKind::Import => &self.import,
            WorkKind::ImportPreview => &self.import_preview,
            WorkKind::Dataset => &self.dataset,
            WorkKind::Persistence => &self.persistence,
            WorkKind::Studies => &self.studies,
            WorkKind::Export => &self.export,
            WorkKind::LiveHistory => &self.live_history,
            WorkKind::SymbolCatalog => &self.symbol_catalog,
            WorkKind::AlertDelivery => &self.alert_delivery,
            WorkKind::AlertSave => &self.alert_save,
            WorkKind::SourceClock => &self.source_clock,
        }
        .fetch_add(1, Ordering::SeqCst);
    }
}

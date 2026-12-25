//! Injected work hooks used to prove that heavy data work never runs on the UI thread.
//!
//! Application data jobs (deterministic demo history generation, quote sampling and CSV/JSON
//! imports) run on dedicated worker threads. Every job calls a [`WorkHook`] before touching the
//! data layer. The production app installs [`NoopHook`]; tests install a [`BlockingProbe`]
//! that records the calling thread for every job so a regression that moves work onto the UI
//! thread fails the test.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread::ThreadId;

/// Kind of background data work reported to a [`WorkHook`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WorkKind {
    /// Deterministic demo history generation for a chart pane.
    History,
    /// Watchlist quote sampling.
    Quotes,
    /// CSV or JSON import and dataset save.
    Import,
}

impl WorkKind {
    /// Short stable label used in probe diagnostics and tests.
    pub const fn label(self) -> &'static str {
        match self {
            Self::History => "history",
            Self::Quotes => "quotes",
            Self::Import => "import",
        }
    }
}

/// Hook invoked on the worker thread before each data-layer job starts.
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
        }
        .fetch_add(1, Ordering::SeqCst);
    }
}

//! Cooperative cancellation for long-running data jobs.
//!
//! Import jobs poll a [`CancelFlag`] between rows. Callers can pass a [`CancelToken`] (a
//! cloneable `Arc<AtomicBool>` flag) or any closure returning `bool` (for example bridging a
//! token owned by another layer).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// A source of cooperative cancellation checked by long-running data jobs.
pub trait CancelFlag {
    /// Returns whether the job has been asked to stop.
    fn is_cancelled(&self) -> bool;
}

impl<F: Fn() -> bool> CancelFlag for F {
    fn is_cancelled(&self) -> bool {
        self()
    }
}

/// Cloneable cancellation flag backed by an `Arc<AtomicBool>`.
#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    cancelled: Arc<AtomicBool>,
}

impl CancelToken {
    /// Creates a fresh, uncancelled token.
    pub fn new() -> Self {
        Self::default()
    }

    /// Requests cancellation; every clone of this token observes it.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    /// Returns whether cancellation has been requested.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

impl CancelFlag for CancelToken {
    fn is_cancelled(&self) -> bool {
        Self::is_cancelled(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_is_shared_across_clones() {
        let token = CancelToken::new();
        let clone = token.clone();
        assert!(!token.is_cancelled());
        assert!(!CancelFlag::is_cancelled(&token));
        clone.cancel();
        assert!(token.is_cancelled());
        assert!(CancelFlag::is_cancelled(&token));
    }

    #[test]
    fn closures_implement_cancel_flag() {
        let token = CancelToken::new();
        let flag = || token.is_cancelled();
        assert!(!flag.is_cancelled());
        token.cancel();
        assert!(flag.is_cancelled());
        let never = || false;
        assert!(!CancelFlag::is_cancelled(&never));
    }
}

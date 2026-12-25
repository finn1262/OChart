//! Webhook secret lookup contract and an in-memory implementation for tests.
//!
//! Secret values are owned by the application's secret backend (Windows Credential Manager or
//! DPAPI-encrypted local configuration) and are never persisted in [`crate::AlertState`] or
//! written to logs. Rules and events only carry an opaque secret identifier.

use std::collections::BTreeMap;
use std::fmt;

/// Resolves webhook signing secrets by identifier.
///
/// Implementations are provided by the application (for example a DPAPI-backed store). The
/// alerts crate calls [`SecretStore::get_secret`] only when a webhook delivery is attempted and
/// never stores or logs the returned value.
pub trait SecretStore {
    /// Returns the secret stored under `id`, or `None` when it is unavailable.
    fn get_secret(&self, id: &str) -> Option<String>;
}

/// In-memory [`SecretStore`] for tests and headless harnesses.
///
/// [`fmt::Debug`] lists stored identifiers only and never prints secret values.
#[derive(Clone, Default)]
pub struct MemorySecretStore {
    secrets: BTreeMap<String, String>,
}

impl MemorySecretStore {
    /// Creates an empty store.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Inserts or replaces the secret stored under `id`.
    pub fn insert(&mut self, id: impl Into<String>, secret: impl Into<String>) {
        self.secrets.insert(id.into(), secret.into());
    }

    /// Removes the secret stored under `id`, returning `true` when one existed.
    pub fn remove(&mut self, id: &str) -> bool {
        self.secrets.remove(id).is_some()
    }

    /// Returns the number of stored secrets.
    #[must_use]
    pub fn len(&self) -> usize {
        self.secrets.len()
    }

    /// Returns `true` when no secrets are stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.secrets.is_empty()
    }
}

impl SecretStore for MemorySecretStore {
    fn get_secret(&self, id: &str) -> Option<String> {
        self.secrets.get(id).cloned()
    }
}

impl fmt::Debug for MemorySecretStore {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MemorySecretStore")
            .field("ids", &self.secrets.keys().collect::<Vec<_>>())
            .finish()
    }
}

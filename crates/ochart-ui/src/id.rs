//! Stable widget identifiers.
//!
//! Identifiers are 64-bit hashes derived from names so widgets can be addressed by readable
//! string literals in application code while remaining cheap to copy, hash and compare. Explicit
//! ids passed to widgets are used exactly as given — derive unique ids yourself with [`Id::child`]
//! / [`Id::derive`] (for example `id("row1.save")` or `id("panel").child("close")`). Built-in
//! composite widgets derive their internal child ids from the widget id (tabs, radio options,
//! virtual-list rows, modal close button, toast parts), and automatic ids for unlabelled elements
//! (plain labels, custom areas) are scoped to the enclosing container so two panels can both
//! contain an unnamed label without colliding.

use std::fmt;

/// Stable widget identifier.
///
/// Create ids from names with [`Id::new`] or the free function [`id`]; derive child ids with
/// [`Id::child`]. The numeric value is deterministic across runs and platforms (64-bit FNV-1a).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(u64);

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

impl Id {
    /// Creates an id from a raw 64-bit value.
    pub const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }

    /// Returns the raw 64-bit hash.
    pub const fn raw(self) -> u64 {
        self.0
    }

    /// Hashes `name` into an id.
    pub fn new(name: &str) -> Self {
        Self(hash_bytes(FNV_OFFSET, name.as_bytes()))
    }

    /// Derives a child id from this id and a local `name`.
    pub fn child(self, name: &str) -> Self {
        let mut hash = hash_bytes(FNV_OFFSET, name.as_bytes());
        hash = hash_bytes(hash, &self.0.to_le_bytes());
        Self(hash)
    }

    /// Derives a child id from this id and another local id.
    pub fn derive(self, local: Id) -> Self {
        let mut hash = hash_bytes(FNV_OFFSET, &local.0.to_le_bytes());
        hash = hash_bytes(hash, &self.0.to_le_bytes());
        Self(hash)
    }
}

impl fmt::Display for Id {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "id#{:016x}", self.0)
    }
}

impl From<&str> for Id {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for Id {
    fn from(value: String) -> Self {
        Self::new(&value)
    }
}

/// Shorthand for [`Id::new`].
pub fn id(name: &str) -> Id {
    Id::new(name)
}

fn hash_bytes(mut hash: u64, bytes: &[u8]) -> u64 {
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(FNV_PRIME);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_deterministic_and_distinct() {
        assert_eq!(Id::new("save"), Id::new("save"));
        assert_ne!(Id::new("save"), Id::new("cancel"));
        assert_ne!(id("panel").child("close"), id("other").child("close"));
        assert_eq!(Id::from("a"), id("a"));
        assert_eq!(Id::from(String::from("a")), id("a"));
        assert_eq!(Id::from_raw(7).raw(), 7);
        assert_eq!(
            Id::new("x").to_string(),
            format!("id#{:016x}", Id::new("x").raw())
        );
    }
}

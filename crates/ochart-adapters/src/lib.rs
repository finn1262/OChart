//! OChart data adapters.
//!
//! Real venue adapters (Binance, Coinbase, Kraken) arrive in M4 once the owner supplies source
//! details. Until then this crate provides the deterministic synthetic `PlaceholderAdapter` so
//! the fetch pipeline, normalization and chart CSV output can be built and tested.

#![forbid(unsafe_code)]

mod placeholder;

pub use placeholder::{PLACEHOLDER_DEFAULT_END_TIME, PLACEHOLDER_MAX_BARS, PlaceholderAdapter};

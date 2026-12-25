//! OChart data adapters.
//!
//! Keyless public venue adapters (wave 1: Binance, Bybit, OKX, Coinbase, Kraken, Hyperliquid and
//! Deribit) arrive in M4 per ADR 0004 and `docs/data-sources.md`. Until then this crate provides
//! the deterministic synthetic `PlaceholderAdapter` so the fetch pipeline, normalization and
//! chart CSV output can be built and tested.

#![forbid(unsafe_code)]

mod placeholder;

pub use placeholder::{PLACEHOLDER_DEFAULT_END_TIME, PLACEHOLDER_MAX_BARS, PlaceholderAdapter};

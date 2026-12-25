//! OChart data layer.
//!
//! This crate owns series-level normalization and, in later milestones, UTC aggregation, gap
//! detection, import, .ochb storage and demo generation. It depends on ochart-core and never on
//! UI, rendering or platform crates.

#![forbid(unsafe_code)]

mod normalize;

pub use normalize::{NormalizationReport, NormalizedHistory, normalize_closed_bars};

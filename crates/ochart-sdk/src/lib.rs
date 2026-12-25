//! Public extension contracts for OChart.
//!
//! This crate exposes contracts and versioned metadata only. Implementations live in adapter
//! and product crates; no IO, UI, storage or network code belongs here.

#![forbid(unsafe_code)]

mod adapter;

pub use adapter::{
    AdapterCapabilities, AdapterDescriptor, AdapterError, BarSink, DATA_ADAPTER_CONTRACT_VERSION,
    DataAdapter, FetchRequest,
};

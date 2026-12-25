//! Composition root for the OChart executable.
//!
//! At M0 this crate exposes the placeholder fetch command and the spike A Direct3D 11 renderer.
//! It wires adapters, the data layer, the native window, DirectWrite axis labels and the D3D11
//! backend while the production GUI shell arrives in later milestones.

#![forbid(unsafe_code)]

pub mod cli;
pub mod fetch;
pub mod spike_a;

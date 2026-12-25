//! Composition root for the OChart executable.
//!
//! At M0 this crate exposes the runnable placeholder fetch command. It wires a DataAdapter to
//! the data layer normalization and renders chart-ready CSV while the native GUI shell arrives
//! in later milestones.

#![forbid(unsafe_code)]

pub mod cli;
pub mod fetch;

//! OChart indicator engine: built-in studies, incremental states, runtime cache and compute swarm.
//!
//! This crate implements the [`ochart_sdk::IndicatorDefinition`] contract for nine built-in
//! studies (SMA, EMA, VWAP, Bollinger Bands, RSI, MACD, ATR, Stochastic, Volume), an incremental
//! runtime with cache/bounded queue/cancellation, and a deterministic compute swarm with an
//! independent reviewer. It is pure computation: no UI, engine, platform, network, storage or OS
//! access, no globals and no clocks inside indicator math. Formulas, warmup and edge behavior are
//! documented in `docs/studies.md`.

#![forbid(unsafe_code)]

pub mod builtins;
mod primitives;
pub mod runtime;
pub mod swarm;

pub use builtins::{
    Atr, AtrState, BollingerBands, BollingerState, BuiltinCatalog, Ema, EmaState, IncrementalStudy,
    Macd, MacdState, Rsi, RsiState, Sma, SmaState, Stochastic, StochasticState, Volume,
    VolumeState, Vwap, VwapAnchor, VwapState, create_incremental_study,
};
pub use runtime::{
    CancelToken, IndicatorRuntime, JobId, JobOutcome, RuntimeConfig, RuntimeError, StudyRequest,
    StudySummary,
};
pub use swarm::{
    AgentLogEntry, AgentRole, ComputeSwarm, ItemFailure, REVIEW_RELATIVE_TOLERANCE, ReviewFinding,
    StudyExecutor, StudyTask, SwarmConfig, SwarmError, SwarmExecutor, SwarmReport, WORK_UNIT_BARS,
    WorkItem, WorkResult, plots_agree,
};

//! OChart data adapters.
//!
//! Wave 1 provides seven keyless public crypto venue adapters (Binance, Bybit, OKX,
//! Coinbase, Kraken, Hyperliquid and Deribit) built on ochart-net, plus the deterministic
//! synthetic PlaceholderAdapter. No API keys, accounts, secrets or signature code are used.
//!
//! Every venue adapter implements VenueAdapter:
//!
//! - descriptor() returns static capability, interval, depth, rate-limit, terms and
//!   attribution metadata recorded from docs/data-sources.md (snapshot 2026-12-25).
//! - canonical_symbol(), default_symbols() and search_symbols() map canonical symbols to
//!   venue instruments.
//! - history_request() and parse_history() turn a venue REST response into chronological
//!   OChart bar updates; fetch_history() pages backwards within a documented rate budget.
//! - live_subscription() and handle_ws_message() describe and parse the venue's public
//!   WebSocket candle stream.
//!
//! Venue data is never committed: tests use synthetic provider-shaped fixtures under
//! fixtures/providers and local mock servers. Opt-in live smoke tests run only with
//! OCHART_LIVE_SMOKE=1 and never write venue data into the repository.

#![forbid(unsafe_code)]

mod adapter;
mod binance;
mod bybit;
mod coinbase;
mod deribit;
mod descriptor;
mod discovery;
mod history;
mod hyperliquid;
mod kraken;
mod live;
mod okx;
mod parse;
mod placeholder;
mod subscription;
mod symbol;

pub use adapter::{
    AdapterBuildResult, AdapterRegistrationFailure, AdapterRegistry, VenueAdapter,
    adapter_for_venue, wave1_adapters,
};
pub use binance::BinanceAdapter;
pub use bybit::BybitAdapter;
pub use coinbase::CoinbaseAdapter;
pub use deribit::DeribitAdapter;
pub use descriptor::{
    AssetClass, ExchangeType, ExtendedIntervalSource, IntervalMode, IntervalSupport,
    KEYLESS_LOCAL_USE_NOTICE, RateLimitBasis, RateLimitSpec, TERMS_SNAPSHOT_DATE,
    TradeHistorySupport, VenueDescriptor, VenueDescriptorBuilder,
};
pub use discovery::{
    MAX_SERVER_TIME_BODY_BYTES, MAX_SYMBOL_PAGES, MAX_SYMBOLS, MAX_SYMBOLS_BODY_BYTES,
    MAX_SYMBOLS_PAGE_BYTES, SERVER_TIME_TIMEOUT_MS, SYMBOLS_TIMEOUT_MS,
};
pub use history::{HISTORY_MAX_REDIRECTS, HISTORY_TIMEOUT_MS, MAX_FETCH_PAGES};
pub use hyperliquid::HyperliquidAdapter;
pub use kraken::KrakenAdapter;
pub use ochart_core::{ContractStyle, Expiry, ExpiryError, MarketType, VolumeUnit};
pub use okx::OkxAdapter;
pub use parse::{
    BarStatus, MAX_HISTORY_BODY_BYTES, MAX_LIVE_MESSAGE_BYTES, RawBar, normalize_volume,
    updates_from_base_for, updates_from_base_for_with_session, volume_label, volume_unit_label,
};
pub use placeholder::{PLACEHOLDER_DEFAULT_END_TIME, PLACEHOLDER_MAX_BARS, PlaceholderAdapter};
pub use subscription::LiveSubscription;
pub use symbol::CanonicalSymbol;

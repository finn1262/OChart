//! Live venue selection for panes, choosing a canonical symbol when switching venues and
//! keeping per-venue symbol catalogs fresh in the background (stale-while-revalidate).

use super::*;
use crate::symbol_catalog::CatalogStatus;

impl App {
    /// Spawns a background catalog refresh for a live venue when needed.
    ///
    /// `allow_retry` lets explicit gestures (venue selection, the picker status row or
    /// [`App::refresh_symbol_catalog`]) retry a previously failed venue; the per-frame visible
    /// check and search typing pass false so a failed venue is never hammered. `force`
    /// refreshes even a fresh catalog. Nothing is spawned for DEMO, dataset or unknown venues,
    /// and the UI thread never performs the network or cache work itself.
    pub(crate) fn ensure_symbol_catalog(&mut self, venue: &str, allow_retry: bool, force: bool) {
        let key = venue.trim().to_ascii_uppercase();
        if key.is_empty()
            || key.eq_ignore_ascii_case(DEMO_VENUE)
            || key.eq_ignore_ascii_case(crate::state::DATASET_VENUE)
        {
            return;
        }
        let Some(entry) = self.data.symbol_catalog.get(&key) else {
            return;
        };
        if self.symbol_catalog.is_in_flight(&key) {
            return;
        }
        let now = self.data.now_ms;
        let should_refresh = match entry.status() {
            CatalogStatus::Idle => true,
            CatalogStatus::Loading => false,
            CatalogStatus::Ready => force || entry.needs_refresh(now),
            CatalogStatus::Failed(_) => allow_retry,
        };
        if !should_refresh {
            return;
        }
        // Explicit gestures (venue selection, the picker status row, refresh_symbol_catalog)
        // may always start a worker; background prewarm/visible-venue/stale-typing refreshes
        // respect the manager's bounded concurrency and retry on a later tick.
        let priority = allow_retry || force;
        if !priority && !self.symbol_catalog.has_capacity() {
            return;
        }
        self.data.symbol_catalog.begin_refresh(&key);
        let _ = self.symbol_catalog.request_refresh(&key, now);
    }

    /// Prewarms every live venue catalog in the background: missing caches (Idle/default),
    /// stale caches past the 24 h TTL and idle venues are refreshed without waiting for the
    /// venue to become visible; fresh caches are left alone and failed venues are not
    /// hammered (explicit refresh or venue/search selection retries them). Bounded by
    /// [`crate::symbol_catalog::MAX_SYMBOL_REFRESH_CONCURRENCY`].
    pub(crate) fn prewarm_symbol_catalogs(&mut self) {
        for venue in self.data.symbol_catalog.venues() {
            if self.adapter_provider.adapter(&venue).is_none() {
                continue;
            }
            self.ensure_symbol_catalog(&venue, false, false);
        }
    }

    /// Ensures the symbol catalog of every visible live pane is loaded or fresh.
    pub(crate) fn ensure_visible_symbol_catalogs(&mut self) {
        let visible = self.data.visible_panes();
        let mut venues: Vec<String> = Vec::new();
        for index in 0..visible {
            let Some(pane) = self.data.panes.get(index) else {
                continue;
            };
            let venue = pane.config.venue.clone();
            if pane.config.dataset.is_none()
                && !venue.eq_ignore_ascii_case(DEMO_VENUE)
                && !venue.eq_ignore_ascii_case(crate::state::DATASET_VENUE)
                && !venues
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(&venue))
            {
                venues.push(venue);
            }
        }
        for venue in venues {
            self.ensure_symbol_catalog(&venue, false, false);
        }
    }

    /// Switches pane `index` to `venue` (`DEMO` or a wave-1 venue code), choosing a canonical
    /// default symbol when the current symbol is not valid on the new venue.
    pub(crate) fn set_pane_venue_impl(&mut self, index: usize, venue: &str, label: &str) {
        if self.block_replay_pane_reset(index, &format!("Changing the venue ({label})")) {
            return;
        }
        let requested = venue.trim();
        let target = if requested.eq_ignore_ascii_case(DEMO_VENUE) {
            String::from(DEMO_VENUE)
        } else {
            let Some(info) = crate::live_feed::venue_for(&self.data.venue_catalog, requested)
            else {
                return;
            };
            info.code.clone()
        };
        let Some(pane) = self.data.panes.get(index) else {
            return;
        };
        if pane.config.venue == target && pane.config.dataset.is_none() {
            if !target.eq_ignore_ascii_case(DEMO_VENUE) {
                // Re-selecting the same live venue on an offline/error pane retries the feed
                // (and a failed symbol catalog).
                let _ = self.retry_pane_feed(index);
                self.ensure_symbol_catalog(&target, true, false);
            }
            return;
        }
        let before = self.capture_edit();
        let current_symbol = pane.config.symbol.clone();
        let symbol = if target == DEMO_VENUE {
            if DEMO_SYMBOLS.contains(&current_symbol.as_str()) {
                current_symbol
            } else {
                String::from(DEFAULT_WATCHLIST[0])
            }
        } else {
            // Keep the current symbol when the destination venue lists it (discovered or
            // cached catalog, or its canonical default symbols); otherwise pick a default.
            let listed_in_catalog = self
                .data
                .symbol_catalog
                .contains_symbol(&target, &current_symbol);
            let listed_in_defaults =
                self.adapter_provider
                    .adapter(&target)
                    .is_some_and(|adapter| {
                        adapter
                            .default_symbols()
                            .iter()
                            .any(|symbol| symbol.symbol() == current_symbol)
                    })
                    || self
                        .data
                        .venue_catalog
                        .iter()
                        .find(|info| info.code == target)
                        .is_some_and(|info| {
                            info.symbols.iter().any(|symbol| symbol == &current_symbol)
                        });
            if listed_in_catalog || listed_in_defaults {
                current_symbol
            } else {
                let from_adapter = self
                    .adapter_provider
                    .adapter(&target)
                    .and_then(|adapter| adapter.default_symbols().into_iter().next())
                    .map(|symbol| symbol.symbol().to_owned());
                let from_catalog = self
                    .data
                    .symbol_catalog
                    .get(&target)
                    .and_then(|catalog| catalog.symbols().first())
                    .map(|symbol| symbol.symbol().to_owned());
                match from_adapter.or(from_catalog) {
                    Some(symbol) => symbol,
                    None => return,
                }
            }
        };
        let target_supports_trades = target != DEMO_VENUE
            && self
                .adapter_provider
                .adapter(&target)
                .is_some_and(|adapter| adapter.descriptor().supports_trades());

        self.stash_pane_drawings(index);

        self.live_feed.cancel_pane(index);
        if let Some(pane) = self.data.panes.get_mut(index) {
            pane.config.venue = target.clone();
            pane.config.symbol = symbol;
            pane.config.dataset = None;
            if crate::trade_bars::uses_trade_feed(pane.config.timeframe) && !target_supports_trades
            {
                pane.config.timeframe = Timeframe::M1;
            }
        }
        self.reset_pane_runtime(index);
        self.load_pane_series_drawings(index);
        if target != DEMO_VENUE {
            self.ensure_symbol_catalog(&target, true, false);
        }
        if index < self.data.visible_panes() {
            self.request_pane_history(index);
        }
        self.refresh_status_if_pane(index);
        self.record_edit(label, before);
    }
}

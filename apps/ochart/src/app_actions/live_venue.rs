//! Live venue selection for panes, choosing a canonical symbol when switching venues.

use super::*;

impl App {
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
                // Re-selecting the same live venue on an offline/error pane retries the feed.
                let _ = self.retry_pane_feed(index);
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
            // Keep the current symbol only when the destination venue lists it among its
            // canonical default symbols; otherwise pick that venue's default symbol.
            let listed_default = self
                .adapter_provider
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
            if listed_default {
                current_symbol
            } else {
                let from_adapter = self
                    .adapter_provider
                    .adapter(&target)
                    .and_then(|adapter| adapter.default_symbols().into_iter().next())
                    .map(|symbol| symbol.symbol().to_owned());
                let from_catalog = self
                    .data
                    .venue_catalog
                    .iter()
                    .find(|info| info.code == target)
                    .and_then(|info| info.symbols.first().cloned());
                match from_adapter.or(from_catalog) {
                    Some(symbol) => symbol,
                    None => return,
                }
            }
        };
        self.live_feed.cancel_pane(index);
        if let Some(pane) = self.data.panes.get_mut(index) {
            pane.config.venue = target;
            pane.config.symbol = symbol;
            pane.config.dataset = None;
        }
        self.reset_pane_runtime(index);
        if index < self.data.visible_panes() {
            self.request_pane_history(index);
        }
        self.refresh_status_if_pane(index);
        self.record_edit(label, before);
    }
}

//! Centred multi-source symbol search: open/close, live filtering, filter clamping,
//! keyboard and pointer navigation, and loading the chosen row's venue + symbol in one edit.

use super::*;
use crate::state::{SYMBOL_SEARCH_ROW_HEIGHT, symbol_search_list_height};
use ochart_platform::MouseButton;
use ochart_ui::{Role, UiOutput};

/// Role of the currently focused semantics node, if any.
fn focused_role(out: &UiOutput) -> Option<Role> {
    let focused = out.focused?;
    out.semantics_root()?.find(focused).map(|node| node.role)
}

/// True when a focused widget consumes typed characters itself, so typing must not open or
/// edit the symbol search.
fn role_takes_typing(role: Option<Role>) -> bool {
    matches!(
        role,
        Some(
            Role::TextInput
                | Role::ComboBox
                | Role::TabList
                | Role::Tab
                | Role::Slider
                | Role::Menu
                | Role::MenuItem
        )
    )
}

impl App {
    /// Opens the centred multi-source symbol search popup with optional seed text (the first
    /// character typed while the chart was focused). Filters reset to all sources/types and
    /// the query input receives focus as the modal's first focus stop.
    pub(crate) fn open_symbol_search(&mut self, seed: Option<&str>) {
        if self.data.dialog.is_some() {
            return;
        }
        let query: String = seed
            .unwrap_or_default()
            .chars()
            .filter(|character| !character.is_control())
            .take(64)
            .collect();
        let state = &mut self.data.symbol_search;
        state.open = true;
        state.query = query;
        state.source = None;
        state.market = None;
        state.selected = 0;
        self.ui
            .set_text(ids::symbol_search_input(), &self.data.symbol_search.query);
        self.ui.set_scroll_offset(ids::symbol_search_list(), 0.0);
        self.refresh_symbol_search_results(false);
        self.prewarm_symbol_catalogs();
    }

    /// Closes the symbol search popup and clears its transient results (the toolkit restores
    /// keyboard focus to the widget that opened the modal).
    pub(crate) fn close_symbol_search(&mut self) {
        let state = &mut self.data.symbol_search;
        state.open = false;
        state.query.clear();
        state.source = None;
        state.market = None;
        state.selected = 0;
        state.rows.clear();
        state.market_types.clear();
        state.summary.clear();
        self.ui.set_text(ids::symbol_search_input(), "");
    }

    /// Recomputes rows, available market types and the footer summary for the current
    /// query and filters. Selection is clamped to the last row; `reset_scroll` returns the
    /// virtual list to the top after a query or filter change.
    pub(crate) fn refresh_symbol_search_results(&mut self, reset_scroll: bool) {
        if !self.data.symbol_search.open {
            return;
        }
        let source = self.data.symbol_search.source.clone();
        let market_types = self
            .data
            .symbol_catalog
            .market_types_present(source.as_deref());
        let requested_market = self.data.symbol_search.market;
        let market = requested_market.filter(|kind| market_types.contains(kind));
        let query = self.data.symbol_search.query.clone();
        let rows = self
            .data
            .symbol_catalog
            .search_all(&query, source.as_deref(), market);
        let catalog = &self.data.symbol_catalog;
        let scope_total = match source.as_deref() {
            Some(venue) => catalog.get(venue).map_or(0, |entry| entry.symbol_count()),
            None => catalog.total_symbols(),
        };
        let scope_sources = match source.as_deref() {
            Some(venue) => usize::from(
                catalog
                    .get(venue)
                    .is_some_and(|entry| entry.symbol_count() > 0),
            ),
            None => catalog
                .venues()
                .iter()
                .filter(|venue| {
                    catalog
                        .get(venue)
                        .is_some_and(|entry| entry.symbol_count() > 0)
                })
                .count(),
        };
        let mut refreshing = 0usize;
        let mut failed = 0usize;
        for venue in catalog.venues() {
            if source
                .as_deref()
                .is_some_and(|filter| !venue.eq_ignore_ascii_case(filter.trim()))
            {
                continue;
            }
            if let Some(entry) = catalog.get(&venue) {
                match entry.status() {
                    crate::symbol_catalog::CatalogStatus::Loading => refreshing += 1,
                    crate::symbol_catalog::CatalogStatus::Failed(_) => failed += 1,
                    _ => {}
                }
            }
        }
        let sources_label = if scope_sources == 1 {
            "source"
        } else {
            "sources"
        };
        let mut summary = if query.trim().is_empty() {
            let symbol_label = if rows.len() == 1 { "symbol" } else { "symbols" };
            format!(
                "{} {symbol_label} | {} {sources_label}",
                rows.len(),
                scope_sources
            )
        } else {
            let match_label = if rows.len() == 1 { "match" } else { "matches" };
            format!(
                "{} {match_label} | {} of {} symbols | {} {sources_label}",
                rows.len(),
                rows.len(),
                scope_total,
                scope_sources
            )
        };
        if refreshing > 0 {
            summary.push_str(&format!(" | refreshing {refreshing}"));
        }
        if failed > 0 {
            summary.push_str(&format!(" | {failed} refresh failed"));
        }
        let revision = catalog.revision();
        let state = &mut self.data.symbol_search;
        state.market = market;
        state.market_types = market_types;
        state.rows = rows;
        if state.rows.is_empty() {
            state.selected = 0;
        } else {
            state.selected = state.selected.min(state.rows.len() - 1);
        }
        state.summary = summary;
        state.catalog_revision = revision;
        if reset_scroll {
            self.ui.set_scroll_offset(ids::symbol_search_list(), 0.0);
        }
    }

    /// Recomputes the popup rows when the background catalogs changed since the last frame.
    pub(crate) fn sync_symbol_search(&mut self) {
        if self.data.symbol_search.open
            && self.data.symbol_search.catalog_revision != self.data.symbol_catalog.revision()
        {
            self.refresh_symbol_search_results(false);
        }
    }

    /// Replaces the query (typed text or programmatic reset), resetting selection and scroll.
    pub(crate) fn symbol_search_set_query(&mut self, query: String) {
        if !self.data.symbol_search.open {
            return;
        }
        let changed = self.data.symbol_search.query != query;
        if changed {
            self.data.symbol_search.query = query;
            self.data.symbol_search.selected = 0;
            self.ui
                .set_text(ids::symbol_search_input(), &self.data.symbol_search.query);
        }
        self.refresh_symbol_search_results(changed);
    }

    /// Sets or clears the source filter (canonical venue code) and clamps the market filter
    /// to the types the chosen source offers.
    pub(crate) fn set_symbol_search_source(&mut self, source: Option<String>) {
        if !self.data.symbol_search.open {
            return;
        }
        self.data.symbol_search.source = source;
        self.data.symbol_search.selected = 0;
        self.refresh_symbol_search_results(true);
    }

    /// Sets or clears the market-type filter.
    pub(crate) fn set_symbol_search_market(&mut self, market: Option<ochart_adapters::MarketType>) {
        if !self.data.symbol_search.open {
            return;
        }
        self.data.symbol_search.market = market;
        self.data.symbol_search.selected = 0;
        self.refresh_symbol_search_results(true);
    }

    /// Moves the selected row by `delta` rows (clamped to the first/last row).
    pub(crate) fn symbol_search_move_selection(&mut self, delta: isize) {
        let state = &mut self.data.symbol_search;
        let len = state.rows.len();
        if len == 0 {
            state.selected = 0;
            return;
        }
        let last = len as isize - 1;
        let next = (state.selected as isize + delta).clamp(0, last);
        state.selected = next as usize;
    }

    /// Loads the row at `index`: closes the popup and switches the active pane to the row's
    /// exact venue and symbol in a single edit (one feed cancellation, one reset, one history
    /// request).
    pub(crate) fn symbol_search_activate(&mut self, index: usize) {
        let Some(row) = self.data.symbol_search.rows.get(index).cloned() else {
            return;
        };
        let venue = row.venue().to_owned();
        let symbol = row.ticker().to_owned();
        self.close_symbol_search();
        let pane = self.data.active_index();
        let _ = self.set_pane_source_and_symbol(pane, &venue, &symbol, "Change symbol");
    }

    /// Switches pane `index` to the exact live `venue` and `symbol` in one undoable edit.
    ///
    /// Unlike calling the venue and symbol setters one after the other, the pane runtime is
    /// cancelled/reset once and its history requested once for the final series. Re-selecting
    /// the same live venue+symbol retries an offline feed. Returns true when the pane shows
    /// the requested series afterwards.
    pub(crate) fn set_pane_source_and_symbol(
        &mut self,
        index: usize,
        venue: &str,
        symbol: &str,
        label: &str,
    ) -> bool {
        if self.block_replay_pane_reset(index, &format!("Changing the symbol ({label})")) {
            return false;
        }
        let Some(info) = crate::live_feed::venue_for(&self.data.venue_catalog, venue) else {
            return false;
        };
        let target = info.code.clone();
        let Some(pane) = self.data.panes.get(index) else {
            return false;
        };
        let canonical_ok = self
            .adapter_provider
            .adapter(&target)
            .and_then(|adapter| adapter.canonical_symbol(symbol))
            .is_some_and(|canonical| canonical.symbol() == symbol);
        if !canonical_ok {
            return false;
        }
        if pane.config.venue == target
            && pane.config.symbol == symbol
            && pane.config.dataset.is_none()
        {
            let _ = self.retry_pane_feed(index);
            self.ensure_symbol_catalog(&target, true, false);
            return true;
        }
        let target_supports_trades = self
            .adapter_provider
            .adapter(&target)
            .is_some_and(|adapter| adapter.descriptor().supports_trades());
        let before = self.capture_edit();
        self.live_feed.cancel_pane(index);
        let Some(pane) = self.data.panes.get_mut(index) else {
            return false;
        };
        pane.config.venue = target.clone();
        pane.config.symbol = symbol.to_owned();
        pane.config.dataset = None;
        if pane.config.timeframe.is_tick() && !target_supports_trades {
            pane.config.timeframe = Timeframe::M1;
        }
        self.reset_pane_runtime(index);
        self.ensure_symbol_catalog(&target, true, false);
        if index < self.data.visible_panes() {
            self.request_pane_history(index);
        } else {
            self.refresh_status_if_pane(index);
        }
        self.record_edit(label, before);
        true
    }

    /// Row index under physical pointer `(x_px, y_px)` inside the results list, using the
    /// rendered list bounds, the virtual list scroll offset and the fixed row height.
    pub(crate) fn symbol_search_row_at(
        &self,
        out: &UiOutput,
        dpi: f32,
        x_px: f32,
        y_px: f32,
    ) -> Option<usize> {
        let list = ids::symbol_search_list();
        let bounds = out.find(list)?.bounds;
        if x_px < bounds.x
            || x_px >= bounds.x + bounds.w
            || y_px < bounds.y
            || y_px >= bounds.y + bounds.h
        {
            return None;
        }
        let dpi = if dpi.is_finite() && dpi > 0.0 {
            dpi
        } else {
            1.0
        };
        let logical_y = y_px / dpi;
        let list_top = bounds.y / dpi;
        let scroll = self.ui.scroll_offset(list).unwrap_or(0.0);
        let row = ((logical_y - list_top + scroll) / SYMBOL_SEARCH_ROW_HEIGHT).floor();
        if !row.is_finite() || row < 0.0 {
            return None;
        }
        let index = row as usize;
        (index < self.data.symbol_search.rows.len()).then_some(index)
    }

    /// Raw input handled by the symbol search popup (when open) or typing on the focused
    /// chart (opening the popup seeded with the first printable character).
    pub(crate) fn handle_symbol_search_input(
        &mut self,
        events: &[InputEvent],
        out: &UiOutput,
        dpi: f32,
    ) {
        let modal_active = out.active_modal == Some(ids::symbol_search_modal());
        if !(self.data.symbol_search.open && modal_active) {
            // The popup was just opened by an action this frame (modal appears next frame),
            // or is already closed: only the chart-typing shortcut remains.
            if self.data.symbol_search.open {
                return;
            }
            let blocked = out.active_modal.is_some()
                || out.palette_open
                || out.popup_open
                || has_popup_semantics(out);
            if blocked || role_takes_typing(focused_role(out)) {
                return;
            }
            for event in events {
                if let InputEvent::TextInput(text) = event {
                    let seed: String = text
                        .chars()
                        .filter(|character| !character.is_control())
                        .take(32)
                        .collect();
                    if !seed.is_empty() {
                        self.open_symbol_search(Some(&seed));
                        break;
                    }
                }
            }
            return;
        }
        // Menus/dropdowns opened from inside the popup own the keyboard and pointer (also on
        // the frame that closes them: the option click is delivered as DropdownSelected and
        // must not also be treated as a row click on the list behind the popup).
        if out.popup_open || has_popup_semantics(out) {
            return;
        }
        let role = focused_role(out);
        let search_input_focused = out.focused == Some(ids::symbol_search_input());
        let logical_h = self.data.viewport.height_px as f32 / dpi.max(0.5);
        let page_rows = ((symbol_search_list_height(logical_h) / SYMBOL_SEARCH_ROW_HEIGHT).floor()
            as isize)
            .max(1);
        let list_focused = role == Some(Role::List);
        let dropdown_focused = role == Some(Role::ComboBox);
        for event in events {
            match event {
                InputEvent::TextInput(text) if !search_input_focused => {
                    let filtered: String = text
                        .chars()
                        .filter(|character| !character.is_control())
                        .collect();
                    if !filtered.is_empty() {
                        let mut query = self.data.symbol_search.query.clone();
                        query.push_str(&filtered);
                        self.symbol_search_set_query(query);
                    }
                }
                InputEvent::KeyDown { key, modifiers, .. } => {
                    if modifiers.ctrl || modifiers.alt {
                        continue;
                    }
                    match key {
                        Key::Up if !list_focused && !dropdown_focused => {
                            self.symbol_search_move_selection(-1);
                        }
                        Key::Down if !list_focused && !dropdown_focused => {
                            self.symbol_search_move_selection(1);
                        }
                        Key::PageUp if !list_focused && !dropdown_focused => {
                            self.symbol_search_move_selection(-page_rows);
                        }
                        Key::PageDown if !list_focused && !dropdown_focused => {
                            self.symbol_search_move_selection(page_rows);
                        }
                        Key::Backspace
                            if !search_input_focused && !dropdown_focused && !list_focused =>
                        {
                            let mut query = self.data.symbol_search.query.clone();
                            if query.pop().is_some() {
                                self.symbol_search_set_query(query);
                            }
                        }
                        _ => {}
                    }
                }
                InputEvent::MouseMove { x, y } => {
                    if let Some(index) = self.symbol_search_row_at(out, dpi, *x, *y)
                        && self.data.symbol_search.selected != index
                    {
                        // Mouse hover moves the selection (and keyboard navigation resumes
                        // from the hovered row).
                        self.data.symbol_search.selected = index;
                    }
                }
                InputEvent::MouseDown {
                    button: MouseButton::Left,
                    x,
                    y,
                    ..
                } => {
                    if let Some(index) = self.symbol_search_row_at(out, dpi, *x, *y) {
                        self.data.symbol_search.selected = index;
                        self.symbol_search_activate(index);
                        break;
                    }
                }
                _ => {}
            }
        }
    }
}

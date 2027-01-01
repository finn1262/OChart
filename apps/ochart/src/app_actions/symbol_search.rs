//! Centred multi-source symbol search: open/close, local filtering and grouping, keyboard and
//! pointer navigation, group expansion, and loading the chosen venue + symbol in one edit.

use super::*;
use crate::ids;
use crate::state::{
    DisplayRowRef, SYMBOL_SEARCH_ROW_HEIGHT, SymbolSearchState, symbol_search_list_height,
};
use crate::symbol_search::{self, SearchFilters, SearchRow};
use ochart_adapters::{AssetClass, ExchangeType, MarketType};
use ochart_platform::{InputEvent, Key, MouseButton};
use ochart_render::DisplayItem;
use ochart_ui::{Role, UiAction, UiOutput};

/// Rebuilds the flattened display index for `state.rows` without re-running the search.
fn rebuild_display_map(state: &mut SymbolSearchState) {
    state.display_map.clear();
    for (row_index, row) in state.rows.iter().enumerate() {
        match row {
            SearchRow::Hit(_) => state.display_map.push((row_index, None)),
            SearchRow::Group { hits, expanded, .. } => {
                state.display_map.push((row_index, None));
                if *expanded {
                    for hit_index in 0..hits.len() {
                        state.display_map.push((row_index, Some(hit_index)));
                    }
                }
            }
        }
    }
    if state.display_map.is_empty() {
        state.selected = 0;
    } else {
        state.selected = state.selected.min(state.display_map.len() - 1);
    }
}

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

/// True when a dropdown/menu popup is open (including on the frame it closes).
fn popup_active(out: &UiOutput) -> bool {
    out.popup_open || crate::app::has_popup_semantics(out)
}

impl App {
    /// Handles all UI actions emitted while the symbol search popup is open. Returns true
    /// when the action was consumed (so generic toolbar/dialog handlers never see it).
    pub(crate) fn handle_symbol_search_action(&mut self, action: &UiAction, _now_ms: i64) -> bool {
        if !self.data.symbol_search.open {
            return false;
        }
        match action {
            UiAction::Clicked(widget) => {
                if *widget == ids::symbol_search_clear() {
                    self.symbol_search_set_query(String::new());
                    self.ui.select_text_all(ids::symbol_search_input());
                    true
                } else if *widget == ids::symbol_search_category() {
                    let next = if self.data.symbol_search.filters.category.is_some() {
                        None
                    } else {
                        self.data
                            .symbol_search
                            .available_categories
                            .first()
                            .copied()
                    };
                    self.set_symbol_search_category(next);
                    true
                } else if *widget == ids::symbol_search_category_clear() {
                    self.set_symbol_search_category(None);
                    true
                } else if let Some(ticker) =
                    self.data
                        .symbol_search
                        .rows
                        .iter()
                        .find_map(|row| match row {
                            SearchRow::Group { ticker, .. }
                                if *widget == ids::symbol_search_group_toggle(ticker) =>
                            {
                                Some(ticker.clone())
                            }
                            _ => None,
                        })
                {
                    self.toggle_symbol_search_group(&ticker);
                    true
                } else {
                    false
                }
            }
            UiAction::DropdownSelected { id, index } => {
                if *id == ids::symbol_search_source() {
                    let source = index
                        .checked_sub(1)
                        .and_then(|slot| self.data.symbol_search.available_sources.get(slot))
                        .cloned();
                    self.set_symbol_search_source(source);
                    true
                } else if *id == ids::symbol_search_market() {
                    let market = index
                        .checked_sub(1)
                        .and_then(|slot| self.data.symbol_search.available_market_types.get(slot))
                        .copied();
                    self.set_symbol_search_market(market);
                    true
                } else if *id == ids::symbol_search_exchange_type() {
                    let exchange = index
                        .checked_sub(1)
                        .and_then(|slot| self.data.symbol_search.available_exchange_types.get(slot))
                        .copied();
                    self.set_symbol_search_exchange_type(exchange);
                    true
                } else {
                    false
                }
            }
            UiAction::TextChanged { id, text } if *id == ids::symbol_search_input() => {
                self.symbol_search_set_query(text.clone());
                true
            }
            UiAction::TextCancelled { id, .. } if *id == ids::symbol_search_input() => {
                // Escape in the search field closes the popup on the first press.
                self.close_symbol_search();
                true
            }
            UiAction::TextSubmitted { id, .. } if *id == ids::symbol_search_input() => {
                let selected = self.data.symbol_search.selected;
                self.symbol_search_activate(selected);
                true
            }
            UiAction::ListSelected { id, index } if *id == ids::symbol_search_list() => {
                let count = self.data.symbol_search.display_map.len();
                if *index < count {
                    self.data.symbol_search.selected = *index;
                }
                true
            }
            UiAction::ListItemActivated { id, .. } if *id == ids::symbol_search_list() => {
                // Single-click activation is handled from raw MouseDown (so '+N' toggles never
                // activate), and keyboard Enter is handled from raw KeyDown / TextSubmitted.
                true
            }
            UiAction::ModalClosed(modal) if *modal == ids::symbol_search_modal() => {
                self.close_symbol_search();
                true
            }
            _ => false,
        }
    }

    /// Opens the centred symbol search popup. With `seed = None` (ticker button or command)
    /// the query is the active pane's current symbol, fully selected so typing replaces it;
    /// with `Some(seed)` (first character typed on the chart) the seed is the initial query.
    pub(crate) fn open_symbol_search(&mut self, seed: Option<&str>) {
        if self.data.dialog.is_some() {
            return;
        }
        let query: String = match seed {
            Some(text) => text
                .chars()
                .filter(|character| !character.is_control())
                .take(64)
                .collect(),
            None => self.data.panes[self.data.active_index()]
                .config
                .symbol
                .clone(),
        };
        let state = &mut self.data.symbol_search;
        state.open = true;
        state.query = query;
        state.filters = SearchFilters::default();
        state.expanded.clear();
        state.selected = 0;
        state.notices.clear();
        self.ui
            .set_text(ids::symbol_search_input(), &self.data.symbol_search.query);
        if seed.is_none() {
            self.ui.select_text_all(ids::symbol_search_input());
        }
        self.ui.set_scroll_offset(ids::symbol_search_list(), 0.0);
        self.refresh_symbol_search_results(false);
        self.prewarm_symbol_catalogs();
    }

    /// Closes the symbol search popup and clears its transient results (the toolkit restores
    /// keyboard focus to the widget that opened the modal).
    pub(crate) fn close_symbol_search(&mut self) {
        let state = &mut self.data.symbol_search;
        *state = SymbolSearchState::default();
        self.ui.set_text(ids::symbol_search_input(), "");
    }

    /// Recomputes available filter values, ranked/grouped rows, notices and footer summary
    /// from the loaded catalogs only (no network or disk IO on the UI thread).
    pub(crate) fn refresh_symbol_search_results(&mut self, reset_scroll: bool) {
        if !self.data.symbol_search.open {
            return;
        }
        let catalog = &self.data.symbol_catalog;
        let categories = symbol_search::available_categories(catalog);
        let sources = symbol_search::available_sources(catalog);
        let filters = &self.data.symbol_search.filters;
        // Clamp persisted filters to values the loaded data actually supports.
        let category = filters.category.filter(|value| categories.contains(value));
        let source = filters
            .source
            .as_deref()
            .and_then(|code| {
                sources
                    .iter()
                    .find(|candidate| candidate.eq_ignore_ascii_case(code))
            })
            .cloned();
        let scope = source.as_deref();
        let market_types = symbol_search::available_market_types(catalog, scope);
        let exchange_types = symbol_search::available_exchange_types(catalog, scope);
        let market_type = filters
            .market_type
            .filter(|value| market_types.contains(value));
        let exchange_type = filters
            .exchange_type
            .filter(|value| exchange_types.contains(value));
        let effective = SearchFilters {
            category,
            source,
            market_type,
            exchange_type,
        };
        let query = self.data.symbol_search.query.clone();
        let parsed = symbol_search::parse_query(catalog, &query);
        let hits = symbol_search::search_symbols(catalog, &query, &effective);
        let rows = symbol_search::group_hits(hits, &self.data.symbol_search.expanded);
        let notices = symbol_search::failed_source_notices(catalog);
        let scope_total = match effective.source.as_deref() {
            Some(venue) => catalog.get(venue).map_or(0, |entry| entry.symbol_count()),
            None => catalog.total_symbols(),
        };
        let scope_sources = match effective.source.as_deref() {
            Some(venue) => usize::from(
                catalog
                    .get(venue)
                    .is_some_and(|entry| entry.symbol_count() > 0),
            ),
            None => sources.len(),
        };
        let mut refreshing = 0usize;
        for venue in catalog.venues() {
            if effective
                .source
                .as_deref()
                .is_some_and(|filter| !venue.eq_ignore_ascii_case(filter.trim()))
            {
                continue;
            }
            if catalog.get(&venue).is_some_and(|entry| {
                *entry.status() == crate::symbol_catalog::CatalogStatus::Loading
            }) {
                refreshing += 1;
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
        if !notices.is_empty() {
            summary.push_str(&format!(" | {} refresh failed", notices.len()));
        }
        let revision = catalog.revision();
        let state = &mut self.data.symbol_search;
        state.filters = effective;
        state.available_categories = categories;
        state.available_sources = sources;
        state.available_market_types = market_types;
        state.available_exchange_types = exchange_types;
        state.rows = rows;
        state.notices = notices;
        state.summary = summary;
        state.catalog_revision = revision;
        // A `source:` prefix narrows the result set to that venue; reflect it in the dropdown
        // scope so type/exchange options match the rows actually shown.
        if let Some(prefix) = parsed.source.as_deref()
            && state.filters.source.as_deref() != Some(prefix)
        {
            state.available_market_types =
                symbol_search::available_market_types(catalog, Some(prefix));
            state.available_exchange_types =
                symbol_search::available_exchange_types(catalog, Some(prefix));
        }
        rebuild_display_map(state);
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

    /// Sets or clears the source filter (canonical venue code).
    pub(crate) fn set_symbol_search_source(&mut self, source: Option<String>) {
        if !self.data.symbol_search.open {
            return;
        }
        self.data.symbol_search.filters.source = source;
        self.data.symbol_search.selected = 0;
        self.refresh_symbol_search_results(true);
    }

    /// Sets or clears the market-type filter.
    pub(crate) fn set_symbol_search_market(&mut self, market: Option<MarketType>) {
        if !self.data.symbol_search.open {
            return;
        }
        self.data.symbol_search.filters.market_type = market;
        self.data.symbol_search.selected = 0;
        self.refresh_symbol_search_results(true);
    }

    /// Sets or clears the exchange-type (CEX/DEX) filter.
    pub(crate) fn set_symbol_search_exchange_type(&mut self, exchange: Option<ExchangeType>) {
        if !self.data.symbol_search.open {
            return;
        }
        self.data.symbol_search.filters.exchange_type = exchange;
        self.data.symbol_search.selected = 0;
        self.refresh_symbol_search_results(true);
    }

    /// Sets or clears the asset-class category filter.
    pub(crate) fn set_symbol_search_category(&mut self, category: Option<AssetClass>) {
        if !self.data.symbol_search.open {
            return;
        }
        self.data.symbol_search.filters.category = category;
        self.data.symbol_search.selected = 0;
        self.refresh_symbol_search_results(true);
    }

    /// Toggles expansion of the group for `ticker` without closing the popup or re-searching.
    pub(crate) fn toggle_symbol_search_group(&mut self, ticker: &str) {
        let state = &mut self.data.symbol_search;
        if !state.open {
            return;
        }
        if !state.expanded.remove(ticker) {
            state.expanded.insert(ticker.to_owned());
        }
        for row in &mut state.rows {
            if let SearchRow::Group {
                ticker: group_ticker,
                expanded,
                ..
            } = row
                && group_ticker == ticker
            {
                *expanded = state.expanded.contains(ticker);
            }
        }
        rebuild_display_map(state);
    }

    /// Moves the selected row by `delta` rows (clamped to the first/last display row).
    pub(crate) fn symbol_search_move_selection(&mut self, delta: isize) {
        let state = &mut self.data.symbol_search;
        let len = state.display_map.len();
        if len == 0 {
            state.selected = 0;
            return;
        }
        let last = len as isize - 1;
        let next = (state.selected as isize + delta).clamp(0, last);
        state.selected = next as usize;
    }

    /// Loads the row at `index`: closes the popup and switches the active pane to the row's
    /// exact venue, market type, symbol and expiry in a single edit (one feed cancellation,
    /// one reset, one history request). Timeframe and indicators are preserved and saved
    /// drawings are stashed and restored per symbol by [`Self::set_pane_instrument`].
    pub(crate) fn symbol_search_activate(&mut self, index: usize) {
        let hit = self
            .data
            .symbol_search
            .display_row(index)
            .and_then(|row| row.primary_hit().cloned());
        let Some(hit) = hit else {
            return;
        };
        self.close_symbol_search();
        let pane = self.data.active_index();
        let _ = self.set_pane_instrument(
            pane,
            &hit.venue,
            hit.symbol.symbol(),
            hit.symbol.market_type(),
            hit.symbol.expiry(),
            "Change symbol",
        );
    }

    /// Switches pane `index` to one exact live instrument identity in a single undoable edit.
    ///
    /// Full identity (venue, market type, symbol and dated-futures expiry) determines the
    /// pane's [`crate::state::PaneConfig::series_key`], so spot and perpetual contracts sharing
    /// a ticker never share a feed, cache, drawing or setting. Re-selecting the same full
    /// identity retries an offline feed.
    pub fn set_pane_instrument(
        &mut self,
        index: usize,
        venue: &str,
        symbol: &str,
        market_type: MarketType,
        expiry: Option<ochart_adapters::Expiry>,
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
            && pane.config.market_type == market_type
            && pane.config.expiry == expiry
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
        self.stash_pane_drawings(index);
        self.live_feed.cancel_pane(index);
        let Some(pane) = self.data.panes.get_mut(index) else {
            return false;
        };
        pane.config.venue = target.clone();
        pane.config.symbol = symbol.to_owned();
        pane.config.market_type = market_type;
        pane.config.expiry = expiry;
        pane.config.dataset = None;
        if crate::trade_bars::uses_trade_feed(pane.config.timeframe) && !target_supports_trades {
            pane.config.timeframe = Timeframe::M1;
        }
        self.reset_pane_runtime(index);
        self.load_pane_series_drawings(index);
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
        (index < self.data.symbol_search.display_map.len()).then_some(index)
    }

    /// Ticker whose '+N' / '-N' control inside the hovered group row contains physical
    /// `(x_px, y_px)`. The control is a non-focusable badge inside a virtual-list row, so its
    /// bounds come from the painted display list rather than the row's semantics node.
    fn symbol_search_group_toggle_at(
        &self,
        out: &UiOutput,
        dpi: f32,
        x_px: f32,
        y_px: f32,
    ) -> Option<String> {
        let index = self.symbol_search_row_at(out, dpi, x_px, y_px)?;
        let DisplayRowRef::Group {
            ticker,
            hits,
            expanded,
        } = self.data.symbol_search.display_row(index)?
        else {
            return None;
        };
        let extra = hits.len().saturating_sub(1);
        let label = if expanded {
            format!("-{extra}")
        } else {
            format!("+{extra}")
        };
        let row = out.find(ids::symbol_search_list().child(&format!("item#{index}")))?;
        let scale = dpi.max(0.5);
        let text_width = (label.chars().count() as f32 * 8.5 + 12.0) * scale;
        for item in &out.display_list.items {
            if let DisplayItem::Text { text, x, y, .. } = item
                && text == &label
                && *y >= row.bounds.y
                && *y <= row.bounds.bottom()
                && x_px >= *x - 10.0 * scale
                && x_px <= *x + text_width
                && y_px >= *y - 4.0 * scale
                && y_px <= *y + 18.0 * scale
            {
                return Some(ticker.to_owned());
            }
        }
        None
    }

    /// Raw input handled by the symbol search popup (when open) or typing on the focused
    /// chart (opening the popup seeded with the first printable character).
    pub(crate) fn handle_symbol_search_input(
        &mut self,
        events: &[InputEvent],
        out: &UiOutput,
        dpi: f32,
    ) {
        // The grouped timeframe menu owns typing while it is open.
        if self.data.timeframe_menu.open {
            return;
        }
        // Track modifiers so Ctrl/Alt+letter never triggers the chart-typing shortcut.
        for event in events {
            match event {
                InputEvent::ModifiersChanged(mods) => self.data.symbol_search.modifiers = *mods,
                InputEvent::KeyDown { modifiers, .. }
                | InputEvent::KeyUp { modifiers, .. }
                | InputEvent::MouseDown { modifiers, .. }
                | InputEvent::MouseUp { modifiers, .. }
                | InputEvent::Wheel { modifiers, .. } => {
                    self.data.symbol_search.modifiers = *modifiers;
                }
                _ => {}
            }
        }
        let modal_active = out.active_modal == Some(ids::symbol_search_modal());
        if !(self.data.symbol_search.open && modal_active) {
            // The popup was just opened by an action this frame (modal appears next frame),
            // or is already closed: only the chart-typing shortcut remains.
            if self.data.symbol_search.open {
                return;
            }
            let blocked = out.active_modal.is_some()
                || out.palette_open
                || popup_active(out)
                || role_takes_typing(focused_role(out))
                || self.data.symbol_search.modifiers.ctrl
                || self.data.symbol_search.modifiers.alt;
            if blocked {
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
        // Dropdowns opened from inside the popup own the keyboard and pointer (also on the
        // frame that closes them: the option click is delivered as DropdownSelected and
        // must not also be treated as a row click on the list behind the popup).
        if popup_active(out) {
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
                        Key::Enter if list_focused && !dropdown_focused => {
                            let selected = self.data.symbol_search.selected;
                            self.symbol_search_activate(selected);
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
                    if let Some(ticker) = self.symbol_search_group_toggle_at(out, dpi, *x, *y) {
                        self.toggle_symbol_search_group(&ticker);
                        break;
                    }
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

//! Workspace document capture/hydration, preferences application, autosave/persistence enqueue,
//! snapshots and undo/redo edit history.

use super::*;

impl App {
    pub(crate) fn capture_view(&self) -> ViewSnapshot {
        ViewSnapshot {
            watchlist: self.data.watchlist.clone(),
            layout_mode: self.data.layout_mode,
            panes: self
                .data
                .panes
                .iter()
                .map(|pane| pane.config.clone())
                .collect(),
            active_pane: self.data.active_pane,
        }
    }

    pub(crate) fn build_document(&self) -> WorkspaceDocument {
        let mut doc = self.data.base_document.clone();
        doc.schema_version = SCHEMA_VERSION;
        doc.preferences.theme = match self.data.settings.theme {
            AppThemeKind::Dark => StoredTheme::Dark,
            AppThemeKind::Light => StoredTheme::Light,
            AppThemeKind::HighContrast => StoredTheme::System,
        };
        doc.preferences.timezone = self.data.settings.timezone.clone();
        doc.preferences.snap_to_ohlc = self.data.settings.magnet;
        doc.preferences.show_grid = self.data.settings.chart.show_grid;
        doc.preferences.show_crosshair = self.data.settings.chart.show_crosshair;
        doc.preferences.default_timeframe = self.data.panes[self.data.active_index()]
            .config
            .timeframe
            .code()
            .to_owned();
        doc.watchlists = vec![StoredWatchlist {
            id: String::from("default"),
            name: String::from("Watchlist"),
            entries: self
                .data
                .watchlist
                .iter()
                .map(|symbol| SeriesRef {
                    symbol: symbol.clone(),
                    venue: Some(String::from(DEMO_VENUE)),
                    timeframe: String::from("1m"),
                    ..SeriesRef::default()
                })
                .collect(),
        }];
        let layout_id = self.data.layout_mode.layout_id().to_owned();
        let panes: Vec<StoredPane> = self
            .data
            .panes
            .iter()
            .enumerate()
            .take(MAX_PANES)
            .map(|(index, pane)| {
                let config = &pane.config;
                let series = match &config.dataset {
                    Some(dataset) => SeriesRef {
                        symbol: dataset.clone(),
                        venue: Some(String::from(crate::state::DATASET_VENUE)),
                        timeframe: config.timeframe.code().to_owned(),
                        dataset_id: Some(dataset.clone()),
                        ..SeriesRef::default()
                    },
                    None => SeriesRef {
                        symbol: config.symbol.clone(),
                        venue: Some(config.venue.clone()),
                        timeframe: config.timeframe.code().to_owned(),
                        market_type: config.market_type,
                        expiry: config.expiry,
                        dataset_id: None,
                    },
                };
                StoredPane {
                    id: format!("pane{index}"),
                    title: None,
                    series: Some(series),
                }
            })
            .collect();
        let layout = Layout {
            id: layout_id.clone(),
            name: String::from("Main"),
            active_pane: self.data.active_index().min(panes.len().saturating_sub(1)),
            panes,
        };
        doc.active_layout = Some(layout.id.clone());
        doc.layouts = vec![layout];
        // Studies of every pane slot (including hidden panes) bound to pane ids.
        let mut stored_studies = Vec::new();
        for (index, pane) in self.data.panes.iter().enumerate().take(MAX_PANES) {
            for study in &pane.studies {
                stored_studies.push(StoredStudy {
                    id: format!("p{index}-{}", study.id),
                    indicator_id: study.indicator_id.clone(),
                    layout_id: Some(layout_id.clone()),
                    pane_id: Some(format!("pane{index}")),
                    label: None,
                    visible: study.visible,
                    settings: studies::settings_to_storage(&study.settings),
                });
            }
        }
        doc.studies = stored_studies;
        // Drawings of every pane slot in data space, bound to the pane's venue + symbol; records
        // for other symbols/layouts are preserved from the inactive store.
        let mut stored_drawings = Vec::new();
        for (index, pane) in self.data.panes.iter().enumerate().take(MAX_PANES) {
            let binding = drawings_ui::pane_series_binding(&pane.config);
            for drawing in pane.chart.snapshot_drawings() {
                if let Some(stored) =
                    drawings_ui::drawing_to_storage_binding(index, &layout_id, &binding, &drawing)
                {
                    stored_drawings.push(stored);
                }
            }
        }
        stored_drawings.extend(self.data.inactive_drawings.iter().cloned());
        doc.drawings = stored_drawings;
        // Lossy workspace mirror of the alert rules; the authoritative rule definitions and all
        // runtime state live in the `alert-state.json` sidecar written by the persistence worker.
        doc.alerts = self
            .alerts
            .engine
            .rules()
            .iter()
            .map(crate::alerts_ui::rule_to_record)
            .collect();
        doc
    }

    pub(crate) fn enqueue_persist(&mut self, snapshot: bool) {
        if self.data.persist_in_flight {
            self.data.persist_pending_snapshot |= snapshot;
            self.data.autosave = AutosaveState::Pending;
            return;
        }
        let seq = self.data.persist_seq.wrapping_add(1).max(1);
        self.data.persist_seq = seq;
        let doc = self.build_document();
        let sent = self.persist.save(
            seq,
            doc,
            snapshot,
            self.data.settings.clone(),
            self.data.show_watchlist,
            self.data.now_ms,
            self.alerts.state_json(),
        );
        if sent {
            self.data.persist_in_flight = true;
            self.data.persist_sent_seq = seq;
            self.data.dirty = false;
            self.data.autosave = AutosaveState::Pending;
        } else {
            self.data.autosave =
                AutosaveState::Failed(String::from("persistence worker is not running"));
            self.push_error_toast(
                "Save failed",
                "The background persistence worker is not running.",
            );
        }
    }

    pub(crate) fn mark_dirty(&mut self) {
        self.data.dirty = true;
        self.data.autosave = AutosaveState::Pending;
        self.data.last_change_ms = self.data.now_ms;
    }

    pub(super) fn maybe_autosave(&mut self, now_ms: i64) {
        if self.data.persist_in_flight {
            return;
        }
        if self.data.dirty {
            if now_ms.saturating_sub(self.data.last_change_ms) < AUTOSAVE_DEBOUNCE_MS {
                return;
            }
            let snapshot =
                now_ms.saturating_sub(self.data.last_snapshot_ms) >= AUTOSAVE_SNAPSHOT_INTERVAL_MS;
            self.enqueue_persist(snapshot);
        }
    }

    /// Enqueues a workspace snapshot on the persistence worker (never blocks the UI thread).
    pub fn save_snapshot(&mut self) -> Result<(), String> {
        self.data.persist_notify_save = true;
        if self.data.persist_in_flight {
            self.data.persist_pending_snapshot = true;
            self.data.autosave = AutosaveState::Pending;
            return Ok(());
        }
        self.enqueue_persist(true);
        if self.data.persist_in_flight {
            Ok(())
        } else {
            Err(String::from("persistence worker is not running"))
        }
    }

    pub(crate) fn capture_edit(&self) -> EditSnapshot {
        EditSnapshot {
            view: self.capture_view(),
            drawings: self
                .data
                .panes
                .iter()
                .map(|pane| pane.chart.snapshot_drawings())
                .collect(),
            studies: self
                .data
                .panes
                .iter()
                .map(|pane| snapshot_studies(&pane.studies))
                .collect(),
        }
    }

    pub(crate) fn record_edit(&mut self, label: &str, before: EditSnapshot) {
        let after = self.capture_edit();
        if after != before {
            self.data.history.record(label, before);
            self.mark_dirty();
        }
    }

    /// Rebinds every layout-bound inactive drawing to the currently active layout id so
    /// switching layouts (including undo/redo of a layout change) never strands stashed
    /// per-symbol drawings or leaves a record referencing a layout missing from the saved
    /// document.
    pub(crate) fn relabel_inactive_drawings_layout(&mut self) {
        let layout_id = self.data.layout_mode.layout_id().to_owned();
        drawings_ui::rebind_stored_drawings_layout(&mut self.data.inactive_drawings, &layout_id);
    }

    fn apply_view_snapshot(&mut self, view: ViewSnapshot) -> Vec<usize> {
        // A snapshot can replace any pane's source; end replay cleanly before touching panes.
        let _ = self.end_replay_for_reset("Restoring the view");
        let view = view.sanitized();
        let old_watchlist = self.data.watchlist.clone();
        self.data.watchlist = view.watchlist;
        self.data.layout_mode = view.layout_mode;
        self.data.maximized_pane = None;
        self.relabel_inactive_drawings_layout();
        self.data.active_pane = view
            .active_pane
            .min(view.layout_mode.pane_count().max(1) - 1);
        let mut reloaded = Vec::new();
        for (index, config) in view.panes.into_iter().enumerate() {
            let changed = self
                .data
                .panes
                .get(index)
                .is_some_and(|pane| pane.config != config);
            if changed {
                self.stash_pane_drawings(index);
                self.data.panes[index].config = config;
                self.reset_pane_runtime(index);
                self.load_pane_series_drawings(index);
                reloaded.push(index);
            }
        }
        if self.data.watchlist != old_watchlist {
            self.request_quotes();
        }
        reloaded
    }

    fn restore_edit(&mut self, target: EditSnapshot) {
        let _reloaded = self.apply_view_snapshot(target.view);
        for index in 0..self.data.panes.len().min(MAX_PANES) {
            let target_drawings = target.drawings.get(index).cloned().unwrap_or_default();
            let current_drawings = self.data.panes[index].chart.snapshot_drawings();
            if current_drawings != target_drawings {
                self.data.panes[index]
                    .chart
                    .restore_drawings(target_drawings);
            }
            let target_studies = target.studies.get(index).cloned().unwrap_or_default();
            let current_studies = snapshot_studies(&self.data.panes[index].studies);
            if current_studies != target_studies {
                self.data.panes[index].studies = studies::restore_studies(&target_studies);
                self.rebuild_pane_study_plots(index);
                self.submit_studies(index);
            }
        }
        self.data.selected_drawings.clear();
        if let Some(primary) = self.data.panes[self.data.active_index()].chart.selection {
            self.data.selected_drawings.push(primary);
        }
        self.sync_visible_loads();
        self.mark_dirty();
    }

    /// Undoes the most recent undoable edit (view, drawings or studies). While replay is active
    /// the live view is restored first (ending replay cleanly) so the undo never mutates a
    /// replaying pane in place.
    pub fn undo(&mut self) -> bool {
        self.end_replay_for_reset("Undo");
        let current = self.capture_edit();
        let Some((_label, target)) = self.data.history.undo(&current) else {
            return false;
        };
        self.restore_edit(target);
        true
    }

    /// Redoes the most recently undone edit. While replay is active the live view is restored
    /// first (ending replay cleanly).
    pub fn redo(&mut self) -> bool {
        self.end_replay_for_reset("Redo");
        let current = self.capture_edit();
        let Some((_label, target)) = self.data.history.redo(&current) else {
            return false;
        };
        self.restore_edit(target);
        true
    }
}

pub(super) fn hydrate_document(
    data: &mut AppData,
    document: &WorkspaceDocument,
    warnings: &mut Vec<String>,
) {
    data.settings.magnet = document.preferences.snap_to_ohlc;
    // Grid/crosshair visibility mirrors the workspace preferences; the sidecar `chart.*` block
    // (written by this app version) overrides them when present.
    data.settings.chart.show_grid = document.preferences.show_grid;
    data.settings.chart.show_crosshair = document.preferences.show_crosshair;
    if TimeZone::bundled(&document.preferences.timezone).is_some() {
        data.settings.timezone = document.preferences.timezone.clone();
    } else {
        data.settings.timezone = String::from("UTC");
    }
    data.settings.theme = match document.preferences.theme {
        StoredTheme::Dark => AppThemeKind::Dark,
        StoredTheme::Light => AppThemeKind::Light,
        StoredTheme::System => AppThemeKind::HighContrast,
    };
    if let Some(list) = document
        .watchlists
        .iter()
        .find(|list| list.id == "default")
        .or_else(|| document.watchlists.first())
    {
        let mut symbols: Vec<String> = Vec::new();
        for entry in &list.entries {
            let symbol = entry.symbol.trim();
            if !symbol.is_empty() && !symbols.iter().any(|item| item == symbol) {
                symbols.push(symbol.to_owned());
            }
        }
        data.watchlist = symbols;
    } else {
        data.watchlist = DEFAULT_WATCHLIST
            .iter()
            .map(|symbol| (*symbol).to_owned())
            .collect();
    }
    let layout = document
        .active_layout
        .as_deref()
        .and_then(|id| document.layouts.iter().find(|layout| layout.id == id))
        .or_else(|| {
            document
                .layouts
                .iter()
                .find(|layout| layout.id.starts_with("main."))
        });
    let mut doc_layout_id: Option<String> = None;
    if let Some(layout) = layout {
        doc_layout_id = Some(layout.id.clone());
        data.layout_mode =
            LayoutMode::from_layout_id(&layout.id).unwrap_or(match layout.panes.len() {
                1 => LayoutMode::Single,
                2 => LayoutMode::TwoVertical,
                4 => LayoutMode::FourGrid,
                _ => LayoutMode::Single,
            });
        // Reset pane configs to defaults for all four slots, then apply persisted panes.
        for (index, symbol) in PANE_DEFAULT_SYMBOLS.iter().enumerate() {
            data.panes[index].config = PaneConfig::demo(*symbol, Timeframe::M1);
        }
        for (index, pane) in layout.panes.iter().take(MAX_PANES).enumerate() {
            if let Some(series) = &pane.series {
                let parsed = series
                    .timeframe
                    .parse::<Timeframe>()
                    .unwrap_or(Timeframe::M1);
                if let Some(dataset) = series
                    .dataset_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|name| !name.is_empty())
                {
                    // Datasets are frozen local bars with no trade feed: trade-derived panes
                    // fall back to 1m.
                    let timeframe = if crate::trade_bars::uses_trade_feed(parsed) {
                        Timeframe::M1
                    } else {
                        parsed
                    };
                    data.panes[index].config = PaneConfig::dataset(dataset, timeframe);
                } else if !series.symbol.trim().is_empty() {
                    let venue = series
                        .venue
                        .clone()
                        .filter(|venue| !venue.trim().is_empty())
                        .unwrap_or_else(|| String::from(DEMO_VENUE));
                    let supports_trades = data
                        .venue_catalog
                        .iter()
                        .find(|info| info.code.eq_ignore_ascii_case(&venue))
                        .is_some_and(|info| info.supports_trades);
                    let timeframe =
                        if crate::trade_bars::uses_trade_feed(parsed) && !supports_trades {
                            Timeframe::M1
                        } else {
                            parsed
                        };
                    data.panes[index].config = PaneConfig {
                        symbol: series.symbol.trim().to_owned(),
                        venue,
                        timeframe,
                        market_type: series.market_type,
                        expiry: series.expiry,
                        dataset: None,
                    };
                }
            }
        }
        data.active_pane = layout
            .active_pane
            .min(data.visible_panes().saturating_sub(1));
    } else {
        data.layout_mode = LayoutMode::Single;
        data.active_pane = 0;
    }
    let target_layout = data.layout_mode.layout_id().to_owned();
    // Reset every pane runtime and clear studies/drawings before hydrating.
    let theme_kind = data.settings.theme.chart_kind();
    for pane in &mut data.panes {
        pane.studies.clear();
        pane.bars.clear();
        pane.forming = None;
        pane.invalidate_study_bars();
        pane.request_id = 0;
        pane.load = PaneLoadState::Loading;
        pane.series_revision = pane.series_revision.saturating_add(1);
        pane.study_job_id = 0;
        pane.last_study_incremental = None;
        pane.last_study_elapsed_ms = None;
        pane.chart = Chart::empty(pane.chart_rect, chart_theme(theme_kind, 1.0, true));
    }
    // Studies bound to the active layout (including hidden pane slots).
    for stored in &document.studies {
        let bound_ok = match stored.layout_id.as_deref() {
            None => true,
            Some(id) => {
                id == target_layout
                    || doc_layout_id.as_deref() == Some(id)
                    || stored.pane_id.is_some()
            }
        };
        if !bound_ok {
            continue;
        }
        let pane_index = match stored.pane_id.as_deref() {
            Some(pane_id) => match drawings_ui::pane_index_from_id(pane_id) {
                Some(index) => index,
                None => {
                    warnings.push(format!(
                        "Skipped study '{}': unknown pane '{}'.",
                        stored.id, pane_id
                    ));
                    continue;
                }
            },
            None => data.active_index(),
        };
        let settings = match studies::settings_from_storage(
            &data.catalog,
            &stored.indicator_id,
            &stored.settings,
        ) {
            Ok(settings) => settings,
            Err(reason) => {
                warnings.push(format!("Skipped study '{}': {reason}.", stored.id));
                continue;
            }
        };
        let Some(descriptor) = data
            .catalog
            .get(&stored.indicator_id)
            .map(|definition| definition.descriptor().clone())
        else {
            warnings.push(format!(
                "Skipped study '{}': unknown indicator '{}'.",
                stored.id, stored.indicator_id
            ));
            continue;
        };
        let prefix = format!("p{pane_index}-");
        let mut base_id = stored
            .id
            .strip_prefix(&prefix)
            .unwrap_or(stored.id.as_str())
            .to_owned();
        if base_id.is_empty() {
            base_id = String::from("Study");
        }
        let mut instance_id = base_id.clone();
        let mut suffix = 1u32;
        while data.panes[pane_index]
            .studies
            .iter()
            .any(|study| study.id == instance_id)
        {
            suffix += 1;
            instance_id = format!("{base_id}.{suffix}");
        }
        let mut instance = StudyInstance::loading(
            instance_id,
            stored.indicator_id.clone(),
            descriptor.name().to_owned(),
            settings,
        );
        instance.visible = stored.visible;
        data.panes[pane_index].studies.push(instance);
    }
    // Drawings: allowed layout ids are the active document layout id and target layout id.
    let mut allowed_layouts: Vec<&str> = vec![target_layout.as_str()];
    if let Some(doc_id) = doc_layout_id.as_deref() {
        allowed_layouts.push(doc_id);
    }
    let pane_series: Vec<drawings_ui::SeriesBinding> = data
        .panes
        .iter()
        .take(MAX_PANES)
        .map(|pane| drawings_ui::pane_series_binding(&pane.config))
        .collect();
    let (restored, inactive) = drawings_ui::partition_stored_drawings_bindings(
        &document.drawings,
        &allowed_layouts,
        &pane_series,
        warnings,
    );
    for (index, drawings) in restored.into_iter().enumerate() {
        if !drawings.is_empty() {
            data.panes[index].chart.restore_drawings(drawings);
        }
    }
    data.inactive_drawings = inactive;
    // The app saves a single active layout; multi-layout documents may carry drawings bound to
    // other layouts. Keep those records (for their series/pane) but rebind them to the active
    // layout so they stay restorable and the saved document references only known layouts.
    drawings_ui::rebind_stored_drawings_layout(&mut data.inactive_drawings, &target_layout);
}

pub(super) fn build_recovery_notice(
    report: &RecoveryReport,
    skipped: &[String],
) -> Option<RecoveryNotice> {
    let mut notice = recovery_notice(report);
    if skipped.is_empty() {
        return notice;
    }
    let summary = format!(
        "Skipped {} invalid saved record(s); open Details.",
        skipped.len()
    );
    match &mut notice {
        Some(existing) => {
            existing.details.push(summary.clone());
            existing.warnings.extend(skipped.iter().cloned());
            existing.summary = format!("{} {}", existing.summary, summary);
        }
        None => {
            let mut warnings = skipped.to_vec();
            if warnings.is_empty() {
                warnings.push(summary.clone());
            }
            notice = Some(RecoveryNotice {
                summary,
                details: skipped.to_vec(),
                warnings,
            });
        }
    }
    notice
}

fn recovery_notice(report: &RecoveryReport) -> Option<RecoveryNotice> {
    if report.is_clean() {
        return None;
    }
    let mut details: Vec<String> = Vec::new();
    if report.fresh_start {
        details.push(String::from(
            "started fresh after quarantining corrupt workspace files",
        ));
    }
    if report.recovered_from_backup {
        details.push(String::from("restored the previous backup snapshot"));
    }
    if report.discarded_journal_tail || report.discarded_journal_records > 0 {
        details.push(format!(
            "discarded {} incomplete or corrupt journal record(s)",
            report.discarded_journal_records
        ));
    }
    if !report.quarantined_files.is_empty() {
        details.push(format!(
            "{} corrupt file(s) preserved beside the workspace",
            report.quarantined_files.len()
        ));
    }
    if details.is_empty() {
        details.push(format!("{} recovery warning(s)", report.warnings.len()));
    }
    let summary = format!("Workspace recovered ({}).", details.join("; "));
    let mut warnings = report.warnings.clone();
    for path in &report.quarantined_files {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        warnings.push(format!("Preserved corrupt file as {name}"));
    }
    if report.warnings_omitted > 0 {
        warnings.push(format!(
            "{} additional warning(s) were omitted.",
            report.warnings_omitted
        ));
    }
    if warnings.is_empty() {
        warnings.push(summary.clone());
    }
    let banner = format!(
        "Workspace recovered - {} warning(s) recorded; open Details.",
        warnings.len()
    );
    Some(RecoveryNotice {
        summary: banner,
        details,
        warnings,
    })
}

// Keep otherwise unused imports referenced for documentation/tests builds.
#[allow(dead_code)]
fn _keep_imports(
    _: Option<DrawingAnchor>,
    _: Option<WorkspaceImportMode>,
    _: Option<ExportJobState>,
) {
}

/// Applies UI-only sidecar preferences loaded from disk onto the app data.
pub(super) fn apply_loaded_prefs(data: &mut AppData, stored: &crate::prefs::StoredPrefs) {
    if let Some(theme) = stored.theme {
        data.settings.theme = theme;
    }
    data.settings.reduced_motion = stored.reduced_motion;
    data.settings.sound = stored.sound;
    data.settings.local_webhook_opt_in = stored.local_webhook;
    data.settings.swarm_workers = stored.swarm_workers;
    data.settings.swarm_budget_units = stored.swarm_budget;
    data.show_watchlist = stored.show_watchlist;
    data.settings.study_swarm_enabled = stored.study_swarm;
    data.settings.export_scale_2x = stored.export_scale_2x;
    data.settings.export_include_drawings = stored.export_include_drawings;
    data.settings.drawing_favourites = stored
        .drawing_favourites
        .iter()
        .copied()
        .filter(|tool| tool.is_drawing())
        .fold(Vec::new(), |mut tools, tool| {
            if !tools.contains(&tool) {
                tools.push(tool);
            }
            tools
        });
    data.settings.timeframe_favourites = stored.timeframe_favourites.clone();
    data.settings.timeframe_menu_intervals = stored.timeframe_menu_intervals.clone();
    data.settings.drawing_toolbar_offset = stored.drawing_toolbar_offset;
    data.settings.magnet_mode = stored.magnet_mode;
    data.settings.magnet = stored.magnet_mode.is_enabled();
    data.settings.keep_drawing = stored.keep_drawing;
    data.settings.snap_to_indicators = stored.snap_to_indicators;
    data.settings.always_remove_locked = stored.always_remove_locked;
    if let Some(chart) = &stored.chart {
        data.settings.chart = chart.clone().sanitized();
    }
}

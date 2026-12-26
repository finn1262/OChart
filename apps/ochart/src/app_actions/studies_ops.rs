//! Study operations: add/remove/reorder studies, study settings editor and compute-swarm
//! comparison.

use super::*;

impl App {
    pub(crate) fn add_study_to_active(&mut self, indicator_id: &str) {
        let pane_index = self.data.active_index();
        let before = self.capture_edit();
        let result = studies::add_study(
            &self.data.catalog,
            &mut self.data.panes[pane_index].studies,
            indicator_id,
        );
        match result {
            Ok(instance_id) => {
                self.rebuild_pane_study_plots(pane_index);
                self.record_edit("Add study", before);
                self.submit_studies(pane_index);
                let name = self.data.panes[pane_index]
                    .studies
                    .iter()
                    .find(|study| study.id == instance_id)
                    .map(|study| study.name.clone())
                    .unwrap_or_else(|| indicator_id.to_owned());
                self.push_toast(
                    StatusKind::Info,
                    "Study added",
                    format!("{name} added to the active pane."),
                    None,
                );
            }
            Err(error) => self.push_error_toast("Cannot add study", error),
        }
    }

    pub(crate) fn remove_study(&mut self, pane: usize, index: usize) {
        let Some(pane_runtime) = self.data.panes.get(pane) else {
            return;
        };
        if index >= pane_runtime.studies.len() {
            return;
        }
        let before = self.capture_edit();
        let removed = self.data.panes[pane].studies.remove(index);
        self.rebuild_pane_study_plots(pane);
        if self
            .data
            .study_editor
            .as_ref()
            .is_some_and(|editor| editor.pane == pane && editor.instance_id == removed.id)
        {
            self.data.study_editor = None;
        }
        self.record_edit("Remove study", before);
    }

    pub(crate) fn move_study(&mut self, pane: usize, index: usize, delta: i32) {
        let count = self.data.panes.get(pane).map_or(0, |p| p.studies.len());
        let Some(target) = index.checked_add_signed(delta as isize) else {
            return;
        };
        if index >= count || target >= count {
            return;
        }
        let before = self.capture_edit();
        self.data.panes[pane].studies.swap(index, target);
        self.rebuild_pane_study_plots(pane);
        self.record_edit("Reorder studies", before);
    }

    pub(crate) fn open_study_settings(&mut self, pane: usize, index: usize) {
        let Some(instance) = self
            .data
            .panes
            .get(pane)
            .and_then(|pane| pane.studies.get(index))
            .cloned()
        else {
            return;
        };
        self.data.study_editor = Some(StudyEditorState::new(pane, &instance));
        self.data.dialog = Some(Dialog::StudySettings);
    }

    pub(crate) fn reset_study_editor(&mut self) {
        let Some(editor) = self.data.study_editor.as_mut() else {
            return;
        };
        let Some(descriptor) = self
            .data
            .catalog
            .get(&editor.indicator_id)
            .map(|definition| definition.descriptor().clone())
        else {
            return;
        };
        editor.reset_to_defaults(&descriptor);
    }

    pub(super) fn study_editor_set_value(&mut self, input_id: &str, value: InputValue) {
        let catalog = &self.data.catalog;
        let Some(editor) = self.data.study_editor.as_mut() else {
            return;
        };
        editor.set_value(input_id, value);
        let _ = editor.validate(catalog);
    }

    pub(crate) fn apply_study_editor(&mut self) {
        let Some(editor) = self.data.study_editor.clone() else {
            return;
        };
        let mut editor = editor;
        let settings = match editor.validate(&self.data.catalog) {
            Ok(settings) => settings,
            Err(_) => {
                self.data.study_editor = Some(editor);
                return;
            }
        };
        let pane = editor.pane;
        let Some(instance_index) = self.data.panes.get(pane).and_then(|pane_runtime| {
            pane_runtime
                .studies
                .iter()
                .position(|study| study.id == editor.instance_id)
        }) else {
            self.close_dialog();
            return;
        };
        let before = self.capture_edit();
        {
            let instance = &mut self.data.panes[pane].studies[instance_index];
            instance.settings = settings;
            instance.mark_calculating();
        }
        self.rebuild_pane_study_plots(pane);
        self.data.study_editor = None;
        self.data.dialog = None;
        self.submit_studies(pane);
        self.record_edit("Change study settings", before);
    }

    pub(crate) fn run_swarm_compare(&mut self) {
        if self.data.swarm_compare.is_some() {
            return;
        }
        let pane_index = self.data.active_index();
        let pane = &self.data.panes[pane_index];
        self.data.swarm_compare_error = None;
        if pane.studies.is_empty() {
            self.data.swarm_compare_error = Some(String::from(
                "Add a study to the active pane before comparing.",
            ));
            return;
        }
        let Some(series) = pane.config.series_key() else {
            self.data.swarm_compare_error = Some(String::from("Invalid pane series."));
            return;
        };
        if !pane.is_loaded() || pane.bars.is_empty() {
            self.data.swarm_compare_error = Some(String::from(
                "The active pane has no loaded bars to compute.",
            ));
            return;
        }
        let specs: Vec<studies::StudySpec> = pane
            .studies
            .iter()
            .map(|study| studies::StudySpec {
                instance_id: study.id.clone(),
                indicator_id: study.indicator_id.clone(),
                settings: study.settings.clone(),
            })
            .collect();
        let request_id = self.data.study_job_counter;
        self.data.study_job_counter = self.data.study_job_counter.wrapping_add(1).max(1);
        self.data.swarm_compare_result = None;
        let sent = self.study_mgr.request_compute(StudyRequestMsg::Compare {
            request_id,
            series,
            revision: pane.series_revision,
            bars: Arc::new(pane.bars.clone()),
            workers: self.data.settings.swarm_workers as usize,
            budget_units: self.data.settings.swarm_budget_units,
            specs,
        });
        if sent {
            self.data.swarm_compare = Some(SwarmCompareState::Running { request_id });
        } else {
            self.data.swarm_compare_error = Some(String::from("The study worker is not running."));
        }
    }
}

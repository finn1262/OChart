//! Background persistence worker: workspace journal/snapshot writes, preference sidecar writes
//! and workspace export/import run on a dedicated thread so the UI thread never blocks on file
//! IO. The [`WorkspaceStore`] is owned by the worker after startup.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use ochart_storage::{WorkspaceDocument, WorkspaceStore, export_workspace, import_workspace};

use crate::prefs;
use crate::probe::{WorkHook, WorkKind};
use crate::state::AppSettings;

/// Requests sent from the UI thread to the persistence worker.
pub enum PersistRequest {
    /// Save the workspace document (journal append), optionally snapshot, then write prefs.
    Save {
        /// Monotonic request sequence used to match acknowledgements.
        seq: u64,
        /// Complete workspace document to persist (boxed to keep request variants compact).
        document: Box<WorkspaceDocument>,
        /// Whether to also write an atomic snapshot after saving the journal record.
        snapshot: bool,
        /// UI-only preferences written to the sidecar atomically (boxed to keep variants compact).
        settings: Box<AppSettings>,
        /// Whether the watchlist column is visible.
        show_watchlist: bool,
        /// UI clock timestamp of the request.
        now_ms: i64,
        /// Alert engine state JSON written to `alert-state.json` beside the workspace.
        alert_state: Option<String>,
    },
    /// Export the workspace as pretty JSON to `path`.
    Export {
        /// Request identifier matched against results.
        request_id: u64,
        /// Document to export.
        document: Box<WorkspaceDocument>,
        /// Destination path.
        path: PathBuf,
    },
    /// Read, validate and migrate a workspace JSON file.
    Import {
        /// Request identifier matched against results.
        request_id: u64,
        /// Source path.
        path: PathBuf,
    },
    /// Stop the worker after earlier requests finish.
    Shutdown,
}

/// Results sent from the persistence worker back to the UI thread.
pub enum PersistMessage {
    /// Document, optional snapshot and prefs were persisted.
    Saved {
        /// Matching request sequence.
        seq: u64,
        /// Whether a snapshot was written.
        snapshot: bool,
        /// UI timestamp carried from the request.
        now_ms: i64,
    },
    /// Persisting failed (journal, snapshot or prefs).
    SaveFailed {
        /// Matching request sequence.
        seq: u64,
        /// Whether a snapshot was requested.
        snapshot: bool,
        /// Human-readable error.
        error: String,
    },
    /// Workspace export finished; the payload is the exported byte length.
    Exported {
        /// Matching request identifier.
        request_id: u64,
        /// Destination path.
        path: PathBuf,
        /// Exported size in bytes or an error message.
        result: Result<u64, String>,
    },
    /// Workspace import finished.
    Imported {
        /// Matching request identifier.
        request_id: u64,
        /// Source path.
        path: PathBuf,
        /// Parsed, migrated and validated document or an error message.
        result: Result<Box<WorkspaceDocument>, String>,
    },
}

fn worker_loop(
    mut store: WorkspaceStore,
    receiver: Receiver<PersistRequest>,
    sender: Sender<PersistMessage>,
    hook: Arc<dyn WorkHook>,
) {
    while let Ok(request) = receiver.recv() {
        match request {
            PersistRequest::Save {
                seq,
                document,
                snapshot,
                settings,
                show_watchlist,
                now_ms,
                alert_state,
            } => {
                hook.on_work(WorkKind::Persistence);
                let outcome = store
                    .save_document(&document)
                    .map_err(|error| format!("workspace save failed: {error}"))
                    .and_then(|()| {
                        if snapshot {
                            store
                                .snapshot()
                                .map_err(|error| format!("workspace snapshot failed: {error}"))?;
                        }
                        Ok(())
                    })
                    .and_then(|()| {
                        let workspace_dir = store.dir().to_path_buf();
                        if let Some(json) = alert_state.as_deref() {
                            write_alert_state(&workspace_dir, json)
                                .map_err(|error| format!("alert state save failed: {error}"))?;
                        }
                        prefs::save_prefs(&workspace_dir, &settings, show_watchlist)
                            .map_err(|error| format!("preferences save failed: {error}"))
                    });
                let message = match outcome {
                    Ok(()) => PersistMessage::Saved {
                        seq,
                        snapshot,
                        now_ms,
                    },
                    Err(error) => PersistMessage::SaveFailed {
                        seq,
                        snapshot,
                        error,
                    },
                };
                if sender.send(message).is_err() {
                    break;
                }
            }
            PersistRequest::Export {
                request_id,
                document,
                path,
            } => {
                hook.on_work(WorkKind::Persistence);
                let result = export_workspace(&document, &path)
                    .map_err(|error| error.to_string())
                    .and_then(|()| {
                        fs::metadata(&path)
                            .map(|meta| meta.len())
                            .map_err(|error| format!("exported file is unreadable: {error}"))
                    });
                if sender
                    .send(PersistMessage::Exported {
                        request_id,
                        path,
                        result,
                    })
                    .is_err()
                {
                    break;
                }
            }
            PersistRequest::Import { request_id, path } => {
                hook.on_work(WorkKind::Persistence);
                let result = import_workspace(&path)
                    .map(Box::new)
                    .map_err(|error| error.to_string());
                if sender
                    .send(PersistMessage::Imported {
                        request_id,
                        path,
                        result,
                    })
                    .is_err()
                {
                    break;
                }
            }
            PersistRequest::Shutdown => break,
        }
    }
}

/// Atomically writes the alert engine state sidecar (temp file, `sync_all`, rename).
pub fn write_alert_state(workspace_dir: &Path, json: &str) -> std::io::Result<()> {
    use std::io::Write as _;
    let file_name = crate::alerts_ui::ALERT_STATE_FILE;
    fs::create_dir_all(workspace_dir)?;
    let target = workspace_dir.join(file_name);
    let temp = workspace_dir.join(format!("{file_name}.tmp"));
    let mut file = fs::File::create(&temp)?;
    file.write_all(json.as_bytes())?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temp, &target)
}

/// Owns the persistence worker thread and its channels.
pub struct PersistManager {
    sender: Sender<PersistRequest>,
    receiver: Receiver<PersistMessage>,
    handle: Option<JoinHandle<()>>,
}

impl PersistManager {
    /// Spawns the named `ochart-persist` worker owning `store`.
    pub fn spawn(store: WorkspaceStore, hook: Arc<dyn WorkHook>) -> Result<Self, String> {
        let (request_tx, request_rx) = mpsc::channel::<PersistRequest>();
        let (result_tx, result_rx) = mpsc::channel::<PersistMessage>();
        let handle = thread::Builder::new()
            .name(String::from("ochart-persist"))
            .spawn(move || worker_loop(store, request_rx, result_tx, hook))
            .map_err(|error| format!("failed to spawn persistence worker thread: {error}"))?;
        Ok(Self {
            sender: request_tx,
            receiver: result_rx,
            handle: Some(handle),
        })
    }

    /// Enqueues a save request; returns false when the worker has stopped.
    #[allow(clippy::too_many_arguments)]
    pub fn save(
        &self,
        seq: u64,
        document: WorkspaceDocument,
        snapshot: bool,
        settings: AppSettings,
        show_watchlist: bool,
        now_ms: i64,
        alert_state: Option<String>,
    ) -> bool {
        self.sender
            .send(PersistRequest::Save {
                seq,
                document: Box::new(document),
                snapshot,
                settings: Box::new(settings),
                show_watchlist,
                now_ms,
                alert_state,
            })
            .is_ok()
    }

    /// Enqueues a workspace export request.
    pub fn export(&self, request_id: u64, document: WorkspaceDocument, path: PathBuf) -> bool {
        self.sender
            .send(PersistRequest::Export {
                request_id,
                document: Box::new(document),
                path,
            })
            .is_ok()
    }

    /// Enqueues a workspace import request.
    pub fn import(&self, request_id: u64, path: PathBuf) -> bool {
        self.sender
            .send(PersistRequest::Import { request_id, path })
            .is_ok()
    }

    /// Drains finished persistence messages without blocking.
    pub fn poll(&self) -> Vec<PersistMessage> {
        self.receiver.try_iter().collect()
    }

    /// Sends shutdown and waits for every queued request to finish (used by app exit).
    pub fn shutdown_and_join(&mut self) {
        let _ = self.sender.send(PersistRequest::Shutdown);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for PersistManager {
    fn drop(&mut self) {
        self.shutdown_and_join();
    }
}

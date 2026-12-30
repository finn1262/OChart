//! Alerts feature wiring: DPAPI-backed secret store, signed-webhook delivery worker, native
//! notifications, rule-editor draft state, log formatting helpers and chart level lines.
//!
//! Secret values are stored only as DPAPI-protected blobs under `<app data>/secrets/<id>.bin`;
//! rule definitions, state JSON, workspace files, toasts and logs never contain the plaintext.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use ochart_alerts::{
    AlertClock, AlertDirection, AlertEngine, AlertEvent, AlertLogEntry, AlertLogKind, AlertMode,
    AlertRule, AlertSeriesKey, DeliveryAttempt, DeliveryOutcome, MissedPolicy, SecretStore,
    SystemAlertClock, WebhookConfig, WebhookSender,
};
use ochart_core::civil::TimeZone;
use ochart_core::format::format_price;
use ochart_core::{MarketType, SeriesKey};
use ochart_engine::{ChartTheme, PlotTransform};
use ochart_net::CancelToken as NetCancelToken;
use ochart_platform_windows::{beep, protect_secret, show_notification, unprotect_secret};
use ochart_render::{Color, DisplayList, Point, Rect, TextStyle};
use ochart_storage::{AlertCondition as StoredAlertCondition, AlertRecord, SeriesRef};

use crate::probe::{WorkHook, WorkKind};
use crate::state::{DEMO_VENUE, PaneConfig};

/// File name of the alert engine state sidecar stored inside the workspace directory.
pub const ALERT_STATE_FILE: &str = "alert-state.json";
/// Directory name (under the app data root) holding DPAPI-protected webhook secret blobs.
pub const SECRETS_DIR_NAME: &str = "secrets";
/// Title prefix of alert notifications and toast entries.
pub const ALERT_NOTIFICATION_PREFIX: &str = "Alert";

/// Maximum notifications kept in the in-app notification center.
pub const MAX_NOTIFICATIONS: usize = 200;
/// Maximum size of `alert-state.json` that will be read at startup (larger files are
/// quarantined as corrupt without being loaded into memory).
pub const MAX_ALERT_STATE_BYTES: u64 = 8 * 1024 * 1024;
/// Maximum length of a webhook signing secret draft in characters.
pub const MAX_SECRET_CHARS: usize = 512;
/// Character used to mask the webhook secret while it is being typed.
pub const SECRET_MASK_CHAR: char = '•';
/// Maximum number of sandbox replay alert events retained for the replay preview.
pub const MAX_REPLAY_PREVIEW_EVENTS: usize = 64;

/// Returns the masked display text for a secret of `secret` characters (`•` repeated).
pub fn masked_secret(secret: &str) -> String {
    std::iter::repeat_n(SECRET_MASK_CHAR, secret.chars().count()).collect()
}

/// Applies one edit made to a masked (all-`•`) text field to the real secret draft.
///
/// `old_masked` is the masked text that was shown before the edit and `new_text` is the
/// text the toolkit emitted after the user's edit. The common prefix/suffix are matched
/// against the old mask, the replaced middle region is applied to `secret`, and any literal
/// mask characters in the inserted text are ignored so the mask can never masquerade as data.
pub fn apply_masked_secret_edit(secret: &mut String, old_masked: &str, new_text: &str) {
    let old: Vec<char> = old_masked.chars().collect();
    let new: Vec<char> = new_text.chars().collect();
    let mut prefix = 0usize;
    while prefix < old.len() && prefix < new.len() && old[prefix] == new[prefix] {
        prefix += 1;
    }
    let mut suffix = 0usize;
    while suffix < old.len() - prefix
        && suffix < new.len() - prefix
        && old[old.len() - 1 - suffix] == new[new.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let removed = old.len() - prefix - suffix;
    let inserted: Vec<char> = new[prefix..new.len() - suffix]
        .iter()
        .copied()
        .filter(|character| *character != SECRET_MASK_CHAR && !character.is_control())
        .collect();
    let mut chars: Vec<char> = secret.chars().collect();
    let start = prefix.min(chars.len());
    let end = (prefix + removed).min(chars.len());
    chars.splice(start..end, inserted);
    if chars.len() > MAX_SECRET_CHARS {
        chars.truncate(MAX_SECRET_CHARS);
    }
    *secret = chars.into_iter().collect();
}

/// Ephemeral alert evaluation used while replay is active.
///
/// The sandbox is a fresh `AlertEngine` holding clones of the configured rules with empty
/// baselines. Revealed replay bars are evaluated only here: no production engine state,
/// dedupe keys, log entries, notification center entries, toasts, beeps, webhooks or persisted
/// sidecar data are touched. Events are kept for an in-UI preview count and discarded when
/// replay exits.
pub struct ReplayAlertSandbox {
    engine: AlertEngine,
    events: Vec<AlertEvent>,
}

impl ReplayAlertSandbox {
    /// Builds a sandbox holding copies of `rules` (fresh baselines, no persisted dedupe/log).
    pub fn new(rules: &[AlertRule]) -> Self {
        let mut engine = AlertEngine::new();
        for rule in rules {
            let _ = engine.add_rule(rule.clone());
        }
        Self {
            engine,
            events: Vec::new(),
        }
    }

    /// Evaluates all sandbox rules for one revealed closed bar; never triggers delivery.
    pub fn evaluate(&mut self, series: &SeriesKey, bar: &ochart_core::ClosedBar, now_ms: i64) {
        let events = self.engine.evaluate_closed(series, bar, now_ms);
        if !events.is_empty() {
            self.events.extend(events);
            if self.events.len() > MAX_REPLAY_PREVIEW_EVENTS {
                let overflow = self.events.len() - MAX_REPLAY_PREVIEW_EVENTS;
                self.events.drain(0..overflow);
            }
        }
    }

    /// Sandbox events produced so far (newest last, bounded).
    pub fn events(&self) -> &[AlertEvent] {
        &self.events
    }

    /// Sandbox baseline bar time for `rule_id` (never persisted).
    pub fn last_bar_time(&self, rule_id: &str) -> Option<i64> {
        self.engine
            .status(rule_id)
            .and_then(|status| status.last_bar_time)
    }

    /// Sandbox trigger count for `rule_id` (never persisted).
    pub fn trigger_count(&self, rule_id: &str) -> u64 {
        self.engine
            .status(rule_id)
            .map_or(0, |status| status.trigger_count)
    }
}

/// Webhook retry/timing options passed to the delivery worker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AlertWebhookOptions {
    /// Base backoff delay in milliseconds (default 500, matching `ochart-alerts`).
    pub backoff_base_ms: u64,
    /// Maximum attempts per delivery (1..=3).
    pub max_attempts: u32,
    /// Per-attempt timeout in milliseconds.
    pub timeout_ms: u64,
}

impl Default for AlertWebhookOptions {
    fn default() -> Self {
        Self {
            backoff_base_ms: 500,
            max_attempts: 3,
            timeout_ms: 10_000,
        }
    }
}

/// Returns true when `id` is safe to use as a secret file name (no path separators, bounded).
pub fn is_valid_secret_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 120
        && !id.starts_with('.')
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
}

/// DPAPI-backed secret store storing one protected blob per secret id under `dir`.
///
/// Writes go through `protect_secret` (current-user DPAPI, no UI prompt) and land atomically
/// via a temp file + rename. Reads decrypt with `unprotect_secret`. Nothing is cached in memory
/// beyond the single call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DpapiSecretStore {
    dir: PathBuf,
}

impl DpapiSecretStore {
    /// Creates a store rooted at `dir` (the directory is created on first write).
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// Directory holding the `.bin` secret blobs.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Path of the blob for `id`, or None when `id` is not a safe file name.
    pub fn blob_path(&self, id: &str) -> Option<PathBuf> {
        if !is_valid_secret_id(id) {
            return None;
        }
        Some(self.dir.join(format!("{id}.bin")))
    }

    /// True when a blob exists for `id`.
    pub fn contains(&self, id: &str) -> bool {
        self.blob_path(id).is_some_and(|path| path.is_file())
    }

    /// Encrypts `plaintext` with DPAPI and writes the blob atomically for `id`.
    pub fn store(&self, id: &str, plaintext: &str) -> Result<(), String> {
        if plaintext.is_empty() {
            return Err(String::from("webhook secret must not be empty"));
        }
        let path = self
            .blob_path(id)
            .ok_or_else(|| String::from("webhook secret id is not a valid file name"))?;
        let protected = protect_secret(plaintext.as_bytes())
            .map_err(|error| format!("DPAPI protection failed: {error}"))?;
        fs::create_dir_all(&self.dir)
            .map_err(|error| format!("cannot create secrets directory: {error}"))?;
        let temp = self.dir.join(format!("{id}.bin.tmp"));
        let mut file = fs::File::create(&temp)
            .map_err(|error| format!("cannot write secret blob: {error}"))?;
        file.write_all(&protected)
            .map_err(|error| format!("cannot write secret blob: {error}"))?;
        file.sync_all()
            .map_err(|error| format!("cannot flush secret blob: {error}"))?;
        drop(file);
        fs::rename(&temp, &path).map_err(|error| format!("cannot store secret blob: {error}"))
    }

    /// Removes the blob for `id` when present. Returns true when a file was removed.
    pub fn remove(&self, id: &str) -> bool {
        let Some(path) = self.blob_path(id) else {
            return false;
        };
        match fs::remove_file(path) {
            Ok(()) => true,
            Err(_) => false,
        }
    }
}

impl SecretStore for DpapiSecretStore {
    fn get_secret(&self, id: &str) -> Option<String> {
        let path = self.blob_path(id)?;
        let protected = fs::read(path).ok()?;
        let plain = unprotect_secret(&protected).ok()?;
        String::from_utf8(plain).ok()
    }
}

/// Secret-store operations used by the alert save worker (all potentially blocking).
pub trait AlertSecretStore: Send + Sync {
    /// True when a blob exists for `id`.
    fn contains(&self, id: &str) -> bool;
    /// Encrypts and durably stores `plaintext` for `id`.
    fn store(&self, id: &str, plaintext: &str) -> Result<(), String>;
    /// Removes the blob for `id`, returning true when a file was removed.
    fn remove(&self, id: &str) -> bool;
}

impl AlertSecretStore for DpapiSecretStore {
    fn contains(&self, id: &str) -> bool {
        DpapiSecretStore::contains(self, id)
    }

    fn store(&self, id: &str, plaintext: &str) -> Result<(), String> {
        DpapiSecretStore::store(self, id, plaintext)
    }

    fn remove(&self, id: &str) -> bool {
        DpapiSecretStore::remove(self, id)
    }
}

/// Validates a webhook URL off the UI thread (full SSRF resolve-then-check).
pub trait WebhookValidator: Send + Sync {
    /// Returns `Ok` when `url` may receive webhook deliveries. Error text must be safe to show
    /// in toasts and logs: it must not echo query strings, paths, userinfo or secrets.
    fn validate(&self, url: &str, allow_local: bool) -> Result<(), String>;
}

/// Production validator backed by `ochart_alerts::validate_webhook_url` (system DNS resolver
/// plus the SSRF blocked-range policy).
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemWebhookValidator;

impl WebhookValidator for SystemWebhookValidator {
    fn validate(&self, url: &str, allow_local: bool) -> Result<(), String> {
        ochart_alerts::validate_webhook_url(url, allow_local)
            .map(|_| ())
            .map_err(|error| match error {
                // URL parse errors can echo fragments of the input; report a generic reason.
                ochart_alerts::WebhookUrlError::InvalidUrl(_) => {
                    String::from("invalid webhook URL")
                }
                other => other.to_string(),
            })
    }
}

/// Cheap, DNS-free webhook URL check run on the UI thread before a rule is saved.
///
/// Checks emptiness, length, the `http`/`https` scheme, userinfo, URL syntax and host; for IP
/// literal hosts it also applies the SSRF blocked-range policy unless `allow_local` is set.
/// Host names are never resolved here: the full resolve-then-check validation runs on the
/// `ochart-alert-save` worker after the rule has been saved.
///
/// # Errors
///
/// Returns a plain-language, secret-free reason when the URL is clearly invalid.
pub fn validate_webhook_url_syntax(url: &str, allow_local: bool) -> Result<(), String> {
    if url.is_empty() {
        return Err(String::from("webhook URL is empty"));
    }
    let limit = ochart_alerts::MAX_WEBHOOK_URL_LEN;
    if url.len() > limit {
        return Err(format!(
            "webhook URL is {} bytes; limit is {limit}",
            url.len()
        ));
    }
    let Some(separator) = url.find("://") else {
        return Err(String::from(
            "invalid webhook URL: missing scheme (expected http:// or https://)",
        ));
    };
    let scheme = &url[..separator];
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        let preview: String = scheme
            .chars()
            .filter(|character| !character.is_control())
            .take(16)
            .collect();
        return Err(format!(
            "unsupported webhook URL scheme '{preview}' (only http and https are allowed)"
        ));
    }
    let rest = &url[separator + 3..];
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    if rest[..authority_end].contains('@') {
        return Err(String::from("webhook URL must not contain userinfo"));
    }
    let parsed = ochart_net::Url::parse(url).map_err(|_| String::from("invalid webhook URL"))?;
    if !matches!(
        parsed.scheme,
        ochart_net::UrlScheme::Http | ochart_net::UrlScheme::Https
    ) {
        return Err(String::from(
            "unsupported webhook URL scheme (only http and https are allowed)",
        ));
    }
    if parsed.host.is_empty() {
        return Err(String::from("invalid webhook URL: URL has an empty host"));
    }
    if !allow_local
        && let Ok(address) = parsed.host.parse::<std::net::IpAddr>()
        && let Some(range) = ochart_alerts::blocked_ip_range(address)
    {
        return Err(format!(
            "webhook host '{}' resolves to blocked {range} address {address}",
            parsed.host
        ));
    }
    Ok(())
}

/// UI-side validation status of a saved rule's webhook endpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WebhookValidationState {
    /// Saved; full resolve-then-check validation is queued or running on the worker.
    Pending,
    /// Validated (and any new signing secret stored); webhook deliveries are enabled.
    Valid,
    /// Validation or secret storage failed; webhook delivery is disabled with this reason.
    Invalid(String),
}

impl WebhookValidationState {
    /// Short human label shown in the rule list.
    pub fn label(&self) -> String {
        match self {
            Self::Pending => String::from("validating..."),
            Self::Valid => String::from("ready"),
            Self::Invalid(reason) => format!("disabled: {reason}"),
        }
    }
}

/// Maximum time [`AlertSaveManager::shutdown_and_join`] waits for the save worker to finish an
/// in-flight job before detaching the thread (a system DNS lookup cannot be interrupted).
pub const SAVE_WORKER_SHUTDOWN_WAIT_MS: u64 = 500;

/// Result of background webhook validation + secret persistence for one saved rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebhookSaveResult {
    /// Rule whose webhook was validated.
    pub rule_id: String,
    /// Save-generation token echoed from the save that queued the job. The app applies a
    /// result only when it still matches the rule's latest save generation and the rule is
    /// still present and pending, so stale results never overwrite newer state or raise
    /// phantom notifications.
    pub generation: u64,
    /// `Ok` when the URL validated and the signing secret exists (or the new secret was
    /// stored); sanitized error otherwise.
    pub outcome: Result<(), String>,
}

enum SaveRequest {
    ValidateWebhook {
        rule_id: String,
        generation: u64,
        url: String,
        secret_id: String,
        new_secret: Option<String>,
        allow_local: bool,
    },
    RemoveSecret {
        secret_id: String,
    },
    Shutdown,
}

/// Background worker `ochart-alert-save`: full SSRF validation (DNS), secret existence checks
/// and DPAPI/file secret writes/removals run here so saving an alert rule never blocks the UI
/// thread or touches the filesystem/DPAPI on it.
struct AlertSaveManager {
    sender: Sender<SaveRequest>,
    receiver: Receiver<WebhookSaveResult>,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl AlertSaveManager {
    fn spawn(
        hook: Arc<dyn WorkHook>,
        validator: Arc<dyn WebhookValidator>,
        secrets: Arc<dyn AlertSecretStore>,
    ) -> Result<Self, String> {
        let (request_tx, request_rx) = mpsc::channel::<SaveRequest>();
        let (result_tx, result_rx) = mpsc::channel::<WebhookSaveResult>();
        let shutdown = Arc::new(AtomicBool::new(false));
        let worker_shutdown = Arc::clone(&shutdown);
        let handle = thread::Builder::new()
            .name(String::from("ochart-alert-save"))
            .spawn(move || {
                save_loop(
                    request_rx,
                    result_tx,
                    hook,
                    validator,
                    secrets,
                    worker_shutdown,
                )
            })
            .map_err(|error| format!("failed to spawn alert save worker: {error}"))?;
        Ok(Self {
            sender: request_tx,
            receiver: result_rx,
            shutdown,
            handle: Some(handle),
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn enqueue_validate(
        &self,
        rule_id: &str,
        generation: u64,
        url: &str,
        secret_id: &str,
        new_secret: Option<String>,
        allow_local: bool,
    ) -> bool {
        self.sender
            .send(SaveRequest::ValidateWebhook {
                rule_id: rule_id.to_owned(),
                generation,
                url: url.to_owned(),
                secret_id: secret_id.to_owned(),
                new_secret,
                allow_local,
            })
            .is_ok()
    }

    fn enqueue_remove(&self, secret_id: &str) -> bool {
        self.sender
            .send(SaveRequest::RemoveSecret {
                secret_id: secret_id.to_owned(),
            })
            .is_ok()
    }

    fn poll(&self) -> Vec<WebhookSaveResult> {
        self.receiver.try_iter().collect()
    }

    /// Signals shutdown and waits at most [`SAVE_WORKER_SHUTDOWN_WAIT_MS`] for the worker.
    ///
    /// The system DNS resolver (and injected test validators) cannot be interrupted, so if a
    /// validation call is still blocked when the bounded wait expires the thread is detached:
    /// it observes the shutdown flag when the call returns and exits without sending a result or
    /// touching more queued jobs. Application exit therefore never hangs on a slow lookup.
    fn shutdown_and_join(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        let _ = self.sender.send(SaveRequest::Shutdown);
        let Some(handle) = self.handle.take() else {
            return;
        };
        let deadline = Instant::now() + Duration::from_millis(SAVE_WORKER_SHUTDOWN_WAIT_MS);
        while !handle.is_finished() {
            if Instant::now() >= deadline {
                // Bounded wait expired: detach the worker; it exits once the blocking call ends.
                return;
            }
            thread::sleep(Duration::from_millis(5));
        }
        let _ = handle.join();
    }
}

fn save_loop(
    receiver: Receiver<SaveRequest>,
    sender: Sender<WebhookSaveResult>,
    hook: Arc<dyn WorkHook>,
    validator: Arc<dyn WebhookValidator>,
    secrets: Arc<dyn AlertSecretStore>,
    shutdown: Arc<AtomicBool>,
) {
    while let Ok(request) = receiver.recv() {
        if shutdown.load(Ordering::SeqCst) {
            break;
        }
        match request {
            SaveRequest::ValidateWebhook {
                rule_id,
                generation,
                url,
                secret_id,
                new_secret,
                allow_local,
            } => {
                hook.on_work(WorkKind::AlertSave);
                // Full resolve-then-check validation first; only a validated URL persists a new
                // secret blob, so an invalid URL never leaves a newly written secret behind.
                // Without a new secret the worker checks that the referenced blob still exists
                // (secret existence is file I/O and must not run on the UI thread).
                let outcome = validator.validate(&url, allow_local).and_then(|()| {
                    if let Some(plaintext) = new_secret {
                        secrets.store(&secret_id, &plaintext).map_err(|error| {
                            format!("could not store webhook signing secret: {error}")
                        })
                    } else if secrets.contains(&secret_id) {
                        Ok(())
                    } else {
                        Err(String::from(
                            "webhook signing secret is missing; enter the secret again to save this webhook",
                        ))
                    }
                });
                if shutdown.load(Ordering::SeqCst) {
                    break;
                }
                if sender
                    .send(WebhookSaveResult {
                        rule_id,
                        generation,
                        outcome,
                    })
                    .is_err()
                {
                    break;
                }
            }
            SaveRequest::RemoveSecret { secret_id } => {
                hook.on_work(WorkKind::AlertSave);
                let _ = secrets.remove(&secret_id);
            }
            SaveRequest::Shutdown => break,
        }
    }
}

/// Sink for native alert notifications and the optional sound beep.
pub trait AlertNotifier: Send {
    /// Shows a native notification (title + body).
    fn notify(&mut self, title: &str, body: &str);
    /// Plays the system notification sound.
    fn beep(&mut self);
}

/// Production notifier: native shell toast/balloon on a helper thread plus `MessageBeep`.
#[derive(Debug, Default)]
pub struct SystemAlertNotifier;

impl AlertNotifier for SystemAlertNotifier {
    fn notify(&mut self, title: &str, body: &str) {
        let title = title.to_owned();
        let body = body.to_owned();
        let _ = thread::Builder::new()
            .name(String::from("ochart-notify"))
            .spawn(move || {
                let _ = show_notification(&title, &body);
            });
    }

    fn beep(&mut self) {
        let _ = beep();
    }
}

/// Request sent to the alert delivery worker.
enum DeliveryRequest {
    Deliver {
        event: Box<AlertEvent>,
        allow_local: bool,
        options: AlertWebhookOptions,
    },
    Shutdown,
}

/// Result of one background webhook delivery.
#[derive(Clone, Debug, PartialEq)]
pub struct DeliveryDone {
    /// Triggered event the attempts belong to.
    pub event: AlertEvent,
    /// Redacted delivery attempts in order.
    pub attempts: Vec<DeliveryAttempt>,
}

/// Background worker that runs blocking `WebhookSender::deliver` calls off the UI thread.
pub struct AlertDeliveryManager {
    sender: Sender<DeliveryRequest>,
    receiver: Receiver<DeliveryDone>,
    cancel: NetCancelToken,
    handle: Option<JoinHandle<()>>,
}

impl AlertDeliveryManager {
    /// Spawns the named `ochart-alert-webhook` delivery worker.
    pub fn spawn(hook: Arc<dyn WorkHook>, secrets: Arc<DpapiSecretStore>) -> Result<Self, String> {
        let (request_tx, request_rx) = mpsc::channel::<DeliveryRequest>();
        let (result_tx, result_rx) = mpsc::channel::<DeliveryDone>();
        let cancel = NetCancelToken::new();
        let worker_cancel = cancel.clone();
        let handle = thread::Builder::new()
            .name(String::from("ochart-alert-webhook"))
            .spawn(move || delivery_loop(request_rx, result_tx, hook, secrets, worker_cancel))
            .map_err(|error| format!("failed to spawn alert delivery worker: {error}"))?;
        Ok(Self {
            sender: request_tx,
            receiver: result_rx,
            cancel,
            handle: Some(handle),
        })
    }

    /// Queues one triggered event carrying a webhook endpoint for background delivery.
    pub fn submit(
        &self,
        event: AlertEvent,
        allow_local: bool,
        options: AlertWebhookOptions,
    ) -> bool {
        self.sender
            .send(DeliveryRequest::Deliver {
                event: Box::new(event),
                allow_local,
                options,
            })
            .is_ok()
    }

    /// Drains finished deliveries without blocking.
    pub fn poll(&self) -> Vec<DeliveryDone> {
        self.receiver.try_iter().collect()
    }

    /// Cancels in-flight deliveries, stops the worker and waits for it to exit.
    pub fn shutdown_and_join(&mut self) {
        self.cancel.cancel();
        let _ = self.sender.send(DeliveryRequest::Shutdown);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for AlertDeliveryManager {
    fn drop(&mut self) {
        self.cancel.cancel();
        let _ = self.sender.send(DeliveryRequest::Shutdown);
        let _ = self.handle.take();
    }
}

fn delivery_loop(
    receiver: Receiver<DeliveryRequest>,
    sender: Sender<DeliveryDone>,
    hook: Arc<dyn WorkHook>,
    secrets: Arc<DpapiSecretStore>,
    cancel: NetCancelToken,
) {
    while let Ok(request) = receiver.recv() {
        match request {
            DeliveryRequest::Deliver {
                event,
                allow_local,
                options,
            } => {
                hook.on_work(WorkKind::AlertDelivery);
                let config = WebhookConfig {
                    timeout_ms: options
                        .timeout_ms
                        .clamp(1, ochart_alerts::WEBHOOK_MAX_TIMEOUT_MS),
                    max_attempts: options
                        .max_attempts
                        .clamp(1, ochart_alerts::WEBHOOK_MAX_ATTEMPTS),
                    backoff_base_ms: options.backoff_base_ms,
                    allow_local,
                    max_response_bytes: ochart_alerts::WEBHOOK_MAX_RESPONSE_BYTES,
                };
                let attempts = match WebhookSender::with_config(config) {
                    Ok(webhook) => webhook.deliver(
                        event.as_ref(),
                        secrets.as_ref(),
                        &SystemAlertClock,
                        &cancel,
                    ),
                    Err(error) => vec![DeliveryAttempt::new(
                        1,
                        SystemAlertClock.now_unix_ms(),
                        DeliveryOutcome::Blocked(format!(
                            "webhook configuration rejected: {error}"
                        )),
                    )],
                };
                if sender
                    .send(DeliveryDone {
                        event: *event,
                        attempts,
                    })
                    .is_err()
                {
                    break;
                }
            }
            DeliveryRequest::Shutdown => break,
        }
    }
}

/// Owns the alert engine, secret store and delivery worker.
pub struct AlertManager {
    /// The bar-close alert engine (state persisted as `alert-state.json`).
    pub engine: AlertEngine,
    /// DPAPI-backed secret store used by the delivery worker.
    pub secrets: Arc<DpapiSecretStore>,
    delivery: AlertDeliveryManager,
    save: AlertSaveManager,
    /// Webhook attempt configuration for this app instance.
    pub webhook_options: AlertWebhookOptions,
}

impl AlertManager {
    /// Loads the persisted alert state from `workspace_dir/alert-state.json` and spawns the
    /// `ochart-alert-webhook` delivery worker and the `ochart-alert-save` validation/secret
    /// worker. `validator` and `secret_ops` override the production SSRF validator and secret
    /// backend (tests inject slow/recording implementations); `None` uses the system resolver
    /// and the DPAPI store under `secrets_dir`. A corrupt state file is quarantined and reported
    /// as a warning.
    pub fn load(
        workspace_dir: &Path,
        secrets_dir: PathBuf,
        hook: Arc<dyn WorkHook>,
        webhook_options: AlertWebhookOptions,
        validator: Option<Arc<dyn WebhookValidator>>,
        secret_ops: Option<Arc<dyn AlertSecretStore>>,
    ) -> Result<(Self, Option<String>), String> {
        let secrets = Arc::new(DpapiSecretStore::new(secrets_dir));
        let delivery = AlertDeliveryManager::spawn(Arc::clone(&hook), Arc::clone(&secrets))?;
        let validator: Arc<dyn WebhookValidator> =
            validator.unwrap_or_else(|| Arc::new(SystemWebhookValidator));
        let secret_ops: Arc<dyn AlertSecretStore> = secret_ops
            .unwrap_or_else(|| Arc::new(DpapiSecretStore::new(secrets.dir().to_path_buf())));
        let save = AlertSaveManager::spawn(hook, validator, secret_ops)?;
        let path = workspace_dir.join(ALERT_STATE_FILE);
        let quarantine = |workspace_dir: &Path, path: &Path| {
            let target = workspace_dir.join(format!("{ALERT_STATE_FILE}.corrupt"));
            let _ = fs::remove_file(&target);
            let _ = fs::rename(path, &target);
        };
        let (engine, warning) = match fs::metadata(&path) {
            Ok(meta) if meta.len() > MAX_ALERT_STATE_BYTES => {
                quarantine(workspace_dir, &path);
                (
                    AlertEngine::new(),
                    Some(format!(
                        "Saved alert state was too large ({} bytes, limit {MAX_ALERT_STATE_BYTES}); the file was preserved as {ALERT_STATE_FILE}.corrupt and alerts start empty.",
                        meta.len()
                    )),
                )
            }
            _ => match fs::read_to_string(&path) {
                Ok(text) => match AlertEngine::from_json(&text) {
                    Ok(engine) => (engine, None),
                    Err(error) => {
                        quarantine(workspace_dir, &path);
                        (
                            AlertEngine::new(),
                            Some(format!(
                                "Saved alert state was invalid ({error}); the file was preserved as {ALERT_STATE_FILE}.corrupt and alerts start empty."
                            )),
                        )
                    }
                },
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    (AlertEngine::new(), None)
                }
                Err(error) => (
                    AlertEngine::new(),
                    Some(format!(
                        "Saved alert state could not be read ({error}); alerts start empty."
                    )),
                ),
            },
        };
        Ok((
            Self {
                engine,
                secrets,
                delivery,
                save,
                webhook_options,
            },
            warning,
        ))
    }

    /// Serializes the full engine state for the persistence worker sidecar write.
    pub fn state_json(&self) -> Option<String> {
        self.engine.to_json_pretty().ok()
    }

    /// Returns true when the rule is configured with a webhook endpoint.
    pub fn has_webhook(&self, rule_id: &str) -> bool {
        self.engine
            .rule(rule_id)
            .is_some_and(|rule| rule.webhook_url.is_some())
    }

    /// Queues removal of the DPAPI blob for `secret_id` (on the save worker) when no
    /// remaining rule references it.
    pub fn prune_secret(&self, secret_id: &str) {
        let still_used = self
            .engine
            .rules()
            .iter()
            .any(|rule| rule.webhook_secret_id.as_deref() == Some(secret_id));
        if !still_used {
            let _ = self.save.enqueue_remove(secret_id);
        }
    }

    /// Queues full SSRF validation of a saved rule's webhook URL plus the signing-secret work
    /// on the `ochart-alert-save` worker: when `new_secret` is given the worker stores it
    /// after validation; otherwise the worker checks that the blob for `secret_id` exists.
    /// `generation` is echoed back in [`WebhookSaveResult`] so stale results can be ignored.
    #[allow(clippy::too_many_arguments)]
    pub fn queue_webhook_validation(
        &self,
        rule_id: &str,
        generation: u64,
        url: &str,
        secret_id: &str,
        new_secret: Option<String>,
        allow_local: bool,
    ) -> bool {
        self.save
            .enqueue_validate(rule_id, generation, url, secret_id, new_secret, allow_local)
    }

    /// Queues removal of a secret blob on the `ochart-alert-save` worker.
    pub fn queue_secret_removal(&self, secret_id: &str) -> bool {
        self.save.enqueue_remove(secret_id)
    }

    /// Drains finished save-worker validations without blocking.
    pub fn poll_webhook_saves(&self) -> Vec<WebhookSaveResult> {
        self.save.poll()
    }

    /// Queues one triggered event for background webhook delivery.
    pub fn submit_delivery(&self, event: AlertEvent, allow_local: bool) -> bool {
        self.delivery
            .submit(event, allow_local, self.webhook_options)
    }

    /// Drains finished deliveries applying their attempts to the engine log.
    /// Returns true when the log changed.
    pub fn apply_finished_deliveries(&mut self) -> bool {
        let done = self.delivery.poll();
        let mut changed = false;
        for item in done {
            changed |= self.engine.apply_delivery(&item.event, item.attempts);
        }
        changed
    }

    /// Stops the delivery worker (cancelling in-flight deliveries) and the save worker. The
    /// delivery worker is joined; the save worker is waited on for at most
    /// [`SAVE_WORKER_SHUTDOWN_WAIT_MS`] and detached if a blocking DNS lookup is still running.
    pub fn shutdown_and_join(&mut self) {
        self.delivery.shutdown_and_join();
        self.save.shutdown_and_join();
    }
}

/// One entry of the in-app notification center.
#[derive(Clone, Debug, PartialEq)]
pub struct NotificationEntry {
    /// Monotonic notification id.
    pub id: u64,
    /// Rule that triggered.
    pub rule_id: String,
    /// Short title.
    pub title: String,
    /// Human-readable message (never contains secrets or webhook URLs).
    pub message: String,
    /// Wall-clock timestamp supplied by the app tick.
    pub timestamp_ms: i64,
    /// True once the notifications center has shown it.
    pub read: bool,
}

/// Draft state of the alert rule editor modal.
///
/// `Debug` is implemented manually and never prints the webhook secret draft.
#[derive(Clone, PartialEq)]
pub struct AlertEditorState {
    /// Rule id being edited, or None for a new rule.
    pub editing_id: Option<String>,
    /// Series choices offered by the series picker.
    pub series_choices: Vec<AlertSeriesKey>,
    /// Selected index into `series_choices`.
    pub series_index: usize,
    /// Trigger level draft text.
    pub level_text: String,
    /// Crossing direction.
    pub direction: AlertDirection,
    /// Once or every crossing.
    pub mode: AlertMode,
    /// Gap policy.
    pub missed: MissedPolicy,
    /// Play sound when this rule triggers.
    pub sound: bool,
    /// Optional webhook URL draft.
    pub webhook_url: String,
    /// Webhook secret draft (never persisted in plaintext; moved to DPAPI on save).
    pub webhook_secret: String,
    /// Validation error shown under the form.
    pub error: Option<String>,
}

impl fmt::Debug for AlertEditorState {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("AlertEditorState")
            .field("editing_id", &self.editing_id)
            .field("series_choices", &self.series_choices)
            .field("series_index", &self.series_index)
            .field("level_text", &self.level_text)
            .field("direction", &self.direction)
            .field("mode", &self.mode)
            .field("missed", &self.missed)
            .field("sound", &self.sound)
            .field("webhook_url", &self.webhook_url)
            .field(
                "webhook_secret",
                &if self.webhook_secret.is_empty() {
                    "<empty>"
                } else {
                    "<redacted>"
                },
            )
            .field("error", &self.error)
            .finish()
    }
}

/// Alerts dialog tab indices.
pub const TAB_RULES: usize = 0;
/// History tab index.
pub const TAB_HISTORY: usize = 1;
/// Notifications tab index.
pub const TAB_NOTIFICATIONS: usize = 2;
/// Tab labels shown by the Alerts dialog.
pub const ALERT_TABS: [&str; 3] = ["Rules", "History", "Notifications"];

/// UI-only alert state kept in `AppData`.
#[derive(Clone, Debug, PartialEq)]
pub struct AlertUiState {
    /// Open rule editor draft.
    pub editor: Option<AlertEditorState>,
    /// Selected tab of the Alerts dialog.
    pub tab: usize,
    /// Sequence used to generate unique rule ids.
    pub next_rule_seq: u64,
    /// UI-side webhook validation status per rule id (pending/valid/invalid after async save
    /// validation; rules loaded from disk have no entry and keep their saved webhook enabled).
    pub webhook_validation: BTreeMap<String, WebhookValidationState>,
    /// Latest save generation per rule id; a worker result is applied only when its echoed
    /// generation matches, so results from earlier saves or deleted rules are ignored.
    pub webhook_generations: BTreeMap<String, u64>,
    /// Monotonic counter issuing save generations.
    pub next_webhook_generation: u64,
}

impl Default for AlertUiState {
    fn default() -> Self {
        Self {
            editor: None,
            tab: TAB_RULES,
            next_rule_seq: 1,
            webhook_validation: BTreeMap::new(),
            webhook_generations: BTreeMap::new(),
            next_webhook_generation: 1,
        }
    }
}

/// Label of a rule series `VENUE:SYMBOL TF`, extended with market type and expiry for
/// non-spot instruments.
pub fn series_label(series: &AlertSeriesKey) -> String {
    let market = series.parsed_market_type().unwrap_or_default();
    if market == MarketType::Spot {
        return format!("{}:{} {}", series.venue, series.symbol, series.timeframe);
    }
    let instrument = match series.expiry.as_deref() {
        Some(expiry) if !expiry.is_empty() => {
            format!(
                "{}:{} {} {}",
                series.venue,
                series.symbol,
                market.label(),
                expiry
            )
        }
        _ => format!("{}:{} {}", series.venue, series.symbol, market.label()),
    };
    format!("{instrument} {}", series.timeframe)
}

/// Human label of a crossing direction.
pub const fn direction_label(direction: AlertDirection) -> &'static str {
    match direction {
        AlertDirection::Above => "Crosses above",
        AlertDirection::Below => "Crosses below",
        AlertDirection::Both => "Crosses either way",
    }
}

/// Human label of a trigger mode.
pub const fn mode_label(mode: AlertMode) -> &'static str {
    match mode {
        AlertMode::Once => "Once",
        AlertMode::EveryCrossing => "Every crossing",
    }
}

/// Human label of a missed-bar policy.
pub const fn missed_label(policy: MissedPolicy) -> &'static str {
    match policy {
        MissedPolicy::IgnoreMissed => "Ignore missed bars",
        MissedPolicy::EvaluateMissed => "Evaluate across missed bars",
    }
}

/// Formats one log entry's timestamp in the display timezone.
pub fn format_log_time(timestamp_ms: i64, timezone: &str) -> String {
    let tz = TimeZone::bundled(timezone).unwrap_or_else(TimeZone::utc);
    tz.format(timestamp_ms, "%Y-%m-%d %H:%M:%S")
}

/// Formats one delivery attempt without URLs, secrets or response bodies.
pub fn format_attempt(attempt: &DeliveryAttempt) -> String {
    let outcome = match &attempt.outcome {
        DeliveryOutcome::Success { status } => format!("delivered (HTTP {status})"),
        DeliveryOutcome::HttpStatus(status) => format!("HTTP {status}"),
        DeliveryOutcome::TransportError(detail) => format!("transport error: {detail}"),
        DeliveryOutcome::Blocked(reason) => format!("blocked: {reason}"),
    };
    format!("attempt {}: {outcome}", attempt.attempt)
}

/// Formats the delivery summary of a triggered log entry.
pub fn delivery_summary(entry: &AlertLogEntry) -> String {
    if entry.delivery.is_empty() {
        return String::from("no webhook configured or delivery not recorded");
    }
    entry
        .delivery
        .iter()
        .map(format_attempt)
        .collect::<Vec<_>>()
        .join("; ")
}

/// Formats the one-line outcome of a log entry.
pub fn log_outcome_label(entry: &AlertLogEntry) -> &'static str {
    match entry.kind {
        AlertLogKind::Triggered => "Triggered",
        AlertLogKind::SuppressedDuplicate => "Duplicate suppressed",
        AlertLogKind::Disabled => "Would have triggered (disabled)",
        AlertLogKind::MissedOffline => "Missed bars skipped",
    }
}

/// One-line rule summary used in toasts and the notification center.
pub fn rule_summary(rule: &AlertRule) -> String {
    let action = match rule.direction {
        AlertDirection::Above => "crosses above",
        AlertDirection::Below => "crosses below",
        AlertDirection::Both => "crosses",
    };
    format!(
        "{} {} {}",
        series_label(&rule.series),
        action,
        format_price(rule.level, 2)
    )
}

/// Parses the editor's level draft.
pub fn parse_level(text: &str) -> Result<f64, String> {
    let value: f64 = text
        .trim()
        .parse()
        .map_err(|_| String::from("Trigger level must be a number."))?;
    if !value.is_finite() {
        return Err(String::from("Trigger level must be finite."));
    }
    Ok(value)
}

/// All pane series offered by the alert series picker (active pane first, then other panes),
/// plus `extra` (the series of the rule being edited, when it is not loaded in a pane).
pub fn series_choices(
    active: &AlertSeriesKey,
    panes: &[&AlertSeriesKey],
    extra: Option<AlertSeriesKey>,
) -> Vec<AlertSeriesKey> {
    let mut out: Vec<AlertSeriesKey> = Vec::new();
    let mut push = |key: AlertSeriesKey| {
        if !out.contains(&key) {
            out.push(key);
        }
    };
    push(active.clone());
    for key in panes {
        push((*key).clone());
    }
    if let Some(key) = extra {
        push(key);
    }
    out
}

/// Converts a pane configuration into an alert series key.
pub fn pane_series_key(config: &PaneConfig) -> Option<AlertSeriesKey> {
    let key = config.series_key()?;
    Some(AlertSeriesKey::from_series_key(&key))
}

/// Maps an alert rule to the lossy workspace `AlertRecord` mirror; the full rule lives in the
/// alert state sidecar.
pub fn rule_to_record(rule: &AlertRule) -> AlertRecord {
    let parsed = rule
        .series
        .parsed_timeframe()
        .unwrap_or(ochart_core::Timeframe::M1);
    let price = rule.level;
    let condition = match rule.direction {
        AlertDirection::Below => StoredAlertCondition::PriceCrossBelow { price },
        AlertDirection::Above | AlertDirection::Both => {
            StoredAlertCondition::PriceCrossAbove { price }
        }
    };
    AlertRecord {
        id: rule.id.clone(),
        name: rule.id.clone(),
        series: SeriesRef {
            symbol: rule.series.symbol.clone(),
            venue: Some(rule.series.venue.clone()),
            timeframe: parsed.code().to_owned(),
            ..SeriesRef::default()
        },
        condition,
        enabled: rule.enabled,
        once: rule.mode == AlertMode::Once,
        note: None,
        created_at_ms: rule.created_ms,
        ..AlertRecord::default()
    }
}

/// Appends horizontal alert level lines and small tags for every rule bound to the pane's
/// series onto `list`. Drawn in the main price pane using its plot transform.
pub fn append_alert_lines(
    list: &mut DisplayList,
    config: &PaneConfig,
    rules: &[AlertRule],
    transform: Option<&PlotTransform>,
    theme: &ChartTheme,
    decimals: u32,
) {
    let Some(transform) = transform else {
        return;
    };
    let Some(series) = config.series_key() else {
        return;
    };
    let plot = transform.plot;
    if plot.w < 12.0 || plot.h < 12.0 {
        return;
    }
    let font = (theme.axis_font_px * 0.92).clamp(9.0, 16.0);
    let style = TextStyle::new("Segoe UI", font, 600, false);
    for rule in rules {
        if !rule.series.matches_series(&series) || !rule.level.is_finite() {
            continue;
        }
        let y = transform.price_to_y(rule.level);
        if !y.is_finite() || y < plot.y - 2.0 || y > plot.bottom() + 2.0 {
            continue;
        }
        let color = if rule.enabled {
            theme.alert
        } else {
            theme.axis_text
        };
        list.line(
            Point::new(plot.x, y),
            Point::new(plot.right(), y),
            color.with_alpha(if rule.enabled { 230 } else { 130 }),
            theme.stroke_width.max(1.0),
        );
        let label = format!("ALERT {} {}", rule.id, format_price(rule.level, decimals));
        let tag_w = ((label.chars().count() as f32) * font * 0.72 + 12.0)
            .min(plot.w * 0.6)
            .max(48.0);
        let tag_h = font + 6.0;
        let tag_x = (plot.right() - tag_w - 2.0).max(plot.x);
        let tag_y = (y - tag_h - 1.0).clamp(
            plot.y + 1.0,
            (plot.bottom() - tag_h - 1.0).max(plot.y + 1.0),
        );
        let tag = Rect::new(tag_x, tag_y, tag_w, tag_h);
        let fill = if rule.enabled {
            theme.alert
        } else {
            theme.axis_background
        };
        let text_color = if rule.enabled {
            theme.alert_label
        } else {
            theme.axis_text
        };
        list.rounded_rect(tag, 2.0, Some(fill), None);
        list.text_with(
            tag.x + 6.0,
            tag.y + 3.0,
            Some((tag.w - 12.0).max(10.0)),
            label,
            style.clone(),
            text_color,
            ochart_render::TextAlign::Left,
            false,
            true,
        );
    }
}

/// Returns true when the direction selects downward crossings as well.
pub fn direction_options() -> [AlertDirection; 3] {
    [
        AlertDirection::Above,
        AlertDirection::Below,
        AlertDirection::Both,
    ]
}

/// Trigger mode options in menu order.
pub fn mode_options() -> [AlertMode; 2] {
    [AlertMode::Once, AlertMode::EveryCrossing]
}

/// Missed policy options in menu order.
pub fn missed_options() -> [MissedPolicy; 2] {
    [MissedPolicy::IgnoreMissed, MissedPolicy::EvaluateMissed]
}

/// Default alert series key for the demo active pane placeholder, used before panes load.
pub fn demo_alert_series(
    symbol: &str,
    timeframe: ochart_core::Timeframe,
) -> Option<AlertSeriesKey> {
    let key = ochart_core::SeriesKey::new(DEMO_VENUE, symbol, timeframe).ok()?;
    Some(AlertSeriesKey::from_series_key(&key))
}

/// Helper color for disabled notification entries (exported for dialog rendering).
pub fn muted_color(theme: &ochart_ui::Theme) -> Color {
    theme.text.muted
}

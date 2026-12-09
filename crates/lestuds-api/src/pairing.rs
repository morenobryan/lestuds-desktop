//! In-memory browser-extension pairing requests and approval.
//!
//! The extension asks for a pairing request with its `chrome-extension://` origin. The
//! desktop app watches [`PairingManager::subscribe`], shows the exact origin and client
//! name, and either approves or denies. Approval is the only path that writes the origin
//! to the shared [`Config`]; denial, expiry, rate limiting and headless mode never add an
//! origin and never deliver the bearer token.
//!
//! Requests are ephemeral: they live in memory for [`PAIRING_WINDOW`], never touch the
//! database, and are pruned lazily whenever the manager is used.

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use lestuds_core::JobId;
use lestuds_store::config::{Config, ConfigError, Token};
use thiserror::Error;
use time::OffsetDateTime;
use tokio::sync::{watch, RwLock};

use crate::config_store::ConfigLock;

/// How long a pairing request stays pending before it expires.
pub const PAIRING_WINDOW: Duration = Duration::from_secs(120);

/// The minimum gap between two new requests from one origin.
pub const RATE_LIMIT_WINDOW: Duration = Duration::from_secs(5);

/// The maximum number of pending requests one origin may hold.
pub const MAX_PENDING_REQUESTS: usize = 3;

/// The maximum display length of a client-provided name.
pub const MAX_CLIENT_NAME_BYTES: usize = 64;

/// How long decided or expired requests remain pollable before being forgotten.
const DECIDED_RETENTION: Duration = Duration::from_secs(600);

/// How long an approval may stay in flight before it is offered again.
const APPROVING_TIMEOUT: Duration = Duration::from_secs(10);

/// The only origin scheme a browser extension may pair from.
const EXTENSION_PREFIX: &str = "chrome-extension://";

/// The exact number of characters in a Chrome extension id (`a`–`p`).
const EXTENSION_ID_CHARS: usize = 32;

/// Whether `origin` is exactly `chrome-extension://<32 a-p characters>`.
///
/// A web page cannot forge this header, so accepting only this shape keeps the pair
/// route out of reach of normal sites. The check is deliberately strict: no path,
/// port, query, uppercase id or other extension scheme is accepted.
#[must_use]
pub fn is_valid_extension_origin(origin: &str) -> bool {
    let Some(id) = origin.strip_prefix(EXTENSION_PREFIX) else {
        return false;
    };
    id.len() == EXTENSION_ID_CHARS
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() && byte <= b'p')
}

/// One request the app may surface in its approval prompt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairPrompt {
    /// Opaque request id the extension polls with.
    pub id: String,
    /// The exact `chrome-extension://` origin.
    pub origin: String,
    /// The client-provided display name, safely length-capped.
    pub client_name: String,
    /// When the request stops being pending.
    pub expires_at: OffsetDateTime,
}

/// A freshly created pairing request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairRequestCreated {
    /// Opaque request id the extension polls with.
    pub id: String,
    /// When the request stops being pending.
    pub expires_at: OffsetDateTime,
}

/// The externally visible result of polling a pairing request.
///
/// The token is re-delivered on every poll while the approved request remains inside
/// its pairing window, so a lost poll response does not force the user to pair again.
/// The type deliberately does not implement `Debug` so it cannot be logged accidentally.
#[derive(Clone, PartialEq, Eq)]
pub enum PairPoll {
    /// Waiting for the user to decide.
    Pending,
    /// Approved; the token is valid until the request expires.
    Approved {
        /// The bearer token, re-delivered idempotently during the window.
        token: Option<String>,
        /// The base URL the extension should store.
        api_url: String,
    },
    /// The user declined.
    Denied,
    /// The 120-second window elapsed.
    Expired,
}

/// Why an approval did or did not attach the token after the config write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AttachOutcome {
    Attached,
    Expired,
    NotPending,
    NotFound,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RequestStatus {
    Pending,
    Approving,
    Approved,
    Denied,
    Expired,
}

struct RequestRecord {
    id: String,
    origin: String,
    client_name: String,
    created_at: OffsetDateTime,
    expires_at: OffsetDateTime,
    status: RequestStatus,
    token: Option<String>,
    approving_since: Option<OffsetDateTime>,
}

struct Inner {
    requests: Vec<RequestRecord>,
    last_request: HashMap<String, OffsetDateTime>,
    generation: u64,
}

/// Failures from creating, polling, approving or denying a pairing request.
#[derive(Debug, Error)]
pub enum PairingError {
    /// The origin is not a valid Chrome extension origin.
    #[error("origin is not a chrome extension")]
    InvalidOrigin,

    /// A request from this origin was made less than five seconds ago.
    #[error("too many pairing requests")]
    RateLimited,

    /// This origin already has the maximum number of pending requests.
    #[error("too many pending pairing requests")]
    TooManyPending,

    /// The request is unknown or belongs to a different origin.
    #[error("pairing request not found")]
    NotFound,

    /// The request was already approved, denied or expired.
    #[error("pairing request is no longer pending")]
    NotPending,

    /// The request expired before it could be approved.
    #[error("pairing request expired")]
    Expired,

    /// Persisting the approved origin failed, so approval was not applied.
    #[error("could not save the paired origin")]
    Save(#[source] ConfigError),
}

/// The shared in-memory pairing service.
#[derive(Clone)]
pub struct PairingManager {
    inner: Arc<Mutex<Inner>>,
    home: PathBuf,
    config: Arc<RwLock<Config>>,
    token: Arc<RwLock<Token>>,
    api_url: Arc<Mutex<String>>,
    updates: watch::Sender<u64>,
    config_lock: ConfigLock,
    window: Duration,
}

impl PairingManager {
    /// Create a manager over the live shared config and token.
    #[must_use]
    pub fn new(
        home: PathBuf,
        config: Arc<RwLock<Config>>,
        token: Arc<RwLock<Token>>,
        api_url: impl Into<String>,
        config_lock: ConfigLock,
    ) -> Self {
        Self::with_window(home, config, token, api_url, config_lock, PAIRING_WINDOW)
    }

    /// Create a manager with a custom request lifetime.
    ///
    /// Production uses [`PAIRING_WINDOW`]; tests use a short window to exercise the
    /// `410 pair_expired` HTTP path without sleeping for two minutes.
    #[must_use]
    pub fn with_window(
        home: PathBuf,
        config: Arc<RwLock<Config>>,
        token: Arc<RwLock<Token>>,
        api_url: impl Into<String>,
        config_lock: ConfigLock,
        window: Duration,
    ) -> Self {
        let (updates, _receiver) = watch::channel(0);
        Self {
            inner: Arc::new(Mutex::new(Inner {
                requests: Vec::new(),
                last_request: HashMap::new(),
                generation: 0,
            })),
            home,
            config,
            token,
            api_url: Arc::new(Mutex::new(api_url.into())),
            updates,
            config_lock,
            window,
        }
    }

    /// The lock that serializes read-modify-write changes to the shared configuration.
    ///
    /// Pairing holds it across its config read, save and live commit. Settings edits
    /// take the same lock so concurrent approvals cannot be lost.
    #[must_use]
    pub fn config_lock(&self) -> ConfigLock {
        Arc::clone(&self.config_lock)
    }

    /// Replace the advertised base URL after the listener has bound its real port.
    pub fn set_api_url(&self, api_url: impl Into<String>) {
        *lock(&self.api_url) = api_url.into();
    }

    /// Subscribe to a monotonic generation that changes whenever the prompt should be
    /// re-read, including request creation, approval, denial and expiry.
    #[must_use]
    pub fn subscribe(&self) -> watch::Receiver<u64> {
        self.updates.subscribe()
    }

    /// The pending prompts in creation order, cleaning up expired requests first.
    #[must_use]
    pub fn pending(&self) -> Vec<PairPrompt> {
        let now = OffsetDateTime::now_utc();
        let mut inner = lock(&self.inner);
        cleanup(&mut inner, now);
        let mut requests: Vec<&RequestRecord> = inner
            .requests
            .iter()
            .filter(|request| request.status == RequestStatus::Pending)
            .collect();
        requests.sort_by_key(|request| request.created_at);
        let prompts = requests
            .into_iter()
            .map(|request| PairPrompt {
                id: request.id.clone(),
                origin: request.origin.clone(),
                client_name: request.client_name.clone(),
                expires_at: request.expires_at,
            })
            .collect();
        drop(inner);
        prompts
    }

    /// Create a pending request for `origin`, enforcing the cooldown and pending cap.
    ///
    /// # Errors
    ///
    /// Returns [`PairingError::InvalidOrigin`] for anything but an exact extension
    /// origin, [`PairingError::RateLimited`] inside the five-second cooldown, and
    /// [`PairingError::TooManyPending`] once the origin holds three pending requests.
    pub fn request(
        &self,
        origin: &str,
        client_name: &str,
        now: OffsetDateTime,
    ) -> Result<PairRequestCreated, PairingError> {
        if !is_valid_extension_origin(origin) {
            return Err(PairingError::InvalidOrigin);
        }

        let created = {
            let mut inner = lock(&self.inner);
            cleanup(&mut inner, now);
            if let Some(last) = inner.last_request.get(origin) {
                if now < *last + RATE_LIMIT_WINDOW {
                    return Err(PairingError::RateLimited);
                }
            }
            let pending = inner
                .requests
                .iter()
                .filter(|request| {
                    request.status == RequestStatus::Pending && request.origin == origin
                })
                .count();
            if pending >= MAX_PENDING_REQUESTS {
                return Err(PairingError::TooManyPending);
            }

            let id = JobId::new().to_string();
            let expires_at = now + self.window;
            inner.requests.push(RequestRecord {
                id: id.clone(),
                origin: origin.to_owned(),
                client_name: capped_client_name(client_name),
                created_at: now,
                expires_at,
                status: RequestStatus::Pending,
                token: None,
                approving_since: None,
            });
            inner.last_request.insert(origin.to_owned(), now);
            drop(inner);
            PairRequestCreated { id, expires_at }
        };
        self.bump();
        Ok(created)
    }

    /// Poll a request from the same origin it was created from.
    ///
    /// Unknown ids and requests created by another origin are indistinguishable
    /// (`NotFound`) so the route cannot be used to probe other extensions.
    ///
    /// # Errors
    ///
    /// Returns [`PairingError::NotFound`] for an unknown id or a different origin.
    pub fn poll(
        &self,
        id: &str,
        origin: &str,
        now: OffsetDateTime,
    ) -> Result<PairPoll, PairingError> {
        let api_url = lock(&self.api_url).clone();
        let mut inner = lock(&self.inner);
        cleanup(&mut inner, now);
        let Some(request) = inner.requests.iter_mut().find(|request| request.id == id) else {
            return Err(PairingError::NotFound);
        };
        if request.origin != origin {
            return Err(PairingError::NotFound);
        }
        let result = match request.status {
            RequestStatus::Pending => {
                if now >= request.expires_at {
                    request.status = RequestStatus::Expired;
                    request.token = None;
                    Ok(PairPoll::Expired)
                } else {
                    Ok(PairPoll::Pending)
                }
            }
            RequestStatus::Approving => Ok(PairPoll::Pending),
            RequestStatus::Approved => {
                if now >= request.expires_at {
                    request.status = RequestStatus::Expired;
                    request.token = None;
                    Ok(PairPoll::Expired)
                } else {
                    Ok(PairPoll::Approved {
                        token: request.token.clone(),
                        api_url,
                    })
                }
            }
            RequestStatus::Denied => Ok(PairPoll::Denied),
            RequestStatus::Expired => Ok(PairPoll::Expired),
        };
        drop(inner);
        result
    }

    /// Approve a request, persisting its origin before the token can be delivered.
    ///
    /// # Errors
    ///
    /// Returns [`PairingError::NotFound`] for an unknown id, [`PairingError::Expired`]
    /// for an elapsed request, [`PairingError::NotPending`] when it was already decided,
    /// and [`PairingError::Save`] when the configuration could not be persisted. On a
    /// save failure the request stays pending and the origin is not added.
    #[allow(clippy::too_many_lines)]
    pub async fn approve(&self, id: &str, now: OffsetDateTime) -> Result<(), PairingError> {
        let origin = {
            let mut inner = lock(&self.inner);
            cleanup(&mut inner, now);
            let Some(request) = inner.requests.iter_mut().find(|request| request.id == id) else {
                return Err(PairingError::NotFound);
            };
            let origin = match request.status {
                RequestStatus::Pending => {
                    if now >= request.expires_at {
                        request.status = RequestStatus::Expired;
                        request.token = None;
                        request.approving_since = None;
                        return Err(PairingError::Expired);
                    }
                    request.status = RequestStatus::Approving;
                    request.approving_since = Some(now);
                    request.origin.clone()
                }
                RequestStatus::Expired => return Err(PairingError::Expired),
                RequestStatus::Approving | RequestStatus::Approved | RequestStatus::Denied => {
                    return Err(PairingError::NotPending);
                }
            };
            drop(inner);
            origin
        };

        let config_guard = self.config_lock.lock().await;

        // Waiting for the config lock can outlive the 120-second window or let a
        // deny land. Re-check immediately before touching the origin: an expired
        // or already-decided request must never be persisted.
        let recheck = {
            let mut inner = lock(&self.inner);
            let Some(request) = inner.requests.iter_mut().find(|request| request.id == id) else {
                drop(inner);
                drop(config_guard);
                return Err(PairingError::NotFound);
            };
            if request.status != RequestStatus::Approving {
                let error = if request.status == RequestStatus::Expired || now >= request.expires_at
                {
                    PairingError::Expired
                } else {
                    PairingError::NotPending
                };
                drop(inner);
                drop(config_guard);
                self.bump();
                return Err(error);
            }
            if now >= request.expires_at {
                request.status = RequestStatus::Expired;
                request.token = None;
                request.approving_since = None;
                drop(inner);
                drop(config_guard);
                self.bump();
                return Err(PairingError::Expired);
            }
            drop(inner);
            Ok(())
        };
        recheck?;

        let mut updated = self.config.read().await.clone();
        crate::config_store::run_config_read_hook();
        let added_origin = !updated
            .paired_origins
            .iter()
            .any(|paired| paired == &origin);
        if added_origin {
            updated.paired_origins.push(origin.clone());
        }
        if let Err(error) = crate::config_store::save_off_thread(&updated, &self.home).await {
            drop(config_guard);
            self.restore_pending(id);
            self.bump();
            return Err(PairingError::Save(error));
        }
        // Read the token while still holding the mutation lock so rotation cannot
        // slip between persisting the origin and delivering the credential.
        let token = self.token.read().await.expose().to_owned();

        // Attach only to a still-Approving, unexpired request. If a deny or expiry
        // won the race after the re-check, remove the origin we just added so a
        // decided request never leaves a pairing grant behind.
        let attach = {
            let mut inner = lock(&self.inner);
            inner
                .requests
                .iter_mut()
                .find(|request| request.id == id)
                .map_or(AttachOutcome::NotFound, |request| {
                    if request.status == RequestStatus::Approving && now < request.expires_at {
                        request.status = RequestStatus::Approved;
                        request.token = Some(token);
                        request.approving_since = None;
                        AttachOutcome::Attached
                    } else if request.status == RequestStatus::Expired || now >= request.expires_at
                    {
                        if request.status == RequestStatus::Approving {
                            request.status = RequestStatus::Expired;
                            request.token = None;
                            request.approving_since = None;
                        }
                        AttachOutcome::Expired
                    } else {
                        AttachOutcome::NotPending
                    }
                })
        };

        if attach == AttachOutcome::Attached {
            *self.config.write().await = updated;
            drop(config_guard);
            self.bump();
            return Ok(());
        }

        let rollback_error = if added_origin {
            updated.paired_origins.retain(|paired| paired != &origin);
            Some(crate::config_store::save_off_thread(&updated, &self.home).await)
        } else {
            None
        };
        *self.config.write().await = updated;
        drop(config_guard);
        self.bump();
        if let Some(Err(error)) = rollback_error {
            return Err(PairingError::Save(error));
        }
        match attach {
            AttachOutcome::NotFound => Err(PairingError::NotFound),
            AttachOutcome::Expired => Err(PairingError::Expired),
            AttachOutcome::NotPending => Err(PairingError::NotPending),
            AttachOutcome::Attached => unreachable!("handled above"),
        }
    }

    /// Deny a pending request. No origin is written and no token is retained.
    ///
    /// # Errors
    ///
    /// Returns [`PairingError::NotFound`] for an unknown id, [`PairingError::Expired`]
    /// when the window elapsed, and [`PairingError::NotPending`] when already decided.
    pub fn deny(&self, id: &str, now: OffsetDateTime) -> Result<(), PairingError> {
        {
            let mut inner = lock(&self.inner);
            cleanup(&mut inner, now);
            let Some(request) = inner.requests.iter_mut().find(|request| request.id == id) else {
                return Err(PairingError::NotFound);
            };
            match request.status {
                RequestStatus::Pending => {
                    if now >= request.expires_at {
                        request.status = RequestStatus::Expired;
                        request.token = None;
                        request.approving_since = None;
                        return Err(PairingError::Expired);
                    }
                    request.status = RequestStatus::Denied;
                    request.token = None;
                    request.approving_since = None;
                }
                RequestStatus::Expired => return Err(PairingError::Expired),
                RequestStatus::Approving | RequestStatus::Approved | RequestStatus::Denied => {
                    return Err(PairingError::NotPending);
                }
            }
            drop(inner);
        }
        self.bump();
        Ok(())
    }

    fn restore_pending(&self, id: &str) {
        let mut inner = lock(&self.inner);
        if let Some(request) = inner.requests.iter_mut().find(|request| request.id == id) {
            if request.status == RequestStatus::Approving {
                request.status = RequestStatus::Pending;
                request.approving_since = None;
            }
        }
        drop(inner);
    }

    fn bump(&self) {
        let generation = {
            let mut inner = lock(&self.inner);
            inner.generation = inner.generation.wrapping_add(1);
            inner.generation
        };
        self.updates.send_replace(generation);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn cleanup(inner: &mut Inner, now: OffsetDateTime) {
    for request in &mut inner.requests {
        let expired = now >= request.expires_at;
        if expired
            && matches!(
                request.status,
                RequestStatus::Pending | RequestStatus::Approved
            )
        {
            request.status = RequestStatus::Expired;
            request.token = None;
            request.approving_since = None;
        }
        if request.status == RequestStatus::Approving {
            if let Some(since) = request.approving_since {
                if now >= since + APPROVING_TIMEOUT {
                    request.status = if expired {
                        RequestStatus::Expired
                    } else {
                        RequestStatus::Pending
                    };
                    request.token = None;
                    request.approving_since = None;
                }
            }
        }
    }
    inner.retain_recent(now);
    inner
        .last_request
        .retain(|_, last| now < *last + RATE_LIMIT_WINDOW);
}

impl Inner {
    fn retain_recent(&mut self, now: OffsetDateTime) {
        self.requests
            .retain(|request| now < request.created_at + DECIDED_RETENTION);
    }
}

fn capped_client_name(client_name: &str) -> String {
    let filtered: String = client_name
        .chars()
        .filter(|character| !is_disallowed_name_char(*character))
        .collect();
    let trimmed = filtered.trim();
    let chosen = if trimmed.is_empty() {
        "Chrome extension"
    } else {
        trimmed
    };
    if chosen.len() <= MAX_CLIENT_NAME_BYTES {
        return chosen.to_owned();
    }
    let mut end = MAX_CLIENT_NAME_BYTES;
    while end > 0 && !chosen.is_char_boundary(end) {
        end -= 1;
    }
    chosen.get(..end).unwrap_or_default().to_owned()
}

/// Strip control characters, bidi overrides, zero-width joiners and BOMs so a client
/// name cannot visually reorder or hide the origin shown next to it.
const fn is_disallowed_name_char(character: char) -> bool {
    character.is_control()
        || matches!(
            character,
            '\u{061C}'
                | '\u{200B}'..='\u{200F}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{FEFF}'
        )
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use lestuds_store::config::{Config, Token};
    use time::OffsetDateTime;
    use tokio::sync::RwLock;

    use super::*;

    const ORIGIN: &str = "chrome-extension://aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const OTHER: &str = "chrome-extension://bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    struct Fixture {
        home: tempfile::TempDir,
        manager: PairingManager,
        config: Arc<RwLock<Config>>,
        token: String,
    }

    fn config_lock() -> ConfigLock {
        Arc::new(tokio::sync::Mutex::new(()))
    }

    fn fixture() -> Fixture {
        let home = tempfile::tempdir().expect("tempdir");
        let config = Config::load(home.path()).expect("config");
        let token = Token::load_or_create(home.path()).expect("token");
        let token_value = token.expose().to_string();
        let config = Arc::new(RwLock::new(config));
        let manager = PairingManager::new(
            home.path().to_path_buf(),
            Arc::clone(&config),
            Arc::new(RwLock::new(token)),
            "http://127.0.0.1:8765",
            config_lock(),
        );
        Fixture {
            home,
            manager,
            config,
            token: token_value,
        }
    }

    #[test]
    fn the_cooldown_is_exactly_five_seconds() {
        let fixture = fixture();
        let now = OffsetDateTime::now_utc();
        fixture
            .manager
            .request(ORIGIN, "Chrome", now)
            .expect("first");
        assert!(matches!(
            fixture
                .manager
                .request(ORIGIN, "Chrome", now + Duration::from_millis(4_999)),
            Err(PairingError::RateLimited)
        ));
        fixture
            .manager
            .request(ORIGIN, "Chrome", now + RATE_LIMIT_WINDOW)
            .expect("exactly five seconds is allowed");
    }

    #[test]
    fn one_origin_can_hold_at_most_three_pending_requests() {
        let fixture = fixture();
        let now = OffsetDateTime::now_utc();
        fixture
            .manager
            .request(ORIGIN, "Chrome", now)
            .expect("first");
        fixture
            .manager
            .request(ORIGIN, "Chrome", now + Duration::from_secs(6))
            .expect("second");
        fixture
            .manager
            .request(ORIGIN, "Chrome", now + Duration::from_secs(12))
            .expect("third");
        assert_eq!(fixture.manager.pending().len(), 3);
        assert!(matches!(
            fixture
                .manager
                .request(ORIGIN, "Chrome", now + Duration::from_secs(18)),
            Err(PairingError::TooManyPending)
        ));
        assert!(fixture
            .manager
            .request(OTHER, "Other", now + Duration::from_secs(18))
            .is_ok());
    }

    #[test]
    fn a_request_expires_after_120_seconds_without_a_token() {
        let fixture = fixture();
        let now = OffsetDateTime::now_utc();
        let created = fixture
            .manager
            .request(ORIGIN, "Chrome", now)
            .expect("create");
        assert!(matches!(
            fixture
                .manager
                .poll(&created.id, ORIGIN, now + Duration::from_secs(119))
                .expect("within window"),
            PairPoll::Pending
        ));
        assert!(matches!(
            fixture
                .manager
                .poll(&created.id, ORIGIN, now + Duration::from_secs(121))
                .expect("expired poll"),
            PairPoll::Expired
        ));
        assert_eq!(fixture.manager.pending(), Vec::<PairPrompt>::new());
        assert!(matches!(
            fixture
                .manager
                .deny(&created.id, now + Duration::from_secs(122)),
            Err(PairingError::Expired)
        ));
        assert!(matches!(
            fixture
                .manager
                .poll(&created.id, ORIGIN, now + Duration::from_secs(123))
                .expect("still expired"),
            PairPoll::Expired
        ));
    }

    #[test]
    fn an_expired_request_does_not_count_against_the_pending_cap() {
        let fixture = fixture();
        let now = OffsetDateTime::now_utc();
        for offset in [0, 6, 12] {
            fixture
                .manager
                .request(ORIGIN, "Chrome", now + Duration::from_secs(offset))
                .expect("create pending");
        }
        let later = now + Duration::from_secs(200);
        let created = fixture
            .manager
            .request(ORIGIN, "Chrome", later)
            .expect("expired requests were cleaned up");
        assert!(matches!(
            fixture
                .manager
                .poll(&created.id, ORIGIN, later)
                .expect("new request is pending"),
            PairPoll::Pending
        ));
        assert_eq!(fixture.manager.pending().len(), 1);
    }

    #[test]
    fn deny_is_one_way_and_never_keeps_a_token() {
        let fixture = fixture();
        let now = OffsetDateTime::now_utc();
        let created = fixture
            .manager
            .request(ORIGIN, "Chrome", now)
            .expect("create");
        fixture.manager.deny(&created.id, now).expect("deny");
        assert!(matches!(
            fixture.manager.deny(&created.id, now),
            Err(PairingError::NotPending)
        ));
        assert!(matches!(
            fixture.manager.poll(&created.id, ORIGIN, now),
            Ok(PairPoll::Denied)
        ));
        assert_eq!(
            fixture.config.try_read().expect("config").paired_origins,
            Vec::<String>::new()
        );
    }

    #[tokio::test]
    async fn a_config_save_failure_leaves_the_request_pending_and_unpaired() {
        let fixture = fixture();
        let blocked = fixture.home.path().join("blocked");
        std::fs::write(&blocked, b"not a directory").expect("blocked file");
        let manager = PairingManager::new(
            blocked,
            Arc::clone(&fixture.config),
            Arc::new(RwLock::new(
                Token::load_or_create(fixture.home.path()).expect("token"),
            )),
            "http://127.0.0.1:8765",
            config_lock(),
        );
        let now = OffsetDateTime::now_utc();
        let created = manager.request(ORIGIN, "Chrome", now).expect("create");

        let error = manager
            .approve(&created.id, now)
            .await
            .expect_err("save fails");
        assert!(matches!(error, PairingError::Save(_)));
        assert!(matches!(
            manager.poll(&created.id, ORIGIN, now),
            Ok(PairPoll::Pending)
        ));
        assert_eq!(manager.pending().len(), 1);

        let stored = Config::load(fixture.home.path()).expect("reload config");
        assert_eq!(stored.paired_origins, Vec::<String>::new());
    }

    #[test]
    fn a_prompt_never_carries_a_token_and_has_an_expiry() {
        let fixture = fixture();
        let now = OffsetDateTime::now_utc();
        let created = fixture
            .manager
            .request(ORIGIN, "Chrome", now)
            .expect("create");
        let pending = fixture.manager.pending();
        let debug = format!("{pending:?}");
        assert!(!debug.contains("token"));
        assert!(created.expires_at > now);
    }

    #[tokio::test]
    async fn approved_polls_redeliver_the_token_until_the_request_expires() {
        let fixture = fixture();
        let now = OffsetDateTime::now_utc();
        let created = fixture
            .manager
            .request(ORIGIN, "Chrome", now)
            .expect("create");
        fixture
            .manager
            .approve(&created.id, now)
            .await
            .expect("approve");

        for offset in [60, 119] {
            match fixture
                .manager
                .poll(&created.id, ORIGIN, now + Duration::from_secs(offset))
                .expect("approved poll")
            {
                PairPoll::Approved {
                    token: Some(token),
                    api_url,
                } => {
                    assert_eq!(token, fixture.token, "the token must be re-delivered");
                    assert_eq!(api_url, "http://127.0.0.1:8765");
                }
                _ => panic!("approved poll at {offset}s must carry the token"),
            }
        }
        assert!(matches!(
            fixture
                .manager
                .poll(&created.id, ORIGIN, now + Duration::from_secs(121))
                .expect("expired poll"),
            PairPoll::Expired
        ));
    }

    #[tokio::test]
    async fn approve_after_expiry_returns_expired_and_leaves_no_origin() {
        let fixture = fixture();
        let now = OffsetDateTime::now_utc();
        let created = fixture
            .manager
            .request(ORIGIN, "Chrome", now)
            .expect("create");

        let error = fixture
            .manager
            .approve(&created.id, now + Duration::from_secs(121))
            .await
            .expect_err("expired approval");
        assert!(matches!(error, PairingError::Expired));
        assert_eq!(
            fixture.config.try_read().expect("config").paired_origins,
            Vec::<String>::new()
        );
        let stored = Config::load(fixture.home.path()).expect("reload config");
        assert_eq!(stored.paired_origins, Vec::<String>::new());
        assert!(matches!(
            fixture
                .manager
                .poll(&created.id, ORIGIN, now + Duration::from_secs(122))
                .expect("expired poll"),
            PairPoll::Expired
        ));
    }

    #[tokio::test]
    async fn an_already_decided_request_cannot_be_approved_again() {
        let fixture = fixture();
        let now = OffsetDateTime::now_utc();
        let denied = fixture
            .manager
            .request(ORIGIN, "Chrome", now)
            .expect("create denied");
        fixture.manager.deny(&denied.id, now).expect("deny");
        assert!(matches!(
            fixture.manager.approve(&denied.id, now).await,
            Err(PairingError::NotPending)
        ));

        let approved = fixture
            .manager
            .request(OTHER, "Chrome", now)
            .expect("create approved");
        fixture
            .manager
            .approve(&approved.id, now)
            .await
            .expect("approve");
        assert!(matches!(
            fixture.manager.approve(&approved.id, now).await,
            Err(PairingError::NotPending)
        ));
    }

    #[tokio::test]
    async fn concurrent_approvals_keep_both_origins_in_the_live_and_saved_config() {
        let fixture = fixture();
        let now = OffsetDateTime::now_utc();
        let first = fixture
            .manager
            .request(ORIGIN, "First", now)
            .expect("first request");
        let second = fixture
            .manager
            .request(OTHER, "Second", now)
            .expect("second request");

        let (first_result, second_result) = tokio::join!(
            fixture.manager.approve(&first.id, now),
            fixture.manager.approve(&second.id, now),
        );
        first_result.expect("first approval");
        second_result.expect("second approval");

        let live = fixture
            .config
            .try_read()
            .expect("config")
            .paired_origins
            .clone();
        assert!(live.iter().any(|origin| origin == ORIGIN), "live: {live:?}");
        assert!(live.iter().any(|origin| origin == OTHER), "live: {live:?}");
        let stored = Config::load(fixture.home.path()).expect("reload config");
        assert!(
            stored.paired_origins.iter().any(|origin| origin == ORIGIN),
            "saved: {:?}",
            stored.paired_origins
        );
        assert!(
            stored.paired_origins.iter().any(|origin| origin == OTHER),
            "saved: {:?}",
            stored.paired_origins
        );
    }

    async fn wait_for_status(manager: &PairingManager, id: &str, expected: RequestStatus) {
        for _ in 0..200 {
            let status = {
                let inner = lock(&manager.inner);
                inner
                    .requests
                    .iter()
                    .find(|request| request.id == id)
                    .map(|request| request.status)
            };
            if status == Some(expected) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("request never reached {expected:?}");
    }

    #[tokio::test]
    async fn approval_rechecks_expiry_after_waiting_for_the_config_lock() {
        let fixture = fixture();
        let now = OffsetDateTime::now_utc();
        let created = fixture
            .manager
            .request(ORIGIN, "Chrome", now)
            .expect("create");

        // Hold the shared config lock so approval stalls after its first check.
        let guard = fixture.manager.config_lock.lock().await;
        let manager = fixture.manager.clone();
        let id = created.id.clone();
        let approval = tokio::spawn(async move { manager.approve(&id, now).await });
        wait_for_status(&fixture.manager, &created.id, RequestStatus::Approving).await;

        // The request expires while approval waits for the lock.
        {
            let mut inner = lock(&fixture.manager.inner);
            {
                let request = inner
                    .requests
                    .iter_mut()
                    .find(|request| request.id == created.id)
                    .expect("request");
                request.expires_at = now;
            }
            drop(inner);
        }
        drop(guard);

        let error = approval
            .await
            .expect("approval task")
            .expect_err("expired approval");
        assert!(matches!(error, PairingError::Expired));
        assert_eq!(
            fixture.config.try_read().expect("config").paired_origins,
            Vec::<String>::new(),
            "an expired approval must not persist the origin"
        );
        let stored = Config::load(fixture.home.path()).expect("reload config");
        assert_eq!(stored.paired_origins, Vec::<String>::new());
        assert!(matches!(
            fixture
                .manager
                .poll(&created.id, ORIGIN, now)
                .expect("poll"),
            PairPoll::Expired
        ));
    }

    #[tokio::test]
    async fn approval_rechecks_a_decision_after_waiting_for_the_config_lock() {
        let fixture = fixture();
        let now = OffsetDateTime::now_utc();
        let created = fixture
            .manager
            .request(ORIGIN, "Chrome", now)
            .expect("create");

        let guard = fixture.manager.config_lock.lock().await;
        let manager = fixture.manager.clone();
        let id = created.id.clone();
        let approval = tokio::spawn(async move { manager.approve(&id, now).await });
        wait_for_status(&fixture.manager, &created.id, RequestStatus::Approving).await;

        // Another surface denies while approval waits for the lock.
        {
            let mut inner = lock(&fixture.manager.inner);
            {
                let request = inner
                    .requests
                    .iter_mut()
                    .find(|request| request.id == created.id)
                    .expect("request");
                request.status = RequestStatus::Denied;
                request.approving_since = None;
            }
            drop(inner);
        }
        drop(guard);

        let error = approval
            .await
            .expect("approval task")
            .expect_err("decided approval");
        assert!(matches!(error, PairingError::NotPending));
        assert_eq!(
            fixture.config.try_read().expect("config").paired_origins,
            Vec::<String>::new()
        );
        let stored = Config::load(fixture.home.path()).expect("reload config");
        assert_eq!(stored.paired_origins, Vec::<String>::new());
    }

    #[test]
    fn a_stuck_approving_request_returns_to_pending() {
        let fixture = fixture();
        let now = OffsetDateTime::now_utc();
        let id = "stuck-request";
        {
            let mut inner = lock(&fixture.manager.inner);
            inner.requests.push(RequestRecord {
                id: id.to_owned(),
                origin: ORIGIN.to_owned(),
                client_name: "Chrome".to_owned(),
                created_at: now,
                expires_at: now + PAIRING_WINDOW,
                status: RequestStatus::Approving,
                token: None,
                approving_since: Some(now - APPROVING_TIMEOUT - Duration::from_secs(1)),
            });
        }

        let pending = fixture.manager.pending();
        assert_eq!(pending.len(), 1, "a stalled approval must be retryable");
        assert_eq!(pending[0].id, id);
    }
}

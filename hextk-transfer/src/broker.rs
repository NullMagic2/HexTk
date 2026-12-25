//! Module: hextk_transfer.broker
//! Purpose: Headless SelectionBroker multiplexing isolated TransferSessions onto Wayland or X11.
//! Created: 2026-12-25
//! Architecture: Bridges HostSelectionBackend (Wayland data-control or X11 XFIXES + INCR) with
//! SessionHub, enforcing origin-epoch echo suppression, live offer revocation, and idle parking.

#![deny(unsafe_code)]

use crate::host_export::{LazyHostRangeReader, export_host_file_offer_to_session};
use crate::peer::{ClipboardOffer, OfferEpoch, SessionId, TransferPeer};
use crate::policy::{ShareChannel, SharingPolicy, TransferDirection};
use crate::progress::TransferHandle;
use crate::session::{PolicyChangeEvent, SessionHub, TransferSession};
use crate::xdg_file_transfer::XdgPortalTransport;
use hex_toolkit::observable::Observable;
use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

pub type HostStreamOpen =
    Arc<dyn Fn(&str) -> ToolkitResult<Box<dyn Read + Send>> + Send + Sync>;
pub type HostEventSink = Arc<dyn Fn(HostSelectionEvent) + Send + Sync>;

/// Lazy peer offer handed to a HostSelectionBackend for host clipboard publication.
#[derive(Clone)]
pub struct HostPublishedOffer {
    pub token: u64,
    pub session_id: SessionId,
    pub epoch: OfferEpoch,
    pub mimes: Vec<String>,
    pub content_digest: Option<[u8; 32]>,
    pub open_stream: HostStreamOpen,
}

impl std::fmt::Debug for HostPublishedOffer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HostPublishedOffer")
            .field("token", &self.token)
            .field("session_id", &self.session_id)
            .field("epoch", &self.epoch)
            .field("mimes", &self.mimes)
            .finish()
    }
}

/// Host clipboard lifecycle event pushed from a Wayland or X11 backend into SelectionBroker.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum HostSelectionEvent {
    HostChanged {
        mimes: Vec<String>,
        owner_token: Option<u64>,
        content_digest: Option<[u8; 32]>,
    },
    PublishedOfferLost {
        token: u64,
    },
}

/// Platform backend contract implemented by Wayland data-control and X11 XFIXES + INCR drivers.
/// When set_observing(false) is active, implementations park without background polling wakeups.
pub trait HostSelectionBackend: Send + Sync {
    fn backend_name(&self) -> &'static str;

    fn is_observing(&self) -> bool;

    fn set_observing(&self, active: bool) -> ToolkitResult<()>;

    fn publish_offer(&self, offer: HostPublishedOffer) -> ToolkitResult<()>;

    fn withdraw_offer(&self, expected_token: u64) -> ToolkitResult<bool>;

    fn active_offer_token(&self) -> Option<u64>;

    fn install_host_event_sink(&self, sink: HostEventSink);
}

#[derive(Clone, Copy, Debug)]
struct ActivePublishedOrigin {
    token: u64,
    session_id: SessionId,
    epoch: OfferEpoch,
    content_digest: Option<[u8; 32]>,
}

struct BrokerInner {
    hub: SessionHub,
    backend: Arc<dyn HostSelectionBackend>,
    active_origin: RwLock<Option<ActivePublishedOrigin>>,
    next_token: AtomicU64,
    host_epoch: AtomicU64,
    echo_suppressed: AtomicU64,
    withdraw_count: AtomicU64,
    last_host_mimes: Mutex<Vec<String>>,
}

/// Focus-free clipboard multiplexer over one Wayland or X11 host selection backend.
/// Enforces global and per-session SharingPolicy with sub-millisecond live offer revocation.
#[derive(Clone)]
pub struct SelectionBroker(Arc<BrokerInner>);

impl SelectionBroker {
    pub fn new(backend: Arc<dyn HostSelectionBackend>) -> Self {
        Self::with_policy(backend, SharingPolicy::bidirectional())
    }

    pub fn with_policy(
        backend: Arc<dyn HostSelectionBackend>,
        global_policy: SharingPolicy,
    ) -> Self {
        let broker = Self(Arc::new(BrokerInner {
            hub: SessionHub::new(global_policy),
            backend: backend.clone(),
            active_origin: RwLock::new(None),
            next_token: AtomicU64::new(0),
            host_epoch: AtomicU64::new(0),
            echo_suppressed: AtomicU64::new(0),
            withdraw_count: AtomicU64::new(0),
            last_host_mimes: Mutex::new(Vec::new()),
        }));
        let weak = Arc::downgrade(&broker.0);
        backend.install_host_event_sink(Arc::new(move |event| {
            if let Some(inner) = weak.upgrade() {
                SelectionBroker(inner).on_host_selection_changed(event);
            }
        }));
        let _ = broker.sync_observation();
        broker
    }

    pub fn connect_auto(global_policy: SharingPolicy) -> ToolkitResult<Self> {
        #[cfg(target_os = "linux")]
        if let Ok(wl) = crate::wayland_data_control::WaylandDataControlBackend::connect_default() {
            return Ok(Self::with_policy(Arc::new(wl), global_policy));
        }
        #[cfg(unix)]
        if let Ok(x11) = crate::x11_broker::X11SelectionBrokerBackend::connect_default() {
            return Ok(Self::with_policy(Arc::new(x11), global_policy));
        }
        Err(ToolkitError::new(
            ErrorDomain::Native,
            ErrorKind::Unavailable,
            "hextk-transfer: no Wayland data-control or X11 XFIXES display available",
        ))
    }

    pub fn backend_name(&self) -> &'static str {
        self.0.backend.backend_name()
    }

    pub fn hub(&self) -> &SessionHub {
        &self.0.hub
    }

    pub fn global_policy(&self) -> SharingPolicy {
        self.0.hub.global_policy()
    }

    pub fn global_policy_observable(&self) -> Observable<SharingPolicy> {
        self.0.hub.global_policy_observable()
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.0.hub.set_enabled(enabled);
        if !enabled {
            self.withdraw_active_if(|_| true);
        }
        let _ = self.sync_observation();
    }

    pub fn set_global_policy(&self, policy: SharingPolicy) {
        self.0.hub.set_global_policy(policy);
        let _ = self.sync_observation();
    }

    pub fn set_global_clipboard_direction(&self, direction: crate::policy::ShareDirection) {
        self.0.hub.set_global_clipboard_direction(direction);
        let _ = self.sync_observation();
    }

    pub fn set_global_clipboard_enabled(&self, enabled: bool) {
        self.0.hub.set_global_clipboard_enabled(enabled);
        let _ = self.sync_observation();
    }

    pub fn session(&self, id: SessionId) -> Option<TransferSession> {
        self.0.hub.session(id)
    }

    pub fn session_by_name(&self, name: &str) -> Option<TransferSession> {
        self.0.hub.session_by_name(name)
    }

    pub fn set_session_clipboard_enabled(&self, id: SessionId, enabled: bool) -> bool {
        self.0.hub.set_session_clipboard_enabled(id, enabled)
    }

    pub fn toggle_session_clipboard(&self, id: SessionId) -> Option<bool> {
        self.0.hub.toggle_session_clipboard(id)
    }

    pub fn set_session_clipboard_direction(
        &self,
        id: SessionId,
        direction: crate::policy::ShareDirection,
    ) -> bool {
        self.0.hub.set_session_clipboard_direction(id, direction)
    }

    pub fn is_session_clipboard_enabled(&self, id: SessionId) -> Option<bool> {
        self.0.hub.is_session_clipboard_enabled(id)
    }

    pub fn session_clipboard_direction(
        &self,
        id: SessionId,
    ) -> Option<crate::policy::ShareDirection> {
        self.0.hub.session_clipboard_direction(id)
    }

    pub fn create_session(
        &self,
        name: impl Into<String>,
        peer: Arc<dyn TransferPeer>,
        policy: SharingPolicy,
    ) -> TransferSession {
        let session = self.0.hub.create_session(name, peer, policy);
        let weak = Arc::downgrade(&self.0);
        session.subscribe_policy(move |ev: PolicyChangeEvent| {
            if let Some(inner) = weak.upgrade() {
                let broker = SelectionBroker(inner);
                if ev.revocation.clipboard_guest_to_host {
                    broker.withdraw_active_if(|origin| origin.session_id == ev.session_id);
                }
                let _ = broker.sync_observation();
            }
        });
        let _ = self.sync_observation();
        session
    }

    pub fn remove_session(&self, id: SessionId) -> bool {
        self.withdraw_active_if(|origin| origin.session_id == id);
        let removed = self.0.hub.remove_session(id);
        let _ = self.sync_observation();
        removed
    }

    pub fn active_host_owner(&self) -> Option<SessionId> {
        let origin = *self
            .0
            .active_origin
            .read()
            .unwrap_or_else(|e| e.into_inner());
        origin.map(|o| o.session_id)
    }

    pub fn active_offer_epoch(&self) -> Option<OfferEpoch> {
        let origin = *self
            .0
            .active_origin
            .read()
            .unwrap_or_else(|e| e.into_inner());
        origin.map(|o| o.epoch)
    }

    pub fn active_offer_token(&self) -> Option<u64> {
        self.0.backend.active_offer_token()
    }

    pub fn is_observing_host(&self) -> bool {
        self.0.backend.is_observing()
    }

    pub fn echo_suppressed_count(&self) -> u64 {
        self.0.echo_suppressed.load(Ordering::Acquire)
    }

    pub fn withdraw_count(&self) -> u64 {
        self.0.withdraw_count.load(Ordering::Acquire)
    }

    pub fn publish_peer_offer(
        &self,
        session_id: SessionId,
        offer: ClipboardOffer,
    ) -> ToolkitResult<u64> {
        let session = self.0.hub.session(session_id).ok_or_else(|| {
            ToolkitError::new(
                ErrorDomain::Io,
                ErrorKind::NotFound,
                "hextk-transfer: unknown session",
            )
        })?;
        session.check_allowed(ShareChannel::Clipboard, TransferDirection::GuestToHost)?;
        if offer.mimes.is_empty() {
            return Err(ToolkitError::new(
                ErrorDomain::Io,
                ErrorKind::InvalidArgument,
                "hextk-transfer: empty clipboard offer",
            ));
        }
        let token = self.0.next_token.fetch_add(1, Ordering::AcqRel) + 1;
        let epoch = offer.epoch;
        let session_for_stream = session.clone();
        let open_stream: HostStreamOpen = Arc::new(move |mime: &str| {
            session_for_stream.open_peer_clipboard_stream(epoch, mime)
        });
        let published = HostPublishedOffer {
            token,
            session_id,
            epoch,
            mimes: offer.mimes,
            content_digest: offer.content_digest,
            open_stream,
        };
        let origin = ActivePublishedOrigin {
            token,
            session_id,
            epoch,
            content_digest: published.content_digest,
        };
        {
            let mut guard = self
                .0
                .active_origin
                .write()
                .unwrap_or_else(|e| e.into_inner());
            *guard = Some(origin);
        }
        if let Err(err) = self.0.backend.publish_offer(published) {
            let mut guard = self
                .0
                .active_origin
                .write()
                .unwrap_or_else(|e| e.into_inner());
            if guard.is_some_and(|o| o.token == token) {
                *guard = None;
            }
            return Err(err);
        }
        Ok(token)
    }

    pub fn on_host_selection_changed(&self, event: HostSelectionEvent) {
        match event {
            HostSelectionEvent::PublishedOfferLost { token } => {
                let mut guard = self
                    .0
                    .active_origin
                    .write()
                    .unwrap_or_else(|e| e.into_inner());
                if guard.is_some_and(|o| o.token == token) {
                    *guard = None;
                }
            }
            HostSelectionEvent::HostChanged {
                mimes,
                owner_token,
                content_digest,
            } => {
                let active = *self
                    .0
                    .active_origin
                    .read()
                    .unwrap_or_else(|e| e.into_inner());

                let echo_session = active.and_then(|origin| {
                    let same_token = owner_token == Some(origin.token);
                    let same_digest = content_digest.is_some()
                        && origin.content_digest.is_some()
                        && content_digest == origin.content_digest;
                    if same_token || same_digest {
                        Some(origin.session_id)
                    } else {
                        None
                    }
                });

                if echo_session.is_some() {
                    self.0.echo_suppressed.fetch_add(1, Ordering::Relaxed);
                } else if owner_token.is_none() {
                    let mut guard = self
                        .0
                        .active_origin
                        .write()
                        .unwrap_or_else(|e| e.into_inner());
                    *guard = None;
                }

                if let Ok(mut last) = self.0.last_host_mimes.lock() {
                    *last = mimes.clone();
                }

                if !self.0.hub.any_session_allows(
                    ShareChannel::Clipboard,
                    TransferDirection::HostToGuest,
                ) {
                    return;
                }

                let epoch = OfferEpoch(self.0.host_epoch.fetch_add(1, Ordering::AcqRel) + 1);
                let mut offer = ClipboardOffer::new(epoch, mimes);
                if let Some(digest) = content_digest {
                    offer = offer.with_digest(digest);
                }

                for session in self.0.hub.sessions() {
                    if Some(session.id()) == echo_session {
                        continue;
                    }
                    if session.allows(ShareChannel::Clipboard, TransferDirection::HostToGuest) {
                        let _ = session.forward_host_clipboard(offer.clone());
                    }
                }
            }
        }
    }

    /// Intercepts host text/uri-list, gnome-copied-files, or XDG FileTransfer offers and
    /// delivers a lazy HostRangeReader + TransferHandle to every session allowing Files::HostToGuest.
    pub fn dispatch_host_file_offer(
        &self,
        mime: &str,
        payload: &[u8],
        xdg_portal: Option<&dyn XdgPortalTransport>,
    ) -> ToolkitResult<Vec<(SessionId, Arc<LazyHostRangeReader>, TransferHandle)>> {
        if !self
            .0
            .hub
            .any_session_allows(ShareChannel::Files, TransferDirection::HostToGuest)
        {
            return Ok(Vec::new());
        }
        let mut exported = Vec::new();
        for session in self.0.hub.sessions() {
            if !session.allows(ShareChannel::Files, TransferDirection::HostToGuest) {
                continue;
            }
            let (reader, handle) =
                export_host_file_offer_to_session(&session, mime, payload, xdg_portal)?;
            exported.push((session.id(), reader, handle));
        }
        Ok(exported)
    }

    fn withdraw_active_if(&self, predicate: impl FnOnce(ActivePublishedOrigin) -> bool) {
        let token_to_withdraw = {
            let mut guard = self
                .0
                .active_origin
                .write()
                .unwrap_or_else(|e| e.into_inner());
            match *guard {
                Some(origin) if predicate(origin) => {
                    *guard = None;
                    Some(origin.token)
                }
                _ => None,
            }
        };
        if let Some(token) = token_to_withdraw
            && let Ok(true) = self.0.backend.withdraw_offer(token)
        {
            self.0.withdraw_count.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn sync_observation(&self) -> ToolkitResult<()> {
        let should_observe = self
            .0
            .hub
            .any_session_allows(ShareChannel::Clipboard, TransferDirection::HostToGuest);
        self.0.backend.set_observing(should_observe)
    }
}

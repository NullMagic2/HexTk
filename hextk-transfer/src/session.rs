//! Module: hextk_transfer.session
//! Purpose: Manage isolated TransferSessions under a global master SharingPolicy hub.
//! Created: 2026-12-25
//! Architecture: Resolves effective policy reactively as global.intersect(session), publishes
//! HexTk Observable updates for UI bindings, and enforces permission checks with zero leaks.

#![deny(unsafe_code)]

use crate::peer::{
    ClipboardOffer, HostRangeReader, OfferEpoch, SessionId, TransferEntryId, TransferManifest,
    TransferPeer,
};
use crate::policy::{
    PolicyRevocation, ShareChannel, ShareDirection, SharingPolicy, TransferDirection,
};
use hex_toolkit::observable::Observable;
use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use std::collections::BTreeMap;
use std::io::Read;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

fn denied(msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Io, ErrorKind::PermissionDenied, msg)
}

fn unavailable(msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Io, ErrorKind::Unavailable, msg)
}

fn lock_read<T>(lock: &RwLock<T>) -> std::sync::RwLockReadGuard<'_, T> {
    lock.read().unwrap_or_else(|e| e.into_inner())
}

fn lock_write<T>(lock: &RwLock<T>) -> std::sync::RwLockWriteGuard<'_, T> {
    lock.write().unwrap_or_else(|e| e.into_inner())
}

/// Reactive notification emitted whenever a session's effective SharingPolicy changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PolicyChangeEvent {
    pub session_id: SessionId,
    pub previous_effective: SharingPolicy,
    pub effective: SharingPolicy,
    pub configured: SharingPolicy,
    pub revocation: PolicyRevocation,
}

type PolicyCallback = Arc<dyn Fn(PolicyChangeEvent) + Send + Sync>;

struct SessionPolicyState {
    configured: SharingPolicy,
    effective: SharingPolicy,
    remembered_clipboard: ShareDirection,
    remembered_files: ShareDirection,
    remembered_dnd: ShareDirection,
    subscribers: Vec<(u64, PolicyCallback)>,
    next_sub_id: u64,
}

struct SessionInner {
    id: SessionId,
    name: String,
    peer: Arc<dyn TransferPeer>,
    global_policy: Arc<RwLock<SharingPolicy>>,
    state: RwLock<SessionPolicyState>,
    effective_obs: Observable<SharingPolicy>,
    next_epoch: AtomicU64,
}

/// Isolated handle for one VM, container, or remote peer session.
/// Effective permissions always intersect the parent SessionHub global policy with local policy.
#[derive(Clone)]
pub struct TransferSession(Arc<SessionInner>);

impl std::fmt::Debug for TransferSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TransferSession")
            .field("id", &self.0.id)
            .field("name", &self.0.name)
            .field("configured", &self.configured_policy())
            .field("effective", &self.effective_policy())
            .finish()
    }
}

impl TransferSession {
    pub fn id(&self) -> SessionId {
        self.0.id
    }

    pub fn name(&self) -> &str {
        &self.0.name
    }

    pub fn peer(&self) -> &Arc<dyn TransferPeer> {
        &self.0.peer
    }

    pub fn configured_policy(&self) -> SharingPolicy {
        lock_read(&self.0.state).configured
    }

    pub fn effective_policy(&self) -> SharingPolicy {
        lock_read(&self.0.state).effective
    }

    pub fn effective_policy_observable(&self) -> Observable<SharingPolicy> {
        self.0.effective_obs.clone()
    }

    pub fn next_epoch(&self) -> OfferEpoch {
        OfferEpoch(self.0.next_epoch.fetch_add(1, Ordering::AcqRel) + 1)
    }

    pub fn subscribe_policy(
        &self,
        callback: impl Fn(PolicyChangeEvent) + Send + Sync + 'static,
    ) -> u64 {
        let mut state = lock_write(&self.0.state);
        state.next_sub_id = state.next_sub_id.saturating_add(1);
        let id = state.next_sub_id;
        state.subscribers.push((id, Arc::new(callback)));
        id
    }

    pub fn unsubscribe_policy(&self, subscription_id: u64) -> bool {
        let mut state = lock_write(&self.0.state);
        let before = state.subscribers.len();
        state.subscribers.retain(|(id, _)| *id != subscription_id);
        state.subscribers.len() != before
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.update_configured(|state| {
            state.configured.enabled = enabled;
        });
    }

    pub fn set_policy(&self, policy: SharingPolicy) {
        self.update_configured(|state| {
            state.configured = policy;
            if !policy.clipboard.is_disabled() {
                state.remembered_clipboard = policy.clipboard;
            }
            if !policy.files.is_disabled() {
                state.remembered_files = policy.files;
            }
            if !policy.drag_and_drop.is_disabled() {
                state.remembered_dnd = policy.drag_and_drop;
            }
        });
    }

    pub fn set_clipboard(&self, direction: ShareDirection) {
        self.update_configured(|state| {
            state.configured.clipboard = direction;
            if !direction.is_disabled() {
                state.remembered_clipboard = direction;
            }
        });
    }

    pub fn set_clipboard_enabled(&self, enabled: bool) {
        self.update_configured(|state| {
            if enabled {
                let restored = if state.remembered_clipboard.is_disabled() {
                    ShareDirection::Bidirectional
                } else {
                    state.remembered_clipboard
                };
                state.configured.clipboard = restored;
            } else {
                if !state.configured.clipboard.is_disabled() {
                    state.remembered_clipboard = state.configured.clipboard;
                }
                state.configured.clipboard = ShareDirection::Disabled;
            }
        });
    }

    /// Toggles clipboard sharing for this VM session, preserving its configured direction,
    /// and returns the new configured clipboard enabled state.
    pub fn toggle_clipboard(&self) -> bool {
        let mut now_enabled = false;
        self.update_configured(|state| {
            let currently_enabled = !state.configured.clipboard.is_disabled();
            if currently_enabled {
                state.remembered_clipboard = state.configured.clipboard;
                state.configured.clipboard = ShareDirection::Disabled;
                now_enabled = false;
            } else {
                let restored = if state.remembered_clipboard.is_disabled() {
                    ShareDirection::Bidirectional
                } else {
                    state.remembered_clipboard
                };
                state.configured.clipboard = restored;
                now_enabled = true;
            }
        });
        now_enabled
    }

    pub fn clipboard_sharing_enabled(&self) -> bool {
        !self.effective_policy().clipboard.is_disabled()
    }

    pub fn clipboard_sharing_configured(&self) -> bool {
        let p = self.configured_policy();
        p.enabled && !p.clipboard.is_disabled()
    }

    pub fn clipboard_direction(&self) -> ShareDirection {
        self.effective_policy().clipboard
    }

    pub fn is_clipboard_allowed(&self, direction: TransferDirection) -> bool {
        self.effective_policy()
            .allows(ShareChannel::Clipboard, direction)
    }

    pub fn set_files(&self, direction: ShareDirection) {
        self.update_configured(|state| {
            state.configured.files = direction;
            if !direction.is_disabled() {
                state.remembered_files = direction;
            }
        });
    }

    pub fn set_files_enabled(&self, enabled: bool) {
        self.update_configured(|state| {
            if enabled {
                let restored = if state.remembered_files.is_disabled() {
                    ShareDirection::Bidirectional
                } else {
                    state.remembered_files
                };
                state.configured.files = restored;
            } else {
                if !state.configured.files.is_disabled() {
                    state.remembered_files = state.configured.files;
                }
                state.configured.files = ShareDirection::Disabled;
            }
        });
    }

    pub fn set_drag_and_drop(&self, direction: ShareDirection) {
        self.update_configured(|state| {
            state.configured.drag_and_drop = direction;
            if !direction.is_disabled() {
                state.remembered_dnd = direction;
            }
        });
    }

    pub fn set_dnd_enabled(&self, enabled: bool) {
        self.update_configured(|state| {
            if enabled {
                let restored = if state.remembered_dnd.is_disabled() {
                    ShareDirection::Bidirectional
                } else {
                    state.remembered_dnd
                };
                state.configured.drag_and_drop = restored;
            } else {
                if !state.configured.drag_and_drop.is_disabled() {
                    state.remembered_dnd = state.configured.drag_and_drop;
                }
                state.configured.drag_and_drop = ShareDirection::Disabled;
            }
        });
    }

    pub fn allows(&self, channel: ShareChannel, direction: TransferDirection) -> bool {
        self.effective_policy().allows(channel, direction)
    }

    pub fn check_allowed(
        &self,
        channel: ShareChannel,
        direction: TransferDirection,
    ) -> ToolkitResult<()> {
        if self.allows(channel, direction) {
            Ok(())
        } else {
            Err(denied("hextk-transfer: sharing policy denies direction"))
        }
    }

    pub fn forward_host_clipboard(&self, offer: ClipboardOffer) -> ToolkitResult<()> {
        self.check_allowed(ShareChannel::Clipboard, TransferDirection::HostToGuest)?;
        self.0.peer.advertise_host_clipboard(offer)
    }

    pub fn open_peer_clipboard_stream(
        &self,
        epoch: OfferEpoch,
        mime: &str,
    ) -> ToolkitResult<Box<dyn Read + Send>> {
        self.check_allowed(ShareChannel::Clipboard, TransferDirection::GuestToHost)?;
        self.0.peer.open_peer_clipboard_stream(epoch, mime)
    }

    pub fn forward_host_files(&self, reader: Arc<dyn HostRangeReader>) -> ToolkitResult<()> {
        self.check_allowed(ShareChannel::Files, TransferDirection::HostToGuest)?;
        self.0.peer.advertise_host_files(reader)
    }

    pub fn remote_manifest(&self, epoch: OfferEpoch) -> ToolkitResult<TransferManifest> {
        self.check_allowed(ShareChannel::Files, TransferDirection::GuestToHost)?;
        let source = self
            .0
            .peer
            .remote_stream_source()
            .ok_or_else(|| unavailable("hextk-transfer: peer provides no remote stream source"))?;
        source.manifest(epoch)
    }

    pub fn read_remote_range(
        &self,
        epoch: OfferEpoch,
        entry: TransferEntryId,
        offset: u64,
        buf: &mut [u8],
    ) -> ToolkitResult<usize> {
        self.check_allowed(ShareChannel::Files, TransferDirection::GuestToHost)?;
        let source = self
            .0
            .peer
            .remote_stream_source()
            .ok_or_else(|| unavailable("hextk-transfer: peer provides no remote stream source"))?;
        source.read_range(epoch, entry, offset, buf)
    }

    fn update_configured(&self, mutate: impl FnOnce(&mut SessionPolicyState)) {
        let global = *lock_read(&self.0.global_policy);
        let transition = {
            let mut state = lock_write(&self.0.state);
            mutate(&mut state);
            let next_effective = global.intersect(state.configured);
            let prev_effective = state.effective;
            if next_effective == prev_effective {
                None
            } else {
                state.effective = next_effective;
                let revocation = PolicyRevocation::between(prev_effective, next_effective);
                let event = PolicyChangeEvent {
                    session_id: self.0.id,
                    previous_effective: prev_effective,
                    effective: next_effective,
                    configured: state.configured,
                    revocation,
                };
                let subs: Vec<PolicyCallback> =
                    state.subscribers.iter().map(|(_, cb)| cb.clone()).collect();
                Some((event, subs))
            }
        };
        if let Some((event, subs)) = transition {
            self.dispatch_transition(event, subs);
        }
    }

    fn recompute_from_global(&self, global: SharingPolicy) {
        let transition = {
            let mut state = lock_write(&self.0.state);
            let next_effective = global.intersect(state.configured);
            let prev_effective = state.effective;
            if next_effective == prev_effective {
                None
            } else {
                state.effective = next_effective;
                let revocation = PolicyRevocation::between(prev_effective, next_effective);
                let event = PolicyChangeEvent {
                    session_id: self.0.id,
                    previous_effective: prev_effective,
                    effective: next_effective,
                    configured: state.configured,
                    revocation,
                };
                let subs: Vec<PolicyCallback> =
                    state.subscribers.iter().map(|(_, cb)| cb.clone()).collect();
                Some((event, subs))
            }
        };
        if let Some((event, subs)) = transition {
            self.dispatch_transition(event, subs);
        }
    }

    fn dispatch_transition(&self, event: PolicyChangeEvent, subs: Vec<PolicyCallback>) {
        self.0.effective_obs.set(event.effective);
        if event.revocation.any() {
            if event.revocation.clipboard_host_to_guest {
                let _ = self.0.peer.clear_host_clipboard();
            }
            self.0.peer.abort_active_transfers(event.revocation);
        }
        self.0.peer.notify_policy_changed(event.effective);
        for cb in subs {
            cb(event);
        }
    }
}

struct SessionHubInner {
    global_policy: Arc<RwLock<SharingPolicy>>,
    global_obs: Observable<SharingPolicy>,
    sessions: RwLock<BTreeMap<SessionId, TransferSession>>,
    next_session_id: AtomicU64,
}

/// Multiplexes any number of isolated TransferSessions under one global SharingPolicy switch.
/// Calling set_enabled(false) immediately revokes and gates every registered session at once.
#[derive(Clone)]
pub struct SessionHub(Arc<SessionHubInner>);

impl Default for SessionHub {
    fn default() -> Self {
        Self::new(SharingPolicy::bidirectional())
    }
}

impl SessionHub {
    pub fn new(global_policy: SharingPolicy) -> Self {
        Self(Arc::new(SessionHubInner {
            global_policy: Arc::new(RwLock::new(global_policy)),
            global_obs: Observable::new(global_policy),
            sessions: RwLock::new(BTreeMap::new()),
            next_session_id: AtomicU64::new(0),
        }))
    }

    pub fn global_policy(&self) -> SharingPolicy {
        *lock_read(&self.0.global_policy)
    }

    pub fn global_policy_observable(&self) -> Observable<SharingPolicy> {
        self.0.global_obs.clone()
    }

    pub fn set_enabled(&self, enabled: bool) {
        let updated = {
            let mut guard = lock_write(&self.0.global_policy);
            guard.enabled = enabled;
            *guard
        };
        self.propagate_global(updated);
    }

    pub fn set_global_policy(&self, policy: SharingPolicy) {
        {
            let mut guard = lock_write(&self.0.global_policy);
            *guard = policy;
        }
        self.propagate_global(policy);
    }

    pub fn create_session(
        &self,
        name: impl Into<String>,
        peer: Arc<dyn TransferPeer>,
        policy: SharingPolicy,
    ) -> TransferSession {
        let id = SessionId(self.0.next_session_id.fetch_add(1, Ordering::AcqRel) + 1);
        let global = *lock_read(&self.0.global_policy);
        let effective = global.intersect(policy);
        let session = TransferSession(Arc::new(SessionInner {
            id,
            name: name.into(),
            peer,
            global_policy: self.0.global_policy.clone(),
            state: RwLock::new(SessionPolicyState {
                configured: policy,
                effective,
                remembered_clipboard: policy.clipboard,
                remembered_files: policy.files,
                remembered_dnd: policy.drag_and_drop,
                subscribers: Vec::new(),
                next_sub_id: 0,
            }),
            effective_obs: Observable::new(effective),
            next_epoch: AtomicU64::new(0),
        }));
        lock_write(&self.0.sessions).insert(id, session.clone());
        session.peer().notify_policy_changed(effective);
        session
    }

    pub fn remove_session(&self, id: SessionId) -> bool {
        let removed = lock_write(&self.0.sessions).remove(&id);
        if let Some(session) = removed {
            let prev = session.effective_policy();
            let revocation = PolicyRevocation::between(prev, SharingPolicy::disabled());
            if revocation.any() {
                if revocation.clipboard_host_to_guest {
                    let _ = session.peer().clear_host_clipboard();
                }
                session.peer().abort_active_transfers(revocation);
            }
            true
        } else {
            false
        }
    }

    pub fn session(&self, id: SessionId) -> Option<TransferSession> {
        lock_read(&self.0.sessions).get(&id).cloned()
    }

    pub fn session_by_name(&self, name: &str) -> Option<TransferSession> {
        lock_read(&self.0.sessions)
            .values()
            .find(|s| s.name() == name)
            .cloned()
    }

    pub fn sessions(&self) -> Vec<TransferSession> {
        lock_read(&self.0.sessions).values().cloned().collect()
    }

    pub fn set_global_clipboard_direction(&self, direction: ShareDirection) {
        let updated = {
            let mut guard = lock_write(&self.0.global_policy);
            guard.clipboard = direction;
            *guard
        };
        self.propagate_global(updated);
    }

    pub fn set_global_clipboard_enabled(&self, enabled: bool) {
        let direction = if enabled {
            ShareDirection::Bidirectional
        } else {
            ShareDirection::Disabled
        };
        self.set_global_clipboard_direction(direction);
    }

    pub fn set_session_clipboard_enabled(&self, id: SessionId, enabled: bool) -> bool {
        let Some(session) = self.session(id) else {
            return false;
        };
        session.set_clipboard_enabled(enabled);
        true
    }

    pub fn toggle_session_clipboard(&self, id: SessionId) -> Option<bool> {
        let session = self.session(id)?;
        Some(session.toggle_clipboard())
    }

    pub fn set_session_clipboard_direction(
        &self,
        id: SessionId,
        direction: ShareDirection,
    ) -> bool {
        let Some(session) = self.session(id) else {
            return false;
        };
        session.set_clipboard(direction);
        true
    }

    pub fn is_session_clipboard_enabled(&self, id: SessionId) -> Option<bool> {
        Some(self.session(id)?.clipboard_sharing_enabled())
    }

    pub fn session_clipboard_direction(&self, id: SessionId) -> Option<ShareDirection> {
        Some(self.session(id)?.clipboard_direction())
    }

    pub fn session_count(&self) -> usize {
        lock_read(&self.0.sessions).len()
    }

    pub fn any_session_allows(&self, channel: ShareChannel, direction: TransferDirection) -> bool {
        lock_read(&self.0.sessions)
            .values()
            .any(|s| s.allows(channel, direction))
    }

    fn propagate_global(&self, global: SharingPolicy) {
        self.0.global_obs.set(global);
        let sessions: Vec<TransferSession> =
            lock_read(&self.0.sessions).values().cloned().collect();
        for session in sessions {
            session.recompute_from_global(global);
        }
    }
}

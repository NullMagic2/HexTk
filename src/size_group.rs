//! Weak size-group membership and peer measurement across linked widgets.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::identity::OwnerId;
use crate::layout::{MAX_PIXEL_COUNT, RequestedSize};
use crate::signal::{HandlerId, Signal};
use crate::widget::{WeakWidgetState, WidgetChange, WidgetError, WidgetState};
use crate::widget_layout::{WidgetBaselines, WidgetLayoutAxis};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::{Rc, Weak};

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct SizeGroupId { owner: OwnerId, sequence: u64 }

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct SizeGroupWidgetId { owner: OwnerId, sequence: u64 }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum SizeGroupMode { None, #[default] Horizontal, Vertical, Both }
impl SizeGroupMode {
    pub const fn includes(self, axis: WidgetLayoutAxis) -> bool {
        matches!((self, axis), (Self::Both, _) | (Self::Horizontal, WidgetLayoutAxis::Horizontal) | (Self::Vertical, WidgetLayoutAxis::Vertical))
    }
}

crate::define_property_enum! {
    pub enum SizeGroupProperty { Mode => "mode", IgnoreHidden => "ignore-hidden" }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SizeGroupProperties { pub mode: SizeGroupMode, pub ignore_hidden: bool }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SizeGroupChangeKind { Mode, IgnoreHidden, MemberAdded(SizeGroupWidgetId), MemberRemoved(SizeGroupWidgetId), Removed }

struct WidgetRecord { widget: WeakWidgetState, observer: HandlerId, groups: Vec<SizeGroupId> }
struct GroupRecord {
    lifetime: Weak<GroupLifetime>,
    mode: SizeGroupMode,
    ignore_hidden: bool,
    members: Vec<SizeGroupWidgetId>,
    changed: Signal<SizeGroupChangeKind>,
}
struct RegistryState {
    owner: OwnerId,
    next_group: u64,
    next_widget: u64,
    groups: BTreeMap<SizeGroupId, GroupRecord>,
    widgets: BTreeMap<SizeGroupWidgetId, WidgetRecord>,
}

#[doc(hidden)]
pub struct RegistryInner { state: RefCell<RegistryState>, revision: Cell<u64> }
impl RegistryInner {
    fn state_mut(&self) -> std::cell::RefMut<'_, RegistryState> {
        self.revision.set(self.revision.get().wrapping_add(1));
        self.state.borrow_mut()
    }
}
impl Drop for RegistryInner {
    fn drop(&mut self) {
        for r in self.state.get_mut().widgets.values() {
            if let Some(w) = r.widget.upgrade() { w.disconnect_changed(r.observer); }
        }
    }
}

impl RegistryState {
    fn group(&self, id: SizeGroupId) -> Result<&GroupRecord, ToolkitError> {
        self.groups.get(&id).ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "size group: unknown group"))
    }
    fn group_mut(&mut self, id: SizeGroupId) -> Result<&mut GroupRecord, ToolkitError> {
        self.groups.get_mut(&id).ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "size group: unknown group"))
    }
    fn widget(&self, id: SizeGroupWidgetId) -> Result<&WidgetRecord, ToolkitError> {
        self.widgets.get(&id).ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::NotFound, "size group: unknown widget"))
    }
    fn find_widget(&self, w: &WidgetState) -> Option<SizeGroupWidgetId> {
        self.widgets.iter().find_map(|(id, r)| r.widget.upgrade().filter(|c| c.shares_state_with(w)).map(|_| *id))
    }
    fn unlink_group(&mut self, id: SizeGroupId, members: &[SizeGroupWidgetId]) {
        for m in members { if let Some(w) = self.widgets.get_mut(m) { w.groups.retain(|g| *g != id); } }
    }
}

#[derive(Clone)]
pub(crate) struct SizeGroupRegistry { inner: Rc<RegistryInner> }
crate::impl_rc_handle!(SizeGroupRegistry => RegistryInner, inner);
pub(crate) type WeakSizeGroupRegistry = crate::handle::WeakHandle<SizeGroupRegistry>;
impl Default for SizeGroupRegistry { fn default() -> Self { Self::new() } }

fn queue_resize(widgets: Vec<WidgetState>) -> Result<(), ToolkitError> {
    for w in widgets { w.queue_resize()?; }
    Ok(())
}

impl SizeGroupRegistry {
    pub fn new() -> Self {
        Self {
            inner: Rc::new(RegistryInner {
                state: RefCell::new(RegistryState { owner: OwnerId::new(), next_group: 0, next_widget: 0, groups: BTreeMap::new(), widgets: BTreeMap::new() }),
                revision: Cell::new(0),
            }),
        }
    }
    pub(crate) fn shares_registry_with(&self, other: &Self) -> bool { Rc::ptr_eq(&self.inner, &other.inner) }
    pub(crate) fn has_widget_memberships(&self, id: SizeGroupWidgetId) -> Result<bool, ToolkitError> { Ok(!self.inner.state.borrow().widget(id)?.groups.is_empty()) }
    pub fn downgrade(&self) -> WeakSizeGroupRegistry { crate::handle::RcHandle::downgrade(self) }
    pub fn create_group(&self, mode: SizeGroupMode) -> Result<SizeGroup, ToolkitError> {
        self.create_group_with_properties(SizeGroupProperties { mode, ignore_hidden: false })
    }
    pub fn create_group_with_properties(&self, p: SizeGroupProperties) -> Result<SizeGroup, ToolkitError> {
        let mut s = self.inner.state_mut();
        s.next_group += 1;
        let id = SizeGroupId { owner: s.owner, sequence: s.next_group };
        let lifetime = Rc::new(GroupLifetime { registry: self.clone(), id });
        s.groups.insert(id, GroupRecord { lifetime: Rc::downgrade(&lifetime), mode: p.mode, ignore_hidden: p.ignore_hidden, members: Vec::new(), changed: Signal::new() });
        Ok(SizeGroup { registry: self.clone(), id, lifetime })
    }

    pub fn register_widget(&self, widget: &WidgetState) -> Result<SizeGroupWidgetId, ToolkitError> {
        if widget.is_destroyed() { return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::Destroyed, "size group: destroyed widget")); }
        if let Some(id) = self.inner.state.borrow().find_widget(widget) {
            widget.bind_size_group_registry(self, id)?;
            return Ok(id);
        }
        let id = { let s = self.inner.state.borrow(); SizeGroupWidgetId { owner: s.owner, sequence: s.next_widget + 1 } };
        widget.bind_size_group_registry(self, id)?;
        let weak = self.downgrade();
        let observer = match widget.connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(reg)) = (c, weak.upgrade()) { let _ = reg.forget_widget(id); }
        }) {
            Ok(o) => o,
            Err(e) => { widget.release_size_group_registry(id); return Err(e.into()); }
        };
        let mut s = self.inner.state_mut();
        s.next_widget = id.sequence;
        s.widgets.insert(id, WidgetRecord { widget: widget.downgrade(), observer, groups: Vec::new() });
        Ok(id)
    }

    pub fn widget(&self, id: SizeGroupWidgetId) -> Result<WidgetState, ToolkitError> {
        self.inner.state.borrow().widget(id)?.widget.upgrade().filter(|w| !w.is_destroyed())
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Layout, ErrorKind::Destroyed, "size group: destroyed widget"))
    }
    fn live_widgets(&self, ids: &[SizeGroupWidgetId]) -> Vec<WidgetState> { ids.iter().filter_map(|id| self.widget(*id).ok()).collect() }
    fn retire_group(&self, id: SizeGroupId) {
        let removed = {
            let mut s = self.inner.state_mut();
            let Some(r) = s.groups.remove(&id) else { return; };
            s.unlink_group(id, &r.members);
            r
        };
        drop(removed);
    }

    fn forget_widget(&self, id: SizeGroupWidgetId) -> Result<(), ToolkitError> {
        let (removed, retained, pending, resize) = {
            let mut s = self.inner.state_mut();
            let Some(removed) = s.widgets.remove(&id) else { return Ok(()); };
            let (mut ret, mut pend, mut rsz) = (Vec::new(), Vec::new(), Vec::new());
            for gid in &removed.groups {
                if let Some(g) = s.groups.get_mut(gid) {
                    ret.extend(g.lifetime.upgrade());
                    g.members.retain(|m| *m != id);
                    rsz.extend(g.members.iter().copied());
                    pend.push(g.changed.clone());
                }
            }
            (removed, ret, pend, rsz)
        };
        let widget = removed.widget.upgrade();
        if let Some(w) = &widget { w.release_size_group_registry(id); w.disconnect_changed(removed.observer); }
        let mut members = self.live_widgets(&resize);
        members.extend(widget.filter(|w| !w.is_destroyed()));
        let res = queue_resize(members);
        for sig in pending { sig.emit(&SizeGroupChangeKind::MemberRemoved(id)); }
        drop(retained);
        res
    }
}

struct GroupLifetime { registry: SizeGroupRegistry, id: SizeGroupId }
impl Drop for GroupLifetime { fn drop(&mut self) { self.registry.retire_group(self.id); } }

#[derive(Clone)]
pub struct SizeGroup { registry: SizeGroupRegistry, id: SizeGroupId, lifetime: Rc<GroupLifetime> }

#[derive(Clone)]
pub struct WeakSizeGroup { lifetime: Weak<GroupLifetime> }
impl WeakSizeGroup {
    pub fn upgrade(&self) -> Option<SizeGroup> {
        let lt = self.lifetime.upgrade()?;
        let (reg, id) = (lt.registry.clone(), lt.id);
        let cur = reg.inner.state.borrow().groups.get(&id).is_some_and(|r| Weak::ptr_eq(&r.lifetime, &self.lifetime));
        cur.then_some(SizeGroup { registry: reg, id, lifetime: lt })
    }
}

pub(crate) struct SizeGroupWidgetOwner { registry: WeakSizeGroupRegistry, id: SizeGroupWidgetId, groups: Vec<SizeGroup> }
impl SizeGroupWidgetOwner {
    pub fn new(reg: &SizeGroupRegistry, id: SizeGroupWidgetId) -> Self { Self { registry: reg.downgrade(), id, groups: Vec::new() } }
    pub(crate) fn retain(&mut self, g: &SizeGroup) -> Result<(), WidgetError> {
        if !self.groups.iter().any(|k| k.id == g.id) { self.groups.push(g.clone()); }
        Ok(())
    }
    pub(crate) fn release(&mut self, id: SizeGroupId) -> Option<SizeGroup> {
        self.groups.iter().position(|k| k.id == id).map(|i| self.groups.remove(i))
    }
}
impl Drop for SizeGroupWidgetOwner {
    fn drop(&mut self) { if let Some(reg) = self.registry.upgrade() { let _ = reg.forget_widget(self.id); } }
}

impl SizeGroup {
    pub const fn id(&self) -> SizeGroupId { self.id }
    pub fn downgrade(&self) -> WeakSizeGroup { WeakSizeGroup { lifetime: Rc::downgrade(&self.lifetime) } }
    fn read<T>(&self, f: impl FnOnce(&GroupRecord) -> T) -> Result<T, ToolkitError> { Ok(f(self.registry.inner.state.borrow().group(self.id)?)) }
    pub fn mode(&self) -> Result<SizeGroupMode, ToolkitError> { self.read(|g| g.mode) }
    pub fn ignore_hidden(&self) -> Result<bool, ToolkitError> { self.read(|g| g.ignore_hidden) }
    pub fn members(&self) -> Result<Vec<SizeGroupWidgetId>, ToolkitError> { self.read(|g| g.members.clone()) }
    pub fn get_widgets(&self) -> Result<Vec<WidgetState>, ToolkitError> { Ok(self.registry.live_widgets(&self.members()?)) }
    fn queue_members(&self) -> Result<(), ToolkitError> { queue_resize(self.registry.live_widgets(&self.members()?)) }

    pub fn set_mode(&self, mode: SizeGroupMode) -> Result<(), ToolkitError> {
        let prev = self.mode()?;
        if prev == mode { return Ok(()); }
        if prev != SizeGroupMode::None { self.queue_members()?; }
        self.registry.inner.state_mut().group_mut(self.id)?.mode = mode;
        if mode != SizeGroupMode::None { self.queue_members()?; }
        self.read(|g| g.changed.clone())?.emit(&SizeGroupChangeKind::Mode);
        Ok(())
    }
    pub fn set_ignore_hidden(&self, ignore: bool) -> Result<(), ToolkitError> {
        if self.ignore_hidden()? == ignore { return Ok(()); }
        self.registry.inner.state_mut().group_mut(self.id)?.ignore_hidden = ignore;
        self.read(|g| g.changed.clone())?.emit(&SizeGroupChangeKind::IgnoreHidden);
        Ok(())
    }

    pub fn add_widget(&self, widget: &WidgetState) -> Result<SizeGroupWidgetId, ToolkitError> {
        if widget.is_destroyed() { return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::Destroyed, "size group: destroyed widget")); }
        let existing = {
            let s = self.registry.inner.state.borrow();
            let g = s.group(self.id)?;
            s.find_widget(widget).filter(|id| g.members.contains(id))
        };
        if let Some(id) = existing { self.queue_members()?; return Ok(id); }
        let id = self.registry.register_widget(widget)?;
        widget.retain_size_group_membership(self)?;
        let changed = {
            let mut s = self.registry.inner.state_mut();
            if let Some(r) = s.widgets.get_mut(&id) { r.groups.insert(0, self.id); }
            let g = s.group_mut(self.id)?;
            g.members.insert(0, id);
            g.changed.clone()
        };
        self.queue_members()?;
        changed.emit(&SizeGroupChangeKind::MemberAdded(id));
        Ok(id)
    }

    pub fn remove_widget(&self, id: SizeGroupWidgetId) -> Result<(), ToolkitError> {
        let changed = {
            let mut s = self.registry.inner.state_mut();
            s.widget(id)?;
            if !s.group(self.id)?.members.contains(&id) {
                return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidArgument, "size group: not member"));
            }
            if let Some(r) = s.widgets.get_mut(&id) { r.groups.retain(|g| *g != self.id); }
            let g = s.group_mut(self.id)?;
            g.members.retain(|m| *m != id);
            g.changed.clone()
        };
        let removed = self.registry.widget(id).ok();
        if let Some(w) = &removed { w.release_size_group_membership(self.id); }
        let mut members = self.registry.live_widgets(&self.members()?);
        members.extend(removed);
        queue_resize(members)?;
        changed.emit(&SizeGroupChangeKind::MemberRemoved(id));
        Ok(())
    }
    pub fn connect_changed(&self, cb: impl Fn(&SizeGroupChangeKind) + 'static) -> Result<HandlerId, ToolkitError> { Ok(self.read(|g| g.changed.clone())?.connect(cb)) }
    pub fn disconnect_changed(&self, h: HandlerId) -> bool { self.read(|g| g.changed.clone()).is_ok_and(|s| s.disconnect(h)) }
}

#[derive(Clone)]
pub(crate) struct SizeGroupPeer { pub id: SizeGroupWidgetId, pub widget: WeakWidgetState }

#[derive(Clone)]
pub(crate) struct SizeGroupPeers { pub grouped: bool, pub peers: Vec<SizeGroupPeer> }

#[derive(Clone)]
pub(crate) struct SizeGroupMeasureQuery {
    pub peer: SizeGroupPeer,
    pub axis: WidgetLayoutAxis,
    pub for_size: Option<u32>,
    pub include_baselines: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct SizeGroupRequest { pub size: RequestedSize, pub baselines: Option<WidgetBaselines> }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SizeGroupMeasurement {
    pub origin: SizeGroupWidgetId,
    pub axis: WidgetLayoutAxis,
    pub size: RequestedSize,
    pub baselines: Option<WidgetBaselines>,
    pub peers: Vec<SizeGroupWidgetId>,
}

fn effectively_visible(widget: &WidgetState) -> bool {
    let mut cur = Some(widget.clone());
    while let Some(w) = cur {
        if !w.is_visible() || w.is_destroyed() { return false; }
        cur = w.container_parent();
    }
    true
}

impl SizeGroupRegistry {
    fn collect_peers(&self, origin: SizeGroupWidgetId, axis: Option<WidgetLayoutAxis>) -> Result<SizeGroupPeers, ToolkitError> {
        let s = self.inner.state.borrow();
        let grouped = !s.widget(origin)?.groups.is_empty();
        let (mut vw, mut vg, mut peers) = (BTreeSet::new(), BTreeSet::new(), Vec::new());
        let mut stack = vec![Ok(origin)];
        while let Some(step) = stack.pop() {
            match step {
                Ok(id) => {
                    if !vw.insert(id) { continue; }
                    let Some(r) = s.widgets.get(&id) else { continue; };
                    let Some(w) = r.widget.upgrade() else { continue; };
                    if axis.is_some() && w.is_destroyed() { continue; }
                    let vis = effectively_visible(&w);
                    peers.push(SizeGroupPeer { id, widget: r.widget.clone() });
                    for &g in r.groups.iter().rev() { stack.push(Err((g, !vis))); }
                }
                Err((id, hidden)) => {
                    if vg.contains(&id) { continue; }
                    let Some(g) = s.groups.get(&id) else { continue; };
                    if (g.ignore_hidden && hidden) || axis.is_some_and(|a| !g.mode.includes(a)) { continue; }
                    vg.insert(id);
                    for &w in g.members.iter().rev() { stack.push(Ok(w)); }
                }
            }
        }
        Ok(SizeGroupPeers { grouped, peers })
    }

    pub(crate) fn resize_peers(&self, origin: SizeGroupWidgetId) -> Result<Vec<WeakWidgetState>, ToolkitError> {
        Ok(self.collect_peers(origin, None)?.peers.into_iter().map(|p| p.widget).collect())
    }
    pub fn peers(&self, origin: SizeGroupWidgetId, axis: WidgetLayoutAxis) -> Result<SizeGroupPeers, ToolkitError> {
        self.collect_peers(origin, Some(axis))
    }

    pub fn measure(
        &self, origin: SizeGroupWidgetId, axis: WidgetLayoutAxis, for_size: Option<u32>,
        provider: &mut impl FnMut(&SizeGroupMeasureQuery) -> Result<SizeGroupRequest, ToolkitError>,
    ) -> Result<SizeGroupMeasurement, ToolkitError> {
        if for_size.is_some_and(|s| s > MAX_PIXEL_COUNT) {
            return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidArgument, "size group: invalid constraint"));
        }
        let ow = self.widget(origin)?;
        if !ow.is_visible() && !ow.is_toplevel() {
            return Ok(SizeGroupMeasurement { origin, axis, size: RequestedSize::new(0, 0)?, baselines: None, peers: Vec::new() });
        }
        let cap = self.peers(origin, axis)?;
        let incl_b = !cap.grouped && axis == WidgetLayoutAxis::Vertical;
        let (mut min, mut nat, mut baselines, mut queried) = (0, 0, None, Vec::new());
        for peer in cap.peers {
            let id = peer.id;
            let req = provider(&SizeGroupMeasureQuery { peer, axis, for_size, include_baselines: incl_b })?;
            if incl_b {
                if let Some(p) = req.baselines {
                    if p.minimum < 0 || p.natural < 0 || p.minimum as u32 >= req.size.minimum() || p.natural as u32 >= req.size.natural() {
                        return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidArgument, "size group: invalid baseline"));
                    }
                    baselines = Some(p);
                }
            }
            min = min.max(req.size.minimum());
            nat = nat.max(req.size.natural());
            queried.push(id);
        }
        Ok(SizeGroupMeasurement { origin, axis, size: RequestedSize::new(min, nat)?, baselines, peers: queried })
    }
}

//! Manual X11 Composite redirection, Damage resources and notifications.

use super::*;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak};

pub(super) const DAMAGE_OFFERED_VERSION: (u32, u32) = (1, 1);

fn unsup(msg: &str) -> X11Error { ToolkitError::message(ErrorDomain::Native, ErrorKind::Unsupported, format!("x11: unsupported: {msg}")) }
fn invalid(msg: &str) -> X11Error { ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("x11: invalid: {msg}")) }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct X11CompositeState { pub enabled: bool, pub damage: Option<u32> }

#[derive(Debug, Default)]
struct CompositeShared { state: Mutex<X11CompositeState>, pending: AtomicUsize }

#[derive(Clone, Debug)]
pub(crate) struct X11CompositeStatus { window: X11Window, shared: Arc<CompositeShared> }
impl X11CompositeStatus {
    pub(crate) fn new(window: X11Window) -> Self { Self { window, shared: Arc::default() } }
    pub fn snapshot(&self) -> X11CompositeState { *self.shared.state.lock().unwrap_or_else(|p| p.into_inner()) }
    fn set(&self, state: X11CompositeState) { *self.shared.state.lock().unwrap_or_else(|p| p.into_inner()) = state; }
    pub fn has_pending(&self) -> bool { self.shared.pending.load(Ordering::Acquire) != 0 }
    pub(crate) fn command(&self, enabled: bool) -> X11CompositeCommand {
        self.shared.pending.fetch_add(1, Ordering::AcqRel);
        X11CompositeCommand(Arc::new(CompositeCommandInner { status: self.clone(), enabled }))
    }
}

#[derive(Clone, Debug)]
pub struct X11CompositeCommand(Arc<CompositeCommandInner>);
#[derive(Debug)]
struct CompositeCommandInner { status: X11CompositeStatus, enabled: bool }
impl Drop for CompositeCommandInner {
    fn drop(&mut self) { self.status.shared.pending.fetch_sub(1, Ordering::AcqRel); }
}
impl X11CompositeCommand {
    pub(super) fn status(&self) -> &X11CompositeStatus { &self.0.status }
    pub(super) fn enabled(&self) -> bool { self.0.enabled }
}

#[derive(Clone)]
pub(super) struct CompositeRecord {
    window: X11Window, shared: Weak<CompositeShared>,
    composite: u8, damage_opcode: u8, damage_error: u8, fixes: u8, event: u8,
    redirected: bool, damage: Option<u32>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11CompositeDamage {
    pub drawable: u32, pub damage: u32, pub time_ms: u32,
    pub area: X11WindowGeometry, pub geometry: X11WindowGeometry, pub more: bool,
}

impl X11Connection {
    pub(super) fn configure_composite(&mut self, status: &X11CompositeStatus, enabled: bool) -> Result<(), X11Error> {
        self.check_window(status.window)?;
        if status.snapshot().enabled == enabled { return Ok(()); }
        self.apply_composite(status, enabled)
    }

    fn new_composite_record(&mut self, status: &X11CompositeStatus) -> Result<CompositeRecord, X11Error> {
        let composite = self.native_extension_version(X11NativeExtension::Composite)?
            .filter(|v| (v.major, v.minor) >= X11_COMPOSITE_REQUIRED_VERSION).ok_or_else(|| unsup("Composite0.4"))?;
        let damage = self.native_extension_version(X11NativeExtension::Damage)?.filter(|v| v.major >= 1).ok_or_else(|| unsup("Damage1.0"))?;
        let fixes = self.native_extension_version(X11NativeExtension::XFixes)?.filter(|v| v.major >= 1).ok_or_else(|| unsup("XFixes1.0"))?;
        let X11DesktopResult::Extension { present: true, first_event, first_error, .. } =
            self.desktop_operation(X11DesktopOperation::Extension { name: X11AtomName::new(b"DAMAGE".to_vec())? })?
        else { return Err(unsup("Damage event advertisement")); };
        if !(64..=EVENT_TYPE_MASK).contains(&first_event) || first_error == 0 { return Err(invalid("Damage event base")); }
        Ok(CompositeRecord {
            window: status.window, shared: Arc::downgrade(&status.shared), composite: composite.opcode,
            damage_opcode: damage.opcode, damage_error: first_error, fixes: fixes.opcode, event: first_event, redirected: false, damage: None,
        })
    }

    fn apply_composite(&mut self, status: &X11CompositeStatus, enabled: bool) -> Result<(), X11Error> {
        let (window, owner) = (status.window, Arc::downgrade(&status.shared));
        if self.composites.get(&window.id).is_some_and(|r| !r.shared.ptr_eq(&owner)) { return Err(invalid("composite status owner")); }
        let mut rec = match self.composites.remove(&window.id) {
            Some(r) => r,
            None if !enabled => { status.set(X11CompositeState::default()); return Ok(()); }
            None => self.new_composite_record(status)?,
        };
        let result = self.write_composite(&mut rec, enabled);
        status.set(X11CompositeState { enabled: rec.redirected, damage: rec.damage });
        if rec.redirected || rec.damage.is_some() { self.composites.insert(window.id, rec); }
        result
    }

    fn write_composite(&mut self, rec: &mut CompositeRecord, enabled: bool) -> Result<(), X11Error> {
        let win = rec.window;
        let mut redirect = None;
        if rec.redirected != enabled {
            let mut b = request(rec.composite, if enabled { 1 } else { 3 }, 12);
            put_u32(&mut b, win.id); b.extend_from_slice(&[1, 0, 0, 0]);
            redirect = Some(self.send(&b)?);
            rec.redirected = enabled;
        }
        let prev_dmg = rec.damage;
        let mut dmg_req = None;
        if enabled && rec.damage.is_none() {
            let id = self.allocate_resource()?;
            let mut b = request(rec.damage_opcode, 1, 16);
            put_u32(&mut b, id); put_u32(&mut b, win.id); b.extend_from_slice(&[2, 0, 0, 0]);
            dmg_req = Some(self.send(&b)?);
            rec.damage = Some(id);
        } else if let Some(id) = rec.damage.filter(|_| !enabled) {
            let mut b = request(rec.damage_opcode, 2, 8);
            put_u32(&mut b, id);
            dmg_req = Some(self.send(&b)?);
            rec.damage = None;
        }
        self.composites.insert(win.id, rec.clone());
        let barrier = self.synchronize();
        self.composites.remove(&win.id);
        let barrier = barrier?;
        let failed = |req: Option<X11Request>| {
            let r = req?;
            barrier.errors.iter().copied().find(|e| e.sequence == r.sequence as u16 && e.major_opcode == r.opcode)
        };
        let mut rejection = None;
        if let Some(e) = failed(redirect) {
            if !(!enabled && e.code == 3 && e.bad_value == win.id) { rec.redirected = !enabled; rejection = Some(e); }
        }
        if let Some(e) = failed(dmg_req) {
            if !(!enabled && e.code == rec.damage_error && prev_dmg == Some(e.bad_value)) { rec.damage = prev_dmg; rejection.get_or_insert(e); }
        }
        rejection.map_or(Ok(()), |e| Err(crate::x11::x11_server_request_error(e)))
    }

    pub(crate) fn drain_abandoned_composites(&mut self) -> Result<(), X11Error> {
        let abandoned: Vec<u32> = self.composites.iter().filter(|(_, r)| r.shared.strong_count() == 0).map(|(w, _)| *w).collect();
        for w in abandoned {
            let Some(mut rec) = self.composites.remove(&w) else { continue; };
            let status = X11CompositeStatus::new(rec.window);
            rec.shared = Arc::downgrade(&status.shared);
            if !self.windows.contains(&w) { rec.redirected = false; }
            self.composites.insert(w, rec);
            if let Err(e) = self.apply_composite(&status, false) { return self.close_with(e); }
        }
        Ok(())
    }

    pub(super) fn classify_composite_damage(&mut self, event: &mut X11Event) -> Result<(), X11Error> {
        if event.synthetic { return Ok(()); }
        let X11EventKind::Opaque { event_type, bytes } = &event.kind else { return Ok(()); };
        let mut f = Cursor::new(bytes); f.skip(WORD_BYTES)?;
        let (drawable, damage) = (f.u32()?, f.u32()?);
        let Some(rec) = self.composites.get(&drawable).filter(|r| r.event == *event_type && r.damage == Some(damage) && r.shared.strong_count() != 0) else {
            return Ok(());
        };
        let (dmg_op, fixes, time_ms) = (rec.damage_opcode, rec.fixes, f.u32()?);
        let mut geom = || -> Result<X11WindowGeometry, X11Error> { Ok(X11WindowGeometry { x: f.i16()?, y: f.i16()?, width: f.u16()?, height: f.u16()? }) };
        let (area, geometry) = (geom()?, geom()?);
        if bytes[1] & !0x80 != 2 { return Err(invalid("Damage report level")); }
        let region = self.allocate_resource()?;
        let mut create = request(fixes, 5, 16);
        put_u32(&mut create, region); create.extend_from_slice(&bytes[16..16 + NATIVE_SHAPE_RECTANGLE_BYTES]);
        let mut sub = request(dmg_op, 3, 16);
        for v in [damage, region, 0] { put_u32(&mut sub, v); }
        let mut destroy = request(fixes, 10, 8);
        put_u32(&mut destroy, region);
        let more = bytes[1] & 0x80 != 0;
        for b in [create, sub, destroy] { self.send(&b)?; }
        event.kind = X11EventKind::Damage(X11CompositeDamage { drawable, damage, time_ms, area, geometry, more });
        Ok(())
    }
}

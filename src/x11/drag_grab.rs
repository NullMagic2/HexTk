//! Core/XI2 managed X11 drag grabs and lease retirement.

use super::input::{InputGrabContext, X11InputDetails, X11InputGrabEvents, X11InputGrabRequest};
use super::{
    OwnerId, X11Connection, X11CoreGrabObservation, X11CoreGrabStatus, X11DesktopOperation,
    X11DesktopResult, X11Error, X11FocusTime, X11PeerWindow, X11Request, X11Window, put_u16, put_u32,
    request,
};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use std::sync::Arc;

pub const MAX_X11_DRAG_KEYS: usize = 21;
pub(super) const CORE_DRAG_POINTER_EVENTS: u16 = (1 << 3) | (1 << 6);
const X11_DRAG_INPUT_EVENTS: X11InputGrabEvents = X11InputGrabEvents::BUTTON_RELEASE.union(X11InputGrabEvents::MOTION);

fn invalid(msg: &str) -> X11Error { ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("x11: invalid: {msg}")) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11DragKey { pub keycode: u8, pub modifiers: u16 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11DragGrabLease { owner: OwnerId, id: OwnerId }

pub(super) struct DragGrabRecord {
    lease: X11DragGrabLease,
    window: X11Window,
    pointer_input: Option<(Arc<X11InputDetails>, InputGrabContext)>,
    pointer_owned: bool,
    keyboard_owned: bool,
    root: X11PeerWindow,
    keys: Vec<X11DragKey>,
}

#[derive(Debug)]
pub struct X11DragGrabReport {
    pub lease: Option<X11DragGrabLease>,
    pub pointer: Option<X11CoreGrabObservation>,
    pub keyboard: Option<X11CoreGrabObservation>,
}
impl X11DragGrabReport { pub fn accepted(&self) -> bool { self.lease.is_some() } }

impl X11Connection {
    pub(super) fn drag_pointer_window(&self, lease: X11DragGrabLease) -> Option<X11Window> {
        self.drag_grab.as_ref().filter(|r| r.lease == lease && r.pointer_owned).map(|r| r.window)
    }

    pub fn acquire_drag_grab(
        &mut self, window: X11Window, root: X11PeerWindow, keys: Vec<X11DragKey>, pointer_input: Option<Arc<X11InputDetails>>,
    ) -> Result<X11DragGrabReport, X11Error> {
        self.check_window(window)?;
        self.check_peer(root)?;
        if self.drag_grab.is_some() { return Err(invalid("managed drag lease already active")); }
        if !self.setup.screens.iter().any(|s| s.root == root.id()) || keys.iter().enumerate().any(|(i, k)| {
            k.keycode < self.setup.minimum_keycode || k.keycode > self.setup.maximum_keycode || k.modifiers & !0xff != 0 || keys[..i].contains(k)
        }) {
            return Err(invalid("managed drag passive-key interests"));
        }
        if self.query_window_geometry(self.peer_window(window.id())?)?.root != root {
            return Err(invalid("managed drag root differs from window root"));
        }
        self.trap_request_budget(self.sequence + 6 + keys.len() as u64 * 2)?;
        let lease = X11DragGrabLease { owner: self.owner, id: OwnerId::new() };
        self.drag_grab = Some(DragGrabRecord {
            lease, window, pointer_input: None, pointer_owned: false, keyboard_owned: false, root, keys: Vec::with_capacity(keys.len()),
        });
        let mut report = X11DragGrabReport { lease: Some(lease), pointer: None, keyboard: None };
        match self.acquire_drag_channels(window, root, keys, pointer_input, &mut report) {
            Ok(true) => Ok(report),
            Ok(false) => { self.retire_drag_grab(lease)?; report.lease = None; Ok(report) }
            Err(e) => { self.drag_grab = None; self.close_with(e) }
        }
    }

    fn acquire_drag_channels(
        &mut self, window: X11Window, root: X11PeerWindow, keys: Vec<X11DragKey>,
        pointer_input: Option<Arc<X11InputDetails>>, report: &mut X11DragGrabReport,
    ) -> Result<bool, X11Error> {
        let time = X11FocusTime::current_time();
        let pointer = match pointer_input {
            Some(expected) => {
                let ctx = self.prepare_input_grab(&X11InputGrabRequest {
                    expected: expected.clone(), window, owner_events: false, events: X11_DRAG_INPUT_EVENTS, time,
                })?;
                let obs = self.native_input_grab(&ctx, 0)?;
                self.drag_record().pointer_input = Some((expected, ctx));
                X11CoreGrabObservation { window, pointer: true, status: obs.status, request: obs.request }
            }
            None => self.native_core_grab(window, false, Some((CORE_DRAG_POINTER_EVENTS, None)), time)?,
        };
        report.pointer = Some(pointer);
        if pointer.status != X11CoreGrabStatus::Success { return Ok(false); }
        self.drag_record().pointer_owned = true;
        let kbd = self.native_core_grab(window, false, None, time)?;
        report.keyboard = Some(kbd);
        if kbd.status != X11CoreGrabStatus::Success { return Ok(false); }
        self.drag_record().keyboard_owned = true;
        for key in keys {
            self.drag_passive_key(root, key, true)?;
            self.drag_record().keys.push(key);
        }
        self.synchronize()?;
        Ok(true)
    }

    fn drag_record(&mut self) -> &mut DragGrabRecord { self.drag_grab.as_mut().expect("admitted drag lease") }

    pub fn retire_drag_grab(&mut self, lease: X11DragGrabLease) -> Result<bool, X11Error> {
        if lease.owner != self.owner { return Err(invalid("foreign drag lease")); }
        if self.drag_grab.as_ref().is_none_or(|r| r.lease != lease) { return Ok(false); }
        let rec = self.drag_grab.take().expect("matching lease");
        let res = (|| {
            self.trap_request_budget(self.sequence + rec.keys.len() as u64 + 3)?;
            for &k in &rec.keys { self.drag_passive_key(rec.root, k, false)?; }
            let ptr_owned = match (&rec.pointer_input, rec.pointer_owned) {
                (Some((exp, _)), true) => { self.ungrab_current_input_device(exp.clone(), X11FocusTime::current_time())?; false }
                (_, owned) => owned,
            };
            for (owned, op) in [
                (rec.keyboard_owned, X11DesktopOperation::UngrabKeyboard { time: 0 }),
                (ptr_owned, X11DesktopOperation::UngrabPointer { time: 0 }),
            ] {
                if owned && !matches!(self.desktop_operation(op)?, X11DesktopResult::Sent(_)) {
                    return Err(invalid("drag ungrab result"));
                }
            }
            self.synchronize().map(drop)
        })();
        match res { Ok(()) => Ok(true), Err(e) => self.close_with(e) }
    }

    pub(super) fn drag_pointer_input(&self, lease: X11DragGrabLease) -> Option<InputGrabContext> {
        self.drag_grab.as_ref().filter(|r| r.lease == lease && r.pointer_owned).and_then(|r| r.pointer_input.as_ref().map(|(_, c)| *c))
    }
    pub(super) fn restore_drag_pointer(&mut self, lease: X11DragGrabLease) {
        if let Some(r) = self.drag_grab.as_mut().filter(|r| r.lease == lease) { r.pointer_owned = true; }
    }
    pub fn supersede_drag_lease(&mut self) { self.drag_grab = None; }
    pub(super) fn supersede_drag_grab(&mut self, pointer: bool) {
        if let Some(r) = self.drag_grab.as_mut() { if pointer { r.pointer_owned = false; } else { r.keyboard_owned = false; } }
    }

    fn drag_passive_key(&mut self, root: X11PeerWindow, key: X11DragKey, acquire: bool) -> Result<X11Request, X11Error> {
        let mut b = if acquire { request(33, 0, 16) } else { request(34, key.keycode, 12) };
        put_u32(&mut b, root.id()); put_u16(&mut b, key.modifiers);
        if acquire { b.extend([key.keycode, 1, 1, 0, 0, 0]); } else { put_u16(&mut b, 0); }
        self.send(&b)
    }
}

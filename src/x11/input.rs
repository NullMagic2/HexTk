//! Native XI2 discovery, classes, properties, grabs and pointer operations.

use super::{Cursor, WORD_BYTES, X11Connection, X11Error, X11Request, padding, put_u16, put_u32, request};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::identity::OwnerId;
use std::sync::Arc;

const INPUT_EXTENSION: &[u8] = b"XInputExtension";
const INPUT_QUERY_POINTER: u8 = 40;
const INPUT_WARP_POINTER: u8 = 41;
const INPUT_GET_CLIENT_POINTER: u8 = 45;
const INPUT_SELECT_EVENTS: u8 = 46;
const INPUT_QUERY_VERSION: u8 = 47;
const INPUT_QUERY_DEVICE: u8 = 48;
const INPUT_GRAB_DEVICE: u8 = 51;
const INPUT_UNGRAB_DEVICE: u8 = 52;
const INPUT_GET_PROPERTY: u8 = 59;
const INPUT_OFFERED_VERSION: (u16, u16) = (2, 2);
const INPUT_INTEGER_ATOM: u32 = 19;
const INPUT_ATOM_ATOM: u32 = 4;
const INPUT_GRAB_EVENTS: u32 = 0x01ff_fffe;
const INPUT_TOUCH_EVENTS: u32 = 0x01fc_0000;
pub(crate) const X11_INPUT_TAPPING_PROPERTY: &str = "libinput Tapping Enabled";
pub(crate) const X11_INPUT_PRODUCT_PROPERTY: &str = "Device Product ID";
pub(crate) const X11_INPUT_TOOL_SERIALS_PROPERTY: &str = "Wacom Serial IDs";
pub(crate) const X11_INPUT_TOOL_TYPE_PROPERTY: &str = "Wacom Tool Type";

fn invalid(msg: &str) -> X11Error { ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("x11: invalid: {msg}")) }
fn unsup(msg: &str) -> X11Error { ToolkitError::message(ErrorDomain::Native, ErrorKind::Unsupported, format!("x11: unsupported: {msg}")) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11InputDeviceId { owner: OwnerId, value: u16 }
impl X11InputDeviceId { pub fn value(self) -> u16 { self.value } }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11InputGrabEvents(u32);
impl X11InputGrabEvents {
    pub(crate) const KEY_PRESS: Self = Self(1 << 2);
    pub(crate) const KEY_RELEASE: Self = Self(1 << 3);
    pub const BUTTON_PRESS: Self = Self(1 << 4);
    pub const BUTTON_RELEASE: Self = Self(1 << 5);
    pub const MOTION: Self = Self(1 << 6);
    pub const ENTER: Self = Self(1 << 7);
    pub(crate) const LEAVE: Self = Self(1 << 8);
    pub(crate) const FOCUS_IN: Self = Self(1 << 9);
    pub(crate) const FOCUS_OUT: Self = Self(1 << 10);
    pub const TOUCH_BEGIN: Self = Self(1 << 18);
    pub(crate) const TOUCH_UPDATE: Self = Self(1 << 19);
    pub const TOUCH_END: Self = Self(1 << 20);
    pub const fn from_bits(bits: u32) -> Option<Self> { if bits & !INPUT_GRAB_EVENTS == 0 { Some(Self(bits)) } else { None } }
    pub const fn bits(self) -> u32 { self.0 }
    pub const fn union(self, other: Self) -> Self { Self(self.0 | other.0) }
}

#[derive(Clone, Debug)]
pub struct X11InputGrabRequest {
    pub expected: Arc<X11InputDetails>,
    pub window: super::X11Window,
    pub owner_events: bool,
    pub events: X11InputGrabEvents,
    pub time: super::X11FocusTime,
}

#[derive(Clone, Copy)]
pub(super) struct InputGrabContext {
    pub device: X11InputDeviceId,
    pub window: super::X11Window,
    pub owner_events: bool,
    pub events: X11InputGrabEvents,
    pub time: super::X11FocusTime,
    pub version: X11InputVersion,
    pub core_channel: Option<bool>,
}

#[derive(Clone, Copy, Debug)]
pub struct X11InputGrabObservation {
    pub device: X11InputDeviceId,
    pub window: super::X11Window,
    pub request: X11Request,
    pub status: super::X11CoreGrabStatus,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11InputDeviceUse { MasterPointer, MasterKeyboard, SlavePointer, SlaveKeyboard, Floating }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11InputFixed { pub integral: i32, pub fraction: u32 }
impl X11InputFixed {
    pub(crate) fn to_f64(self) -> f64 { f64::from(self.integral) + f64::from(self.fraction) / 4_294_967_296.0 }
}

#[derive(Debug, Eq, PartialEq)]
pub enum X11InputClass {
    Keys { source: u16, keycodes: Vec<u32> },
    Buttons { source: u16, state: Vec<u8>, labels: Vec<u32> },
    Valuator { source: u16, number: u16, label: u32, minimum: X11InputFixed, maximum: X11InputFixed, value: X11InputFixed, resolution: u32, absolute: bool },
    Scroll { source: u16, number: u16, horizontal: bool, flags: u32, increment: X11InputFixed },
    Touch { source: u16, direct: bool, touches: u8 },
    Unknown { kind: u16, data: Vec<u8> },
}

impl X11InputClass {
    fn same_description_as(&self, right: &Self) -> bool {
        use X11InputClass as C;
        match (self, right) {
            (C::Buttons { source: a, labels: b, .. }, C::Buttons { source: c, labels: d, .. }) => a == c && b == d,
            (
                C::Valuator { source: a, number: b, label: c, minimum: d, maximum: e, resolution: f, absolute: g, .. },
                C::Valuator { source: h, number: i, label: j, minimum: k, maximum: l, resolution: m, absolute: n, .. },
            ) => (a, b, c, d, e, f, g) == (h, i, j, k, l, m, n),
            _ => self == right,
        }
    }
}

#[derive(Debug)]
pub struct X11InputDevice {
    pub id: X11InputDeviceId,
    pub use_: X11InputDeviceUse,
    pub attachment: Option<X11InputDeviceId>,
    pub attachment_value: u16,
    pub enabled: bool,
    pub name: Vec<u8>,
    pub classes: Vec<X11InputClass>,
}

impl X11InputDevice {
    pub fn same_description_as(&self, right: &Self) -> bool {
        let master = matches!(self.use_, X11InputDeviceUse::MasterPointer | X11InputDeviceUse::MasterKeyboard);
        self.id == right.id && self.use_ == right.use_ && self.attachment == right.attachment
            && self.attachment_value == right.attachment_value && self.enabled == right.enabled && self.name == right.name
            && (master || (self.classes.len() == right.classes.len() && self.classes.iter().zip(&right.classes).all(|(l, r)| l.same_description_as(r))))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11InputVersion { pub opcode: u8, pub major: u16, pub minor: u16 }

pub(super) struct InputNegotiation { version: X11InputVersion }
impl InputNegotiation { pub(super) fn version(&self) -> X11InputVersion { self.version } }

#[derive(Debug)]
pub struct X11InputDiscovery {
    pub version: X11InputVersion,
    pub devices: Vec<X11InputDevice>,
    pub client_pointer: Option<X11InputDeviceId>,
}

#[derive(Debug)]
pub struct X11InputProperty { pub name: &'static str, pub value: Option<super::X11PropertyReply> }
impl X11InputProperty {
    pub fn integer_data(&self, format: u8, units: u32) -> Option<&[u8]> {
        let v = self.value.as_ref()?;
        let d = v.data.as_ref()?;
        (v.property_type?.id == INPUT_INTEGER_ATOM && v.format == format && d.format() == format && d.units() == units).then(|| d.encoded())
    }
}

#[derive(Debug)]
pub struct X11InputLabel { pub atom: u32, pub name: super::X11AtomName }

#[derive(Debug)]
pub struct X11InputDetails {
    pub id: X11InputDeviceId,
    pub discovery: X11InputDiscovery,
    pub device_index: usize,
    pub tapping: X11InputProperty,
    pub product: X11InputProperty,
    pub labels: Vec<X11InputLabel>,
}
impl X11InputDetails { pub fn device(&self) -> Option<&X11InputDevice> { self.discovery.devices.get(self.device_index) } }

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct X11InputToolReport { pub ids: Option<(u32, u32)>, pub tool_type: Option<String> }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11InputCoordinate { pub raw: i32 }
impl X11InputCoordinate {
    pub(crate) fn to_f64(self) -> f64 { f64::from(self.raw) / 65_536.0 }
    pub const fn from_raw(raw: i32) -> Self { Self { raw } }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11InputModifierState { pub base: u32, pub latched: u32, pub locked: u32, pub effective: u32 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11InputGroupState { pub base: u8, pub latched: u8, pub locked: u8, pub effective: u8 }

#[derive(Debug)]
pub struct X11InputPointer {
    pub root: super::X11PeerWindow,
    pub child: Option<super::X11PeerWindow>,
    pub root_x: X11InputCoordinate,
    pub root_y: X11InputCoordinate,
    pub window_x: X11InputCoordinate,
    pub window_y: X11InputCoordinate,
    pub same_screen: bool,
    pub buttons: Vec<u8>,
    pub modifiers: X11InputModifierState,
    pub group: X11InputGroupState,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11InputEventMask { pub device: u16, pub events: u32 }

impl X11Connection {
    fn input_version(&mut self) -> Result<X11InputVersion, X11Error> {
        match &self.input_negotiation { Some(n) => Ok(n.version), None => self.negotiate_input() }
    }

    pub(crate) fn grab_input_device(&mut self, req: X11InputGrabRequest, image: Option<super::X11CursorImage>) -> Result<X11InputGrabObservation, X11Error> {
        let ctx = self.prepare_input_grab(&req)?;
        self.install_input_grab_cursor(ctx, image)
    }

    pub(super) fn prepare_input_grab(&mut self, req: &X11InputGrabRequest) -> Result<InputGrabContext, X11Error> {
        let orig = &req.expected;
        if orig.id.owner != self.owner { return Err(invalid("foreign XInput grab source")); }
        self.check_window(req.window)?;
        let disc = self.query_input_devices()?;
        let cur = disc.devices.iter().find(|d| d.id == orig.id).ok_or_else(|| invalid("XInput grab device no longer listed"))?;
        if !cur.enabled || !orig.device().is_some_and(|s| s.same_description_as(cur)) { return Err(invalid("changed XInput grab source")); }
        if req.events.bits() & INPUT_TOUCH_EVENTS != 0 && disc.version.minor < 2 { return Err(unsup("XI2.2 grab event mask")); }
        let core_channel = disc.client_pointer.and_then(|ptr| {
            if ptr == cur.id { Some(true) }
            else if disc.devices.iter().any(|s| s.id == ptr && s.attachment == Some(cur.id)) { Some(false) }
            else { None }
        });
        Ok(InputGrabContext { device: cur.id, window: req.window, owner_events: req.owner_events, events: req.events, time: req.time, version: disc.version, core_channel })
    }

    pub(super) fn native_input_grab(&mut self, ctx: &InputGrabContext, cursor: u32) -> Result<X11InputGrabObservation, X11Error> {
        self.check_window(ctx.window)?;
        let mut b = request(ctx.version.opcode, INPUT_GRAB_DEVICE, WORD_BYTES * 7);
        put_u32(&mut b, ctx.window.id()); put_u32(&mut b, ctx.time.value()); put_u32(&mut b, cursor);
        put_u16(&mut b, ctx.device.value); b.extend([1, 1, u8::from(ctx.owner_events), 0]);
        put_u16(&mut b, 1); put_u32(&mut b, ctx.events.bits());
        let req = self.send(&b)?;
        let status = self.await_reply(req, Some(u16::from(INPUT_GRAB_DEVICE))).and_then(|r| {
            if r.header[1] != INPUT_GRAB_DEVICE || !r.additional.is_empty() { return Err(invalid("XIGrabDevice reply")); }
            super::decode_core_grab_status(r.header[8])
        });
        let status = match status {
            Ok(s) => s,
            Err(ref e) if e.downcast_source::<super::X11RequestError>().is_some_and(|e| e.is_for(req)) => return Err(e.clone()),
            Err(e) => return self.close_with(e),
        };
        if status == super::X11CoreGrabStatus::Success { if let Some(ptr) = ctx.core_channel { self.supersede_drag_grab(ptr); } }
        Ok(X11InputGrabObservation { device: ctx.device, window: ctx.window, request: req, status })
    }

    pub(crate) fn ungrab_current_input_device(&mut self, expected: Arc<X11InputDetails>, time: super::X11FocusTime) -> Result<X11Request, X11Error> {
        if expected.id.owner != self.owner { return Err(invalid("foreign XInput release source")); }
        let ver = self.input_negotiation.as_ref().map(|n| n.version).ok_or_else(|| invalid("missing XInput release version"))?;
        let mut b = request(ver.opcode, INPUT_UNGRAB_DEVICE, WORD_BYTES * 3);
        put_u32(&mut b, time.value()); put_u16(&mut b, expected.id.value); put_u16(&mut b, 0);
        let req = self.send(&b)?;
        self.confirm(&[req])?;
        Ok(req)
    }

    pub fn query_input_devices(&mut self) -> Result<X11InputDiscovery, X11Error> {
        let ver = self.input_version()?;
        let mut b = request(ver.opcode, INPUT_QUERY_DEVICE, WORD_BYTES * 2);
        put_u16(&mut b, 0); put_u16(&mut b, 0);
        let reply = self.input_reply(&b, INPUT_QUERY_DEVICE)?;
        let mut f = Cursor::new(&reply.header); f.skip(8)?;
        let devices = parse_devices(&reply.additional, usize::from(f.u16()?), self.owner, ver)?;
        let mut b = request(ver.opcode, INPUT_GET_CLIENT_POINTER, WORD_BYTES * 2);
        put_u32(&mut b, 0);
        let reply = self.input_reply(&b, INPUT_GET_CLIENT_POINTER)?;
        let mut f = Cursor::new(&reply.header); f.skip(8)?;
        let (set, _, id) = (f.u8()?, f.skip(1)?, f.u16()?);
        let client_pointer = match set { 0 => None, 1 => Some(device_id(self.owner, id)?), _ => return Err(invalid("XInput ClientPointer set flag")) };
        Ok(X11InputDiscovery { version: ver, devices, client_pointer })
    }

    fn negotiate_input(&mut self) -> Result<X11InputVersion, X11Error> {
        let (opcode, _, _) = self.query_extension(INPUT_EXTENSION)?.ok_or_else(|| unsup("XInput extension"))?;
        let mut b = request(opcode, INPUT_QUERY_VERSION, WORD_BYTES * 2);
        put_u16(&mut b, INPUT_OFFERED_VERSION.0); put_u16(&mut b, INPUT_OFFERED_VERSION.1);
        let reply = self.input_reply(&b, INPUT_QUERY_VERSION)?;
        let mut f = Cursor::new(&reply.header); f.skip(8)?;
        let ver = X11InputVersion { opcode, major: f.u16()?, minor: f.u16()? };
        if (ver.major, ver.minor) > INPUT_OFFERED_VERSION { return Err(invalid("XInput negotiated version")); }
        if ver.major < INPUT_OFFERED_VERSION.0 { return Err(unsup("XInput2 version")); }
        self.input_negotiation = Some(InputNegotiation { version: ver });
        Ok(ver)
    }

    fn input_reply(&mut self, bytes: &[u8], minor: u8) -> Result<super::X11Reply, X11Error> {
        let req = self.send(bytes)?;
        let reply = self.await_reply(req, Some(u16::from(minor)))?;
        if reply.header[1] != minor { return Err(invalid("XInput reply minor opcode")); }
        Ok(reply)
    }

    pub(crate) fn query_input_tool(&mut self, id: X11InputDeviceId, property: u32, deleted: bool) -> Result<Option<X11InputToolReport>, X11Error> {
        if id.owner != self.owner { return Err(invalid("foreign XInput device ID")); }
        let serials = self.intern_atom(&super::X11AtomName::new(X11_INPUT_TOOL_SERIALS_PROPERTY.as_bytes().to_vec())?, true)?;
        if property == 0 || serials.map(|a| a.id) != Some(property) { return Ok(None); }
        let mut report = X11InputToolReport::default();
        if deleted { return Ok(Some(report)); }
        let ver = self.input_version()?;
        let is_req_err = |e: &X11Error| e.downcast_source::<super::X11RequestError>().is_some();
        report.ids = match self.read_input_words(id, ver, X11_INPUT_TOOL_SERIALS_PROPERTY, INPUT_INTEGER_ATOM, 5) {
            Ok(w) => { let w = w.unwrap_or_default(); Some((w.get(3).copied().unwrap_or(0), w.get(4).copied().unwrap_or(0))) }
            Err(ref e) if is_req_err(e) => None,
            Err(e) => return Err(e),
        };
        let atom = match self.read_input_words(id, ver, X11_INPUT_TOOL_TYPE_PROPERTY, INPUT_ATOM_ATOM, 1) {
            Ok(Some(w)) if w.len() == 1 && w[0] != 0 => Some(w[0]),
            Ok(_) => None,
            Err(ref e) if is_req_err(e) => None,
            Err(e) => return Err(e),
        };
        if let Some(atom) = atom {
            report.tool_type = match self.observed_atom(atom).and_then(|a| self.get_atom_name(a)) {
                Ok(n) => Some(String::from_utf8_lossy(n.as_bytes()).into_owned()),
                Err(ref e) if is_req_err(e) => None,
                Err(e) => return Err(e),
            };
        }
        Ok(Some(report))
    }

    fn read_input_words(&mut self, dev: X11InputDeviceId, ver: X11InputVersion, name: &'static str, ptype: u32, words: u32) -> Result<Option<Vec<u32>>, X11Error> {
        let Some(atom) = self.intern_atom(&super::X11AtomName::new(name.as_bytes().to_vec())?, true)? else { return Ok(None); };
        let mut b = request(ver.opcode, INPUT_GET_PROPERTY, WORD_BYTES * 6);
        put_u16(&mut b, dev.value); b.extend([0, 0]);
        for v in [atom.id, ptype, 0, words] { put_u32(&mut b, v); }
        let reply = self.input_reply(&b, INPUT_GET_PROPERTY)?;
        let mut f = Cursor::new(&reply.header); f.skip(8)?;
        let (actual, _, units, fmt) = (f.u32()?, f.u32()?, f.u32()?, f.u8()?);
        if actual != ptype || fmt != 32 { return Ok(None); }
        if units > words || reply.additional.len() < units as usize * WORD_BYTES { return Err(invalid("XIGetProperty word payload")); }
        let mut f = Cursor::new(&reply.additional);
        (0..units).map(|_| f.u32()).collect::<Result<_, _>>().map(Some)
    }

    pub(super) fn window_menu_input_id(&self, id: X11InputDeviceId) -> Result<u32, X11Error> {
        if id.owner != self.owner { return Err(invalid("foreign window-menu input device")); }
        Ok(u32::from(id.value))
    }

    pub fn query_input_details(&mut self, id: X11InputDeviceId) -> Result<X11InputDetails, X11Error> {
        if id.owner != self.owner { return Err(invalid("foreign XInput device ID")); }
        let disc = self.query_input_devices()?;
        let device_index = disc.devices.iter().position(|d| d.id == id).ok_or_else(|| invalid("XInput device no longer listed"))?;
        let dev = &disc.devices[device_index];
        let kbd = matches!(dev.use_, X11InputDeviceUse::MasterKeyboard | X11InputDeviceUse::SlaveKeyboard);
        let master = matches!(dev.use_, X11InputDeviceUse::MasterKeyboard | X11InputDeviceUse::MasterPointer);
        let mut atoms = Vec::new();
        for c in &dev.classes {
            if let X11InputClass::Valuator { label, .. } = c { if *label != 0 && !atoms.contains(label) { atoms.push(*label); } }
        }
        let ver = disc.version;
        let tapping = X11InputProperty {
            name: X11_INPUT_TAPPING_PROPERTY,
            value: if !kbd { self.read_input_property(id, ver, 1, X11_INPUT_TAPPING_PROPERTY)? } else { None },
        };
        let product = X11InputProperty {
            name: X11_INPUT_PRODUCT_PROPERTY,
            value: if !master { self.read_input_property(id, ver, 2, X11_INPUT_PRODUCT_PROPERTY)? } else { None },
        };
        let labels = atoms.into_iter().map(|atom| {
            Ok(X11InputLabel { atom, name: self.observed_atom(atom).and_then(|v| self.get_atom_name(v))? })
        }).collect::<Result<Vec<_>, X11Error>>()?;
        Ok(X11InputDetails { id, discovery: disc, device_index, tapping, product, labels })
    }

    fn read_input_property(&mut self, dev: X11InputDeviceId, ver: X11InputVersion, words: u32, name: &'static str) -> Result<Option<super::X11PropertyReply>, X11Error> {
        let Some(atom) = self.intern_atom(&super::X11AtomName::new(name.as_bytes().to_vec())?, true)? else { return Ok(None); };
        let mut b = request(ver.opcode, INPUT_GET_PROPERTY, WORD_BYTES * 6);
        put_u16(&mut b, dev.value); b.extend([0, 0]);
        for v in [atom.id, INPUT_INTEGER_ATOM, 0, words] { put_u32(&mut b, v); }
        let req = self.send(&b)?;
        let reply = self.await_reply(req, Some(u16::from(INPUT_GET_PROPERTY)))?;
        if reply.header[1] != INPUT_GET_PROPERTY { return Err(invalid("XIGetProperty reply")); }
        let mut f = Cursor::new(&reply.header); f.skip(8)?;
        let (actual, bytes_after, units, format) = (f.u32()?, f.u32()?, f.u32()?, f.u8()?);
        let absent = |property_type| super::X11PropertyReply { property_type, format, data: None, bytes_after, deleted: false, request: req };
        if format == 0 {
            if actual != 0 || bytes_after != 0 || units != 0 || !reply.additional.is_empty() { return Err(invalid("absent XInput property reply")); }
            return Ok(Some(absent(None)));
        }
        let unit = match format { 8 => 1, 16 => 2, 32 => WORD_BYTES, _ => return Err(invalid("XInput property format")) };
        let ptype = Some(self.observed_atom(actual)?);
        if actual != INPUT_INTEGER_ATOM {
            if units != 0 || !reply.additional.is_empty() { return Err(invalid("XInput mismatched property payload")); }
            return Ok(Some(absent(ptype)));
        }
        let len = units as usize * unit;
        if len > words as usize * WORD_BYTES || len + padding(len) != reply.additional.len() { return Err(invalid("XInput property extent")); }
        let mut bytes = reply.additional; bytes.truncate(len);
        Ok(Some(super::X11PropertyReply { data: Some(super::X11PropertyData { format, units, bytes }), ..absent(ptype) }))
    }

    pub(crate) fn warp_input_pointer(
        &mut self, dev: X11InputDeviceId, dest: super::X11PeerWindow, pos: [X11InputCoordinate; 2], expected: Option<Arc<X11InputDetails>>,
    ) -> Result<(), X11Error> {
        if dev.owner != self.owner { return Err(invalid("foreign XInput warp device")); }
        self.check_peer(dest)?;
        let disc = self.query_input_devices()?;
        let cur = disc.devices.iter().find(|c| c.id == dev).ok_or_else(|| invalid("XInput warp device no longer listed"))?;
        if let Some(exp) = expected {
            if !exp.device().is_some_and(|o| o.same_description_as(cur)) { return Err(invalid("changed XInput warp source description")); }
        }
        let mut b = request(disc.version.opcode, INPUT_WARP_POINTER, WORD_BYTES * 9);
        for v in [0, dest.id(), 0, 0, 0, pos[0].raw as u32, pos[1].raw as u32] { put_u32(&mut b, v); }
        put_u16(&mut b, dev.value); put_u16(&mut b, 0);
        let req = self.send(&b)?;
        self.confirm(&[req])
    }

    pub(crate) fn query_input_pointer(&mut self, dev: X11InputDeviceId, win: super::X11PeerWindow) -> Result<X11InputPointer, X11Error> {
        if dev.owner != self.owner { return Err(invalid("foreign XInput device")); }
        self.check_peer(win)?;
        let disc = self.query_input_devices()?;
        if !disc.devices.iter().any(|k| k.id == dev) { return Err(invalid("XInput device no longer listed")); }
        let mut b = request(disc.version.opcode, INPUT_QUERY_POINTER, WORD_BYTES * 3);
        put_u32(&mut b, win.id()); put_u16(&mut b, dev.value); put_u16(&mut b, 0);
        let reply = self.input_reply(&b, INPUT_QUERY_POINTER)?;
        if reply.additional.len() < WORD_BYTES * 6 { return Err(invalid("XIQueryPointer reply")); }
        let mut f = Cursor::new(&reply.header); f.skip(8)?;
        let (root, child) = (self.peer_window(f.u32()?)?, f.u32()?);
        let [root_x, root_y, window_x, window_y] = [
            X11InputCoordinate::from_raw(f.u32()? as i32), X11InputCoordinate::from_raw(f.u32()? as i32),
            X11InputCoordinate::from_raw(f.u32()? as i32), X11InputCoordinate::from_raw(f.u32()? as i32),
        ];
        let mut f = Cursor::new(&reply.additional);
        let (same_screen, _, btn_bytes) = (f.u8()?, f.skip(1)?, usize::from(f.u16()?) * WORD_BYTES);
        if same_screen > 1 || reply.additional.len() != WORD_BYTES * 6 + btn_bytes { return Err(invalid("XIQueryPointer extent")); }
        let modifiers = X11InputModifierState { base: f.u32()?, latched: f.u32()?, locked: f.u32()?, effective: f.u32()? };
        let group = X11InputGroupState { base: f.u8()?, latched: f.u8()?, locked: f.u8()?, effective: f.u8()? };
        Ok(X11InputPointer {
            root, child: (child != 0).then(|| self.peer_window(child)).transpose()?,
            root_x, root_y, window_x, window_y, same_screen: same_screen != 0,
            buttons: f.take(btn_bytes)?.to_vec(), modifiers, group,
        })
    }

    pub(crate) fn select_input_events(&mut self, win: super::X11PeerWindow, masks: &[X11InputEventMask]) -> Result<u8, X11Error> {
        self.check_peer(win)?;
        let ver = self.input_version()?;
        let touch = if ver.minor < 2 { INPUT_TOUCH_EVENTS } else { 0 };
        let count = u16::try_from(masks.len()).map_err(|_| invalid("XI2 masks"))?;
        let mut b = request(ver.opcode, INPUT_SELECT_EVENTS, WORD_BYTES * 3 + masks.len() * 8);
        put_u32(&mut b, win.id()); put_u16(&mut b, count); put_u16(&mut b, 0);
        for m in masks { put_u16(&mut b, m.device); put_u16(&mut b, 1); put_u32(&mut b, m.events & !touch); }
        let tok = self.send(&b)?;
        self.confirm(&[tok])?;
        Ok(ver.opcode)
    }
}

fn device_id(owner: OwnerId, value: u16) -> Result<X11InputDeviceId, X11Error> {
    if value < 2 { Err(invalid("XInput device ID")) } else { Ok(X11InputDeviceId { owner, value }) }
}
fn fixed(f: &mut Cursor<'_>) -> Result<X11InputFixed, X11Error> { Ok(X11InputFixed { integral: f.u32()? as i32, fraction: f.u32()? }) }

fn parse_devices(bytes: &[u8], count: usize, owner: OwnerId, ver: X11InputVersion) -> Result<Vec<X11InputDevice>, X11Error> {
    let (mut devices, mut fields) = (Vec::<X11InputDevice>::new(), Cursor::new(bytes));
    for _ in 0..count {
        let mut h = Cursor::new(fields.take(12)?);
        let id = device_id(owner, h.u16()?)?;
        if devices.iter().any(|k| k.id == id) { return Err(invalid("duplicate XInput device")); }
        let use_ = match h.u16()? {
            1 => X11InputDeviceUse::MasterPointer, 2 => X11InputDeviceUse::MasterKeyboard,
            3 => X11InputDeviceUse::SlavePointer, 4 => X11InputDeviceUse::SlaveKeyboard,
            5 => X11InputDeviceUse::Floating, _ => return Err(invalid("XInput device use")),
        };
        let (attachment, class_count, name_len, enabled) = (h.u16()?, usize::from(h.u16()?), usize::from(h.u16()?), h.u8()? != 0);
        let name = fields.take(name_len)?.to_vec();
        fields.skip(padding(name_len))?;
        let mut classes = Vec::with_capacity(class_count);
        for _ in 0..class_count {
            let mut sz = Cursor::new(fields.take(WORD_BYTES)?);
            let (kind, len) = (sz.u16()?, usize::from(sz.u16()?) * WORD_BYTES);
            if len < 8 { return Err(invalid("XInput class extent")); }
            let class = parse_class(kind, fields.take(len - WORD_BYTES)?, ver)?;
            if classes.iter().any(|p| duplicate_class(p, &class)) { return Err(invalid("duplicate XInput class")); }
            classes.push(class);
        }
        devices.push(X11InputDevice {
            id, use_, attachment: (use_ != X11InputDeviceUse::Floating && attachment != 0).then(|| device_id(owner, attachment)).transpose()?,
            attachment_value: attachment, enabled, name, classes,
        });
    }
    Ok(devices)
}

fn duplicate_class(l: &X11InputClass, r: &X11InputClass) -> bool {
    use X11InputClass as C;
    match (l, r) {
        (C::Keys { .. }, C::Keys { .. }) | (C::Buttons { .. }, C::Buttons { .. }) | (C::Touch { .. }, C::Touch { .. }) => true,
        (C::Valuator { number: a, .. }, C::Valuator { number: b, .. }) | (C::Scroll { number: a, .. }, C::Scroll { number: b, .. }) => a == b,
        _ => false,
    }
}

fn parse_class(kind: u16, bytes: &[u8], ver: X11InputVersion) -> Result<X11InputClass, X11Error> {
    let mut f = Cursor::new(bytes);
    let source = match kind { 0 | 1 | 2 | 3 | 8 => f.u16()?, _ => return Ok(X11InputClass::Unknown { kind, data: bytes.to_vec() }) };
    Ok(match kind {
        0 | 1 => {
            let count = usize::from(f.u16()?);
            let state = if kind == 1 { f.take(count.div_ceil(32) * WORD_BYTES)?.to_vec() } else { Vec::new() };
            let vals = (0..count).map(|_| f.u32()).collect::<Result<Vec<_>, _>>()?;
            if kind == 0 { X11InputClass::Keys { source, keycodes: vals } } else { X11InputClass::Buttons { source, state, labels: vals } }
        }
        2 => {
            if bytes.len() + WORD_BYTES < 44 { return Err(invalid("XInput valuator extent")); }
            let (number, label, minimum, maximum, value, resolution, mode) = (f.u16()?, f.u32()?, fixed(&mut f)?, fixed(&mut f)?, fixed(&mut f)?, f.u32()?, f.u8()?);
            if mode > 1 { return Err(invalid("XInput valuator mode")); }
            X11InputClass::Valuator { source, number, label, minimum, maximum, value, resolution, absolute: mode == 1 }
        }
        3 => {
            if ver.minor < 1 || bytes.len() + WORD_BYTES < 24 { return Err(invalid("XInput scroll extent/version")); }
            let (number, dir, _, flags, increment) = (f.u16()?, f.u16()?, f.skip(2)?, f.u32()?, fixed(&mut f)?);
            if !matches!(dir, 1 | 2) { return Err(invalid("XInput scroll direction")); }
            X11InputClass::Scroll { source, number, horizontal: dir == 2, flags, increment }
        }
        _ => {
            if ver.minor < 2 { return Err(invalid("XInput touch version")); }
            let (mode, touches) = (f.u8()?, f.u8()?);
            if !matches!(mode, 1 | 2) { return Err(invalid("XInput touch mode")); }
            X11InputClass::Touch { source, direct: mode == 1, touches }
        }
    })
}

//! Per-output RandR geometry, ICC bytes, desktop settings and scale policy.

use super::{
    OPCODE_GET_PROPERTY, OPCODE_QUERY_EXTENSION, PREDEFINED_CARDINAL, WORD_BYTES, X11AtomName,
    X11Connection, X11Error, X11Event, X11EventKind, X11EventMask, X11PeerWindow, X11Reply,
    X11Request, pad, padding, put_u16, put_u32, request,
};
use crate::color::RgbProfile;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::PixelRect;
use crate::icc::{IccError, IccProfile, MAX_ICC_PROFILE_BYTES};
use crate::identity::OwnerId;
use crate::renderer::RenderSettings;
use crate::scaling::ScaleFactor;
use std::sync::Arc;

pub const MAX_X11_OUTPUTS: usize = 32;
pub(crate) const MAX_X11_OUTPUT_ICC_BYTES: usize = MAX_ICC_PROFILE_BYTES;
pub use super::xsettings::X11DesktopSettings;

const QUERY_VERSION: u8 = 0;
const SELECT_INPUT: u8 = 4;
const OUTPUT_INFO: u8 = 9;
const CHANGE_OUTPUT_PROPERTY: u8 = 13;
const DELETE_OUTPUT_PROPERTY: u8 = 14;
const OUTPUT_PROPERTY: u8 = 15;
const CRTC_INFO: u8 = 20;
const RESOURCES_CURRENT: u8 = 25;
const CRTC_TRANSFORM: u8 = 27;
const OUTPUT_PRIMARY: u8 = 31;
const GET_MONITORS: u8 = 42;
const RANDR_MASK: u16 = 0x0f;
const FIXED_ONE: i32 = 65_536;
const IDENTITY_TRANSFORM: [i32; 9] = [FIXED_ONE, 0, 0, 0, FIXED_ONE, 0, 0, 0, FIXED_ONE];
const EDID_HEADER: [u8; 8] = [0, 255, 255, 255, 255, 255, 255, 0];
const ICC_NAME: &[u8] = b"_ICC_PROFILE";
const SCALE_NAME: &[u8] = b"_HEX_TOOLKIT_SCALE";
const ROOT_NAMES: [&[u8]; 7] = [
    b"RESOURCE_MANAGER", ICC_NAME, b"_NET_WORKAREA", b"_NET_CURRENT_DESKTOP",
    b"_NET_SUPPORTED", b"_NET_SUPPORTING_WM_CHECK", b"_HEXTK_OUTPUT_WORKAREAS",
];

fn x11_invalid(msg: &str) -> X11Error { ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("x11: invalid: {msg}")) }
fn x11_unsup(msg: &str) -> X11Error { ToolkitError::message(ErrorDomain::Native, ErrorKind::Unsupported, format!("x11: unsupported: {msg}")) }
fn x11_closed() -> X11Error { ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "x11: closed") }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11OutputId { owner: OwnerId, root: u32, output: u32 }
impl X11OutputId {
    #[cfg(target_os = "linux")]
    pub(crate) const fn from_parts(owner: OwnerId, root: u32, output: u32) -> Self { Self { owner, root, output } }
    pub const fn native_id(self) -> u32 { self.output }
    pub(crate) const fn whole_screen(root: X11PeerWindow) -> Self { Self { owner: root.owner, root: root.id, output: 0 } }
}

#[derive(Clone, Debug)]
pub struct X11OutputRule {
    pub name: String,
    pub scale: Option<ScaleFactor>,
    pub profile: Option<Arc<IccProfile>>,
    pub root_icc_property: Option<X11AtomName>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct X11OutputDesktopDefault {
    pub output: X11OutputId,
    pub config_timestamp: u32,
    pub scale: ScaleFactor,
    pub provider: String,
}

#[derive(Clone, Debug)]
pub struct X11OutputOptions {
    pub default_scale: ScaleFactor,
    pub rules: Vec<X11OutputRule>,
    pub desktop_defaults: Vec<X11OutputDesktopDefault>,
    pub read_scale_property: bool,
    pub read_desktop_settings: bool,
    pub single_output_root_icc: bool,
}
impl Default for X11OutputOptions {
    fn default() -> Self {
        Self { default_scale: ScaleFactor::default(), rules: Vec::new(), desktop_defaults: Vec::new(), read_scale_property: true, read_desktop_settings: true, single_output_root_icc: true }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum X11OutputScaleSource { NamedPolicy, NativeProperty, DesktopDefault, XSettings, DefaultPolicy }

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum X11OutputProfileSource { RandROutput, ExplicitRoot(X11AtomName), ExplicitProfile, SingleOutputRoot }

#[derive(Clone, Debug)]
pub enum X11OutputIccState { Absent, Incomplete, UnsupportedProperty, Rejected(Arc<IccError>), Parsed(Arc<IccProfile>) }

#[derive(Clone, Debug)]
pub struct X11OutputIcc {
    pub source: X11OutputProfileSource,
    pub atom: Option<u32>,
    pub property_type: u32,
    pub format: u8,
    pub bytes_after: u32,
    pub bytes: Arc<[u8]>,
    pub state: X11OutputIccState,
}

#[derive(Clone, Debug)]
pub struct X11Output {
    pub id: X11OutputId,
    pub name: String,
    pub crtc: u32,
    pub primary: bool,
    pub bounds: PixelRect,
    pub millimeters: (u32, u32),
    pub refresh_rate_millihz: i32,
    pub subpixel: u8,
    pub manufacturer: Option<String>,
    pub model: Option<String>,
    pub rotation: u16,
    pub current_transform: [i32; 9],
    pub scale: ScaleFactor,
    pub scale_source: X11OutputScaleSource,
    pub desktop_default: Option<X11OutputDesktopDefault>,
    pub icc: X11OutputIcc,
}

impl X11Output {
    pub fn binding(&self, working_profile: RgbProfile) -> Result<X11OutputBinding, X11Error> {
        let profile = match &self.icc.state {
            X11OutputIccState::Parsed(p) => Some(p.clone()),
            X11OutputIccState::Absent => None,
            _ => return Err(x11_unsup("output ICC is not qualified")),
        };
        Ok(X11OutputBinding { id: self.id, bounds: self.bounds, settings: RenderSettings { scale: self.scale, profile: working_profile }, profile })
    }
}

#[derive(Clone, Debug)]
pub struct X11OutputBinding {
    pub id: X11OutputId,
    pub bounds: PixelRect,
    pub settings: RenderSettings,
    pub profile: Option<Arc<IccProfile>>,
}

#[derive(Debug)]
pub struct X11OutputSnapshot {
    pub root: X11PeerWindow,
    pub version: (u32, u32),
    pub first_event: u8,
    pub timestamp: u32,
    pub config_timestamp: u32,
    pub stable_topology: bool,
    pub screen_millimeters: Option<(u16, u16)>,
    pub desktop: Option<X11DesktopSettings>,
    pub outputs: Vec<X11Output>,
    pub monitors: Option<Vec<X11RandrMonitor>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct X11RandrMonitor {
    pub name: String,
    pub primary: bool,
    pub automatic: bool,
    pub bounds: PixelRect,
    pub millimeters: (u32, u32),
    pub outputs: Vec<u32>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11OutputWatch {
    owner: OwnerId,
    root: u32,
    first_event: u8,
    desktop_manager: Option<X11PeerWindow>,
    desktop_property: Option<u32>,
    root_properties: [u32; ROOT_NAMES.len()],
}

#[derive(Clone, Copy, Debug)]
pub(super) struct OutputWatchState {
    opcode: u8,
    token: X11OutputWatch,
    previous: X11EventMask,
    installed: X11EventMask,
    qualified: bool,
    desktop_masks: Option<(X11EventMask, X11EventMask)>,
}

impl X11OutputWatch {
    #[cfg(target_os = "linux")]
    pub(crate) const fn from_parts(owner: OwnerId, root: u32, first_event: u8) -> Self {
        Self { owner, root, first_event, desktop_manager: None, desktop_property: None, root_properties: [0; ROOT_NAMES.len()] }
    }
    #[cfg(target_os = "linux")]
    pub(crate) fn screen_change(self) -> X11EventKind {
        let mut bytes = [0; crate::x11::SERVER_PACKET_BYTES];
        bytes[12..16].copy_from_slice(&self.root.to_ne_bytes());
        X11EventKind::Opaque { event_type: self.first_event, bytes }
    }
    pub fn matches(&self, event: &X11Event) -> bool {
        if let X11EventKind::ClientMessage { window, format, .. } = &event.kind {
            return *window == self.root && *format == 32;
        }
        if event.synthetic { return false; }
        match &event.kind {
            X11EventKind::Opaque { event_type, bytes } => {
                if *event_type == self.first_event {
                    word(bytes, 12).ok() == Some(self.root)
                } else if *event_type == self.first_event + 1 {
                    let off = match bytes[1] { 0 => 8, 1 => 12, 2 => 4, _ => return false };
                    word(bytes, off).ok() == Some(self.root)
                } else { false }
            }
            X11EventKind::PropertyChanged { window, atom, .. } => {
                *window == self.root && self.root_properties.contains(atom)
                    || self.desktop_manager.is_some_and(|m| m.id == *window) && self.desktop_property.is_none_or(|p| p == *atom)
            }
            X11EventKind::Destroy { window, .. } => self.desktop_manager.is_some_and(|m| m.id == *window),
            _ => false,
        }
    }
}

impl OutputWatchState {
    pub(super) fn invalidate_root(&mut self, window: X11PeerWindow) {
        if window.owner == self.token.owner && (window.id == self.token.root || self.token.desktop_manager == Some(window)) {
            self.qualified = false;
        }
    }
}

struct Resources { timestamp: u32, config: u32, crtcs: Vec<u32>, outputs: Vec<u32>, refresh_rates: Vec<(u32, i32)> }

impl X11Connection {
    pub(crate) fn discover_outputs_for_screen(&mut self, screen: usize, options: &X11OutputOptions) -> Result<X11OutputSnapshot, X11Error> {
        if screen >= self.setup.screens.len() { return Err(x11_invalid("screen index")); }
        let orig = std::mem::replace(&mut self.screen, screen);
        let res = self.discover_outputs(options);
        self.screen = orig;
        res
    }

    pub fn discover_outputs(&mut self, options: &X11OutputOptions) -> Result<X11OutputSnapshot, X11Error> {
        let root = X11PeerWindow { owner: self.owner, id: self.screen().root };
        let (opcode, first_event, version) = self.output_extension()?;
        let sm = &self.setup.screen_metadata[self.screen];
        let screen_millimeters = Some((sm.width_mm, sm.height_mm));
        let before = self.output_resources(opcode)?;
        let mut req = request(opcode, OUTPUT_PRIMARY, 8);
        put_u32(&mut req, root.id);
        let reply = self.output_reply(&req, OUTPUT_PRIMARY)?;
        if !reply.additional.is_empty() { return Err(x11_invalid("RandR primary reply")); }
        let primary = word(&reply.header, 8)?;
        let desktop = if options.read_desktop_settings {
            let d = self.desktop_settings_into_requests(self.screen, &mut Vec::new());
            if self.is_closed() { return Err(x11_closed()); }
            Some(d)
        } else { None };
        let desktop_scale = desktop.as_ref().and_then(X11DesktopSettings::effective_scale);
        let mut outputs = Vec::new();
        for &o in &before.outputs {
            outputs.extend(self.output_observation(opcode, o, &before, primary, options, desktop_scale)?);
        }
        if options.single_output_root_icc && outputs.len() == 1 {
            let o = &mut outputs[0];
            if matches!(o.icc.state, X11OutputIccState::Absent) && o.icc.source == X11OutputProfileSource::RandROutput {
                let mut icc = self.output_icc_property(opcode, o.id.output, Some(&X11AtomName::new(ICC_NAME.to_vec())?))?;
                icc.source = X11OutputProfileSource::SingleOutputRoot;
                o.icc = icc;
            }
        }
        let monitors = (version.1 >= 5).then(|| self.output_monitors(opcode, root.id)).transpose()?;
        let after = self.output_resources(opcode)?;
        Ok(X11OutputSnapshot {
            root, version, first_event, timestamp: before.timestamp, config_timestamp: before.config,
            stable_topology: before.timestamp == after.timestamp && before.config == after.config
                && before.outputs == after.outputs && before.crtcs == after.crtcs,
            screen_millimeters, desktop, outputs, monitors,
        })
    }

    fn output_monitors(&mut self, opcode: u8, root: u32) -> Result<Vec<X11RandrMonitor>, X11Error> {
        let mut q = request(opcode, GET_MONITORS, 12);
        put_u32(&mut q, root);
        q.extend_from_slice(&[1, 0, 0, 0]);
        let reply = self.output_reply(&q, GET_MONITORS)?;
        let (count, bytes) = (word(&reply.header, 12)? as usize, &reply.additional);
        let (mut recs, mut off) = (Vec::new(), 0);
        for _ in 0..count {
            let rec = bytes.get(off..off + 24).ok_or_else(|| x11_invalid("RandR monitor extent"))?;
            let n = usize::from(short(rec, 6)?);
            let end = off + 24 + n * WORD_BYTES;
            if end > bytes.len() { return Err(x11_invalid("RandR monitor outputs extent")); }
            let outs = (0..n).map(|i| word(bytes, off + 24 + i * WORD_BYTES)).collect::<Result<Vec<_>, _>>()?;
            let bounds = PixelRect::new(i64::from(short(rec, 8)? as i16), i64::from(short(rec, 10)? as i16), u32::from(short(rec, 12)?), u32::from(short(rec, 14)?))
                .map_err(|_| x11_invalid("RandR monitor geometry"))?;
            recs.push((word(rec, 0)?, rec[4] != 0, rec[5] != 0, bounds, (word(rec, 16)?, word(rec, 20)?), outs));
            off = end;
        }
        if off != bytes.len() { return Err(x11_invalid("RandR monitor list length")); }
        let mut monitors = Vec::with_capacity(recs.len());
        for (atom, primary, automatic, bounds, millimeters, outputs) in recs {
            let a = self.observed_atom(atom)?;
            let name = std::str::from_utf8(self.get_atom_name(a)?.as_bytes()).map_err(|_| x11_invalid("RandR monitor name"))?.to_owned();
            monitors.push(X11RandrMonitor { name, primary, automatic, bounds, millimeters, outputs });
        }
        Ok(monitors)
    }

    fn output_extension(&mut self) -> Result<(u8, u8, (u32, u32)), X11Error> {
        let name = b"RANDR";
        let mut q = request(OPCODE_QUERY_EXTENSION, 0, super::QUERY_EXTENSION_FIXED_BYTES + name.len() + padding(name.len()));
        put_u16(&mut q, name.len() as u16); put_u16(&mut q, 0);
        q.extend_from_slice(name); pad(&mut q);
        let reply = self.output_reply(&q, 0)?;
        let present = reply.header[super::EXTENSION_PRESENT_OFFSET];
        if !reply.additional.is_empty() || present > 1 { return Err(x11_invalid("RandR advertisement")); }
        if present == 0 { return Err(x11_unsup("RandR absent")); }
        let (opcode, event) = (reply.header[super::EXTENSION_MAJOR_OPCODE_OFFSET], reply.header[super::EXTENSION_FIRST_EVENT_OFFSET]);
        if opcode < super::EXTENSION_MAJOR_OPCODE_MINIMUM || !(64..127).contains(&event) {
            return Err(x11_invalid("RandR opcode/event base"));
        }
        let mut q = request(opcode, QUERY_VERSION, 12);
        put_u32(&mut q, 1); put_u32(&mut q, 5);
        let reply = self.output_reply(&q, QUERY_VERSION)?;
        let ver = (word(&reply.header, 8)?, word(&reply.header, 12)?);
        if !reply.additional.is_empty() || ver.0 != 1 || ver.1 < 3 { return Err(x11_unsup("RandR 1.3 required")); }
        Ok((opcode, event, ver))
    }

    fn output_reply(&mut self, req: &[u8], minor: u8) -> Result<X11Reply, X11Error> {
        let tok = self.send(req)?;
        self.await_reply_with_limit(tok, (tok.opcode >= super::EXTENSION_MAJOR_OPCODE_MINIMUM).then_some(u16::from(minor)), super::MAX_X11_SERVER_PAYLOAD_BYTES)
    }

    pub(super) fn observe_screen_change(&mut self, event: &X11Event) {
        let Some(watch) = self.output_watch.map(|s| s.token) else { return; };
        let X11EventKind::Opaque { event_type, bytes } = &event.kind else { return; };
        if event.synthetic || *event_type != watch.first_event { return; }
        let (Ok(root), Ok(w), Ok(h)) = (word(bytes, 12), short(bytes, 28), short(bytes, 30)) else { return; };
        let rotated = u16::from(bytes[1]) & (2 | 8) != 0;
        for (s, m) in self.setup.screens.iter().zip(&mut self.setup.screen_metadata) {
            if s.root == root { (m.width_mm, m.height_mm) = if rotated { (h, w) } else { (w, h) }; }
        }
    }

    fn output_resources(&mut self, opcode: u8) -> Result<Resources, X11Error> {
        let mut q = request(opcode, RESOURCES_CURRENT, 8);
        put_u32(&mut q, self.screen().root);
        let reply = self.output_reply(&q, RESOURCES_CURRENT)?;
        let (crtcs, outputs, modes, names) = (
            usize::from(short(&reply.header, 16)?), usize::from(short(&reply.header, 18)?),
            usize::from(short(&reply.header, 20)?), usize::from(short(&reply.header, 22)?),
        );
        let len = (crtcs + outputs) * WORD_BYTES + modes * 32 + names;
        if len + padding(len) != reply.additional.len() { return Err(x11_invalid("RandR resource lengths")); }
        let mut ids = Vec::with_capacity(crtcs + outputs);
        for i in 0..crtcs + outputs {
            let id = word(&reply.additional, i * WORD_BYTES)?;
            if id == 0 || ids.contains(&id) { return Err(x11_invalid("duplicate RandR resource")); }
            ids.push(id);
        }
        let mut refresh_rates: Vec<(u32, i32)> = Vec::with_capacity(modes);
        for i in 0..modes {
            let m = &reply.additional[(crtcs + outputs) * WORD_BYTES + i * 32..][..32];
            let id = word(m, 0)?;
            if id == 0 || refresh_rates.iter().any(|(e, _)| *e == id) { return Err(x11_invalid("duplicate RandR mode")); }
            let mut clk = u64::from(word(m, 8)?);
            let mut tot = u64::from(short(m, 16)?) * u64::from(short(m, 24)?);
            let flags = word(m, 28)?;
            if flags & (1 << 4) != 0 { clk *= 2; }
            if flags & (1 << 5) != 0 { tot *= 2; }
            let rate = if tot == 0 { 0 } else { i32::try_from(clk * 1000 / tot).map_err(|_| x11_invalid("RandR refresh range"))? };
            refresh_rates.push((id, rate));
        }
        let outputs = ids.split_off(crtcs);
        Ok(Resources { timestamp: word(&reply.header, 8)?, config: word(&reply.header, 12)?, crtcs: ids, outputs, refresh_rates })
    }

    fn output_observation(
        &mut self, opcode: u8, output: u32, res: &Resources, primary: u32, options: &X11OutputOptions, desktop_scale: Option<ScaleFactor>,
    ) -> Result<Option<X11Output>, X11Error> {
        let mut q = request(opcode, OUTPUT_INFO, 12);
        put_u32(&mut q, output); put_u32(&mut q, res.config);
        let reply = self.output_reply(&q, OUTPUT_INFO)?;
        if reply.header[1] != 0 { return Err(x11_invalid("RandR configuration changed")); }
        let bytes = [reply.header.as_slice(), reply.additional.as_slice()].concat();
        let (crtc, conn) = (word(&bytes, 12)?, bytes[24]);
        let (crtcs, modes, pref, clones, name_len) = (
            usize::from(short(&bytes, 26)?), usize::from(short(&bytes, 28)?), usize::from(short(&bytes, 30)?),
            usize::from(short(&bytes, 32)?), usize::from(short(&bytes, 34)?),
        );
        let name_off = 36 + (crtcs + modes + clones) * WORD_BYTES;
        let end = name_off + name_len;
        if conn > 2 || pref > modes || name_len == 0 || end + padding(end) != bytes.len() {
            return Err(x11_invalid("RandR output info extent"));
        }
        if conn != 0 || crtc == 0 { return Ok(None); }
        if !res.crtcs.contains(&crtc) { return Err(x11_invalid("RandR output CRTC absent")); }
        let name = std::str::from_utf8(&bytes[name_off..end]).ok().filter(|n| !n.contains('\0')).ok_or_else(|| x11_invalid("RandR output name"))?.to_owned();
        let mut q = request(opcode, CRTC_INFO, 12);
        put_u32(&mut q, crtc); put_u32(&mut q, res.config);
        let reply = self.output_reply(&q, CRTC_INFO)?;
        if reply.header[1] != 0 { return Err(x11_invalid("RandR CRTC configuration changed")); }
        let (active, possible) = (usize::from(short(&reply.header, 28)?), usize::from(short(&reply.header, 30)?));
        if (active + possible) * WORD_BYTES != reply.additional.len() || !(0..active).any(|i| word(&reply.additional, i * WORD_BYTES).ok() == Some(output)) {
            return Err(x11_invalid("RandR CRTC output association"));
        }
        let bounds = PixelRect::new(i64::from(short(&reply.header, 12)? as i16), i64::from(short(&reply.header, 14)? as i16), u32::from(short(&reply.header, 16)?), u32::from(short(&reply.header, 18)?))
            .map_err(|_| x11_invalid("RandR CRTC geometry"))?;
        let mode = word(&reply.header, 20)?;
        if bounds.is_empty() || mode == 0 { return Err(x11_invalid("RandR inactive CRTC")); }
        let refresh_rate_millihz = res.refresh_rates.iter().find(|(id, _)| *id == mode).map(|(_, r)| *r).ok_or_else(|| x11_invalid("CRTC mode absent from resources"))?;
        let rotation = short(&reply.header, 24)?;
        let mut q = request(opcode, CRTC_TRANSFORM, 8);
        put_u32(&mut q, crtc);
        let reply = self.output_reply(&q, CRTC_TRANSFORM)?;
        let tf = [reply.header.as_slice(), reply.additional.as_slice()].concat();
        if tf.len() < 96 || tf[44] > 1 { return Err(x11_invalid("RandR transform extent")); }
        let (pn, pp, cn, cp) = (usize::from(short(&tf, 88)?), usize::from(short(&tf, 90)?), usize::from(short(&tf, 92)?), usize::from(short(&tf, 94)?));
        if 96 + pn + padding(pn) + cn + padding(cn) + (pp + cp) * WORD_BYTES != tf.len() {
            return Err(x11_invalid("RandR transform filter extent"));
        }
        let mut current_transform = IDENTITY_TRANSFORM;
        for (i, v) in current_transform.iter_mut().enumerate() { *v = word(&tf, 48 + i * WORD_BYTES)? as i32; }
        let id = X11OutputId { owner: self.owner, root: self.screen().root, output };
        let desktop_default = options.desktop_defaults.iter().find(|e| e.output == id).cloned();
        let fallback = desktop_default.as_ref().filter(|e| e.config_timestamp == res.config)
            .map(|e| (e.scale, X11OutputScaleSource::DesktopDefault))
            .or_else(|| desktop_scale.map(|s| (s, X11OutputScaleSource::XSettings)))
            .unwrap_or((options.default_scale, X11OutputScaleSource::DefaultPolicy));
        let rule = options.rules.iter().find(|r| r.name == name);
        let (scale, scale_source) = if let Some(s) = rule.and_then(|r| r.scale) {
            (s, X11OutputScaleSource::NamedPolicy)
        } else if options.read_scale_property {
            self.output_scale_property(opcode, output)?.map_or(fallback, |s| (s, X11OutputScaleSource::NativeProperty))
        } else { fallback };
        let icc = match rule.and_then(|r| r.profile.as_ref()) {
            Some(p) => X11OutputIcc {
                source: X11OutputProfileSource::ExplicitProfile, atom: None, property_type: 0, format: 0,
                bytes_after: 0, bytes: Arc::from([]), state: X11OutputIccState::Parsed(p.clone()),
            },
            None => self.output_icc_property(opcode, output, rule.and_then(|r| r.root_icc_property.as_ref()))?,
        };
        let mut identity = None;
        if let Some(atom) = self.output_atom(b"EDID", &mut Vec::new())? {
            let (_, fmt, rem, edid) = self.output_property_bytes(opcode, output, atom, None, 128 * 32, &mut Vec::new())?;
            if fmt == 8 && rem == 0 { identity = parse_output_edid(&edid); }
        }
        let (manufacturer, model) = identity.map_or((None, None), |(m, md)| (Some(m), md));
        Ok(Some(X11Output {
            id, name, crtc, primary: output == primary, bounds, millimeters: (word(&bytes, 16)?, word(&bytes, 20)?),
            refresh_rate_millihz, subpixel: bytes[25], manufacturer, model, rotation, current_transform,
            scale, scale_source, desktop_default, icc,
        }))
    }

    pub(super) fn output_atom(&mut self, name: &[u8], requests: &mut Vec<X11Request>) -> Result<Option<u32>, X11Error> {
        let before = self.sequence;
        let res = self.intern_atom(&X11AtomName::new(name.to_vec())?, true);
        if self.sequence != before { requests.push(X11Request { sequence: self.sequence, opcode: super::OPCODE_INTERN_ATOM }); }
        res.map(|r| r.map(|a| a.id))
    }

    pub(super) fn output_selection_owner(&mut self, selection: u32, requests: &mut Vec<X11Request>) -> Result<Option<X11PeerWindow>, X11Error> {
        let mut q = request(super::OPCODE_GET_SELECTION_OWNER, 0, 8);
        put_u32(&mut q, selection);
        let tok = self.send(&q)?;
        requests.push(tok);
        let reply = self.await_reply_with_limit(tok, None, super::MAX_X11_SERVER_PAYLOAD_BYTES)?;
        if !reply.additional.is_empty() { return Err(x11_invalid("desktop selection reply")); }
        match word(&reply.header, 8)? { 0 => Ok(None), w => self.peer_window(w).map(Some) }
    }

    pub(super) fn output_property_bytes(
        &mut self, opcode: u8, output: u32, atom: u32, core_window: Option<u32>, maximum: usize, requests: &mut Vec<X11Request>,
    ) -> Result<(u32, u8, u32, Vec<u8>), X11Error> {
        let mut q = match core_window {
            Some(_) => request(OPCODE_GET_PROPERTY, 0, 24),
            None => request(opcode, OUTPUT_PROPERTY, 28),
        };
        put_u32(&mut q, core_window.unwrap_or(output));
        put_u32(&mut q, atom); put_u32(&mut q, 0); put_u32(&mut q, 0); put_u32(&mut q, (maximum / WORD_BYTES) as u32);
        if core_window.is_none() { put_u32(&mut q, 0); }
        let tok = self.send(&q)?;
        requests.push(tok);
        let minor = (tok.opcode >= super::EXTENSION_MAJOR_OPCODE_MINIMUM).then_some(u16::from(OUTPUT_PROPERTY));
        let reply = self.await_reply_with_limit(tok, minor, maximum.max(super::MAX_X11_SERVER_PAYLOAD_BYTES))?;
        let (ptype, fmt, after, units) = (word(&reply.header, 8)?, reply.header[1], word(&reply.header, 12)?, word(&reply.header, 16)? as usize);
        if ptype == 0 {
            if fmt != 0 || units != 0 || after != 0 || !reply.additional.is_empty() { return Err(x11_invalid("absent output property reply")); }
            return Ok((0, 0, 0, Vec::new()));
        }
        if !matches!(fmt, 8 | 16 | 32) { return Err(x11_invalid("output property format")); }
        let len = units.checked_mul(usize::from(fmt) / 8).filter(|l| *l <= maximum).ok_or_else(|| x11_invalid("output property extent"))?;
        if len + padding(len) != reply.additional.len() { return Err(x11_invalid("output property extent")); }
        let mut bytes = reply.additional;
        bytes.truncate(len);
        Ok((ptype, fmt, after, bytes))
    }

    fn output_icc_property(&mut self, opcode: u8, output: u32, root_name: Option<&X11AtomName>) -> Result<X11OutputIcc, X11Error> {
        let (source, name) = match root_name {
            Some(n) => (X11OutputProfileSource::ExplicitRoot(n.clone()), n.as_bytes()),
            None => (X11OutputProfileSource::RandROutput, ICC_NAME),
        };
        let atom = self.output_atom(name, &mut Vec::new())?;
        let root = root_name.map(|_| self.screen().root);
        let (property_type, format, bytes_after, bytes) = match atom {
            Some(a) => self.output_property_bytes(opcode, output, a, root, MAX_X11_OUTPUT_ICC_BYTES, &mut Vec::new())?,
            None => (0, 0, 0, Vec::new()),
        };
        let state = if property_type == 0 { X11OutputIccState::Absent }
            else if property_type != PREDEFINED_CARDINAL || format != 8 { X11OutputIccState::UnsupportedProperty }
            else if bytes_after != 0 { X11OutputIccState::Incomplete }
            else { match IccProfile::parse(&bytes) { Ok(p) => X11OutputIccState::Parsed(Arc::new(p)), Err(e) => X11OutputIccState::Rejected(Arc::new(e)) } };
        Ok(X11OutputIcc { source, atom, property_type, format, bytes_after, bytes: bytes.into(), state })
    }

    fn output_scale_property(&mut self, opcode: u8, output: u32) -> Result<Option<ScaleFactor>, X11Error> {
        let Some(atom) = self.output_atom(SCALE_NAME, &mut Vec::new())? else { return Ok(None); };
        let (kind, fmt, after, bytes) = self.output_property_bytes(opcode, output, atom, None, 8, &mut Vec::new())?;
        if kind == 0 { return Ok(None); }
        if kind != PREDEFINED_CARDINAL || fmt != 32 || after != 0 || bytes.len() != 8 {
            return Err(x11_invalid("output scale requires complete CARDINAL ratio"));
        }
        ScaleFactor::new(word(&bytes, 0)?, word(&bytes, 4)?).map(Some).map_err(|_| x11_invalid("zero output scale ratio"))
    }

    pub fn set_output_scale(&mut self, output: X11OutputId, scale: ScaleFactor) -> Result<(), X11Error> { self.change_output_scale(output, Some(scale)) }
    pub fn clear_output_scale(&mut self, output: X11OutputId) -> Result<(), X11Error> { self.change_output_scale(output, None) }

    fn change_output_scale(&mut self, output: X11OutputId, scale: Option<ScaleFactor>) -> Result<(), X11Error> {
        if output.owner != self.owner || output.root != self.screen().root { return Err(x11_invalid("foreign output scale target")); }
        let (opcode, _, _) = self.output_extension()?;
        let atom = self.intern_atom(&X11AtomName::new(SCALE_NAME.to_vec())?, false)?.ok_or_else(|| x11_invalid("scale atom creation absent"))?;
        let mut b = match scale {
            Some(_) => request(opcode, CHANGE_OUTPUT_PROPERTY, 32),
            None => request(opcode, DELETE_OUTPUT_PROPERTY, 12),
        };
        put_u32(&mut b, output.output); put_u32(&mut b, atom.id);
        if let Some(s) = scale {
            put_u32(&mut b, PREDEFINED_CARDINAL); b.extend([32, 0]); put_u16(&mut b, 0);
            put_u32(&mut b, 2); put_u32(&mut b, s.numerator()); put_u32(&mut b, s.denominator());
        }
        let w = self.send(&b)?;
        self.confirm_output_writes(&[w])
    }

    fn confirm_output_writes(&mut self, writes: &[X11Request]) -> Result<(), X11Error> {
        let conf = self.synchronize()?;
        match conf.errors.iter().find(|e| writes.iter().any(|r| e.sequence == r.sequence as u16 && e.major_opcode == r.opcode)) {
            Some(e) => Err(crate::x11::x11_server_request_error(*e)),
            None => Ok(()),
        }
    }

    fn output_watch_mask(events: X11EventMask) -> Result<X11EventMask, X11Error> {
        X11EventMask::from_bits(events.bits() | X11EventMask::PROPERTY_CHANGED.bits() | X11EventMask::STRUCTURE.bits())
    }

    pub(crate) fn watch_outputs(&mut self) -> Result<X11OutputWatch, X11Error> {
        if self.output_watch.is_some() { return Err(x11_invalid("output watcher already installed")); }
        let (opcode, first_event, _) = self.output_extension()?;
        let root = X11PeerWindow { owner: self.owner, id: self.screen().root };
        let mut root_properties = [0; ROOT_NAMES.len()];
        for (a, n) in root_properties.iter_mut().zip(ROOT_NAMES) {
            *a = self.intern_atom(&X11AtomName::new(n.to_vec())?, false)?.map_or(0, |a| a.id());
        }
        let previous = self.get_peer_event_mask(root)?.events;
        let installed = Self::output_watch_mask(previous)?;
        let desktop = self.desktop_settings_into_requests(self.screen, &mut Vec::new());
        if self.is_closed() { return Err(x11_closed()); }
        let desktop_manager = desktop.final_manager.or(desktop.manager);
        let desktop_masks = match desktop_manager {
            Some(m) => { let p = self.get_peer_event_mask(m)?.events; Some((p, Self::output_watch_mask(p)?)) }
            None => None,
        };
        let watch = X11OutputWatch { owner: self.owner, root: root.id, first_event, desktop_manager, desktop_property: desktop.property, root_properties };
        self.output_watch = Some(OutputWatchState { opcode, token: watch, previous, installed, qualified: false, desktop_masks });
        let mut writes = Vec::new();
        if let (Some(m), Some((p, i))) = (desktop_manager, desktop_masks) { if p != i { writes.push(self.set_peer_event_mask(m, i)?); } }
        if installed != previous { writes.push(self.set_peer_event_mask(root, installed)?); }
        let mut b = request(opcode, SELECT_INPUT, 12);
        put_u32(&mut b, root.id); put_u16(&mut b, RANDR_MASK); put_u16(&mut b, 0);
        writes.push(self.send(&b)?);
        self.confirm_output_writes(&writes)?;
        if let Some(s) = &mut self.output_watch { s.qualified = true; }
        Ok(watch)
    }

    pub(crate) fn unwatch_outputs(&mut self, watch: X11OutputWatch) -> Result<(), X11Error> {
        let state = self.output_watch.filter(|s| s.token == watch).ok_or_else(|| x11_invalid("stale output watcher"))?;
        if let Some(s) = &mut self.output_watch { s.qualified = false; }
        let root = X11PeerWindow { owner: self.owner, id: watch.root };
        let current = self.get_peer_event_mask(root)?.events;
        if current != state.installed && current != state.previous { return Err(x11_invalid("output root event-mask conflict")); }
        let mut restore_desktop = None;
        if let (Some(m), Some((p, i))) = (watch.desktop_manager, state.desktop_masks) {
            match self.get_peer_event_mask(m) {
                Ok(o) if o.events == p => {}
                Ok(o) if o.events == i => restore_desktop = Some((m, p)),
                Ok(_) => return Err(x11_invalid("desktop event-mask conflict")),
                Err(ref e) if e.downcast_source::<super::X11RequestError>().is_some_and(|e| e.code == 3) => {}
                Err(e) => return Err(e),
            }
        }
        let mut b = request(state.opcode, SELECT_INPUT, 12);
        put_u32(&mut b, watch.root); put_u32(&mut b, 0);
        let mut writes = vec![self.send(&b)?];
        if let Some((m, p)) = restore_desktop { writes.push(self.set_peer_event_mask(m, p)?); }
        if current != state.previous { writes.push(self.set_peer_event_mask(root, state.previous)?); }
        self.confirm_output_writes(&writes)?;
        self.output_watch = None;
        Ok(())
    }

    pub(crate) fn current_output_watch(&self) -> Option<X11OutputWatch> { self.output_watch.map(|s| s.token) }
    pub(crate) fn output_event_is_current(&self, watch: X11OutputWatch, event: &X11Event) -> bool {
        self.output_watch.is_some_and(|s| s.token == watch && s.qualified) && !self.is_closed() && watch.matches(event)
    }
}

fn word(b: &[u8], o: usize) -> Result<u32, X11Error> {
    let s = b.get(o..o + 4).ok_or_else(|| x11_invalid("short RandR word"))?;
    Ok(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}
fn short(b: &[u8], o: usize) -> Result<u16, X11Error> {
    let s = b.get(o..o + 2).ok_or_else(|| x11_invalid("short RandR halfword"))?;
    Ok(u16::from_le_bytes([s[0], s[1]]))
}

fn parse_output_edid(bytes: &[u8]) -> Option<(String, Option<String>)> {
    if bytes.len() < 128 || bytes[..8] != EDID_HEADER || (usize::from(bytes[126]) + 1) * 128 != bytes.len() {
        return None;
    }
    let code = u16::from_be_bytes([bytes[8], bytes[9]]);
    let letters = [(code >> 10) & 31, (code >> 5) & 31, code & 31];
    if letters.iter().any(|l| !(1..=26).contains(l)) { return None; }
    let manufacturer = letters.into_iter().map(|l| char::from(b'A' + l as u8 - 1)).collect();
    let mut model = None;
    for i in 0..4 {
        let d = &bytes[54 + i * 18..][..18];
        if d[..3] == [0, 0, 0] && d[3] == 0xfc && d[4] == 0 {
            let txt = d[5..].split(|b| *b == b'\n' || *b == 0).next()?;
            if txt.iter().all(|b| b.is_ascii() && !b.is_ascii_control()) {
                let s = std::str::from_utf8(txt).ok()?.trim_end();
                if !s.is_empty() { model = Some(s.to_owned()); }
            }
        }
    }
    Some((manufacturer, model))
}

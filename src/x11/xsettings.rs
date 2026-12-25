//! Native XSettings 0.5 selection observation and binary parser.

use super::{PROPERTY_FORMAT_BYTES, WORD_BYTES, X11Connection, X11Error, X11PeerWindow, X11Request, padding};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::scaling::ScaleFactor;
use std::sync::Arc;

pub(crate) const MAX_XSETTINGS_BYTES: usize = super::MAX_X11_SERVER_PAYLOAD_BYTES;

fn invalid(msg: &str) -> X11Error { ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("x11: invalid: {msg}")) }

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum X11SettingValue { Integer(i32), String(Arc<[u8]>), Color([u16; 4]) }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct X11Setting { pub name: String, pub last_change_serial: u32, pub value: X11SettingValue }

#[derive(Debug)]
pub struct X11DesktopSettings {
    pub selection: Option<u32>,
    pub property: Option<u32>,
    pub manager: Option<X11PeerWindow>,
    pub final_manager: Option<X11PeerWindow>,
    pub serial: Option<u32>,
    pub window_scale: Option<ScaleFactor>,
    pub stable_owner: bool,
    pub bytes: Arc<[u8]>,
    pub error: Option<Box<X11Error>>,
    pub requests: Vec<X11Request>,
    pub entries: Vec<X11Setting>,
}

impl X11DesktopSettings {
    pub fn effective_scale(&self) -> Option<ScaleFactor> {
        (self.stable_owner && self.error.is_none()).then_some(self.window_scale).flatten()
    }
}

impl X11Connection {
    pub fn desktop_settings(&mut self, screen: usize) -> X11DesktopSettings {
        let mut reqs = Vec::new();
        let mut r = self.desktop_settings_into_requests(screen, &mut reqs);
        r.requests = reqs;
        r
    }

    pub(super) fn desktop_settings_into_requests(&mut self, screen: usize, reqs: &mut Vec<X11Request>) -> X11DesktopSettings {
        let mut r = X11DesktopSettings {
            selection: None, property: None, manager: None, final_manager: None, serial: None,
            window_scale: None, stable_owner: false, bytes: Arc::from([]), error: None, requests: Vec::new(), entries: Vec::new(),
        };
        r.error = (|| -> Result<(), X11Error> {
            if screen >= self.setup.screens.len() { return Err(invalid("desktop settings screen")); }
            r.selection = self.output_atom(format!("_XSETTINGS_S{screen}").as_bytes(), reqs)?;
            let Some(sel) = r.selection else { r.stable_owner = true; return Ok(()); };
            r.manager = self.output_selection_owner(sel, reqs)?;
            let Some(mgr) = r.manager else { r.stable_owner = true; return Ok(()); };
            r.property = self.output_atom(b"_XSETTINGS_SETTINGS", reqs)?;
            if let Some(prop) = r.property {
                let (kind, fmt, after, bytes) = self.output_property_bytes(0, 0, prop, Some(mgr.id), MAX_XSETTINGS_BYTES, reqs)?;
                r.bytes = bytes.into();
                if kind != 0 {
                    if kind != prop || fmt != PROPERTY_FORMAT_BYTES || after != 0 { return Err(invalid("desktop settings property representation")); }
                    let (serial, entries) = parse_settings(&r.bytes)?;
                    r.serial = Some(serial);
                    r.window_scale = entries.iter().find(|e| e.name == "Gdk/WindowScalingFactor").and_then(|e| match &e.value {
                        X11SettingValue::Integer(v) if *v > 0 => ScaleFactor::new(*v as u32, 1).ok(),
                        _ => None,
                    });
                    r.entries = entries;
                }
            }
            r.final_manager = self.output_selection_owner(sel, reqs)?;
            r.stable_owner = r.manager == r.final_manager;
            if !r.stable_owner { return Err(invalid("desktop settings manager changed")); }
            Ok(())
        })().err().map(Box::new);
        r
    }
}

pub fn parse_settings(bytes: &[u8]) -> Result<(u32, Vec<X11Setting>), X11Error> {
    if !(12..=MAX_XSETTINGS_BYTES).contains(&bytes.len()) { return Err(invalid("desktop settings length")); }
    let big_endian = match bytes[0] { 0 => false, 1 => true, _ => return Err(invalid("desktop settings byte order")) };
    let mut c = DesktopCursor { bytes, offset: WORD_BYTES, big_endian };
    let (serial, count) = (c.word()?, c.word()?);
    let (mut names, mut entries) = (Vec::new(), Vec::new());
    for _ in 0..count {
        let kind = c.take(1)?[0];
        c.take(1)?;
        let nlen = c.short()? as usize;
        let name = c.take(nlen)?;
        let valid_name = !name.is_empty() && name.split(|b| *b == b'/').all(|p| !p.is_empty() && !p[0].is_ascii_digit() && p.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'_'));
        if !valid_name || names.contains(&name) { return Err(invalid("desktop setting name")); }
        names.push(name);
        c.take(padding(nlen))?;
        let last_change_serial = c.word()?;
        let value = match kind {
            0 => X11SettingValue::Integer(c.word()? as i32),
            1 => { let len = c.word()? as usize; let v = X11SettingValue::String(Arc::from(c.take(len)?)); c.take(padding(len))?; v }
            2 => X11SettingValue::Color([c.short()?, c.short()?, c.short()?, c.short()?]),
            _ => return Err(ToolkitError::message(ErrorDomain::Native, ErrorKind::Unsupported, "x11: unsupported: desktop settings record type")),
        };
        entries.push(X11Setting { name: std::str::from_utf8(name).map_err(|_| invalid("desktop setting name encoding"))?.to_owned(), last_change_serial, value });
    }
    if c.offset != bytes.len() { return Err(invalid("desktop settings trailing bytes")); }
    Ok((serial, entries))
}

struct DesktopCursor<'a> { bytes: &'a [u8], offset: usize, big_endian: bool }
impl<'a> DesktopCursor<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], X11Error> {
        let end = self.offset.checked_add(len).ok_or_else(|| invalid("desktop field extent"))?;
        let res = self.bytes.get(self.offset..end).ok_or_else(|| invalid("short desktop field"))?;
        self.offset = end;
        Ok(res)
    }
    fn word(&mut self) -> Result<u32, X11Error> {
        let b: [u8; 4] = self.take(4)?.try_into().unwrap();
        Ok(if self.big_endian { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) })
    }
    fn short(&mut self) -> Result<u16, X11Error> {
        let b: [u8; 2] = self.take(2)?.try_into().unwrap();
        Ok(if self.big_endian { u16::from_be_bytes(b) } else { u16::from_le_bytes(b) })
    }
}

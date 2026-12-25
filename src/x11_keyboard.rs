//! Core X11 keyboard/modifier mapping requests and reply parsing.

#![deny(unsafe_code)]

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::x11::{X11Reply, X11Request, X11Setup};

pub(crate) const X11_GET_KEYBOARD_MAPPING_OPCODE: u8 = 101;
pub(crate) const X11_GET_MODIFIER_MAPPING_OPCODE: u8 = 119;
pub(crate) const MAX_X11_KEYCODES: usize = 248;
pub(crate) const X11_CORE_MODIFIER_SLOTS: usize = 8;

fn invalid_range() -> ToolkitError { ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "x11 keyboard: invalid range") }
fn invalid_reply() -> ToolkitError { ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "x11 keyboard: invalid reply") }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11KeyboardRange { minimum: u8, maximum: u8 }

impl X11KeyboardRange {
    pub fn new(minimum: u8, maximum: u8) -> Result<Self, ToolkitError> {
        if minimum < 8 || maximum < minimum { return Err(invalid_range()); }
        Ok(Self { minimum, maximum })
    }
    pub(crate) fn from_setup(setup: &X11Setup) -> Result<Self, ToolkitError> { Self::new(setup.minimum_keycode, setup.maximum_keycode) }
    pub const fn minimum(self) -> u8 { self.minimum }
    pub const fn maximum(self) -> u8 { self.maximum }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11KeyboardMappingRequest { range: X11KeyboardRange, first: u8, count: u8 }

impl X11KeyboardMappingRequest {
    pub fn new(range: X11KeyboardRange, first: u8, count: u16) -> Result<Self, ToolkitError> {
        if count == 0 || usize::from(count) > MAX_X11_KEYCODES || first < range.minimum || u16::from(first) + count - 1 > u16::from(range.maximum) {
            return Err(invalid_range());
        }
        Ok(Self { range, first, count: count as u8 })
    }
    pub fn all(range: X11KeyboardRange) -> Result<Self, ToolkitError> {
        Self::new(range, range.minimum, u16::from(range.maximum) - u16::from(range.minimum) + 1)
    }
    pub(crate) fn wire_bytes(self) -> [u8; 8] {
        let len = 2u16.to_le_bytes();
        [X11_GET_KEYBOARD_MAPPING_OPCODE, 0, len[0], len[1], self.first, self.count, 0, 0]
    }
    pub const fn first_keycode(self) -> u8 { self.first }
    pub const fn keycode_count(self) -> u8 { self.count }
    pub const fn range(self) -> X11KeyboardRange { self.range }
}

#[derive(Debug)]
pub struct X11CoreKeymap { query: X11KeyboardMappingRequest, columns: u8, symbols: Vec<u32> }

fn check_reply(reply: &X11Reply, expected: X11Request, opcode: u8) -> Result<u32, ToolkitError> {
    let hdr_seq = u16::from_le_bytes([reply.header[2], reply.header[3]]);
    if expected.opcode != opcode || expected.sequence == 0 || reply.header[0] != 1 || reply.sequence != expected.sequence as u16 || hdr_seq != reply.sequence {
        return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "x11 keyboard: mismatched reply"));
    }
    Ok(u32::from_le_bytes(reply.header[4..8].try_into().unwrap()))
}

impl X11CoreKeymap {
    #[cfg(target_os = "linux")]
    pub(crate) fn from_parts(query: X11KeyboardMappingRequest, columns: u8, symbols: Vec<u32>) -> Self { Self { query, columns, symbols } }
    pub(crate) fn from_reply(query: X11KeyboardMappingRequest, expected: X11Request, reply: &X11Reply) -> Result<Self, ToolkitError> {
        let length = check_reply(reply, expected, X11_GET_KEYBOARD_MAPPING_OPCODE)?;
        let columns = reply.header[1];
        let words = usize::from(columns) * usize::from(query.count);
        if length as usize != words || reply.additional.len() != words * 4 { return Err(invalid_reply()); }
        let symbols = reply.additional.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        Ok(Self { query, columns, symbols })
    }
    pub const fn query(&self) -> X11KeyboardMappingRequest { self.query }
    pub const fn columns(&self) -> u8 { self.columns }
    pub fn symbols(&self) -> &[u32] { &self.symbols }
    pub fn row(&self, keycode: u8) -> Result<&[u32], ToolkitError> {
        if keycode < self.query.first || u16::from(keycode) >= u16::from(self.query.first) + u16::from(self.query.count) {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "x11 keyboard: missing keycode"));
        }
        let start = usize::from(keycode - self.query.first) * usize::from(self.columns);
        Ok(&self.symbols[start..start + usize::from(self.columns)])
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct X11ModifierMappingRequest { range: X11KeyboardRange }
impl X11ModifierMappingRequest {
    pub const fn new(range: X11KeyboardRange) -> Self { Self { range } }
    pub(crate) fn wire_bytes(self) -> [u8; 4] { let len = 1u16.to_le_bytes(); [X11_GET_MODIFIER_MAPPING_OPCODE, 0, len[0], len[1]] }
    pub const fn range(self) -> X11KeyboardRange { self.range }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum X11CoreModifierSlot { Shift = 0, Lock = 1, Control = 2, Mod1 = 3, Mod2 = 4, Mod3 = 5, Mod4 = 6, Mod5 = 7 }
impl X11CoreModifierSlot { pub const fn mask(self) -> u16 { 1 << (self as u8) } }

#[derive(Debug)]
pub struct X11CoreModifierMap { range: X11KeyboardRange, per_modifier: u8, keycodes: Vec<u8> }
impl X11CoreModifierMap {
    #[cfg(target_os = "linux")]
    pub(crate) fn from_parts(range: X11KeyboardRange, per_modifier: u8, keycodes: Vec<u8>) -> Self { Self { range, per_modifier, keycodes } }
    pub(crate) fn from_reply(query: X11ModifierMappingRequest, expected: X11Request, reply: &X11Reply) -> Result<Self, ToolkitError> {
        let words = check_reply(reply, expected, X11_GET_MODIFIER_MAPPING_OPCODE)?;
        let per_modifier = reply.header[1];
        let bytes = usize::from(per_modifier) * X11_CORE_MODIFIER_SLOTS;
        if words as usize != bytes / 4 || reply.additional.len() != bytes { return Err(invalid_reply()); }
        let range = query.range();
        if reply.additional.iter().any(|c| *c != 0 && (*c < range.minimum || *c > range.maximum)) { return Err(invalid_range()); }
        Ok(Self { range, per_modifier, keycodes: reply.additional.clone() })
    }
    pub const fn range(&self) -> X11KeyboardRange { self.range }
    pub const fn keycodes_per_modifier(&self) -> u8 { self.per_modifier }
    pub fn keycodes(&self) -> &[u8] { &self.keycodes }
    pub fn slot(&self, slot: X11CoreModifierSlot) -> &[u8] {
        let len = usize::from(self.per_modifier);
        let start = slot as usize * len;
        &self.keycodes[start..start + len]
    }
}

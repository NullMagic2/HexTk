//! Bounded D-Bus wire framing and explicit Unix-socket client connections.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use std::collections::VecDeque;
#[cfg(unix)]
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

pub(crate) const MAX_DESKTOP_BUS_MESSAGE_BYTES: usize = 4 * 1024 * 1024;
pub(crate) const MAX_DESKTOP_BUS_HEADER_BYTES: usize = 64 * 1024;
pub(crate) const MAX_DESKTOP_BUS_VALUES: usize = 262_144;
pub(crate) const MAX_DESKTOP_BUS_PENDING_MESSAGES: usize = 64;
pub(crate) const MAX_DESKTOP_BUS_PENDING_BYTES: usize = 8 * 1024 * 1024;
#[cfg(unix)]
pub(crate) const MAX_DESKTOP_BUS_IMMEDIATE_READS: usize = 1024;
pub(crate) const DESKTOP_BUS_TIMEOUT: Duration = Duration::from_secs(5);
pub(crate) const MAX_DESKTOP_BUS_TIMEOUT: Duration = Duration::from_secs(60);
pub const BUS_NO_REPLY_EXPECTED: u8 = 0x01;
pub const BUS_NO_AUTO_START: u8 = 0x02;

const MAX_SIGNATURE_BYTES: usize = 255;
const MAX_NAME_BYTES: usize = 255;
const MAX_ARRAY_DEPTH: usize = 32;
const MAX_STRUCT_DEPTH: usize = 32;
const MAX_VALUE_DEPTH: usize = 64;
#[cfg(unix)]
const MAX_ADDRESS_BYTES: usize = 4096;
#[cfg(unix)]
const MAX_ADDRESS_ALTERNATIVES: usize = 32;
#[cfg(unix)]
const MAX_AUTH_LINE_BYTES: usize = 4096;
#[cfg(unix)]
const SYSTEM_BUS_DEFAULT_ADDRESS: &str = "unix:path=/var/run/dbus/system_bus_socket";
const MAX_MATCH_RULE_BYTES: usize = 4096;
#[cfg(unix)]
const GUID_BYTES: usize = 32;
const FIXED_HEADER_BYTES: usize = 16;
const ALIGN_HALF_WORD: usize = 2;
const ALIGN_WORD: usize = 4;
const ALIGN_CONTAINER: usize = 8;
#[cfg(unix)]
const IO_CHUNK_BYTES: usize = 8192;
#[cfg(unix)]
const MAX_IGNORED_MESSAGES: usize = 64;
const KIND_METHOD_CALL: u8 = 1;
const KIND_METHOD_RETURN: u8 = 2;
const KIND_ERROR: u8 = 3;
const KIND_SIGNAL: u8 = 4;
const LITTLE_ENDIAN_CODE: u8 = b'l';
const BIG_ENDIAN_CODE: u8 = b'B';
const PROTOCOL_VERSION: u8 = 1;
const HEADER_PATH: u8 = 1;
const HEADER_INTERFACE: u8 = 2;
const HEADER_MEMBER: u8 = 3;
const HEADER_ERROR_NAME: u8 = 4;
const HEADER_REPLY_SERIAL: u8 = 5;
const HEADER_DESTINATION: u8 = 6;
const HEADER_SENDER: u8 = 7;
const HEADER_SIGNATURE: u8 = 8;
const HEADER_UNIX_FDS: u8 = 9;
const BUS_DESTINATION: &str = "org.freedesktop.DBus";
const BUS_PATH: &str = "/org/freedesktop/DBus";
const BUS_INTERFACE: &str = "org.freedesktop.DBus";
const LOCAL_PATH: &str = "/org/freedesktop/DBus/Local";
const LOCAL_INTERFACE: &str = "org.freedesktop.DBus.Local";
const REQUEST_NAME_FLAGS: u32 = 0x07;

#[derive(Clone, Debug, PartialEq)]
pub enum BusValue {
    Byte(u8),
    Bool(bool),
    I32(i32),
    U32(u32),
    I16(i16),
    U16(u16),
    I64(i64),
    U64(u64),
    Double(f64),
    String(String),
    ObjectPath(String),
    Signature(String),
    ByteArray(Vec<u8>),
    Array { element_signature: String, values: Vec<BusValue> },
    Struct(Vec<BusValue>),
    DictEntry(Box<BusValue>, Box<BusValue>),
    Variant(Box<BusValue>),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BusMessageKind { MethodCall, MethodReturn, Error, Signal, Unknown(u8) }

#[derive(Clone, Debug, PartialEq)]
pub struct BusMessage {
    pub kind: BusMessageKind,
    pub flags: u8,
    pub serial: u32,
    pub reply_serial: Option<u32>,
    pub path: Option<String>,
    pub interface: Option<String>,
    pub member: Option<String>,
    pub destination: Option<String>,
    pub sender: Option<String>,
    pub error_name: Option<String>,
    pub body: Vec<BusValue>,
}

impl std::fmt::Display for BusMessage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "D-Bus message {:?} ({})", self.kind, self.error_name.as_deref().unwrap_or("no error_name"))
    }
}
impl std::error::Error for BusMessage {}

pub(crate) fn remote_bus_error(message: BusMessage) -> ToolkitError {
    ToolkitError::with_source(ErrorDomain::Native, ErrorKind::Native, "desktop bus: remote error", message)
}

pub type DesktopBusError = ToolkitError;
type BusResult<T> = Result<T, DesktopBusError>;

fn proto(msg: &str) -> DesktopBusError { ToolkitError::message(ErrorDomain::Native, ErrorKind::Native, format!("desktop bus: protocol: {msg}")) }
fn limit(msg: &str) -> DesktopBusError { ToolkitError::message(ErrorDomain::Native, ErrorKind::Overflow, format!("desktop bus: limit: {msg}")) }
fn unsup_type(code: u8) -> DesktopBusError { ToolkitError::message(ErrorDomain::Native, ErrorKind::Unsupported, format!("desktop bus: unsupported type: {code:?}")) }
#[cfg(unix)]
fn addr_err(msg: &str) -> DesktopBusError { ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("desktop bus: address: {msg}")) }
#[cfg(unix)]
fn auth_err(msg: impl std::fmt::Debug) -> DesktopBusError { ToolkitError::message(ErrorDomain::Native, ErrorKind::Io, format!("desktop bus: authentication: {msg:?}")) }
#[cfg(unix)]
fn closed_err() -> DesktopBusError { ToolkitError::new(ErrorDomain::Native, ErrorKind::Unavailable, "desktop bus: closed") }
#[cfg(unix)]
fn unsup_addr() -> DesktopBusError { ToolkitError::new(ErrorDomain::Native, ErrorKind::Unsupported, "desktop bus: unsupported address") }
#[cfg(not(unix))]
fn unsup_platform() -> DesktopBusError { ToolkitError::new(ErrorDomain::Native, ErrorKind::Unsupported, "desktop bus: unsupported platform") }

enum WireType {
    Basic(u8),
    Array(Box<WireType>),
    Struct(Vec<WireType>),
    Dict(Box<WireType>, Box<WireType>),
    Variant,
}

impl WireType {
    fn alignment(&self) -> usize {
        match self {
            Self::Basic(b'y' | b'g') | Self::Variant => 1,
            Self::Basic(b'n' | b'q') => ALIGN_HALF_WORD,
            Self::Basic(b'x' | b't' | b'd') | Self::Struct(_) | Self::Dict(_, _) => ALIGN_CONTAINER,
            _ => ALIGN_WORD,
        }
    }
    fn signature(&self, out: &mut String) {
        match self {
            Self::Basic(c) => out.push(*c as char),
            Self::Array(e) => { out.push('a'); e.signature(out); }
            Self::Struct(fs) => { out.push('('); for f in fs { f.signature(out); } out.push(')'); }
            Self::Dict(k, v) => { out.push('{'); k.signature(out); v.signature(out); out.push('}'); }
            Self::Variant => out.push('v'),
        }
    }
}

struct SignatureParser<'a> { bytes: &'a [u8], offset: usize }
impl SignatureParser<'_> {
    fn one(&mut self, dict_ok: bool, arr: usize, strct: usize, depth: usize) -> BusResult<WireType> {
        if depth > MAX_VALUE_DEPTH { return Err(limit("signature recursion")); }
        let code = *self.bytes.get(self.offset).ok_or_else(|| proto("incomplete signature"))?;
        self.offset += 1;
        match code {
            b'y' | b'b' | b'n' | b'q' | b'i' | b'u' | b'x' | b't' | b'd' | b's' | b'o' | b'g' | b'h' => Ok(WireType::Basic(code)),
            b'v' => Ok(WireType::Variant),
            b'a' => {
                if arr == MAX_ARRAY_DEPTH { return Err(limit("array nesting")); }
                Ok(WireType::Array(Box::new(self.one(true, arr + 1, strct, depth + 1)?)))
            }
            b'(' => {
                if strct == MAX_STRUCT_DEPTH { return Err(limit("struct nesting")); }
                let mut fields = Vec::new();
                while self.bytes.get(self.offset) != Some(&b')') {
                    fields.push(self.one(false, arr, strct + 1, depth + 1)?);
                }
                self.offset += 1;
                if fields.is_empty() { return Err(proto("empty struct")); }
                Ok(WireType::Struct(fields))
            }
            b'{' if dict_ok => {
                let k = self.one(false, arr, strct, depth + 1)?;
                if !matches!(k, WireType::Basic(_)) { return Err(proto("nonbasic dict key")); }
                let v = self.one(false, arr, strct, depth + 1)?;
                if self.bytes.get(self.offset) != Some(&b'}') { return Err(proto("dict field count")); }
                self.offset += 1;
                Ok(WireType::Dict(Box::new(k), Box::new(v)))
            }
            _ => Err(proto("invalid signature code")),
        }
    }
}

fn parse_signature(sig: &str, dict_ok: bool) -> BusResult<Vec<WireType>> {
    if sig.len() > MAX_SIGNATURE_BYTES { return Err(limit("signature length")); }
    let mut p = SignatureParser { bytes: sig.as_bytes(), offset: 0 };
    let mut out = Vec::new();
    while p.offset < p.bytes.len() { out.push(p.one(dict_ok, 0, 0, 0)?); }
    Ok(out)
}

fn one_type(sig: &str, dict_ok: bool) -> BusResult<WireType> {
    let mut ts = parse_signature(sig, dict_ok)?;
    if ts.len() != 1 { return Err(proto("one complete type required")); }
    Ok(ts.remove(0))
}

fn text_valid(text: &str) -> BusResult<()> {
    if text.as_bytes().contains(&0) { return Err(proto("embedded NUL")); }
    if text.len() > MAX_DESKTOP_BUS_MESSAGE_BYTES { return Err(limit("string length")); }
    Ok(())
}

fn path_valid(p: &str) -> bool {
    p == "/" || (p.starts_with('/') && p.len() > 1 && p[1..].split('/').all(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')))
}
fn member_valid(m: &str) -> bool {
    !m.is_empty() && m.len() <= MAX_NAME_BYTES && !m.as_bytes()[0].is_ascii_digit() && m.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
fn interface_valid(n: &str) -> bool { n.len() <= MAX_NAME_BYTES && n.contains('.') && n.split('.').all(member_valid) }
fn bus_name_valid(name: &str) -> bool {
    if name.is_empty() || name.len() > MAX_NAME_BYTES { return false; }
    let unique = name.starts_with(':');
    let parts = if unique { &name[1..] } else { name };
    parts.contains('.') && parts.split('.').all(|p| !p.is_empty() && (unique || !p.as_bytes()[0].is_ascii_digit()) && p.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')))
}

fn spend_node(nodes: &mut usize, depth: usize) -> BusResult<()> {
    if depth > MAX_VALUE_DEPTH || *nodes == MAX_DESKTOP_BUS_VALUES { return Err(limit("value count/depth")); }
    *nodes += 1;
    Ok(())
}

fn value_signature(value: &BusValue, dict_ok: bool, nodes: &mut usize, depth: usize) -> BusResult<String> {
    spend_node(nodes, depth)?;
    let sig = match value {
        BusValue::Byte(_) => "y".to_owned(),
        BusValue::Bool(_) => "b".to_owned(),
        BusValue::I32(_) => "i".to_owned(),
        BusValue::U32(_) => "u".to_owned(),
        BusValue::I16(_) => "n".to_owned(),
        BusValue::U16(_) => "q".to_owned(),
        BusValue::I64(_) => "x".to_owned(),
        BusValue::U64(_) => "t".to_owned(),
        BusValue::Double(_) => "d".to_owned(),
        BusValue::String(s) => { text_valid(s)?; "s".to_owned() }
        BusValue::ObjectPath(p) => { if !path_valid(p) { return Err(proto("object path")); } text_valid(p)?; "o".to_owned() }
        BusValue::Signature(s) => { parse_signature(s, false)?; "g".to_owned() }
        BusValue::ByteArray(b) => { if b.len() > MAX_DESKTOP_BUS_MESSAGE_BYTES { return Err(limit("byte array")); } "ay".to_owned() }
        BusValue::Array { element_signature, values } => {
            supported_type(&one_type(element_signature, true)?)?;
            for e in values {
                if value_signature(e, true, nodes, depth + 1)? != *element_signature {
                    return Err(proto("heterogeneous array"));
                }
            }
            format!("a{element_signature}")
        }
        BusValue::Struct(fields) => {
            if fields.is_empty() { return Err(proto("empty struct")); }
            let mut s = String::from("(");
            for f in fields { s.push_str(&value_signature(f, false, nodes, depth + 1)?); }
            s.push(')');
            s
        }
        BusValue::DictEntry(k, v) => {
            if !dict_ok { return Err(proto("dict outside array")); }
            let ks = value_signature(k, false, nodes, depth + 1)?;
            if !matches!(one_type(&ks, false)?, WireType::Basic(_)) { return Err(proto("nonbasic dict key")); }
            format!("{{{}{}}}", ks, value_signature(v, false, nodes, depth + 1)?)
        }
        BusValue::Variant(v) => { one_type(&value_signature(v, false, nodes, depth + 1)?, false)?; "v".to_owned() }
    };
    one_type(&sig, dict_ok)?;
    Ok(sig)
}

impl BusValue {
    pub fn signature(&self) -> BusResult<String> { value_signature(self, false, &mut 0, 0) }
}

#[derive(Clone, Copy)]
enum Endian { Little, Big }
impl Endian {
    fn word(self, b: [u8; 4]) -> u32 { match self { Self::Little => u32::from_le_bytes(b), Self::Big => u32::from_be_bytes(b) } }
    fn half(self, b: [u8; 2]) -> u16 { match self { Self::Little => u16::from_le_bytes(b), Self::Big => u16::from_be_bytes(b) } }
    fn long(self, b: [u8; 8]) -> u64 { match self { Self::Little => u64::from_le_bytes(b), Self::Big => u64::from_be_bytes(b) } }
}

fn padded(offset: usize, align: usize) -> BusResult<usize> {
    offset.checked_add(align - 1).map(|e| e & !(align - 1)).ok_or_else(|| limit("offset overflow"))
}

struct Encoder { bytes: Vec<u8>, nodes: usize }
impl Encoder {
    fn room(&mut self, n: usize) -> BusResult<()> {
        if self.bytes.len().checked_add(n).is_none_or(|t| t > MAX_DESKTOP_BUS_MESSAGE_BYTES) {
            return Err(limit("message length"));
        }
        Ok(())
    }
    fn bytes(&mut self, b: &[u8]) -> BusResult<()> { self.room(b.len())?; self.bytes.extend_from_slice(b); Ok(()) }
    fn align(&mut self, a: usize) -> BusResult<()> {
        let end = padded(self.bytes.len(), a)?;
        self.room(end - self.bytes.len())?;
        self.bytes.resize(end, 0);
        Ok(())
    }
    fn word(&mut self, v: u32) -> BusResult<()> { self.align(ALIGN_WORD)?; self.bytes(&v.to_le_bytes()) }
    fn half(&mut self, v: u16) -> BusResult<()> { self.align(ALIGN_HALF_WORD)?; self.bytes(&v.to_le_bytes()) }
    fn long(&mut self, v: u64) -> BusResult<()> { self.align(ALIGN_CONTAINER)?; self.bytes(&v.to_le_bytes()) }
    fn signature(&mut self, s: &str) -> BusResult<()> {
        parse_signature(s, false)?;
        self.bytes(&[s.len() as u8])?;
        self.bytes(s.as_bytes())?;
        self.bytes(&[0])
    }
    fn string(&mut self, s: &str) -> BusResult<()> {
        text_valid(s)?;
        self.word(s.len() as u32)?;
        self.bytes(s.as_bytes())?;
        self.bytes(&[0])
    }
    fn value(&mut self, value: &BusValue, depth: usize) -> BusResult<()> {
        spend_node(&mut self.nodes, depth)?;
        match value {
            BusValue::Byte(v) => self.bytes(&[*v]),
            BusValue::Bool(v) => self.word(u32::from(*v)),
            BusValue::I32(v) => self.word(*v as u32),
            BusValue::U32(v) => self.word(*v),
            BusValue::I16(v) => self.half(*v as u16),
            BusValue::U16(v) => self.half(*v),
            BusValue::I64(v) => self.long(*v as u64),
            BusValue::U64(v) => self.long(*v),
            BusValue::Double(v) => self.long(v.to_bits()),
            BusValue::String(v) | BusValue::ObjectPath(v) => self.string(v),
            BusValue::Signature(v) => self.signature(v),
            BusValue::ByteArray(v) => { self.word(v.len() as u32)?; self.bytes(v) }
            BusValue::Array { element_signature, values } => {
                let elem = one_type(element_signature, true)?;
                self.align(ALIGN_WORD)?;
                let len_off = self.bytes.len();
                self.word(0)?;
                self.align(elem.alignment())?;
                let start = self.bytes.len();
                for v in values { self.value(v, depth + 1)?; }
                let len = (self.bytes.len() - start) as u32;
                self.bytes[len_off..len_off + ALIGN_WORD].copy_from_slice(&len.to_le_bytes());
                Ok(())
            }
            BusValue::Struct(fs) => { self.align(ALIGN_CONTAINER)?; for f in fs { self.value(f, depth + 1)?; } Ok(()) }
            BusValue::DictEntry(k, v) => { self.align(ALIGN_CONTAINER)?; self.value(k, depth + 1)?; self.value(v, depth + 1) }
            BusValue::Variant(v) => {
                self.signature(&value_signature(v, false, &mut 0, depth + 1)?)?;
                self.value(v, depth + 1)
            }
        }
    }
}

struct Decoder<'a> { bytes: &'a [u8], offset: usize, end: usize, endian: Endian, nodes: usize }
impl<'a> Decoder<'a> {
    fn bytes(&mut self, n: usize) -> BusResult<&'a [u8]> {
        let end = self.offset.checked_add(n).ok_or_else(|| proto("offset overflow"))?;
        if end > self.end { return Err(proto("truncated value")); }
        let out = &self.bytes[self.offset..end];
        self.offset = end;
        Ok(out)
    }
    fn align(&mut self, a: usize) -> BusResult<()> {
        let n = padded(self.offset, a)? - self.offset;
        if self.bytes(n)?.iter().any(|b| *b != 0) { return Err(proto("nonzero padding")); }
        Ok(())
    }
    fn byte(&mut self) -> BusResult<u8> { Ok(self.bytes(1)?[0]) }
    fn word(&mut self) -> BusResult<u32> {
        self.align(ALIGN_WORD)?;
        let b: [u8; 4] = self.bytes(4)?.try_into().map_err(|_| proto("word"))?;
        Ok(self.endian.word(b))
    }
    fn half(&mut self) -> BusResult<u16> {
        let b: [u8; 2] = self.bytes(2)?.try_into().map_err(|_| proto("half word"))?;
        Ok(self.endian.half(b))
    }
    fn long(&mut self) -> BusResult<u64> {
        let b: [u8; 8] = self.bytes(8)?.try_into().map_err(|_| proto("long word"))?;
        Ok(self.endian.long(b))
    }
    fn string(&mut self, sig: bool) -> BusResult<String> {
        let len = if sig { self.byte()? as usize } else { self.word()? as usize };
        let b = self.bytes(len)?;
        if self.byte()? != 0 || b.contains(&0) { return Err(proto("string terminator")); }
        let text = std::str::from_utf8(b).map_err(|_| proto("UTF-8"))?;
        if sig { parse_signature(text, false)?; }
        Ok(text.to_owned())
    }
    fn value(&mut self, kind: &WireType, depth: usize) -> BusResult<BusValue> {
        spend_node(&mut self.nodes, depth)?;
        self.align(kind.alignment())?;
        match kind {
            WireType::Basic(b'y') => Ok(BusValue::Byte(self.byte()?)),
            WireType::Basic(b'b') => match self.word()? { 0 => Ok(BusValue::Bool(false)), 1 => Ok(BusValue::Bool(true)), _ => Err(proto("boolean")) },
            WireType::Basic(b'i') => Ok(BusValue::I32(self.word()? as i32)),
            WireType::Basic(b'u') => Ok(BusValue::U32(self.word()?)),
            WireType::Basic(b'n') => Ok(BusValue::I16(self.half()? as i16)),
            WireType::Basic(b'q') => Ok(BusValue::U16(self.half()?)),
            WireType::Basic(b'x') => Ok(BusValue::I64(self.long()? as i64)),
            WireType::Basic(b't') => Ok(BusValue::U64(self.long()?)),
            WireType::Basic(b'd') => Ok(BusValue::Double(f64::from_bits(self.long()?))),
            WireType::Basic(b's') => Ok(BusValue::String(self.string(false)?)),
            WireType::Basic(b'o') => {
                let p = self.string(false)?;
                if !path_valid(&p) { return Err(proto("object path")); }
                Ok(BusValue::ObjectPath(p))
            }
            WireType::Basic(b'g') => Ok(BusValue::Signature(self.string(true)?)),
            WireType::Basic(c) => Err(unsup_type(*c)),
            WireType::Array(elem) => {
                let len = self.word()? as usize;
                if len > MAX_DESKTOP_BUS_MESSAGE_BYTES { return Err(limit("array length")); }
                self.align(elem.alignment())?;
                let end = self.offset.checked_add(len).ok_or_else(|| proto("array length"))?;
                if end > self.end { return Err(proto("truncated array")); }
                if matches!(**elem, WireType::Basic(b'y')) {
                    return Ok(BusValue::ByteArray(self.bytes(len)?.to_vec()));
                }
                let old_end = std::mem::replace(&mut self.end, end);
                let mut values = Vec::new();
                while self.offset < end { values.push(self.value(elem, depth + 1)?); }
                self.end = old_end;
                let mut element_signature = String::new();
                elem.signature(&mut element_signature);
                Ok(BusValue::Array { element_signature, values })
            }
            WireType::Struct(fs) => Ok(BusValue::Struct(fs.iter().map(|f| self.value(f, depth + 1)).collect::<BusResult<_>>()?)),
            WireType::Dict(k, v) => Ok(BusValue::DictEntry(Box::new(self.value(k, depth + 1)?), Box::new(self.value(v, depth + 1)?))),
            WireType::Variant => {
                let kind = one_type(&self.string(true)?, false)?;
                Ok(BusValue::Variant(Box::new(self.value(&kind, depth + 1)?)))
            }
        }
    }
    fn skip(&mut self, kind: &WireType, depth: usize) -> BusResult<()> {
        if contains_fd(kind) { return Err(unsup_type(b'h')); }
        self.value(kind, depth).map(|_| ())
    }
}

fn supported_type(kind: &WireType) -> BusResult<()> {
    match kind {
        WireType::Basic(b'y' | b'b' | b'n' | b'q' | b'i' | b'u' | b'x' | b't' | b'd' | b's' | b'o' | b'g') | WireType::Variant => Ok(()),
        WireType::Basic(c) => Err(unsup_type(*c)),
        WireType::Array(e) => supported_type(e),
        WireType::Struct(fs) => fs.iter().try_for_each(supported_type),
        WireType::Dict(k, v) => { supported_type(k)?; supported_type(v) }
    }
}

fn contains_fd(kind: &WireType) -> bool {
    match kind {
        WireType::Basic(b'h') => true,
        WireType::Array(e) => contains_fd(e),
        WireType::Struct(fs) => fs.iter().any(contains_fd),
        WireType::Dict(k, v) => contains_fd(k) || contains_fd(v),
        _ => false,
    }
}

impl BusMessageKind {
    fn code(self) -> BusResult<u8> {
        match self {
            Self::MethodCall => Ok(KIND_METHOD_CALL),
            Self::MethodReturn => Ok(KIND_METHOD_RETURN),
            Self::Error => Ok(KIND_ERROR),
            Self::Signal => Ok(KIND_SIGNAL),
            Self::Unknown(_) => Err(proto("outgoing unknown kind")),
        }
    }
    fn from_code(c: u8) -> BusResult<Self> {
        match c {
            0 => Err(proto("zero message kind")),
            KIND_METHOD_CALL => Ok(Self::MethodCall),
            KIND_METHOD_RETURN => Ok(Self::MethodReturn),
            KIND_ERROR => Ok(Self::Error),
            KIND_SIGNAL => Ok(Self::Signal),
            _ => Ok(Self::Unknown(c)),
        }
    }
}

impl BusMessage {
    pub fn new(kind: BusMessageKind, body: Vec<BusValue>) -> Self {
        Self { kind, flags: 0, serial: 0, reply_serial: None, path: None, interface: None, member: None, destination: None, sender: None, error_name: None, body }
    }

    pub fn body_signature(&self) -> BusResult<String> {
        let (mut sig, mut nodes) = (String::new(), 0);
        for v in &self.body {
            sig.push_str(&value_signature(v, false, &mut nodes, 0)?);
            if sig.len() > MAX_SIGNATURE_BYTES { return Err(limit("body signature")); }
        }
        parse_signature(&sig, false)?;
        Ok(sig)
    }

    fn validate_headers(&self, outgoing: bool) -> BusResult<()> {
        if self.serial == 0 || self.reply_serial == Some(0) { return Err(proto("zero serial")); }
        for s in [&self.path, &self.interface, &self.member, &self.destination, &self.sender, &self.error_name].into_iter().flatten() {
            if s.len() > MAX_DESKTOP_BUS_HEADER_BYTES { return Err(limit("header string")); }
            text_valid(s)?;
        }
        if self.path.as_ref().is_some_and(|p| !path_valid(p)) { return Err(proto("header object path")); }
        if self.interface.as_ref().is_some_and(|n| !interface_valid(n)) || self.error_name.as_ref().is_some_and(|n| !interface_valid(n)) {
            return Err(proto("header interface/error name"));
        }
        if self.member.as_ref().is_some_and(|n| !member_valid(n)) { return Err(proto("header member")); }
        if self.destination.as_ref().is_some_and(|n| !bus_name_valid(n)) || self.sender.as_ref().is_some_and(|n| !bus_name_valid(n)) {
            return Err(proto("header bus name"));
        }
        if outgoing && (self.path.as_deref() == Some(LOCAL_PATH) || self.interface.as_deref() == Some(LOCAL_INTERFACE)) {
            return Err(proto("reserved local header"));
        }
        match self.kind {
            BusMessageKind::MethodCall if self.path.is_none() || self.member.is_none() => Err(proto("method-call headers")),
            BusMessageKind::Signal if self.path.is_none() || self.interface.is_none() || self.member.is_none() => Err(proto("signal headers")),
            BusMessageKind::MethodReturn if self.reply_serial.is_none() => Err(proto("method-return headers")),
            BusMessageKind::Error if self.reply_serial.is_none() || self.error_name.is_none() => Err(proto("error headers")),
            _ => Ok(()),
        }
    }

    pub fn encode(&self) -> BusResult<Vec<u8>> {
        self.validate_headers(true)?;
        let signature = self.body_signature()?;
        let mut body = Encoder { bytes: Vec::new(), nodes: 0 };
        for v in &self.body { body.value(v, 0)?; }
        let mut enc = Encoder { bytes: Vec::new(), nodes: 0 };
        enc.bytes(&[LITTLE_ENDIAN_CODE, self.kind.code()?, self.flags, PROTOCOL_VERSION])?;
        enc.word(body.bytes.len() as u32)?;
        enc.word(self.serial)?;
        enc.word(0)?;
        let header_start = enc.bytes.len();
        let fields = [
            (HEADER_PATH, self.path.as_ref().map(|v| BusValue::ObjectPath(v.clone()))),
            (HEADER_INTERFACE, self.interface.as_ref().map(|v| BusValue::String(v.clone()))),
            (HEADER_MEMBER, self.member.as_ref().map(|v| BusValue::String(v.clone()))),
            (HEADER_ERROR_NAME, self.error_name.as_ref().map(|v| BusValue::String(v.clone()))),
            (HEADER_REPLY_SERIAL, self.reply_serial.map(BusValue::U32)),
            (HEADER_DESTINATION, self.destination.as_ref().map(|v| BusValue::String(v.clone()))),
            (HEADER_SENDER, self.sender.as_ref().map(|v| BusValue::String(v.clone()))),
            (HEADER_SIGNATURE, (!signature.is_empty()).then(|| BusValue::Signature(signature))),
        ];
        for (code, val) in fields {
            if let Some(val) = val {
                enc.align(ALIGN_CONTAINER)?;
                enc.bytes(&[code])?;
                enc.value(&BusValue::Variant(Box::new(val)), 0)?;
            }
        }
        let header_len = (enc.bytes.len() - header_start) as u32;
        if header_len as usize > MAX_DESKTOP_BUS_HEADER_BYTES { return Err(limit("header length")); }
        if enc.nodes + body.nodes > MAX_DESKTOP_BUS_VALUES { return Err(limit("message value count")); }
        enc.bytes[FIXED_HEADER_BYTES - ALIGN_WORD..FIXED_HEADER_BYTES].copy_from_slice(&header_len.to_le_bytes());
        enc.align(ALIGN_CONTAINER)?;
        enc.bytes(&body.bytes)?;
        Ok(enc.bytes)
    }

    pub fn decode(bytes: &[u8]) -> BusResult<Self> { decode_frame(bytes).map(|(m, _)| m) }
}

fn frame_layout(bytes: &[u8]) -> BusResult<(Endian, usize, usize)> {
    if bytes.len() < FIXED_HEADER_BYTES { return Err(proto("fixed header truncated")); }
    let endian = match bytes[0] { LITTLE_ENDIAN_CODE => Endian::Little, BIG_ENDIAN_CODE => Endian::Big, _ => return Err(proto("byte order")) };
    if bytes[3] != PROTOCOL_VERSION { return Err(proto("protocol version")); }
    let body = endian.word(bytes[4..8].try_into().map_err(|_| proto("body length"))?) as usize;
    let headers = endian.word(bytes[12..16].try_into().map_err(|_| proto("header length"))?) as usize;
    if headers > MAX_DESKTOP_BUS_HEADER_BYTES { return Err(limit("header length")); }
    let header_end = FIXED_HEADER_BYTES.checked_add(headers).ok_or_else(|| limit("header length"))?;
    let total = padded(header_end, ALIGN_CONTAINER)?.checked_add(body).ok_or_else(|| limit("message length"))?;
    if total > MAX_DESKTOP_BUS_MESSAGE_BYTES { return Err(limit("message length")); }
    Ok((endian, header_end, total))
}

fn decode_frame(bytes: &[u8]) -> BusResult<(BusMessage, usize)> {
    let (endian, header_end, total) = frame_layout(bytes)?;
    if bytes.len() != total { return Err(proto("frame length")); }
    let kind = BusMessageKind::from_code(bytes[1])?;
    let mut dec = Decoder { bytes, offset: 8, end: header_end, endian, nodes: 0 };
    let serial = dec.word()?;
    dec.offset = FIXED_HEADER_BYTES;
    let mut msg = BusMessage::new(kind, Vec::new());
    msg.serial = serial;
    msg.flags = bytes[2];
    let mut seen = [false; 256];
    let mut sig = String::new();
    while dec.offset < header_end {
        dec.align(ALIGN_CONTAINER)?;
        let code = dec.byte()?;
        if code == 0 || seen[code as usize] { return Err(proto("duplicate/zero header field")); }
        seen[code as usize] = true;
        let vk = one_type(&dec.string(true)?, false)?;
        let expected = match code {
            HEADER_PATH => Some(b'o'),
            HEADER_INTERFACE | HEADER_MEMBER | HEADER_ERROR_NAME | HEADER_DESTINATION | HEADER_SENDER => Some(b's'),
            HEADER_SIGNATURE => Some(b'g'),
            HEADER_REPLY_SERIAL | HEADER_UNIX_FDS => Some(b'u'),
            _ => None,
        };
        let Some(expected) = expected else { dec.skip(&vk, 0)?; continue; };
        if !matches!(vk, WireType::Basic(a) if a == expected) { return Err(proto("header field type")); }
        match (code, dec.value(&vk, 0)?) {
            (HEADER_PATH, BusValue::ObjectPath(v)) => msg.path = Some(v),
            (HEADER_INTERFACE, BusValue::String(v)) => msg.interface = Some(v),
            (HEADER_MEMBER, BusValue::String(v)) => msg.member = Some(v),
            (HEADER_ERROR_NAME, BusValue::String(v)) => msg.error_name = Some(v),
            (HEADER_DESTINATION, BusValue::String(v)) => msg.destination = Some(v),
            (HEADER_SENDER, BusValue::String(v)) => msg.sender = Some(v),
            (HEADER_SIGNATURE, BusValue::Signature(v)) => sig = v,
            (HEADER_REPLY_SERIAL, BusValue::U32(v)) => msg.reply_serial = Some(v),
            (HEADER_UNIX_FDS, BusValue::U32(0)) => {}
            (HEADER_UNIX_FDS, BusValue::U32(_)) => return Err(unsup_type(b'h')),
            _ => return Err(proto("header field value")),
        }
    }
    dec.end = total;
    dec.align(ALIGN_CONTAINER)?;
    for k in parse_signature(&sig, false)? {
        if matches!(msg.kind, BusMessageKind::Unknown(_)) { dec.skip(&k, 0)?; }
        else { supported_type(&k)?; msg.body.push(dec.value(&k, 0)?); }
    }
    if dec.offset != total { return Err(proto("body signature/length")); }
    msg.validate_headers(false)?;
    Ok((msg, dec.nodes))
}

struct PendingMessage { message: BusMessage, bytes: usize, nodes: usize }

pub struct DesktopBusConnection {
    #[cfg(unix)]
    stream: Option<UnixStream>,
    #[cfg(unix)]
    input: Vec<u8>,
    pending: VecDeque<PendingMessage>,
    pending_bytes: usize,
    pending_nodes: usize,
    #[cfg(unix)]
    next_serial: Option<u32>,
    unique_name: String,
}

impl std::fmt::Debug for DesktopBusConnection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DesktopBusConnection").field("unique_name", &self.unique_name).field("pending_messages", &self.pending.len()).finish_non_exhaustive()
    }
}

impl DesktopBusConnection {
    pub fn connect_session() -> BusResult<Self> {
        #[cfg(not(unix))] { Err(unsup_platform()) }
        #[cfg(unix)] {
            if let Ok(addr) = std::env::var("DBUS_SESSION_BUS_ADDRESS") {
                if !addr.trim().is_empty() { return Self::connect_address_list(&addr); }
            }
            if let Ok(dir) = std::env::var("XDG_RUNTIME_DIR") {
                let p = std::path::Path::new(&dir).join("bus");
                if p.exists() { return Self::connect_address_list(&format!("unix:path={}", p.to_string_lossy())); }
            }
            Err(addr_err("DBUS_SESSION_BUS_ADDRESS absent and $XDG_RUNTIME_DIR/bus not found"))
        }
    }

    pub fn connect_address(address: &str) -> BusResult<Self> {
        #[cfg(not(unix))] { let _ = address; Err(unsup_platform()) }
        #[cfg(unix)] { Self::connect_address_list(address) }
    }

    pub fn connect_system() -> BusResult<Self> {
        #[cfg(not(unix))] { Err(unsup_platform()) }
        #[cfg(unix)] {
            let addr = std::env::var("DBUS_SYSTEM_BUS_ADDRESS").ok().filter(|a| !a.is_empty())
                .unwrap_or_else(|| SYSTEM_BUS_DEFAULT_ADDRESS.to_owned());
            Self::connect_address_list(&addr)
        }
    }

    #[cfg(unix)]
    fn connect_address_list(address: &str) -> BusResult<Self> {
        if address.is_empty() || address.len() > MAX_ADDRESS_BYTES { return Err(addr_err("bus address length")); }
        let alts: Vec<_> = address.split(';').collect();
        if alts.len() > MAX_ADDRESS_ALTERNATIVES { return Err(limit("address alternatives")); }
        let deadline = Instant::now() + DESKTOP_BUS_TIMEOUT;
        let mut last = unsup_addr();
        for alt in alts {
            if Instant::now() >= deadline { return Err(timeout(None, false)); }
            let (mut stream, guid) = match connect_address(alt) { Ok(r) => r, Err(e) => { last = e; continue; } };
            if let Err(e) = authenticate(&mut stream, deadline, guid.as_deref()) { last = e; continue; }
            let mut conn = Self {
                stream: Some(stream), input: Vec::new(), pending: VecDeque::new(),
                pending_bytes: 0, pending_nodes: 0, next_serial: Some(1), unique_name: String::new(),
            };
            let rem = deadline.saturating_duration_since(Instant::now());
            let hello = expect_return(conn.call_timeout(BUS_DESTINATION, BUS_PATH, BUS_INTERFACE, "Hello", Vec::new(), rem)?)?;
            match hello.body.as_slice() {
                [BusValue::String(name)] if name.starts_with(':') && bus_name_valid(name) => {
                    conn.unique_name = name.clone();
                    return Ok(conn);
                }
                _ => return Err(proto("Hello unique name")),
            }
        }
        Err(last)
    }

    pub fn unique_name(&self) -> &str { &self.unique_name }

    pub fn take_pending(&mut self) -> Vec<BusMessage> {
        self.pending_bytes = 0;
        self.pending_nodes = 0;
        self.pending.drain(..).map(|p| p.message).collect()
    }

    pub fn send(&mut self, message: BusMessage) -> BusResult<u32> {
        self.send_deadline(message, Instant::now() + DESKTOP_BUS_TIMEOUT)
    }

    #[allow(unused_mut)]
    fn send_deadline(&mut self, mut message: BusMessage, deadline: Instant) -> BusResult<u32> {
        #[cfg(not(unix))] { let _ = (message, deadline); Err(unsup_platform()) }
        #[cfg(unix)] {
            if self.stream.is_none() { return Err(closed_err()); }
            let serial = self.next_serial.ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "desktop bus: serial exhausted"))?;
            message.serial = serial;
            message.sender = None;
            let bytes = message.encode()?;
            self.next_serial = serial.checked_add(1);
            if let Err(e) = write_deadline(self.stream.as_mut().expect("checked"), &bytes, deadline, Some(serial)) {
                self.stream.take();
                return Err(e);
            }
            Ok(serial)
        }
    }

    pub fn call(&mut self, destination: &str, path: &str, interface: &str, member: &str, body: Vec<BusValue>) -> BusResult<BusMessage> {
        self.call_timeout(destination, path, interface, member, body, DESKTOP_BUS_TIMEOUT)
    }

    pub fn call_timeout(
        &mut self, destination: &str, path: &str, interface: &str, member: &str, body: Vec<BusValue>, dur: Duration,
    ) -> BusResult<BusMessage> {
        let deadline = operation_deadline(dur)?;
        if dur.is_zero() { return Err(timeout(None, false)); }
        if !bus_name_valid(destination) { return Err(proto("destination name")); }
        let owner;
        let dest = if destination != BUS_DESTINATION && !destination.starts_with(':') {
            let m = expect_return(self.call_deadline(
                BUS_DESTINATION, BUS_PATH, BUS_INTERFACE, "GetNameOwner", vec![BusValue::String(destination.to_owned())], deadline,
            )?)?;
            owner = owner_reply(&m)?;
            owner.as_str()
        } else { destination };
        self.call_deadline(dest, path, interface, member, body, deadline)
    }

    fn call_deadline(
        &mut self, destination: &str, path: &str, interface: &str, member: &str, body: Vec<BusValue>, deadline: Instant,
    ) -> BusResult<BusMessage> {
        let mut req = BusMessage::new(BusMessageKind::MethodCall, body);
        req.destination = Some(destination.to_owned());
        req.path = Some(path.to_owned());
        req.interface = Some(interface.to_owned());
        req.member = Some(member.to_owned());
        let serial = self.send_deadline(req, deadline)?;
        loop {
            if Instant::now() >= deadline { return Err(timeout(Some(serial), true)); }
            let Some(pending) = self.read_message(deadline, false).map_err(|c| awaiting_reply_error(serial, c))? else {
                return Err(timeout(Some(serial), true));
            };
            let m = &pending.message;
            let matches_reply = matches!(m.kind, BusMessageKind::MethodReturn | BusMessageKind::Error)
                && m.reply_serial == Some(serial)
                && (self.unique_name.is_empty() || m.destination.as_deref() == Some(self.unique_name.as_str()))
                && (m.sender.as_deref() == Some(destination)
                    || (destination != BUS_DESTINATION && m.kind == BusMessageKind::Error && m.sender.as_deref() == Some(BUS_DESTINATION)));
            if matches_reply { return Ok(pending.message); }
            self.queue_pending(pending).map_err(|c| awaiting_reply_error(serial, c))?;
        }
    }

    fn queue_pending(&mut self, p: PendingMessage) -> BusResult<()> {
        let (bytes, nodes) = (self.pending_bytes.checked_add(p.bytes), self.pending_nodes.checked_add(p.nodes));
        if self.pending.len() == MAX_DESKTOP_BUS_PENDING_MESSAGES
            || bytes.is_none_or(|c| c > MAX_DESKTOP_BUS_PENDING_BYTES)
            || nodes.is_none_or(|c| c > MAX_DESKTOP_BUS_VALUES)
        {
            return Err(ToolkitError::message(ErrorDomain::Native, ErrorKind::Overflow, format!("desktop bus: pending overflow: {:?}", Box::new(p.message))));
        }
        self.pending_bytes = bytes.expect("checked");
        self.pending_nodes = nodes.expect("checked");
        self.pending.push_back(p);
        Ok(())
    }

    pub fn receive(&mut self, dur: Duration) -> BusResult<Option<BusMessage>> {
        let deadline = operation_deadline(dur)?;
        if let Some(p) = self.pending.pop_front() {
            self.pending_bytes -= p.bytes;
            self.pending_nodes -= p.nodes;
            return Ok(Some(p.message));
        }
        self.read_message(deadline, dur.is_zero()).map(|m| m.map(|p| p.message))
    }

    fn read_message(&mut self, deadline: Instant, immediate: bool) -> BusResult<Option<PendingMessage>> {
        #[cfg(not(unix))] { let _ = (deadline, immediate); Err(unsup_platform()) }
        #[cfg(unix)] {
            let stream = self.stream.as_mut().ok_or_else(closed_err)?;
            if immediate { stream.set_nonblocking(true).map_err(ToolkitError::from)?; }
            let result = read_framed(stream, &mut self.input, deadline, immediate);
            if immediate {
                if let Err(s) = stream.set_nonblocking(false) { self.stream.take(); return Err(ToolkitError::from(s)); }
            }
            if result.is_err() { self.stream.take(); }
            result
        }
    }

    pub fn reply(&mut self, request: &BusMessage, body: Vec<BusValue>) -> BusResult<u32> {
        let m = response(request, BusMessageKind::MethodReturn, body)?;
        self.send(m)
    }
    pub fn reply_error(&mut self, request: &BusMessage, error_name: &str, body: Vec<BusValue>) -> BusResult<u32> {
        let mut m = response(request, BusMessageKind::Error, body)?;
        m.error_name = Some(error_name.to_owned());
        self.send(m)
    }
    pub fn signal(&mut self, path: &str, interface: &str, member: &str, body: Vec<BusValue>) -> BusResult<u32> {
        let mut m = BusMessage::new(BusMessageKind::Signal, body);
        m.path = Some(path.to_owned());
        m.interface = Some(interface.to_owned());
        m.member = Some(member.to_owned());
        self.send(m)
    }

    pub fn request_name(&mut self, name: &str, flags: u32) -> BusResult<u32> {
        if !bus_name_valid(name) || name.starts_with(':') || flags & !REQUEST_NAME_FLAGS != 0 {
            return Err(proto("RequestName arguments"));
        }
        let m = expect_return(self.call(
            BUS_DESTINATION, BUS_PATH, BUS_INTERFACE, "RequestName", vec![BusValue::String(name.to_owned()), BusValue::U32(flags)],
        )?)?;
        match m.body.as_slice() {
            [BusValue::U32(r)] if (1..=4).contains(r) => Ok(*r),
            _ => Err(proto("RequestName result")),
        }
    }

    pub fn add_match(&mut self, rule: &str) -> BusResult<()> {
        if rule.len() > MAX_MATCH_RULE_BYTES { return Err(limit("match rule length")); }
        let m = expect_return(self.call(
            BUS_DESTINATION, BUS_PATH, BUS_INTERFACE, "AddMatch", vec![BusValue::String(rule.to_owned())],
        )?)?;
        if !m.body.is_empty() { return Err(proto("AddMatch result")); }
        Ok(())
    }

    pub fn get_name_owner(&mut self, name: &str) -> BusResult<String> {
        if !bus_name_valid(name) { return Err(proto("owner-query name")); }
        let m = expect_return(self.call(
            BUS_DESTINATION, BUS_PATH, BUS_INTERFACE, "GetNameOwner", vec![BusValue::String(name.to_owned())],
        )?)?;
        owner_reply(&m)
    }
}

fn operation_deadline(dur: Duration) -> BusResult<Instant> {
    if dur > MAX_DESKTOP_BUS_TIMEOUT { return Err(limit("operation timeout")); }
    Instant::now().checked_add(dur).ok_or_else(|| limit("deadline overflow"))
}

fn timeout(serial: Option<u32>, effect_indeterminate: bool) -> DesktopBusError {
    ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("desktop bus: timeout (serial={serial:?}, effect_indeterminate={effect_indeterminate:?})"))
}

fn awaiting_reply_error(serial: u32, cause: DesktopBusError) -> DesktopBusError {
    if let Some(io_err) = cause.io_error() {
        return ToolkitError::with_source(
            ErrorDomain::Native, cause.kind(), "desktop bus: io (effect_indeterminate=true)",
            std::io::Error::new(io_err.kind(), io_err.to_string()),
        );
    }
    if cause.has_tag("desktop bus: timeout") { return timeout(Some(serial), true); }
    ToolkitError::message(ErrorDomain::Native, ErrorKind::Native, format!("desktop bus: reply uncertain (serial={serial}, cause={cause:?})"))
}

fn expect_return(m: BusMessage) -> BusResult<BusMessage> {
    match m.kind {
        BusMessageKind::MethodReturn => Ok(m),
        BusMessageKind::Error => Err(remote_bus_error(m)),
        _ => Err(proto("expected method return")),
    }
}

fn owner_reply(m: &BusMessage) -> BusResult<String> {
    match m.body.as_slice() {
        [BusValue::String(n)] if n.starts_with(':') && bus_name_valid(n) => Ok(n.clone()),
        _ => Err(proto("GetNameOwner result")),
    }
}

fn response(req: &BusMessage, kind: BusMessageKind, body: Vec<BusValue>) -> BusResult<BusMessage> {
    if req.kind != BusMessageKind::MethodCall || req.flags & BUS_NO_REPLY_EXPECTED != 0 || req.serial == 0 {
        return Err(proto("request does not permit reply"));
    }
    let sender = req.sender.as_ref()
        .filter(|n| bus_name_valid(n) && (n.starts_with(':') || n.as_str() == BUS_DESTINATION))
        .ok_or_else(|| proto("request source identity"))?;
    let mut m = BusMessage::new(kind, body);
    m.reply_serial = Some(req.serial);
    m.destination = Some(sender.clone());
    Ok(m)
}

#[cfg(unix)]
fn connect_address(address: &str) -> BusResult<(UnixStream, Option<String>)> {
    use std::os::unix::ffi::OsStrExt;
    let fields = address.strip_prefix("unix:").ok_or_else(unsup_addr)?;
    let (mut path, mut abs, mut guid, mut seen) = (None, None, None, Vec::new());
    for field in fields.split(',') {
        let (k, v) = field.split_once('=').ok_or_else(|| addr_err("address field"))?;
        if k.is_empty() || seen.contains(&k) { return Err(addr_err("duplicate/empty address key")); }
        seen.push(k);
        let v = address_value(v)?;
        match k {
            "path" => path = Some(v),
            "abstract" => abs = Some(v),
            "guid" => {
                let s = String::from_utf8(v).map_err(|_| addr_err("GUID text"))?;
                if !valid_guid(&s) { return Err(addr_err("GUID")); }
                guid = Some(s);
            }
            "dir" | "tmpdir" | "runtime" => return Err(unsup_addr()),
            _ => {}
        }
    }
    let stream = match (path, abs) {
        (Some(p), None) if !p.is_empty() && !p.contains(&0) => UnixStream::connect(std::ffi::OsStr::from_bytes(&p))?,
        (None, Some(name)) if !name.is_empty() && !name.contains(&0) => {
            #[cfg(target_os = "linux")] {
                use std::os::linux::net::SocketAddrExt;
                UnixStream::connect_addr(&std::os::unix::net::SocketAddr::from_abstract_name(name)?)?
            }
            #[cfg(not(target_os = "linux"))] { return Err(unsup_addr()); }
        }
        _ => return Err(addr_err("exactly one nonempty Unix endpoint required")),
    };
    Ok((stream, guid))
}

#[cfg(unix)]
fn address_value(value: &str) -> BusResult<Vec<u8>> {
    let (b, mut out, mut i) = (value.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        if b[i] == b'%' {
            let pair = b.get(i + 1..i + 3).ok_or_else(|| addr_err("percent escape"))?;
            let hi = (pair[0] as char).to_digit(16).ok_or_else(|| addr_err("percent escape"))?;
            let lo = (pair[1] as char).to_digit(16).ok_or_else(|| addr_err("percent escape"))?;
            out.push((hi * 16 + lo) as u8);
            i += 3;
        } else if b[i].is_ascii_alphanumeric() || matches!(b[i], b'-' | b'_' | b'/' | b'.' | b'*') {
            out.push(b[i]);
            i += 1;
        } else {
            return Err(addr_err("unescaped address byte"));
        }
    }
    Ok(out)
}

#[cfg(unix)]
fn valid_guid(g: &str) -> bool { g.len() == GUID_BYTES && g.bytes().all(|b| b.is_ascii_hexdigit()) }

#[cfg(unix)]
fn authenticate(stream: &mut UnixStream, deadline: Instant, expected_guid: Option<&str>) -> BusResult<()> {
    write_deadline(stream, b"\0AUTH EXTERNAL\r\n", deadline, None)?;
    let mut line = auth_line(stream, deadline)?;
    if line == "DATA" || line == "DATA " {
        write_deadline(stream, b"DATA\r\n", deadline, None)?;
        line = auth_line(stream, deadline)?;
    }
    let guid = line.strip_prefix("OK ").filter(|g| valid_guid(g)).ok_or_else(|| auth_err(&line))?;
    if expected_guid.is_some_and(|e| !e.eq_ignore_ascii_case(guid)) {
        return Err(auth_err("server GUID differs from explicit address"));
    }
    write_deadline(stream, b"BEGIN\r\n", deadline, None)
}

#[cfg(unix)]
fn auth_line(stream: &mut UnixStream, deadline: Instant) -> BusResult<String> {
    let mut line = Vec::new();
    while line.len() < MAX_AUTH_LINE_BYTES {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() { return Err(timeout(None, false)); }
        stream.set_read_timeout(Some(left))?;
        let mut byte = [0];
        match stream.read(&mut byte) {
            Ok(0) => return Err(closed_err()),
            Ok(_) => {
                if byte[0] == 0 || !byte[0].is_ascii() { return Err(auth_err("non-ASCII auth line")); }
                line.push(byte[0]);
                if byte[0] == b'\n' {
                    if !line.ends_with(b"\r\n") { return Err(auth_err("auth line ending")); }
                    line.truncate(line.len() - 2);
                    return String::from_utf8(line).map_err(|_| auth_err("auth text"));
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => return Err(timeout(None, false)),
            Err(e) => return Err(e.into()),
        }
    }
    Err(limit("auth line length"))
}

#[cfg(unix)]
fn write_deadline(stream: &mut UnixStream, bytes: &[u8], deadline: Instant, serial: Option<u32>) -> BusResult<()> {
    let mut written = 0;
    let io_err = |src: std::io::Error, indet: bool| {
        ToolkitError::message(ErrorDomain::Native, ErrorKind::Io, format!("desktop bus: io (source={src:?}, effect_indeterminate={indet:?})"))
    };
    while written < bytes.len() {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() { return Err(timeout(serial, written != 0)); }
        stream.set_write_timeout(Some(left)).map_err(|s| io_err(s, written != 0))?;
        match stream.write(&bytes[written..]) {
            Ok(0) => return Err(io_err(std::io::Error::new(std::io::ErrorKind::WriteZero, "D-Bus write returned zero"), written != 0)),
            Ok(n) => written += n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => return Err(timeout(serial, written != 0)),
            Err(s) => return Err(io_err(s, written != 0)),
        }
    }
    Ok(())
}

#[cfg(unix)]
fn read_framed(stream: &mut UnixStream, input: &mut Vec<u8>, deadline: Instant, immediate: bool) -> BusResult<Option<PendingMessage>> {
    let (mut ignored, mut immediate_reads) = (0, 0);
    loop {
        let desired = if input.len() < FIXED_HEADER_BYTES { FIXED_HEADER_BYTES } else { frame_layout(input)?.2 };
        if input.len() == desired && desired >= FIXED_HEADER_BYTES {
            let (message, nodes) = decode_frame(input)?;
            let bytes = input.len();
            input.clear();
            if !matches!(message.kind, BusMessageKind::Unknown(_)) {
                return Ok(Some(PendingMessage { message, bytes, nodes }));
            }
            ignored += 1;
            if ignored == MAX_IGNORED_MESSAGES {
                return if immediate { Ok(None) } else { Err(limit("ignored message budget")) };
            }
            continue;
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if !immediate && left.is_zero() { return Ok(None); }
        if immediate {
            if immediate_reads == MAX_DESKTOP_BUS_IMMEDIATE_READS { return Ok(None); }
            immediate_reads += 1;
        } else {
            stream.set_read_timeout(Some(left))?;
        }
        let wanted = (desired - input.len()).min(IO_CHUNK_BYTES);
        let mut scratch = [0; IO_CHUNK_BYTES];
        match stream.read(&mut scratch[..wanted]) {
            Ok(0) => return Err(closed_err()),
            Ok(n) => input.extend_from_slice(&scratch[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => return Ok(None),
            Err(e) => return Err(e.into()),
        }
    }
}

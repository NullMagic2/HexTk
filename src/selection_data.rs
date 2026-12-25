//! Selection payloads, text/compound-text/URI/image conversions, and target negotiation.

use crate::color::RgbProfile;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::PixelDimensions;
use crate::png::{EncodedPng, PngDecodeOptions, PngEncodeOptions, encode_png_rgba};
use crate::surface::RgbaPixel;
use std::cell::RefCell;
use std::fmt;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

pub(crate) const SELECTION_UTF8: &str = "UTF8_STRING";
pub(crate) const SELECTION_STRING: &str = "STRING";
pub(crate) const SELECTION_TEXT: &str = "TEXT";
pub(crate) const SELECTION_COMPOUND_TEXT: &str = "COMPOUND_TEXT";
pub(crate) const SELECTION_TEXT_PLAIN: &str = "text/plain";
pub(crate) const SELECTION_TEXT_UTF8: &str = "text/plain;charset=utf-8";
pub(crate) const TEXT_ENCODING_TARGETS: [&str; 6] = [
    SELECTION_UTF8, SELECTION_COMPOUND_TEXT, SELECTION_TEXT,
    SELECTION_STRING, SELECTION_TEXT_UTF8, SELECTION_TEXT_PLAIN,
];
pub(crate) const SELECTION_URI_LIST: &str = "text/uri-list";
pub(crate) const SELECTION_ATOM: &str = "ATOM";
pub(crate) const SELECTION_PNG: &str = "image/png";
pub(crate) const SELECTION_PORTAL_FILETRANSFER: &str = "application/vnd.portal.filetransfer";
pub(crate) const SELECTION_PORTAL_FILES: &str = "application/vnd.portal.files";

const TEXT_TARGET_PREFIX: [&str; 5] = [
    SELECTION_UTF8, SELECTION_COMPOUND_TEXT, SELECTION_TEXT, SELECTION_STRING, SELECTION_TEXT_UTF8,
];
const URI_TARGETS: [&str; 3] = [
    SELECTION_URI_LIST, SELECTION_PORTAL_FILETRANSFER, SELECTION_PORTAL_FILES,
];
const LOCALE_TEXT_PREFIX: &str = "text/plain;charset=";
const COMPOUND_UTF8_START: &[u8] = b"\x1b%G";
const COMPOUND_UTF8_RETURN: &[u8] = b"\x1b%@";
const COMPOUND_ASCII_DESIGNATION: &[u8] = b"\x1b(B";
const COMPOUND_LATIN1_DESIGNATION: &[u8] = b"\x1b-A";
const COMPOUND_ISO8859_WIDTH: usize = 96;

fn sel_err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Native, kind, msg)
}

fn decode_b64_u16(b64: &str) -> Vec<u16> {
    let val = |b: u8| -> u32 {
        match b {
            b'A'..=b'Z' => (b - b'A') as u32,
            b'a'..=b'z' => (b - b'a' + 26) as u32,
            b'0'..=b'9' => (b - b'0' + 52) as u32,
            b'+' => 62,
            b'/' => 63,
            _ => 0,
        }
    };
    let mut bytes = Vec::with_capacity(b64.len() * 3 / 4);
    for chunk in b64.as_bytes().chunks_exact(4) {
        let n = (val(chunk[0]) << 18) | (val(chunk[1]) << 12) | (val(chunk[2]) << 6) | val(chunk[3]);
        bytes.push((n >> 16) as u8);
        if chunk[2] != b'=' { bytes.push((n >> 8) as u8); }
        if chunk[3] != b'=' { bytes.push(n as u8); }
    }
    bytes.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect()
}

struct CompoundTables {
    big5_e0: Vec<u16>,
    big5_e1: Vec<u16>,
    iso8859: Vec<u16>,
}

fn compound_tables() -> &'static CompoundTables {
    static TABLES: OnceLock<CompoundTables> = OnceLock::new();
    TABLES.get_or_init(|| CompoundTables {
        big5_e0: decode_b64_u16(COMPOUND_BIG5_E0_B64),
        big5_e1: decode_b64_u16(COMPOUND_BIG5_E1_B64),
        iso8859: decode_b64_u16(COMPOUND_ISO8859_B64),
    })
}

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct SelectionUriService;

impl SelectionUriService {
    pub fn new() -> Self { Self }
}

#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SelectionTarget(String);

impl SelectionTarget {
    pub fn new(name: &str) -> Result<Self, ToolkitError> {
        if name.is_empty() || name.contains('\0') {
            return Err(sel_err(ErrorKind::InvalidArgument, "selection data: invalid target"));
        }
        Ok(Self(name.to_owned()))
    }

    pub fn name(&self) -> &str { &self.0 }
}

#[derive(Clone, Debug)]
pub(crate) struct SelectionTextLocale(Arc<Mutex<SelectionTextLocaleState>>);

#[derive(Debug)]
struct SelectionTextLocaleState {
    charset_target: Option<SelectionTarget>,
    is_utf8: bool,
    initialized_target: Option<SelectionTarget>,
    runtime: Option<crate::localization::RuntimeCharset>,
    error: Option<crate::localization::LocaleError>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SelectionTextLocaleSnapshot {
    pub charset_target: SelectionTarget,
    pub is_utf8: bool,
    pub initialized_target: SelectionTarget,
}

impl SelectionTextLocaleSnapshot {
    fn advertised_locale_target(&self) -> Option<&SelectionTarget> {
        (!self.is_utf8).then_some(&self.initialized_target)
    }
}

impl Default for SelectionTextLocale {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(SelectionTextLocaleState {
            charset_target: None,
            is_utf8: false,
            initialized_target: None,
            runtime: Some(crate::localization::RuntimeCharset::default()),
            error: None,
        })))
    }
}

impl SelectionTextLocale {
    fn state(&self) -> MutexGuard<'_, SelectionTextLocaleState> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn snapshot(&self) -> Result<SelectionTextLocaleSnapshot, ToolkitError> {
        let runtime = self.state().runtime.clone();
        let resolved = runtime.as_ref().map(|r| r.current());
        let mut state = self.state();
        let current = state.runtime.as_ref().zip(runtime.as_ref()).is_some_and(|(a, b)| a.shares_authority(b));
        match resolved {
            Some(Ok(r)) if current => {
                state.charset_target = Some(locale_target_for_charset(&r.charset)?);
                state.is_utf8 = r.is_utf8;
                state.error = None;
            }
            Some(Err(e)) if current => {
                state.error = Some(e);
                return Err(sel_err(ErrorKind::Unavailable, "selection data: locale unavailable"));
            }
            _ => {}
        }
        let charset_target = state
            .charset_target
            .clone()
            .ok_or_else(|| sel_err(ErrorKind::Unavailable, "selection data: locale unavailable"))?;
        let initialized_target = state.initialized_target.get_or_insert_with(|| charset_target.clone()).clone();
        Ok(SelectionTextLocaleSnapshot { charset_target, is_utf8: state.is_utf8, initialized_target })
    }
}

fn locale_target_for_charset(charset: &str) -> Result<SelectionTarget, ToolkitError> {
    if charset.is_empty() || charset.contains('\0') {
        return Err(sel_err(ErrorKind::InvalidArgument, "selection data: invalid target"));
    }
    Ok(SelectionTarget(format!("{LOCALE_TEXT_PREFIX}{charset}")))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SelectionFormat { Bits8, Bits16, Bits32 }

impl SelectionFormat {
    pub const fn bits(self) -> u8 {
        match self { Self::Bits8 => 8, Self::Bits16 => 16, Self::Bits32 => 32 }
    }
    pub const fn bytes(self) -> usize { self.bits() as usize / 8 }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SelectionByteOrder { Little, Big }

#[derive(Clone, Debug)]
struct Payload {
    data_type: SelectionTarget,
    format: SelectionFormat,
    storage: Vec<u8>,
    length: i32,
}

#[derive(Clone, Debug)]
pub struct SelectionData {
    selection: SelectionTarget,
    target: SelectionTarget,
    payload: Option<Payload>,
}

impl SelectionData {
    pub fn new(selection: SelectionTarget, target: SelectionTarget) -> Self {
        Self { selection, target, payload: None }
    }

    pub fn selection(&self) -> &SelectionTarget { &self.selection }
    pub fn target(&self) -> &SelectionTarget { &self.target }
    pub fn data_type(&self) -> Option<&SelectionTarget> { self.payload.as_ref().map(|p| &p.data_type) }
    pub fn format(&self) -> Option<SelectionFormat> { self.payload.as_ref().map(|p| p.format) }
    pub fn data(&self) -> Option<&[u8]> {
        self.payload.as_ref().filter(|p| p.length >= 0).map(|p| &p.storage[..p.length as usize])
    }
    pub fn length(&self) -> Option<usize> { self.data().map(<[u8]>::len) }
    pub fn get_length(&self) -> i32 { self.payload.as_ref().map_or(-1, |p| p.length) }
    pub fn clear(&mut self) { self.payload = None; }
    pub fn copy(&self) -> Self { self.clone() }

    fn payload(&self) -> Result<(&SelectionTarget, SelectionFormat, &[u8]), ToolkitError> {
        let payload = self.payload.as_ref().ok_or_else(|| sel_err(ErrorKind::Unavailable, "selection data: unavailable"))?;
        let data = self.data().ok_or_else(|| sel_err(ErrorKind::Unavailable, "selection data: unavailable"))?;
        Ok((&payload.data_type, payload.format, data))
    }

    pub(crate) fn set_png(&mut self, image: &EncodedPng) -> Result<(), ToolkitError> {
        if self.target.name() != SELECTION_PNG {
            return Err(sel_err(ErrorKind::Unsupported, "selection data: unsupported conversion"));
        }
        self.set(SelectionTarget(SELECTION_PNG.to_owned()), SelectionFormat::Bits8, image.bytes());
        Ok(())
    }

    pub(crate) fn set_image_rgba(
        &mut self,
        dimensions: PixelDimensions,
        pixels: &[RgbaPixel],
        source_profile: RgbProfile,
    ) -> Result<(), ToolkitError> {
        if self.target.name() != SELECTION_PNG {
            return Err(ToolkitError::message(
                ErrorDomain::Native, ErrorKind::InvalidArgument,
                format!("selection image: data: {:?}", sel_err(ErrorKind::Unsupported, "selection data: unsupported conversion")),
            ));
        }
        let image = encode_png_rgba(dimensions, pixels, source_profile, PngEncodeOptions::default())
            .map_err(|err| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("selection image: encode: {err:?}")))?;
        self.set_png(&image)
            .map_err(|err| ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("selection image: data: {err:?}")))
    }

    pub fn get_pixbuf(&self) -> Option<Arc<crate::image::ImagePixels>> {
        let data = self.data().filter(|d| !d.is_empty())?;
        crate::image::decode_image_bytes(data, PngDecodeOptions::pixbuf()).ok().map(|img| img.first_frame())
    }

    pub fn set(&mut self, data_type: SelectionTarget, format: SelectionFormat, data: &[u8]) {
        let mut storage = Vec::with_capacity(data.len() + 1);
        storage.extend_from_slice(data);
        storage.push(0);
        self.payload = Some(Payload { data_type, format, storage, length: data.len() as i32 });
    }

    pub fn set_text(&mut self, text: &str) -> Result<(), ToolkitError> {
        let plain = || normalize_crlf(text.split('\0').next().unwrap_or_default());
        let encoded = match self.target.name() {
            SELECTION_UTF8 => text.as_bytes().to_vec(),
            SELECTION_TEXT | SELECTION_COMPOUND_TEXT => utf8_to_compound_text(text),
            SELECTION_STRING => utf8_to_string_target(text),
            SELECTION_TEXT_PLAIN => utf8_to_ascii_text(&plain()),
            SELECTION_TEXT_UTF8 => plain().into_bytes(),
            _ => {
                let charset = locale_text_charset(&self.target)
                    .ok_or_else(|| sel_err(ErrorKind::Unsupported, "selection data: unsupported conversion"))?;
                crate::localization::encode_runtime_text_with_fallback(&charset, &plain(), usize::MAX)
                    .map_err(|_| sel_err(ErrorKind::InvalidText, "selection data: unrepresentable text"))?
            }
        };
        let data_type = if self.target.name() == SELECTION_TEXT { SELECTION_COMPOUND_TEXT } else { self.target.name() };
        self.set(SelectionTarget(data_type.to_owned()), SelectionFormat::Bits8, &encoded);
        Ok(())
    }

    pub fn text(&self) -> Result<String, ToolkitError> {
        let (data_type, format, data) = self.payload()?;
        selection_text(data_type, format, data)
    }

    pub(crate) fn set_uris(&mut self, uris: &[&str]) -> Result<(), ToolkitError> {
        if self.target.name() != SELECTION_URI_LIST {
            return Err(sel_err(ErrorKind::Unsupported, "selection data: unsupported conversion"));
        }
        let uris: Vec<&str> = uris.iter().map(|u| u.split('\0').next().unwrap_or("")).collect();
        if !uris.iter().all(|u| u.is_ascii()) {
            return Err(sel_err(ErrorKind::InvalidText, "selection data: unrepresentable text"));
        }
        let mut data = Vec::new();
        for uri in uris {
            data.extend_from_slice(uri.as_bytes());
            data.extend_from_slice(b"\r\n");
        }
        self.set(SelectionTarget(SELECTION_URI_LIST.to_owned()), SelectionFormat::Bits8, &data);
        Ok(())
    }

    pub fn uris(&self) -> Result<Vec<String>, ToolkitError> {
        if self.data_type().is_some_and(is_portal_uri_target) {
            self.portal_key()?;
            let mut bus = crate::desktop_bus::DesktopBusConnection::connect_session()
                .map_err(|_| sel_err(ErrorKind::InvalidArgument, "selection data: portal transfer failed"))?;
            return self.uris_for_bus(&mut bus).map_err(|error| {
                if error.has_tag("selection uri: data") || error.has_tag("selection data") {
                    error
                } else {
                    sel_err(ErrorKind::InvalidArgument, "selection data: portal transfer failed")
                }
            });
        }
        let (data_type, format, data) = self.payload()?;
        selection_uris(data_type, format, data)
    }

    fn uris_for_bus(&self, bus: &mut crate::desktop_bus::DesktopBusConnection) -> Result<Vec<String>, ToolkitError> {
        if !self.data_type().is_some_and(is_portal_uri_target) {
            return self.uris();
        }
        let key = self.portal_key()?;
        #[cfg(any(not(unix), target_vendor = "apple"))]
        {
            let _ = (bus, key);
            return Err(ToolkitError::message(
                ErrorDomain::Native, ErrorKind::Native,
                format!("selection uri: bus: {:?}", sel_err(ErrorKind::Unsupported, "desktop bus: unsupported platform")),
            ));
        }
        #[cfg(all(unix, not(target_vendor = "apple")))]
        {
            use crate::desktop_bus::{BusMessageKind, BusValue};
            let reply = bus
                .call(
                    "org.freedesktop.portal.Documents",
                    "/org/freedesktop/portal/documents",
                    "org.freedesktop.portal.FileTransfer",
                    "RetrieveFiles",
                    vec![
                        BusValue::String(key.to_owned()),
                        BusValue::Array { element_signature: "{sv}".to_owned(), values: Vec::new() },
                    ],
                )
                .map_err(|err| ToolkitError::message(ErrorDomain::Native, ErrorKind::Native, format!("selection uri: bus: {err:?}")))?;
            if reply.kind == BusMessageKind::Error {
                return Err(ToolkitError::message(
                    ErrorDomain::Native, ErrorKind::Native,
                    format!("selection uri: bus: {:?}", crate::desktop_bus::remote_bus_error(reply)),
                ));
            }
            let [BusValue::Array { element_signature, values }] = reply.body.as_slice() else {
                return Err(sel_err(ErrorKind::InvalidArgument, "selection uri: invalid reply"));
            };
            if reply.kind != BusMessageKind::MethodReturn || element_signature != "s" {
                return Err(sel_err(ErrorKind::InvalidArgument, "selection uri: invalid reply"));
            }
            values
                .iter()
                .map(|v| match v {
                    BusValue::String(path) => portal_path_uri(path),
                    _ => Err(sel_err(ErrorKind::InvalidArgument, "selection uri: invalid reply")),
                })
                .collect()
        }
    }

    fn portal_key(&self) -> Result<&str, ToolkitError> {
        let (data_type, _, data) = self.payload()?;
        if !is_portal_uri_target(data_type) {
            return Err(sel_err(ErrorKind::Unsupported, "selection data: unsupported conversion"));
        }
        let data = data.split(|b| *b == 0).next().unwrap_or_default();
        std::str::from_utf8(data).map_err(|_| sel_err(ErrorKind::InvalidText, "selection data: invalid utf8"))
    }

    pub fn targets(&self, order: SelectionByteOrder) -> Result<Vec<u32>, ToolkitError> {
        let (data_type, format, data) = self.payload()?;
        selection_targets(data_type, format, data, order)
    }
}

pub(crate) fn utf8_to_string_target(text: &str) -> Vec<u8> {
    let mut output = Vec::with_capacity(text.len());
    for scalar in sanitized_selection_scalars(text) {
        let value = u32::from(scalar);
        if value <= 0xff {
            output.push(value as u8);
        } else {
            let (encoded, len) = selection_scalar_escape(value);
            output.extend_from_slice(&encoded[..len]);
        }
    }
    output
}

fn sanitized_selection_scalars(text: &str) -> impl Iterator<Item = char> + '_ {
    let mut previous_cr = false;
    text.split('\0').next().unwrap_or_default().chars().filter_map(move |scalar| {
        let follows_cr = std::mem::replace(&mut previous_cr, scalar == '\r');
        if follows_cr && scalar == '\n' { return None; }
        let scalar = if scalar == '\r' { '\n' } else { scalar };
        let value = u32::from(scalar);
        if (value < 0x20 && !matches!(scalar, '\t' | '\n')) || (0x7f..0xa0).contains(&value) {
            None
        } else {
            Some(scalar)
        }
    })
}

fn utf8_to_compound_text(text: &str) -> Vec<u8> {
    let utf8 = sanitized_selection_scalars(text).any(|s| u32::from(s) > 0xff);
    let mut output = Vec::with_capacity(text.len());
    if utf8 { output.extend_from_slice(COMPOUND_UTF8_START); }
    for scalar in sanitized_selection_scalars(text) {
        if utf8 {
            let mut buf = [0; 4];
            output.extend_from_slice(scalar.encode_utf8(&mut buf).as_bytes());
        } else {
            output.push(scalar as u8);
        }
    }
    if utf8 { output.extend_from_slice(COMPOUND_UTF8_RETURN); }
    output
}

pub(crate) fn utf8_to_locale_compound_text(text: &str) -> Vec<u8> {
    let mut output = Vec::with_capacity(text.len());
    let mut left: Option<u8> = None;
    let mut right_katakana = false;
    let mut scalars = text.chars().peekable();
    while let Some(scalar) = scalars.next() {
        let value = u32::from(scalar);
        if value < 0x80 {
            if left.take().is_some() { output.extend_from_slice(COMPOUND_ASCII_DESIGNATION); }
            output.push(value as u8);
        } else if value <= 0xff {
            if std::mem::replace(&mut right_katakana, false) {
                output.extend_from_slice(COMPOUND_LATIN1_DESIGNATION);
            }
            output.push(value as u8);
        } else if let Some((set, pair)) = locale_multibyte_pair(scalar) {
            if left != Some(set) {
                output.extend_from_slice(b"\x1b$(");
                output.push(set);
                left = Some(set);
            }
            output.extend_from_slice(&pair);
        } else if let Some(byte) = katakana_byte(scalar) {
            if !std::mem::replace(&mut right_katakana, true) {
                output.extend_from_slice(b"\x1b)I");
            }
            output.push(byte);
        } else {
            output.extend_from_slice(COMPOUND_UTF8_START);
            let mut buf = [0; 4];
            output.extend_from_slice(scalar.encode_utf8(&mut buf).as_bytes());
            while let Some(next) = scalars.next_if(|n| locale_utf8_only(*n)) {
                output.extend_from_slice(next.encode_utf8(&mut buf).as_bytes());
            }
            output.extend_from_slice(COMPOUND_UTF8_RETURN);
        }
    }
    output
}

fn locale_multibyte_pair(scalar: char) -> Option<(u8, [u8; 2])> {
    let mut buf = [0; 4];
    let text = scalar.encode_utf8(&mut buf);
    [CompoundTextMultibyte::Jis0208, CompoundTextMultibyte::Korean, CompoundTextMultibyte::Gb2312]
        .into_iter()
        .find_map(|set| {
            if matches!(set, CompoundTextMultibyte::Korean) && scalar == '\u{20ac}' { return None; }
            let bytes = crate::localization::encode_runtime_text(set.encoding(), text, 2).ok()?;
            let pair: [u8; 2] = bytes.try_into().ok()?;
            pair.iter().all(|b| (0xa1..=0xfe).contains(b)).then(|| (set.final_byte(), pair.map(|b| b & 0x7f)))
        })
}

fn katakana_byte(scalar: char) -> Option<u8> {
    let value = u32::from(scalar);
    (0xff61..=0xff9f).contains(&value).then(|| (value - 0xff61) as u8 + 0xa1)
}

fn locale_utf8_only(scalar: char) -> bool {
    u32::from(scalar) > 0xff && locale_multibyte_pair(scalar).is_none() && katakana_byte(scalar).is_none()
}

#[derive(Clone, Debug)]
struct CompoundTextError {
    offset: usize,
    kind: CompoundTextErrorKind,
}

#[derive(Clone, Debug)]
enum CompoundTextErrorKind {
    UnsupportedSequence,
    TruncatedSequence,
    #[allow(dead_code)]
    InvalidByte(u8),
    #[allow(dead_code)]
    UnmappedByte(u8),
    #[allow(dead_code)]
    UnmappedPair([u8; 2]),
    InvalidUtf8(std::str::Utf8Error),
    Runtime(crate::localization::LocaleError),
}

impl fmt::Display for CompoundTextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "compound text at byte {}: {:?}", self.offset, self.kind)
    }
}

impl std::error::Error for CompoundTextError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.kind {
            CompoundTextErrorKind::InvalidUtf8(e) => Some(e),
            CompoundTextErrorKind::Runtime(e) => Some(e),
            _ => None,
        }
    }
}

#[derive(Clone, Copy)]
enum CompoundTextGraphic {
    Ascii,
    Latin1,
    JisRoman,
    JisKatakana,
    Iso8859(usize),
    Multibyte(CompoundTextMultibyte),
}

#[derive(Clone, Copy)]
enum CompoundTextMultibyte {
    Gb2312,
    Jis0208,
    Jis0212,
    Korean,
    Cns(u8),
    EmacsBig5(bool), // false = plane 0, true = plane 1
}

impl CompoundTextMultibyte {
    fn from_final(byte: u8) -> Option<Self> {
        Some(match byte {
            b'A' => Self::Gb2312,
            b'B' => Self::Jis0208,
            b'C' => Self::Korean,
            b'D' => Self::Jis0212,
            b'G'..=b'M' => Self::Cns(byte - b'G' + 1),
            b'0' => Self::EmacsBig5(false),
            b'1' => Self::EmacsBig5(true),
            _ => return None,
        })
    }

    fn final_byte(self) -> u8 {
        match self {
            Self::Gb2312 => b'A',
            Self::Jis0208 => b'B',
            Self::Korean => b'C',
            Self::Jis0212 => b'D',
            Self::Cns(plane) => b'G' + plane - 1,
            Self::EmacsBig5(false) => b'0',
            Self::EmacsBig5(true) => b'1',
        }
    }

    fn encoding(self) -> &'static str {
        match self {
            Self::Gb2312 => "GB2312",
            Self::Jis0208 | Self::Jis0212 => "EUC-JP",
            Self::Korean => "EUC-KR",
            Self::Cns(_) => "EUC-TW",
            Self::EmacsBig5(_) => unreachable!(),
        }
    }

    fn decode_batch(self, input: &[u8], offset: usize) -> Result<String, CompoundTextError> {
        if let Self::EmacsBig5(plane1) = self {
            if input.len() % 2 != 0 {
                return Err(CompoundTextError { offset: offset + input.len(), kind: CompoundTextErrorKind::TruncatedSequence });
            }
            let tables = compound_tables();
            let table = if plane1 { &tables.big5_e1 } else { &tables.big5_e0 };
            let mut text = String::new();
            for (idx, pair) in input.chunks_exact(2).enumerate() {
                let pos = offset + idx * 2;
                let fail = || CompoundTextError { offset: pos, kind: CompoundTextErrorKind::UnmappedPair([pair[0], pair[1]]) };
                let [a, b] = [pair[0] & 0x7f, pair[1] & 0x7f];
                if !(0x21..=0x7e).contains(&a) || !(0x21..=0x7e).contains(&b) { return Err(fail()); }
                let cell = usize::from(a - 0x21) * 94 + usize::from(b - 0x21);
                let scalar = *table.get(cell).ok_or_else(fail)?;
                if scalar == 0xfffd { return Err(fail()); }
                text.push(char::from_u32(u32::from(scalar)).ok_or_else(fail)?);
            }
            return Ok(text);
        }
        let mut encoded = Vec::with_capacity(input.len() * 2);
        for pair in input.chunks_exact(2) {
            match self {
                Self::Jis0212 => encoded.push(0x8f),
                Self::Cns(plane) if plane != 1 => { encoded.push(0x8e); encoded.push(0xa0 + plane); }
                _ => {}
            }
            encoded.extend(pair.iter().map(|b| *b | 0x80));
        }
        crate::localization::decode_runtime_text(self.encoding(), &encoded, usize::MAX).map_err(|error| {
            let width = match self { Self::Jis0212 => 3, Self::Cns(p) if p != 1 => 4, _ => 2 };
            let consumed = error
                .downcast_source::<crate::localization::LocaleConversionOffset>()
                .map_or(0, |c| c.input_read / width * 2);
            CompoundTextError { offset: offset + consumed, kind: CompoundTextErrorKind::Runtime(error) }
        })
    }
}

impl CompoundTextGraphic {
    fn scalar(self, byte: u8) -> Option<char> {
        if matches!(byte, b'\t' | b'\n' | b' ') { return Some(char::from(byte)); }
        match self {
            Self::Ascii | Self::Latin1 => Some(char::from(byte)),
            Self::JisRoman => Some(match byte { 0x5c => '\u{00a5}', 0x7e => '\u{203e}', _ => char::from(byte) }),
            Self::JisKatakana => {
                let pos = byte & 0x7f;
                (0x21..=0x5f).contains(&pos).then(|| char::from_u32(0xff61 + u32::from(pos - 0x21))).flatten()
            }
            Self::Iso8859(idx) => {
                let off = usize::from(byte.checked_sub(0xa0)?);
                let scalar = compound_tables().iso8859[idx * COMPOUND_ISO8859_WIDTH + off];
                (scalar != 0).then(|| char::from_u32(u32::from(scalar))).flatten()
            }
            Self::Multibyte(_) => None,
        }
    }

    fn iso8859(final_byte: u8) -> Option<Self> {
        if final_byte == b'A' { return Some(Self::Latin1); }
        b"BCDLGFHMVTY_bf".iter().position(|&b| b == final_byte).map(Self::Iso8859)
    }
}

fn compound_text_to_utf8(data: &[u8]) -> Result<String, CompoundTextError> {
    let fail = |offset, kind| CompoundTextError { offset, kind };
    let mut output = String::new();
    let mut offset = 0;
    let mut utf8 = false;
    let mut ignore_extensions = false;
    let mut gl = CompoundTextGraphic::Ascii;
    let mut gr = CompoundTextGraphic::Latin1;
    while offset < data.len() {
        let rem = &data[offset..];
        if rem[0] == 0x9b {
            offset += if rem.starts_with(&[0x9b, b']']) { 2 }
            else if rem.get(1).is_some_and(|b| matches!(b, b'1' | b'2')) && rem.get(2) == Some(&b']') { 3 }
            else if ignore_extensions { compound_control_length(rem, true, offset)? }
            else { return Err(fail(offset, CompoundTextErrorKind::UnsupportedSequence)); };
            continue;
        }
        if rem[0] == 0x1b {
            if rem.starts_with(b"\x1b%/") {
                let hdr = rem.get(..6).ok_or_else(|| fail(offset, CompoundTextErrorKind::TruncatedSequence))?;
                if hdr[4] & 0x80 == 0 || hdr[5] & 0x80 == 0 {
                    return Err(fail(offset, CompoundTextErrorKind::UnsupportedSequence));
                }
                let len = (usize::from(hdr[4] & 0x7f) << 7) | usize::from(hdr[5] & 0x7f);
                let seg = rem.get(6..6 + len).ok_or_else(|| fail(offset, CompoundTextErrorKind::TruncatedSequence))?;
                if !(b'0'..=b'4').contains(&hdr[3]) {
                    if !ignore_extensions { return Err(fail(offset, CompoundTextErrorKind::UnsupportedSequence)); }
                } else {
                    let sep = seg.iter().position(|&b| b == 0x02).filter(|&p| p > 0)
                        .ok_or_else(|| fail(offset, CompoundTextErrorKind::UnsupportedSequence))?;
                    if seg[..sep].iter().any(|&b| b < 0x20 || matches!(b, b'?' | b'*')) {
                        return Err(fail(offset, CompoundTextErrorKind::UnsupportedSequence));
                    }
                    let name: String = seg[..sep].iter().map(|&b| char::from(b)).collect();
                    let payload = &seg[sep + 1..];
                    let width = usize::from(hdr[3] - b'0');
                    if width != 0 && payload.len() % width != 0 {
                        return Err(fail(offset, CompoundTextErrorKind::TruncatedSequence));
                    }
                    let enc = match name.to_ascii_lowercase().as_str() {
                        "big5-0" => "BIG5",
                        "big5hkscs-0" => "BIG5-HKSCS",
                        "gbk-0" => "GBK",
                        _ => &name,
                    };
                    match crate::localization::decode_runtime_text(enc, payload, usize::MAX) {
                        Ok(text) => output.push_str(&text),
                        Err(ref e) if e.has_tag("locale: unsupported charset") && ignore_extensions => {}
                        Err(e) => {
                            let consumed = e.downcast_source::<crate::localization::LocaleConversionOffset>().map_or(0, |c| c.input_read);
                            return Err(fail(offset + 6 + sep + 1 + consumed, CompoundTextErrorKind::Runtime(e)));
                        }
                    }
                }
                offset += 6 + len;
                continue;
            }
            if rem.starts_with(b"\x1b#") {
                let ver = rem.get(..4).ok_or_else(|| fail(offset, CompoundTextErrorKind::TruncatedSequence))?;
                if offset != 0 || !(b' '..=b'/').contains(&ver[2]) || !matches!(ver[3], b'0' | b'1') {
                    return Err(fail(offset, CompoundTextErrorKind::UnsupportedSequence));
                }
                ignore_extensions = ver[3] == b'0';
                if ver[2] != b' ' && !ignore_extensions {
                    return Err(fail(offset, CompoundTextErrorKind::UnsupportedSequence));
                }
                offset += 4;
                continue;
            }
            if rem.starts_with(b"\x1b$") {
                let seq = rem.get(..4).ok_or_else(|| fail(offset, CompoundTextErrorKind::TruncatedSequence))?;
                if let Some(g) = CompoundTextMultibyte::from_final(seq[3]).filter(|_| matches!(seq[2], b'(' | b')')) {
                    if seq[2] == b'(' { gl = CompoundTextGraphic::Multibyte(g); }
                    else { gr = CompoundTextGraphic::Multibyte(g); }
                    offset += 4;
                    continue;
                }
                if ignore_extensions { offset += compound_control_length(rem, false, offset)?; continue; }
                return Err(fail(offset, CompoundTextErrorKind::UnsupportedSequence));
            }
            let seq = rem.get(..3).ok_or_else(|| fail(offset, CompoundTextErrorKind::TruncatedSequence))?;
            match seq {
                s if s == COMPOUND_UTF8_RETURN => utf8 = false,
                s if s == COMPOUND_UTF8_START => utf8 = true,
                s if s == COMPOUND_ASCII_DESIGNATION => gl = CompoundTextGraphic::Ascii,
                s if s == COMPOUND_LATIN1_DESIGNATION => gr = CompoundTextGraphic::Latin1,
                [0x1b, b'(', b'J'] => gl = CompoundTextGraphic::JisRoman,
                [0x1b, b'(', b'I'] => gl = CompoundTextGraphic::JisKatakana,
                [0x1b, b')', b'I'] => gr = CompoundTextGraphic::JisKatakana,
                [0x1b, b'-', f] => if let Some(g) = CompoundTextGraphic::iso8859(*f) { gr = g; }
                    else if !ignore_extensions { return Err(fail(offset, CompoundTextErrorKind::UnsupportedSequence)); },
                _ if ignore_extensions => { offset += compound_control_length(rem, false, offset)?; continue; }
                _ => return Err(fail(offset, CompoundTextErrorKind::UnsupportedSequence)),
            }
            offset += 3;
            continue;
        }
        if utf8 {
            let len = rem.iter().position(|&b| b == 0x1b).unwrap_or(rem.len());
            let (text, used) = match std::str::from_utf8(&rem[..len]) {
                Ok(t) => (t, len),
                Err(e) if rem.get(e.valid_up_to()) == Some(&0x9b) => {
                    let u = e.valid_up_to();
                    (std::str::from_utf8(&rem[..u]).expect("valid UTF8 prefix"), u)
                }
                Err(e) => return Err(fail(offset + e.valid_up_to(), CompoundTextErrorKind::InvalidUtf8(e))),
            };
            output.push_str(text);
            offset += used;
            continue;
        }
        let byte = rem[0];
        if (byte < 0x20 && !matches!(byte, b'\t' | b'\n')) || (0x7f..0xa0).contains(&byte) {
            if ignore_extensions { offset += 1; continue; }
            return Err(fail(offset, CompoundTextErrorKind::InvalidByte(byte)));
        }
        if matches!(byte, b'\t' | b'\n' | b' ') {
            output.push(char::from(byte));
            offset += 1;
            continue;
        }
        let graphic = if byte & 0x80 == 0 { gl } else { gr };
        if let CompoundTextGraphic::Multibyte(enc) = graphic {
            let side = byte & 0x80;
            let mut len = 0;
            while len < rem.len() {
                let first = rem[len];
                if first & 0x80 != side || !(0x21..=0x7e).contains(&(first & 0x7f)) { break; }
                let second = *rem.get(len + 1).ok_or_else(|| fail(offset + len, CompoundTextErrorKind::TruncatedSequence))?;
                if second & 0x80 != side || !(0x21..=0x7e).contains(&(second & 0x7f)) {
                    return Err(fail(offset + len + 1, CompoundTextErrorKind::InvalidByte(second)));
                }
                len += 2;
            }
            if len == 0 { return Err(fail(offset, CompoundTextErrorKind::InvalidByte(byte))); }
            output.push_str(&enc.decode_batch(&rem[..len], offset)?);
            offset += len;
        } else {
            let scalar = graphic.scalar(byte).ok_or_else(|| fail(offset, CompoundTextErrorKind::UnmappedByte(byte)))?;
            output.push(scalar);
            offset += 1;
        }
    }
    Ok(output)
}

fn compound_control_length(data: &[u8], csi: bool, offset: usize) -> Result<usize, CompoundTextError> {
    let mut end = 1;
    if csi { while data.get(end).is_some_and(|b| (b'0'..=b'?').contains(b)) { end += 1; } }
    while data.get(end).is_some_and(|b| (b' '..=b'/').contains(b)) { end += 1; }
    let first_final = if csi { b'@' } else { b'0' };
    match data.get(end) {
        Some(b) if (first_final..=b'~').contains(b) => Ok(end + 1),
        Some(_) => Err(CompoundTextError { offset, kind: CompoundTextErrorKind::UnsupportedSequence }),
        None => Err(CompoundTextError { offset, kind: CompoundTextErrorKind::TruncatedSequence }),
    }
}

fn selection_scalar_escape(value: u32) -> ([u8; 10], usize) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut encoded = [0_u8; 10];
    let digits = if value < 0x1_0000 { 4 } else { 8 };
    encoded[0] = b'\\';
    encoded[1] = if value < 0x1_0000 { b'u' } else { b'U' };
    for i in 0..digits {
        encoded[2 + i] = HEX[((value >> ((digits - i - 1) * 4)) & 0xf) as usize];
    }
    (encoded, 2 + digits)
}

fn utf8_to_ascii_text(text: &str) -> Vec<u8> {
    let mut output = Vec::with_capacity(text.len());
    for scalar in text.chars() {
        if scalar.is_ascii() {
            output.push(scalar as u8);
        } else {
            let (encoded, len) = selection_scalar_escape(u32::from(scalar));
            output.extend_from_slice(&encoded[..len]);
        }
    }
    output
}

fn selection_text(data_type: &SelectionTarget, format: SelectionFormat, data: &[u8]) -> Result<String, ToolkitError> {
    if matches!(data_type.name(), SELECTION_STRING | SELECTION_UTF8 | SELECTION_COMPOUND_TEXT) {
        let compound = data_type.name() == SELECTION_COMPOUND_TEXT;
        if compound && format != SelectionFormat::Bits8 {
            return Err(sel_err(ErrorKind::Unsupported, "selection data: unsupported conversion"));
        }
        let count = if data.is_empty() { 0 } else {
            data.iter().filter(|&&b| b == 0).count() + usize::from(compound || data.last() != Some(&0))
        };
        let mut had_rejected = false;
        for segment in data.split(|&b| b == 0).take(count) {
            let decoded = if data_type.name() == SELECTION_STRING {
                Ok(segment.iter().map(|&b| char::from(b)).collect())
            } else if compound {
                compound_text_to_utf8(segment).map_err(|_| ())
            } else {
                std::str::from_utf8(segment).map(str::to_owned).map_err(|_| ())
            };
            match decoded {
                Ok(text) => return Ok(text),
                Err(()) => had_rejected = true,
            }
        }
        return Err(if !had_rejected {
            sel_err(ErrorKind::Unavailable, "selection data: unavailable")
        } else if compound {
            sel_err(ErrorKind::InvalidText, "selection data: invalid compound text")
        } else {
            sel_err(ErrorKind::InvalidText, "selection data: invalid utf8")
        });
    }
    let data = data.split(|&b| b == 0).next().unwrap_or_default();
    let text = match data_type.name() {
        SELECTION_TEXT_PLAIN => data.iter().map(|&v| char::from(v)).collect(),
        SELECTION_TEXT_UTF8 => std::str::from_utf8(data)
            .map_err(|_| sel_err(ErrorKind::InvalidText, "selection data: invalid utf8"))?
            .to_owned(),
        _ => {
            let charset = locale_text_charset(data_type)
                .ok_or_else(|| sel_err(ErrorKind::Unsupported, "selection data: unsupported conversion"))?;
            crate::localization::decode_runtime_text(&charset, data, usize::MAX)
                .map_err(|_| sel_err(ErrorKind::InvalidText, "selection data: unrepresentable text"))?
        }
    };
    Ok(normalize_lf(&text))
}

fn locale_text_charset(data_type: &SelectionTarget) -> Option<String> {
    let charset = data_type.name().strip_prefix(LOCALE_TEXT_PREFIX)?;
    let snapshot = SelectionTextLocale::default().snapshot().ok()?;
    (snapshot.charset_target == *data_type).then(|| charset.to_owned())
}

fn selection_uris(data_type: &SelectionTarget, _format: SelectionFormat, data: &[u8]) -> Result<Vec<String>, ToolkitError> {
    if data_type.name() != SELECTION_URI_LIST {
        return Err(sel_err(ErrorKind::Unsupported, "selection data: unsupported conversion"));
    }
    if data.is_empty() {
        return Err(sel_err(ErrorKind::Unavailable, "selection data: unavailable"));
    }
    let count = data.iter().filter(|&&b| b == 0).count() + usize::from(data.last() != Some(&0));
    let text = data.split(|&b| b == 0).take(count)
        .find_map(|seg| std::str::from_utf8(seg).ok())
        .ok_or_else(|| sel_err(ErrorKind::InvalidText, "selection data: invalid utf8"))?;
    let mut result = Vec::new();
    let input = text.as_bytes();
    let mut cursor = 0;
    while cursor < input.len() {
        if input[cursor] != b'#' {
            while input.get(cursor).is_some_and(|&b| uri_ascii_space(b)) { cursor += 1; }
            let mut end = cursor;
            while end < input.len() && !matches!(input[end], b'\r' | b'\n') { end += 1; }
            while end > cursor && uri_ascii_space(input[end - 1]) { end -= 1; }
            if end - cursor >= 2 { result.push(text[cursor..end].to_owned()); }
        }
        let Some(next) = input[cursor..].iter().position(|&b| b == b'\n') else { break; };
        cursor += next + 1;
    }
    Ok(result)
}

pub fn selection_targets(
    data_type: &SelectionTarget,
    format: SelectionFormat,
    data: &[u8],
    order: SelectionByteOrder,
) -> Result<Vec<u32>, ToolkitError> {
    if data_type.name() != SELECTION_ATOM || format != SelectionFormat::Bits32 {
        return Err(sel_err(ErrorKind::Unsupported, "selection data: unsupported conversion"));
    }
    if data.len() % 4 != 0 {
        return Err(sel_err(ErrorKind::InvalidArgument, "selection data: misaligned data"));
    }
    Ok(data.chunks_exact(4).map(|c| {
        let w = [c[0], c[1], c[2], c[3]];
        match order { SelectionByteOrder::Little => u32::from_le_bytes(w), SelectionByteOrder::Big => u32::from_be_bytes(w) }
    }).collect())
}

fn normalize_crlf(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\n' { out.push(b'\r'); }
        if bytes[i] == b'\r' {
            out.push(b'\r');
            i += 1;
            if bytes.get(i) != Some(&b'\n') { out.push(b'\n'); }
            if i == bytes.len() { break; }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).expect("CRLF normalization keeps UTF-8")
}

fn normalize_lf(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\r' {
            if chars.peek() == Some(&'\n') { chars.next(); }
            out.push('\n');
        } else {
            out.push(c);
        }
    }
    out
}

fn uri_ascii_space(b: u8) -> bool { matches!(b, b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c) }
fn is_portal_uri_target(t: &SelectionTarget) -> bool {
    matches!(t.name(), SELECTION_PORTAL_FILES | SELECTION_PORTAL_FILETRANSFER)
}

#[cfg(all(unix, not(target_vendor = "apple")))]
fn portal_path_uri(path: &str) -> Result<String, ToolkitError> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    if !path.starts_with('/') || path.contains('\0') {
        return Err(sel_err(ErrorKind::Io, "selection uri: invalid path"));
    }
    let mut uri = String::from("file://");
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || b"!'()*-._~/&=:@+$,".contains(&b) {
            uri.push(char::from(b));
        } else {
            uri.push('%');
            uri.push(char::from(HEX[(b >> 4) as usize]));
            uri.push(char::from(HEX[(b & 0xf) as usize]));
        }
    }
    Ok(uri)
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SelectionTargetFlags(u32);

impl SelectionTargetFlags {
    pub const SAME_APP: u8 = 1;
    pub(crate) const SAME_WIDGET: u8 = 1 << 1;
    pub(crate) const OTHER_APP: u8 = 1 << 2;
    pub(crate) const OTHER_WIDGET: u8 = 1 << 3;

    pub fn new(bits: u8) -> Result<Self, ToolkitError> {
        let known = Self::SAME_APP | Self::SAME_WIDGET | Self::OTHER_APP | Self::OTHER_WIDGET;
        if bits & !known != 0
            || bits & (Self::SAME_APP | Self::OTHER_APP) == (Self::SAME_APP | Self::OTHER_APP)
            || bits & (Self::SAME_WIDGET | Self::OTHER_WIDGET) == (Self::SAME_WIDGET | Self::OTHER_WIDGET)
        {
            return Err(sel_err(ErrorKind::InvalidArgument, "selection data: invalid flags"));
        }
        Ok(Self(bits as u32))
    }

    pub const fn from_bits_retain(bits: u32) -> Self { Self(bits) }
    pub const fn bits(self) -> u32 { self.0 }

    pub const fn permits(self, same_app: bool, same_widget: bool) -> bool {
        (self.0 & (Self::SAME_APP as u32) == 0 || same_app)
            && (self.0 & (Self::OTHER_APP as u32) == 0 || !same_app)
            && (self.0 & (Self::SAME_WIDGET as u32) == 0 || same_widget)
            && (self.0 & (Self::OTHER_WIDGET as u32) == 0 || !same_widget)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SelectionTargetEntry {
    pub target: SelectionTarget,
    pub flags: SelectionTargetFlags,
    pub info: u32,
}

impl SelectionTargetEntry {
    pub fn new(name: &str, flags: SelectionTargetFlags, info: u32) -> Result<Self, ToolkitError> {
        Ok(Self { target: SelectionTarget::new(name)?, flags, info })
    }
    pub fn copy(&self) -> Self { self.clone() }
}

impl From<SelectionTarget> for SelectionTargetEntry {
    fn from(target: SelectionTarget) -> Self {
        Self { target, flags: SelectionTargetFlags::default(), info: 0 }
    }
}

#[derive(Clone, Debug, Default)]
pub struct SelectionTargetList {
    entries: Vec<SelectionTargetEntry>,
    text_locale: SelectionTextLocale,
}

impl PartialEq for SelectionTargetList {
    fn eq(&self, other: &Self) -> bool { self.entries == other.entries }
}
impl Eq for SelectionTargetList {}

impl SelectionTargetList {
    pub fn new() -> Self { Self::default() }
    pub(crate) fn with_text_locale(locale: SelectionTextLocale) -> Self {
        Self { entries: Vec::new(), text_locale: locale }
    }
    pub(crate) fn text_locale(&self) -> SelectionTextLocale { self.text_locale.clone() }
    pub(crate) fn from_table(entries: &[SelectionTargetEntry]) -> Self {
        Self { entries: entries.to_vec(), text_locale: SelectionTextLocale::default() }
    }
    pub(crate) fn to_table(&self) -> Vec<SelectionTargetEntry> { self.entries.clone() }
    pub fn add(&mut self, entry: SelectionTargetEntry) { self.entries.push(entry); }
    pub(crate) fn add_table(&mut self, entries: &[SelectionTargetEntry]) {
        self.entries.splice(0..0, entries.iter().cloned());
    }
    pub(crate) fn append_table(&mut self, entries: &[SelectionTargetEntry]) {
        self.entries.extend_from_slice(entries);
    }
    fn append_names<'a>(&mut self, names: impl IntoIterator<Item = &'a str>, info: u32) {
        self.entries.extend(names.into_iter().map(|n| SelectionTargetEntry {
            target: SelectionTarget(n.to_owned()),
            flags: SelectionTargetFlags::default(),
            info,
        }));
    }

    pub(crate) fn add_text_targets(&mut self, info: u32, locale: Option<&SelectionTarget>) -> Result<(), ToolkitError> {
        if let Some(locale) = locale {
            self.add_text_targets_explicit(info, Some(locale))
        } else {
            let locale = self.text_locale.clone();
            self.add_text_targets_for_locale(info, &locale).map(drop)
        }
    }

    pub(crate) fn add_text_targets_explicit(&mut self, info: u32, locale: Option<&SelectionTarget>) -> Result<(), ToolkitError> {
        validate_locale_target(locale)?;
        self.append_names(TEXT_TARGET_PREFIX, info);
        self.append_names(locale.map(SelectionTarget::name), info);
        self.append_names([SELECTION_TEXT_PLAIN], info);
        Ok(())
    }

    pub(crate) fn add_text_targets_for_locale(
        &mut self,
        info: u32,
        locale: &SelectionTextLocale,
    ) -> Result<SelectionTextLocaleSnapshot, ToolkitError> {
        let snapshot = locale.snapshot()?;
        self.add_text_targets_explicit(info, snapshot.advertised_locale_target())?;
        Ok(snapshot)
    }

    pub(crate) fn add_uri_targets(&mut self, info: u32, portal_supported: bool) {
        let count = if portal_supported && cfg!(all(unix, not(target_vendor = "apple"))) { URI_TARGETS.len() } else { 1 };
        self.append_names(URI_TARGETS[..count].iter().copied(), info);
    }

    pub(crate) fn add_rich_text_targets(&mut self, info: u32, formats: &[SelectionTarget]) {
        self.append_names(formats.iter().map(SelectionTarget::name), info);
    }

    pub fn remove(&mut self, name: &str) -> Option<SelectionTargetEntry> {
        self.entries.iter().position(|e| e.target.name() == name).map(|i| self.entries.remove(i))
    }

    pub fn find(&self, name: &str) -> Option<u32> {
        self.entries.iter().find(|e| e.target.name() == name).map(|e| e.info)
    }

    pub(crate) fn add_image_targets(&mut self, info: u32, writable: bool) {
        let formats = crate::image::ImageFormat::supported();
        let png = formats.iter().position(|f| *f == crate::image::ImageFormat::Png);
        for index in png.into_iter().chain((0..formats.len()).filter(|i| Some(*i) != png)) {
            let f = formats[index];
            if (writable && f.is_writable()) || (!writable && f.is_loadable()) {
                self.append_names(f.mime_types().iter().copied(), info);
            }
        }
    }
}

pub(crate) fn targets_include_text(targets: &[SelectionTarget], locale: Option<&SelectionTarget>) -> Result<bool, ToolkitError> {
    validate_locale_target(locale)?;
    Ok(targets.iter().any(|t| {
        TEXT_TARGET_PREFIX.contains(&t.name())
            || t.name() == SELECTION_TEXT_PLAIN
            || locale.is_some_and(|l| l == t)
    }))
}

fn validate_locale_target(locale: Option<&SelectionTarget>) -> Result<(), ToolkitError> {
    if let Some(locale) = locale {
        locale.name().strip_prefix(LOCALE_TEXT_PREFIX).filter(|c| !c.is_empty())
            .ok_or_else(|| sel_err(ErrorKind::InvalidArgument, "selection data: invalid target"))?;
    }
    Ok(())
}

#[derive(Clone, Default)]
pub struct SharedTargetList(Rc<RefCell<SelectionTargetList>>);

impl SharedTargetList {
    pub fn new(entries: &[SelectionTargetEntry]) -> Self {
        Self(Rc::new(RefCell::new(SelectionTargetList::from_table(entries))))
    }
    pub(crate) fn with_text_locale(entries: &[SelectionTargetEntry], locale: SelectionTextLocale) -> Self {
        let mut list = SelectionTargetList::with_text_locale(locale);
        list.add_table(entries);
        Self(Rc::new(RefCell::new(list)))
    }
    pub(crate) fn text_locale(&self) -> SelectionTextLocale { self.0.borrow().text_locale() }
    pub fn r#ref(&self) -> Self { self.clone() }
    pub(crate) fn to_table(&self) -> Vec<SelectionTargetEntry> { self.0.borrow().to_table() }
    pub fn add(&self, entry: SelectionTargetEntry) { self.0.borrow_mut().add(entry); }
    pub fn find(&self, name: &str) -> Option<u32> { self.0.borrow().find(name) }
    pub fn remove(&self, name: &str) -> Option<SelectionTargetEntry> { self.0.borrow_mut().remove(name) }

    pub(crate) fn add_text_targets(&self, info: u32, locale: Option<&SelectionTarget>) -> Result<(), ToolkitError> {
        if locale.is_some() { return self.0.borrow_mut().add_text_targets_explicit(info, locale); }
        let locale = self.text_locale();
        self.add_text_targets_for_locale(info, &locale).map(drop)
    }

    pub(crate) fn add_text_targets_for_locale(
        &self,
        info: u32,
        locale: &SelectionTextLocale,
    ) -> Result<SelectionTextLocaleSnapshot, ToolkitError> {
        let snapshot = locale.snapshot()?;
        self.0.borrow_mut().add_text_targets_explicit(info, snapshot.advertised_locale_target())?;
        Ok(snapshot)
    }

    pub(crate) fn add_uri_targets(&self, info: u32, portal_supported: bool) {
        self.0.borrow_mut().add_uri_targets(info, portal_supported);
    }
    pub(crate) fn add_image_targets(&self, info: u32, writable: bool) {
        self.0.borrow_mut().add_image_targets(info, writable);
    }
    pub(crate) fn add_rich_text_targets_for_buffer(
        &self,
        info: u32,
        deserializable: bool,
        buffer: &crate::text_buffer::TextBuffer,
    ) -> Result<(), ToolkitError> {
        let formats = if deserializable { buffer.get_deserialize_formats() } else { buffer.get_serialize_formats() };
        let targets: Vec<SelectionTarget> = formats.iter().map(|f| SelectionTarget::new(f.as_str())).collect::<Result<_, _>>()?;
        self.0.borrow_mut().add_rich_text_targets(info, &targets);
        Ok(())
    }
}

// X.Org libX11 1.8.12 Big5 & ISO-8859-2..16 Compound Text tables (little-endian u16, base64).
#[rustfmt::skip]
const COMPOUND_BIG5_E0_B64: &str = concat!(
    "ADAM/wEwAjAO/yIgG/8a/x//Af8w/iYgJSBQ/mT/Uv63AFT+Vf5W/lf+XP8TIDH+FCAz/v3/NP5P/gj/Cf81/jb+W/9d/zf+OP4UMBUwOf46/hAwETA7/jz+CjALMD3+Pv4IMAkwP/5A/gwwDTBB/kL+DjAPMEP+RP5Z/lr+W/5c/l3+Xv4YIBkgHCAdIB0wHjA1IDIg",
    "A/8G/wr/OyCnAAMwyyXPJbMlsiXOJQYmBSbHJcYloSWgJb0lvCWjMgUhPiD9/z///f9J/kr+Tf5O/kv+TP5f/mD+Yf4L/w3/1wD3ALEAGiIc/x7/Hf9mImciYCIeIlIiYSJi/mP+ZP5l/mb+PCIpIioipSIgIh8ivyLSM9EzKyIuIjUiNCJAJkImQSYJJpEhkyGQIZIh",
    "liGXIZkhmCElIiMi/f/9/w//PP8E/6UAEjCiAKMABf8g/wMhCSFp/mr+a/7VM5wznTOeM84zoTOOM48zxDOwAFlRW1FeUV1RYVFjUedV6XTOfIElgiWDJYQlhSWGJYcliCWPJY4ljSWMJYsliiWJJTwlNCUsJSQlHCWUJQAlAiWVJQwlECUUJRglbSVuJXAlbyVQJV4l",
    "aiVhJeIl4yXlJeQlcSVyJXMlEP8R/xL/E/8U/xX/Fv8X/xj/Gf9gIWEhYiFjIWQhZSFmIWchaCFpISEwIjAjMCQwJTAmMCcwKDApMP3/RFP9/yH/Iv8j/yT/Jf8m/yf/KP8p/yr/K/8s/y3/Lv8v/zD/Mf8y/zP/NP81/zb/N/84/zn/Ov9B/0L/Q/9E/0X/Rv9H/0j/",
    "Sf9K/0v/TP9N/07/T/9Q/1H/Uv9T/1T/Vf9W/1f/WP9Z/1r/kQOSA5MDlAOVA5YDlwOYA5kDmgObA5wDnQOeA58DoAOhA6MDpAOlA6YDpwOoA6kDsQOyA7MDtAO1A7YDtwO4A7kDugO7A7wDvQO+A78DwAPBA8MDxAPFA8YDxwPIA8kDBTEGMQcxCDEJMQoxCzEMMQ0x",
    "DjEPMRAxETESMRMxFDEVMRYxFzEYMRkxGjEbMRwxHTEeMR8xIDEhMSIxIzEkMSUxJjEnMSgxKTHZAskCygLHAssC/f/9//3//f/9//3//f/9//3//f/9//3//f/9//3//f/9//3//f/9//3//f/9//3//f/9//3//f/9//3//f/9//3//f/9//3//f/9//3//f/9//3/",
    "/f/9//3//f/9//3//f/9//3//f/9//3//f/9//3//f/9//3//f/9//3/AE5ZTgFOA05DTl1Ohk6MTrpOP1FlUWtR4FEAUgFSm1IVU0FTXFPIUwlOC04ITgpOK044TuFRRU5ITl9OXk6OTqFOQFEDUvpSQ1PJU+NTH1frWBVZJ1lzWVBbUVtTW/hbD1wiXDhccVzdXeVd",
    "8V3yXfNd/l1yXv5eC18TX01iEU4QTg1OLU4wTjlOS045XIhOkU6VTpJOlE6iTsFOwE7DTsZOx07NTspOy07ETkNRQVFnUW1RblFsUZdR9lEGUgdSCFL7Uv5S/1IWUzlTSFNHU0VTXlOEU8tTylPNU+xYKVkrWSpZLVlUWxFcJFw6XG9c9F17Xv9eFF8VX8NfCGI2Ykti",
    "TmIvZYdll2WkZbll5WXwZghnKGcga2JreWvLa9Rr22sPbDRsa3AqcjZyO3JHcllyW3KscotzGU4WThVOFE4YTjtOTU5PTk5O5U7YTtRO1U7WTtdO407kTtlO3k5FUURRiVGKUaxR+VH6UfhRClKgUp9SBVMGUxdTHVPfTkpTSVNhU2BTb1NuU7tT71PkU/NT7FPuU+lT",
    "6FP8U/hT9VPrU+ZT6lPyU/FT8FPlU+1T+1PbVtpWFlkuWTFZdFl2WVVbg1s8XOhd513mXQJeA15zXnxeAV8YXxdfxV8KYlNiVGJSYlFipWXmZS5nLGcqZytnLWdja81rEWwQbDhsQWxAbD5sr3KEc4lz3HTmdBh1H3UodSl1MHUxdTJ1M3WLdX12rna/du5223fid/N3",
    "Onm+eXR6y3oeTh9OUk5TTmlOmU6kTqZOpU7/TglPGU8KTxVPDU8QTxFPD0/yTvZO+07wTvNO/U4BTwtPSVFHUUZRSFFoUXFRjVGwURdSEVISUg5SFlKjUghTIVMgU3BTcVMJVA9UDFQKVBBUAVQLVARUEVQNVAhUA1QOVAZUElTgVt5W3VYzVzBXKFctVyxXL1cpVxlZ",
    "Glk3WThZhFl4WYNZfVl5WYJZgVlXW1hbh1uIW4VbiVv6WxZceVzeXQZedl50Xg9fG1/ZX9ZfDmIMYg1iEGJjYltiWGI2Zell6GXsZe1l8mbzZglnPWc0ZzFnNWcha2Rre2sWbF1sV2xZbF9sYGxQbFVsYWxbbE1sTmxwcF9yXXJ+dvl6c3z4fDZ/in+9fwGAA4AMgBKA",
    "M4B/gImAi4CMgOOB6oHzgfyBDIIbgh+CboJygn6Ca4ZAiEyIY4h/iSGWMk6oTk1PT09HT1dPXk80T1tPVU8wT1BPUU89TzpPOE9DT1RPPE9GT2NPXE9gTy9PTk82T1lPXU9IT1pPTFFLUU1RdVG2UbdRJVIkUilSKlIoUqtSqVKqUqxSI1NzU3VTHVQtVB5UPlQmVE5U",
    "J1RGVENUM1RIVEJUG1QpVEpUOVQ7VDhULlQ1VDZUIFQ8VEBUMVQrVB9ULFTqVvBW5FbrVkpXUVdAV01XR1dOVz5XUFdPVztX71g+WZ1ZklmoWZ5Zo1mZWZZZjVmkWZNZilmlWV1bXFtaW1tbjFuLW49bLFxAXEFcP1w+XJBckVyUXIxc610MXo9eh16KXvdeBF8fX2Rf",
    "Yl93X3lf2F/MX9dfzV/xX+tf+F/qXxJiEWKEYpdilmKAYnZiiWJtYopifGJ+Ynlic2KSYm9imGJuYpVik2KRYoZiOWU7ZThl8WX0Zl9nTmdPZ1BnUWdcZ1ZnXmdJZ0ZnYGdTZ1dnZWvPa0JsXmyZbIFsiGyJbIVsm2xqbHpskGxwbIxsaGyWbJJsfWyDbHJsfmx0bIZs",
    "dmyNbJRsmGyCbHZwfHB9cHhwYnJhcmByxHLCcpZzLHUrdTd1OHWCdu9243fBecB5v3l2evt8VX+WgJOAnYCYgJuAmoCygG+CkoKLgo2Ci4nSiQCKN4xGjFWMnYxkjXCNs42rjsqOm4+wj8KPxo/Fj8SP4V2RkKKQqpCmkKOQSZHGkcyRMpYuljGWKpYsliZOVk5zTotO",
    "m06eTqtOrE5vT51PjU9zT39PbE+bT4tPhk+DT3BPdU+IT2lPe0+WT35Pj0+RT3pPVFFSUVVRaVF3UXZReFG9Uf1RO1I4UjdSOlIwUi5SNlJBUr5Su1JSU1RTU1NRU2ZTd1N4U3lT1lPUU9dTc1R1VJZUeFSVVIBUe1R3VIRUklSGVHxUkFRxVHZUjFSaVGJUaFSLVH1U",
    "jlT6VoNXd1dqV2lXYVdmV2RXfFccWUlZR1lIWURZVFm+WbtZ1Fm5Wa5Z0VnGWdBZzVnLWdNZylmvWbNZ0lnFWV9bZFtjW5dbmluYW5xbmVubWxpcSFxFXEZct1yhXLhcqVyrXLFcs1wYXhpeFl4VXhteEV54Xppel16cXpVell72XiZfJ18pX4BfgV9/X3xf3V/gX/1f",
    "9V//Xw9gFGAvYDVgFmAqYBVgIWAnYClgK2AbYBZiFWI/Yj5iQGJ/YslizGLEYr9iwmK5YtJi22KrYtNi1GLLYshiqGK9Yrxi0GLZYsdizWK1YtpisWLYYtZi12LGYqxizmI+ZadlvGX6ZRRmE2YMZgZmAmYOZgBmD2YVZgpmB2YNZwtnbWeLZ5VncWecZ3Nnd2eHZ51n",
    "l2dvZ3Bnf2eJZ35nkGd1Z5pnk2d8Z2pncmcja2ZrZ2t/axNsG2zjbOhs82yxbMxs5WyzbL1svmy8bOJsq2zVbNNsuGzEbLlswWyubNdsxWzxbL9su2zhbNtsymysbO9s3GzWbOBslXCOcJJwinCZcCxyLXI4ckhyZ3JpcsByznLZctdy0HKpc6hzn3Orc6VzPXWddZl1",
    "mnWEdsJ28nb0duV3/Xc+eUB5QXnJech5enp5evp6/nxUf4x/i38FgLqApYCigLGAoYCrgKmAtICqgK+A5YH+gQ2Cs4KdgpmCrYK9gp+CuYKxgqyCpYKvgriCo4Kwgr6Ct4JOhnGGHVJoiMuOzo/Uj9GPtZC4kLGQtpDHkdGRd5WAlRyWQJY/ljuWRJZClrmW6JZSl16X",
    "n06tTq5O4U+1T69Pv0/gT9FPz0/dT8NPtk/YT99Pyk/XT65P0E/ET8JP2k/OT95Pt09XUZJRkVGgUU5SQ1JKUk1STFJLUkdSx1LJUsNSwVINU1dTe1OaU9tTrFTAVKhUzlTJVLhUplSzVMdUwlS9VKpUwVTEVMhUr1SrVLFUu1SpVKdUv1T/VoJXi1egV6NXolfOV65X",
    "k1dVWVFZT1lOWVBZ3FnYWf9Z41noWQNa5VnqWdpZ5lkBWvtZaVujW6ZbpFuiW6VbAVxOXE9cTVxLXNlc0lz3XR1eJV4fXn1eoF6mXvpeCF8tX2VfiF+FX4pfi1+HX4xfiV8SYB1gIGAlYA5gKGBNYHBgaGBiYEZgQ2BsYGtgamBkYEFi3GIWYwlj/GLtYgFj7mL9Ygdj",
    "8WL3Yu9i7GL+YvRiEWMCYz9lRWWrZb1l4mUlZi1mIGYnZi9mH2YoZjFmJGb3Zv9n02fxZ9Rn0GfsZ7Znr2f1Z+ln72fEZ9FntGfaZ+VnuGfPZ95n82ewZ9ln4mfdZ9JnamuDa4ZrtWvSa9drH2zJbAttMm0qbUFtJW0MbTFtHm0XbTttPW0+bTZtG231bDltJ204bSlt",
    "Lm01bQ5tK22rcLpws3CscK9wrXC4cK5wpHAwcnJyb3J0culy4HLhcrdzynO7c7JzzXPAc7NzGnUtdU91THVOdUt1q3WkdaV1onWjdXh2hnaHdoh2yHbGdsN2xXYBd/l2+HYJdwt3/nb8dgd33HcCeBR4DHgNeEZ5SXlIeUd5uXm6edF50nnLeX96gXr/ev16fXwCfQV9",
    "AH0JfQd9BH0GfTh/jn+/fwSAEIANgBGANoDWgOWA2oDDgMSAzIDhgNuAzoDegOSA3YD0gSKC54IDgwWD44LbguaCBIPlggKDCYPSgteC8YIBg9yC1ILRgt6C04Lfgu+CBoNQhnmGe4Z6hk2Ia4iBidSJCIoCigOKnoygjHSNc420jc2OzI7wj+aP4o/qj+WP7Y/rj+SP",
    "6I/KkM6QwZDDkEuRSpHNkYKVUJZLlkyWTZZil2mXy5ftl/OXAZiomNuY35iWmZmZWE6zTgxQDVAjUO9PJlAlUPhPKVAWUAZQPFAfUBpQElARUPpPAFAUUChQ8U8hUAtQGVAYUPNP7k8tUCpQ/k8rUAlQfFGkUaVRolHNUcxRxlHLUVZSXFJUUltSXVIqU39Tn1OdU99T",
    "6FQQVQFVN1X8VOVU8lQGVfpUFFXpVO1U4VQJVe5U6lTmVCdVB1X9VA9VA1cEV8JX1FfLV8NXCVgPWVdZWFlaWRFaGFocWh9aG1oTWuxZIFojWilaJVoMWglaa1tYXLBbs1u2W7Rbrlu1W7lbuFsEXFFcVVxQXO1c/Vz7XOpc6FzwXPZcAV30XO5dLV4rXqterV6nXjFf",
    "kl+RX5BfWWBjYGVgUGBVYG1gaWBvYIRgn2CaYI1glGCMYIVglmBHYvNiCGP/Yk5jPmMvY1VjQmNGY09jSWM6Y1BjPWMqYytjKGNNY0xjSGVJZZllwWXFZUJmSWZPZkNmUmZMZkVmQWb4ZhRnFWcXZyFoOGhIaEZoU2g5aEJoVGgpaLNoF2hMaFFoPWj0Z1BoQGg8aENo",
    "KmhFaBNoGGhBaIpriWu3ayNsJ2wobCZsJGzwbGptlW2IbYdtZm14bXdtWW2TbWxtiW1ubVptdG1pbYxtim15bYVtZW2Ubcpw2HDkcNlwyHDPcDlyeXL8cvly/XL4cvdyhnPtcwl07nPgc+pz3nNUdV11XHVadVl1vnXFdcd1snWzdb11vHW5dcJ1uHWLdrB2ynbNds52",
    "KXcfdyB3KHfpdzB4J3g4eB14NHg3eCV4LXggeB94MnhVeVB5YHlfeVZ5XnldeVd5WnnkeeN553nfeeZ56XnYeYR6iHrZegZ7EXuJfCF9F30LfQp9IH0ifRR9EH0VfRp9HH0NfRl9G306f19/lH/Ff8F/BoAYgBWAGYAXgD2AP4DxgAKB8IAFge2A9IAGgfiA84AIgf2A",
    "CoH8gO+A7YHsgQCCEIIqgiuCKIIsgruCK4NSg1SDSoM4g1CDSYM1gzSDT4MygzmDNoMXg0CDMYMog0ODVIaKhqqGk4akhqmGjIajhpyGcIh3iIGIgoh9iHmIGIoQig6KDIoVigqKF4oTihaKD4oRikiMeox5jKGMoox3jayO0o7Ujs+OsY8BkAaQ948AkPqP9I8DkP2P",
    "BZD4j5WQ4ZDdkOKQUpFNkUyR2JHdkdeR3JHZkYOVYpZjlmGWW5ZdlmSWWJZelruW4pismaia2JolmzKbPJt+TnpQfVBcUEdQQ1BMUFpQSVBlUHZQTlBVUHVQdFB3UE9QD1BvUG1QXFGVUfBRalJvUtJS2VLYUtVSEFMPUxlTP1NAUz5Tw1P8ZkZValVmVURVXlVhVUNV",
    "SlUxVVZVT1VVVS9VZFU4VS5VXFUsVWNVM1VBVVdVCFcLVwlX31cFWApYBljgV+RX+lcCWDVY91f5VyBZYlk2WkFaSVpmWmpaQFo8WmJaWlpGWkpacFvHW8VbxFvCW79bxlsJXAhcB1xgXFxcXVwHXQZdDl0bXRZdIl0RXSldFF0ZXSRdJ10XXeJdOF42XjNeN163Xrhe",
    "tl61Xr5eNV83X1dfbF9pX2tfl1+ZX55fmF+hX6BfnF9/YKNgiWCgYKhgy2C0YOZgvWDFYLtgtWDcYLxg2GDVYMZg32C4YNpgx2AaYhtiSGKgY6djcmOWY6JjpWN3Y2djmGOqY3FjqWOJY4Njm2NrY6hjhGOIY5ljoWOsY5Jjj2OAY3tjaWNoY3pjXWVWZVFlWWVXZV9V",
    "T2VYZVVlVGWcZZtlrGXPZctlzGXOZV1mWmZkZmhmZmZeZvlm11IbZ4For2iiaJNotWh/aHZosWinaJdosGiDaMRorWiGaIVolGidaKhon2ihaIJoMmu6a+tr7GsrbI5tvG3zbdltsm3hbcxt5G37bfptBW7Hbcttr23Rba5t3m35bbht9231bcVt0m0abrVt2m3rbdht",
    "6m3xbe5t6G3GbcRtqm3sbb9t5m35cAlxCnH9cO9wPXJ9coFyHHMbcxZzE3MZc4dzBXQKdAN0BnT+cw104HT2dPd0HHUidWV1ZnVidXB1j3XUddV1tXXKdc11jnbUdtJ223Y3dz53PHc2dzh3OndreEN4TnhleWh5bXn7eZJ6lXogeyh7G3sseyZ7GXseey57knyXfJV8",
    "Rn1DfXF9Ln05fTx9QH0wfTN9RH0vfUJ9Mn0xfT1/nn+af8x/zn/SfxyASoBGgC+BFoEjgSuBKYEwgSSBAoI1gjeCNoI5go6DnoOYg3iDooOWg72Dq4OSg4qDk4OJg6CDd4N7g3yDhoOng1WGal/HhsCGtobEhrWGxobLhrGGr4bJhlOInoiIiKuIkoiWiI2Ii4iTiY+J",
    "KoodiiOKJYoxii2KH4obiiKKSYxajKmMrIyrjKiMqoynjGeNZo2+jbqN247fjhmQDZAakBeQI5AfkB2QEJAVkB6QIJAPkCKQFpAbkBSQ6JDtkP2QV5HOkfWR5pHjkeeR7ZHpkYmVapZ1lnOWeJZwlnSWdpZ3lmyWwJbqlumW4HrfegKYA5ham+WcdZ5/nqWeu56iUI1Q",
    "hVCZUJFQgFCWUJhQmlAAZ/FRclJ0UnVSaVLeUt1S21JaU6VTe1WAVadVfFWKVZ1VmFWCVZxVqlWUVYdVi1WDVbNVrlWfVT5VslWaVbtVrFWxVX5ViVWrVZlVDVcvWCpYNFgkWDBYMVghWB1YIFj5WPpYYFl3Wppaf1qSWptap1pzW3Fb0lvMW9Nb0FsKXAtcMVxMXVBd",
    "NF1HXf1dRV49XkBeQ15+XspewV7CXsRePF9tX6lfql+oX9Fg4WCyYLZg4GAcYSNh+mAVYfBg+2D0YGhh8WAOYfZgCWEAYRJhH2JJYqNjjGPPY8Bj6WPJY8ZjzWPSY+Nj0GPhY9Zj7WPuY3Zj9GPqY9tjUmTaY/ljXmVmZWJlY2WRZZBlr2VuZnBmdGZ2Zm9mkWZ6Zn5m",
    "d2b+Zv9mH2cdZ/po1WjgaNho12gFad9o9WjuaOdo+WjSaPJo42jLaM1oDWkSaQ5pyWjaaG5p+2g+azprPWuYa5ZrvGvvay5sL2wsbC9uOG5UbiFuMm5nbkpuIG4lbiNuG25bblhuJG5Wbm5uLW4mbm9uNG5NbjpuLG5Dbh1uPm7LboluGW5ObmNuRG5ybmluX24ZcRpx",
    "JnEwcSFxNnFucRxxTHKEcoByNnMlczRzKXM6dCp0M3QidCV0NXQ2dDR0L3QbdCZ0KHQldSZ1a3VqdeJ123Xjddl12HXedeB1e3Z8dpZ2k3a0dtx2T3ftd114bHhveA16CHoLegV6AHqYepd6lnrleuN6SXtWe0Z7UHtSe1R7TXtLe097UXuffKV8Xn1QfWh9VX0rfW59",
    "cn1hfWZ9Yn1wfXN9hFXUf9V/C4BSgIWAVYFUgUuBUYFOgTmBRoE+gUyBU4F0gRKCHILpgwOE+IMNhOCDxYMLhMGD74Pxg/SDV4QKhPCDDITMg/2D8oPKgziEDoQEhNyDB4TUg9+DW4bfhtmG7YbUhtuG5IbQht6GV4jBiMKIsYiDiZaJO4pgilWKXoo8ikGKVIpbilCK",
    "Roo0ijqKNopWimGMgoyvjLyMs4y9jMGMu4zAjLSMt4y2jL+MuIyKjYWNgY3Ojd2Ny43ajdGNzI3bjcaN+474jvyOnI8ukDWQMZA4kDKQNpACkfWQCZH+kGORZZHPkRSSFZIjkgmSHpINkhCSB5IRkpSVj5WLlZGVk5WSlY6VipaOlouWfZaFloaWjZZyloSWwZbFlsSW",
    "xpbHlu+W8pbMlwWYBpgImOeY6pjvmOmY8pjtmK6ZrZnDns2e0Z6CTq1QtVCyULNQxVC+UKxQt1C7UK9Qx1B/UndSfVLfUuZS5FLiUuNSL1PfVehV01XmVc5V3FXHVdFV41XkVe9V2lXhVcVVxlXlVclVElcTV15YUVhYWFdYWlhUWGtYTFhtWEpYYlhSWEtYZ1nBWsla",
    "zFq+Wr1avFqzWsJaslppXW9dTF55XsleyF4SX1lfrF+uXxphD2FIYR9h82AbYflgAWEIYU5hTGFEYU1hPmE0YSdhDWEGYTdhIWIiYhNkPmQeZCpkLWQ9ZCxkD2QcZBRkDWQ2ZBZkF2QGZGxln2WwZZdmiWaHZohmlmaEZphmjWYDZ5RpbWlaaXdpYGlUaXVpMGmCaUpp",
    "aGlraV5pU2l5aYZpXWljaVtpR2tya8Brv2vTa/1rom6vbtNutm7CbpBunW7HbsVupW6Ybrxuum6rbtFulm6cbsRu1G6qbqdutG5OcVlxaXFkcUlxZ3FccWxxZnFMcWVxXnFGcWhxVnE6clJyN3NFcz9zPnNvdFp0VXRfdF50QXQ/dFl0W3RcdHZ1eHUAdvB1AXbydfF1",
    "+nX/dfR183Xedt92W3drd2Z3Xndjd3l3andsd1x3ZXdod2J37neOeLB4l3iYeIx4iXh8eJF4k3h/eHp5f3mBeSyEvXkcehp6IHoUeh96HnqfeqB6d3vAe2B7bntne7F8s3y1fJN9eX2RfYF9j31bfW5/aX9qf3J/qX+of6R/VoBYgIaAhIBxgXCBeIFlgW6Bc4FrgXmB",
    "eoFmgQWCR4KChHeEPYQxhHWEZoRrhEmEbIRbhDyENYRhhGOEaYRthEaEXoZchl+G+YYThwiHB4cAh/6G+4YChwOHBocKh1mI34jUiNmI3IjYiN2I4YjKiNWI0oicieOJa4pyinOKZoppinCKh4p8imOKoIpxioWKbYpiim6KbIp5inuKPopoimKMioyJjMqMx4zIjMSM",
    "sozDjMKMxYzhjd+N6I3vjfON+o3qjeSN5o2yjgOPCY/+jgqPn4+yj0uQSpBTkEKQVJA8kFWQUJBHkE+QTpBNkFGQPpBBkBKRF5FskWqRaZHJkTeSV5I4kj2SQJI+kluSS5JkklGSNJJJkk2SRZI5kj+SWpKYlZiWlJaVls2Wy5bJlsqW95b7lvmW9pZWl3SXdpcQmBGY",
    "E5gKmBKYDJj8mPSY/Zj+mLOZsZm0meGa6ZyCng6fE58gn+dQ7lDlUNZQ7VDaUNVQz1DRUPFQzlDpUGJR81GDUoJSMVOtU/5VAFYbVhdW/VUUVgZWCVYNVg5W91UWVh9WCFYQVvZVGFcWV3VYfliDWJNYilh5WIVYfVj9WCVZIlkkWWpZaVnhWuZa6VrXWtZa2FrjWnVb",
    "3lvnW+Fb5VvmW+hb4lvkW99bDVxiXIRdh11bXmNeVV5XXlRe017WXgpfRl9wX7lfR2E/YUthd2FiYWNhX2FaYVhhdWEqYodkWGRUZKRkeGRfZHpkUWRnZDRkbWR7ZHJloWXXZdZlomaoZp1mnGmoaZVpwWmuadNpy2mbabdpu2mrabRp0GnNaa1pzGmmacNpo2lJa0xr",
    "M2wzbxRv/m4Tb/RuKW8+byBvLG8PbwJvIm//bu9uBm8xbzhvMm8jbxVvK28vb4hvKm/sbgFv8m7MbvdulHGZcX1xinGEcZJxPnKScpZyRHNQc2R0Y3RqdHB0bXQEdZF1J3YNdgt2CXYTduF243aEd313f3dhd8F4n3ineLN4qXijeI55j3mNeS56MXqqeql67XrveqF7",
    "lXuLe3V7l3ude5R7j3u4e4d7hHu5fL18vny7fbB9nH29fb59oH3KfbR9sn2xfbp9on2/fbV9uH2tfdJ9x32sfXB/4H/hf99/XoBagIeAUIGAgY+BiIGKgX+BgoHngfqBB4IUgh6CS4LJhL+ExoTEhJmEnoSyhJyEy4S4hMCE04SQhLyE0YTKhD+HHIc7hyKHJYc0hxiH",
    "VYc3hymH84gCifSI+Yj4iP2I6Igaie+IpoqMip6Ko4qNiqGKk4qkiqqKpYqoipiKkYqaiqeKaoyNjIyM04zRjNKMa42ZjZWN/I0UjxKPFY8Tj6OPYJBYkFyQY5BZkF6QYpBdkFuQGZEYkR6RdZF4kXeRdJF4koCShZKYkpaSe5KTkpySqJJ8kpGSoZWolamVo5WllaSV",
    "mZaclpuWzJbSlgCXfJeFl/aXF5gYmK+YsZgDmQWZDJkJmcGZr5qwmuaaQZtCm/Sc9pzznLyeO59KnwRRAFH7UPVQ+VACUQhRCVEFUdxRh1KIUolSjVKKUvBSslMuVjtWOVYyVj9WNFYpVlNWTlZXVnRWNlYvVjBWgFifWJ5Ys1icWK5YqVimWG1ZCVv7Wgtb9VoMWwhb",
    "7lvsW+lb61tkXGVcnV2UXWJeX15hXuJe2l7fXt1e417gXkhfcV+3X7VfdmFnYW5hXWFVYYJhfGFwYWthfmGnYZBhq2GOYaxhmmGkYZRhrmEuYmlkb2R5ZJ5ksmSIZJBksGSlZJNklWSpZJJkrmStZKtkmmSsZJlkomSzZHVld2V4Za5mq2a0ZrFmI2ofauhpAWoeahlq",
    "/WkhahNqCmrzaQJqBWrtaRFqUGtOa6RrxWvGaz9vfG+Eb1FvZm9Ub4ZvbW9bb3hvbm+Ob3pvcG9kb5dvWG/Vbm9vYG9fb59xrHGxcahxVnKbck5zV3NpdIt0g3R+dIB0f3Ugdil2H3YkdiZ2IXYidpp2unbkdo53h3eMd5F3i3fLeMV4unjKeL541Xi8eNB4P3o8ekB6",
    "PXo3ejt6r3queq17sXvEe7R7xnvHe8F7oHvMe8p84H30fe99+33Yfex93X3ofeN92n3efel9nn3ZffJ9+X11f3d/r3/pfyaAm4GcgZ2BoIGagZiBF4U9hRqF7oQshS2FE4URhSOFIYUUheyEJYX/hAaFgod0h3aHYIdmh3iHaIdZh1eHTIdTh1uIXYgQiQeJEokTiRWJ",
    "Com8itKKx4rEipWKy4r4irKKyYrCir+KsIrWis2Ktoq5ituKTIxOjGyM4IzejOaM5IzsjO2M4ozjjNyM6ozhjG2Nn42jjSuOEI4djiKOD44pjh+OIY4ejrqOHY8bjx+PKY8mjyqPHI8ejyWPaZBukGiQbZB3kDCRLZEnkTGRh5GJkYuRg5HFkruSt5LqkqyS5JLBkrOS",
    "vJLSkseS8JKykq2VsZUElwaXB5cJl2CXjZeLl4+XIZgrmByYs5gKmROZEpkYmd2Z0JnfmduZ0ZnVmdKZ2Zm3mu6a75onm0WbRJt3m2+bBp0JnQOdqZ6+ns6eqFhSnxJRGFEUURBRFVGAUapR3VGRUpNS81JZVmtWeVZpVmRWeFZqVmhWZVZxVm9WbFZiVnZWwVi+WMdY",
    "xVhuWR1bNFt4W/BbDlxKX7JhkWGpYYphzWG2Yb5hymHIYTBixWTBZMtku2S8ZNpkxGTHZMJkzWS/ZNJk1GS+ZHRlxmbJZrlmxGbHZrhmPWo4ajpqWWpralhqOWpEamJqYWpLakdqNWpfakhqWWt3awVswm+xb6Fvw2+kb8Fvp2+zb8BvuW+2b6ZvoG+0b75xyXHQcdJx",
    "yHHVcblxznHZcdxxw3HEcWhznHSjdJh0n3SedOJ0DHUNdTR2OHY6dud25Xagd553n3eld+h42njseOd4pnlNek56RnpMekt6unrZexF8yXvke9t74Xvpe+Z71XzWfAp+EX4Ifht+I34efh1+CX4Qfnl/sn/wf/F/7n8ogLOBqYGogfuBCIJYglmCSoVZhUiFaIVphUOF",
    "SYVthWqFXoWDh5+Hnoeih42HYYgqiTKJJYkriSGJqommieaK+orrivGKAIvciueK7or+igGLAov3iu2K84r2ivyKa4xtjJOM9IxEjjGONI5CjjmONY47jy+POI8zj6iPpo91kHSQeJBykHyQepA0kZKRIJM2k/iSM5MvkyKT/JIrkwSTGpMQkyaTIZMVky6TGZO7laeW",
    "qJaqltWWDpcRlxaXDZcTlw+XW5dcl2aXmJcwmDiYO5g3mC2YOZgkmBCZKJkemRuZIZkame2Z4pnxmbiavJr7mu2aKJuRmxWdI50mnSidEp0bndie1J6Nn5yfKlEfUSFRMlH1Uo5WgFaQVoVWh1aPVtVY01jRWM5YMFsqWyRbels3XGhcvF26Xb1duF1rXkxfvV/JYcJh",
    "x2HmYcthMmI0Ys5kymTYZOBk8GTmZOxk8WTiZO1kgmWDZdlm1maAapRqhGqiapxq22qjan5ql2qQaqBqXGuua9prCGzYb/Fv32/gb9tv5G/rb+9vgG/sb+Fv6W/Vb+5v8G/ncd9x7nHmceVx7XHscfRx4HE1ckZycHNyc6l0sHSmdKh0RnZCdkx26nazd6p3sHesd6d3",
    "rXfvd/d4+nj0eO94AXmneap5V3q/egd8DXz+e/d7DHzge+B83HzefOJ833zZfN18Ln4+fkZ+N34yfkN+K349fjF+RX5BfjR+OX5IfjV+P34vfkR/83/8f3GAcoBwgG+Ac4DGgcOBuoHCgcCBv4G9gcmBvoHogQmCcYKqhYSFfoWchZGFlIWvhZuFh4WohYqFZ4bAh9GH",
    "s4fSh8aHq4e7h7qHyIfLhzuJNolEiTiJPYmsiQ6LF4sZixuLCosgix2LBIsQi0GMP4xzjPqM/Yz8jPiM+4yojUmOS45IjkqORI8+j0KPRY8/j3+QfZCEkIGQgpCAkDmRo5GekZyRTZOCkyiTdZNKk2WTS5MYk36TbJNbk3CTWpNUk8qVy5XMlciVxpWxlriW1pYclx6X",
    "oJfTl0aYtpg1mQGa/5mum6ubqputmzudP52Lns+e3p7cnt2e254+n0uf4lOVVq5W2VjYWDhbXV/jYTNi9GTyZP5kBmX6ZPtk92S3ZdxmJmezaqxqw2q7arhqwmquaq9qX2t4a69rCXALcP5vBnD6bxFwD3D7cfxx/nH4cXdzdXOndL90FXVWdlh2Una9d793u3e8dw55",
    "rnlhemJ6YHrEesV6K3wnfCp8HnwjfCF853xUflV+Xn5afmF+Un5Zfkh/+X/7f3eAdoDNgc+BCoLPhamFzYXQhcmFsIW6hbmFpoXvh+yH8ofgh4aJson0iSiLOYssiyuLUIwFjVmOY45mjmSOX45VjsCOSY9Nj4eQg5CIkKuRrJHQkZSTipOWk6KTs5Ouk6yTsJOYk5qT",
    "l5PUldaV0JXVleKW3JbZltuW3pYkl6OXppetl/mXTZhPmEyYTphTmLqYPpk/mT2ZLpmlmQ6awZoDmwabT5tOm02bypvJm/2byJvAm1GdXZ1gneCeFZ8snzNRpVbeWN9Y4lj1W5Cf7F7yYfdh9mH1YQBlD2XgZt1m5Wrdatpq02obcB9wKHAacB1wFXAYcAZyDXJYcqJy",
    "eHN6c710ynTjdId1hnVfdmF2x3cZebF5a3ppej58P3w4fD18N3xAfGt+bX55fml+an6Ff3N+tn+5f7h/2IHphd2F6oXVheSF5YX3hfuHBYgNiPmH/odgiV+JVoleiUGLXItYi0mLWotOi0+LRotZiwiNCo18jnKOh452jmyOeo50jlSPTo+tj4qQi5Cxka6R4ZPRk9+T",
    "w5PIk9yT3ZPWk+KTzZPYk+ST15Pok9yVtJbjliqXJ5dhl9yX+5demFiYW5i8mEWZSZkWmhmaDZvom+eb1pvbm4mdYZ1ynWqdbJ2Snpeek560nvhSqFa3VrZWtFa8VuRYQFtDW31b9lvJXfhh+mEYZRRlGWXmZidn7Go+cDBwMnAQcntzz3RidmV2JnkqeSx5K3nHevZ6",
    "THxDfE1873zwfK6PfX58foJ+TH8AgNqBZoL7hfmFEYb6hQaGC4YHhgqGFIgViGSJuon4iXCLbItmi2+LX4triw+NDY2JjoGOhY6CjrSRy5EYlAOU/ZPhlTCXxJhSmVGZqJkrmjCaN5o1mhOcDZx5nrWe6J4vn1+fY59hnzdROFHBVsBWwlYUWWxczV38Yf5hHWUcZZVl",
    "6Wb7agRr+mqya0xwG3KnctZ01HRpdtN3UHyPfox+vH8Xhi2GGoYjiCKIIYgfiGqJbIm9iXSLd4t9ixONio6NjouOX4+vj7qRLpQzlDWUOpQ4lDKUK5TilTiXOZcyl/+XZ5hlmFeZRZpDmkCaPprPmlSbUZstnCWcr520ncKduJ2dnu+eGZ9cn2afZ588UTtRyFbKVslW",
    "f1vUXdJdTl//YSRlCmtha1FwWHCAc+R0inVudmx2s3lgfF98foB9gN+BcolvifyJgIsWjReNkY6TjmGPSJFElFGUUpQ9lz6Xw5fBl2uYVZlVmk2a0poam0mcMZw+nDuc053XnTSfbJ9qn5SfzFbWXQBiI2UrZSpl7GYQa9p0ynpkfGN8ZXyTfpZ+lH7igTiGP4YxiIqL",
    "kJCPkGOUYJRklGiXb5hcmVqaW5pXmtOa1JrRmlScV5xWnOWdn570ntFW6VgsZV5wcXZydtd3UH+IfzaIOYhiiJOLkouWi3eCG43AkWqUQpdIl0SXxpdwmF+aIptYm1+c+Z36nXyefZ4Hn3efcp/zXhZrY3BsfG58O4jAiaGOwZFylHCUcZhemdaaI5vMnmRw2neai3eU",
    "yZdimmWanH6ci6qOxZF9lH6UfJR3nHic955UjH+UGp4ocmqaMZsbnh6ecnz+MJ0wnjAFMEEwQjBDMEQwRTBGMEcwSDBJMEowSzBMME0wTjBPMFAwUTBSMFMwVDBVMFYwVzBYMFkwWjBbMFwwXTBeMF8wYDBhMGIwYzBkMGUwZjBnMGgwaTBqMGswbDBtMG4wbzBwMHEw",
    "cjBzMHQwdTB2MHcweDB5MHowezB8MH0wfjB/MIAwgTCCMIMwhDCFMIYwhzCIMIkwijCLMIwwjTCOMI8wkDCRMJIwkzChMKIwozCkMKUwpjCnMKgwqTCqMKswrDCtMK4wrzCwMLEwsjCzMLQwtTC2MLcwuDC5MLowuzC8ML0wvjC/MMAwwTDCMMMwxDDFMMYwxzDIMMkw",
    "yjDLMMwwzTDOMM8w0DDRMNIw0zDUMNUw1jDXMNgw2TDaMNsw3DDdMN4w3zDgMOEw4jDjMOQw5TDmMOcw6DDpMOow6zDsMO0w7jDvMPAw8TDyMPMw9DD1MPYwFAQVBAEEFgQXBBgEGQQaBBsEHAQjBCQEJQQmBCcEKAQpBCoEKwQsBC0ELgQvBDAEMQQyBDMENAQ1BFEE",
    "NgQ3BDgEOQQ6BDsEPAQ9BD4EPwRABEEEQgRDBEQERQRGBEcESARJBEoESwRMBE0ETgRPBGAkYSRiJGMkZCRlJGYkZyRoJGkkdCR1JHYkdyR4JHkkeiR7JHwkfSQ=",
);

#[rustfmt::skip]
const COMPOUND_BIG5_E1_B64: &str = concat!(
    "Qk5cTvVRGlOCUwdODE5HTo1O11YM+m5cc18PTodRDk4uTpNOwk7JTshOmFH8UmxTuVMgVwNZLFkQXP9d4WWza8xrFGw/cjFOPE7oTtxO6U7hTt1O2k4MUhxTTFMiVyNXF1kvWYFbhFsSXDtcdFxzXARegF6CXslfCWJQYhVsNmxDbD9sO2yucrByinO4eYqAHpYOTxhP",
    "LE/1ThRP8U4AT/dOCE8dTwJPBU8iTxNPBE/0ThJPsVETUglSEFKmUiJTH1NNU4pTB1ThVt9WLlcqVzRXPFmAWXxZhVl7WX5Zd1l/WVZbFVwlXHxcelx7XH5c3111XoReAl8aX3Rf1V/UX89fXGJeYmRiYWJmYmJiWWJgYlpiZWLvZe5lPmc5ZzhnO2c6Zz9nPGczZxhs",
    "RmxSbFxsT2xKbFRsS2xMbHFwXnK0crVyjnMqdX92dXpRf3iCfIKAgn2Cf4JNhn6JmZCXkJiQm5CUkCKWJJYgliOWVk87T2JPSU9TT2RPPk9nT1JPX09BT1hPLU8zTz9PYU+PUblRHFIeUiFSrVKuUglTY1NyU45Tj1MwVDdUKlRUVEVUGVQcVCVUGFQ9VE9UQVQoVCRU",
    "R1TuVudW5VZBV0VXTFdJV0tXUlcGWUBZplmYWaBZl1mOWaJZkFmPWadZoVmOW5JbKFwqXI1cj1yIXItciVySXIpchlyTXJVc4F0KXg5ei16JXoxeiF6NXgVfHV94X3Zf0l/RX9Bf7V/oX+5f81/hX+Rf41/6X+9f91/7XwBg9F86YoNijGKOYo9ilGKHYnFie2J6YnBi",
    "gWKIYndifWJyYnRiN2XwZfRl82XyZfVlRWdHZ1lnVWdMZ0hnXWdNZ1pnS2fQaxlsGmx4bGdsa2yEbItsj2xxbG9saWyabG1sh2yVbJxsZmxzbGVse2yObHRwenBjcr9yvXLDcsZywXK6csVylXOXc5NzlHOSczp1OXWUdZV1gXY9eTSAlYCZgJCAkoCcgJCCj4KFgo6C",
    "kYKTgoqCg4KEgniMyY+/j5+QoZClkJ6Qp5CgkDCWKJYvli2WM06YT3xPhU99T4BPh092T3RPiU+ET3dPTE+XT2pPmk95T4FPeE+QT5xPlE+eT5JPgk+VT2tPbk+eUbxRvlE1UjJSM1JGUjFSvFIKUwtTPFOSU5RTh1R/VIFUkVSCVIhUa1R6VH5UZVRsVHRUZlSNVG9U",
    "YVRgVJhUY1RnVGRU91b5Vm9XcldtV2tXcVdwV3ZXgFd1V3tXc1d0V2JXaFd9VwxZRVm1WbpZz1nOWbJZzFnBWbZZvFnDWdZZsVm9WcBZyFm0WcdZYltlW5NblVtEXEdcrlykXKBctVyvXKhcrFyfXKNcrVyiXKpcp1ydXKVctlywXKZcF14UXhleKF8iXyNfJF9UX4Jf",
    "fl99X95f5V8tYCZgGWAyYAtgNGAKYBdgM2AaYB5gLGAiYA1gEGAuYBNgEWAMYAlgHGAUYj1irWK0YtFivmKqYrZiymKuYrNir2K7YqlisGK4Yj1lqGW7ZQlm/GUEZhJmCGb7ZQNmC2YNZgVm/WURZhBm9mYKZ4VnbGeOZ5Jndmd7Z5hnhmeEZ3RnjWeMZ3pnn2eRZ5ln",
    "g2d9Z4FneGd5Z5RnJWuAa35r3msdbJNs7GzrbO5s2Wy2bNRsrWznbLds0GzCbLpsw2zGbO1s8mzSbN1stGyKbJ1sgGzebMBsMG3NbMdssGz5bM9s6WzRbJRwmHCFcJNwhnCEcJFwlnCCcJpwg3BqctZyy3LYcsly3HLSctRy2nLMctFypHOhc61zpnOic6BzrHOdc910",
    "6HQ/dUB1PnWMdZh1r3bzdvF28Hb1dvh3/Hf5d/t3+nf3d0J5P3nFeXh6e3r7enV8/Xw1gI+AroCjgLiAtYCtgCCCoILAgquCmoKYgpuCtYKngq6CvIKegrqCtIKogqGCqYLCgqSCw4K2gqKCcIZvhm2GboZWjNKPy4/Tj82P1o/Vj9ePspC0kK+Qs5CwkDmWPZY8ljqW",
    "Q5bNT8VP00+yT8lPy0/BT9RP3E/ZT7tPs0/bT8dP1k+6T8BPuU/sT0RSSVLAUsJSPVN8U5dTllOZU5hTulShVK1UpVTPVMNUDYO3VK5U1lS2VMVUxlSgVHBUvFSiVL5UclTeVLBUtVeeV59XpFeMV5dXnVebV5RXmFePV5lXpVeaV5VX9FgNWVNZ4VneWe5ZAFrxWd1Z",
    "+ln9WfxZ9lnkWfJZ91nbWelZ81n1WeBZ/ln0We1ZqFtMXNBc2FzMXNdcy1zbXN5c2lzJXMdcylzWXNNc1FzPXMhcxlzOXN9c+Fz5XSFeIl4jXiBeJF6wXqReol6bXqNepV4HXy5fVl+GXzdgOWBUYHJgXmBFYFNgR2BJYFtgTGBAYEJgX2AkYERgWGBmYG5gQmJDYs9i",
    "DWMLY/ViDmMDY+ti+WIPYwxj+GL2YgBjE2MUY/piFWP7YvBiQWVDZaplv2U2ZiFmMmY1ZhxmJmYiZjNmK2Y6Zh1mNGY5Zi5mD2cQZ8Fn8mfIZ7pn3Ge7Z/hn2GfAZ7dnxWfrZ+Rn32e1Z81ns2f3Z/Zn7mfjZ8JnuWfOZ+dn8GeyZ/xnxmftZ8xnrmfmZ9tn+mfJZ8pn",
    "w2fqZ8tnKGuCa4RrtmvWa9hr4GsgbCFsKG00bS1tH208bT9tEm0KbdpsM20EbRltOm0abRFtAG0dbUJtAW0YbTdtA20PbUBtB20gbSxtCG0ibQltEG23cJ9wvnCxcLBwoXC0cLVwqXBBcklySnJscnByc3Jucspy5HLocuty33LqcuZy43KFc8xzwnPIc8VzuXO2c7Vz",
    "tHPrc79zx3O+c8NzxnO4c8tz7HTudC51R3VIdad1qnV5dsR2CHcDdwR3BXcKd/d2+3b6dud36HcGeBF4EngFeBB4D3gOeAl4A3gTeEp5THlLeUV5RHnVec15z3nWec55gHp+etF6AHsBe3p8eHx5fH98gHyBfAN9CH0BfVh/kX+Nf75/B4AOgA+AFIA3gNiAx4DggNGA",
    "yIDCgNCAxYDjgNmA3IDKgNWAyYDPgNeA5oDNgP+BIYKUgtmC/oL5ggeD6IIAg9WCOoPrgtaC9ILsguGC8oL1ggyD+4L2gvCC6oLkguCC+oLzgu2Cd4Z0hnyGc4ZBiE6IZ4hqiGmI04kEigeKco3jj+GP7o/gj/GQvZC/kNWQxZC+kMeQy5DIkNSR05FUlk+WUZZTlkqW",
    "TpYeUAVQB1ATUCJQMFAbUPVP9E8zUDdQLFD2T/dPF1AcUCBQJ1A1UC9QMVAOUFpRlFGTUcpRxFHFUchRzlFhUlpSUlJeUl9SVVJiUs1SDlOeUyZV4lQXVRJV51TzVORUGlX/VARVCFXrVBFVBVXxVApV+1T3VPhU4FQOVQNVC1UBVwJXzFcyWNVX0le6V8ZXvVe8V7hX",
    "tle/V8dX0Fe5V8FXDllKWRlaFlotWi5aFVoPWhdaCloeWjNabFunW61brFsDXFZcVFzsXP9c7lzxXPdcAF35XCleKF6oXq5eql6sXjNfMF9nX11gWmBnYEFgomCIYIBgkmCBYJ1gg2CVYJtgl2CHYJxgjmAZYkZi8mIQY1ZjLGNEY0VjNmNDY+RjOWNLY0pjPGMpY0Fj",
    "NGNYY1RjWWMtY0djM2NaY1FjOGNXY0BjSGNKZUZlxmXDZcRlwmVKZl9mR2ZRZhJnE2cfaBpoSWgyaDNoO2hLaE9oFmgxaBxoNWgraC1oL2hOaERoNGgdaBJoFGgmaChoLmhNaDpoJWggaCxrL2stazFrNGtta4KAiGvma+Rr6Gvja+Jr52slbHptY21kbXZtDW1hbZJt",
    "WG1ibW1tb22RbY1t721/bYZtXm1nbWBtl21wbXxtX22CbZhtL21obYttfm2AbYRtFm2DbXttfW11bZBt3HDTcNFw3XDLcDl/4nDXcNJw3nDgcNRwzXDFcMZwx3DacM5w4XBCcnhyd3J2cgBz+nL0cv5y9nLzcvtyAXPTc9lz5XPWc7xz53Pjc+lz3HPSc9tz1HPdc9pz",
    "13PYc+hz3nTfdPR09XQhdVt1X3WwdcF1u3XEdcB1v3W2dbp1inbJdh13G3cQdxN3EncjdxF3FXcZdxp3IncndyN4LHgieDV4L3goeC54K3gheCl4M3gqeDF4VHlbeU95XHlTeVJ5UXnreex54Hnuee156nnced553XmGeol6hXqLeox6inqHeth6EHsEexN7BXsPewh7",
    "CnsOewl7EnuEfJF8inyMfIh8jXyFfB59HX0RfQ59GH0WfRN9H30SfQ99DH1cf2F/Xn9gf11/W3+Wf5J/w3/Cf8B/FoA+gDmA+oDygPmA9YABgfuAAIEBgi+CJYIzgy2DRIMZg1GDJYNWgz+DQYMmgxyDIoNCg06DG4MqgwiDPINNgxaDJIMggzeDL4Mpg0eDRYNMg1OD",
    "HoMsg0uDJ4NIg1OGUoaihqiGloaNhpGGnoaHhpeGhoaLhpqGhYalhpmGoYanhpWGmIaOhp2GkIaUhkOIRIhtiHWIdohyiICIcYh/iG+Ig4h+iHSIfIgSikeMV4x7jKSMo4x2jXiNtY23jbaN0Y7Tjv6P9Y8CkP+P+48EkPyP9o/WkOCQ2ZDakOOQ35DlkNiQ25DXkNyQ",
    "5JBQkU6RT5HVkeKR2pFcll+WvJbjmN+aL5t/TnBQalBhUF5QYFBTUEtQXVByUEhQTVBBUFtQSlBiUBVQRVBfUGlQa1BjUGRQRlBAUG5Qc1BXUFFQ0FFrUm1SbFJuUtZS01ItU5xTdVV2VTxVTVVQVTRVKlVRVWJVNlU1VTBVUlVFVQxVMlVlVU5VOVVIVS1VO1VAVUtV",
    "ClcHV/tXFFjiV/ZX3Ff0VwBY7Vf9VwhY+FcLWPNXz1cHWO5X41fyV+VX7FfhVw5Y/FcQWOdXAVgMWPFX6VfwVw1YBFhcWWBaWFpVWmdaXlo4WjVabVpQWl9aZVpsWlNaZFpXWkNaXVpSWkRaW1pIWo5aPlpNWjlaTFpwWmlaR1pRWlZaQlpcWnJbblvBW8BbWVweXQtd",
    "HV0aXSBdDF0oXQ1dJl0lXQ9dMF0SXSNdH10uXT5eNF6xXrReuV6yXrNeNl84X5tfll+fX4pgkGCGYL5gsGC6YNNg1GDPYORg2WDdYMhgsWDbYLdgymC/YMNgzWDAYDJjZWOKY4JjfWO9Y55jrWOdY5djq2OOY29jh2OQY25jr2N1Y5xjbWOuY3xjpGM7Y59jeGOFY4Fj",
    "kWONY3BjU2XNZWVmYWZbZllmXGZiZhhneWiHaJBonGhtaG5ormiraFZpb2ijaKxoqWh1aHRosmiPaHdokmh8aGtocmiqaIBocWh+aJtolmiLaKBoiWikaHhoe2iRaIxoimh9aDZrM2s3azhrkWuPa41rjmuMaypswG2rbbRts210bqxt6W3ibbdt9m3UbQBuyG3gbd9t",
    "1m2+beVt3G3dbdtt9G3Kbb1t7W3wbbpt1W3Cbc9tyW3QbfJt0239bddtzW3jbbtt+nANcfdwF3H0cAxx8HAEcfNwEHH8cP9wBnETcQBx+HD2cAtxAnEOcX5ye3J8cn9yHXMXcwdzEXMYcwpzCHP/cg9zHnOIc/Zz+HP1cwR0AXT9cwd0AHT6c/xz/3MMdAt09HMIdGR1",
    "Y3XOddJ1z3XLdcx10XXQdY92iXbTdjl3L3ctdzF3Mnc0dzN3PXcldzt3NXdIeFJ4SXhNeEp4THgmeEV4UHhkeWd5aXlqeWN5a3lhebt5+nn4efZ593mPepR6kHo1e0d7NHslezB7InskezN7GHsqex17MXsrey17L3syezh7Gnsje5R8mHyWfKN8NX09fTh9Nn06fUV9",
    "LH0pfUF9R30+fT99Sn07fSh9Y3+Vf5x/nX+bf8p/y3/Nf9B/0X/Hf89/yX8fgB6AG4BHgEOASIAYgSWBGYEbgS2BH4EsgR6BIYEVgSeBHYEigRGCOIIzgjqCNIIygnSCkIOjg6iDjYN6g3ODpIN0g4+DgYOVg5mDdYOUg6mDfYODg4yDnYObg6qDi4N+g6WDr4OIg5eD",
    "sIN/g6aDh4Oug3aDmoNZhlaGv4a3hsKGwYbFhrqGsIbIhrmGs4a4hsyGtIa7hryGw4a9hr6GUoiJiJWIqIiiiKqImoiRiKGIn4iYiKeImYibiJeIpIisiIyIk4iOiIKJ1onZidWJMIoniiyKHoo5jDuMXIxdjH2MpYx9jXuNeY28jcKNuY2/jcGN2I7ejt2O3I7XjuCO",
    "4Y4kkAuQEZAckAyQIZDvkOqQ8JD0kPKQ85DUkOuQ7JDpkFaRWJFakVORVZHskfSR8ZHzkfiR5JH5keqR65H3keiR7pF6lYaViJV8lm2Wa5Zxlm+Wv5ZqlwSY5ZiXmZtQlVCUUJ5Qi1CjUINQjFCOUJ1QaFCcUJJQglCHUF9R1FESUxFTpFOnU5FVqFWlVa1Vd1VFVqJV",
    "k1WIVY9VtVWBVaNVklWkVX1VjFWmVX9VlVWhVY5VDFcpWDdYGVgeWCdYI1goWPVXSFglWBxYG1gzWD9YNlguWDlYOFgtWCxYO1hhWa9alFqfWnpaolqeWnhaplp8WqVarFqVWq5aN1qEWopal1qDWotaqVp7Wn1ajFqcWo9ak1qdWupbzVvLW9Rb0VvKW85bDFwwXDdd",
    "Q11rXUFdS10/XTVdUV1OXVVdM106XVJdPV0xXVldQl05XUldOF08XTJdNl1AXUVdRF5BXlhfpl+lX6tfyWC5YMxg4mDOYMRgFGHyYAphFmEFYfVgE2H4YPxg/mDBYANhGGEdYRBh/2AEYQthSmKUY7FjsGPOY+Vj6GPvY8NjnWTzY8pj4GP2Y9Vj8mP1Y2Fk32O+Y91j",
    "3GPEY9hj02PCY8djzGPLY8hj8GPXY9ljMmVnZWplZGVcZWhlZWWMZZ1lnmWuZdBl0mV8Zmxme2aAZnFmeWZqZnJmAWcMadNoBGncaCpp7GjqaPFoD2nWaPdo62jkaPZoE2kQafNo4WgHacxoCGlwabRoEWnvaMZoFGn4aNBo/Wj8aOhoC2kKaRdpzmjIaN1o3mjmaPRo",
    "0WgGadRo6WgVaSVpx2g5aztrP2s8a5Rrl2uZa5VrvWvwa/Jr82swbPxtRm5Hbh9uSW6IbjxuPW5FbmJuK24/bkFuXW5zbhxuM25LbkBuUW47bgNuLm5ebmhuXG5hbjFuKG5gbnFua245biJuMG5TbmVuJ254bmRud25VbnluUm5mbjVuNm5abiBxHnEvcftwLnExcSNx",
    "JXEicTJxH3EocTpxG3FLclpyiHKJcoZyhXKLchJzC3MwcyJzMXMzcydzMnMtcyZzI3M1cwxzLnQsdDB0K3QWdBp0IXQtdDF0JHQjdB10KXQgdDJ0+3QvdW91bHXnddp14XXmdd1133Xkddd1lXaSdtp2RndHd0R3TXdFd0p3TndLd0x33nfsd2B4ZHhleFx4bXhxeGp4",
    "bnhweGl4aHheeGJ4dHlzeXJ5cHkCegp6A3oMegR6mXrmeuR6Sns7e0R7SHtMe057QHtYe0V7onyefKh8oXxYfW99Y31TfVZ9Z31qfU99bX1cfWt9Un1UfWl9UX1ffU59Pn8/f2V/Zn+if6B/oX/Xf1GAT4BQgP6A1IBDgUqBUoFPgUeBPYFNgTqB5oHugfeB+IH5gQSC",
    "PII9gj+CdYI7g8+D+YMjhMCD6IMShOeD5IP8g/aDEITGg8iD64Pjg7+DAYTdg+WD2IP/g+GDy4POg9aD9YPJgwmED4TegxGEBoTCg/OD1YP6g8eD0YPqgxOEw4Psg+6DxIP7g9eD4oMbhNuD/oPYhuKG5obThuOG2obqht2G64bchuyG6YbXhuiG0YZIiFaIVYi6iNeI",
    "uYi4iMCIvoi2iLyIt4i9iLKIAYnJiJWJmImXid2J2onbiU6KTYo5ilmKQIpXiliKRIpFilKKSIpRikqKTIpPil+MgYyAjLqMvoywjLmMtYyEjYCNiY3YjdONzY3HjdaN3I3PjdWN2Y3IjdeNxY3vjveO+o75juaO7o7ljvWO547ojvaO647xjuyO9I7pji2QNJAvkAaR",
    "LJEEkf+Q/JAIkfmQ+5ABkQCRB5EFkQORYZFkkV+RYpFgkQGSCpIlkgOSGpImkg+SDJIAkhKS/5H9kQaSBJInkgKSHJIkkhmSF5IFkhaSe5WNlYyVkJWHln6WiJaJloOWgJbClsiWw5bxlvCWbJdwl26XB5ipmOuY5pz5noNOhE62Tr1Qv1DGUK5QxFDKULRQyFDCULBQ",
    "wVC6ULFQy1DJULZQuFDXUXpSeFJ7UnxSw1XbVcxV0FXLVcpV3VXAVdRVxFXpVb9V0lWNVc9V1VXiVdZVyFXyVc1V2VXCVRRXU1hoWGRYT1hNWElYb1hVWE5YXVhZWGVYW1g9WGNYcVj8WMdaxFrLWrpauFqxWrVasFq/Wshau1rGWrdawFrKWrRatlrNWrlakFrWW9hb",
    "2VsfXDNccV1jXUpdZV1yXWxdXl1oXWddYl3wXU9eTl5KXk1eS17FXsxexl7LXsdeQF+vX61f92BJYUphK2FFYTZhMmEuYUZhL2FPYSlhQGEgYmiRI2IlYiRixWPxY+tjEGQSZAlkIGQkZDNkQ2QfZBVkGGQ5ZDdkImQjZAxkJmQwZChkQWQ1ZC9kCmQaZEBkJWQnZAtk",
    "52MbZC5kIWQOZG9lkmXTZYZmjGaVZpBmi2aKZplmlGZ4ZiBnZmlfaThpTmliaXFpP2lFaWppOWlCaVdpWWl6aUhpSWk1aWxpM2k9aWVp8Gh4aTRpaWlAaW9pRGl2aVhpQWl0aUxpO2lLaTdpXGlPaVFpMmlSaS9pe2k8aUZrRWtDa0JrSGtBa5trDfr7a/xr+Wv3a/hr",
    "m27Wbshuj27Abp9uk26UbqBusW65bsZu0m69bsFunm7JbrdusG7NbqZuz26ybr5uw27cbthumW6Sbo5ujW6kbqFuv26zbtBuym6Xbq5uo25HcVRxUnFjcWBxQXFdcWJxcnF4cWpxYXFCcVhxQ3FLcXBxX3FQcVNxRHFNcVpxT3KNcoxykXKQco5yPHNCcztzOnNAc0pz",
    "SXNEdEp0S3RSdFF0V3RAdE90UHROdEJ0RnRNdFR04XT/dP50/XQddXl1d3WDae91D3YDdvd1/nX8dfl1+HUQdvt19nXtdfV1/XWZdrV23XZVd193YHdSd1Z3Wndpd2d3VHdZd2134HeHeJp4lHiPeIR4lXiFeIZ4oXiDeHl4mXiAeJZ4e3h8eYJ5fXl5eRF6GHoZehJ6",
    "F3oVeiJ6E3obehB6o3qiep5663pme2R7bXt0e2l7cntle3N7cXtwe2F7eHt2e2N7sny0fK98iH2GfYB9jX1/fYV9en2OfXt9g318fYx9lH2EfX19kn1tf2t/Z39of2x/pn+lf6d/23/cfyGAZIFggXeBXIFpgVuBYoFygSFnXoF2gWeBb4FEgWGBHYJJgkSCQIJCgkWC",
    "8YQ/hFaEdoR5hI+EjYRlhFGEQISGhGeEMIRNhH2EWoRZhHSEc4RdhAeFXoQ3hDqENIR6hEOEeIQyhEWEKYTZg0uEL4RChC2EX4RwhDmEToRMhFKEb4TFhI6EO4RHhDaEM4RohH6ERIQrhGCEVIRuhFCEC4cEh/eGDIf6htaG9YZNh/iGDocJhwGH9oYNhwWH1ojLiM2I",
    "zojeiNuI2ojMiNCIhYmbid+J5YnkieGJ4IniidyJ5ol2ioaKf4phij+Kd4qCioSKdYqDioGKdIp6ijyMS4xKjGWMZIxmjIaMhIyFjMyMaI1pjZGNjI2OjY+NjY2TjZSNkI2SjfCN4I3sjfGN7o3QjemN443ijeeN8o3rjfSNBo//jgGPAI8FjwePCI8CjwuPUpA/kESQ",
    "SZA9kBCRDZEPkRGRFpEUkQuRDpFukW+RSJJSkjCSOpJmkjOSZZJekoOSLpJKkkaSbZJskk+SYJJnkm+SNpJhknCSMZJUkmOSUJJykk6SU5JMklaSMpKflZyVnpWblZKWk5aRlpeWzpb6lv2W+Jb1lnOXd5d4l3KXD5gNmA6YrJj2mPmYr5mymbCZtZmtmquaW5vqnO2c",
    "55yAnv2e5lDUUNdQ6FDzUNtQ6lDdUORQ01DsUPBQ71DjUOBQ2FGAUoFS6VLrUjBTrFMnVhVWDFYSVvxVD1YcVgFWE1YCVvpVHVYEVv9V+VWJWHxYkFiYWIZYgVh/WHRYi1h6WIdYkViOWHZYgliIWHtYlFiPWP5Ya1ncWu5a5VrVWupa2lrtWuta81riWuBa21rsWt5a",
    "3VrZWuha31p3W+Bb41tjXIJdgF19XYZdel2BXXddil2JXYhdfl18XY1deV1/XVheWV5TXthe0V7XXs5e3F7VXtle0l7UXkRfQ19vX7ZfLGEoYUFhXmFxYXNhUmFTYXJhbGGAYXRhVGF6YVthZWE7YWphYWFWYSliJ2IrYitkTWRbZF1kdGR2ZHJkc2R9ZHVkZmSmZE5k",
    "gmReZFxkS2RTZGBkUGR/ZD9kbGRrZFlkZWR3ZHNloGWhZqBmn2YFZwRnImexabZpyWmgac5plmmwaaxpvGmRaZlpjmmnaY1pqWm+aa9pv2nEab1ppGnUablpymmaac9ps2mTaappoWmeadlpl2mQacJptWmlacZpSmtNa0trnmufa6Brw2vEa/5rzm71bvFuA28lb/hu",
    "N2/7bi5vCW9ObxlvGm8nbxhvO28Sb+1uCm82b3Nv+W7ubi1vQG8wbzxvNW/rbgdvDm9DbwVv/W72bjlvHG/8bjpvH28Nbx5vCG8hb4dxkHGJcYBxhXGCcY9xe3GGcYFxl3FEclNyl3KVcpNyQ3NNc1FzTHNidHN0cXR1dHJ0Z3RudAB1AnUDdX11kHUWdgh2DHYVdhF2",
    "CnYUdrh2gXd8d4V3gndud4B3b3d+d4N3sniqeLR4rXioeH54q3ieeKV4oHiseKJ4pHiYeYp5i3mWeZV5lHmTeZd5iHmSeZB5K3pKejB6L3ooeiZ6qHqreqx67nqIe5x7inuRe5B7lnuNe4x7m3uOe4V7mHuEUpl7pHuCe7t8v3y8fLp8p323fcJ9o32qfcF9wH3FfZ19",
    "zn3EfcZ9y33Mfa99uX2Wfbx9n32mfa59qX2hfcl9c3/if+N/5X/efySAXYBcgImBhoGDgYeBjYGMgYuBFYKXhKSEoYSfhLqEzoTChKyEroSrhLmEtITBhM2EqoSahLGE0ISdhKeEu4SihJSEx4TMhJuEqYSvhKiE1oSYhLaEz4SghNeE1ITShNuEsISRhGGGM4cjhyiH",
    "a4dAhy6HHochhxmHG4dDhyyHQYc+h0aHIIcyhyqHLYc8hxKHOocxhzWHQocmhyeHOIckhxqHMIcRh/eI54jxiPKI+oj+iO6I/Ij2iPuI8IjsiOuInYmhiZ+JnonpieuJ6ImripmKi4qSio+Kloo9jGiMaYzVjM+M14yWjQmOAo7/jQ2O/Y0KjgOOB44GjgWO/o0AjgSO",
    "EI8Rjw6PDY8jkRyRIJEikR+RHZEakSSRIZEbkXqRcpF5kXORpZKkknaSm5J6kqCSlJKqko2SppKakquSeZKXkn+So5Luko6SgpKVkqKSfZKIkqGSipKGkoySmZKnkn6Sh5Kpkp2Si5Itkp6WoZb/lliXfZd6l36Xg5eAl4KXe5eEl4GXf5fOl82XFpitmK6YApkAmQeZ",
    "nZmcmcOZuZm7mbqZwpm9mceZsZrjmueaPps/m2CbYZtfm/Gc8pz1nKee/1ADUTBR+FAGUQdR9lD+UAtRDFH9UApRi1KMUvFS71JIVkJWTFY1VkFWSlZJVkZWWFZaVkBWM1Y9VixWPlY4VipWOlYaV6tYnVixWKBYo1ivWKxYpVihWP9Y/1r0Wv1a91r2WgNb+FoCW/la",
    "AVsHWwVbD1tnXJldl12fXZJdol2TXZVdoF2cXaFdml2eXWleXV5gXlxe833bXt5e4V5JX7Jfi2GDYXlhsWGwYaJhiWGbYZNhr2GtYZ9hkmGqYaFhjWFmYbNhLWJuZHBklmSgZIVkl2ScZI9ki2SKZIxko2SfZGhksWSYZHZlemV5ZXtlsmWzZbVmsGapZrJmt2aqZq9m",
    "AGoGahdq5Wn4aRVq8WnkaSBq/2nsaeJpG2odav5pJ2ryae5pFGr3aedpQGoIauZp+2kNavxp62kJagRqGGolag9q9mkmagdq9GkWalFrpWuja6JrpmsBbABs/2sCbEFvJm9+b4dvxm+Sb41viW+Mb2JvT2+Fb1pvlm92b2xvgm9Vb3JvUm9Qb1dvlG+Tb11vAG9hb2tv",
    "fW9nb5BvU2+Lb2lvf2+Vb2Nvd29qb3tvsnGvcZtxsHGgcZpxqXG1cZ1xpXGecaRxoXGqcZxxp3GzcZhymnJYc1JzXnNfc2BzXXNbc2FzWnNZc2Jzh3SJdIp0hnSBdH10hXSIdHx0eXQIdQd1fnUldh52GXYddhx2I3Yadih2G3acdp12nnabdo13j3eJd4h3zXi7eM94",
    "zHjReM541HjIeMN4xHjJeJp5oXmgeZx5onmbeXZrOXqyerR6s3q3e8t7vnuse857r3u5e8p7tXvFfMh8zHzLfPd9233qfed9133hfQN++n3mffZ98X3wfe593312f6x/sH+tf+1/63/qf+x/5n/of2SAZ4CjgZ+BnoGVgaKBmYGXgRaCT4JTglKCUIJOglGCJIU7hQ+F",
    "AIUphQ6FCYUNhR+FCoUnhRyF+4QrhfqECIUMhfSEKoXyhBWF94TrhPOE/IQSheqE6YQWhf6EKIUdhS6FAoX9hB6F9oQxhSaF54TohPCE74T5hBiFIIUwhQuFGYUvhWKGVodjh2SHd4fhh3OHWIdUh1uHUodhh1qHUYdeh22HaodQh06HX4ddh2+HbId6h26HXIdlh0+H",
    "e4d1h2KHZ4dph1qIBYkMiRSJC4kXiRiJGYkGiRaJEYkOiQmJoomkiaOJ7YnwieyJz4rGiriK04rRitSK1Yq7iteKvorAisWK2IrDirqKvYrZij6MTYyPjOWM34zZjOiM2ozdjOeMoI2cjaGNm40gjiOOJY4kji6OFY4bjhaOEY4ZjiaOJ44UjhKOGI4TjhyOF44ajiyP",
    "JI8YjxqPII8jjxaPF49zkHCQb5BnkGuQL5ErkSmRKpEykSaRLpGFkYaRipGBkYKRhJGAkdCSw5LEksCS2ZK2ks+S8ZLfktiS6ZLXkt2SzJLvksKS6JLKksiSzpLmks2S1ZLJkuCS3pLnktGS05K1kuGSxpK0knyVrJWrla6VsJWklqKW05YFlwiXApdal4qXjpeIl9CX",
    "z5cemB2YJpgpmCiYIJgbmCeYspgImfqYEZkUmRaZF5kVmdyZzZnPmdOZ1JnOmcmZ1pnYmcuZ15nMmbOa7JrrmvOa8prxmkabQ5tnm3SbcZtmm3abdZtwm2ibZJtsm/yc+pz9nP+c95wHnQCd+Zz7nAidBZ0EnYOe054PnxCfHFETURdRGlERUd5RNFPhU3BWYFZuVnNW",
    "ZlZjVm1WclZeVndWHFcbV8hYvVjJWL9YuljCWLxYxlgXWxlbG1shWxRbE1sQWxZbKFsaWyBbHlvvW6xdsV2pXaddtV2wXa5dql2oXbJdrV2vXbRdZ15oXmZeb17pXude5l7oXuVeS1+8X51hqGGWYcVhtGHGYcFhzGG6Yb9huGGMYddk1mTQZM9kyWS9ZIlkw2TbZPNk",
    "2WQzZX9lfGWiZchmvmbAZspmy2bPZr1mu2a6ZsxmI2c0amZqSWpnajJqaGo+al1qbWp2altqUWooalpqO2o/akFqampkalBqT2pUam9qaWpgajxqXmpWalVqTWpOakZqVWtUa1Zrp2uqa6tryGvHawRsA2wGbK1vy2+jb8dvvG/Ob8hvXm/Eb71vnm/Kb6hvBHClb65v",
    "um+sb6pvz2+/b7hvom/Jb6tvzW+vb7JvsG/FccJxv3G4cdZxwHHBcctx1HHKccdxz3G9cdhxvHHGcdpx23Gdcp5yaXNmc2dzbHNlc2tzanN/dJp0oHSUdJJ0lXShdAt1gHUvdi12MXY9djN2PHY1djJ2MHa7duZ2mnedd6F3nHebd6J3o3eVd5l3l3fdeOl45XjqeN54",
    "43jbeOF44njteN944HikeUR6SHpHerZ6uHq1erF6t3ree+N753vde9V75Xvae+h7+XvUe+p74nvce+t72Hvfe9J81HzXfNB80XwSfiF+F34Mfh9+IH4Tfg5+HH4Vfhp+In4Lfg9+Fn4NfhR+JX4kfkN/e398f3p/sX/vfyqAKYBsgLGBpoGugbmBtYGrgbCBrIG0gbKB",
    "t4GngfKBVYJWgleCVoVFhWuFTYVThWGFWIVAhUaFZIVBhWKFRIVRhUeFY4U+hVuFcYVOhW6FdYVVhWeFYIWMhWaFXYVUhWWFbIVjhmWGZIabh4+Hl4eTh5KHiIeBh5aHmId5h4eHo4eFh5CHkYedh4SHlIech5qHiYceiSaJMIktiS6JJ4kxiSKJKYkjiS+JLIkfifGJ",
    "4IriivKK9Ir1it2KFIvkit+K8IrIit6K4Yroiv+K74r7ipGMkoyQjPWM7ozxjPCM84xsjW6NpY2njTOOPo44jkCORY42jjyOPY5BjjCOP469jjaPLo81jzKPOY83jzSPdpB5kHuQhpD6kDORNZE2kZORkJGRkY2Rj5Enkx6TCJMfkwaTD5N6kziTPJMbkyOTEpMBk0aT",
    "LZMOkw2Ty5Idk/qSJZMTk/mS95I0kwKTJJP/kimTOZM1kyqTFJMMkwuT/pIJkwCT+5IWk7yVzZW+lbmVupW2lb+VtZW9lamW1JYLlxKXEJeZl5eXlJfwl/iXNZgvmDKYJJkfmSeZKZmeme6Z7JnlmeSZ8JnjmeqZ6Znnmbmav5q0mrua9pr6mvma95ozm4CbhZuHm3yb",
    "fpt7m4Kbk5uSm5CbepuVm32biJslnRedIJ0enRSdKZ0dnRidIp0QnRmdH52Inoaeh56unq2e1Z7WnvqeEp89nyZRJVEiUSRRIFEpUfRSk1aMVo1WhlaEVoNWflaCVn9WgVbWWNRYz1jSWC1bJVsyWyNbLFsnWyZbL1suW3tb8VvyW7ddbF5qXr5fu1/DYbVhvGHnYeBh",
    "5WHkYehh3mHvZOlk42TrZORk6GSBZYBltmXaZdJmjWqWaoFqpWqJap9qm2qhap5qh2qTao5qlWqDaqhqpGqRan9qpmqaaoVqjGqSaltrrWsJbMxvqW/0b9Rv42/cb+1v52/mb95v8m/db+Jv6G/hcfFx6HHyceRx8HHicXNzbnNvc5d0snSrdJB0qnStdLF0pXSvdBB1",
    "EXUSdQ91hHVDdkh2SXZHdqR26Xa1d6t3sne3d7Z3tHexd6h38HfzeP14Ann7ePx48ngFefl4/ngEeat5qHlcelt6VnpYelR6Wnq+esB6wXoFfA988nsAfP97+3sOfPR7C3zzewJ8CXwDfAF8+Hv9ewZ88HvxexB8CnzofC1+PH5CfjN+SJg4fip+SX5Afkd+KX5MfjB+",
    "O342fkR+On5Ff39/fn99f/R/8n8sgLuBxIHMgcqBxYHHgbyB6YFbglqCXIKDhYCFj4WnhZWFoIWLhaOFe4WkhZqFnoV3hXyFiYWhhXqFeIVXhY6FloWGhY2FmYWdhYGFooWChYiFhYV5hXaFmIWQhZ+FaIa+h6qHrYfFh7CHrIe5h7WHvIeuh8mHw4fCh8yHt4evh8SH",
    "yoe0h7aHv4e4h72H3oeyhzWJM4k8iT6JQYlSiTeJQomtia+JronyifOJHosYixaLEYsFiwuLIosPixKLFYsHiw2LCIsGixyLE4sai0+McIxyjHGMb4yVjJSM+YxvjU6OTY5TjlCOTI5HjkOPQI+FkH6QOJGakaKRm5GZkZ+RoZGdkaCRoZODk6+TZJNWk0eTfJNYk1yT",
    "dpNJk1CTUZNgk22Tj5NMk2qTeZNXk1WTUpNPk3GTd5N7k2GTXpNjk2eTgJNOk1mTx5XAlcmVw5XFlbeVrpawlqyWIJcflxiXHZcZl5qXoZecl56XnZfVl9SX8ZdBmESYSphJmEWYQ5glmSuZLJkqmTOZMpkvmS2ZMZkwmZiZo5mhmQKa+pn0mfeZ+Zn4mfaZ+5n9mf6Z",
    "/JkDmr6a/pr9mgGb/JpIm5qbqJuem5ubppuhm6WbpJuGm6KboJuvmzOdQZ1nnTadLp0vnTGdOJ0wnUWdQp1DnT6dN51AnT2d9X8tnYqeiZ6NnrCeyJ7anvue/54knyOfIp9Un6CfMVEtUS5RmFacVpdWmladVplWcFk8W2lcalzAXW1ebl7YYd9h7WHuYfFh6mHwYeth",
    "1mHpYf9kBGX9ZPhkAWUDZfxklGXbZdpm22bYZsVquWq9auFqxmq6arZqt2rHarRqrWpea8lrC2wHcAxwDXABcAVwFHAOcP9vAHD7byZw/G/3bwpwAXL/cflxA3L9cXZzuHTAdLV0wXS+dLZ0u3TCdBR1E3VcdmR2WXZQdlN2V3ZadqZ2vXbsdsJ3unf/eAx5E3kUeQl5",
    "EHkSeRF5rXmseV96HHwpfBl8IHwffC18HXwmfCh8InwlfDB8XH5QflZ+Y35YfmJ+X35RfmB+V35TfrV/s3/3f/h/dYDRgdKB0IFfgl6CtIXGhcCFw4XChbOFtYW9hceFxIW/hcuFzoXIhcWFsYW2hdKFJIa4hbeFvoVphueH5ofih9uH64fqh+WH34fzh+SH1Ifch9OH",
    "7YfYh+OHpIfXh9mHAYj0h+iH3YdTiUuJT4lMiUaJUIlRiUmJKosniyOLM4swizWLR4svizyLPosxiyWLN4smizaLLoskizuLPYs6i0KMdYyZjJiMl4z+jASNAo0AjVyOYo5gjleOVo5ejmWOZ45bjlqOYY5djmmOVI5Gj0ePSI9LjyiROpE7kT6RqJGlkaeRr5GqkbWT",
    "jJOSk7eTm5Odk4mTp5OOk6qTnpOmk5WTiJOZk5+TjZOxk5GTspOkk6iTtJOjk6WT0pXTldGVs5bXltqWwl3fltiW3ZYjlyKXJZesl66XqJerl6SXqpeil6WX15fZl9aX2Jf6l1CYUZhSmLiYQZk8mTqZD5oLmgmaDZoEmhGaCpoFmgeaBprAmtyaCJsEmwWbKZs1m0qb",
    "TJtLm8ebxpvDm7+bwZu1m7ib05u2m8SbuZu9m1ydU51PnUqdW51LnVmdVp1MnVedUp1UnV+dWJ1anY6ejJ7fngGfAJ8WnyWfK58qnymfKJ9Mn1WfNFE1UZZS91K0U6tWrVamVqdWqlasVtpY3VjbWBJZPVs+Wz9bw11wXr9f+2EHZRBlDWUJZQxlDmWEZd5l3WXeZudq",
    "4GrMatFq2WrLat9q3GrQautqz2rNat5qYGuwawxsGXAncCBwFnArcCFwInAjcClwF3AkcBxwKnAMcgpyB3ICcgVypXKmcqRyo3Khcst0xXS3dMN0FnVgdsl3ynfEd/F3HXkbeSF5HHkXeR55sHlnemh6M3w8fDl8LHw7fOx86nx2fnV+eH5wfnd+b356fnJ+dH5ofkt/",
    "Sn+Df4Z/t3/9f/5/eIDXgdWBZIJhgmOC64Xxhe2F2YXhheiF2oXXheyF8oX4hdiF34XjhdyF0YXwheaF74XeheKFAIj6hwOI9of3hwmIDIgLiAaI/IcIiP+HCogCiGKJWolbiVeJYYlciViJXYlZiYiJt4m2ifaJUItIi0qLQItTi1aLVItLi1WLUYtCi1KLV4tDjHeM",
    "doyajAaNB40JjayNqo2tjauNbY54jnOOao5vjnuOwo5Sj1GPT49Qj1OPtI9AkT+RsJGtkd6Tx5PPk8KT2pPQk/mT7JPMk9mTqZPmk8qT1JPuk+OT1ZPEk86TwJPSk+eTfZXalduV4ZYplyuXLJcolyaXs5e3l7aX3Zfel9+XXJhZmF2YV5i/mL2Yu5i+mEiZR5lDmaaZ",
    "p5kamhWaJZodmiSaG5oimiCaJ5ojmh6aHJoUmsKaC5sKmw6bDJs3m+qb65vgm96b5Jvmm+Kb8JvUm9eb7Jvcm9mb5ZvVm+Gb2pt3nYGdip2EnYidcZ2AnXidhp2LnYydfZ1rnXSddZ1wnWmdhZ1znXudgp1vnXmdf52HnWidlJ6RnsCe/J4tn0CfQZ9Nn1afV59YnzdT",
    "sla1VrNW41hFW8Zdx13uXu9ewF/BX/lhF2UWZRVlE2XfZehm42bkZvNq8Grqauhq+Wrxau5q72o8cDVwL3A3cDRwMXBCcDhwP3A6cDlwQHA7cDNwQXATchRyqHJ9c3xzunSrdqp2vnbtdsx3znfPd8138ncleSN5J3koeSR5KXmyeW56bHptevd6SXxIfEp8R3xFfO58",
    "e35+foF+gH66f/9/eYDbgdmBC4JogmmCIob/hQGG/oUbhgCG9oUEhgmGBYYMhv2FGYgQiBGIF4gTiBaIY4lmibmJ94lgi2qLXYtoi2OLZYtni22Lro2GjoiOhI5Zj1aPV49Vj1iPWo+NkEORQZG3kbWRspGzkQuUE5T7kyCUD5QUlP6TFZQQlCiUGZQNlPWTAJT3kweU",
    "DpQWlBKU+pMJlPiTCpT/k/yTDJT2kxGUBpTeleCV35Uuly+XuZe7l/2X/pdgmGKYY5hfmMGYwphQmU6ZWZlMmUuZU5kymjSaMZosmiqaNpopmi6aOJotmseayprGmhCbEpsRmwucCJz3mwWcEpz4m0CcB5wOnAacF5wUnAmcn52ZnaSdnZ2SnZidkJ2bnaCdlJ2cnaqd",
    "l52hnZqdop2onZ6do52/namdlp2mnaedmZ6bnpqe5Z7knuee5p4wny6fW59gn16fXZ9Zn5GfOlE5UZhSl1LDVr1WvlZIW0dby13PXfFe/WEbZQJr/GoDa/hqAGtDcERwSnBIcElwRXBGcB1yGnIZcn5zF3VqdtB3LXkxeS95VHxTfPJ8in6Hfoh+i36Gfo1+TX+7fzCA",
    "3YEYhiqGJoYfhiOGHIYZhieGLoYhhiCGKYYehiWGKYgdiBuIIIgkiByIK4hKiG2JaYluiWuJ+ol5i3iLRYt6i3uLEI0Uja+Njo6Mjl6PW49dj0aRRJFFkbmRP5Q7lDaUKZQ9lDyUMJQ5lCqUN5QslECUMZTlleSV45U1lzqXv5fhl2SYyZjGmMCYWJlWmTmaPZpGmkSa",
    "QppBmjqaP5rNmhWbF5sYmxabOptSmyucHZwcnCycI5wonCmcJJwhnLedtp28ncGdx53Knc+dvp3FncOdu521nc6duZ26naydyJ2xna2dzJ2znc2dsp16npye657unu2eG58YnxqfMZ9On2WfZJ+Sn7lOxlbFVstWcVlLW0xb1V3RXfJeIWUgZSZlImULawhrCWsNbFVw",
    "VnBXcFJwHnIfcqlyf3PYdNV02XTXdG12rXY1ebR5cHpxeld8XHxZfFt8Wnz0fPF8kX5Pf4d/3oFrgjSGNYYzhiyGMoY2hiyIKIgmiCqIJYhxib+Jvon7iX6LhIuCi4aLhYt/ixWNlY6UjpqOko6QjpaOl45gj2KPR5FMlFCUSpRLlE+UR5RFlEiUSZRGlD+X45dqmGmY",
    "y5hUmVuZTppTmlSaTJpPmkiaSppJmlKaUJrQmhmbK5s7m1abVZtGnEicP5xEnDmcM5xBnDycN5w0nDKcPZw2nNud0p3endqdy53Qndyd0Z3fnemd2Z3Yndad9Z3Vnd2dtp7wnjWfM58yn0Kfa5+Vn6KfPVGZUuhY51hyWU1b2F0viE9fAWIDYgRiKWUlZZZl62YRaxJr",
    "D2vKa1twWnAicoJzgXODc3B21HdnfGZ8lX5sgjqGQIY5hjyGMYY7hj6GMIgyiC6IM4h2iXSJc4n+iYyLjouLi4iLRYwZjZiOZI9jj7yRYpRVlF2UV5RelMSXxZcAmFaaWZoemx+bIJtSnFicUJxKnE2cS5xVnFmcTJxOnPud953vneOd6534neSd9p3hne6d5p3ynfCd",
    "4p3snfSd853one2dwp7QnvKe854GnxyfOJ83nzafQ59Pn3GfcJ9un2+f01bNVk5bbVwtZe1m7mYTa19wYXBdcGBwI3LbdOV01Xc4ebd5tnlqfJd+iX9tgkOGOIg3iDWIS4iUi5WLno6fjqCOnY6+kb2RwpFrlGiUaZTllkaXQ5dHl8eX5ZdemtWaWZtjnGecZpxinF6c",
    "YJwCnv6dB54DngaeBZ4AngGeCZ7/nf2dBJ6gnh6fRp90n3Wfdp/UVi5luGUYaxlrF2saa2JwJnKqcth32Xc5eWl8a3z2fJp+mH6bfpl+4IHhgUaGR4ZIhnmJeol8iXuJ/4mYi5mLpY6kjqOObpRtlG+UcZRzlEmXcphfmWicbpxtnAueDZ4Qng+eEp4RnqGe9Z4Jn0ef",
    "eJ97n3qfeZ8eV2Zwb3w8iLKNpo7DkXSUeJR2lHWUYJp0nHOccZx1nBSeE572ngqfpJ9ocGVw93xqhj6IPYg/iJ6LnIypjsmOS5dzmHSYzJhhmauZZJpmmmeaJJsVnheeSJ8HYh5rJ3JMhqiOgpSAlIGUaZpomi6bGZ4pckuGn4uDlHmct551dmuaepwdnmlwanCknn6f",
    "SZ+Ynw==",
);

#[rustfmt::skip]
const COMPOUND_ISO8859_B64: &str = concat!(
    "oAAEAdgCQQGkAD0BWgGnAKgAYAFeAWQBeQGtAH0BewGwAAUB2wJCAbQAPgFbAccCuABhAV8BZQF6Ad0CfgF8AVQBwQDCAAIBxAA5AQYBxwAMAckAGAHLABoBzQDOAA4BEAFDAUcB0wDUAFAB1gDXAFgBbgHaAHAB3ADdAGIB3wBVAeEA4gADAeQAOgEHAecADQHpABkB",
    "6wAbAe0A7gAPAREBRAFIAfMA9ABRAfYA9wBZAW8B+gBxAfwA/QBjAdkCoAAmAdgCowCkAAAAJAGnAKgAMAFeAR4BNAGtAAAAewGwACcBsgCzALQAtQAlAbcAuAAxAV8BHwE1Ab0AAAB8AcAAwQDCAAAAxAAKAQgBxwDIAMkAygDLAMwAzQDOAM8AAADRANIA0wDUACAB",
    "1gDXABwB2QDaANsA3ABsAVwB3wDgAOEA4gAAAOQACwEJAecA6ADpAOoA6wDsAO0A7gDvAAAA8QDyAPMA9AAhAfYA9wAdAfkA+gD7APwAbQFdAdkCoAAEATgBVgGkACgBOwGnAKgAYAESASIBZgGtAH0BrwCwAAUB2wJXAbQAKQE8AccCuABhARMBIwFnAUoBfgFLAQAB",
    "wQDCAMMAxADFAMYALgEMAckAGAHLABYBzQDOACoBEAFFAUwBNgHUANUA1gDXANgAcgHaANsA3ABoAWoB3wABAeEA4gDjAOQA5QDmAC8BDQHpABkB6wAXAe0A7gArAREBRgFNATcB9AD1APYA9wD4AHMB+gD7APwAaQFrAdkCoAABBAIEAwQEBAUEBgQHBAgECQQKBAsE",
    "DAStAA4EDwQQBBEEEgQTBBQEFQQWBBcEGAQZBBoEGwQcBB0EHgQfBCAEIQQiBCMEJAQlBCYEJwQoBCkEKgQrBCwELQQuBC8EMAQxBDIEMwQ0BDUENgQ3BDgEOQQ6BDsEPAQ9BD4EPwRABEEEQgRDBEQERQRGBEcESARJBEoESwRMBE0ETgRPBBYhUQRSBFMEVARVBFYE",
    "VwRYBFkEWgRbBFwEpwBeBF8EoAAAAAAAAACkAAAAAAAAAAAAAAAAAAAADAatAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAGwYAAAAAAAAfBgAAIQYiBiMGJAYlBiYGJwYoBikGKgYrBiwGLQYuBi8GMAYxBjIGMwY0BjUGNgY3BjgGOQY6BgAAAAAAAAAAAABABkEG",
    "QgZDBkQGRQZGBkcGSAZJBkoGSwZMBk0GTgZPBlAGUQZSBgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAoAAYIBkgowCsIK8gpgCnAKgAqQB6A6sArACtAAAAFSCwALEAsgCzAIQDhQOGA7cAiAOJA4oDuwCMA70AjgOPA5ADkQOSA5MDlAOVA5YDlwOYA5kDmgObA5wD",
    "nQOeA58DoAOhAwAAowOkA6UDpgOnA6gDqQOqA6sDrAOtA64DrwOwA7EDsgOzA7QDtQO2A7cDuAO5A7oDuwO8A70DvgO/A8ADwQPCA8MDxAPFA8YDxwPIA8kDygPLA8wDzQPOAwAAoAAAAKIAowCkAKUApgCnAKgAqQDXAKsArACtAK4ArwCwALEAsgCzALQAtQC2ALcA",
    "uAC5APcAuwC8AL0AvgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAFyDQBdEF0gXTBdQF1QXWBdcF2AXZBdoF2wXcBd0F3gXfBeAF4QXiBeMF5AXlBeYF5wXoBekF6gUAAAAADiAPIAAAoAChAKIA",
    "owCkAKUApgCnAKgAqQCqAKsArACtAK4ArwCwALEAsgCzALQAtQC2ALcAuAC5ALoAuwC8AL0AvgC/AMAAwQDCAMMAxADFAMYAxwDIAMkAygDLAMwAzQDOAM8AHgHRANIA0wDUANUA1gDXANgA2QDaANsA3AAwAV4B3wDgAOEA4gDjAOQA5QDmAOcA6ADpAOoA6wDsAO0A",
    "7gDvAB8B8QDyAPMA9AD1APYA9wD4APkA+gD7APwAMQFfAf8AoAAEARIBIgEqASgBNgGnADsBEAFgAWYBfQGtAGoBSgGwAAUBEwEjASsBKQE3AbcAPAERAWEBZwF+ARUgawFLAQABwQDCAMMAxADFAMYALgEMAckAGAHLABYBzQDOAM8A0ABFAUwB0wDUANUA1gBoAdgA",
    "cgHaANsA3ADdAN4A3wABAeEA4gDjAOQA5QDmAC8BDQHpABkB6wAXAe0A7gDvAPAARgFNAfMA9AD1APYAaQH4AHMB+gD7APwA/QD+ADgBoAABDgIOAw4EDgUOBg4HDggOCQ4KDgsODA4NDg4ODw4QDhEOEg4TDhQOFQ4WDhcOGA4ZDhoOGw4cDh0OHg4fDiAOIQ4iDiMO",
    "JA4lDiYOJw4oDikOKg4rDiwOLQ4uDi8OMA4xDjIOMw40DjUONg43DjgOOQ46DgAAAAAAAAAAPw5ADkEOQg5DDkQORQ5GDkcOSA5JDkoOSw5MDk0OTg5PDlAOUQ5SDlMOVA5VDlYOVw5YDlkOWg5bDgAAAAAAAAAAoAAdIKIAowCkAB4gpgCnANgAqQBWAasArACtAK4A",
    "xgCwALEAsgCzABwgtQC2ALcA+AC5AFcBuwC8AL0AvgDmAAQBLgEAAQYBxADFABgBEgEMAckAeQEWASIBNgEqATsBYAFDAUUB0wBMAdUA1gDXAHIBQQFaAWoB3AB7AX0B3wAFAS8BAQEHAeQA5QAZARMBDQHpAHoBFwEjATcBKwE8AWEBRAFGAfMATQH1APYA9wBzAUIB",
    "WwFrAfwAfAF+ARkgoAACHgMeowAKAQsBCh6nAIAeqQCCHgse8h6tAK4AeAEeHh8eIAEhAUAeQR62AFYegR5XHoMeYB7zHoQehR5hHsAAwQDCAMMAxADFAMYAxwDIAMkAygDLAMwAzQDOAM8AdAHRANIA0wDUANUA1gBqHtgA2QDaANsA3ADdAHYB3wDgAOEA4gDjAOQA",
    "5QDmAOcA6ADpAOoA6wDsAO0A7gDvAHUB8QDyAPMA9AD1APYAax74APkA+gD7APwA/QB3Af8AoAChAKIAowCsIKUAYAGnAGEBqQCqAKsArACtAK4ArwCwALEAsgCzAH0BtQC2ALcAfgG5ALoAuwBSAVMBeAG/AMAAwQDCAMMAxADFAMYAxwDIAMkAygDLAMwAzQDOAM8A",
    "0ADRANIA0wDUANUA1gDXANgA2QDaANsA3ADdAN4A3wDgAOEA4gDjAOQA5QDmAOcA6ADpAOoA6wDsAO0A7gDvAPAA8QDyAPMA9AD1APYA9wD4APkA+gD7APwA/QD+AP8AoAAEAQUBQQGsIB4gYAGnAGEBqQAYAqsAeQGtAHoBewGwALEADAFCAX0BHSC2ALcAfgENARkC",
    "uwBSAVMBeAF8AcAAwQDCAAIBxAAGAcYAxwDIAMkAygDLAMwAzQDOAM8AEAFDAdIA0wDUAFAB1gBaAXAB2QDaANsA3AAYARoC3wDgAOEA4gADAeQABwHmAOcA6ADpAOoA6wDsAO0A7gDvABEBRAHyAPMA9ABRAfYAWwFxAfkA+gD7APwAGQEbAv8A",
);

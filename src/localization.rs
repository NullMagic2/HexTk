//! Runtime locale metadata, message-language priorities, GNU MO catalogs, and charset conversion.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};

pub const GTK_COMPAT_TRANSLATION_DOMAIN: &str = "gtk30";
pub type LocaleError = crate::error::ToolkitError;

const LANGUAGE_ENV: [&str; 4] = ["LANGUAGE", "LC_ALL", "LC_MESSAGES", "LANG"];
const MESSAGE_LOCALE_ENV: [&str; 3] = ["LC_ALL", "LC_MESSAGES", "LANG"];
const DEFAULT_DOMAIN: &str = "messages";
const MO_MAGIC: u32 = 0x9504_12de;

fn loc_err(kind: ErrorKind, msg: &'static str) -> LocaleError {
    ToolkitError::new(ErrorDomain::Widget, kind, msg)
}

fn is_missing_or_io_err(err: &LocaleError) -> bool {
    err.io_error().is_some()
        || err.is(ErrorKind::Io)
        || err.is(ErrorKind::NotFound)
        || err.is(ErrorKind::PermissionDenied)
        || err.has_tag("locale: not regular file")
        || err.has_tag("locale: io")
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct LocaleConversionOffset {
    pub errno: Option<i32>,
    pub input_read: usize,
    pub output_written: usize,
}

impl std::fmt::Display for LocaleConversionOffset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "errno={:?}, input_read={}, output_written={}", self.errno, self.input_read, self.output_written)
    }
}
impl std::error::Error for LocaleConversionOffset {}

pub(crate) fn locale_conversion_error(errno: Option<i32>, input_read: usize, output_written: usize) -> ToolkitError {
    ToolkitError::with_source(
        ErrorDomain::Io, ErrorKind::InvalidText, "locale: conversion",
        LocaleConversionOffset { errno, input_read, output_written },
    )
}

#[derive(Clone, Debug, Default)]
pub(crate) struct CharsetAliases(Vec<(String, String)>);

impl CharsetAliases {
    pub fn from_bytes(input: &[u8]) -> Result<Self, LocaleError> {
        let prefix = |v: &[u8]| -> Result<String, LocaleError> {
            let end = v.iter().position(|&b| b == 0).unwrap_or(v.len());
            std::str::from_utf8(&v[..end]).map(str::to_owned).map_err(|_| loc_err(ErrorKind::InvalidText, "locale: invalid encoding"))
        };
        let (mut cursor, mut aliases) = (0, Vec::new());
        while let Some(&b) = input.get(cursor) {
            if matches!(b, b'\n' | b' ' | b'\t') { cursor += 1; continue; }
            if b == b'#' {
                cursor += input[cursor..].iter().position(|&x| x == b'\n').unwrap_or(input.len() - cursor);
                continue;
            }
            let (Some(a), Some(c)) = (charset_alias_token(input, &mut cursor), charset_alias_token(input, &mut cursor)) else { break; };
            let alias = prefix(a)?;
            if alias.is_empty() { break; }
            aliases.push((alias, prefix(c)?));
        }
        Ok(Self(aliases))
    }

    fn canonical<'a>(&'a self, raw: &'a str) -> &'a str {
        let r = self.0.iter().find(|(n, _)| n == raw || n == "*").map_or(raw, |(_, c)| c.as_str());
        if r.is_empty() { "ASCII" } else { r }
    }

    #[cfg(windows)]
    fn windows() -> Self {
        const ALIASES: [(&str, &str); 23] = [
            ("CP936", "GBK"), ("CP1361", "JOHAB"), ("CP20127", "ASCII"), ("CP20866", "KOI8-R"),
            ("CP20936", "GB2312"), ("CP21866", "KOI8-RU"), ("CP28591", "ISO-8859-1"), ("CP28592", "ISO-8859-2"),
            ("CP28593", "ISO-8859-3"), ("CP28594", "ISO-8859-4"), ("CP28595", "ISO-8859-5"), ("CP28596", "ISO-8859-6"),
            ("CP28597", "ISO-8859-7"), ("CP28598", "ISO-8859-8"), ("CP28599", "ISO-8859-9"), ("CP28605", "ISO-8859-15"),
            ("CP38598", "ISO-8859-8"), ("CP51932", "EUC-JP"), ("CP51936", "GB2312"), ("CP51949", "EUC-KR"),
            ("CP51950", "EUC-TW"), ("CP54936", "GB18030"), ("CP65001", "UTF-8"),
        ];
        Self(ALIASES.into_iter().map(|(a, b)| (a.to_owned(), b.to_owned())).collect())
    }
}

fn charset_alias_token<'a>(input: &'a [u8], cursor: &mut usize) -> Option<&'a [u8]> {
    let space = |b: &u8| matches!(*b, b' ' | b'\t'..=b'\r');
    while input.get(*cursor).is_some_and(space) { *cursor += 1; }
    let start = *cursor;
    while *cursor - start < 50 && input.get(*cursor).is_some_and(|b| !space(b)) { *cursor += 1; }
    (start != *cursor).then_some(&input[start..*cursor])
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct RuntimeCharsetSnapshot {
    pub raw: String,
    pub charset: String,
    pub is_utf8: bool,
}

#[derive(Clone, Debug)]
enum CharsetAliasSource {
    #[cfg_attr(windows, allow(dead_code))]
    File(PathBuf),
    #[cfg(windows)]
    Windows,
}

#[derive(Debug)]
struct RuntimeCharsetState {
    source: Option<CharsetAliasSource>,
    aliases: Option<Arc<CharsetAliases>>,
}

#[derive(Clone, Debug)]
pub(crate) struct RuntimeCharset(Arc<Mutex<RuntimeCharsetState>>);

impl Default for RuntimeCharset {
    fn default() -> Self {
        #[cfg(windows)]
        let source = CharsetAliasSource::Windows;
        #[cfg(not(windows))]
        let source = CharsetAliasSource::File(PathBuf::from("/usr/lib/charset.alias"));
        Self(Arc::new(Mutex::new(RuntimeCharsetState { source: Some(source), aliases: None })))
    }
}

impl RuntimeCharset {
    pub(crate) fn shares_authority(&self, other: &Self) -> bool { Arc::ptr_eq(&self.0, &other.0) }
    fn state(&self) -> MutexGuard<'_, RuntimeCharsetState> { self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner) }

    fn aliases(&self) -> Result<Arc<CharsetAliases>, LocaleError> {
        let mut state = self.state();
        if let Some(a) = &state.aliases { return Ok(a.clone()); }
        let aliases = match state.source.clone().ok_or_else(|| loc_err(ErrorKind::Unavailable, "locale: locale unavailable"))? {
            CharsetAliasSource::File(path) => match read_regular_file(&path) {
                Ok(bytes) => CharsetAliases::from_bytes(&bytes)?,
                Err(ref err) if is_missing_or_io_err(err) => CharsetAliases::default(),
                Err(err) => return Err(err),
            },
            #[cfg(windows)]
            CharsetAliasSource::Windows => CharsetAliases::windows(),
        };
        let aliases = Arc::new(aliases);
        state.aliases = Some(aliases.clone());
        Ok(aliases)
    }

    pub fn current(&self) -> Result<RuntimeCharsetSnapshot, LocaleError> {
        let raw = native_charset::raw()?;
        let charset = match first_environment(&["CHARSET"])? {
            Some(name) => name,
            None => self.aliases()?.canonical(&raw).to_owned(),
        };
        Ok(RuntimeCharsetSnapshot { raw, is_utf8: charset.contains("UTF-8"), charset })
    }

    pub(crate) fn filename_charsets(&self) -> Result<FilenameCharsets, LocaleError> {
        #[cfg(windows)] { Ok(FilenameCharsets::utf8()) }
        #[cfg(not(windows))] { FilenameCharsets::from_charset_environment(&self.current()?) }
    }
}

pub(crate) fn get_locale_direction(
    translations: &TranslationContext,
) -> Result<crate::text_attributes::TextDirection, LocaleError> {
    use crate::text_attributes::TextDirection;
    let translated = translations.translate(Some(GTK_COMPAT_TRANSLATION_DOMAIN), "default:LTR")?;
    Ok(if translated == "default:RTL" { TextDirection::RightToLeft } else { TextDirection::LeftToRight })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MessageLanguages {
    names: Vec<String>,
    raw_names: Vec<Vec<u8>>,
}

impl MessageLanguages {
    pub(crate) fn from_resolved(names: &[&str]) -> Result<Self, LocaleError> {
        let mut result = Self { names: Vec::new(), raw_names: Vec::new() };
        for name in names {
            if name.contains('\0') { return Err(loc_err(ErrorKind::InvalidArgument, "locale: embedded nul")); }
            result.push(name.as_bytes().to_vec());
        }
        Ok(result)
    }

    pub fn from_environment() -> Result<Self, LocaleError> { RuntimeLanguages::default().current() }

    pub(crate) fn from_language_bytes(requested: &[u8], aliases: &LocaleAliases) -> Result<Self, LocaleError> {
        if requested.contains(&0) { return Err(loc_err(ErrorKind::InvalidArgument, "locale: embedded nul")); }
        let mut result = Self { names: Vec::new(), raw_names: Vec::new() };
        if !requested.is_empty() {
            for token in requested.split(|&b| b == b':') {
                let mut locale = token;
                for _ in 0..31 {
                    match aliases.0.get(locale).filter(|next| next.as_slice() != locale) {
                        Some(next) => locale = next,
                        None => break,
                    }
                }
                result.append_variants(locale);
            }
        }
        result.push(b"C".to_vec());
        Ok(result)
    }

    pub fn names(&self) -> &[String] { &self.names }
    pub fn includes(&self, locale: &str) -> bool { self.raw_names.iter().any(|n| n.eq_ignore_ascii_case(locale.as_bytes())) }

    fn push(&mut self, name: Vec<u8>) {
        if let Ok(text) = std::str::from_utf8(&name) { self.names.push(text.to_owned()); }
        self.raw_names.push(name);
    }

    fn append_variants(&mut self, locale: &[u8]) {
        let find = |from: usize, byte: u8| locale[from..].iter().position(|&b| b == byte).map(|o| from + o);
        let underscore = find(0, b'_');
        let dot = find(underscore.unwrap_or(0), b'.');
        let at = find(dot.or(underscore).unwrap_or(0), b'@');
        let at_end = at.unwrap_or(locale.len());
        let dot_end = dot.filter(|&d| d < at_end).unwrap_or(at_end);
        let lang_end = underscore.filter(|&u| u < dot_end).unwrap_or(dot_end);
        let mask = (u8::from(at.is_some()) << 2) | (u8::from(lang_end < dot_end) << 1) | u8::from(dot_end < at_end);
        for bits in (0..=mask).rev().filter(|b| b & !mask == 0) {
            let mut v = locale[..lang_end].to_vec();
            if bits & 2 != 0 { v.extend_from_slice(&locale[lang_end..dot_end]); }
            if bits & 1 != 0 { v.extend_from_slice(&locale[dot_end..at_end]); }
            if bits & 4 != 0 { v.extend_from_slice(&locale[at_end..]); }
            self.push(v);
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct LocaleAliases(BTreeMap<Vec<u8>, Vec<u8>>);

impl LocaleAliases {
    pub fn from_bytes(input: &[u8]) -> Self {
        let is_sp = |b: u8| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c);
        let mut aliases = BTreeMap::new();
        for physical in input.split_inclusive(|&b| b == b'\n') {
            for chunk in physical.chunks(255) {
                let chunk = chunk.split(|&b| b == 0).next().unwrap_or(&[]);
                let start = chunk.iter().position(|&b| !is_sp(b)).unwrap_or(chunk.len());
                let end = chunk.iter().rposition(|&b| !is_sp(b)).map_or(start, |i| i + 1);
                let chunk = &chunk[start..end];
                if chunk.is_empty() || chunk.starts_with(b"#") { continue; }
                let Some(split) = chunk.iter().position(|&b| matches!(b, b' ' | b'\t' | b':')) else { continue; };
                let key = &chunk[..split];
                let val = chunk[split + 1..].split(|&b| matches!(b, b' ' | b'\t')).find(|p| !p.is_empty()).unwrap_or(&[]);
                if !val.is_empty() && !aliases.contains_key(key) {
                    aliases.insert(key.to_vec(), val.to_vec());
                }
            }
        }
        Self(aliases)
    }

    pub(crate) fn expand(&self, name: &[u8]) -> Option<&[u8]> {
        self.0.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_slice())
    }
}

#[derive(Debug)]
struct RuntimeLanguagesState {
    alias_file: Option<PathBuf>,
    aliases: Option<Arc<LocaleAliases>>,
}

#[derive(Clone, Debug)]
pub struct RuntimeLanguages(Arc<Mutex<RuntimeLanguagesState>>);

impl Default for RuntimeLanguages {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(RuntimeLanguagesState {
            alias_file: cfg!(unix).then(|| PathBuf::from("/usr/share/locale/locale.alias")),
            aliases: (!cfg!(unix)).then(|| Arc::new(LocaleAliases::default())),
        })))
    }
}

impl RuntimeLanguages {
    pub fn current(&self) -> Result<MessageLanguages, LocaleError> {
        let requested = match first_environment_bytes(&LANGUAGE_ENV) {
            Some(r) => r,
            #[cfg(windows)] None => native_charset::language()?.into_bytes(),
            #[cfg(not(windows))] None => b"C".to_vec(),
        };
        self.resolve(&requested)
    }

    pub fn resolve(&self, requested: &[u8]) -> Result<MessageLanguages, LocaleError> {
        if requested.is_empty() {
            return MessageLanguages::from_language_bytes(requested, &LocaleAliases::default());
        }
        let aliases = {
            let mut state = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            match &state.aliases {
                Some(a) => a.clone(),
                None => {
                    let path = state.alias_file.as_ref().ok_or_else(|| loc_err(ErrorKind::Unavailable, "locale: locale unavailable"))?;
                    let a = Arc::new(match read_regular_file(path) {
                        Ok(input) => LocaleAliases::from_bytes(&input),
                        Err(ref err) if is_missing_or_io_err(err) => LocaleAliases::default(),
                        Err(err) => return Err(err),
                    });
                    state.aliases = Some(a.clone());
                    a
                }
            }
        };
        MessageLanguages::from_language_bytes(requested, &aliases)
    }
}

fn first_environment_bytes(names: &[&str]) -> Option<Vec<u8>> {
    names.iter().filter_map(std::env::var_os).find(|v| !v.is_empty()).map(|v| v.as_encoded_bytes().to_vec())
}

pub(crate) fn environment_locale_is_utf8() -> bool {
    let Ok(Some(locale)) = first_environment(&["LC_ALL", "LC_CTYPE", "LANG"]) else { return false; };
    let codeset = locale.split_once('.').map_or("", |(_, r)| r).split('@').next().unwrap_or_default();
    codeset.eq_ignore_ascii_case("UTF-8") || codeset.eq_ignore_ascii_case("UTF8")
}

fn first_environment(names: &[&str]) -> Result<Option<String>, LocaleError> {
    for name in names {
        match std::env::var(name) {
            Ok(v) if !v.is_empty() => return Ok(Some(v)),
            Err(std::env::VarError::NotUnicode(_)) => return Err(loc_err(ErrorKind::InvalidText, "locale: invalid encoding")),
            _ => {}
        }
    }
    Ok(None)
}

pub fn runtime_paper_dimensions() -> Result<Option<(u32, u32)>, LocaleError> {
    #[cfg(all(unix, target_env = "gnu", any(target_os = "linux", target_os = "hurd")))]
    { native_charset::paper_dimensions().map(Some) }
    #[cfg(not(all(unix, target_env = "gnu", any(target_os = "linux", target_os = "hurd"))))]
    { Ok(None) }
}

pub fn runtime_paper_locale() -> Result<String, LocaleError> {
    #[cfg(windows)]
    { Ok(match first_environment(&MESSAGE_LOCALE_ENV)? { Some(l) => l, None => native_charset::language()? }) }
    #[cfg(unix)]
    { native_charset::paper_locale() }
    #[cfg(not(any(windows, unix)))]
    { Err(loc_err(ErrorKind::Unavailable, "locale: locale unavailable")) }
}

pub(crate) fn runtime_decimal_point() -> Result<char, LocaleError> { native_charset::decimal_point() }

pub(crate) struct RuntimeCollation {
    native: native_charset::Collator,
}

impl RuntimeCollation {
    pub(crate) fn capture() -> Result<Self, ToolkitError> {
        Ok(Self { native: native_charset::Collator::capture()? })
    }

    pub(crate) fn compare(&self, left: &str, right: &str) -> Result<std::cmp::Ordering, ToolkitError> {
        use crate::unicode_normalization::{NormalizationForm, normalize};
        if left.contains('\0') || right.contains('\0') {
            return Err(ToolkitError::new(ErrorDomain::Io, ErrorKind::InvalidText, "locale collation: invalid text"));
        }
        self.native.compare(&normalize(left, NormalizationForm::Nfkc), &normalize(right, NormalizationForm::Nfkc))
    }
}

fn read_regular_file(path: &Path) -> Result<Vec<u8>, LocaleError> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(all(target_os = "linux", target_arch = "x86_64", target_pointer_width = "64"))]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(0o4000);
    }
    let mut file: File = opts.open(path)?;
    if !file.metadata()?.is_file() { return Err(loc_err(ErrorKind::Io, "locale: not regular file")); }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

#[derive(Clone, Copy)]
enum TextEncoding { Utf8, Ascii, Latin1, Windows1252 }

impl TextEncoding {
    fn from_header(header: &[u8]) -> Result<Self, LocaleError> {
        let header = String::from_utf8_lossy(header).to_ascii_lowercase();
        let Some(start) = header.find("charset=") else { return Ok(Self::Ascii); };
        let name = header[start + 8..].trim_start().trim_start_matches(['\'', '"'])
            .split(|c: char| c.is_ascii_whitespace() || matches!(c, ';' | '\'' | '"'))
            .next().unwrap_or("");
        Self::from_name(name)
    }

    fn from_name(name: &str) -> Result<Self, LocaleError> {
        match name.to_ascii_lowercase().as_str() {
            "utf-8" | "utf8" => Ok(Self::Utf8),
            "ascii" | "us-ascii" | "ansi_x3.4-1968" => Ok(Self::Ascii),
            "iso-8859-1" | "iso8859-1" | "latin1" | "latin-1" => Ok(Self::Latin1),
            "windows-1252" | "cp1252" => Ok(Self::Windows1252),
            _ => Err(ToolkitError::message(ErrorDomain::Widget, ErrorKind::Unsupported, format!("locale: unsupported charset: {:?}", name.to_owned()))),
        }
    }

    #[cfg(not(unix))]
    fn encode(self, text: &str) -> Result<Vec<u8>, LocaleError> {
        let mut out = Vec::with_capacity(text.len());
        for (offset, ch) in text.char_indices() {
            let byte = match self {
                Self::Utf8 => { out.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes()); continue; }
                Self::Ascii => u8::try_from(ch).ok().filter(u8::is_ascii),
                Self::Latin1 => u8::try_from(ch).ok(),
                Self::Windows1252 => (0..=u8::MAX).find(|b| self.decode(&[*b]).is_ok_and(|d| d.chars().eq([ch]))),
            };
            let Some(b) = byte else { return Err(locale_conversion_error(None, offset, out.len())); };
            out.push(b);
        }
        Ok(out)
    }

    fn decode(self, bytes: &[u8]) -> Result<String, LocaleError> {
        const W1252: [u32; 32] = [
            0x20ac, 0x81, 0x201a, 0x192, 0x201e, 0x2026, 0x2020, 0x2021, 0x2c6, 0x2030, 0x160,
            0x2039, 0x152, 0x8d, 0x17d, 0x8f, 0x90, 0x2018, 0x2019, 0x201c, 0x201d, 0x2022, 0x2013,
            0x2014, 0x2dc, 0x2122, 0x161, 0x203a, 0x153, 0x9d, 0x17e, 0x178,
        ];
        match self {
            Self::Utf8 => std::str::from_utf8(bytes).map(str::to_owned).map_err(|_| loc_err(ErrorKind::InvalidText, "locale: invalid encoding")),
            Self::Ascii if !bytes.is_ascii() => Err(loc_err(ErrorKind::InvalidText, "locale: invalid encoding")),
            Self::Ascii | Self::Latin1 => Ok(bytes.iter().map(|&b| char::from(b)).collect()),
            Self::Windows1252 => Ok(bytes.iter().map(|&b| match b {
                0x80..=0x9f => char::from_u32(W1252[usize::from(b - 0x80)]).expect("W1252 scalar"),
                _ => char::from(b),
            }).collect()),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct FilenameCharsets {
    names: Vec<String>,
    is_utf8: bool,
}

impl FilenameCharsets {
    pub fn utf8() -> Self { Self { names: vec!["UTF-8".to_owned()], is_utf8: true } }

    #[cfg_attr(windows, allow(dead_code))]
    pub(crate) fn from_names(names: &[&str]) -> Self {
        let Some(&first) = names.first() else { return Self::utf8(); };
        Self { names: names.iter().map(|&n| n.to_owned()).collect(), is_utf8: first == "UTF-8" }
    }

    #[cfg(not(windows))]
    fn from_charset_environment(current: &RuntimeCharsetSnapshot) -> Result<Self, LocaleError> {
        let encoding = std::env::var_os("G_FILENAME_ENCODING")
            .map(|v| v.into_string().map_err(|_| loc_err(ErrorKind::InvalidText, "locale: invalid encoding")))
            .transpose()?;
        if let Some(enc) = encoding.filter(|v| !v.is_empty()) {
            let names: Vec<_> = enc.split(',').map(|n| if n == "@locale" { current.charset.as_str() } else { n }).collect();
            Ok(Self::from_names(&names))
        } else if std::env::var_os("G_BROKEN_FILENAMES").is_some() {
            Ok(Self { names: vec![current.charset.clone()], is_utf8: current.is_utf8 })
        } else if current.is_utf8 {
            Ok(Self::utf8())
        } else {
            Ok(Self::from_names(&["UTF-8", &current.charset]))
        }
    }

    pub(crate) fn to_utf8(&self, filename: &[u8]) -> Result<String, LocaleError> {
        if filename.contains(&0) { return Err(loc_err(ErrorKind::InvalidArgument, "locale: embedded nul")); }
        let converted = if self.is_utf8 { TextEncoding::Utf8.decode(filename) } else { decode_runtime_text(&self.names[0], filename, usize::MAX) }?;
        if converted.contains('\0') { return Err(loc_err(ErrorKind::InvalidArgument, "locale: embedded nul")); }
        Ok(converted)
    }

    pub fn display_name(&self, filename: &[u8]) -> Result<String, LocaleError> {
        if filename.contains(&0) { return Err(loc_err(ErrorKind::InvalidArgument, "locale: embedded nul")); }
        if self.is_utf8 {
            if let Ok(name) = std::str::from_utf8(filename) { return Ok(name.to_owned()); }
        }
        for name in self.names.iter().skip(usize::from(self.is_utf8)) {
            if let Ok(mut decoded) = decode_runtime_text(name, filename, usize::MAX) {
                if let Some(end) = decoded.find('\0') { decoded.truncate(end); }
                return Ok(decoded);
            }
        }
        let (mut name, mut rem) = (String::with_capacity(filename.len()), filename);
        while !rem.is_empty() {
            match std::str::from_utf8(rem) {
                Ok(valid) => { name.push_str(valid); break; }
                Err(err) => {
                    let valid = err.valid_up_to();
                    name.push_str(std::str::from_utf8(&rem[..valid]).expect("UTF-8 prefix"));
                    name.push(char::REPLACEMENT_CHARACTER);
                    rem = &rem[valid + 1..];
                }
            }
        }
        Ok(name)
    }
}

fn is_utf8_name(name: &str) -> bool {
    matches!(name.to_ascii_lowercase().as_str(), "utf-8" | "utf8" | "iso10646-1")
}

pub(crate) fn decode_runtime_text(name: &str, bytes: &[u8], output_limit: usize) -> Result<String, LocaleError> {
    if is_utf8_name(name) {
        let value = std::str::from_utf8(bytes).map_err(|_| loc_err(ErrorKind::InvalidText, "locale: invalid encoding"))?;
        if value.len() > output_limit { return Err(loc_err(ErrorKind::Overflow, "locale: string limit")); }
        return Ok(value.to_owned());
    }
    #[cfg(unix)] { native_charset::convert_utf8(name, bytes, output_limit) }
    #[cfg(not(unix))]
    {
        let value = TextEncoding::from_name(name)?.decode(bytes)?;
        if value.len() > output_limit { return Err(loc_err(ErrorKind::Overflow, "locale: string limit")); }
        Ok(value)
    }
}

pub(crate) fn encode_runtime_text_with_fallback(name: &str, text: &str, output_limit: usize) -> Result<Vec<u8>, LocaleError> {
    if is_utf8_name(name) {
        if text.len() > output_limit { return Err(loc_err(ErrorKind::Overflow, "locale: string limit")); }
        return Ok(text.as_bytes().to_vec());
    }
    let (mut out, mut rem) = (Vec::new(), text);
    while !rem.is_empty() {
        let limit = output_limit.saturating_sub(out.len());
        match encode_runtime_text(name, rem, limit) {
            Ok(encoded) => { out.extend(encoded); break; }
            Err(ref err) if err.downcast_source::<LocaleConversionOffset>()
                .is_some_and(|c| c.input_read < rem.len() && rem.is_char_boundary(c.input_read)) =>
            {
                let input_read = err.downcast_source::<LocaleConversionOffset>().unwrap().input_read;
                let (conv, rest) = rem.split_at(input_read);
                let ch = rest.chars().next().ok_or_else(|| loc_err(ErrorKind::InvalidText, "locale: invalid encoding"))?;
                out.extend(encode_runtime_text(name, conv, limit)?);
                let esc = if u32::from(ch) <= u32::from(u16::MAX) { format!("\\u{:04x}", u32::from(ch)) } else { format!("\\U{:08x}", u32::from(ch)) };
                out.extend(encode_runtime_text(name, &esc, output_limit.saturating_sub(out.len()))?);
                rem = &rest[ch.len_utf8()..];
            }
            Err(err) => return Err(err),
        }
    }
    Ok(out)
}

pub(crate) fn encode_runtime_text(name: &str, text: &str, output_limit: usize) -> Result<Vec<u8>, LocaleError> {
    #[cfg(unix)] { native_charset::convert_from_utf8(name, text, output_limit) }
    #[cfg(not(unix))]
    {
        let value = TextEncoding::from_name(name)?.encode(text)?;
        if value.len() > output_limit { return Err(loc_err(ErrorKind::Overflow, "locale: string limit")); }
        Ok(value)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct TranslationCatalog {
    messages: BTreeMap<String, String>,
}

fn bad_catalog() -> LocaleError { loc_err(ErrorKind::InvalidArgument, "locale: invalid catalog") }

impl TranslationCatalog {
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, LocaleError> {
        if bytes.len() < 28 { return Err(bad_catalog()); }
        let magic: [u8; 4] = bytes[..4].try_into().map_err(|_| bad_catalog())?;
        let little = if u32::from_le_bytes(magic) == MO_MAGIC { true }
            else if u32::from_be_bytes(magic) == MO_MAGIC { false }
            else { return Err(bad_catalog()); };
        let word = |off: usize| -> Result<usize, LocaleError> {
            let v: [u8; 4] = off.checked_add(4).and_then(|e| bytes.get(off..e)).ok_or_else(bad_catalog)?.try_into().map_err(|_| bad_catalog())?;
            Ok((if little { u32::from_le_bytes(v) } else { u32::from_be_bytes(v) }) as usize)
        };
        let rev = word(4)? as u32;
        if rev >> 16 > 1 {
            return Err(ToolkitError::message(ErrorDomain::Widget, ErrorKind::Unsupported, format!("locale: unsupported revision: {rev:?}")));
        }
        let (count, origs, trans) = (word(8)?, word(12)?, word(16)?);
        catalog_table(bytes, origs, count, 8)?;
        catalog_table(bytes, trans, count, 8)?;
        let entry = |table: usize, i: usize| -> Result<&[u8], LocaleError> {
            let desc = table + i * 8;
            let (len, off) = (word(desc)?, word(desc + 4)?);
            let end = off.checked_add(len).ok_or_else(bad_catalog)?;
            if bytes.get(end) != Some(&0) { return Err(bad_catalog()); }
            bytes.get(off..end).ok_or_else(bad_catalog)
        };
        let mut header = &[][..];
        for i in 0..count {
            if entry(origs, i)?.is_empty() { header = entry(trans, i)?; break; }
        }
        let encoding = TextEncoding::from_header(header)?;
        let mut messages = BTreeMap::new();
        for i in 0..count {
            insert_catalog_message(&mut messages, encoding, entry(origs, i)?, entry(trans, i)?)?;
        }
        if rev & 0xffff != 0 { insert_system_messages(bytes, &word, encoding, &mut messages)?; }
        Ok(Self { messages })
    }

    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, LocaleError> { Self::from_bytes(&read_regular_file(path.as_ref())?) }
    pub fn get(&self, message: &str) -> Option<&str> { self.messages.get(message).map(String::as_str) }
}

fn insert_catalog_message(messages: &mut BTreeMap<String, String>, enc: TextEncoding, orig: &[u8], trans: &[u8]) -> Result<(), LocaleError> {
    let orig = enc.decode(orig.split(|&b| b == 0).next().unwrap_or(&[]))?;
    let mut forms = trans.split(|&b| b == 0);
    let first = enc.decode(forms.next().unwrap_or(&[]))?;
    for form in forms { enc.decode(form)?; }
    if messages.insert(orig, first).is_some() { return Err(bad_catalog()); }
    Ok(())
}

fn insert_system_messages(
    bytes: &[u8],
    word: &impl Fn(usize) -> Result<usize, LocaleError>,
    enc: TextEncoding,
    messages: &mut BTreeMap<String, String>,
) -> Result<(), LocaleError> {
    if bytes.len() < 48 { return Err(bad_catalog()); }
    let (hash_size, hash_off) = (word(20)?, word(24)?);
    if hash_size < 3 { return Err(bad_catalog()); }
    catalog_table(bytes, hash_off, hash_size, 4)?;
    let count = word(36)?;
    if count == 0 { return Ok(()); }
    let (seg_count, segs_off) = (word(28)?, word(32)?);
    catalog_table(bytes, segs_off, seg_count, 8)?;
    let mut segments = Vec::with_capacity(seg_count);
    for i in 0..seg_count {
        let desc = segs_off + i * 8;
        let (len, off) = (word(desc)?, word(desc + 4)?);
        let name = off.checked_add(len).and_then(|e| bytes.get(off..e)).ok_or_else(bad_catalog)?;
        let Some((0, name)) = name.split_last() else { return Err(bad_catalog()); };
        let name = name.split(|&b| b == 0).next().unwrap_or(&[]);
        segments.push(std::str::from_utf8(name).ok().and_then(system_segment));
    }
    let (origs, trans) = (word(40)?, word(44)?);
    catalog_table(bytes, origs, count, 4)?;
    catalog_table(bytes, trans, count, 4)?;
    for i in 0..count {
        let s = |t: usize| system_string(bytes, word, word(t + i * 4)?, &segments);
        if let (Some(o), Some(t)) = (s(origs)?, s(trans)?) { insert_catalog_message(messages, enc, &o, &t)?; }
    }
    Ok(())
}

fn catalog_table(bytes: &[u8], offset: usize, count: usize, stride: usize) -> Result<(), LocaleError> {
    let len = count.checked_mul(stride).ok_or_else(bad_catalog)?;
    if offset.checked_add(len).is_none_or(|e| e > bytes.len()) { return Err(bad_catalog()); }
    Ok(())
}

fn system_string(
    bytes: &[u8],
    word: &impl Fn(usize) -> Result<usize, LocaleError>,
    descriptor: usize,
    segments: &[Option<String>],
) -> Result<Option<Vec<u8>>, LocaleError> {
    let mut static_off = word(descriptor)?;
    let mut pair = descriptor.checked_add(4).ok_or_else(bad_catalog)?;
    let (mut result, mut available) = (Vec::new(), true);
    loop {
        let len = word(pair)?;
        let reference = word(pair.checked_add(4).ok_or_else(bad_catalog)?)?;
        let end = static_off.checked_add(len).ok_or_else(bad_catalog)?;
        let literal = bytes.get(static_off..end).ok_or_else(bad_catalog)?;
        result.extend_from_slice(literal);
        static_off = end;
        if reference == u32::MAX as usize {
            if literal.last() != Some(&0) { return Err(bad_catalog()); }
            result.pop();
            return Ok(available.then_some(result));
        }
        match segments.get(reference).ok_or_else(bad_catalog)? {
            Some(seg) => result.extend_from_slice(seg.as_bytes()),
            None => available = false,
        }
        pair = pair.checked_add(8).ok_or_else(bad_catalog)?;
    }
}

fn system_segment(name: &str) -> Option<String> {
    if name == "I" {
        return Some(if cfg!(all(target_os = "linux", target_env = "gnu")) { "I" } else { "" }.to_owned());
    }
    if !cfg!(all(target_os = "linux", target_env = "gnu", target_arch = "x86_64", target_pointer_width = "64")) {
        return None;
    }
    let suffix = name.strip_prefix("PRI")?;
    let format = *suffix.as_bytes().first()?;
    if !b"diouxX".contains(&format) { return None; }
    let modifier = match &suffix[1..] {
        "8" | "16" | "32" | "LEAST8" | "LEAST16" | "LEAST32" | "FAST8" => "",
        "64" | "LEAST64" | "FAST16" | "FAST32" | "FAST64" | "MAX" | "PTR" => "l",
        _ => return None,
    };
    Some(format!("{modifier}{}", char::from(format)))
}

struct LocaleSelection {
    languages: MessageLanguages,
    message_locale: String,
    explicit: bool,
}

type CatalogKey = (String, String);

struct TranslationState {
    default_domain: String,
    root: PathBuf,
    bindings: BTreeMap<String, PathBuf>,
    locale: Option<LocaleSelection>,
    catalogs: BTreeMap<CatalogKey, Option<Rc<TranslationCatalog>>>,
    supplied: BTreeMap<CatalogKey, Rc<TranslationCatalog>>,
}

struct TranslationInner {
    state: RefCell<TranslationState>,
    translate_libraries: Cell<Option<bool>>,
    runtime_languages: RuntimeLanguages,
}

#[derive(Clone)]
pub struct TranslationContext(Rc<TranslationInner>);

impl Default for TranslationContext {
    fn default() -> Self { Self::new() }
}

impl TranslationContext {
    pub fn new() -> Self { Self::with_language_runtime(&RuntimeLanguages::default()) }

    pub(crate) fn with_language_runtime(runtime: &RuntimeLanguages) -> Self {
        Self(Rc::new(TranslationInner {
            state: RefCell::new(TranslationState {
                default_domain: DEFAULT_DOMAIN.to_owned(),
                root: PathBuf::from("/usr/share/locale"),
                bindings: BTreeMap::new(),
                locale: None,
                catalogs: BTreeMap::new(),
                supplied: BTreeMap::new(),
            }),
            translate_libraries: Cell::new(None),
            runtime_languages: runtime.clone(),
        }))
    }

    pub(crate) fn set_languages(&self, languages: MessageLanguages, message_locale: &str) {
        self.0.state.borrow_mut().locale = Some(LocaleSelection {
            languages, message_locale: message_locale.to_owned(), explicit: true,
        });
        self.invalidate();
    }

    pub fn invalidate(&self) {
        self.0.state.borrow_mut().catalogs.clear();
        self.0.translate_libraries.set(None);
    }

    pub fn translate(&self, domain: Option<&str>, message: &str) -> Result<String, LocaleError> {
        Ok(self.lookup_translation(domain, message)?.unwrap_or_else(|| message.to_owned()))
    }

    pub fn translate_with_context(&self, domain: Option<&str>, context: &str, message: &str) -> Result<String, LocaleError> {
        let key = format!("{context}\u{4}{message}");
        Ok(self.lookup_translation(domain, &key)?.unwrap_or_else(|| message.to_owned()))
    }

    fn lookup_translation(&self, domain: Option<&str>, message: &str) -> Result<Option<String>, LocaleError> {
        let (default, locale) = self.locale()?;
        let chosen = domain.unwrap_or(&default);
        if chosen.is_empty() { return Ok(None); }
        component(chosen)?;
        if domain.is_some() && !self.library_translations_enabled(&default, &locale)? { return Ok(None); }
        self.lookup(chosen, message)
    }

    fn locale(&self) -> Result<(String, String), LocaleError> {
        let explicit = self.0.state.borrow().locale.as_ref().is_some_and(|l| l.explicit);
        if !explicit {
            let message_locale = match first_environment(&MESSAGE_LOCALE_ENV)? {
                Some(l) => l,
                #[cfg(windows)] None => native_charset::language()?,
                #[cfg(not(windows))] None => "C".to_owned(),
            };
            let languages = self.0.runtime_languages.current()?;
            let mut state = self.0.state.borrow_mut();
            if state.locale.as_ref().is_none_or(|l| l.languages != languages || l.message_locale != message_locale) {
                state.locale = Some(LocaleSelection { languages, message_locale, explicit: false });
            }
        }
        let state = self.0.state.borrow();
        let locale = state.locale.as_ref().expect("resolved locale");
        Ok((state.default_domain.clone(), locale.message_locale.clone()))
    }

    fn library_translations_enabled(&self, default: &str, locale: &str) -> Result<bool, LocaleError> {
        if let Some(enabled) = self.0.translate_libraries.get() { return Ok(enabled); }
        let english = matches!(locale, "C" | "POSIX") || locale.starts_with("en_");
        let enabled = default == DEFAULT_DOMAIN || english || self.lookup(default, "")?.is_some_and(|h| !h.is_empty());
        self.0.translate_libraries.set(Some(enabled));
        Ok(enabled)
    }

    fn lookup(&self, domain: &str, message: &str) -> Result<Option<String>, LocaleError> {
        let languages = {
            let state = self.0.state.borrow();
            let locale = state.locale.as_ref().expect("locale resolved before lookup");
            let ml = locale.message_locale.as_str();
            if matches!(ml, "C" | "POSIX") || ml.starts_with("C.") { return Ok(None); }
            locale.languages.clone()
        };
        for locale in languages.names() {
            if matches!(locale.as_str(), "C" | "POSIX") { break; }
            component(locale)?;
            if let Some(t) = self.catalog(domain, locale).as_ref().and_then(|c| c.get(message)) {
                return Ok(Some(t.to_owned()));
            }
        }
        Ok(None)
    }

    fn catalog(&self, domain: &str, locale: &str) -> Option<Rc<TranslationCatalog>> {
        let key = (domain.to_owned(), locale.to_owned());
        let path = {
            let state = self.0.state.borrow();
            if let Some(c) = state.supplied.get(&key) { return Some(c.clone()); }
            if let Some(c) = state.catalogs.get(&key) { return c.clone(); }
            state.bindings.get(domain).unwrap_or(&state.root).join(locale).join("LC_MESSAGES").join(format!("{domain}.mo"))
        };
        let catalog = TranslationCatalog::from_file(&path).ok().map(Rc::new);
        self.0.state.borrow_mut().catalogs.insert(key, catalog.clone());
        catalog
    }
}

fn component(value: &str) -> Result<(), LocaleError> {
    if value.contains('\0') { return Err(loc_err(ErrorKind::InvalidArgument, "locale: embedded nul")); }
    if value.is_empty() || matches!(value, "." | "..") || value.contains(['/', '\\']) {
        return Err(loc_err(ErrorKind::InvalidArgument, "locale: unsafe component"));
    }
    Ok(())
}

#[allow(unsafe_code)]
mod native_charset {
    use super::{LocaleError, loc_err};
    use crate::error::ErrorKind;

    fn unavail() -> LocaleError { loc_err(ErrorKind::Unavailable, "locale: locale unavailable") }
    fn bad_enc() -> LocaleError { loc_err(ErrorKind::InvalidText, "locale: invalid encoding") }

    #[cfg(target_os = "android")]
    pub(super) fn decimal_point() -> Result<char, LocaleError> { Ok('.') }
    #[cfg(not(any(unix, windows)))]
    pub(super) fn decimal_point() -> Result<char, LocaleError> { Err(unavail()) }
    #[cfg(not(any(unix, windows)))]
    pub(super) fn raw() -> Result<String, LocaleError> { Err(unavail()) }

    #[cfg(all(unix, not(target_os = "android")))]
    pub(super) use posix::decimal_point;
    #[cfg(unix)]
    pub(super) use posix::{convert_from_utf8, convert_utf8, paper_locale, raw};
    #[cfg(all(unix, target_env = "gnu", any(target_os = "linux", target_os = "hurd")))]
    pub(super) use posix::paper_dimensions;

    #[cfg(any(target_os = "linux", target_os = "android", target_os = "hurd", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
    pub(super) use posix::collation::Collator;

    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "hurd", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd")))]
    pub(super) enum Collator {}
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "hurd", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd")))]
    impl Collator {
        pub(super) fn capture() -> Result<Self, crate::error::ToolkitError> {
            Err(crate::error::ToolkitError::new(crate::error::ErrorDomain::Io, ErrorKind::Unsupported, "locale collation: unsupported platform"))
        }
        pub(super) fn compare(&self, _: &str, _: &str) -> Result<std::cmp::Ordering, crate::error::ToolkitError> { match *self {} }
    }

    #[cfg(any(windows, all(unix, not(target_os = "android"))))]
    unsafe fn copy_numeric_scalar(data: *const std::ffi::c_char) -> Result<char, LocaleError> {
        if data.is_null() { return Err(unavail()); }
        let mut bytes = [0u8; 4];
        for i in 0..4 {
            let b = unsafe { data.add(i).read() as u8 };
            if b == 0 { return Err(bad_enc()); }
            bytes[i] = b;
            match std::str::from_utf8(&bytes[..=i]) {
                Ok(t) => return t.chars().next().ok_or_else(bad_enc),
                Err(e) if e.error_len().is_some() => return Err(bad_enc()),
                Err(_) => (),
            }
        }
        Err(bad_enc())
    }

    #[cfg(windows)]
    pub(super) fn decimal_point() -> Result<char, LocaleError> {
        use std::ffi::c_char;
        #[repr(C)]
        struct LconvPrefix { decimal_point: *const c_char }
        type Query = unsafe extern "C" fn() -> *const LconvPrefix;
        #[cfg(target_feature = "crt-static")]
        let query: Query = { unsafe extern "C" { fn localeconv() -> *const LconvPrefix; } localeconv };
        #[cfg(not(target_feature = "crt-static"))]
        let (_lib, query) = {
            use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
            let dll = if cfg!(target_env = "msvc") { "ucrtbase.dll" } else { "msvcrt.dll" };
            let lib = unsafe { Library::load_with_flags(dll, LOAD_LIBRARY_SEARCH_SYSTEM32) }.map_err(|_| unavail())?;
            let q = *unsafe { lib.get::<Query>(b"localeconv\0") }.map_err(|_| unavail())?;
            (lib, q)
        };
        let res = unsafe { query() };
        if res.is_null() { return Err(unavail()); }
        unsafe { copy_numeric_scalar((*res).decimal_point) }
    }

    #[cfg(windows)]
    fn windows_library() -> Result<libloading::os::windows::Library, LocaleError> {
        use libloading::os::windows::{LOAD_LIBRARY_SEARCH_SYSTEM32, Library};
        unsafe { Library::load_with_flags("kernel32.dll", LOAD_LIBRARY_SEARCH_SYSTEM32) }.map_err(|_| unavail())
    }

    #[cfg(windows)]
    pub(super) fn raw() -> Result<String, LocaleError> {
        type GetAcp = unsafe extern "system" fn() -> u32;
        let lib = windows_library()?;
        let get = unsafe { lib.get::<GetAcp>(b"GetACP\0") }.map_err(|_| unavail())?;
        Ok(format!("CP{}", unsafe { get() }))
    }

    #[cfg(windows)]
    pub(super) fn language() -> Result<String, LocaleError> {
        type GetThreadLocale = unsafe extern "system" fn() -> u32;
        type GetLocaleInfo = unsafe extern "system" fn(u32, u32, *mut u16, i32) -> i32;
        let lib = windows_library()?;
        let current = unsafe { lib.get::<GetThreadLocale>(b"GetThreadLocale\0") }.map_err(|_| unavail())?;
        let info = unsafe { lib.get::<GetLocaleInfo>(b"GetLocaleInfoW\0") }.map_err(|_| unavail())?;
        let locale = unsafe { current() };
        let read = |kind: u32| -> Result<Option<String>, LocaleError> {
            let req = unsafe { info(locale, kind, std::ptr::null_mut(), 0) };
            if req <= 0 { return Ok(None); }
            let mut val = vec![0u16; req as usize];
            let w = unsafe { info(locale, kind, val.as_mut_ptr(), req) };
            if w <= 0 { return Ok(None); }
            let w = w as usize;
            if w > val.len() || val[w - 1] != 0 { return Err(bad_enc()); }
            String::from_utf16(&val[..w - 1]).map(Some).map_err(|_| bad_enc())
        };
        let (Some(lang), Some(terr)) = (read(0x59)?, read(0x5a)?) else { return Ok("C".to_owned()); };
        let id = locale & 0xffff;
        let script = match (id & 0x3ff, id >> 10) {
            (0x2c | 0x43, 1) | (0x1a, 2 | 6) => "@Latn",
            (0x2c | 0x43, 2) => "@Cyrl",
            _ => "",
        };
        Ok(format!("{lang}_{terr}{script}"))
    }

    #[cfg(unix)]
    mod posix {
        use super::{LocaleError, bad_enc, loc_err, unavail};
        use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
        use libloading::os::unix::Library;
        use std::ffi::{CStr, c_char, c_void};
        use std::ptr;

        type IconvOpen = unsafe extern "C" fn(*const c_char, *const c_char) -> *mut c_void;
        type IconvConvert = unsafe extern "C" fn(*mut c_void, *mut *mut c_char, *mut usize, *mut *mut c_char, *mut usize) -> usize;
        type IconvClose = unsafe extern "C" fn(*mut c_void) -> std::ffi::c_int;

        struct IconvApi { _lib: Option<Library>, open: IconvOpen, convert: IconvConvert, close: IconvClose }

        impl IconvApi {
            fn open() -> Result<Self, LocaleError> {
                #[cfg(all(target_feature = "crt-static", any(all(target_os = "linux", any(target_env = "gnu", target_env = "musl")), target_os = "hurd")))]
                {
                    unsafe extern "C" {
                        fn iconv_open(to: *const c_char, from: *const c_char) -> *mut c_void;
                        fn iconv(h: *mut c_void, i: *mut *mut c_char, il: *mut usize, o: *mut *mut c_char, ol: *mut usize) -> usize;
                        fn iconv_close(h: *mut c_void) -> std::ffi::c_int;
                    }
                    Ok(Self { _lib: None, open: iconv_open, convert: iconv, close: iconv_close })
                }
                #[cfg(all(target_feature = "crt-static", not(any(all(target_os = "linux", any(target_env = "gnu", target_env = "musl")), target_os = "hurd"))))]
                { Err(unavail()) }
                #[cfg(not(target_feature = "crt-static"))]
                {
                    let lib = process_image()?;
                    let (open, convert, close) = unsafe {
                        (*lib.get::<IconvOpen>(b"iconv_open\0").map_err(|_| unavail())?,
                         *lib.get::<IconvConvert>(b"iconv\0").map_err(|_| unavail())?,
                         *lib.get::<IconvClose>(b"iconv_close\0").map_err(|_| unavail())?)
                    };
                    Ok(Self { _lib: Some(lib), open, convert, close })
                }
            }
        }

        #[cfg(not(target_feature = "crt-static"))]
        fn process_image() -> Result<Library, LocaleError> {
            use libloading::os::unix::{RTLD_LAZY, RTLD_LOCAL};
            unsafe { Library::open(None::<&std::ffi::OsStr>, RTLD_LAZY | RTLD_LOCAL) }.map_err(|_| unavail())
        }

        struct OwnedIconv<'a> { api: &'a IconvApi, handle: *mut c_void }
        impl Drop for OwnedIconv<'_> {
            fn drop(&mut self) { unsafe { (self.api.close)(self.handle); } }
        }

        pub(in crate::localization) fn convert_utf8(name: &str, bytes: &[u8], limit: usize) -> Result<String, LocaleError> {
            String::from_utf8(convert(name, false, bytes, limit)?).map_err(|_| bad_enc())
        }

        pub(in crate::localization) fn convert_from_utf8(name: &str, text: &str, limit: usize) -> Result<Vec<u8>, LocaleError> {
            convert(name, true, text.as_bytes(), limit)
        }

        fn convert(name: &str, to_charset: bool, bytes: &[u8], limit: usize) -> Result<Vec<u8>, LocaleError> {
            let name_c = std::ffi::CString::new(name).map_err(|_| loc_err(ErrorKind::InvalidArgument, "locale: embedded nul"))?;
            let (to, from) = if to_charset { (name_c.as_c_str(), c"UTF-8") } else { (c"UTF-8", name_c.as_c_str()) };
            let api = IconvApi::open()?;
            let handle = unsafe { (api.open)(to.as_ptr(), from.as_ptr()) };
            if handle as usize == usize::MAX {
                let errno = std::io::Error::last_os_error().raw_os_error();
                return Err(if errno == Some(22) {
                    ToolkitError::message(ErrorDomain::Widget, ErrorKind::Unsupported, format!("locale: unsupported charset: {:?}", name.to_owned()))
                } else {
                    crate::localization::locale_conversion_error(errno, 0, 0)
                });
            }
            let desc = OwnedIconv { api: &api, handle };
            let mut out = vec![0; bytes.len().max(32).min(limit)];
            let (mut consumed, mut written, mut reset) = (0, 0, false);
            loop {
                let (old_in, old_out) = (bytes.len() - consumed, out.len() - written);
                let (mut in_left, mut out_left) = (old_in, old_out);
                let mut input = unsafe { bytes.as_ptr().add(consumed) }.cast_mut().cast::<c_char>();
                let mut target = unsafe { out.as_mut_ptr().add(written) }.cast::<c_char>();
                let res = unsafe {
                    (api.convert)(desc.handle, if reset { ptr::null_mut() } else { &mut input }, &mut in_left, &mut target, &mut out_left)
                };
                let errno = (res == usize::MAX).then(|| std::io::Error::last_os_error().raw_os_error()).flatten();
                let fail = |c, w| crate::localization::locale_conversion_error(errno, c, w);
                if in_left > old_in || out_left > old_out { return Err(fail(consumed, written)); }
                if !reset { consumed += old_in - in_left; }
                written += old_out - out_left;
                if res == usize::MAX {
                    if errno != Some(7) { return Err(fail(consumed, written)); }
                    if out.len() == limit { return Err(loc_err(ErrorKind::Overflow, "locale: string limit")); }
                    out.resize(out.len().saturating_mul(2).min(limit), 0);
                } else if res != 0 || consumed != bytes.len() {
                    return Err(fail(consumed, written));
                } else if reset { break; } else { reset = true; }
            }
            drop(desc);
            out.truncate(written);
            Ok(out)
        }

        #[cfg(any(target_os = "netbsd", target_os = "openbsd"))]
        type Item = std::ffi::c_long;
        #[cfg(not(any(target_os = "netbsd", target_os = "openbsd")))]
        type Item = std::ffi::c_int;
        type Handle = *mut c_void;
        type Current = unsafe extern "C" fn(Handle) -> Handle;
        type Duplicate = unsafe extern "C" fn(Handle) -> Handle;
        type Information = unsafe extern "C" fn(Item, Handle) -> *const c_char;
        #[cfg(target_vendor = "apple")]
        type Free = unsafe extern "C" fn(Handle) -> std::ffi::c_int;
        #[cfg(not(target_vendor = "apple"))]
        type Free = unsafe extern "C" fn(Handle);

        #[cfg(any(all(target_os = "linux", not(target_env = "uclibc")), target_os = "hurd"))]
        const CODESET: Option<Item> = Some(14);
        #[cfg(all(target_os = "linux", target_env = "uclibc"))]
        const CODESET: Option<Item> = Some(10);
        #[cfg(target_os = "android")]
        const CODESET: Option<Item> = Some(1);
        #[cfg(any(target_vendor = "apple", target_os = "freebsd", target_os = "dragonfly"))]
        const CODESET: Option<Item> = Some(0);
        #[cfg(any(target_os = "netbsd", target_os = "openbsd"))]
        const CODESET: Option<Item> = Some(51);
        #[cfg(any(target_os = "solaris", target_os = "illumos", target_os = "aix"))]
        const CODESET: Option<Item> = Some(49);
        #[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd", target_os = "solaris", target_os = "illumos", target_os = "aix", target_os = "hurd")))]
        const CODESET: Option<Item> = None;

        struct Api { _lib: Option<Library>, current: Current, duplicate: Duplicate, information: Information, free: Free }

        impl Api {
            fn open() -> Result<Self, LocaleError> {
                #[cfg(target_feature = "crt-static")]
                {
                    unsafe extern "C" {
                        fn uselocale(l: Handle) -> Handle;
                        fn duplocale(l: Handle) -> Handle;
                        fn nl_langinfo_l(item: Item, l: Handle) -> *const c_char;
                        #[cfg(target_vendor = "apple")] fn freelocale(l: Handle) -> std::ffi::c_int;
                        #[cfg(not(target_vendor = "apple"))] fn freelocale(l: Handle);
                    }
                    Ok(Self { _lib: None, current: uselocale, duplicate: duplocale, information: nl_langinfo_l, free: freelocale })
                }
                #[cfg(not(target_feature = "crt-static"))]
                {
                    let lib = process_image()?;
                    let (current, duplicate, information, free) = unsafe {
                        (*lib.get::<Current>(b"uselocale\0").map_err(|_| unavail())?,
                         *lib.get::<Duplicate>(b"duplocale\0").map_err(|_| unavail())?,
                         *lib.get::<Information>(b"nl_langinfo_l\0").map_err(|_| unavail())?,
                         *lib.get::<Free>(b"freelocale\0").map_err(|_| unavail())?)
                    };
                    Ok(Self { _lib: Some(lib), current, duplicate, information, free })
                }
            }
        }

        struct OwnedLocale<'a> { api: &'a Api, handle: Handle }
        impl Drop for OwnedLocale<'_> {
            fn drop(&mut self) { unsafe { (self.api.free)(self.handle); } }
        }

        impl<'a> OwnedLocale<'a> {
            fn current(api: &'a Api) -> Result<Self, LocaleError> {
                let cur = unsafe { (api.current)(ptr::null_mut()) };
                if cur.is_null() { return Err(unavail()); }
                Self::duplicate(api, cur)
            }

            #[cfg(any(all(target_env = "gnu", any(target_os = "linux", target_os = "hurd")), all(target_os = "linux", target_env = "musl"), target_vendor = "apple", target_os = "freebsd", target_os = "dragonfly"))]
            fn global(api: &'a Api) -> Result<Self, LocaleError> { Self::duplicate(api, usize::MAX as Handle) }

            fn duplicate(api: &'a Api, source: Handle) -> Result<Self, LocaleError> {
                let handle = unsafe { (api.duplicate)(source) };
                if handle.is_null() { return Err(unavail()); }
                Ok(Self { api, handle })
            }

            fn string(&self, item: Item) -> Result<String, LocaleError> {
                self.copy_string(unsafe { (self.api.information)(item, self.handle) })
            }

            fn copy_string(&self, data: *const c_char) -> Result<String, LocaleError> {
                if data.is_null() { return Err(unavail()); }
                unsafe { CStr::from_ptr(data) }.to_str().map(str::to_owned).map_err(|_| bad_enc())
            }

            #[cfg(any(target_vendor = "apple", target_os = "freebsd", target_os = "dragonfly"))]
            fn message_name(&self) -> Result<String, LocaleError> {
                let mask: std::ffi::c_int = if cfg!(target_vendor = "apple") { 1 << 2 } else { 1 << 5 };
                #[cfg(target_feature = "crt-static")]
                let data = { unsafe extern "C" { fn querylocale(m: std::ffi::c_int, l: Handle) -> *const c_char; } unsafe { querylocale(mask, self.handle) } };
                #[cfg(not(target_feature = "crt-static"))]
                let data = {
                    type Query = unsafe extern "C" fn(std::ffi::c_int, Handle) -> *const c_char;
                    let lib = self.api._lib.as_ref().ok_or_else(unavail)?;
                    let q = unsafe { lib.get::<Query>(b"querylocale\0") }.map_err(|_| unavail())?;
                    unsafe { q(mask, self.handle) }
                };
                self.copy_string(data)
            }

            #[cfg(all(target_env = "gnu", any(target_os = "linux", target_os = "hurd")))]
            fn word(&self, item: Item) -> u32 {
                let bytes = (unsafe { (self.api.information)(item, self.handle) } as usize).to_ne_bytes();
                u32::from_ne_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
            }
        }

        pub(in crate::localization) fn raw() -> Result<String, LocaleError> {
            let item = CODESET.ok_or_else(unavail)?;
            let api = Api::open()?;
            OwnedLocale::current(&api)?.string(item)
        }

        #[cfg(not(target_os = "android"))]
        pub(in crate::localization) fn decimal_point() -> Result<char, LocaleError> {
            #[cfg(any(all(target_os = "linux", not(target_env = "uclibc")), target_os = "hurd"))]
            const RADIXCHAR: Option<Item> = Some(0x10000);
            #[cfg(all(target_os = "linux", target_env = "uclibc"))]
            const RADIXCHAR: Option<Item> = Some(0x100);
            #[cfg(any(target_vendor = "apple", target_os = "freebsd", target_os = "dragonfly"))]
            const RADIXCHAR: Option<Item> = Some(50);
            #[cfg(any(target_os = "netbsd", target_os = "openbsd", target_os = "aix"))]
            const RADIXCHAR: Option<Item> = Some(44);
            #[cfg(any(target_os = "solaris", target_os = "illumos"))]
            const RADIXCHAR: Option<Item> = Some(39);
            #[cfg(target_os = "nto")]
            const RADIXCHAR: Option<Item> = Some(51);
            #[cfg(not(any(target_os = "linux", target_os = "hurd", target_vendor = "apple", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd", target_os = "aix", target_os = "solaris", target_os = "illumos", target_os = "nto")))]
            const RADIXCHAR: Option<Item> = None;
            let item = RADIXCHAR.ok_or_else(unavail)?;
            let api = Api::open()?;
            let locale = OwnedLocale::current(&api)?;
            unsafe { super::copy_numeric_scalar((api.information)(item, locale.handle)) }
        }

        #[cfg(any(all(target_env = "gnu", any(target_os = "linux", target_os = "hurd")), all(target_os = "linux", target_env = "musl")))]
        mod locale_items {
            use super::Item;
            const CAT: Item = if cfg!(target_env = "gnu") { 7 } else { 5 };
            #[cfg(target_env = "gnu")] pub(super) const HEIGHT: Item = CAT << 16;
            #[cfg(target_env = "gnu")] pub(super) const WIDTH: Item = HEIGHT | 1;
            pub(super) const NAME: Item = (CAT << 16) | 0xffff;
        }

        #[cfg(all(target_env = "gnu", any(target_os = "linux", target_os = "hurd")))]
        pub(in crate::localization) fn paper_dimensions() -> Result<(u32, u32), LocaleError> {
            let api = Api::open()?;
            let locale = OwnedLocale::current(&api)?;
            Ok((locale.word(locale_items::WIDTH), locale.word(locale_items::HEIGHT)))
        }

        pub(in crate::localization) fn paper_locale() -> Result<String, LocaleError> {
            #[cfg(any(all(target_env = "gnu", any(target_os = "linux", target_os = "hurd")), all(target_os = "linux", target_env = "musl")))]
            { let api = Api::open()?; OwnedLocale::global(&api)?.string(locale_items::NAME) }
            #[cfg(any(target_vendor = "apple", target_os = "freebsd", target_os = "dragonfly"))]
            { let api = Api::open()?; OwnedLocale::global(&api)?.message_name() }
            #[cfg(not(any(all(target_env = "gnu", any(target_os = "linux", target_os = "hurd")), all(target_os = "linux", target_env = "musl"), target_vendor = "apple", target_os = "freebsd", target_os = "dragonfly")))]
            { Err(unavail()) }
        }

        #[cfg(any(target_os = "linux", target_os = "android", target_os = "hurd", target_os = "freebsd", target_os = "dragonfly", target_os = "netbsd", target_os = "openbsd"))]
        pub(in crate::localization) mod collation {
            use super::{Api, Handle, OwnedLocale};
            use crate::error::{ErrorDomain, ErrorKind, ToolkitError};

            type WideCompare = unsafe extern "C" fn(*const i32, *const i32, Handle) -> std::ffi::c_int;
            fn col_unavail() -> ToolkitError { ToolkitError::new(ErrorDomain::Io, ErrorKind::Unavailable, "locale collation: locale unavailable") }

            pub(in crate::localization) struct Collator {
                api: Api,
                handle: Handle,
                compare: WideCompare,
                _local: std::marker::PhantomData<std::rc::Rc<()>>,
            }

            impl Drop for Collator {
                fn drop(&mut self) { unsafe { (self.api.free)(self.handle); } }
            }

            impl Collator {
                pub(in crate::localization) fn capture() -> Result<Self, ToolkitError> {
                    let api = Api::open().map_err(|_| col_unavail())?;
                    #[cfg(target_feature = "crt-static")]
                    let compare: WideCompare = { unsafe extern "C" { fn wcscoll_l(l: *const i32, r: *const i32, loc: Handle) -> std::ffi::c_int; } wcscoll_l };
                    #[cfg(not(target_feature = "crt-static"))]
                    let compare = {
                        let lib = api._lib.as_ref().ok_or_else(col_unavail)?;
                        unsafe { *lib.get::<WideCompare>(b"wcscoll_l\0").map_err(|_| col_unavail())? }
                    };
                    let locale = OwnedLocale::current(&api).map_err(|_| col_unavail())?;
                    let handle = locale.handle;
                    std::mem::forget(locale);
                    Ok(Self { api, handle, compare, _local: std::marker::PhantomData })
                }

                pub(in crate::localization) fn compare(&self, left: &str, right: &str) -> Result<std::cmp::Ordering, ToolkitError> {
                    let wide = |t: &str| -> Vec<i32> { t.chars().map(|c| c as i32).chain([0]).collect() };
                    let (l, r) = (wide(left), wide(right));
                    Ok(unsafe { (self.compare)(l.as_ptr(), r.as_ptr(), self.handle) }.cmp(&0))
                }
            }
        }
    }
}

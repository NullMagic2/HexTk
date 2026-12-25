//! Module: hextk_transfer.mime
//! Purpose: Zero-temp-file pluggable MimeTranscoder registry, negotiation, and UTF-16/UTF-8 codecs.
//! Created: 2026-12-25
//! Architecture: Translates between canonical XDG/Wayland MIME types and guest peer wire formats
//! purely in memory with bounded allocations, zero unsafe code, and extensible custom codecs.

#![deny(unsafe_code)]

use crate::broker::HostStreamOpen;
use crate::codec_bitmap::{
    BmpToPngTranscoder, DibToPngTranscoder, PngToBmpTranscoder, PngToDibTranscoder,
};
use crate::codec_html::{CfHtmlToHtmlTranscoder, HtmlToCfHtmlTranscoder};
use hex_toolkit::png::MAX_PNG_BYTES;
use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use std::io::{Cursor, Read, Write};
use std::sync::Arc;

pub const MIME_UTF8_STRING: &str = "UTF8_STRING";
pub const MIME_TEXT_PLAIN_UTF8: &str = "text/plain;charset=utf-8";
pub const MIME_TEXT_PLAIN: &str = "text/plain";
pub const MIME_TEXT_HTML: &str = "text/html";
pub const MIME_IMAGE_PNG: &str = "image/png";
pub const MIME_TEXT_URI_LIST: &str = "text/uri-list";
pub const MIME_GNOME_COPIED_FILES: &str = "x-special/gnome-copied-files";
pub const MIME_XDG_FILE_TRANSFER: &str = "application/vnd.portal.filetransfer";

pub const MIME_TEXT_UTF16_LE: &str = "text/plain;charset=utf-16le";
pub const MIME_HTML_FRAGMENT: &str = "text/html;format=cf-html";
pub const MIME_IMAGE_DIB: &str = "image/x-dib";
pub const MIME_IMAGE_BMP: &str = "image/bmp";

const STREAM_CHUNK_BYTES: usize = 64 * 1024;

/// Hard memory bounds enforced on every transcode call so untrusted peers cannot OOM the host.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TranscodeBudget {
    pub max_input_bytes: usize,
    pub max_output_bytes: usize,
}

impl Default for TranscodeBudget {
    fn default() -> Self {
        Self {
            max_input_bytes: MAX_PNG_BYTES,
            max_output_bytes: MAX_PNG_BYTES,
        }
    }
}

/// Pluggable streaming MIME codec contract implemented by built-in and custom transcoders.
pub trait MimeTranscoder: Send + Sync {
    fn codec_name(&self) -> &'static str;

    fn source_mime(&self) -> &str;

    fn target_mime(&self) -> &str;

    fn transcode(
        &self,
        input: &mut dyn Read,
        output: &mut dyn Write,
        budget: TranscodeBudget,
    ) -> ToolkitResult<u64>;

    fn transcode_bytes(&self, input: &[u8], budget: TranscodeBudget) -> ToolkitResult<Vec<u8>> {
        if input.len() > budget.max_input_bytes {
            return Err(ToolkitError::new(
                ErrorDomain::Io,
                ErrorKind::Overflow,
                "mime transcoder: input exceeds budget",
            ));
        }
        let mut cursor = Cursor::new(input);
        let mut out = Vec::new();
        self.transcode(&mut cursor, &mut out, budget)?;
        Ok(out)
    }
}

/// Reads at most max_bytes from a Read stream without touching disk; errors on overflow.
pub fn read_bounded_bytes(input: &mut dyn Read, max_bytes: usize) -> ToolkitResult<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf = [0u8; STREAM_CHUNK_BYTES];
    loop {
        let read = input.read(&mut buf).map_err(|e| {
            ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("mime codec: read: {e}"))
        })?;
        if read == 0 {
            break;
        }
        let next_len = out.len().saturating_add(read);
        if next_len > max_bytes {
            return Err(ToolkitError::new(
                ErrorDomain::Io,
                ErrorKind::Overflow,
                "mime codec: input stream exceeds budget",
            ));
        }
        out.extend_from_slice(&buf[..read]);
    }
    Ok(out)
}

/// Zero-temp-file bounded streaming pass-through codec for native UTF-8, HTML, PNG, and URI lists.
pub struct PassthroughTranscoder {
    source: String,
    target: String,
}

impl PassthroughTranscoder {
    pub fn new(source: impl Into<String>, target: impl Into<String>) -> Self {
        Self {
            source: source.into(),
            target: target.into(),
        }
    }

    pub fn identity(mime: impl Into<String>) -> Self {
        let m = mime.into();
        Self {
            source: m.clone(),
            target: m,
        }
    }
}

impl MimeTranscoder for PassthroughTranscoder {
    fn codec_name(&self) -> &'static str {
        "passthrough"
    }

    fn source_mime(&self) -> &str {
        &self.source
    }

    fn target_mime(&self) -> &str {
        &self.target
    }

    fn transcode(
        &self,
        input: &mut dyn Read,
        output: &mut dyn Write,
        budget: TranscodeBudget,
    ) -> ToolkitResult<u64> {
        let limit = budget.max_input_bytes.min(budget.max_output_bytes) as u64;
        let mut total = 0u64;
        let mut buf = [0u8; STREAM_CHUNK_BYTES];
        loop {
            let n = input.read(&mut buf).map_err(|e| {
                ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("passthrough: read: {e}"))
            })?;
            if n == 0 {
                break;
            }
            total = total.saturating_add(n as u64);
            if total > limit {
                return Err(ToolkitError::new(
                    ErrorDomain::Io,
                    ErrorKind::Overflow,
                    "passthrough: stream exceeds budget",
                ));
            }
            output.write_all(&buf[..n]).map_err(|e| {
                ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("passthrough: write: {e}"))
            })?;
        }
        Ok(total)
    }
}

/// Decodes UTF-16LE bytes (with optional BOM, trailing NUL, CRLF, and non-BMP surrogates) to UTF-8 LF.
pub fn utf16le_crlf_to_utf8_lf(input: &[u8], max_output_bytes: usize) -> ToolkitResult<Vec<u8>> {
    if input.len() % 2 != 0 {
        return Err(ToolkitError::new(
            ErrorDomain::Io,
            ErrorKind::InvalidText,
            "utf16 codec: odd byte length",
        ));
    }
    let mut units = Vec::with_capacity(input.len() / 2);
    for pair in input.chunks_exact(2) {
        units.push(u16::from_le_bytes([pair[0], pair[1]]));
    }
    let mut slice: &[u16] = &units;
    if slice.first().copied() == Some(0xFEFF) {
        slice = &slice[1..];
    }
    if let Some(nul_pos) = slice.iter().position(|&u| u == 0) {
        slice = &slice[..nul_pos];
    }

    let mut out = String::with_capacity(slice.len());
    let mut pending_cr = false;
    for decoded in std::char::decode_utf16(slice.iter().copied()) {
        let ch = decoded.unwrap_or(char::REPLACEMENT_CHARACTER);
        if pending_cr {
            if ch == '\n' {
                out.push('\n');
                pending_cr = false;
                continue;
            }
            out.push('\r');
            pending_cr = false;
        }
        if ch == '\r' {
            pending_cr = true;
        } else {
            out.push(ch);
        }
        if out.len() > max_output_bytes {
            return Err(ToolkitError::new(
                ErrorDomain::Io,
                ErrorKind::Overflow,
                "utf16 codec: decoded utf-8 exceeds budget",
            ));
        }
    }
    if pending_cr {
        out.push('\r');
        if out.len() > max_output_bytes {
            return Err(ToolkitError::new(
                ErrorDomain::Io,
                ErrorKind::Overflow,
                "utf16 codec: decoded utf-8 exceeds budget",
            ));
        }
    }
    Ok(out.into_bytes())
}

/// Encodes canonical UTF-8 text into UTF-16LE with CRLF line endings and non-BMP surrogate pairs.
pub fn utf8_lf_to_utf16le_crlf(
    input: &[u8],
    trailing_nul: bool,
    max_output_bytes: usize,
) -> ToolkitResult<Vec<u8>> {
    let text = std::str::from_utf8(input).map_err(|_| {
        ToolkitError::new(
            ErrorDomain::Io,
            ErrorKind::InvalidText,
            "utf16 codec: input is not valid utf-8",
        )
    })?;

    let mut out = Vec::with_capacity(text.len().saturating_mul(2));
    let mut prev_cr = false;
    let mut enc_buf = [0u16; 2];
    for ch in text.chars() {
        if ch == '\n' && !prev_cr {
            out.extend_from_slice(&u16::from(b'\r').to_le_bytes());
        }
        prev_cr = ch == '\r';
        for unit in ch.encode_utf16(&mut enc_buf) {
            out.extend_from_slice(&unit.to_le_bytes());
        }
        if out.len() > max_output_bytes {
            return Err(ToolkitError::new(
                ErrorDomain::Io,
                ErrorKind::Overflow,
                "utf16 codec: encoded utf-16le exceeds budget",
            ));
        }
    }
    if trailing_nul {
        out.extend_from_slice(&0u16.to_le_bytes());
        if out.len() > max_output_bytes {
            return Err(ToolkitError::new(
                ErrorDomain::Io,
                ErrorKind::Overflow,
                "utf16 codec: encoded utf-16le exceeds budget",
            ));
        }
    }
    Ok(out)
}

/// Transcoder converting UTF-16LE CRLF text into canonical UTF-8 LF text.
pub struct Utf16CrlfToUtf8Transcoder {
    target: String,
}

impl Utf16CrlfToUtf8Transcoder {
    pub fn new(target_mime: impl Into<String>) -> Self {
        Self {
            target: target_mime.into(),
        }
    }
}

impl MimeTranscoder for Utf16CrlfToUtf8Transcoder {
    fn codec_name(&self) -> &'static str {
        "utf16le-crlf-to-utf8"
    }

    fn source_mime(&self) -> &str {
        MIME_TEXT_UTF16_LE
    }

    fn target_mime(&self) -> &str {
        &self.target
    }

    fn transcode(
        &self,
        input: &mut dyn Read,
        output: &mut dyn Write,
        budget: TranscodeBudget,
    ) -> ToolkitResult<u64> {
        let raw = read_bounded_bytes(input, budget.max_input_bytes)?;
        let utf8 = utf16le_crlf_to_utf8_lf(&raw, budget.max_output_bytes)?;
        output.write_all(&utf8).map_err(|e| {
            ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("utf16 codec: write: {e}"))
        })?;
        Ok(utf8.len() as u64)
    }
}

/// Transcoder converting canonical UTF-8 LF text into UTF-16LE CRLF text.
pub struct Utf8ToUtf16CrlfTranscoder {
    source: String,
    trailing_nul: bool,
}

impl Utf8ToUtf16CrlfTranscoder {
    pub fn new(source_mime: impl Into<String>, trailing_nul: bool) -> Self {
        Self {
            source: source_mime.into(),
            trailing_nul,
        }
    }
}

impl MimeTranscoder for Utf8ToUtf16CrlfTranscoder {
    fn codec_name(&self) -> &'static str {
        "utf8-to-utf16le-crlf"
    }

    fn source_mime(&self) -> &str {
        &self.source
    }

    fn target_mime(&self) -> &str {
        MIME_TEXT_UTF16_LE
    }

    fn transcode(
        &self,
        input: &mut dyn Read,
        output: &mut dyn Write,
        budget: TranscodeBudget,
    ) -> ToolkitResult<u64> {
        let raw = read_bounded_bytes(input, budget.max_input_bytes)?;
        let utf16 = utf8_lf_to_utf16le_crlf(&raw, self.trailing_nul, budget.max_output_bytes)?;
        output.write_all(&utf16).map_err(|e| {
            ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("utf16 codec: write: {e}"))
        })?;
        Ok(utf16.len() as u64)
    }
}

/// Pluggable registry of zero-temp-file MimeTranscoders with canonical XDG MIME negotiation.
#[derive(Clone)]
pub struct MimeRegistry {
    transcoders: Vec<Arc<dyn MimeTranscoder>>,
    default_budget: TranscodeBudget,
}

impl Default for MimeRegistry {
    fn default() -> Self {
        Self::with_defaults()
    }
}

impl MimeRegistry {
    pub fn empty() -> Self {
        Self {
            transcoders: Vec::new(),
            default_budget: TranscodeBudget::default(),
        }
    }

    /// Creates a registry populated with canonical pass-through, UTF-16, HTML fragment, and DIB/PNG codecs.
    pub fn with_defaults() -> Self {
        let mut reg = Self::empty();
        for canonical in [
            MIME_UTF8_STRING,
            MIME_TEXT_PLAIN_UTF8,
            MIME_TEXT_PLAIN,
            MIME_TEXT_HTML,
            MIME_IMAGE_PNG,
            MIME_TEXT_URI_LIST,
            MIME_GNOME_COPIED_FILES,
            MIME_XDG_FILE_TRANSFER,
        ] {
            reg.register(Arc::new(PassthroughTranscoder::identity(canonical)));
        }
        reg.register(Arc::new(PassthroughTranscoder::new(
            MIME_UTF8_STRING,
            MIME_TEXT_PLAIN_UTF8,
        )));
        reg.register(Arc::new(PassthroughTranscoder::new(
            MIME_TEXT_PLAIN_UTF8,
            MIME_UTF8_STRING,
        )));
        reg.register(Arc::new(PassthroughTranscoder::new(
            MIME_TEXT_PLAIN_UTF8,
            MIME_TEXT_PLAIN,
        )));
        reg.register(Arc::new(Utf16CrlfToUtf8Transcoder::new(MIME_TEXT_PLAIN_UTF8)));
        reg.register(Arc::new(Utf16CrlfToUtf8Transcoder::new(MIME_UTF8_STRING)));
        reg.register(Arc::new(Utf8ToUtf16CrlfTranscoder::new(MIME_TEXT_PLAIN_UTF8, true)));
        reg.register(Arc::new(Utf8ToUtf16CrlfTranscoder::new(MIME_UTF8_STRING, true)));
        reg.register(Arc::new(CfHtmlToHtmlTranscoder));
        reg.register(Arc::new(HtmlToCfHtmlTranscoder));
        reg.register(Arc::new(DibToPngTranscoder));
        reg.register(Arc::new(BmpToPngTranscoder));
        reg.register(Arc::new(PngToDibTranscoder));
        reg.register(Arc::new(PngToBmpTranscoder));
        reg
    }

    pub fn with_budget(mut self, budget: TranscodeBudget) -> Self {
        self.default_budget = budget;
        self
    }

    pub fn default_budget(&self) -> TranscodeBudget {
        self.default_budget
    }

    /// Registers a custom transcoder, replacing any prior transcoder for the same MIME pair.
    pub fn register(&mut self, transcoder: Arc<dyn MimeTranscoder>) {
        let src = transcoder.source_mime().to_owned();
        let dst = transcoder.target_mime().to_owned();
        self.transcoders
            .retain(|t| !(t.source_mime() == src && t.target_mime() == dst));
        self.transcoders.push(transcoder);
    }

    pub fn find(&self, source_mime: &str, target_mime: &str) -> Option<Arc<dyn MimeTranscoder>> {
        self.transcoders
            .iter()
            .find(|t| t.source_mime() == source_mime && t.target_mime() == target_mime)
            .cloned()
    }

    /// Computes canonical host MIME targets reachable from a peer's advertised MIME list.
    pub fn negotiate_host_mimes(&self, peer_mimes: &[String]) -> Vec<String> {
        let mut out = Vec::new();
        for peer_mime in peer_mimes {
            if self.find(peer_mime, peer_mime).is_some() && !out.iter().any(|m| m == peer_mime) {
                out.push(peer_mime.clone());
            }
            for t in &self.transcoders {
                if t.source_mime() == peer_mime {
                    let target = t.target_mime();
                    if is_canonical_host_mime(target) && !out.iter().any(|m| m == target) {
                        out.push(target.to_owned());
                    }
                }
            }
        }
        out
    }

    /// Picks the best peer source MIME to satisfy a requested host MIME (prefers direct identity).
    pub fn resolve_source_for_target<'a>(
        &self,
        peer_mimes: &'a [String],
        target_mime: &str,
    ) -> Option<(&'a str, Arc<dyn MimeTranscoder>)> {
        for peer_mime in peer_mimes {
            if peer_mime == target_mime
                && let Some(t) = self.find(peer_mime, target_mime)
            {
                return Some((peer_mime.as_str(), t));
            }
        }
        for peer_mime in peer_mimes {
            if let Some(t) = self.find(peer_mime, target_mime) {
                return Some((peer_mime.as_str(), t));
            }
        }
        None
    }

    pub fn transcode_stream(
        &self,
        source_mime: &str,
        target_mime: &str,
        input: &mut dyn Read,
        output: &mut dyn Write,
        budget: TranscodeBudget,
    ) -> ToolkitResult<u64> {
        let codec = self.find(source_mime, target_mime).ok_or_else(|| {
            ToolkitError::message(
                ErrorDomain::Io,
                ErrorKind::Unsupported,
                format!("mime registry: no transcoder for {source_mime} -> {target_mime}"),
            )
        })?;
        codec.transcode(input, output, budget)
    }

    pub fn transcode_bytes(
        &self,
        source_mime: &str,
        target_mime: &str,
        input: &[u8],
    ) -> ToolkitResult<Vec<u8>> {
        let codec = self.find(source_mime, target_mime).ok_or_else(|| {
            ToolkitError::message(
                ErrorDomain::Io,
                ErrorKind::Unsupported,
                format!("mime registry: no transcoder for {source_mime} -> {target_mime}"),
            )
        })?;
        codec.transcode_bytes(input, self.default_budget)
    }

    /// Wraps a peer stream opener into a lazy HostStreamOpen that transcodes on paste demand.
    pub fn wrap_lazy_stream(
        &self,
        peer_mimes: Vec<String>,
        peer_open: HostStreamOpen,
    ) -> HostStreamOpen {
        let registry = self.clone();
        Arc::new(move |requested_mime: &str| {
            let (source_mime, codec) = registry
                .resolve_source_for_target(&peer_mimes, requested_mime)
                .ok_or_else(|| {
                    ToolkitError::message(
                        ErrorDomain::Io,
                        ErrorKind::Unsupported,
                        format!("mime registry: unsupported requested mime {requested_mime}"),
                    )
                })?;
            let mut raw_stream = (peer_open)(source_mime)?;
            if codec.codec_name() == "passthrough" {
                return Ok(raw_stream);
            }
            let mut out = Vec::new();
            codec.transcode(raw_stream.as_mut(), &mut out, registry.default_budget)?;
            Ok(Box::new(Cursor::new(out)))
        })
    }
}

fn is_canonical_host_mime(mime: &str) -> bool {
    matches!(
        mime,
        MIME_UTF8_STRING
            | MIME_TEXT_PLAIN_UTF8
            | MIME_TEXT_PLAIN
            | MIME_TEXT_HTML
            | MIME_IMAGE_PNG
            | MIME_TEXT_URI_LIST
            | MIME_GNOME_COPIED_FILES
            | MIME_XDG_FILE_TRANSFER
    )
}

//! Module: hextk_transfer.codec_html
//! Purpose: Zero-temp-file bounds-checked byte-offset HTML fragment clipboard codec.
//! Created: 2026-12-25
//! Architecture: Translates between canonical XDG text/html UTF-8 documents and byte-offset
//! clipboard HTML fragment headers (Version:0.9 StartHTML/EndHTML/StartFragment/EndFragment).

#![deny(unsafe_code)]

use crate::mime::{
    MIME_HTML_FRAGMENT, MIME_TEXT_HTML, MimeTranscoder, TranscodeBudget, read_bounded_bytes,
};
use hex_toolkit::{ErrorDomain, ErrorKind, ToolkitError, ToolkitResult};
use std::io::{Read, Write};

const START_FRAGMENT_MARKER: &str = "<!--StartFragment-->";
const END_FRAGMENT_MARKER: &str = "<!--EndFragment-->";
const MAX_HEADER_SCAN_BYTES: usize = 4096;

/// Parsed byte offsets from a Version:0.9 clipboard HTML fragment header.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct HtmlFragmentHeader {
    pub version: String,
    pub start_html: Option<usize>,
    pub end_html: Option<usize>,
    pub start_fragment: Option<usize>,
    pub end_fragment: Option<usize>,
    pub source_url: Option<String>,
}

fn invalid_html(msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Io, ErrorKind::InvalidArgument, msg)
}

fn parse_offset_value(raw: &str) -> ToolkitResult<Option<usize>> {
    let trimmed = raw.trim();
    if trimmed == "-1" {
        return Ok(None);
    }
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid_html("html codec: invalid header byte offset"));
    }
    let value = trimmed
        .parse::<usize>()
        .map_err(|_| invalid_html("html codec: header byte offset overflow"))?;
    Ok(Some(value))
}

/// Parses a clipboard HTML fragment header without ever slicing past input bounds.
pub fn parse_html_fragment_header(input: &[u8]) -> ToolkitResult<HtmlFragmentHeader> {
    let scan_len = input.len().min(MAX_HEADER_SCAN_BYTES);
    let prefix = &input[..scan_len];
    let mut header = HtmlFragmentHeader {
        version: String::new(),
        start_html: None,
        end_html: None,
        start_fragment: None,
        end_fragment: None,
        source_url: None,
    };

    let mut offset = 0usize;
    let mut saw_any = false;
    while offset < prefix.len() {
        let line_end = prefix[offset..]
            .iter()
            .position(|&b| b == b'\n')
            .map(|p| offset + p)
            .unwrap_or(prefix.len());
        let raw_line = &prefix[offset..line_end];
        let trimmed_line = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        offset = (line_end + 1).min(prefix.len());

        if trimmed_line.is_empty() || trimmed_line.starts_with(b"<") {
            break;
        }
        let Ok(line) = std::str::from_utf8(trimmed_line) else {
            return Err(ToolkitError::new(
                ErrorDomain::Io,
                ErrorKind::InvalidText,
                "html codec: non-utf8 header line",
            ));
        };
        let Some((key, val)) = line.split_once(':') else {
            break;
        };
        let key_trim = key.trim();
        let val_trim = val.trim();
        if key_trim.eq_ignore_ascii_case("Version") {
            header.version = val_trim.to_owned();
            saw_any = true;
        } else if key_trim.eq_ignore_ascii_case("StartHTML") {
            header.start_html = parse_offset_value(val_trim)?;
            saw_any = true;
        } else if key_trim.eq_ignore_ascii_case("EndHTML") {
            header.end_html = parse_offset_value(val_trim)?;
            saw_any = true;
        } else if key_trim.eq_ignore_ascii_case("StartFragment") {
            header.start_fragment = parse_offset_value(val_trim)?;
            saw_any = true;
        } else if key_trim.eq_ignore_ascii_case("EndFragment") {
            header.end_fragment = parse_offset_value(val_trim)?;
            saw_any = true;
        } else if key_trim.eq_ignore_ascii_case("SourceURL") {
            header.source_url = Some(val_trim.to_owned());
            saw_any = true;
        } else if key_trim.eq_ignore_ascii_case("StartSelection")
            || key_trim.eq_ignore_ascii_case("EndSelection")
        {
            let _ = parse_offset_value(val_trim)?;
            saw_any = true;
        }
    }

    if !saw_any {
        return Err(invalid_html("html codec: missing fragment header fields"));
    }
    Ok(header)
}

fn validate_range(start: usize, end: usize, total: usize) -> ToolkitResult<(usize, usize)> {
    if start > end || end > total {
        return Err(invalid_html("html codec: byte offset out of bounds"));
    }
    Ok((start, end))
}

/// Extracts canonical UTF-8 text/html from a byte-offset clipboard HTML fragment payload.
pub fn cf_html_to_utf8_html(input: &[u8], max_output_bytes: usize) -> ToolkitResult<Vec<u8>> {
    let header = parse_html_fragment_header(input)?;
    let total = input.len();

    let slice = if let (Some(sf), Some(ef)) = (header.start_fragment, header.end_fragment) {
        let (s, e) = validate_range(sf, ef, total)?;
        if let (Some(sh), Some(eh)) = (header.start_html, header.end_html) {
            let (hs, he) = validate_range(sh, eh, total)?;
            if s < hs || e > he {
                return Err(invalid_html("html codec: fragment range outside html bounds"));
            }
        }
        &input[s..e]
    } else if let (Some(sh), Some(eh)) = (header.start_html, header.end_html) {
        let (hs, he) = validate_range(sh, eh, total)?;
        let html_bytes = &input[hs..he];
        extract_marker_fragment(html_bytes).unwrap_or(html_bytes)
    } else if let Some(marked) = extract_marker_fragment(input) {
        marked
    } else {
        return Err(invalid_html("html codec: neither offsets nor fragment markers present"));
    };

    if slice.len() > max_output_bytes {
        return Err(ToolkitError::new(
            ErrorDomain::Io,
            ErrorKind::Overflow,
            "html codec: output exceeds budget",
        ));
    }
    std::str::from_utf8(slice).map_err(|_| {
        ToolkitError::new(
            ErrorDomain::Io,
            ErrorKind::InvalidText,
            "html codec: fragment payload is not valid utf-8",
        )
    })?;
    Ok(slice.to_vec())
}

fn extract_marker_fragment(bytes: &[u8]) -> Option<&[u8]> {
    let text = std::str::from_utf8(bytes).ok()?;
    let start_pos = text.find(START_FRAGMENT_MARKER)? + START_FRAGMENT_MARKER.len();
    let rest = text.get(start_pos..)?;
    let end_rel = rest.find(END_FRAGMENT_MARKER)?;
    Some(rest[..end_rel].as_bytes())
}

/// Wraps canonical UTF-8 HTML into a Version:0.9 clipboard HTML fragment with exact byte offsets.
pub fn utf8_html_to_cf_html(
    html: &[u8],
    source_url: Option<&str>,
    max_output_bytes: usize,
) -> ToolkitResult<Vec<u8>> {
    let body = std::str::from_utf8(html).map_err(|_| {
        ToolkitError::new(
            ErrorDomain::Io,
            ErrorKind::InvalidText,
            "html codec: input html is not valid utf-8",
        )
    })?;

    if let Some(url) = source_url
        && (url.contains('\r') || url.contains('\n') || url.contains('\0'))
    {
        return Err(invalid_html("html codec: source url contains control characters"));
    }

    let prefix_html = "<html>\r\n<body>\r\n<!--StartFragment-->";
    let suffix_html = "<!--EndFragment-->\r\n</body>\r\n</html>";

    let source_line = match source_url {
        Some(url) => format!("SourceURL:{url}\r\n"),
        None => String::new(),
    };
    let header_template = format!(
        "Version:0.9\r\nStartHTML:0000000000\r\nEndHTML:0000000000\r\nStartFragment:0000000000\r\nEndFragment:0000000000\r\n{source_line}"
    );
    let start_html = header_template.len();
    let start_fragment = start_html + prefix_html.len();
    let end_fragment = start_fragment + body.len();
    let end_html = end_fragment + suffix_html.len();

    if end_html > max_output_bytes {
        return Err(ToolkitError::new(
            ErrorDomain::Io,
            ErrorKind::Overflow,
            "html codec: encoded fragment exceeds budget",
        ));
    }

    let header = format!(
        "Version:0.9\r\nStartHTML:{start_html:010}\r\nEndHTML:{end_html:010}\r\nStartFragment:{start_fragment:010}\r\nEndFragment:{end_fragment:010}\r\n{source_line}"
    );
    debug_assert_eq!(header.len(), start_html);

    let mut out = Vec::with_capacity(end_html);
    out.extend_from_slice(header.as_bytes());
    out.extend_from_slice(prefix_html.as_bytes());
    out.extend_from_slice(body.as_bytes());
    out.extend_from_slice(suffix_html.as_bytes());
    Ok(out)
}

/// Transcoder converting byte-offset HTML fragment headers into canonical text/html UTF-8.
pub struct CfHtmlToHtmlTranscoder;

impl MimeTranscoder for CfHtmlToHtmlTranscoder {
    fn codec_name(&self) -> &'static str {
        "cf-html-to-utf8-html"
    }

    fn source_mime(&self) -> &str {
        MIME_HTML_FRAGMENT
    }

    fn target_mime(&self) -> &str {
        MIME_TEXT_HTML
    }

    fn transcode(
        &self,
        input: &mut dyn Read,
        output: &mut dyn Write,
        budget: TranscodeBudget,
    ) -> ToolkitResult<u64> {
        let raw = read_bounded_bytes(input, budget.max_input_bytes)?;
        let html = cf_html_to_utf8_html(&raw, budget.max_output_bytes)?;
        output.write_all(&html).map_err(|e| {
            ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("html codec: write: {e}"))
        })?;
        Ok(html.len() as u64)
    }
}

/// Transcoder converting canonical text/html UTF-8 into byte-offset clipboard HTML fragments.
pub struct HtmlToCfHtmlTranscoder;

impl MimeTranscoder for HtmlToCfHtmlTranscoder {
    fn codec_name(&self) -> &'static str {
        "utf8-html-to-cf-html"
    }

    fn source_mime(&self) -> &str {
        MIME_TEXT_HTML
    }

    fn target_mime(&self) -> &str {
        MIME_HTML_FRAGMENT
    }

    fn transcode(
        &self,
        input: &mut dyn Read,
        output: &mut dyn Write,
        budget: TranscodeBudget,
    ) -> ToolkitResult<u64> {
        let raw = read_bounded_bytes(input, budget.max_input_bytes)?;
        let cf = utf8_html_to_cf_html(&raw, None, budget.max_output_bytes)?;
        output.write_all(&cf).map_err(|e| {
            ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("html codec: write: {e}"))
        })?;
        Ok(cf.len() as u64)
    }
}

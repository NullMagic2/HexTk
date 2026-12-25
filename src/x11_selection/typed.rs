//! Module: hex_toolkit::x11_selection::typed
//! Purpose: Typed selection requests over the worker: decoded reads, Label and Entry offers,
//! the Label copy claim and the Entry paste read.
//! Created: 2026-11-30
//! Architecture: Pure constructors turn caller snapshots and display-local atoms into ordinary
//! worker operations; nothing here runs native work by itself. Checked admission returns the
//! request and exact operation on refusal. Each future owns one ticket, so cancellation only
//! withdraws a queued job, a second poll is refused, and reports keep the native outcome and
//! the sampled scheduling diagnosis apart from decoding or the caller's UI application.

use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use super::{
    MAX_X11_SELECTION_BYTES, X11Atom, X11SelectionLargeTarget, X11SelectionOffer,
    X11SelectionPayload,
};
use crate::selection_data::SelectionFormat;


impl X11SelectionOffer {
    /// One UTF8_STRING target typed as itself, holding the exact bytes of text including an
    /// empty text and embedded NULs; at most MAX_X11_SELECTION_BYTES. No native work.
    pub fn utf8(utf8_string: X11Atom, text: &str) -> Result<Self, ToolkitError> {
        if text.len() > MAX_X11_SELECTION_BYTES {
            return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::Overflow, "UTF8 offer bytes"));
        }
        Self::new_large(vec![X11SelectionLargeTarget {
            target: utf8_string,
            property_type: utf8_string,
            data: X11SelectionPayload::new(SelectionFormat::Bits8, text.as_bytes())?,
        }])
    }
}









































//! Reported WM hint edits and GPU protocol / DRI3 modifier queries.

use super::*;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};

pub(crate) const MAX_X11_REPORTED_HINT_WORDS: usize = 64;
pub(crate) const MAX_X11_DRI3_MODIFIERS: usize = 256;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum X11HintRequest {
    AcceptFocus(bool),
    CloseButton(X11CloseButtonPolicy),
    NormalSize(X11NormalSizeHints),
    Decoration(X11ClientDecoration),
}

pub(super) struct HintTarget { pub(super) property: X11Atom, pub(super) property_type: X11Atom, pub(super) minimum_words: usize }

impl X11HintRequest {
    pub(super) fn apply(self, words: &mut [u32]) {
        match self {
            Self::AcceptFocus(a) => { words[WM_HINT_FLAGS_INDEX] |= WM_HINT_INPUT_FLAG; words[WM_HINT_INPUT_INDEX] = u32::from(a); }
            Self::CloseButton(p) => {
                words[MOTIF_FLAGS_INDEX] |= MOTIF_FUNCTIONS_FLAG;
                words[MOTIF_FUNCTIONS_INDEX] = match p {
                    X11CloseButtonPolicy::Enabled => MOTIF_FUNCTION_ALL,
                    X11CloseButtonPolicy::Disabled => MOTIF_FUNCTION_ALL | MOTIF_FUNCTION_CLOSE,
                };
            }
            Self::NormalSize(h) => h.apply(words),
            Self::Decoration(X11ClientDecoration::Client) => { words[MOTIF_FLAGS_INDEX] |= MOTIF_DECORATIONS_FLAG; words[MOTIF_DECORATIONS_INDEX] = 0; }
            Self::Decoration(X11ClientDecoration::ServerDefault) => words[MOTIF_FLAGS_INDEX] &= !MOTIF_DECORATIONS_FLAG,
        }
    }
}

#[derive(Debug)]
pub(crate) struct X11GpuQueryReport {
    #[allow(dead_code)] pub protocol: X11GpuProtocol,
    #[allow(dead_code)] pub offered: X11GpuProtocolVersion,
    pub extension: Option<Option<u8>>,
    pub request: Option<X11Request>,
    pub negotiated: Option<X11GpuProtocolVersion>,
    pub failure: Option<X11ReportFailure>,
}

#[derive(Debug)]
pub(crate) struct X11Dri3ModifierReport {
    #[allow(dead_code)] pub window: X11Window,
    #[allow(dead_code)] pub depth: u8,
    #[allow(dead_code)] pub bits_per_pixel: u8,
    #[allow(dead_code)] pub negotiated: Option<X11GpuProtocolVersion>,
    pub request: Option<X11Request>,
    pub modifiers: Option<X11Dri3Modifiers>,
    pub failure: Option<X11ReportFailure>,
}

impl X11Connection {
    pub(super) fn hint_target(&mut self, hint: X11HintRequest) -> Result<HintTarget, X11Error> {
        Ok(match hint {
            X11HintRequest::AcceptFocus(_) => {
                let p = self.predefined(PREDEFINED_WM_HINTS);
                HintTarget { property: p, property_type: p, minimum_words: WM_HINT_MINIMUM_WORDS }
            }
            X11HintRequest::CloseButton(_) | X11HintRequest::Decoration(_) => {
                let p = self.resolve_atom(NAME_MOTIF_HINTS)?;
                HintTarget { property: p, property_type: p, minimum_words: MOTIF_MINIMUM_WORDS }
            }
            X11HintRequest::NormalSize(_) => HintTarget {
                property: self.resolve_atom(NAME_WM_NORMAL_HINTS)?,
                property_type: self.resolve_atom(NAME_WM_SIZE_HINTS)?,
                minimum_words: X11_NORMAL_SIZE_HINT_WORDS,
            },
        })
    }

    pub(crate) fn query_gpu_protocol_reported(&mut self, protocol: X11GpuProtocol, offered: X11GpuProtocolVersion) -> X11GpuQueryReport {
        let mut r = X11GpuQueryReport { protocol, offered, extension: None, request: None, negotiated: None, failure: None };
        if let Err(e) = offered.validate() { r.failure = Some(X11ReportFailure::new(X11ReportStage::Validation, e)); return r; }
        match protocol { X11GpuProtocol::Present => self.present_opcode = None, X11GpuProtocol::Dri3 => self.dri3_negotiation = None }
        let opcode = match self.query_extension(protocol.name()) {
            Ok(ext) => { r.extension = Some(ext.map(|(op, _, _)| op)); match ext { Some((op, _, _)) => op, None => return r } }
            Err(e) => { r.failure = Some(X11ReportFailure::new(X11ReportStage::Read, e)); return r; }
        };
        let mut b = request(opcode, GPU_QUERY_VERSION_MINOR_OPCODE, GPU_QUERY_VERSION_BYTES);
        put_u32(&mut b, offered.major); put_u32(&mut b, offered.minor);
        let tok = match self.send(&b) { Ok(t) => t, Err(e) => { r.failure = Some(X11ReportFailure::new(X11ReportStage::Write, e)); return r; } };
        r.request = Some(tok);
        match self.negotiated_version(tok, offered) {
            Ok(v) => {
                match protocol { X11GpuProtocol::Present => self.present_opcode = Some(opcode), X11GpuProtocol::Dri3 => self.dri3_negotiation = Some((opcode, v)) }
                r.negotiated = Some(v);
            }
            Err(e) => r.failure = Some(X11ReportFailure::new(X11ReportStage::Query, e)),
        }
        r
    }

    fn negotiated_version(&mut self, tok: X11Request, offered: X11GpuProtocolVersion) -> Result<X11GpuProtocolVersion, X11Error> {
        let reply = self.await_reply(tok, Some(u16::from(GPU_QUERY_VERSION_MINOR_OPCODE)))?;
        if !reply.additional.is_empty() {
            return self.close_with(ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, "x11: invalid: GPU protocol version reply length"));
        }
        let mut f = Cursor::new(&reply.header); f.skip(GPU_VERSION_MAJOR_OFFSET)?;
        let v = X11GpuProtocolVersion { major: f.u32()?, minor: f.u32()? };
        if v.major != offered.major || v.minor > offered.minor {
            return self.close_with(ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, "x11: invalid: GPU protocol version exceeds offer"));
        }
        Ok(v)
    }

    pub(crate) fn query_dri3_modifiers_reported(&mut self, window: X11Window, depth: u8, bpp: u8) -> X11Dri3ModifierReport {
        let mut r = X11Dri3ModifierReport { window, depth, bits_per_pixel: bpp, negotiated: self.dri3_negotiation.map(|(_, v)| v), request: None, modifiers: None, failure: None };
        let opcode = match self.dri3_modifier_target(window, depth, bpp) {
            Ok(op) => op,
            Err(e) => { r.failure = Some(X11ReportFailure::new(X11ReportStage::Validation, e)); return r; }
        };
        let mut b = request(opcode, DRI3_GET_MODIFIERS_OPCODE, DRI3_GET_MODIFIERS_BYTES);
        put_u32(&mut b, window.id); b.extend([depth, bpp, 0, 0]);
        let tok = match self.send(&b) { Ok(t) => t, Err(e) => { r.failure = Some(X11ReportFailure::new(X11ReportStage::Write, e)); return r; } };
        r.request = Some(tok);
        match self.decoded_modifiers(tok) {
            Ok(m) => r.modifiers = Some(m),
            Err(e) => r.failure = Some(X11ReportFailure::new(X11ReportStage::Query, e)),
        }
        r
    }

    fn dri3_modifier_target(&self, win: X11Window, depth: u8, bpp: u8) -> Result<u8, X11Error> {
        self.check_window(win)?;
        let op = self.dri3_opcode()?;
        if depth == 0 || depth > bpp || !self.setup.formats.iter().any(|f| f.depth == depth && f.bits_per_pixel == bpp) {
            return Err(ToolkitError::message(ErrorDomain::Native, ErrorKind::Unsupported, "x11: unsupported: DRI3 depth/bpp pair absent from setup"));
        }
        Ok(op)
    }

    fn decoded_modifiers(&mut self, tok: X11Request) -> Result<X11Dri3Modifiers, X11Error> {
        let reply = self.await_reply(tok, Some(u16::from(DRI3_GET_MODIFIERS_OPCODE)))?;
        let mut f = Cursor::new(&reply.header); f.skip(DRI3_WINDOW_MODIFIER_COUNT_OFFSET)?;
        let (wc, sc) = (f.u32()? as usize, f.u32()? as usize);
        if wc.checked_add(sc).and_then(|n| n.checked_mul(DRI3_MODIFIER_BYTES)) != Some(reply.additional.len()) {
            return self.close_with(ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, "x11: invalid: DRI3 modifier counts and reply length disagree"));
        }
        if wc > MAX_X11_DRI3_MODIFIERS || sc > MAX_X11_DRI3_MODIFIERS {
            return Err(ToolkitError::message(ErrorDomain::Native, ErrorKind::Overflow, "x11: limit: DRI3 modifiers per list"));
        }
        let mut c = Cursor::new(&reply.additional);
        let window = (0..wc).map(|_| c.u64()).collect::<Result<Vec<_>, _>>()?;
        let screen = (0..sc).map(|_| c.u64()).collect::<Result<Vec<_>, _>>()?;
        Ok(X11Dri3Modifiers { window, screen })
    }
}

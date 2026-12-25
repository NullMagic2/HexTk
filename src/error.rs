//! Module: hex_toolkit::error
//! Purpose: Structured toolkit error unifying widget, layout, style, and runtime errors.

#![deny(unsafe_code)]

use std::borrow::Cow;
use std::error::Error;
use std::fmt;
use std::sync::Arc;

/// Convenience result alias used across HexTk widget and runtime APIs.
pub type ToolkitResult<T> = std::result::Result<T, ToolkitError>;

/// Actionable failure cause, modeled after `std::io::ErrorKind`.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum ErrorKind {
    // Tree & lifecycle
    NotFound,
    AlreadyAttached,
    ForeignChild,
    Cycle,
    Destroyed,
    Stale,
    // Validation
    InvalidArgument,
    InvalidProperty,
    InvalidGeometry,
    InvalidText,
    Overflow,
    // State & capability
    Busy,
    Unsupported,
    Unavailable,
    PermissionDenied,
    // Subsystem boundaries
    Io,
    Native,
    Style,
    Render,
}

/// Subsystem that produced a [`ToolkitError`].
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum ErrorDomain {
    Toolkit,
    Widget,
    Window,
    Dialog,
    Menu,
    Entry,
    Label,
    Text,
    Layout,
    Style,
    Render,
    Native,
    Model,
    Chooser,
    Action,
    Input,
    Settings,
    Io,
}

impl ErrorDomain {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Toolkit => "toolkit",
            Self::Widget => "widget",
            Self::Window => "window",
            Self::Dialog => "dialog",
            Self::Menu => "menu",
            Self::Entry => "entry",
            Self::Label => "label",
            Self::Text => "text",
            Self::Layout => "layout",
            Self::Style => "style",
            Self::Render => "render",
            Self::Native => "native",
            Self::Model => "model",
            Self::Chooser => "chooser",
            Self::Action => "action",
            Self::Input => "input",
            Self::Settings => "settings",
            Self::Io => "io",
        }
    }
}

/// Structured toolkit error carrying root cause (`kind`), subsystem (`domain`),
/// diagnostic detail, and optional underlying `source`.
#[derive(Clone, Debug)]
pub struct ToolkitError {
    kind: ErrorKind,
    domain: ErrorDomain,
    detail: Cow<'static, str>,
    source: Option<Arc<dyn Error + Send + Sync + 'static>>,
}

impl PartialEq for ToolkitError {
    fn eq(&self, other: &Self) -> bool {
        self.kind == other.kind && self.domain == other.domain && self.detail == other.detail
    }
}

impl Eq for ToolkitError {}

impl ToolkitError {
    pub const fn new(domain: ErrorDomain, kind: ErrorKind, detail: &'static str) -> Self {
        Self {
            kind,
            domain,
            detail: Cow::Borrowed(detail),
            source: None,
        }
    }

    pub fn message(domain: ErrorDomain, kind: ErrorKind, detail: impl Into<String>) -> Self {
        Self {
            kind,
            domain,
            detail: Cow::Owned(detail.into()),
            source: None,
        }
    }

    pub fn with_source<E>(
        domain: ErrorDomain,
        kind: ErrorKind,
        detail: &'static str,
        source: E,
    ) -> Self
    where
        E: Error + Send + Sync + 'static,
    {
        Self {
            kind,
            domain,
            detail: Cow::Borrowed(detail),
            source: Some(Arc::new(source)),
        }
    }

    /// Wrap any `Display` error (including `!Send` widget errors) into a structured `ToolkitError`.
    pub fn from_display(domain: ErrorDomain, kind: ErrorKind, err: impl fmt::Display) -> Self {
        Self {
            kind,
            domain,
            detail: Cow::Owned(err.to_string()),
            source: None,
        }
    }

    /// Wrap any `Debug` error into a structured `ToolkitError`.
    pub fn from_debug(domain: ErrorDomain, kind: ErrorKind, err: impl fmt::Debug) -> Self {
        Self {
            kind,
            domain,
            detail: Cow::Owned(format!("{err:?}")),
            source: None,
        }
    }

    pub(crate) fn class(err: impl fmt::Debug) -> Self {
        Self::from_debug(ErrorDomain::Widget, ErrorKind::InvalidArgument, err)
    }

    /// Match a structured `<subsystem>: <variant>` diagnostic prefix produced by toolkit operations.
    pub fn has_tag(&self, tag: &str) -> bool {
        self.detail == tag
            || (self.detail.starts_with(tag)
                && self
                    .detail
                    .as_bytes()
                    .get(tag.len())
                    .is_some_and(|b| *b == b':' || *b == b' ' || *b == b'('))
    }

    pub(crate) fn from_source(err: impl fmt::Debug) -> Self {
        Self::from_debug(ErrorDomain::Widget, ErrorKind::InvalidArgument, err)
    }

    pub(crate) fn to_widget_error(&self) -> crate::widget::WidgetError {
        self.clone()
    }

    pub(crate) fn into_widget_error(self) -> crate::widget::WidgetError {
        self
    }

    pub fn dbus_remote_error(&self) -> Option<&crate::desktop_bus::BusMessage> {
        self.downcast_source::<crate::desktop_bus::BusMessage>()
    }

    pub fn downcast_source<E: Error + 'static>(&self) -> Option<&E> {
        self.source.as_deref()?.downcast_ref::<E>()
    }

    pub fn io_error(&self) -> Option<&std::io::Error> {
        self.downcast_source::<std::io::Error>()
    }

    pub const fn kind(&self) -> ErrorKind {
        self.kind
    }

    pub const fn domain(&self) -> ErrorDomain {
        self.domain
    }

    pub fn detail(&self) -> &str {
        &self.detail
    }

    pub const fn is(&self, kind: ErrorKind) -> bool {
        matches!(
            (self.kind, kind),
            (ErrorKind::NotFound, ErrorKind::NotFound)
                | (ErrorKind::AlreadyAttached, ErrorKind::AlreadyAttached)
                | (ErrorKind::ForeignChild, ErrorKind::ForeignChild)
                | (ErrorKind::Cycle, ErrorKind::Cycle)
                | (ErrorKind::Destroyed, ErrorKind::Destroyed)
                | (ErrorKind::Stale, ErrorKind::Stale)
                | (ErrorKind::InvalidArgument, ErrorKind::InvalidArgument)
                | (ErrorKind::InvalidProperty, ErrorKind::InvalidProperty)
                | (ErrorKind::InvalidGeometry, ErrorKind::InvalidGeometry)
                | (ErrorKind::InvalidText, ErrorKind::InvalidText)
                | (ErrorKind::Overflow, ErrorKind::Overflow)
                | (ErrorKind::Busy, ErrorKind::Busy)
                | (ErrorKind::Unsupported, ErrorKind::Unsupported)
                | (ErrorKind::Unavailable, ErrorKind::Unavailable)
                | (ErrorKind::PermissionDenied, ErrorKind::PermissionDenied)
                | (ErrorKind::Io, ErrorKind::Io)
                | (ErrorKind::Native, ErrorKind::Native)
                | (ErrorKind::Style, ErrorKind::Style)
                | (ErrorKind::Render, ErrorKind::Render)
        )
    }
}

impl fmt::Display for ToolkitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {:?}: {}", self.domain.as_str(), self.kind, self.detail)?;
        if let Some(source) = &self.source {
            write!(f, " ({source})")?;
        }
        Ok(())
    }
}

impl Error for ToolkitError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.source.as_deref().map(|e| e as &(dyn Error + 'static))
    }
}

impl From<std::io::Error> for ToolkitError {
    fn from(err: std::io::Error) -> Self {
        let kind = match err.kind() {
            std::io::ErrorKind::NotFound => ErrorKind::NotFound,
            std::io::ErrorKind::PermissionDenied => ErrorKind::PermissionDenied,
            std::io::ErrorKind::InvalidInput | std::io::ErrorKind::InvalidData => {
                ErrorKind::InvalidArgument
            }
            std::io::ErrorKind::Unsupported => ErrorKind::Unsupported,
            _ => ErrorKind::Io,
        };
        Self::with_source(ErrorDomain::Io, kind, "io", err)
    }
}

macro_rules! impl_toolkit_error_from {
    ($($source:ty => ($domain:ident, $kind:ident)),* $(,)?) => {$(
        impl From<$source> for ToolkitError {
            fn from(err: $source) -> Self {
                Self::from_debug(ErrorDomain::$domain, ErrorKind::$kind, err)
            }
        }
    )*};
}





impl From<Box<ToolkitError>> for ToolkitError {
    fn from(err: Box<ToolkitError>) -> Self {
        *err
    }
}

impl From<std::rc::Rc<ToolkitError>> for ToolkitError {
    fn from(err: std::rc::Rc<ToolkitError>) -> Self {
        (*err).clone()
    }
}



impl_toolkit_error_from!(
    read_fonts::ReadError => (Text, Render),
    read_fonts::ps::error::Error => (Text, Render),
    crate::font::FontPostScriptError => (Text, Render),
    crate::color::ColorError => (Style, InvalidArgument),
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toolkit_error_preserves_kind_domain_detail_and_source() {
        let io_err = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied");
        let err: ToolkitError = io_err.into();
        assert_eq!(err.kind(), ErrorKind::PermissionDenied);
        assert_eq!(err.domain(), ErrorDomain::Io);
        assert!(err.source().is_some());
        assert!(err.to_string().contains("[io] PermissionDenied"));

        let cycle = ToolkitError::new(ErrorDomain::Menu, ErrorKind::Cycle, "submenu cycle");
        assert!(cycle.is(ErrorKind::Cycle));
        assert_eq!(cycle.domain(), ErrorDomain::Menu);
        assert_eq!(cycle.detail(), "submenu cycle");
        assert!(cycle.source().is_none());
        assert_eq!(cycle.to_string(), "[menu] Cycle: submenu cycle");
    }

    #[test]
    fn toolkit_result_propagates_across_subsystems() {
        fn inner() -> ToolkitResult<()> {
            let io_err = std::io::Error::new(std::io::ErrorKind::NotFound, "missing file");
            Err(io_err)?;
            Ok(())
        }
        let err = inner().unwrap_err();
        assert_eq!(err.kind(), ErrorKind::NotFound);
        assert_eq!(err.domain(), ErrorDomain::Io);
    }
}

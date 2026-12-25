//! Module: hextk_transfer
//! Purpose: Hypervisor- and transport-agnostic guest/host clipboard, file, and DnD transfer API.
//! Created: 2026-12-25
//! Architecture: Exposes SharingPolicy, TransferPeer, RemoteStreamSource, HostRangeReader,
//! TransferManifest, TransferSession, and SessionHub with zero unsafe code or VM coupling.

#![deny(unsafe_code)]

pub mod broker;
pub mod codec_bitmap;
pub mod codec_html;
pub mod fuse_fs;
pub mod host_export;
pub mod manifest;
pub mod mime;
pub mod peer;
pub mod policy;
pub mod portal;
pub mod progress;
pub mod security;
pub mod session;
#[cfg(target_os = "linux")]
pub mod wayland_data_control;
#[cfg(unix)]
pub mod x11_broker;
pub mod xdg_file_transfer;

pub use broker::{
    HostEventSink, HostPublishedOffer, HostSelectionBackend, HostSelectionEvent, HostStreamOpen,
    SelectionBroker,
};
pub use codec_bitmap::{
    BmpToPngTranscoder, DibToPngTranscoder, PngToBmpTranscoder, PngToDibTranscoder, dib_to_png,
    png_to_dib,
};
pub use codec_html::{
    CfHtmlToHtmlTranscoder, HtmlFragmentHeader, HtmlToCfHtmlTranscoder, cf_html_to_utf8_html,
    parse_html_fragment_header, utf8_html_to_cf_html,
};
pub use fuse_fs::{CreditLease, CreditWindow, FusePortalConfig, FuseVirtualFs};
pub use host_export::{
    GnomeCopyAction, LazyHostRangeReader, export_host_file_offer_to_session, parse_file_uri,
    parse_gnome_copied_files, parse_uri_list, resolve_host_file_offer,
};
pub use manifest::{
    ManifestNode, ManifestTree, ROOT_INODE, default_session_mount_root, encode_file_uri,
    encode_gnome_copied_files, encode_uri_list, regular_file_entry, sanitize_relative_path,
    validate_symlink_target,
};
pub use mime::{
    MIME_GNOME_COPIED_FILES, MIME_HTML_FRAGMENT, MIME_IMAGE_BMP, MIME_IMAGE_DIB, MIME_IMAGE_PNG,
    MIME_TEXT_HTML, MIME_TEXT_PLAIN, MIME_TEXT_PLAIN_UTF8, MIME_TEXT_URI_LIST, MIME_TEXT_UTF16_LE,
    MIME_UTF8_STRING, MIME_XDG_FILE_TRANSFER, MimeRegistry, MimeTranscoder, PassthroughTranscoder,
    TranscodeBudget, Utf8ToUtf16CrlfTranscoder, Utf16CrlfToUtf8Transcoder, utf8_lf_to_utf16le_crlf,
    utf16le_crlf_to_utf8_lf,
};
pub use peer::{
    ClipboardOffer, DragOffer, HostRangeReader, OfferEpoch, RemoteStreamSource, SessionId,
    TransferEntry, TransferEntryId, TransferEntryKind, TransferManifest, TransferPeer,
};
pub use policy::{
    PolicyRevocation, ShareChannel, ShareDirection, SharingPolicy, TransferDirection,
};
pub use portal::{PortalFileOffer, TransferPortal};
pub use progress::{TransferHandle, TransferProgress, TransferState};
pub use security::{
    FuseMountOptions, SandboxQuotas, SanitizationReport, sanitize_and_validate_manifest,
    validate_entry_mode, validate_manifest_entry, validate_symlink_within_root,
};
pub use session::{PolicyChangeEvent, SessionHub, TransferSession};
#[cfg(target_os = "linux")]
pub use wayland_data_control::{
    DataControlProtocol, RegistryDiscovery, WaylandDataControlBackend,
};
#[cfg(unix)]
pub use x11_broker::{MemorySelectionBackend, X11SelectionBrokerBackend};
pub use xdg_file_transfer::{
    MemoryXdgFileTransferPortal, XDG_FILE_TRANSFER_INTERFACE, XDG_PORTAL_BUS_NAME,
    XDG_PORTAL_OBJECT_PATH, XdgPortalTransport, XdgTransferKey, XdgTransferOptions,
    session_dbus_socket_path,
};

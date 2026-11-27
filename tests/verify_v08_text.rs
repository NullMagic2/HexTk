//! Module: hex_toolkit.tests.verify_v08_text
//! Purpose: Verify TextBuffer editing, marks, iterators, tags and signals against GTK 3.24.
//! Created: 2026-11-13
//! Architecture: External scenarios drive the public crate API; the buffer submodule holds the
//! scenarios and the support submodule the shared event log.

#[path = "verify_v08_text/support.rs"]
mod support;

#[path = "verify_v08_text/buffer.rs"]
mod buffer;

//! Module: hex_toolkit.tests.verify_smoke.s06
//! Purpose: Group the sixth smoke batch (boxes, Bin, Border, Requisition, Label, widget class
//! metadata, WidgetPath, Viewport, Scrollable, OffscreenWindow, WindowGroup, Tooltip, tree
//! paths, references and proxies, the toolbar family and TreeView).
//! Created: 2026-11-16
//! Architecture: Each group file covers related classes through the public crate API and the
//! shared fixture; test names read smoke_s06::<group>::<test>.

#[path = "s06/boxes.rs"]
mod boxes;

#[path = "s06/label.rs"]
mod label;

#[path = "s06/styling.rs"]
mod styling;

#[path = "s06/viewport.rs"]
mod viewport;

#[path = "s06/tooltip.rs"]
mod tooltip;

#[path = "s06/trees.rs"]
mod trees;

#[path = "s06/toolbar.rs"]
mod toolbar;

#[path = "s06/tree_view.rs"]
mod tree_view;

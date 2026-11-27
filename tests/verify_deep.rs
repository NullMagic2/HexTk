//! Module: hex_toolkit.tests.verify_deep
//! Purpose: Deep behaviour tests of GTK 3.24 dispatch, emission order and re-entrancy.
//! Created: 2026-11-17
//! Architecture: One shared binary; each batch owns tests/verify_deep/dNN/ and adds its
//! modules here with #[path] lines. The smoke fixture supplies the offscreen host, notify
//! recorders and Xvfb helpers; module names start with the batch label (deep_d01_...).

#[path = "verify_smoke/fixture.rs"]
mod fixture;

#[path = "verify_deep/d01/harness.rs"]
mod deep_d01_harness;

#[path = "verify_deep/d01/pointer.rs"]
mod deep_d01_pointer;

#[path = "verify_deep/d01/gestures.rs"]
mod deep_d01_gestures;

#[path = "verify_deep/d01/keys.rs"]
mod deep_d01_keys;

#[path = "verify_deep/d01/focus.rs"]
mod deep_d01_focus;

#[path = "verify_deep/d01/grabs.rs"]
mod deep_d01_grabs;

#[path = "verify_deep/d01/reentrancy.rs"]
mod deep_d01_reentrancy;

#[path = "verify_deep/d01/gdk.rs"]
mod deep_d01_gdk;

#[path = "verify_deep/d02/harness.rs"]
mod deep_d02_harness;

#[path = "verify_deep/d02/order.rs"]
mod deep_d02_order;

#[path = "verify_deep/d02/visibility.rs"]
mod deep_d02_visibility;

#[path = "verify_deep/d02/destroy.rs"]
mod deep_d02_destroy;

#[path = "verify_deep/d02/hierarchy.rs"]
mod deep_d02_hierarchy;

#[path = "verify_deep/d02/reentrancy.rs"]
mod deep_d02_reentrancy;

#[path = "verify_deep/d02/container.rs"]
mod deep_d02_container;

#[path = "verify_deep/d02/window.rs"]
mod deep_d02_window;

#[path = "verify_deep/d02/gdk.rs"]
mod deep_d02_gdk;

#[path = "verify_deep/d03/harness.rs"]
mod deep_d03_harness;

#[path = "verify_deep/d03/request.rs"]
mod deep_d03_request;

#[path = "verify_deep/d03/allocation.rs"]
mod deep_d03_allocation;

#[path = "verify_deep/d03/expand.rs"]
mod deep_d03_expand;

#[path = "verify_deep/d03/boxes.rs"]
mod deep_d03_boxes;

#[path = "verify_deep/d03/containers.rs"]
mod deep_d03_containers;

#[path = "verify_deep/d03/scrolling.rs"]
mod deep_d03_scrolling;

#[path = "verify_deep/d03/stacks.rs"]
mod deep_d03_stacks;

#[path = "verify_deep/d03/lists.rs"]
mod deep_d03_lists;

#[path = "verify_deep/d03/groups.rs"]
mod deep_d03_groups;

#[path = "verify_deep/d03/resize.rs"]
mod deep_d03_resize;

#[path = "verify_deep/d03/removal.rs"]
mod deep_d03_removal;

#[path = "verify_deep/d04/harness.rs"]
mod deep_d04_harness;

#[path = "verify_deep/d04/buffer.rs"]
mod deep_d04_buffer;

#[path = "verify_deep/d04/iter.rs"]
mod deep_d04_iter;

#[path = "verify_deep/d04/marks.rs"]
mod deep_d04_marks;

#[path = "verify_deep/d04/entry.rs"]
mod deep_d04_entry;

#[path = "verify_deep/d04/spin.rs"]
mod deep_d04_spin;

#[path = "verify_deep/d04/label.rs"]
mod deep_d04_label;

#[path = "verify_deep/d04/view.rs"]
mod deep_d04_view;

#[path = "verify_deep/d04/accel.rs"]
mod deep_d04_accel;

#[path = "verify_deep/d04/input.rs"]
mod deep_d04_input;

#[path = "verify_deep/d05/harness.rs"]
mod deep_d05_harness;

#[path = "verify_deep/d05/popup.rs"]
mod deep_d05_popup;

#[path = "verify_deep/d05/shell.rs"]
mod deep_d05_shell;

#[path = "verify_deep/d05/items.rs"]
mod deep_d05_items;

#[path = "verify_deep/d05/accel.rs"]
mod deep_d05_accel;

#[path = "verify_deep/d05/popover.rs"]
mod deep_d05_popover;

#[path = "verify_deep/d05/combo.rs"]
mod deep_d05_combo;

#[path = "verify_deep/d05/tooltip.rs"]
mod deep_d05_tooltip;

#[path = "verify_deep/d05/menubar.rs"]
mod deep_d05_menubar;

#[path = "verify_deep/d06/harness.rs"]
mod deep_d06_harness;

#[path = "verify_deep/d06/models.rs"]
mod deep_d06_models;

#[path = "verify_deep/d06/proxies.rs"]
mod deep_d06_proxies;

#[path = "verify_deep/d06/selection.rs"]
mod deep_d06_selection;

#[path = "verify_deep/d06/view.rs"]
mod deep_d06_view;

#[path = "verify_deep/d06/columns.rs"]
mod deep_d06_columns;

#[path = "verify_deep/d06/cells.rs"]
mod deep_d06_cells;

#[path = "verify_deep/d06/area.rs"]
mod deep_d06_area;

#[path = "verify_deep/d06/icons.rs"]
mod deep_d06_icons;

#[path = "verify_deep/gaps/focus.rs"]
mod deep_gap_focus;

#[path = "verify_deep/gaps/timers.rs"]
mod deep_gap_timers;

#[path = "verify_deep/gaps/popovers.rs"]
mod deep_gap_popovers;

#[path = "verify_deep/gaps/toplevel.rs"]
mod deep_gap_toplevel;

#[path = "verify_deep/gaps/entry.rs"]
mod deep_gap_entry;

#[path = "verify_deep/gaps/trees.rs"]
mod deep_gap_trees;

#[path = "verify_deep/gaps/views.rs"]
mod deep_gap_views;

#[path = "verify_deep/gaps/ui.rs"]
mod deep_gap_ui;

#[path = "verify_deep/gaps/text.rs"]
mod deep_gap_text;

#[path = "verify_deep/gaps/controllers.rs"]
mod deep_gap_controllers;

#[path = "verify_deep/gaps/input.rs"]
mod deep_gap_input;

#[path = "verify_deep/gaps/paint.rs"]
mod deep_gap_paint;

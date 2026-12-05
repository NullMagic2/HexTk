//! Module: hex_toolkit.tests.verify_gdk
//! Purpose: Scenario tests proving the Gdk.* contracts on private fake X servers.
//! Created: 2026-11-21
//! Architecture: One shared binary; fakes.rs is the shared fake-display kit (Xvfb servers, the
//! sandboxed dummy Xorg with inputtest devices, X client tools, sessions) and each batch owns
//! tests/verify_gdk/gNN/ with modules named gdk_gNN_group added here by #[path] lines. Tests use
//! only the public crate API and never touch the runner's own display.

#[path = "verify_gdk/fakes.rs"]
mod fakes;

#[path = "verify_gdk/g01/visuals.rs"]
mod gdk_g01_visuals;

#[path = "verify_gdk/g01/displays.rs"]
mod gdk_g01_displays;

#[path = "verify_gdk/g01/screens.rs"]
mod gdk_g01_screens;

#[path = "verify_gdk/g01/monitors.rs"]
mod gdk_g01_monitors;

#[path = "verify_gdk/g01/selections.rs"]
mod gdk_g01_selections;

#[path = "verify_gdk/g01/lifecycle.rs"]
mod gdk_g01_lifecycle;

#[path = "verify_gdk/g01/misc.rs"]
mod gdk_g01_misc;

#[path = "verify_gdk/g01/signals.rs"]
mod gdk_g01_signals;

#[path = "verify_gdk/g02/support.rs"]
mod gdk_g02_support;

#[path = "verify_gdk/g02/grabs.rs"]
mod gdk_g02_grabs;

#[path = "verify_gdk/g02/queries.rs"]
mod gdk_g02_queries;

#[path = "verify_gdk/g02/hierarchy.rs"]
mod gdk_g02_hierarchy;

#[path = "verify_gdk/g02/devices.rs"]
mod gdk_g02_devices;

#[path = "verify_gdk/g02/cursors.rs"]
mod gdk_g02_cursors;

#[path = "verify_gdk/g02/tools.rs"]
mod gdk_g02_tools;

#[path = "verify_gdk/g02/seats.rs"]
mod gdk_g02_seats;

#[path = "verify_gdk/g02/lifecycle.rs"]
mod gdk_g02_lifecycle;

#[path = "verify_gdk/g02/backend.rs"]
mod gdk_g02_backend;

#[path = "verify_gdk/g02/manager.rs"]
mod gdk_g02_manager;

#[path = "verify_gdk/g03/values.rs"]
mod gdk_g03_values;

#[path = "verify_gdk/g03/threads.rs"]
mod gdk_g03_threads;

#[path = "verify_gdk/g03/keymap.rs"]
mod gdk_g03_keymap;

#[path = "verify_gdk/g03/support.rs"]
mod gdk_g03_support;

#[path = "verify_gdk/g03/events.rs"]
mod gdk_g03_events;

#[path = "verify_gdk/g03/selections.rs"]
mod gdk_g03_selections;

#[path = "verify_gdk/g03/drag.rs"]
mod gdk_g03_drag;

#[path = "verify_gdk/g03/managed.rs"]
mod gdk_g03_managed;

#[path = "verify_gdk/g03/misc.rs"]
mod gdk_g03_misc;

#[path = "verify_gdk/g03/objects.rs"]
mod gdk_g03_objects;

#[path = "verify_gdk/g03/drag_more.rs"]
mod gdk_g03_drag_more;

#[path = "verify_gdk/g04/support.rs"]
mod gdk_g04_support;

#[path = "verify_gdk/g04/clock.rs"]
mod gdk_g04_clock;

#[path = "verify_gdk/g04/drawing.rs"]
mod gdk_g04_drawing;

#[path = "verify_gdk/g04/cairo.rs"]
mod gdk_g04_cairo;

#[path = "verify_gdk/g04/gl.rs"]
mod gdk_g04_gl;

#[path = "verify_gdk/g04/launch.rs"]
mod gdk_g04_launch;

#[path = "verify_gdk/g04/values.rs"]
mod gdk_g04_values;

#[path = "verify_gdk/g04/windows.rs"]
mod gdk_g04_windows;

#[path = "verify_gdk/g04/program.rs"]
mod gdk_g04_program;

#[path = "verify_gdk/g05/support.rs"]
mod gdk_g05_support;

#[path = "verify_gdk/g05/states.rs"]
mod gdk_g05_states;

#[path = "verify_gdk/g05/hints.rs"]
mod gdk_g05_hints;

#[path = "verify_gdk/g05/texts.rs"]
mod gdk_g05_texts;

#[path = "verify_gdk/g05/moves.rs"]
mod gdk_g05_moves;

#[path = "verify_gdk/g06/support.rs"]
mod gdk_g06_support;

#[path = "verify_gdk/g06/geometry.rs"]
mod gdk_g06_geometry;

#[path = "verify_gdk/g06/hierarchy.rs"]
mod gdk_g06_hierarchy;

#[path = "verify_gdk/g06/events.rs"]
mod gdk_g06_events;

#[path = "verify_gdk/g06/shapes.rs"]
mod gdk_g06_shapes;

#[path = "verify_gdk/g06/painting.rs"]
mod gdk_g06_painting;

#[path = "verify_gdk/g06/placement.rs"]
mod gdk_g06_placement;

#[path = "verify_gdk/g06/offscreen.rs"]
mod gdk_g06_offscreen;

#[path = "verify_gdk/fix/support.rs"]
mod gdk_fix_support;

#[path = "verify_gdk/fix/clock.rs"]
mod gdk_fix_clock;

#[path = "verify_gdk/fix/windows.rs"]
mod gdk_fix_windows;

#[path = "verify_gdk/fix/displays.rs"]
mod gdk_fix_displays;

#[path = "verify_gdk/fix/screens.rs"]
mod gdk_fix_screens;

#[path = "verify_gdk/fix/text.rs"]
mod gdk_fix_text;

#[path = "verify_gdk/xproxy.rs"]
mod xproxy;

#[path = "verify_gdk/g07/support.rs"]
mod gdk_g07_support;

#[path = "verify_gdk/g07/proxy.rs"]
mod gdk_g07_proxy;

#[path = "verify_gdk/g07/edid.rs"]
mod gdk_g07_edid;

#[path = "verify_gdk/g07/subpixel.rs"]
mod gdk_g07_subpixel;

//! Module: hex_toolkit.tests.verify_gtk.k13.support
//! Purpose: Share the gtk-k13 sweep helpers: the probe row key width, GTK's printf forms for
//! bytes, flags and absent values, the private Xvfb display for clipboard and selection tests,
//! and the builder fixture directory.
//! Created: 2026-11-24
//! Architecture: The probes (V/probes/gtk-k13/*.c) print bytes as lower-case hex ("-" when
//! empty, "null" when absent) and booleans as 0/1; these helpers format HexTk's values the same
//! way. The native display is the runner's own xvfb-run display: no test reaches the user's
//! display, clipboard, selections or GPU.

use hex_toolkit::selection_data::SelectionTarget;
use hex_toolkit::x11::{X11AtomName, X11Connection, X11Display};
use std::time::Duration;

/// The key fields of the gtk-k13 probe rows ("group|case|values").
pub const KEY_FIELDS: usize = 2;
/// X11 CurrentTime: the server substitutes its own time.
const CURRENT_TIME: u32 = 0;
/// Upper bound of one native round trip in a k13 test.
pub const NATIVE_WAIT: Duration = Duration::from_secs(10);

/// Bytes as the probes' hex(): lower-case pairs, "-" for an empty payload, "null" for none.
pub fn hex(bytes: Option<&[u8]>) -> String {
    match bytes {
        None => "null".to_owned(),
        Some([]) => "-".to_owned(),
        Some(bytes) => bytes.iter().map(|byte| format!("{byte:02x}")).collect(),
    }
}

pub fn flag(value: bool) -> String {
    u8::from(value).to_string()
}

pub fn s(value: Option<&str>) -> String {
    value.unwrap_or("null").to_owned()
}

pub fn target(name: &str) -> SelectionTarget {
    SelectionTarget::new(name).unwrap()
}

/// A list as the probes' join(): ',' separated, "-" when empty, "null" when absent.
pub fn join(values: Option<&[String]>) -> String {
    match values {
        None => "null".to_owned(),
        Some([]) => "-".to_owned(),
        Some(values) => values.join(","),
    }
}

/// Leaves the named selections unowned on the runner's Xvfb, as the probe's fresh server starts,
/// so a test reading empty selections does not rely on earlier tests (None at server time).
pub fn clear_selections(names: &[&str]) {
    let name = std::env::var("DISPLAY").expect("xvfb-run provides DISPLAY");
    let address = X11Display::parse(&name).expect("display name parses");
    let cookie = hex_toolkit::toolkit_init::xauthority_cookie(&name);
    let mut connection =
        X11Connection::connect(address, cookie.as_ref(), NATIVE_WAIT).expect("raw connection");
    for name in names {
        let atom_name = X11AtomName::new(name.as_bytes().to_vec()).expect("atom name");
        let atom = connection
            .intern_atom(&atom_name, false)
            .expect("intern")
            .expect("atom exists");
        connection
            .set_selection_owner(atom, None, CURRENT_TIME)
            .expect("release the selection");
        // The reply orders the release before anything the test does next.
        let _ = connection.get_selection_owner(atom).expect("owner reply");
    }
}

/// Interns names on the runner's Xvfb server through a raw connection (atoms are global to
/// the server, so every display connection of the test sees the same numbers).
pub fn intern_atoms(names: &[&str]) -> Vec<u32> {
    let name = std::env::var("DISPLAY").expect("xvfb-run provides DISPLAY");
    let address = X11Display::parse(&name).expect("display name parses");
    let cookie = hex_toolkit::toolkit_init::xauthority_cookie(&name);
    let mut connection =
        X11Connection::connect(address, cookie.as_ref(), NATIVE_WAIT).expect("raw connection");
    names
        .iter()
        .map(|name| {
            let atom_name = X11AtomName::new(name.as_bytes().to_vec()).expect("atom name");
            connection
                .intern_atom(&atom_name, false)
                .expect("intern")
                .expect("atom exists")
                .id()
        })
        .collect()
}

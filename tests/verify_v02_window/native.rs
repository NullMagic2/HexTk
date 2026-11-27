//! Module: hex_toolkit.tests.verify_v02_window.native
//! Purpose: Verify the toplevel's own native window on show, title and hint propagation.
//! Created: 2026-11-13
//! Architecture: Uses the shared Xvfb fixture; server state is read back through xprop.

use crate::support::{NativeFixture, map_state, xid, xprop};
use hex_toolkit::{Label, OwnedWidget};

#[test]
fn shown_toplevel_creates_and_maps_its_own_native_window() {
    let fixture = NativeFixture::open();
    let window = fixture.window();
    window.set_title(Some("Hex smoke")).unwrap();
    // gtk_window_map maps a child that was shown before the window itself.
    let label = Label::new("content");
    label.widget().show().unwrap();
    window
        .set_child(Some(&OwnedWidget::new(label.clone())))
        .unwrap();
    assert!(!label.widget().get_mapped());
    window.widget().show().unwrap();
    assert!(
        window.widget().get_realized(),
        "{:?}",
        window.take_native_error()
    );
    let id = xid(&window).expect("native window");
    assert!(fixture.pump_until(|| window.widget().get_mapped()));
    assert!(
        fixture.pump_until(|| map_state(id) == "IsViewable"),
        "{}",
        map_state(id)
    );
    assert!(label.widget().get_mapped());
    assert!(
        xprop(id, "WM_NAME").contains("\"Hex smoke\""),
        "{}",
        xprop(id, "WM_NAME")
    );
    // gtk_window_set_title on a realized window updates the native title at once.
    window.set_title(Some("Renamed")).unwrap();
    let renamed = fixture.pump_until(|| xprop(id, "_NET_WM_NAME").contains("\"Renamed\""));
    assert!(renamed, "{}", xprop(id, "_NET_WM_NAME"));
    assert!(xprop(id, "WM_NAME").contains("\"Renamed\""));
    window.widget().destroy();
    assert!(!label.widget().get_mapped());
    assert!(
        fixture.pump_until(|| map_state(id).is_empty()),
        "native window outlived destroy"
    );
}

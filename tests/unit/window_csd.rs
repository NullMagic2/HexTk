use super::{Window, csd_resize_edge};
use crate::x11::X11ResizeEdge;

#[test]
fn default_csd_titlebar_installs_and_syncs_title() {
    let win = Window::new();
    win.set_title(Some("Initial Title")).expect("set_title");
    assert!(win.snapshot().titlebar.is_none());
    win.install_default_csd_titlebar().expect("install default CSD titlebar");
    assert!(win.snapshot().titlebar.is_some());
    assert!(win.snapshot().client_decorations_requested());
    let tb = win.snapshot().titlebar.as_ref().expect("titlebar present").object.widget_state();
    assert!(tb.get_style_context().expect("style").has_class("default-decoration"));
    assert!(tb.get_style_context().expect("style").has_class("titlebar"));
    win.set_title(Some("Updated Title")).expect("update title");
    assert_eq!(win.snapshot().title.as_deref(), Some("Updated Title"));
}

#[test]
fn csd_resize_edge_detects_corners_edges_and_interior() {
    assert_eq!(csd_resize_edge(2.0, 2.0, 800, 600), Some(X11ResizeEdge::NorthWest));
    assert_eq!(csd_resize_edge(798.0, 2.0, 800, 600), Some(X11ResizeEdge::NorthEast));
    assert_eq!(csd_resize_edge(2.0, 598.0, 800, 600), Some(X11ResizeEdge::SouthWest));
    assert_eq!(csd_resize_edge(798.0, 598.0, 800, 600), Some(X11ResizeEdge::SouthEast));
    assert_eq!(csd_resize_edge(2.0, 300.0, 800, 600), Some(X11ResizeEdge::West));
    assert_eq!(csd_resize_edge(798.0, 300.0, 800, 600), Some(X11ResizeEdge::East));
    assert_eq!(csd_resize_edge(400.0, 2.0, 800, 600), Some(X11ResizeEdge::North));
    assert_eq!(csd_resize_edge(400.0, 598.0, 800, 600), Some(X11ResizeEdge::South));
    assert_eq!(csd_resize_edge(400.0, 300.0, 800, 600), None);
}

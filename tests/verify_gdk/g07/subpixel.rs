//! Module: hex_toolkit.tests.verify_gdk.g07.subpixel
//! Purpose: Prove GdkMonitor's subpixel layout, its change notification and out-of-range RandR
//! orders against GTK 3.24.52 on a proxy display that rewrites the output's subpixel order.
//! Created: 2026-11-29
//! Architecture: The FakeRandrProxy sets RRGetOutputInfo's subpixel byte; changes reach HexTk as
//! injected RandR events through watch_output_changes. Expected values come from V/probes/g07:
//! GDK maps orders 1..5 to the RandR names, anything else to unknown, and notifies the layout
//! only when it changes.

use crate::gdk_g07_support::{Proxied, take};
use crate::xproxy::{FakeEdid, FakeRandrEvent};
use hex_toolkit::gdk_desktop::{GdkMonitorProperty, GdkMonitorValue, GdkSubpixelLayout};

/// RandR SubPixel orders in protocol order with GDK's layout for each.
const ORDERS: [(u8, GdkSubpixelLayout); 6] = [
    (0, GdkSubpixelLayout::Unknown),
    (1, GdkSubpixelLayout::HorizontalRgb),
    (2, GdkSubpixelLayout::HorizontalBgr),
    (3, GdkSubpixelLayout::VerticalRgb),
    (4, GdkSubpixelLayout::VerticalBgr),
    (5, GdkSubpixelLayout::None),
];
/// Orders past RandR's SubPixelNone that a driver might still report.
const OUT_OF_RANGE: [u8; 2] = [9, u8::MAX];

fn changed(layout: GdkSubpixelLayout, manufacturer: Option<&str>) -> String {
    format!(
        "changed {layout:?} {:?} {:?}",
        manufacturer.map(str::to_owned),
        Some("screen".to_owned())
    )
}

#[test]
fn every_randr_subpixel_order_maps_to_its_gdk_layout() {
    let proxied = Proxied::start(4, None);
    let monitor = proxied.monitor();
    assert_eq!(
        monitor.get_subpixel_layout(),
        GdkSubpixelLayout::VerticalBgr,
        "the order is read when the display opens"
    );
    for (order, layout) in ORDERS {
        proxied.proxy.set_subpixel(order);
        proxied.session.refresh();
        assert_eq!(monitor.get_subpixel_layout(), layout, "RandR order {order}");
        assert!(matches!(
            monitor.property(GdkMonitorProperty::SubpixelLayout),
            GdkMonitorValue::Subpixel(value) if value == layout
        ));
        assert_eq!(monitor.snapshot().subpixel, layout);
    }
    assert!(monitor.is_valid());
}

#[test]
fn an_announced_subpixel_change_notifies_once_and_only_when_the_layout_changes() {
    let proxied = Proxied::start(0, None);
    let monitor = proxied.monitor();
    proxied.watch();
    let log = proxied.log();

    proxied.proxy.set_subpixel(2);
    proxied.announce(FakeRandrEvent::OutputChange).unwrap();
    assert_eq!(
        take(&log),
        vec![changed(GdkSubpixelLayout::HorizontalBgr, None)],
        "notify::subpixel-layout without monitors-changed or size-changed"
    );
    assert_eq!(
        monitor.get_subpixel_layout(),
        GdkSubpixelLayout::HorizontalBgr
    );

    proxied.announce(FakeRandrEvent::OutputProperty).unwrap();
    assert!(take(&log).is_empty(), "an unchanged layout is not notified");

    proxied.proxy.set_subpixel(5);
    proxied.announce(FakeRandrEvent::ScreenChange).unwrap();
    assert_eq!(take(&log), vec![changed(GdkSubpixelLayout::None, None)]);

    proxied.proxy.set_edid(Some(&FakeEdid::new("ABC")));
    proxied.announce(FakeRandrEvent::OutputProperty).unwrap();
    assert_eq!(
        take(&log),
        vec![changed(GdkSubpixelLayout::None, Some("ABC"))],
        "an EDID change leaves the layout alone"
    );
    assert_eq!(monitor.get_subpixel_layout(), GdkSubpixelLayout::None);
    assert!(monitor.is_valid());
    assert_eq!(proxied.monitor().native_output(), monitor.native_output());
}

#[test]
fn an_out_of_range_subpixel_order_reads_as_unknown() {
    let proxied = Proxied::start(4, None);
    let monitor = proxied.monitor();
    proxied.watch();
    let log = proxied.log();
    for order in OUT_OF_RANGE {
        proxied.proxy.set_subpixel(order);
        proxied.announce(FakeRandrEvent::OutputChange).unwrap();
        assert_eq!(monitor.get_subpixel_layout(), GdkSubpixelLayout::Unknown);
    }
    assert_eq!(
        take(&log),
        vec![changed(GdkSubpixelLayout::Unknown, None)],
        "only the first out-of-range order changes the layout"
    );
    drop(proxied);
    let opened = Proxied::start(OUT_OF_RANGE[0], None);
    assert_eq!(
        opened.monitor().get_subpixel_layout(),
        GdkSubpixelLayout::Unknown,
        "an out-of-range order at startup is unknown too"
    );
}

//! Module: hex_toolkit.tests.verify_gdk.g07.edid
//! Purpose: Prove GdkMonitor's EDID manufacturer and its model against GTK 3.24.52 on a proxy
//! display whose output carries a synthetic EDID.
//! Created: 2026-11-29
//! Architecture: The FakeRandrProxy answers EDID property reads; announced changes reach HexTk
//! as RRNotify events through watch_output_changes, as they reach GDK. Expected values come from
//! V/probes/g07 (monitor_probe.c through xproxy.py): GDK reads the manufacturer letters on every
//! RandR refresh, ignores the EDID checksum and display name, and keeps the monitor name as model.

use crate::gdk_g07_support::{Proxied, take};
use crate::xproxy::{FakeEdid, FakeRandrEvent};
use hex_toolkit::gdk_desktop::{GdkMonitorProperty, GdkMonitorValue};

/// Xvfb's only RandR output and automatic monitor name.
const OUTPUT: &str = "screen";

fn changed(manufacturer: Option<&str>) -> String {
    format!(
        "changed Unknown {:?} {:?}",
        manufacturer.map(str::to_owned),
        Some(OUTPUT.to_owned())
    )
}

#[test]
fn an_output_edid_names_the_manufacturer_while_the_monitor_name_stays_the_model() {
    let proxied = Proxied::start(0, Some(&FakeEdid::new("ABC")));
    let monitor = proxied.monitor();
    assert!(proxied.proxy.edid_replies() > 0, "HexTk read the EDID");
    assert_eq!(monitor.get_manufacturer().as_deref(), Some("ABC"));
    assert!(matches!(
        monitor.property(GdkMonitorProperty::Manufacturer),
        GdkMonitorValue::Text(Some(ref letters)) if letters == "ABC"
    ));
    assert_eq!(monitor.get_model().as_deref(), Some(OUTPUT));
    let screen = proxied.session.display.get_default_screen();
    assert_eq!(screen.get_monitor_plug_name(0).as_deref(), Some(OUTPUT));

    proxied.proxy.set_edid(Some(&FakeEdid::new("ZZA")));
    proxied.session.refresh();
    assert_eq!(
        monitor.get_manufacturer().as_deref(),
        Some("ZZA"),
        "every refresh reads the EDID again"
    );
    assert!(monitor.is_valid());
}

#[test]
fn an_announced_edid_change_updates_the_manufacturer_in_place_and_only_once() {
    let proxied = Proxied::start(0, None);
    let monitor = proxied.monitor();
    assert_eq!(monitor.get_manufacturer(), None, "no EDID, no manufacturer");
    proxied.watch();
    let log = proxied.log();

    proxied.proxy.set_edid(Some(&FakeEdid::new("ABC")));
    proxied.announce(FakeRandrEvent::OutputProperty).unwrap();
    assert_eq!(
        take(&log),
        vec![changed(Some("ABC"))],
        "GDK notifies the manufacturer without monitors-changed or size-changed"
    );
    assert_eq!(monitor.get_manufacturer().as_deref(), Some("ABC"));
    let listed = proxied.monitor();
    assert_eq!(listed.native_output(), monitor.native_output());
    assert!(monitor.is_valid(), "the monitor keeps its identity");

    proxied.proxy.set_edid(Some(&FakeEdid::new("DEF")));
    proxied.announce(FakeRandrEvent::OutputChange).unwrap();
    assert_eq!(take(&log), vec![changed(Some("DEF"))]);

    proxied.proxy.set_edid(None);
    proxied.announce(FakeRandrEvent::ScreenChange).unwrap();
    assert_eq!(take(&log), vec![changed(None)], "a removed EDID clears it");
    assert_eq!(monitor.get_manufacturer(), None);

    proxied.announce(FakeRandrEvent::OutputProperty).unwrap();
    assert!(
        take(&log).is_empty(),
        "nothing changed: no value, no monitors-changed (GDK re-notifies only the same value)"
    );
}

#[test]
fn an_edid_display_name_never_replaces_the_monitor_name_as_model() {
    let proxied = Proxied::start(0, Some(&FakeEdid::new("ABC").named("FakePanel")));
    let monitor = proxied.monitor();
    assert_eq!(monitor.get_manufacturer().as_deref(), Some("ABC"));
    assert_eq!(monitor.get_model().as_deref(), Some(OUTPUT));
    proxied.watch();
    let log = proxied.log();
    proxied
        .proxy
        .set_edid(Some(&FakeEdid::new("GHI").named("Other")));
    proxied.announce(FakeRandrEvent::OutputProperty).unwrap();
    assert_eq!(
        take(&log),
        vec![changed(Some("GHI"))],
        "notify::model keeps the monitor name"
    );
    assert!(matches!(
        monitor.property(GdkMonitorProperty::Model),
        GdkMonitorValue::Text(Some(ref name)) if name == OUTPUT
    ));
}

#[test]
fn an_edid_with_a_bad_checksum_still_names_the_manufacturer() {
    let proxied = Proxied::start(0, Some(&FakeEdid::new("DEF").with_bad_checksum()));
    assert!(proxied.proxy.edid_replies() > 0, "HexTk read the EDID");
    assert_eq!(proxied.monitor().get_manufacturer().as_deref(), Some("DEF"));
}

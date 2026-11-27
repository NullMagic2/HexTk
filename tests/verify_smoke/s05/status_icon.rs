//! Module: hex_toolkit.tests.verify_smoke.s05.status_icon
//! Purpose: Smoke the deprecated StatusIcon: constructors, image sources, tooltips, visibility,
//! observed geometry and trivially emitted signals.
//! Created: 2026-11-16
//! Architecture: Icons stay in memory: no tray worker or XEmbed binding is attached, so no
//! session service or display is contacted; the file constructor reads a PNG written to the
//! cargo test scratch directory.

use crate::fixture::NameLog;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::gdk_desktop::GdkLaunchIcon;
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions};
use hex_toolkit::image::ImagePixels;
use hex_toolkit::png::{PngEncodeOptions, encode_png_rgba};
use hex_toolkit::status_icon::{
    StatusIcon, StatusIconError, StatusIconEvent, StatusIconEventKind, StatusIconGeometry,
    StatusIconStorage, StatusIconValue,
};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

const ICON_ID: &str = "smoke-s05-tray";
const ICON_NAME: &str = "smoke-icon";
const STOCK_ID: &str = "gtk-ok";
const ICON_SIDE: u32 = 4;
const TRAY_SIZE: i32 = 22;
const PIXEL: RgbaPixel = RgbaPixel {
    red: 0,
    green: u8::MAX,
    blue: 0,
    alpha: u8::MAX,
};

fn pixels() -> Arc<ImagePixels> {
    let dimensions = PixelDimensions::new(ICON_SIDE, ICON_SIDE).unwrap();
    Arc::new(ImagePixels::new(
        CpuSurface::new(dimensions, PIXEL).unwrap(),
        RgbProfile::Srgb,
    ))
}

fn png_file() -> PathBuf {
    let dimensions = PixelDimensions::new(ICON_SIDE, ICON_SIDE).unwrap();
    let samples = vec![PIXEL; (ICON_SIDE * ICON_SIDE) as usize];
    let bytes = encode_png_rgba(
        dimensions,
        &samples,
        RgbProfile::Srgb,
        PngEncodeOptions::default(),
    )
    .unwrap()
    .into_bytes();
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("smoke-s05-status");
    std::fs::create_dir_all(&directory).unwrap();
    let path = directory.join("tray.png");
    std::fs::write(&path, bytes).unwrap();
    path
}

fn notify_log(icon: &StatusIcon) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    icon.connect_notify(move |change| sink.push(change.name));
    log
}

#[test]
fn status_icon_constructors_and_sources() {
    let icon = StatusIcon::new(ICON_ID).unwrap();
    assert_eq!(icon.get_storage_type(), StatusIconStorage::Empty);
    assert!(icon.get_visible() && !icon.get_has_tooltip());
    assert!(icon.get_icon_name().is_none() && icon.get_pixbuf().is_none());
    assert!(icon.get_stock().is_none() && icon.get_gicon().is_none());
    assert_eq!(icon.get_title(), "");
    assert!(icon.get_tooltip_text().is_none() && icon.get_tooltip_markup().is_none());
    assert!(!icon.is_embedded(), "nothing embeds an unbound icon");
    assert_eq!(icon.get_size(), 0);
    assert_eq!(icon.get_orientation(), BoxOrientation::Horizontal);
    assert!(icon.get_geometry().is_none() && icon.get_x11_window_id().is_none());
    assert!(icon.get_screen().is_none());
    assert!(matches!(
        StatusIcon::new(""),
        Err(StatusIconError::InvalidText)
    ));

    let named = StatusIcon::new_from_icon_name(ICON_ID, ICON_NAME).unwrap();
    assert_eq!(named.get_storage_type(), StatusIconStorage::IconName);
    assert_eq!(named.get_icon_name().as_deref(), Some(ICON_NAME));
    let source = pixels();
    let raster = StatusIcon::new_from_pixbuf(ICON_ID, source.clone()).unwrap();
    assert_eq!(raster.get_storage_type(), StatusIconStorage::Pixbuf);
    assert!(
        raster
            .get_pixbuf()
            .is_some_and(|stored| Arc::ptr_eq(&stored, &source))
    );
    let themed = Rc::new(GdkLaunchIcon::Themed(vec![ICON_NAME.to_owned()]));
    let gicon = StatusIcon::new_from_gicon(ICON_ID, themed.clone()).unwrap();
    assert_eq!(gicon.get_storage_type(), StatusIconStorage::Gicon);
    assert!(
        gicon
            .get_gicon()
            .is_some_and(|stored| Rc::ptr_eq(&stored, &themed))
    );
    let stock = StatusIcon::new_from_stock(ICON_ID, STOCK_ID).unwrap();
    assert_eq!(stock.get_storage_type(), StatusIconStorage::Stock);
    assert_eq!(stock.get_stock().as_deref(), Some(STOCK_ID));
    let file = StatusIcon::new_from_file(ICON_ID, &png_file()).unwrap();
    assert_eq!(file.get_storage_type(), StatusIconStorage::Pixbuf);
    let loaded = file.get_pixbuf().expect("decoded pixbuf");
    assert_eq!(loaded.dimensions(), source.dimensions());

    let log = notify_log(&icon);
    icon.set_from_icon_name(ICON_NAME).unwrap();
    assert_eq!(icon.get_storage_type(), StatusIconStorage::IconName);
    assert!(log.count("icon-name") == 1 && log.count("storage-type") == 1);
    icon.set_from_stock(STOCK_ID).unwrap();
    assert!(
        icon.get_icon_name().is_none(),
        "a new source replaces the old one"
    );
    icon.set_from_pixbuf(Some(source.clone())).unwrap();
    icon.set_from_gicon(themed).unwrap();
    assert_eq!(icon.get_storage_type(), StatusIconStorage::Gicon);
    let missing = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("smoke-s05-missing.png");
    assert!(icon.set_from_file(&missing).is_err());
    assert_eq!(
        icon.get_storage_type(),
        StatusIconStorage::Empty,
        "a failed load installs no pixbuf, as gdk_pixbuf_new_from_file NULL does"
    );
    icon.set_from_pixbuf(None).unwrap();
    assert_eq!(icon.get_storage_type(), StatusIconStorage::Empty);
}

#[test]
fn status_icon_properties_tooltips_and_signals() {
    let icon = StatusIcon::new_from_icon_name(ICON_ID, ICON_NAME).unwrap();
    let log = notify_log(&icon);
    icon.set_title("Tray").unwrap();
    assert_eq!(icon.get_title(), "Tray");
    assert_eq!(log.count("title"), 1);
    icon.set_visible(false).unwrap();
    icon.set_visible(false).unwrap();
    assert!(!icon.get_visible());
    assert_eq!(log.count("visible"), 1, "visible notifies only on change");
    icon.set_has_tooltip(true).unwrap();
    icon.set_has_tooltip(true).unwrap();
    assert!(icon.get_has_tooltip());
    assert_eq!(log.count("has-tooltip"), 1);

    icon.set_tooltip_text(Some("a < b")).unwrap();
    assert_eq!(icon.get_tooltip_text().as_deref(), Some("a < b"));
    assert_eq!(icon.get_tooltip_markup().as_deref(), Some("a &lt; b"));
    assert!(icon.get_has_tooltip());
    icon.set_tooltip_markup(Some("<b>bold</b>")).unwrap();
    assert_eq!(icon.get_tooltip_text().as_deref(), Some("bold"));
    assert_eq!(icon.get_tooltip_markup().as_deref(), Some("<b>bold</b>"));
    icon.set_tooltip_text(None).unwrap();
    assert!(icon.get_tooltip_text().is_none() && !icon.get_has_tooltip());
    // GTK 3.24.52 (probe gtk-k02/status_icon_props) sets tooltips on its tray widget, so the
    // status icon notifies none of the tooltip properties.
    assert!(log.count("tooltip-text") == 0 && log.count("tooltip-markup") == 0);
    assert!(matches!(
        icon.property("storage-type"),
        Some(StatusIconValue::Storage(StatusIconStorage::IconName))
    ));
    assert!(matches!(
        icon.set_property("embedded", StatusIconValue::Bool(true)),
        Err(StatusIconError::WrongProperty)
    ));

    let events = Rc::new(RefCell::new(Vec::new()));
    let sink = events.clone();
    icon.connect_event(move |event| {
        sink.borrow_mut().push(event.kind());
        false
    });
    assert!(icon.emit(StatusIconEvent::Activate).unwrap());
    icon.observe_geometry(StatusIconGeometry {
        display_name: ":smoke".to_owned(),
        rectangle: GdkRectangle {
            x: 0,
            y: 0,
            width: TRAY_SIZE,
            height: TRAY_SIZE,
        },
        horizontal: false,
        size: TRAY_SIZE,
        x11_window: None,
    })
    .unwrap();
    assert_eq!(icon.get_size(), TRAY_SIZE);
    assert_eq!(icon.get_orientation(), BoxOrientation::Vertical);
    assert!(log.count("size") == 1 && log.count("orientation") == 1);
    assert_eq!(
        events.borrow().as_slice(),
        &[
            StatusIconEventKind::Activate,
            StatusIconEventKind::SizeChanged
        ]
    );
    assert!(
        icon.get_geometry()
            .is_some_and(|geometry| !geometry.horizontal)
    );
    let negative = StatusIconGeometry {
        display_name: ":smoke".to_owned(),
        rectangle: GdkRectangle {
            x: 0,
            y: 0,
            width: -1,
            height: 1,
        },
        horizontal: true,
        size: TRAY_SIZE,
        x11_window: None,
    };
    assert!(matches!(
        icon.observe_geometry(negative),
        Err(StatusIconError::InvalidValue)
    ));
}

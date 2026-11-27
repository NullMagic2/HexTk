//! Module: hex_toolkit.tests.verify_gdk.g05.texts
//! Purpose: Prove the GdkWindow text and value hints: title and icon name (UTF-8 and Latin-1
//! legacy forms), role, startup id, the _NET_WM_ICON list, opacity and shadow width, with what
//! xfwm4 makes of them.
//! Created: 2026-11-21
//! Architecture: Values are read back from the server with xprop. GTK facts from
//! V/probes/g05/text_probe.c (GTK 3.24.52): titles name the icon until an icon name is set and
//! again after it is unset; None deletes role, startup id and icon names; opacity truncates
//! (0.5 is 0x7fffffff), clamps, and 1 deletes the property; icons are width, height and ARGB
//! words; a zero shadow width still writes four zeros.

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_g05_support::*;
use hex_toolkit::GdkWindow;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::gdk_window::GdkWindowError;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::image::{ImagePixelChannels, ImagePixels};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use std::sync::Arc;

/// Raw bytes of an 8-bit property as xprop prints them with an explicit format.
fn bytes(fake: &FakeX, window: &GdkWindow, name: &str) -> Option<Vec<u8>> {
    let id = window.native_window().id().to_string();
    let output = fake.tool_ok("xprop", &["-id", &id, "-f", name, "8c", " = $0+", name]);
    if output.contains("not found") {
        return None;
    }
    Some(
        numbers(&output)
            .into_iter()
            .map(|byte| byte as u8)
            .collect(),
    )
}

fn property_type(fake: &FakeX, window: &GdkWindow, name: &str) -> String {
    let id = window.native_window().id().to_string();
    let output = fake.tool_ok("xprop", &["-id", &id, name]);
    output
        .split_once('(')
        .and_then(|(_, rest)| rest.split_once(')'))
        .map(|(kind, _)| kind.to_owned())
        .unwrap_or_default()
}

fn cardinals(fake: &FakeX, window: &GdkWindow, name: &str) -> Option<Vec<i64>> {
    let id = window.native_window().id().to_string();
    let output = fake.tool_ok("xprop", &["-id", &id, "-f", name, "32c", " = $0+", name]);
    (!output.contains("not found")).then(|| numbers(&output))
}

fn image(pixels: &[RgbaPixel], width: u32) -> Arc<ImagePixels> {
    let height = pixels.len() as u32 / width;
    let dimensions = PixelDimensions::new(width, height).unwrap();
    let mut surface = CpuSurface::new(dimensions, RgbaPixel::TRANSPARENT).unwrap();
    for (index, pixel) in pixels.iter().enumerate() {
        let index = index as u32;
        surface
            .set_pixel(index % width, index / width, *pixel)
            .unwrap();
    }
    Arc::new(
        ImagePixels::new_with_channels(surface, RgbProfile::Srgb, ImagePixelChannels::Rgba)
            .unwrap(),
    )
}

fn pixel(red: u8, green: u8, blue: u8, alpha: u8) -> RgbaPixel {
    RgbaPixel {
        red,
        green,
        blue,
        alpha,
    }
}

#[test]
fn titles_name_the_icon_until_an_icon_name_is_set() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let s = &session;
    let window = s.toplevel(0, 0, 40, 40);
    s.run(window.set_title("Café")).unwrap();
    assert_eq!(
        bytes(&fake, &window, "_NET_WM_NAME").unwrap(),
        "Café".as_bytes()
    );
    assert_eq!(bytes(&fake, &window, "WM_NAME").unwrap(), b"Caf\xe9");
    assert_eq!(property_type(&fake, &window, "_NET_WM_NAME"), "UTF8_STRING");
    assert_eq!(property_type(&fake, &window, "WM_NAME"), "STRING");
    assert_eq!(
        bytes(&fake, &window, "_NET_WM_ICON_NAME").unwrap(),
        "Café".as_bytes()
    );
    assert_eq!(bytes(&fake, &window, "WM_ICON_NAME").unwrap(), b"Caf\xe9");
    s.run(window.set_title("")).unwrap();
    assert_eq!(bytes(&fake, &window, "_NET_WM_NAME").unwrap(), b"");
    assert_eq!(bytes(&fake, &window, "WM_ICON_NAME").unwrap(), b"");
    s.run(window.set_icon_name(Some("Icône"))).unwrap();
    assert_eq!(
        bytes(&fake, &window, "_NET_WM_ICON_NAME").unwrap(),
        "Icône".as_bytes()
    );
    assert_eq!(bytes(&fake, &window, "WM_ICON_NAME").unwrap(), b"Ic\xf4ne");
    s.run(window.set_title("After")).unwrap();
    assert_eq!(bytes(&fake, &window, "WM_NAME").unwrap(), b"After");
    assert_eq!(
        bytes(&fake, &window, "_NET_WM_ICON_NAME").unwrap(),
        "Icône".as_bytes()
    );
    s.run(window.set_icon_name(None)).unwrap();
    assert_eq!(bytes(&fake, &window, "_NET_WM_ICON_NAME"), None);
    assert_eq!(bytes(&fake, &window, "WM_ICON_NAME"), None);
    s.run(window.set_title("Again")).unwrap();
    assert_eq!(
        bytes(&fake, &window, "_NET_WM_ICON_NAME").unwrap(),
        b"Again"
    );
    // Interior NUL is refused and leaves the previous values.
    assert!(s.run(window.set_title("a\0b")).is_err());
    assert!(s.run(window.set_icon_name(Some("a\0b"))).is_err());
    assert_eq!(bytes(&fake, &window, "_NET_WM_NAME").unwrap(), b"Again");
    assert_eq!(bytes(&fake, &window, "WM_ICON_NAME").unwrap(), b"Again");
    s.run(window.destroy()).unwrap();
    assert!(matches!(
        s.run(window.set_title("x")),
        Err(GdkWindowError::Destroyed)
    ));
    assert!(matches!(
        s.run(window.set_icon_name(Some("x"))),
        Err(GdkWindowError::Destroyed)
    ));
}

#[test]
fn the_window_manager_shows_the_title_it_reads() {
    let scene = WmScene::start("the_window_manager_shows_the_title");
    let s = &scene.session;
    let window = scene.managed(20, 30, 120, 90);
    let previous = bytes(&scene.fake, &window, "WM_NAME");
    s.run(window.set_title("Hex € window")).unwrap();
    // xfwm4 publishes the name it displays only when it differs; read the UTF-8 name back.
    assert_eq!(
        bytes(&scene.fake, &window, "_NET_WM_NAME").unwrap(),
        "Hex € window".as_bytes()
    );
    // GTK writes the locale's COMPOUND_TEXT (the euro sign as a UTF-8 segment); a locale that
    // cannot convert it leaves WM_NAME as it was (V/probes/gdk-fix-rest/ct_probe.c).
    if crate::gdk_fix_support::environment_locale_is_utf8() {
        assert_eq!(
            bytes(&scene.fake, &window, "WM_NAME").unwrap(),
            b"Hex \x1b%G\xe2\x82\xac\x1b%@ window"
        );
        assert_eq!(
            property_type(&scene.fake, &window, "WM_NAME"),
            "COMPOUND_TEXT"
        );
    } else {
        assert_eq!(bytes(&scene.fake, &window, "WM_NAME"), previous);
    }
    // A later title replaces both forms on the mapped window.
    s.run(window.set_title("Plain")).unwrap();
    assert_eq!(bytes(&scene.fake, &window, "WM_NAME").unwrap(), b"Plain");
    assert_eq!(
        bytes(&scene.fake, &window, "WM_ICON_NAME").unwrap(),
        b"Plain"
    );
}

#[test]
fn role_and_startup_id_are_set_and_deleted() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let s = &session;
    let window = s.toplevel(0, 0, 40, 40);
    s.run(window.set_role(Some("main-role"))).unwrap();
    assert_eq!(
        bytes(&fake, &window, "WM_WINDOW_ROLE").unwrap(),
        b"main-role"
    );
    assert_eq!(property_type(&fake, &window, "WM_WINDOW_ROLE"), "STRING");
    assert_eq!(
        s.run(window.native_role()).unwrap().as_deref(),
        Some("main-role")
    );
    s.run(window.set_role(Some(""))).unwrap();
    assert_eq!(bytes(&fake, &window, "WM_WINDOW_ROLE").unwrap(), b"");
    s.run(window.set_role(None)).unwrap();
    assert_eq!(bytes(&fake, &window, "WM_WINDOW_ROLE"), None);
    assert_eq!(s.run(window.native_role()).unwrap(), None);
    s.run(window.set_role(None)).unwrap();
    assert!(s.run(window.set_role(Some("bad\0role"))).is_err());
    assert_eq!(bytes(&fake, &window, "WM_WINDOW_ROLE"), None);
    s.run(window.set_startup_id(Some("id_1_TIME42"))).unwrap();
    assert_eq!(
        bytes(&fake, &window, "_NET_STARTUP_ID").unwrap(),
        b"id_1_TIME42"
    );
    assert_eq!(
        property_type(&fake, &window, "_NET_STARTUP_ID"),
        "UTF8_STRING"
    );
    s.run(window.set_startup_id(None)).unwrap();
    assert_eq!(bytes(&fake, &window, "_NET_STARTUP_ID"), None);
    s.run(window.destroy()).unwrap();
    assert!(matches!(
        s.run(window.set_role(Some("x"))),
        Err(GdkWindowError::Destroyed)
    ));
    assert!(matches!(
        s.run(window.set_startup_id(Some("x"))),
        Err(GdkWindowError::Destroyed)
    ));
}

#[test]
fn icon_lists_publish_argb_words_and_an_empty_list_deletes_them() {
    let scene = WmScene::start("icon_lists_publish_argb");
    let s = &scene.session;
    let window = s.toplevel(0, 0, 40, 40);
    let small = image(&[pixel(0x10, 0x20, 0x30, 0xff), pixel(0xff, 0, 0, 0x80)], 2);
    let large = image(&[pixel(0, 0, 0xff, 0xff); 9], 3);
    s.run(window.set_icon_list(&[small.clone(), large]))
        .unwrap();
    let words = cardinals(&scene.fake, &window, "_NET_WM_ICON").unwrap();
    let mut expected = vec![2, 1, 0xff10_2030, 0x80ff_0000, 3, 3];
    expected.extend([0xff00_00ff; 9]);
    assert_eq!(words, expected);
    // The window manager accepts the icons of a mapped window.
    s.run(window.show()).unwrap();
    assert!(wait_managed(s, &window, ICCCM_NORMAL));
    s.run(window.set_icon_list(&[small])).unwrap();
    assert_eq!(
        cardinals(&scene.fake, &window, "_NET_WM_ICON").unwrap(),
        [2, 1, 0xff10_2030, 0x80ff_0000]
    );
    s.run(window.set_icon_list(&[])).unwrap();
    assert_eq!(cardinals(&scene.fake, &window, "_NET_WM_ICON"), None);
    s.run(window.set_icon_list(&[])).unwrap();
    s.run(window.destroy()).unwrap();
    assert!(matches!(
        s.run(window.set_icon_list(&[])),
        Err(GdkWindowError::Destroyed)
    ));
}

#[test]
fn opacity_truncates_clamps_and_full_opacity_deletes_the_property() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let s = &session;
    let window = s.toplevel(0, 0, 40, 40);
    assert_eq!(s.run(window.opacity()).unwrap(), 1.0);
    for (value, expected) in [
        (0.5, Some(0x7fff_ffff)),
        (0.0, Some(0)),
        (1.0, None),
        (1.5, None),
        (-0.5, Some(0)),
        (0.25, Some(0x3fff_ffff)),
    ] {
        s.run(window.set_opacity(value)).unwrap();
        assert_eq!(
            cardinals(&fake, &window, "_NET_WM_WINDOW_OPACITY").map(|words| words[0]),
            expected,
            "opacity {value}"
        );
    }
    let read = s.run(window.opacity()).unwrap();
    assert!((read - 0.25).abs() < 1e-6, "{read}");
    for value in [f64::NAN, f64::INFINITY] {
        assert!(s.run(window.set_opacity(value)).is_err());
    }
    assert_eq!(
        cardinals(&fake, &window, "_NET_WM_WINDOW_OPACITY"),
        Some(vec![0x3fff_ffff])
    );
    s.run(window.destroy()).unwrap();
    assert!(matches!(
        s.run(window.set_opacity(0.5)),
        Err(GdkWindowError::Destroyed)
    ));
}

#[test]
fn shadow_width_publishes_gtk_frame_extents_and_xfwm4_keeps_its_frame() {
    let scene = WmScene::start("shadow_width_publishes");
    let s = &scene.session;
    let window = s.toplevel(10, 10, 100, 80);
    s.run(window.set_shadow_width(10, 12, 14, 16)).unwrap();
    assert_eq!(
        cardinals(&scene.fake, &window, "_GTK_FRAME_EXTENTS").unwrap(),
        [10, 12, 14, 16]
    );
    s.run(window.show()).unwrap();
    assert!(wait_managed(s, &window, ICCCM_NORMAL));
    assert_eq!(frame_extents(&scene, &window), FRAME.map(i64::from));
    s.run(window.set_shadow_width(0, 0, 0, 0)).unwrap();
    assert_eq!(
        cardinals(&scene.fake, &window, "_GTK_FRAME_EXTENTS").unwrap(),
        [0, 0, 0, 0],
        "GTK writes zeros rather than deleting"
    );
    // A client-side decorated window (no WM decorations) gets no frame.
    let csd = s.toplevel(10, 10, 100, 80);
    s.run(csd.set_decorations(0)).unwrap();
    s.run(csd.set_shadow_width(10, 12, 14, 16)).unwrap();
    s.run(csd.show()).unwrap();
    assert!(wait_managed(s, &csd, ICCCM_NORMAL));
    assert_eq!(frame_extents(&scene, &csd), [0, 0, 0, 0]);
    assert_eq!(
        cardinals(&scene.fake, &csd, "_GTK_FRAME_EXTENTS").unwrap(),
        [10, 12, 14, 16]
    );
    s.run(csd.destroy()).unwrap();
    assert!(matches!(
        s.run(csd.set_shadow_width(1, 1, 1, 1)),
        Err(GdkWindowError::Destroyed)
    ));
}

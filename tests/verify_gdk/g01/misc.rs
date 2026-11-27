//! Module: hex_toolkit.tests.verify_gdk.g01.misc
//! Purpose: Prove the display-bound GDK free functions: Pango contexts for the default display,
//! a display or a screen, text property conversion and offscreen window embedders and surfaces.
//! Created: 2026-11-21
//! Architecture: Each test opens a fake server session; conversions use the expected lists read
//! from GTK 3.24.52's gdk_text_property_to_utf8_list_for_display (V/probes/g01/text_probe.c).

use crate::fakes::{FakeSession, FakeX, FakeXOptions};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::gdk_desktop::{GdkPangoServices, GdkScreenTextError};
use hex_toolkit::gdk_offscreen::{GdkEmbedder, GdkOffscreenError, GdkOffscreenWindow};
use hex_toolkit::gdk_values::GdkAtomTable;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::selection_data::text_property_to_utf8_list_for_display;
use hex_toolkit::widget_layout::WidgetLayoutDirection;

const CONTEXT_FAMILY: &str = "serif";
const NEW_DPI: f64 = 120.0;
const OFFSCREEN_SIZE: (u32, u32) = (20, 10);

#[test]
fn pango_contexts_copy_the_screen_text_defaults_when_created() {
    let first = FakeX::plain();
    let second = FakeX::start(FakeXOptions::screen(320, 240, 24));
    second.load_resources("Xft.dpi: 144\n");
    let session = FakeSession::open(&first);
    let other = session.open_more(&second.name());
    let services = GdkPangoServices::new(&session.manager, None, None);
    let context = services.context_get().unwrap();
    let snapshot = context.snapshot().unwrap();
    assert_eq!(snapshot.resolution, 96.0, "the default screen's resolution");
    assert_eq!(snapshot.direction, WidgetLayoutDirection::LeftToRight);
    let family = snapshot.font.as_ref().and_then(|font| font.family.clone());
    assert_eq!(
        family.as_deref(),
        Some(CONTEXT_FAMILY),
        "Pango's serif 12 base font"
    );
    let screen = session.display.get_default_screen();
    assert_eq!(
        snapshot.screen_font_options.as_deref(),
        screen.get_font_options().as_deref(),
        "the screen's font options are copied"
    );

    screen.set_resolution(NEW_DPI).unwrap();
    assert_eq!(
        context.snapshot().unwrap().resolution,
        96.0,
        "a made context keeps its copy"
    );
    let fresh = services.context_get_for_screen(&screen).unwrap();
    assert_eq!(fresh.snapshot().unwrap().resolution, NEW_DPI);
    let theirs = services.context_get_for_display(&other).unwrap();
    assert_eq!(
        theirs.snapshot().unwrap().resolution,
        144.0,
        "each display's own default"
    );

    other.close();
    assert_eq!(
        services.context_get_for_display(&other).err(),
        Some(GdkScreenTextError::Display(
            hex_toolkit::gdk_desktop::GdkDesktopError::DisplayClosed
        ))
    );
    session.display.close();
    assert_eq!(
        services.context_get().err(),
        Some(GdkScreenTextError::MissingDefaultDisplay),
        "with every display closed there is no default to use"
    );
}

#[test]
fn text_properties_convert_to_utf8_lists_as_gdk() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.identity();
    let mut atoms = GdkAtomTable::new();
    let mut convert = |encoding: &str, format: i32, text: &[u8]| {
        let atom = atoms.intern(encoding, false).unwrap();
        text_property_to_utf8_list_for_display(&display, &atom, format, text)
    };
    let list = |items: &[&str]| {
        items
            .iter()
            .map(|item| (*item).to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(
        convert("STRING", 8, b"abc\0d\xe9"),
        list(&["abc", "d\u{e9}"]),
        "Latin-1 STRING"
    );
    assert_eq!(
        convert("STRING", 8, b"a\0"),
        list(&["a"]),
        "a final empty item is dropped"
    );
    assert!(convert("STRING", 8, b"").is_empty());
    assert_eq!(convert("UTF8_STRING", 8, b"x\0\0y"), list(&["x", "", "y"]));
    assert!(
        convert("UTF8_STRING", 8, b"ok\xff").is_empty(),
        "invalid UTF-8 fails whole"
    );
    assert_eq!(
        convert("COMPOUND_TEXT", 8, b"a\0"),
        list(&["a", ""]),
        "COMPOUND_TEXT keeps it"
    );
    assert_eq!(convert("COMPOUND_TEXT", 8, b"a\0b"), list(&["a", "b"]));
    assert!(
        convert("TEXT", 8, b"plain").is_empty(),
        "TEXT is not a convertible encoding"
    );
    assert_eq!(convert("STRING", 16, b"ab"), list(&["ab"]));
    assert!(convert("INTEGER", 32, b"abcd").is_empty());

    session.display.close();
    let atom = atoms.intern("UTF8_STRING", false).unwrap();
    assert!(
        text_property_to_utf8_list_for_display(&display, &atom, 8, b"x").is_empty(),
        "a closed display converts nothing"
    );
}

fn offscreen(display: &hex_toolkit::gdk_desktop::GdkDisplay) -> GdkOffscreenWindow {
    let size = PixelDimensions::new(OFFSCREEN_SIZE.0, OFFSCREEN_SIZE.1).unwrap();
    GdkOffscreenWindow::new_at_root(display, size, ScaleFactor::default(), RgbProfile::Srgb)
        .unwrap()
}

fn embedder_id(embedder: Option<GdkEmbedder>) -> Option<String> {
    embedder.map(|embedder| match embedder {
        GdkEmbedder::Native(window) => format!("native {}", window.native_window().id()),
        GdkEmbedder::Offscreen(window) => format!("offscreen {:?}", window.dimensions()),
    })
}

#[test]
fn offscreen_embedders_link_windows_of_one_display_without_cycles() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.identity();
    let window = offscreen(&display);
    assert!(
        window.get_embedder().is_none(),
        "a new offscreen window has no embedder"
    );
    let host = session.toplevel(0, 0, 50, 50);
    window
        .set_embedder(Some(GdkEmbedder::Native(host.clone())))
        .unwrap();
    assert_eq!(
        embedder_id(window.get_embedder()),
        Some(format!("native {}", host.native_window().id()))
    );
    let outer = offscreen(&display);
    window
        .set_embedder(Some(GdkEmbedder::Offscreen(outer.clone())))
        .unwrap();
    assert!(
        matches!(window.get_embedder(), Some(GdkEmbedder::Offscreen(found)) if found.same_window(&outer))
    );
    assert!(
        matches!(
            outer.set_embedder(Some(GdkEmbedder::Offscreen(window.clone()))),
            Err(GdkOffscreenError::Cycle)
        ),
        "embedding a window in its own embeddee is refused"
    );
    assert!(matches!(
        window.set_embedder(Some(GdkEmbedder::Offscreen(window.clone()))),
        Err(GdkOffscreenError::Cycle)
    ));
    let child =
        GdkOffscreenWindow::new_child(&window, [1.0, 1.0], PixelDimensions::new(2, 2).unwrap())
            .unwrap();
    assert!(matches!(
        child.set_embedder(Some(GdkEmbedder::Native(host.clone()))),
        Err(GdkOffscreenError::InvalidChild)
    ));
    let other = FakeSession::open(&fake);
    let foreign = other.toplevel(0, 0, 5, 5);
    assert!(matches!(
        window.set_embedder(Some(GdkEmbedder::Native(foreign))),
        Err(GdkOffscreenError::WrongDisplay)
    ));
    window.set_embedder(None).unwrap();
    assert!(window.get_embedder().is_none());

    window.destroy();
    assert!(matches!(
        window.set_embedder(Some(GdkEmbedder::Native(host))),
        Err(GdkOffscreenError::Destroyed)
    ));
}

#[test]
fn an_offscreen_surface_is_created_once_at_the_window_size() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.identity();
    let window = offscreen(&display);
    let surface = window.get_surface().unwrap();
    assert_eq!(
        surface.dimensions(),
        PixelDimensions::new(OFFSCREEN_SIZE.0, OFFSCREEN_SIZE.1).unwrap()
    );
    assert_eq!(surface.profile(), RgbProfile::Srgb);
    let again = window.get_surface().unwrap();
    assert_eq!(
        again.dimensions(),
        surface.dimensions(),
        "the kept surface is returned again"
    );
    window.destroy();
    assert!(matches!(
        window.get_surface(),
        Err(GdkOffscreenError::Destroyed)
    ));
    session.display.close();
    let size = PixelDimensions::new(1, 1).unwrap();
    assert!(matches!(
        GdkOffscreenWindow::new_at_root(&display, size, ScaleFactor::default(), RgbProfile::Srgb),
        Err(GdkOffscreenError::DisplayClosed)
    ));
}

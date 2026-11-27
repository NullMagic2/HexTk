//! Module: hex_toolkit.tests.verify_gdk.g01.visuals
//! Purpose: Prove GdkVisual, the best-visual queries and the visual free functions on fake
//! servers of several depths and colour classes.
//! Created: 2026-11-21
//! Architecture: Each test starts a private Xvfb through the fake kit and opens it with its own
//! display manager. Expected lists, orders and masks were read from GTK 3.24.52 on the same Xvfb
//! configurations (probe V/probes/g01/display_probe.c), not from memory.

use crate::fakes::{FakeColorClass, FakeSession, FakeX, FakeXOptions};
use hex_toolkit::gdk_desktop::{
    GdkByteOrder, GdkDesktopError, GdkNativeDesktopError, GdkPixelDetails, GdkScreen, GdkVisual,
    GdkVisualType, GdkVisuals,
};
use hex_toolkit::x11::X11Visual;

use GdkVisualType::{DirectColor, Grayscale, PseudoColor, StaticColor, StaticGray, TrueColor};

/// Xvfb's 24-bit screen: 16 ARGB visuals, then 128 DirectColor and 128 TrueColor depth-24 ones.
const DEPTH24_RUNS: [(usize, i32, GdkVisualType); 3] = [
    (16, 32, TrueColor),
    (128, 24, DirectColor),
    (128, 24, TrueColor),
];
const DEPTH16_RUNS: [(usize, i32, GdkVisualType); 3] = [
    (16, 32, TrueColor),
    (64, 16, DirectColor),
    (64, 16, TrueColor),
];
const DEPTH15_RUNS: [(usize, i32, GdkVisualType); 3] = [
    (16, 32, TrueColor),
    (32, 15, DirectColor),
    (32, 15, TrueColor),
];
/// GTK ranks a depth-8 PseudoColor visual first, then the other depth-8 classes by type.
const DEPTH8_CLASSES: [GdkVisualType; 6] = [
    PseudoColor,
    DirectColor,
    TrueColor,
    StaticColor,
    Grayscale,
    StaticGray,
];
const ALL_TYPES_GTK_ORDER: [GdkVisualType; 6] = [
    DirectColor,
    TrueColor,
    PseudoColor,
    StaticColor,
    Grayscale,
    StaticGray,
];
const ARGB_DEPTH: i32 = 32;
const COLOR_BITS: i32 = 8;
const NO_MASK: GdkPixelDetails = GdkPixelDetails {
    mask: 0,
    shift: 0,
    precision: 0,
};

fn details(mask: u32, shift: u32, precision: u32) -> GdkPixelDetails {
    GdkPixelDetails {
        mask,
        shift,
        precision,
    }
}

/// Run-length summary of a visual list as (count, depth, type).
fn runs(visuals: &[GdkVisual]) -> Vec<(usize, i32, GdkVisualType)> {
    let mut runs: Vec<(usize, i32, GdkVisualType)> = Vec::new();
    for visual in visuals {
        let key = (visual.get_depth(), visual.get_visual_type());
        match runs.last_mut() {
            Some(last) if (last.1, last.2) == key => last.0 += 1,
            _ => runs.push((1, key.0, key.1)),
        }
    }
    runs
}

fn depth_and_type(visual: Option<GdkVisual>) -> Option<(i32, GdkVisualType)> {
    visual.map(|visual| (visual.get_depth(), visual.get_visual_type()))
}

fn session_for(options: FakeXOptions) -> (FakeX, FakeSession) {
    let fake = FakeX::start(options);
    let session = FakeSession::open(&fake);
    (fake, session)
}

#[test]
fn a_24_bit_screen_lists_argb_first_and_answers_best_queries_as_gtk() {
    let (_fake, session) = session_for(FakeXOptions::screen(640, 480, 24));
    let screen = session.display.get_default_screen();
    let visuals = screen.visuals();
    assert_eq!(runs(screen.list_visuals()), DEPTH24_RUNS);
    assert!(
        screen
            .list_visuals()
            .iter()
            .all(|visual| visual.get_screen() == screen.identity()),
        "every visual belongs to its screen"
    );

    let system = screen.get_system_visual();
    assert_eq!(
        (system.get_depth(), system.get_visual_type()),
        (24, TrueColor)
    );
    assert_eq!(system.get_bits_per_rgb(), COLOR_BITS);
    assert_eq!(system.get_colormap_size(), 256);
    assert_eq!(system.get_byte_order(), GdkByteOrder::LeastSignificantFirst);
    assert_eq!(system.get_red_pixel_details(), details(0x00ff_0000, 16, 8));
    assert_eq!(system.get_green_pixel_details(), details(0x0000_ff00, 8, 8));
    assert_eq!(system.get_blue_pixel_details(), details(0x0000_00ff, 0, 8));
    assert_eq!(visuals.get_system().native_id(), system.native_id());

    let best = visuals.get_best().unwrap();
    assert_eq!(
        (best.get_depth(), best.get_visual_type()),
        (ARGB_DEPTH, TrueColor)
    );
    assert_eq!(visuals.get_best_depth().unwrap(), ARGB_DEPTH);
    assert_eq!(visuals.get_best_type().unwrap(), DirectColor);
    assert_eq!(
        depth_and_type(visuals.get_best_with_depth(24).unwrap()),
        Some((24, DirectColor)),
        "the first depth-24 visual in GTK order is DirectColor"
    );
    assert_eq!(
        depth_and_type(visuals.get_best_with_depth(ARGB_DEPTH).unwrap()),
        Some((ARGB_DEPTH, TrueColor))
    );
    for absent in [1, 4, 8, 15, 16, 30] {
        assert!(visuals.get_best_with_depth(absent).unwrap().is_none());
    }
    assert_eq!(
        depth_and_type(visuals.get_best_with_type(TrueColor).unwrap()),
        Some((ARGB_DEPTH, TrueColor))
    );
    assert_eq!(
        depth_and_type(visuals.get_best_with_type(DirectColor).unwrap()),
        Some((24, DirectColor))
    );
    for absent in [StaticGray, Grayscale, StaticColor, PseudoColor] {
        assert!(visuals.get_best_with_type(absent).unwrap().is_none());
    }
    assert_eq!(
        depth_and_type(visuals.get_best_with_both(24, TrueColor).unwrap()),
        Some((24, TrueColor))
    );
    assert!(
        visuals
            .get_best_with_both(8, PseudoColor)
            .unwrap()
            .is_none()
    );
    assert!(
        visuals
            .get_best_with_both(24, StaticGray)
            .unwrap()
            .is_none()
    );

    let rgba = screen
        .get_rgba_visual()
        .expect("Xvfb offers an ARGB visual");
    assert_eq!(rgba.get_depth(), ARGB_DEPTH);
    assert_eq!(rgba.get_red_pixel_details(), details(0x00ff_0000, 16, 8));
    assert_eq!(rgba.get_blue_pixel_details(), details(0x0000_00ff, 0, 8));
}

#[test]
fn the_visual_free_functions_follow_the_default_screen_in_gtk_order() {
    let (_fake, session) = session_for(FakeXOptions::screen(640, 480, 24));
    let manager = &session.manager;
    let listed = manager.list_visuals().unwrap();
    assert_eq!(runs(&listed), DEPTH24_RUNS);
    let screen = session.display.get_default_screen();
    assert!(
        listed
            .iter()
            .zip(screen.list_visuals())
            .all(|(a, b)| a.native_id() == b.native_id()),
        "gdk_list_visuals lists the default screen's visuals in order"
    );
    assert_eq!(
        manager.query_depths().unwrap(),
        vec![32, 24],
        "GTK lists available depths in its preference order"
    );
    assert_eq!(
        manager.query_visual_types().unwrap(),
        vec![DirectColor, TrueColor],
        "GTK lists available types in its preference order"
    );
}

#[test]
fn a_16_bit_screen_reports_565_masks_and_its_own_depth_order() {
    let (_fake, session) = session_for(FakeXOptions::screen(320, 240, 16));
    let screen = session.display.get_default_screen();
    assert_eq!(runs(screen.list_visuals()), DEPTH16_RUNS);
    let system = screen.get_system_visual();
    assert_eq!(
        (system.get_depth(), system.get_visual_type()),
        (16, TrueColor)
    );
    assert_eq!(system.get_colormap_size(), 64);
    assert_eq!(system.get_bits_per_rgb(), COLOR_BITS);
    assert_eq!(system.get_red_pixel_details(), details(0xf800, 11, 5));
    assert_eq!(system.get_green_pixel_details(), details(0x07e0, 5, 6));
    assert_eq!(system.get_blue_pixel_details(), details(0x001f, 0, 5));
    let visuals = screen.visuals();
    assert_eq!(visuals.get_best_depth().unwrap(), ARGB_DEPTH);
    assert_eq!(
        depth_and_type(visuals.get_best_with_depth(16).unwrap()),
        Some((16, DirectColor))
    );
    assert!(visuals.get_best_with_depth(24).unwrap().is_none());
    assert_eq!(session.manager.query_depths().unwrap(), vec![32, 16]);
    assert_eq!(screen.get_rgba_visual().map(|v| v.get_depth()), Some(32));
}

#[test]
fn a_15_bit_screen_reports_555_masks() {
    let (_fake, session) = session_for(FakeXOptions::screen(320, 240, 15));
    let screen = session.display.get_default_screen();
    assert_eq!(runs(screen.list_visuals()), DEPTH15_RUNS);
    let system = screen.get_system_visual();
    assert_eq!(system.get_depth(), 15);
    assert_eq!(system.get_colormap_size(), 32);
    assert_eq!(system.get_red_pixel_details(), details(0x7c00, 10, 5));
    assert_eq!(system.get_green_pixel_details(), details(0x03e0, 5, 5));
    assert_eq!(system.get_blue_pixel_details(), details(0x001f, 0, 5));
    assert_eq!(session.manager.query_depths().unwrap(), vec![32, 15]);
}

#[test]
fn an_8_bit_pseudocolor_screen_has_no_argb_visual_and_no_masks() {
    let (_fake, session) = session_for(FakeXOptions::screen(320, 240, 8));
    let screen = session.display.get_default_screen();
    let listed: Vec<_> = screen
        .list_visuals()
        .iter()
        .map(|visual| (visual.get_depth(), visual.get_visual_type()))
        .collect();
    let expected: Vec<_> = DEPTH8_CLASSES.iter().map(|kind| (8, *kind)).collect();
    assert_eq!(listed, expected, "PseudoColor leads the depth-8 visuals");
    let system = screen.get_system_visual();
    assert_eq!(
        (system.get_depth(), system.get_visual_type()),
        (8, PseudoColor)
    );
    assert_eq!(system.get_colormap_size(), 256);
    assert_eq!(system.get_bits_per_rgb(), COLOR_BITS);
    for indexed in [
        system.get_red_pixel_details(),
        system.get_green_pixel_details(),
    ] {
        assert_eq!(indexed, NO_MASK, "indexed visuals have no RGB fields");
    }
    assert_eq!(system.get_blue_pixel_details(), NO_MASK);
    assert!(
        screen.get_rgba_visual().is_none(),
        "no 32-bit visual exists"
    );

    let visuals = screen.visuals();
    let best = visuals.get_best().unwrap();
    assert_eq!((best.get_depth(), best.get_visual_type()), (8, PseudoColor));
    assert_eq!(visuals.get_best_depth().unwrap(), 8);
    assert_eq!(visuals.get_best_type().unwrap(), DirectColor);
    assert!(visuals.get_best_with_depth(ARGB_DEPTH).unwrap().is_none());
    for kind in ALL_TYPES_GTK_ORDER {
        assert_eq!(
            depth_and_type(visuals.get_best_with_type(kind).unwrap()),
            Some((8, kind))
        );
    }
    assert_eq!(session.manager.query_depths().unwrap(), vec![8]);
    assert_eq!(
        session.manager.query_visual_types().unwrap(),
        ALL_TYPES_GTK_ORDER.to_vec()
    );
}

#[test]
fn an_8_bit_truecolor_screen_reports_332_masks_and_keeps_pseudocolor_first() {
    let options = FakeXOptions::screen(320, 240, 8).color_class(FakeColorClass::TrueColor);
    let (_fake, session) = session_for(options);
    let screen = session.display.get_default_screen();
    let system = screen.get_system_visual();
    assert_eq!(
        (system.get_depth(), system.get_visual_type()),
        (8, TrueColor)
    );
    assert_eq!(system.get_colormap_size(), 8);
    assert_eq!(system.get_red_pixel_details(), details(0x07, 0, 3));
    assert_eq!(system.get_green_pixel_details(), details(0x38, 3, 3));
    assert_eq!(system.get_blue_pixel_details(), details(0xc0, 6, 2));
    let listed = runs(screen.list_visuals());
    assert_eq!(listed[0], (16, ARGB_DEPTH, TrueColor));
    let depth8: Vec<_> = listed[1..]
        .iter()
        .map(|run| (run.0, run.1, run.2))
        .collect();
    let expected: Vec<_> = DEPTH8_CLASSES.iter().map(|kind| (1, 8, *kind)).collect();
    assert_eq!(depth8, expected);
    let visuals = screen.visuals();
    assert_eq!(
        depth_and_type(visuals.get_best_with_type(TrueColor).unwrap()),
        Some((ARGB_DEPTH, TrueColor))
    );
    assert_eq!(
        depth_and_type(visuals.get_best_with_both(8, TrueColor).unwrap()),
        Some((8, TrueColor))
    );
    assert_eq!(session.manager.query_depths().unwrap(), vec![32, 8]);
}

#[test]
fn a_static_gray_default_visual_is_the_system_visual() {
    let options = FakeXOptions::screen(320, 240, 8).color_class(FakeColorClass::StaticGray);
    let (_fake, session) = session_for(options);
    let screen = session.display.get_default_screen();
    let system = screen.get_system_visual();
    assert_eq!(
        (system.get_depth(), system.get_visual_type()),
        (8, StaticGray)
    );
    assert_eq!(system.get_colormap_size(), 256);
    assert_eq!(system.get_red_pixel_details(), NO_MASK);
    assert_eq!(
        depth_and_type(screen.visuals().get_best_with_depth(8).unwrap()),
        Some((8, PseudoColor)),
        "the default class does not change GTK's depth-8 ranking"
    );
}

#[test]
fn visuals_outlive_their_display_and_free_functions_refuse_without_a_default_display() {
    let (_fake, session) = session_for(FakeXOptions::screen(320, 240, 24));
    let screen = session.display.get_default_screen();
    let system = screen.get_system_visual();
    let visuals = screen.visuals();
    session.display.close();
    assert_eq!(system.get_depth(), 24, "a held visual keeps its facts");
    assert_eq!(system.get_screen(), screen.identity());
    assert_eq!(visuals.get_best_depth().unwrap(), ARGB_DEPTH);
    assert_eq!(system.get_bits_per_rgb(), COLOR_BITS);
    assert_eq!(system.get_colormap_size(), 256);
    assert_eq!(system.get_byte_order(), GdkByteOrder::LeastSignificantFirst);
    assert_eq!(system.get_visual_type(), TrueColor);
    assert_eq!(system.get_red_pixel_details(), details(0x00ff_0000, 16, 8));
    assert_eq!(system.get_green_pixel_details(), details(0x0000_ff00, 8, 8));
    assert_eq!(system.get_blue_pixel_details(), details(0x0000_00ff, 0, 8));
    assert_eq!(visuals.get_system().native_id(), system.native_id());
    assert_eq!(visuals.get_best().unwrap().get_depth(), ARGB_DEPTH);
    assert_eq!(visuals.get_best_type().unwrap(), DirectColor);
    assert!(visuals.get_best_with_depth(24).unwrap().is_some());
    assert!(visuals.get_best_with_type(TrueColor).unwrap().is_some());
    assert!(visuals.get_best_with_both(24, TrueColor).unwrap().is_some());
    assert_eq!(
        runs(screen.list_visuals()),
        DEPTH24_RUNS,
        "the screen keeps its visuals"
    );
    assert_eq!(
        screen.get_rgba_visual().map(|v| v.get_depth()),
        Some(ARGB_DEPTH)
    );
    assert!(matches!(
        session.manager.list_visuals(),
        Err(GdkNativeDesktopError::Stale)
    ));
    assert!(session.manager.query_depths().is_err());
    assert!(session.manager.query_visual_types().is_err());
    let rebuilt = GdkVisual::from_x11(
        &screen.identity(),
        x11_true_color(1),
        GdkByteOrder::LeastSignificantFirst,
    );
    assert_eq!(
        rebuilt.unwrap_err(),
        GdkDesktopError::DisplayClosed,
        "no new visual joins a closed display"
    );
}

fn x11_true_color(id: u32) -> X11Visual {
    X11Visual {
        id,
        class: TrueColor as u8,
        depth: 24,
        bits_per_rgb: 8,
        colormap_entries: 256,
        red_mask: 0x00ff_0000,
        green_mask: 0x0000_ff00,
        blue_mask: 0x0000_00ff,
    }
}

#[test]
fn malformed_visual_descriptions_and_lists_are_refused() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let screen: GdkScreen = session.display.get_default_screen().identity();
    let order = GdkByteOrder::LeastSignificantFirst;
    let refuse = |visual: X11Visual| GdkVisual::from_x11(&screen, visual, order).unwrap_err();
    let good = x11_true_color(7);
    assert_eq!(
        refuse(X11Visual { class: 6, ..good }),
        GdkDesktopError::InvalidVisual
    );
    assert_eq!(
        refuse(X11Visual { id: 0, ..good }),
        GdkDesktopError::InvalidVisual
    );
    assert_eq!(
        refuse(X11Visual { depth: 0, ..good }),
        GdkDesktopError::InvalidVisual
    );
    assert_eq!(
        refuse(X11Visual { depth: 33, ..good }),
        GdkDesktopError::InvalidVisual
    );
    assert_eq!(
        refuse(X11Visual {
            colormap_entries: 0,
            ..good
        }),
        GdkDesktopError::InvalidVisual
    );
    assert_eq!(
        refuse(X11Visual {
            red_mask: 0x00ff_ff00,
            ..good
        }),
        GdkDesktopError::InvalidVisual,
        "overlapping fields"
    );
    assert_eq!(
        refuse(X11Visual {
            green_mask: 0x0000_f0f0,
            ..good
        }),
        GdkDesktopError::InvalidVisual,
        "a field is one contiguous run"
    );
    assert_eq!(
        refuse(X11Visual {
            class: PseudoColor as u8,
            ..good
        }),
        GdkDesktopError::InvalidVisual,
        "indexed visuals carry no masks"
    );
    let visual = GdkVisual::from_x11(&screen, good, order).unwrap();
    assert_eq!(visual.get_byte_order(), order);

    assert_eq!(
        GdkVisuals::new(&screen, Vec::new(), 7, true).err(),
        Some(GdkDesktopError::InvalidVisual),
        "an empty inventory has no system visual"
    );
    assert_eq!(
        GdkVisuals::new(&screen, vec![visual.clone()], 8, true).err(),
        Some(GdkDesktopError::InvalidVisual),
        "the system visual must be listed"
    );
    assert_eq!(
        GdkVisuals::new(&screen, vec![visual.clone(), visual.clone()], 7, true).err(),
        Some(GdkDesktopError::InvalidVisual),
        "visual ids are unique"
    );
    let partial = GdkVisuals::new(&screen, vec![visual], 7, false).unwrap();
    assert_eq!(partial.get_system().native_id(), 7);
    assert_eq!(
        partial.get_best().err(),
        Some(GdkDesktopError::IncompleteVisuals)
    );
    assert_eq!(
        partial.get_best_depth().err(),
        Some(GdkDesktopError::IncompleteVisuals)
    );
    assert_eq!(
        partial.get_best_type().err(),
        Some(GdkDesktopError::IncompleteVisuals)
    );
    assert!(partial.get_best_with_depth(24).is_err());
    assert!(partial.get_best_with_type(TrueColor).is_err());
    assert!(partial.get_best_with_both(24, TrueColor).is_err());
    let other = FakeSession::open(&fake);
    let foreign = other.display.get_default_screen().get_system_visual();
    assert_eq!(
        GdkVisuals::new(&screen, vec![foreign.clone()], foreign.native_id(), true).err(),
        Some(GdkDesktopError::DisplayMismatch),
        "a visual of another display does not join this screen"
    );
}

#[test]
fn every_depth_8_colour_class_becomes_the_system_visual() {
    // (class, system type, colormap size, an ARGB visual offered) as GTK reports on Xvfb.
    let cases = [
        (FakeColorClass::StaticGray, StaticGray, 256, true),
        (FakeColorClass::GrayScale, Grayscale, 256, true),
        (FakeColorClass::StaticColor, StaticColor, 256, false),
        (FakeColorClass::PseudoColor, PseudoColor, 256, false),
        (FakeColorClass::TrueColor, TrueColor, 8, true),
        (FakeColorClass::DirectColor, DirectColor, 8, true),
    ];
    for (class, kind, colormap, argb) in cases {
        let (_fake, session) = session_for(FakeXOptions::screen(160, 120, 8).color_class(class));
        let screen = session.display.get_default_screen();
        let system = screen.get_system_visual();
        assert_eq!(
            (system.get_depth(), system.get_visual_type()),
            (8, kind),
            "{class:?}"
        );
        assert_eq!(system.get_colormap_size(), colormap, "{class:?}");
        assert_eq!(screen.get_rgba_visual().is_some(), argb, "{class:?}");
        let masked = matches!(kind, TrueColor | DirectColor);
        assert_eq!(
            system.get_red_pixel_details() != NO_MASK,
            masked,
            "{class:?}"
        );
        assert_eq!(
            depth_and_type(screen.visuals().get_best_with_depth(8).unwrap()),
            Some((8, PseudoColor)),
            "{class:?}: GTK ranks PseudoColor first among depth-8 visuals"
        );
    }
}

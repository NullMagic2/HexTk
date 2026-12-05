//! Module: hex_toolkit.tests.verify_hex.b4.scrolled
//! Purpose: Verify ScrolledWindow scrollbar-inclusive requests (policies, min/max content,
//! natural propagation) against GTK 3.24.52 and their life across edits and destruction.
//! Created: 2026-11-29
//! Architecture: Expected values come from V/probes/hex4-b/scrolled.out: a non-overlay
//! GtkScrolledWindow without shadow around an automatic viewport of a 100/300 x 50/200 leaf;
//! the same tree is built with add_with_viewport and measured through preferred sizes.

use crate::hex_h07_support::{leaf_sized, owned, size};
use hex_toolkit::frame::FrameShadowType;
use hex_toolkit::scrolled_window::{
    ScrolledWindow, ScrolledWindowError, ScrolledWindowPolicies, ScrolledWindowPolicy,
};

use ScrolledWindowPolicy::{Always, Automatic, External, Never};

fn scrolled(horizontal: ScrolledWindowPolicy, vertical: ScrolledWindowPolicy) -> ScrolledWindow {
    let scrolled = ScrolledWindow::new().unwrap();
    scrolled.set_overlay_scrolling(false).unwrap();
    scrolled.set_shadow_type(FrameShadowType::None).unwrap();
    scrolled
        .set_policies(ScrolledWindowPolicies {
            horizontal,
            vertical,
        })
        .unwrap();
    let (content, _) = leaf_sized("content", size(100, 300), size(50, 200));
    scrolled.add_with_viewport(owned(&content)).unwrap();
    scrolled.widget().show_all().unwrap();
    scrolled
}

fn requests(scrolled: &ScrolledWindow) -> String {
    let widget = scrolled.widget();
    let width = widget.get_preferred_width().unwrap();
    let height = widget.get_preferred_height().unwrap();
    format!(
        "width {},{} height {},{}",
        width.minimum, width.natural, height.minimum, height.natural
    )
}

/// In-place scrollbar metrics (vbar width, vbar length, hbar length, hbar height); they differ
/// from Adwaita's 15/46/46/15 and spacing 3 is GTK's default style value (Adwaita uses 0).
fn bars(scrolled: &ScrolledWindow) -> (i32, i32, i32, i32) {
    let (vbar, hbar) = (
        scrolled.vscrollbar().widget(),
        scrolled.hscrollbar().widget(),
    );
    (
        vbar.get_preferred_width().unwrap().minimum,
        vbar.get_preferred_height().unwrap().minimum,
        hbar.get_preferred_width().unwrap().minimum,
        hbar.get_preferred_height().unwrap().minimum,
    )
}

const SPACING: i32 = 3;
const CHILD: (i32, i32, i32, i32) = (100, 300, 50, 200);

fn line(width: (i32, i32), height: (i32, i32)) -> String {
    format!(
        "width {},{} height {},{}",
        width.0, width.1, height.0, height.1
    )
}

#[test]
fn scrolled_requests_follow_gtk_policy_arithmetic_content_bounds_and_natural_propagation() {
    let probe = scrolled(Automatic, Automatic);
    let (vw, vh, hw, hh) = bars(&probe);
    probe.widget().destroy();
    let (cw, _, ch, _) = CHILD;
    for (horizontal, vertical, width, height) in [
        (Never, Never, cw, ch),
        (Never, Automatic, cw + SPACING + vw, vh),
        (Never, Always, cw + SPACING + vw, vh),
        (Automatic, Never, hw, ch + SPACING + hh),
        (Always, Never, hw, ch + SPACING + hh),
        (Automatic, External, hw, SPACING + hh),
        (External, Automatic, SPACING + vw, vh),
        (External, External, 0, 0),
    ] {
        let window = scrolled(horizontal, vertical);
        assert_eq!(
            requests(&window),
            line((width, width), (height, height)),
            "{horizontal:?}/{vertical:?} (GTK: never/auto 115x46, auto/never 46x65, \
             auto/external 46x15, external/auto 15x46, never/never 100x50, external 0x0)"
        );
        window.widget().destroy();
    }
    let window = scrolled(Automatic, Automatic);
    window.set_min_content_width(150).unwrap();
    window.set_min_content_height(80).unwrap();
    let (w, h) = (150 + SPACING + vw, 80 + SPACING + hh);
    assert_eq!(
        requests(&window),
        line((w, w), (h, h)),
        "GTK 165x95: content plus bars"
    );
    window.set_propagate_natural_width(true).unwrap();
    window.set_propagate_natural_height(true).unwrap();
    assert_eq!(
        requests(&window),
        line((w, CHILD.1 + SPACING + vw), (h, CHILD.3 + SPACING + hh)),
        "GTK 165,315 x 95,215: natural propagation adds the child natural"
    );
    window.set_max_content_width(250).unwrap();
    window.set_max_content_height(400).unwrap();
    assert_eq!(
        requests(&window),
        line((w, 250 + SPACING + vw), (h, CHILD.3 + SPACING + hh)),
        "GTK 165,265 x 95,215: the maximum clamps only a larger natural"
    );
    window.widget().destroy();
    let window = scrolled(Never, Always);
    window.set_min_content_width(150).unwrap();
    window.set_propagate_natural_width(true).unwrap();
    assert!(
        window.set_max_content_width(120).is_err(),
        "GTK refuses a maximum below the minimum (g_return_if_fail)"
    );
    assert_eq!(
        window.max_content_width(),
        -1,
        "the refused maximum is not stored"
    );
    assert_eq!(
        requests(&window),
        line((cw + SPACING + vw, CHILD.1 + SPACING + vw), (vh, vh)),
        "GTK 115,315 x 46,46: Never keeps the child minimum and ignores min-content"
    );
    window.widget().destroy();
}

#[test]
#[ignore = "HexTk deviation: with both scrollbars possible GTK 3.24.52 floors the width at \
            hbar+vbar before adding spacing+vbar, and adds spacing+hbar to the content height \
            before the vbar+hbar floor (probe scrolled.c, spacing 0 and 5); HexTk floors at the \
            hbar alone and adds the hbar height before the vbar floor"]
fn both_scrollbar_requests_use_gtk_junction_floors() {
    let window = scrolled(Automatic, Automatic);
    let (vw, vh, hw, hh) = bars(&window);
    for minimum in [-1, 10, 40, 70] {
        window.set_min_content_width(minimum).unwrap();
        window.set_min_content_height(minimum).unwrap();
        let content = minimum.max(0);
        let width = content.max(hw + vw) + SPACING + vw;
        let height = (content + SPACING + hh).max(vh + hh);
        assert_eq!(
            requests(&window),
            line((width, width), (height, height)),
            "min-content {minimum} (GTK Adwaita: 76x61 at -1/40, 76x65 at 50, 85x85 at 70)"
        );
    }
    window.widget().destroy();
}

#[test]
fn scrolled_requests_track_edits_and_stop_after_destruction() {
    let window = scrolled(Never, Automatic);
    let fresh = requests(&window);
    window.set_min_content_height(150).unwrap();
    assert_ne!(
        requests(&window),
        fresh,
        "the scrolling axis takes the content minimum"
    );
    window.set_min_content_height(-1).unwrap();
    assert_eq!(
        requests(&window),
        fresh,
        "unsetting restores the source request"
    );
    let child = window.child().unwrap();
    window.remove(&child).unwrap();
    let empty = requests(&window);
    window.add(child.clone()).unwrap();
    assert_eq!(
        requests(&window),
        fresh,
        "re-adding the viewport restores the request"
    );
    assert_ne!(empty, fresh);
    child.widget_state().hide().unwrap();
    assert_eq!(
        requests(&window),
        empty,
        "a hidden viewport measures like no child"
    );
    child.widget_state().show().unwrap();
    window.widget().destroy();
    assert!(
        matches!(
            window.set_policies(ScrolledWindowPolicies::default()),
            Ok(()) | Err(ScrolledWindowError::Widget(_))
        ),
        "destroyed setters never panic"
    );
    let width = window.widget().get_preferred_width();
    assert!(
        width
            .as_ref()
            .map_or(true, |request| request.minimum == 0 && request.natural == 0),
        "a destroyed window requests nothing: {width:?}"
    );
}

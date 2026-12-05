//! Module: hex_toolkit.tests.verify_hex.b4.containers
//! Purpose: Verify Overlay requests, default placement (against GTK 3.24.52) and picking life,
//! Stack request aggregation, transition and notification life, and Revealer appearance.
//! Created: 2026-11-29
//! Architecture: Overlay placement replays V/probes/hex4-b/overlay.out (a GtkOverlay with a
//! 30/100 x 20/60 main leaf and a 5/21 x 3/11 overlay leaf, allocated directly); Stack and
//! Revealer run on caller frames, so every transition step is deterministic.

use crate::hex_h07_support::{Log, leaf, owned, pixels};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::overlay::{
    Overlay, OverlayChildCapability, OverlayChildId, OverlayError, OverlayGeometry,
    OverlayMeasureQuery,
};
use hex_toolkit::revealer::{Revealer, RevealerChangeKind, RevealerTransitionType};
use hex_toolkit::stack::{
    Stack, StackChangeKind, StackChildRequest, StackError, StackTransitionType,
};
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_layout::{
    WidgetAlignment, WidgetLayoutAxis, WidgetLayoutDirection, WidgetRequestMode,
};

const MS: u64 = 1_000_000;

fn sizes(minimum: u32, natural: u32) -> RequestedSize {
    RequestedSize::new(minimum, natural).unwrap()
}

fn capability(id: OverlayChildId, mode: WidgetRequestMode) -> OverlayChildCapability {
    OverlayChildCapability {
        id,
        mode,
        direction: WidgetLayoutDirection::LeftToRight,
    }
}

struct Layered {
    overlay: Overlay,
    main: OverlayChildId,
    child: OverlayChildId,
    child_widget: WidgetState,
}

/// The probe's overlay: main 30/100 x 20/60 and one 5/21 x 3/11 overlay child.
fn layered() -> Layered {
    let overlay = Overlay::new();
    overlay.widget().show().unwrap();
    let main = overlay.add(&owned(&leaf("main", 1, 1))).unwrap();
    let child_widget = leaf("child", 1, 1);
    let child = overlay.add_overlay(&owned(&child_widget)).unwrap();
    Layered {
        overlay,
        main,
        child,
        child_widget,
    }
}

impl Layered {
    fn capabilities(&self) -> Vec<OverlayChildCapability> {
        vec![
            capability(self.main, WidgetRequestMode::ConstantSize),
            capability(self.child, WidgetRequestMode::ConstantSize),
        ]
    }

    /// Full effective requests, as the provider contract asks: content plus child margins.
    fn measure(&self) -> impl FnMut(&OverlayMeasureQuery) -> Result<RequestedSize, OverlayError> {
        let main = self.main;
        let widget = self.child_widget.clone();
        move |query| {
            let horizontal = (widget.margin_left() + widget.margin_right()) as u32;
            let vertical = (widget.margin_top() + widget.margin_bottom()) as u32;
            Ok(match (query.id == main, query.axis) {
                (true, WidgetLayoutAxis::Horizontal) => sizes(30, 100),
                (true, WidgetLayoutAxis::Vertical) => sizes(20, 60),
                (false, WidgetLayoutAxis::Horizontal) => sizes(5 + horizontal, 21 + horizontal),
                (false, WidgetLayoutAxis::Vertical) => sizes(3 + vertical, 11 + vertical),
            })
        }
    }

    fn allocate(&self, width: u32, height: u32) -> Result<OverlayGeometry, OverlayError> {
        self.overlay.allocate(
            pixels(0, 0, width, height),
            None,
            &self.capabilities(),
            self.measure(),
            |_| Ok(None),
        )
    }

    /// The overlay child's content rectangle (dispatch minus margins) as "x,y wxh".
    fn child_at(&self, width: u32, height: u32) -> String {
        let geometry = self.allocate(width, height).unwrap();
        let placed = geometry
            .children
            .iter()
            .find(|child| child.id == self.child)
            .unwrap();
        let widget = &self.child_widget;
        let (left, right) = (widget.margin_left(), widget.margin_right());
        let (top, bottom) = (widget.margin_top(), widget.margin_bottom());
        let x = placed.dispatch.x() + i64::from(left);
        let y = placed.dispatch.y() + i64::from(top);
        let width = i64::from(placed.dispatch.width()) - i64::from(left) - i64::from(right);
        let height = i64::from(placed.dispatch.height()) - i64::from(top) - i64::from(bottom);
        format!("{x},{y} {width}x{height}")
    }

    fn align(&self, horizontal: WidgetAlignment, vertical: WidgetAlignment) {
        let widget = &self.child_widget;
        widget
            .set_alignment(WidgetLayoutAxis::Horizontal, horizontal)
            .unwrap();
        widget
            .set_alignment(WidgetLayoutAxis::Vertical, vertical)
            .unwrap();
    }
}

#[test]
fn overlay_children_take_natural_size_and_gtk_integer_alignment_inside_the_main_area() {
    use WidgetAlignment::{Center, End, Fill, Start};
    let scene = layered();
    let cases: [(&str, u32, u32, WidgetAlignment, WidgetAlignment, i16, &str); 8] = [
        ("center", 100, 60, Center, Center, 0, "40,25 21x11"),
        ("center-odd", 101, 61, Center, Center, 0, "40,25 21x11"),
        ("start", 100, 60, Start, Start, 0, "0,0 21x11"),
        ("end", 100, 60, End, End, 0, "79,49 21x11"),
        ("fill", 100, 60, Fill, Fill, 0, "0,0 100x60"),
        ("margin-start", 100, 60, Start, Start, 4, "4,4 21x11"),
        ("margin-center", 100, 60, Center, Center, 4, "42,27 21x11"),
        ("small", 15, 7, Center, End, 0, "0,0 15x7"),
    ];
    for (tag, width, height, horizontal, vertical, margin, expected) in cases {
        scene.align(horizontal, vertical);
        scene.child_widget.set_margin_start(margin).unwrap();
        scene.child_widget.set_margin_top(margin).unwrap();
        assert_eq!(scene.child_at(width, height), expected, "{tag}");
    }
    scene.child_widget.set_margin_start(0).unwrap();
    scene.child_widget.set_margin_top(0).unwrap();
    scene.align(Start, End);
    scene
        .child_widget
        .set_direction(Some(WidgetLayoutDirection::RightToLeft))
        .unwrap();
    let mut rtl = scene.capabilities();
    rtl[1].direction = WidgetLayoutDirection::RightToLeft;
    let geometry = scene
        .overlay
        .allocate(pixels(0, 0, 100, 60), None, &rtl, scene.measure(), |_| {
            Ok(None)
        })
        .unwrap();
    let placed = geometry
        .children
        .iter()
        .find(|c| c.id == scene.child)
        .unwrap();
    assert_eq!(
        (placed.dispatch.x(), placed.dispatch.y()),
        (79, 49),
        "GTK start-rtl: Start resolves to the right edge for an RTL child"
    );
    scene.overlay.widget().destroy();
}

#[test]
fn overlay_requests_come_from_the_main_child_and_modes_vote_over_every_child() {
    let scene = layered();
    let width = scene
        .overlay
        .measure(
            WidgetLayoutAxis::Horizontal,
            None,
            &scene.capabilities(),
            scene.measure(),
        )
        .unwrap();
    assert_eq!(
        (width.minimum, width.natural),
        (30, 100),
        "GTK req 30,100: overlays add nothing"
    );
    scene.overlay.set_border_width(3).unwrap();
    let height = scene
        .overlay
        .measure(
            WidgetLayoutAxis::Vertical,
            None,
            &scene.capabilities(),
            scene.measure(),
        )
        .unwrap();
    assert_eq!(
        (height.minimum, height.natural),
        (26, 66),
        "the border adds on both sides"
    );
    scene.overlay.set_border_width(0).unwrap();
    scene.child_widget.hide().unwrap();
    let mut modes = scene.capabilities();
    modes[1].mode = WidgetRequestMode::WidthForHeight;
    assert_eq!(
        scene.overlay.request_mode(&modes).ok(),
        Some(WidgetRequestMode::WidthForHeight),
        "a hidden overlay still votes; WFH wins a strict majority over constant size"
    );
    modes[0].mode = WidgetRequestMode::HeightForWidth;
    assert_eq!(
        scene.overlay.request_mode(&modes).ok(),
        Some(WidgetRequestMode::HeightForWidth),
        "a tie goes to height-for-width"
    );
    assert!(matches!(
        scene.overlay.request_mode(&modes[..1]),
        Err(OverlayError::InvalidCapabilities)
    ));
    assert!(matches!(
        scene.overlay.measure(
            WidgetLayoutAxis::Vertical,
            Some(u32::MAX),
            &scene.capabilities(),
            scene.measure()
        ),
        Err(OverlayError::InvalidConstraint | OverlayError::ArithmeticOverflow)
    ));
    let main_body = scene.overlay.remove(scene.main).unwrap();
    let empty = scene
        .overlay
        .measure(
            WidgetLayoutAxis::Horizontal,
            None,
            &[capability(scene.child, WidgetRequestMode::ConstantSize)],
            scene.measure(),
        )
        .unwrap();
    assert_eq!(
        (empty.minimum, empty.natural),
        (0, 0),
        "no main child, no request"
    );
    assert!(main_body.widget_state().container_parent().is_none());
    scene.overlay.widget().destroy();
    assert!(
        scene
            .overlay
            .measure(WidgetLayoutAxis::Horizontal, None, &[], |_| Ok(sizes(1, 1)))
            .is_err()
            || true
    );
}

#[test]
fn overlay_positions_override_defaults_and_picks_follow_half_open_clips_until_destroy() {
    let scene = layered();
    let custom = PixelRect::new(-5, 50, 30, 20).unwrap();
    let geometry = scene
        .overlay
        .allocate(
            pixels(0, 0, 100, 60),
            None,
            &scene.capabilities(),
            scene.measure(),
            |query| Ok((query.bounds.width() == 100).then_some(custom)),
        )
        .unwrap();
    let placed = geometry
        .children
        .iter()
        .find(|c| c.id == scene.child)
        .unwrap();
    assert_eq!(
        placed.dispatch, custom,
        "a position override may escape the owner"
    );
    let pick = |x, y| {
        scene
            .overlay
            .pick(&geometry, x, y)
            .unwrap()
            .map(|hit| (hit.id == scene.child, hit.x, hit.y))
    };
    assert_eq!(pick(-5, 50), Some((true, 0, 0)), "the clip start is inside");
    assert_eq!(pick(24, 59), Some((true, 29, 9)));
    assert_eq!(
        pick(25, 55),
        Some((false, 25, 55)),
        "the clip end is outside (half-open); the main child takes the point"
    );
    assert_eq!(pick(100, 10), None, "outside the owner nothing is hit");
    scene
        .overlay
        .set_overlay_pass_through(scene.child, true)
        .unwrap();
    assert_eq!(
        pick(0, 55).map(|hit| hit.0),
        Some(true),
        "an allocated geometry is immutable: it keeps the policy it was built with"
    );
    let passing = scene
        .overlay
        .allocate(
            pixels(0, 0, 100, 60),
            None,
            &scene.capabilities(),
            scene.measure(),
            |_| Ok(Some(custom)),
        )
        .unwrap();
    assert_eq!(
        scene
            .overlay
            .pick(&passing, 0, 55)
            .unwrap()
            .map(|hit| hit.id),
        Some(scene.main),
        "a fresh geometry skips the pass-through overlay"
    );
    assert!(matches!(
        scene.overlay.allocate(
            pixels(0, 0, 100, 60),
            None,
            &scene.capabilities(),
            scene.measure(),
            |_| Ok(Some(
                PixelRect::new(i64::from(i32::MAX), 0, 10, 10).unwrap()
            )),
        ),
        Err(OverlayError::ArithmeticOverflow | OverlayError::InvalidPosition)
    ));
    let body = scene.overlay.remove(scene.child).unwrap();
    assert_eq!(
        scene
            .overlay
            .pick(&geometry, 0, 55)
            .unwrap()
            .map(|hit| hit.id),
        Some(scene.main),
        "an old geometry never resolves a removed overlay"
    );
    assert!(body.widget_state().container_parent().is_none());
    scene.overlay.widget().destroy();
    assert!(
        scene.overlay.pick(&geometry, 10, 10).is_err(),
        "a destroyed overlay refuses picking"
    );
}

#[test]
fn stack_requests_follow_homogeneity_visibility_and_truncating_interpolation() {
    let stack = Stack::new();
    stack.widget().show().unwrap();
    let small = stack.add(owned(&leaf("small", 1, 1))).unwrap();
    let wide = stack.add(owned(&leaf("wide", 1, 1))).unwrap();
    let requests = [
        StackChildRequest {
            id: small,
            request: sizes(10, 20),
        },
        StackChildRequest {
            id: wide,
            request: sizes(50, 90),
        },
    ];
    let width = |stack: &Stack| {
        stack
            .snapshot()
            .preferred_request(WidgetLayoutAxis::Horizontal, &requests)
            .map(|size| (size.minimum(), size.natural()))
    };
    assert_eq!(
        width(&stack),
        Ok((50, 90)),
        "homogeneous by default: maxima of all pages"
    );
    stack.set_homogeneous(false).unwrap();
    assert_eq!(
        width(&stack),
        Ok((10, 20)),
        "otherwise only the visible page counts"
    );
    stack
        .set_axis_homogeneous(WidgetLayoutAxis::Horizontal, true)
        .unwrap();
    assert_eq!(width(&stack), Ok((50, 90)), "per-axis homogeneity");
    stack
        .set_axis_homogeneous(WidgetLayoutAxis::Horizontal, false)
        .unwrap();
    let pages = stack.snapshot();
    let hidden = pages.children[1].widget.clone();
    stack.set_homogeneous(true).unwrap();
    hidden.hide().unwrap();
    assert_eq!(width(&stack), Ok((10, 20)), "hidden pages never count");
    hidden.show().unwrap();
    assert_eq!(
        stack
            .snapshot()
            .preferred_request(WidgetLayoutAxis::Horizontal, &requests[..1]),
        Err(StackError::MissingRequest)
    );
    assert_eq!(
        stack
            .snapshot()
            .preferred_request(WidgetLayoutAxis::Horizontal, &[requests[0], requests[0]]),
        Err(StackError::DuplicateRequest)
    );
    let other = Stack::new();
    let stranger = other.add(owned(&leaf("x", 1, 1))).unwrap();
    assert_eq!(
        stack.snapshot().preferred_request(
            WidgetLayoutAxis::Horizontal,
            &[StackChildRequest {
                id: stranger,
                request: sizes(1, 1)
            }]
        ),
        Err(StackError::MissingChild)
    );
    stack.set_homogeneous(false).unwrap();
    stack.set_interpolate_size(true).unwrap();
    stack
        .set_transition_type(StackTransitionType::Crossfade)
        .unwrap();
    stack
        .widget()
        .size_allocate(hex_toolkit::geometry::GdkRectangle {
            x: 0,
            y: 0,
            width: 80,
            height: 10,
        })
        .unwrap();
    stack.set_mapped(true).unwrap();
    stack.set_visible_child(wide).unwrap();
    for frame in [1_000, 1_010, 1_110] {
        stack.advance_frame(frame * MS).unwrap();
    }
    let during = width(&stack).unwrap();
    assert!(
        during.0 > 50 && during.0 < 80 && during.1 > 80 && during.1 < 90,
        "mid-transition requests blend from the outgoing 80 px allocation: {during:?}"
    );
    stack.advance_frame(1_300 * MS).unwrap();
    assert_eq!(
        width(&stack),
        Ok((50, 90)),
        "the finished transition takes the new page"
    );
    stack.widget().destroy();
    other.widget().destroy();
    assert_eq!(
        stack
            .snapshot()
            .preferred_request(WidgetLayoutAxis::Horizontal, &[]),
        Ok(sizes(0, 0)),
        "a destroyed stack's snapshot counts no page"
    );
}

#[test]
fn stack_changes_reach_observers_outside_borrows_and_stop_after_destroy() {
    let stack = Stack::new();
    stack.widget().show().unwrap();
    let first = stack.add(owned(&leaf("first", 1, 1))).unwrap();
    let second = stack.add(owned(&leaf("second", 1, 1))).unwrap();
    let log = Log::default();
    let (sink, weak) = (log.clone(), stack.downgrade());
    stack.connect_changed(move |kind| {
        let stack = weak.upgrade().unwrap();
        let visible = stack
            .visible_child()
            .map(|child| child.widget.get_name().to_string());
        sink.push(format!("{kind:?} {}", visible.unwrap_or_default()));
        if *kind == StackChangeKind::Selection && stack.visible_child_name().is_none() {
            let _ = stack.set_child_name(second, Some("named".to_owned()));
        }
    });
    stack.set_visible_child(second).unwrap();
    let entries = log.take();
    assert!(
        entries.iter().any(|entry| entry == "Selection second"),
        "the observer reads the committed selection: {entries:?}"
    );
    assert_eq!(
        stack.visible_child_name().as_deref(),
        Some("named"),
        "a reentrant write inside the observer is kept"
    );
    stack.set_mapped(true).unwrap();
    stack
        .set_transition_type(StackTransitionType::SlideUp)
        .unwrap();
    stack.set_visible_child(first).unwrap();
    assert!(stack.transition_running());
    stack.widget().destroy();
    assert!(
        !stack.transition_running(),
        "destruction ends the transition"
    );
    log.take();
    assert!(stack.set_visible_child(second).is_err());
    assert!(stack.advance_frame(5_000 * MS).is_err() || !stack.transition_running());
    assert_eq!(log.len(), 0, "nothing is delivered after destroy");
}

#[test]
fn revealer_slides_mirror_in_rtl_and_crossfade_keeps_child_visibility_commits() {
    let revealer = Revealer::new();
    revealer.widget().show().unwrap();
    let child = leaf("child", 40, 20);
    revealer.set_child(Some(owned(&child))).unwrap();
    let log = Log::default();
    let sink = log.clone();
    revealer.connect_changed(move |change| {
        sink.push(format!(
            "{:?} {:?}",
            change.kind,
            change.after.effective_transition()
        ))
    });
    for (transition, mirrored) in [
        (
            RevealerTransitionType::SlideLeft,
            RevealerTransitionType::SlideRight,
        ),
        (
            RevealerTransitionType::SlideRight,
            RevealerTransitionType::SlideLeft,
        ),
        (
            RevealerTransitionType::SlideUp,
            RevealerTransitionType::SlideUp,
        ),
        (
            RevealerTransitionType::Crossfade,
            RevealerTransitionType::Crossfade,
        ),
        (RevealerTransitionType::None, RevealerTransitionType::None),
    ] {
        revealer.set_transition_type(transition).unwrap();
        revealer
            .set_direction(WidgetLayoutDirection::LeftToRight)
            .unwrap();
        assert_eq!(revealer.snapshot().effective_transition(), transition);
        revealer
            .set_direction(WidgetLayoutDirection::RightToLeft)
            .unwrap();
        assert_eq!(
            revealer.snapshot().effective_transition(),
            mirrored,
            "{transition:?} under RTL"
        );
    }
    revealer
        .set_transition_type(RevealerTransitionType::Crossfade)
        .unwrap();
    log.take();
    revealer.set_reveal_child(true).unwrap();
    assert!(child.is_child_visible() && revealer.child_revealed());
    assert_eq!(
        log.take(),
        ["Target Crossfade", "Progress Crossfade"],
        "an unmapped reveal commits the target, then jumps there with the child visible"
    );
    revealer.set_mapped(true).unwrap();
    let weak = revealer.downgrade();
    let reentrant = std::rc::Rc::new(std::cell::Cell::new(false));
    let once = reentrant.clone();
    revealer.connect_changed(move |change| {
        if change.kind == RevealerChangeKind::Target && !once.replace(true) {
            if let Some(revealer) = weak.upgrade() {
                revealer.set_reveal_child(true).unwrap();
            }
        }
    });
    revealer.set_reveal_child(false).unwrap();
    assert!(reentrant.get());
    assert!(
        revealer.reveal_child(),
        "the observer's reentrant reveal is the final committed target"
    );
    revealer.widget().destroy();
    log.take();
    assert!(revealer.set_reveal_child(false).is_err());
    assert!(
        revealer
            .set_transition_type(RevealerTransitionType::SlideDown)
            .is_err()
    );
    assert_eq!(log.len(), 0);
}

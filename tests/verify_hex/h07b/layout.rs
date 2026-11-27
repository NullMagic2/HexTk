//! Module: hex_toolkit.tests.verify_hex.h07b.layout
//! Purpose: Verify the frame/aspect-frame geometry core and its measure context, and the
//! revealer request/allocation core with its context guards.
//! Created: 2026-11-24
//! Architecture: Static cores get resolved metrics and requests directly, so each rectangle is
//! derived by hand from GTK's formulas; contexts use real Frame/Revealer owners and providers
//! that log every child query to prove caching, constraints and committed results.

use crate::hex_h07_support::{leaf, owned, pixels, show};
use hex_toolkit::frame::{AspectFramePolicy, Frame, FrameError, FrameLabelAlignment, FrameSlot};
use hex_toolkit::frame_layout::{
    FrameBoxMetrics, FrameChildMeasureSpec, FrameComputedChild, FrameInsets, FrameLayout,
    FrameLayoutError, FrameMeasureContext, FrameMeasureError, FrameRectangle,
};
use hex_toolkit::layout::{LayoutError, RequestedSize};
use hex_toolkit::revealer::{Revealer, RevealerError, RevealerTransitionType};
use hex_toolkit::revealer_layout::{
    RevealerChildMeasureSpec, RevealerLayout, RevealerLayoutError, RevealerLayoutPolicy,
    RevealerLayoutStyle, RevealerMeasureContext, RevealerMeasureError, RevealerPadding,
};
use hex_toolkit::widget_layout::{WidgetLayoutAxis, WidgetLayoutDirection, WidgetRequestMode};
use std::cell::RefCell;
use std::rc::Rc;

const H: WidgetLayoutAxis = WidgetLayoutAxis::Horizontal;
const V: WidgetLayoutAxis = WidgetLayoutAxis::Vertical;
const LTR: WidgetLayoutDirection = WidgetLayoutDirection::LeftToRight;
const RTL: WidgetLayoutDirection = WidgetLayoutDirection::RightToLeft;

fn sizes(minimum: u32, natural: u32) -> RequestedSize {
    RequestedSize::new(minimum, natural).unwrap()
}

fn frame_rect(x: i32, y: i32, width: i32, height: i32) -> FrameRectangle {
    FrameRectangle {
        x,
        y,
        width,
        height,
    }
}

fn metrics(left: i32, right: i32, top: i32, bottom: i32) -> FrameBoxMetrics {
    FrameBoxMetrics {
        extents: FrameInsets {
            left,
            right,
            top,
            bottom,
        },
        minimum_width: 0,
        minimum_height: 0,
    }
}

#[test]
fn frame_requests_add_signed_border_extents_and_stack_or_widen_for_the_title() {
    let mut styled = metrics(2, 3, 4, 5);
    styled.minimum_width = 10;
    let layout = FrameLayout::new(FrameLabelAlignment::default(), None, styled, LTR).unwrap();
    assert_eq!(
        layout
            .measure(H, Some(sizes(5, 20)), Some(sizes(30, 40)))
            .unwrap(),
        sizes(30, 40),
        "width: the CSS minimum raises 5 to 10, +5 extents, then the title's maximum"
    );
    assert_eq!(
        layout.measure(H, Some(sizes(5, 20)), None).unwrap(),
        sizes(15, 25)
    );
    assert_eq!(
        layout
            .measure(V, Some(sizes(6, 8)), Some(sizes(7, 9)))
            .unwrap(),
        sizes(22, 26),
        "height: content plus extents plus the title"
    );
    assert_eq!(
        layout.measure(V, None, None).unwrap(),
        sizes(9, 9),
        "empty frame keeps its border"
    );
    let negative = FrameLayout::new(
        FrameLabelAlignment::default(),
        None,
        metrics(-10, 0, 0, 0),
        LTR,
    )
    .unwrap();
    assert_eq!(
        negative.measure(H, Some(sizes(4, 6)), None).unwrap(),
        sizes(0, 0),
        "negative resolved margins floor the request at zero"
    );
    assert_eq!(
        FrameLayout::new(
            FrameLabelAlignment::default(),
            None,
            metrics(i32::MAX, 1, 0, 0),
            LTR
        )
        .err(),
        Some(FrameLayoutError::ArithmeticOverflow)
    );
    let mut huge = metrics(0, 0, 0, 0);
    huge.minimum_height = u32::MAX;
    assert_eq!(
        FrameLayout::new(FrameLabelAlignment::default(), None, huge, LTR).err(),
        Some(FrameLayoutError::ArithmeticOverflow)
    );
    let wide = FrameLayout::new(
        FrameLabelAlignment::default(),
        None,
        metrics(0, 0, 0, 1),
        LTR,
    )
    .unwrap();
    assert_eq!(
        wide.measure(V, Some(sizes(i32::MAX as u32, i32::MAX as u32)), None)
            .err(),
        Some(FrameLayoutError::Request(LayoutError::SizeOutOfRange)),
        "a request beyond the signed pixel domain is refused"
    );
    // The static core is a value: the same inputs keep giving the same request.
    let copy = layout;
    assert_eq!(
        copy.measure(V, Some(sizes(6, 8)), Some(sizes(7, 9)))
            .unwrap(),
        sizes(22, 26)
    );
}

#[test]
fn frame_allocations_reserve_the_title_mirror_it_in_rtl_and_keep_signed_overflow() {
    let alignment = FrameLabelAlignment::new(0.25, 0.5).unwrap();
    let layout = FrameLayout::new(alignment, None, metrics(2, 3, 4, 5), LTR).unwrap();
    let (child_box, ratio) = layout
        .compute_child_box(pixels(10, 20, 100, 50), 12, true, None)
        .unwrap();
    assert_eq!((child_box, ratio), (frame_rect(10, 32, 100, 38), None));
    let computed = FrameComputedChild {
        rectangle: child_box,
        reserved_label_height: 12,
        aspect_ratio: None,
    };
    let allocation = layout.allocate(computed, Some((40, 10)), true).unwrap();
    assert_eq!(
        allocation.label,
        Some(frame_rect(25, 22, 40, 10)),
        "x = 10 + 60 * 0.25"
    );
    assert_eq!(
        allocation.border_box,
        frame_rect(10, 27, 100, 43),
        "half the title overlaps"
    );
    assert_eq!(allocation.content, Some(frame_rect(12, 36, 95, 29)));
    assert_eq!(
        (
            allocation.reserved_label_height,
            allocation.allocated_label_height
        ),
        (12, 10)
    );
    let mirrored = FrameLayout::new(alignment, None, metrics(2, 3, 4, 5), RTL).unwrap();
    let allocation = mirrored.allocate(computed, Some((40, 10)), true).unwrap();
    assert_eq!(allocation.label.unwrap().x, 55, "RTL uses 1 - xalign");
    let allocation = layout.allocate(computed, Some((140, 10)), false).unwrap();
    assert_eq!(
        allocation.label.unwrap().x,
        0,
        "a wider title escapes: 10 + (-40 * 0.25)"
    );
    assert_eq!(allocation.content, None, "hidden content has no rectangle");
    // Undersized bounds floor the ordinary child box at one pixel.
    let (tiny, _) = layout
        .compute_child_box(pixels(0, 0, 0, 5), 12, true, None)
        .unwrap();
    assert_eq!(tiny, frame_rect(0, 12, 1, 1));
    let tiny = FrameComputedChild {
        rectangle: tiny,
        reserved_label_height: 12,
        aspect_ratio: None,
    };
    assert_eq!(
        layout.allocate(tiny, None, true).unwrap().content,
        Some(frame_rect(2, 16, 0, 0)),
        "the content extent clamps at zero instead of going negative"
    );
    let negative = FrameComputedChild {
        rectangle: frame_rect(0, 0, -1, 4),
        reserved_label_height: 0,
        aspect_ratio: None,
    };
    assert_eq!(
        layout.allocate(negative, None, true).err(),
        Some(FrameLayoutError::NegativeExtent)
    );
    assert_eq!(
        frame_rect(0, 0, 3, -2).pixel_rect().err(),
        Some(FrameLayoutError::NegativeExtent)
    );
    let far = FrameComputedChild {
        rectangle: frame_rect(i32::MAX - 5, 0, 10, 10),
        reserved_label_height: 0,
        aspect_ratio: None,
    };
    assert_eq!(
        layout.allocate(far, None, true).err(),
        Some(FrameLayoutError::ArithmeticOverflow)
    );
}

#[test]
fn aspect_frames_fit_explicit_or_child_ratios_with_rounded_extents() {
    let fixed = |ratio: f32, x: f32, y: f32| {
        let policy = AspectFramePolicy::new(x, y, ratio, false).unwrap();
        FrameLayout::new(
            FrameLabelAlignment::default(),
            Some(policy),
            metrics(0, 0, 0, 0),
            LTR,
        )
        .unwrap()
    };
    let bounds = pixels(0, 0, 100, 100);
    assert_eq!(
        fixed(2.0, 0.5, 0.0)
            .compute_child_box(bounds, 0, true, None)
            .unwrap(),
        (frame_rect(0, 0, 100, 50), Some(2.0))
    );
    assert_eq!(
        fixed(0.5, 0.5, 1.0)
            .compute_child_box(bounds, 0, true, None)
            .unwrap(),
        (frame_rect(25, 0, 50, 100), Some(0.5))
    );
    let third = fixed(1.0 / 3.0, 1.0, 0.5)
        .compute_child_box(pixels(0, 0, 101, 100), 0, true, None)
        .unwrap();
    assert_eq!(
        third.0,
        frame_rect(68, 0, 33, 100),
        "33.33 + 0.5 truncates to 33; x = 68"
    );
    assert_eq!(
        fixed(2.0, 0.5, 0.5)
            .compute_child_box(bounds, 0, false, None)
            .unwrap(),
        (frame_rect(0, 0, 100, 100), None),
        "hidden content skips the aspect fit"
    );
    let obey = AspectFramePolicy::new(0.5, 0.5, 1.0, true).unwrap();
    let obeying = FrameLayout::new(
        FrameLabelAlignment::default(),
        Some(obey),
        metrics(0, 0, 0, 0),
        LTR,
    )
    .unwrap();
    assert_eq!(
        obeying
            .compute_child_box(bounds, 0, true, Some((30, 10)))
            .unwrap()
            .1,
        Some(3.0)
    );
    assert_eq!(
        obeying
            .compute_child_box(bounds, 0, true, Some((30, 0)))
            .unwrap()
            .1,
        Some(10_000.0)
    );
    assert_eq!(
        obeying
            .compute_child_box(bounds, 0, true, Some((0, 0)))
            .unwrap()
            .1,
        Some(1.0)
    );
    assert_eq!(
        obeying.compute_child_box(bounds, 0, true, None).err(),
        Some(FrameLayoutError::MissingChildMinimum)
    );
    let clamped = AspectFramePolicy::new(-3.0, 9.0, 0.0, false).unwrap();
    assert_eq!(
        (clamped.x(), clamped.y(), clamped.ratio()),
        (0.0, 1.0, 0.0001)
    );
    assert!(matches!(
        AspectFramePolicy::new(0.5, f32::NAN, 1.0, false),
        Err(FrameError::NonfinitePolicy)
    ));
    assert!(matches!(
        FrameLabelAlignment::new(f32::INFINITY, 0.0),
        Err(FrameError::NonfinitePolicy)
    ));
    let label = FrameLabelAlignment::new(2.0, -1.0).unwrap();
    assert_eq!((label.x(), label.y()), (1.0, 0.0));
}

#[test]
fn frame_measure_contexts_cache_child_queries_and_keep_their_captured_snapshot() {
    let frame = Frame::new(Some("Title")).unwrap();
    let content = leaf("content", 10, 10);
    frame.set_content(Some(owned(&content))).unwrap();
    let snapshot = frame.snapshot();
    let specs: Vec<FrameChildMeasureSpec> = snapshot
        .children
        .iter()
        .flatten()
        .map(|child| FrameChildMeasureSpec {
            id: child.id,
            mode: match child.slot {
                FrameSlot::Content => WidgetRequestMode::ConstantSize,
                FrameSlot::Label => WidgetRequestMode::HeightForWidth,
            },
        })
        .collect();
    let context = FrameMeasureContext::new(&frame, &specs, metrics(1, 1, 1, 1), LTR).unwrap();
    let queries = Rc::new(RefCell::new(Vec::new()));
    let log = queries.clone();
    let mut provider = move |query: &hex_toolkit::frame_layout::FrameMeasureQuery| {
        log.borrow_mut().push(format!(
            "{:?} {:?} {:?}",
            query.slot, query.axis, query.for_size
        ));
        Ok(match (query.slot, query.axis) {
            (FrameSlot::Content, WidgetLayoutAxis::Horizontal) => sizes(20, 30),
            (FrameSlot::Content, WidgetLayoutAxis::Vertical) => sizes(15, 25),
            (FrameSlot::Label, WidgetLayoutAxis::Horizontal) => sizes(16, 40),
            (FrameSlot::Label, WidgetLayoutAxis::Vertical) => sizes(8, 8),
        })
    };
    assert_eq!(
        context.measure(V, Some(50), &mut provider).unwrap(),
        sizes(25, 35)
    );
    assert_eq!(
        queries.take(),
        ["Content Vertical None", "Label Vertical Some(50)"],
        "constant-size content drops the constraint; the title keeps the outer width"
    );
    let allocation = context
        .allocate(pixels(0, 0, 60, 40), &mut provider)
        .unwrap();
    assert_eq!(
        queries.take(),
        ["Label Horizontal None", "Label Vertical Some(40)"],
        "the second title query at the same width reuses the first answer"
    );
    assert_eq!(allocation.child_box, frame_rect(0, 8, 60, 32));
    assert_eq!(allocation.label, Some(frame_rect(0, 0, 40, 8)));
    assert!(matches!(
        context.measure(V, Some(u32::MAX), &mut provider),
        Err(FrameMeasureError::InvalidConstraint)
    ));
    let mut refusing = |_: &hex_toolkit::frame_layout::FrameMeasureQuery| -> Result<RequestedSize, FrameMeasureError> {
        Err(FrameMeasureError::ProviderRejected("no font".to_owned()))
    };
    assert!(matches!(
        context.measure(H, None, &mut refusing),
        Err(FrameMeasureError::ProviderRejected(reason)) if reason == "no font"
    ));
    // Later frame changes do not alter a context captured before them.
    frame.set_label(None).unwrap();
    let historical = context
        .allocate(pixels(0, 0, 60, 40), &mut provider)
        .unwrap();
    assert_eq!(
        historical.label,
        Some(frame_rect(0, 0, 40, 8)),
        "the captured title still counts"
    );
    let current = FrameMeasureContext::new(&frame, &specs, metrics(1, 1, 1, 1), LTR).unwrap();
    queries.take();
    let fresh = current
        .allocate(pixels(0, 0, 60, 40), &mut provider)
        .unwrap();
    assert_eq!(
        (fresh.label, fresh.child_box),
        (None, frame_rect(0, 0, 60, 40))
    );
    assert!(queries.take().is_empty(), "no title, no query");
    let missing = FrameMeasureContext::new(&frame, &[], metrics(0, 0, 0, 0), LTR).unwrap();
    assert!(matches!(
        missing.measure(H, None, &mut provider),
        Err(FrameMeasureError::MissingChild)
    ));
}

fn policy(
    transition: RevealerTransitionType,
    direction: WidgetLayoutDirection,
    position: f64,
) -> RevealerLayoutPolicy {
    RevealerLayoutPolicy {
        transition,
        direction,
        position,
        opacity: 1.0,
        mapped: true,
        child_visible: true,
    }
}

fn style() -> RevealerLayoutStyle {
    RevealerLayoutStyle {
        padding: RevealerPadding {
            left: 1,
            right: 2,
            top: 3,
            bottom: 4,
        },
        bin_border_width: 5,
    }
}

#[test]
fn revealer_layouts_scale_only_the_slide_axis_and_anchor_the_bin_by_transition() {
    let down =
        RevealerLayout::new(policy(RevealerTransitionType::SlideDown, LTR, 0.5), style()).unwrap();
    assert_eq!(
        down.measure(V, Some(sizes(10, 20))).unwrap(),
        sizes(14, 19),
        "(10 + 17) / 2 and (20 + 17) / 2 round ties away from zero"
    );
    assert_eq!(
        down.measure(H, Some(sizes(10, 20))).unwrap(),
        sizes(23, 33),
        "the cross axis is unscaled"
    );
    let fade =
        RevealerLayout::new(policy(RevealerTransitionType::Crossfade, LTR, 0.0), style()).unwrap();
    assert_eq!(fade.measure(V, Some(sizes(10, 20))).unwrap(), sizes(27, 37));
    let none =
        RevealerLayout::new(policy(RevealerTransitionType::None, LTR, 0.0), style()).unwrap();
    assert_eq!(
        none.measure(H, None).unwrap(),
        sizes(0, 0),
        "None scales both axes"
    );
    let bounds = pixels(100, 200, 50, 30);
    let allocation = down.allocate(bounds, Some(sizes(5, 60)), true).unwrap();
    assert_eq!((allocation.query.axis, allocation.query.for_size), (V, 47));
    assert_eq!(
        show(allocation.bin),
        "1,-34 47x60",
        "SlideDown anchors the bin's bottom edge"
    );
    assert_eq!(show(allocation.child.unwrap()), "0,0 47x60");
    assert_eq!(show(allocation.child_in_parent.unwrap()), "101,166 47x60");
    assert_eq!(show(allocation.content_clip.unwrap()), "101,200 47x26");
    assert!(allocation.view_visible);
    let right = RevealerLayout::new(
        policy(RevealerTransitionType::SlideRight, LTR, 1.0),
        style(),
    )
    .unwrap();
    let allocation = right.allocate(bounds, Some(sizes(5, 60)), true).unwrap();
    assert_eq!((allocation.query.axis, allocation.query.for_size), (H, 23));
    assert_eq!(
        show(allocation.bin),
        "-12,3 60x23",
        "SlideRight anchors the right edge"
    );
    let mirrored = RevealerLayout::new(
        policy(RevealerTransitionType::SlideRight, RTL, 1.0),
        style(),
    )
    .unwrap();
    let allocation = mirrored.allocate(bounds, Some(sizes(5, 60)), true).unwrap();
    assert_eq!(
        allocation.effective_transition,
        RevealerTransitionType::SlideLeft
    );
    assert_eq!(
        show(allocation.bin),
        "1,3 60x23",
        "mirrored to SlideLeft in RTL"
    );
    let mut unmapped = policy(RevealerTransitionType::SlideDown, LTR, 1.0);
    unmapped.mapped = false;
    let allocation = RevealerLayout::new(unmapped, style())
        .unwrap()
        .allocate(bounds, None, false)
        .unwrap();
    assert_eq!(
        (
            allocation.child,
            allocation.content_clip,
            allocation.view_visible
        ),
        (None, None, false)
    );
    assert_eq!(
        show(allocation.bin),
        "1,3 47x23",
        "a hidden child requests nothing"
    );
    assert_eq!(
        RevealerLayout::new(policy(RevealerTransitionType::SlideDown, LTR, 1.5), style()).err(),
        Some(RevealerLayoutError::InvalidPosition)
    );
    let mut wide = style();
    wide.padding.left = 40_000;
    assert_eq!(
        RevealerLayout::new(policy(RevealerTransitionType::SlideDown, LTR, 1.0), wide).err(),
        Some(RevealerLayoutError::PaddingOutOfRange)
    );
    assert_eq!(
        down.allocate(bounds, None, true).err(),
        Some(RevealerLayoutError::MissingChildRequest)
    );
    assert_eq!(
        down.allocate(
            pixels(i32::MAX as i64 - 10, 0, 50, 30),
            Some(sizes(1, 1)),
            true
        )
        .err(),
        Some(RevealerLayoutError::ArithmeticOverflow)
    );
}

#[test]
fn revealer_measure_contexts_refuse_stale_children_and_obsolete_allocations() {
    let revealer = Revealer::new();
    let child = leaf("revealed", 10, 10);
    revealer.set_child(Some(owned(&child))).unwrap();
    revealer.set_reveal_child(true).unwrap();
    let id = revealer.child().unwrap().id;
    let spec = RevealerChildMeasureSpec {
        id,
        mode: WidgetRequestMode::HeightForWidth,
    };
    let plain = RevealerLayoutStyle::default();
    let context = RevealerMeasureContext::new(&revealer, Some(spec), plain).unwrap();
    let queries = Rc::new(RefCell::new(Vec::new()));
    let log = queries.clone();
    let mut provider = move |query: &hex_toolkit::revealer_layout::RevealerMeasureQuery| {
        log.borrow_mut()
            .push(format!("{:?} {:?}", query.axis, query.for_size));
        Ok(sizes(10, 20))
    };
    assert_eq!(
        context.measure(V, Some(30), &mut provider).unwrap(),
        sizes(10, 20)
    );
    let allocation = context
        .allocate(pixels(0, 0, 40, 30), &mut provider)
        .unwrap();
    assert_eq!(show(allocation.bin), "0,0 40x30");
    assert_eq!(queries.take(), ["Vertical Some(30)", "Vertical Some(40)"]);
    assert_eq!(
        revealer.snapshot().allocation,
        Some(allocation.clone()),
        "committed to the revealer"
    );
    // A provider that changes the revealer makes the allocation obsolete; the old one stays.
    let weak = revealer.downgrade();
    let mut mutating = move |_: &hex_toolkit::revealer_layout::RevealerMeasureQuery| {
        weak.upgrade().unwrap().set_transition_duration(10).unwrap();
        Ok(sizes(10, 20))
    };
    assert!(matches!(
        context.allocate(pixels(0, 0, 80, 30), &mut mutating),
        Err(RevealerMeasureError::Revealer(
            RevealerError::ObsoleteSnapshot
        ))
    ));
    assert_eq!(
        revealer.snapshot().allocation,
        Some(allocation),
        "no partial commit"
    );
    let bordered = RevealerLayoutStyle {
        padding: RevealerPadding::default(),
        bin_border_width: 20,
    };
    let bordered = RevealerMeasureContext::new(&revealer, Some(spec), bordered).unwrap();
    assert!(matches!(
        bordered.measure(V, Some(30), &mut provider),
        Err(RevealerMeasureError::InvalidConstraint { value: -10 })
    ));
    assert!(matches!(
        RevealerMeasureContext::new(&revealer, None, plain),
        Err(RevealerMeasureError::MissingChild)
    ));
    revealer
        .set_child(Some(owned(&leaf("replacement", 1, 1))))
        .unwrap();
    assert!(matches!(
        context.measure(H, None, &mut provider),
        Err(RevealerMeasureError::UnknownChild)
    ));
    drop(revealer);
    assert!(matches!(
        context.measure(H, None, &mut provider),
        Err(RevealerMeasureError::TargetDropped)
    ));
    assert!(
        queries.take().is_empty(),
        "refused operations query nothing"
    );
}

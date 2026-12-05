//! Module: hex_toolkit.tests.verify_hex.fb.label
//! Purpose: Verify the Label single-line font-height route, guarded Label captures (single-line
//! height and horizontal width) and the shared widget ancestry guard.
//! Created: 2026-12-02
//! Architecture: Labels live in nested boxes; captures are taken, then the label text, policy
//! or ancestry changes (and is reverted) before the captures are used again.

use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::widget::{
    Label, LabelCaptureError, LabelFontMetrics, LabelHeightRequest, LabelPolicyError,
    LabelWidthMetrics,
};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::{OwnedWidget, WidgetAncestryError, WidgetAncestryGuard};
use std::cell::Cell;

const METRICS: LabelFontMetrics = LabelFontMetrics {
    ascent: 12.4,
    descent: 3.3,
};

const WIDTH_METRICS: LabelWidthMetrics = LabelWidthMetrics {
    approximate_character_width: 7.0,
    approximate_digit_width: 8.0,
};

fn single_line(text: &str) -> Label {
    let label = Label::new(text);
    label.set_single_line_mode(true).unwrap();
    label
}

#[test]
fn single_line_height_is_ceil_ascent_plus_descent_independent_of_text() {
    let expected = LabelHeightRequest {
        minimum: 16,
        natural: 16,
        baseline: 12,
    };
    for text in [
        "",
        "x",
        "first\nsecond\nthird",
        "\u{1F600} wide glyphs \u{2029} more",
    ] {
        assert_eq!(
            single_line(text).single_line_height_request(METRICS),
            Ok(expected),
            "{text:?}"
        );
    }
    let exact = LabelFontMetrics {
        ascent: 10.0,
        descent: 2.0,
    };
    let request = single_line("a").single_line_height_request(exact).unwrap();
    assert_eq!((request.minimum, request.baseline), (12, 10));
    let tiny = LabelFontMetrics {
        ascent: 0.2,
        descent: 0.1,
    };
    let request = single_line("a").single_line_height_request(tiny).unwrap();
    assert_eq!(
        (request.minimum, request.natural, request.baseline),
        (1, 1, 0)
    );
}

#[test]
fn single_line_height_refuses_disabled_wrapped_or_invalid_metrics_and_overflow() {
    let plain = Label::new("plain");
    assert_eq!(
        plain.single_line_height_request(METRICS),
        Err(LabelPolicyError::SingleLineHeightUnavailable)
    );
    let wrapped = single_line("wrapped");
    wrapped.set_line_wrap(true).unwrap();
    assert_eq!(
        wrapped.single_line_height_request(METRICS),
        Err(LabelPolicyError::SingleLineHeightUnavailable)
    );
    wrapped.set_line_wrap(false).unwrap();
    assert!(wrapped.single_line_height_request(METRICS).is_ok());
    let label = single_line("x");
    for (ascent, descent) in [
        (0.0, 3.0),
        (12.0, 0.0),
        (-1.0, 3.0),
        (12.0, -3.0),
        (f64::NAN, 3.0),
        (12.0, f64::INFINITY),
    ] {
        assert_eq!(
            label.single_line_height_request(LabelFontMetrics { ascent, descent }),
            Err(LabelPolicyError::InvalidFontMetrics),
            "{ascent} {descent}"
        );
    }
    let huge = LabelFontMetrics {
        ascent: f64::from(i32::MAX),
        descent: 2.0,
    };
    assert_eq!(
        label.single_line_height_request(huge),
        Err(LabelPolicyError::HeightOverflow)
    );
    label.widget().destroy();
    assert!(
        label.capture_single_line_height(METRICS).is_err(),
        "a destroyed label has no guarded capture"
    );
}

#[test]
fn single_line_captures_keep_their_source_and_refuse_foreign_stale_or_moved_use() {
    let outer = WidgetBox::new(BoxOrientation::Vertical, 0);
    let inner = WidgetBox::new(BoxOrientation::Horizontal, 0);
    let inner_owned = OwnedWidget::new(inner.clone());
    let inner_id = outer
        .pack_start(inner_owned.clone(), false, false, 0)
        .unwrap();
    let label = single_line("status");
    let label_owned = OwnedWidget::new(label.clone());
    inner
        .pack_start(label_owned.clone(), false, false, 0)
        .unwrap();
    let capture = label.capture_single_line_height(METRICS).unwrap();
    assert_eq!(capture.value().request.minimum, 16);
    assert_eq!(capture.value().metrics, METRICS);
    assert_eq!(capture.current_for(&label).unwrap().request.baseline, 12);
    let other = single_line("status");
    assert_eq!(
        capture.current_for(&other).err(),
        Some(WidgetAncestryError::Foreign)
    );
    label.set_text("changed").unwrap();
    label.set_text("status").unwrap();
    assert_eq!(
        capture.current_for(&label).err(),
        Some(WidgetAncestryError::Stale),
        "a reverted text change still made the capture stale"
    );
    assert_eq!(
        &*capture.source().text,
        "status",
        "the original source is retained"
    );
    let fresh = label.capture_single_line_height(METRICS).unwrap();
    outer.remove(inner_id).unwrap();
    outer
        .pack_start(inner_owned.clone(), false, false, 0)
        .unwrap();
    assert_eq!(
        fresh.current_for(&label).err(),
        Some(WidgetAncestryError::Reparented),
        "an ancestor moved away and back"
    );
    let last = label.capture_single_line_height(METRICS).unwrap();
    label.widget().destroy();
    assert_eq!(
        last.current_for(&label).err(),
        Some(WidgetAncestryError::Expired)
    );
    drop(label);
    drop(label_owned);
    assert_eq!(
        last.current_for(&other).err(),
        Some(WidgetAncestryError::Expired),
        "a dropped label leaves only the retained source"
    );
    assert_eq!(&*last.source().text, "status");
}

#[test]
fn guarded_width_requests_reject_providers_that_change_the_label_even_transiently() {
    let label = Label::new("measure me");
    let capture = label
        .capture_horizontal_request(WIDTH_METRICS, |_| Ok::<_, ()>(70.0))
        .unwrap();
    assert_eq!(
        (capture.value().minimum(), capture.value().natural()),
        (70, 70)
    );
    let weak = label.downgrade();
    let calls = Cell::new(0);
    let refused = label.capture_horizontal_request(WIDTH_METRICS, |_| {
        calls.set(calls.get() + 1);
        if let Some(label) = weak.upgrade() {
            label.set_text("other").unwrap();
            label.set_text("measure me").unwrap();
        }
        Ok::<_, ()>(70.0)
    });
    assert!(matches!(
        refused,
        Err(LabelCaptureError::Guard(WidgetAncestryError::Stale))
    ));
    assert_eq!(calls.get(), 1);
    assert_eq!(
        capture.current_for(&label).err(),
        Some(WidgetAncestryError::Stale)
    );
    let failed = label.capture_horizontal_request(WIDTH_METRICS, |_| Err::<f64, _>("provider"));
    assert!(matches!(failed, Err(LabelCaptureError::Measure(_))));
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    let owned = OwnedWidget::new(label.clone());
    let capture = label
        .capture_horizontal_request(WIDTH_METRICS, |_| Ok::<_, ()>(10.0))
        .unwrap();
    column.pack_start(owned.clone(), false, false, 0).unwrap();
    assert_eq!(
        capture.current_for(&label).err(),
        Some(WidgetAncestryError::Reparented),
        "gaining a parent changes the captured ancestry"
    );
    let shared = capture.clone();
    drop(capture);
    assert_eq!(
        shared.value().natural(),
        10,
        "clones own the result independently"
    );
}

#[test]
fn the_ancestry_guard_latches_reparenting_and_releases_its_observers_with_the_last_clone() {
    let root = WidgetBox::new(BoxOrientation::Vertical, 0);
    let middle = WidgetBox::new(BoxOrientation::Vertical, 0);
    let middle_owned = OwnedWidget::new(middle.clone());
    root.pack_start(middle_owned.clone(), false, false, 0)
        .unwrap();
    let leaf = Label::new("leaf");
    let leaf_owned = OwnedWidget::new(leaf.clone());
    let leaf_id = middle
        .pack_start(leaf_owned.clone(), false, false, 0)
        .unwrap();
    let guard = WidgetAncestryGuard::capture(&leaf.widget()).unwrap();
    assert_eq!(guard.depth(), 3);
    assert_eq!(guard.check(&leaf.widget()), Ok(()));
    assert_eq!(
        guard.check(&middle.widget()),
        Err(WidgetAncestryError::Foreign)
    );
    let sibling = Label::new("sibling");
    middle
        .pack_start(OwnedWidget::new(sibling.clone()), false, false, 0)
        .unwrap();
    assert_eq!(guard.check_current(), Ok(()), "a sibling is not ancestry");
    let clone = guard.clone();
    middle.remove(leaf_id).unwrap();
    assert!(
        guard.is_latched() && clone.is_latched(),
        "clones share one latch"
    );
    middle
        .pack_start(leaf_owned.clone(), false, false, 0)
        .unwrap();
    assert_eq!(guard.check_current(), Err(WidgetAncestryError::Reparented));
    drop(guard);
    drop(clone);
    let fresh = WidgetAncestryGuard::capture(&leaf.widget()).unwrap();
    root.widget().destroy();
    assert!(
        fresh.check_current().is_err(),
        "destroying an ancestor expires it"
    );
    assert_eq!(
        WidgetAncestryGuard::capture(&root.widget()).err(),
        Some(WidgetAncestryError::Expired)
    );
}

//! Module: hex_toolkit.tests.verify_hex.b4.scales
//! Purpose: Verify Scale geometry (half-extended slider, inversion, RTL, origin highlight, stops),
//! measurement borders, mark identities and actions, format-value providers and ownership life.
//! Created: 2026-11-29
//! Architecture: Geometry and measurement are pure functions of owned ScaleSnapshots with caller
//! gadget boxes, so expected rectangles follow gtkrange.c/gtkscale.c arithmetic: the slider
//! travels over the whole trough and half extends over each end.

use crate::hex_h07_support::Log;
use hex_toolkit::box_layout::BoxMeasurement;
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::range::{RangeAction, RangeTextDirection};
use hex_toolkit::scale::{
    Scale, ScaleChangeKind, ScaleError, ScaleLayoutInput, ScaleLayoutMetrics, ScaleMarkMetrics,
    ScalePosition, ScaleSize, ScaleSnapshot,
};
use hex_toolkit::widget_paint::WidgetPaintPadding;

fn rect(x: i64, y: i64, width: u32, height: u32) -> PixelRect {
    PixelRect::new(x, y, width, height).unwrap()
}

fn show(rectangle: Option<PixelRect>) -> String {
    rectangle.map_or("-".to_owned(), |r| {
        format!("{},{} {}x{}", r.x(), r.y(), r.width(), r.height())
    })
}

/// A 200x30 horizontal widget whose trough content is 10..190 x 12..18.
fn input() -> ScaleLayoutInput {
    ScaleLayoutInput {
        widget_bounds: rect(0, 0, 200, 30),
        range_margin: rect(0, 0, 200, 30),
        contents_margin: rect(10, 10, 180, 10),
        trough_content: rect(10, 12, 180, 6),
    }
}

fn metrics(snapshot: &ScaleSnapshot) -> ScaleLayoutMetrics {
    ScaleLayoutMetrics {
        slider: ScaleSize {
            width: 20,
            height: 20,
        },
        value: ScaleSize {
            width: 30,
            height: 12,
        },
        highlight_minimum_length: 0,
        mark_separation: 2,
        marks: snapshot
            .marks
            .iter()
            .map(|mark| ScaleMarkMetrics {
                id: mark.id,
                minimum: ScaleSize {
                    width: 8,
                    height: 6,
                },
                indicator: ScaleSize {
                    width: 1,
                    height: 4,
                },
                insets: WidgetPaintPadding::default(),
            })
            .collect(),
        marks_insets: [WidgetPaintPadding::default(); 2],
    }
}

fn slider_at(scale: &Scale, value: f64) -> String {
    scale.set_value(value).unwrap();
    let snapshot = scale.snapshot();
    show(
        snapshot
            .geometry(input(), &metrics(&snapshot))
            .unwrap()
            .slider,
    )
}

#[test]
fn scale_sliders_half_extend_and_mirror_with_inversion_rtl_and_origin() {
    let scale = Scale::horizontal_with_range(0.0, 100.0, 1.0).unwrap();
    scale.set_draw_value(false).unwrap();
    assert_eq!(
        [0.0, 50.0, 100.0].map(|value| slider_at(&scale, value)),
        ["0,5 20x20", "90,5 20x20", "180,5 20x20"],
        "the slider centre runs from trough start (10) to trough end (190)"
    );
    scale.set_inverted(true);
    let inverted = [0.0, 25.0, 100.0].map(|value| slider_at(&scale, value));
    scale.set_inverted(false);
    scale.set_text_direction(RangeTextDirection::RightToLeft);
    let rtl = [0.0, 25.0, 100.0].map(|value| slider_at(&scale, value));
    assert_eq!(inverted, ["180,5 20x20", "135,5 20x20", "0,5 20x20"]);
    assert_eq!(
        rtl, inverted,
        "horizontal RTL flips like explicit inversion"
    );
    scale.set_inverted(true);
    assert_eq!(
        slider_at(&scale, 25.0),
        "45,5 20x20",
        "inversion under RTL flips back"
    );
    scale.set_inverted(false);
    scale.set_text_direction(RangeTextDirection::LeftToRight);
    scale.set_has_origin(true);
    scale.set_value(25.0).unwrap();
    let snapshot = scale.snapshot();
    let geometry = snapshot.geometry(input(), &metrics(&snapshot)).unwrap();
    assert_eq!(
        show(geometry.highlight),
        "10,12 45x6",
        "the origin highlight runs from the trough start to the slider centre"
    );
    scale.set_bounds(30.0, 30.0).unwrap();
    let snapshot = scale.snapshot();
    let equal = snapshot.geometry(input(), &metrics(&snapshot)).unwrap();
    assert_eq!(equal.slider, None, "an empty interval hides the slider");
    let mut outside = input();
    outside.trough_content = rect(5, 12, 200, 6);
    assert_eq!(
        snapshot.geometry(outside, &metrics(&snapshot)).err(),
        Some(ScaleError::InvalidBoxes),
        "boxes must nest"
    );
    scale.widget().destroy();
    assert_eq!(
        snapshot
            .geometry(input(), &metrics(&snapshot))
            .map(|g| g.slider),
        Ok(None),
        "an owned snapshot still computes after its Scale is destroyed"
    );
}

#[test]
fn scale_marks_get_numeric_stops_spacing_and_nonreused_identities() {
    let scale = Scale::horizontal_with_range(0.0, 100.0, 1.0).unwrap();
    scale.set_draw_value(false).unwrap();
    let low = scale.add_mark(0.0, ScalePosition::Top, Some("lo")).unwrap();
    let near = scale.add_mark(2.0, ScalePosition::Top, None).unwrap();
    let outside = scale
        .add_mark(150.0, ScalePosition::Bottom, Some(""))
        .unwrap();
    let snapshot = scale.snapshot();
    let geometry = snapshot.geometry(input(), &metrics(&snapshot)).unwrap();
    let stops: Vec<_> = geometry
        .marks
        .iter()
        .map(|mark| {
            (
                mark.id,
                mark.stop_position,
                mark.bounds.x(),
                mark.label.is_some(),
            )
        })
        .collect();
    assert_eq!(
        stops[..2],
        [(low, 10, 3, true), (near, 13, 13, false)],
        "stops are slider centres (gtkscale.c allocate_marks): a mark ends before the next \
         stop minus the separation, and the next starts after it plus the separation"
    );
    assert_eq!(
        (stops[2].0, stops[2].2, stops[2].3),
        (outside, 190, true),
        "an out-of-range mark stays stored; its gadget is pulled back to end at the widget \
         end minus the separation; an empty label is still a label"
    );
    assert!(stops[2].1 > 190, "its stop lies past the trough end");
    assert!(geometry.mark_bands[0].is_some() && geometry.mark_bands[1].is_some());
    let mut short = metrics(&snapshot);
    short.marks.pop();
    assert_eq!(
        snapshot.geometry(input(), &short).err(),
        Some(ScaleError::MetricsMismatch)
    );
    scale.remove_mark(near).unwrap();
    assert_eq!(
        scale.remove_mark(near),
        Err(ScaleError::ForeignOrUnknownMark)
    );
    scale.clear_marks();
    let again = scale.add_mark(2.0, ScalePosition::Top, None).unwrap();
    assert!(
        again != near && again != low && again != outside,
        "identities are never reused after removal or clearing"
    );
    let other = Scale::horizontal_with_range(0.0, 1.0, 0.1).unwrap();
    assert_eq!(
        other.remove_mark(again),
        Err(ScaleError::ForeignOrUnknownMark)
    );
    scale.set_value(1.0).unwrap();
    assert!(
        scale.user_apply(RangeAction::StepForward).is_err(),
        "user actions need an eligible (shown) scale"
    );
    scale.widget().show().unwrap();
    scale.user_apply(RangeAction::StepForward).unwrap();
    assert_eq!(scale.value(), 2.0, "a step stops on a crossed mark");
    scale.widget().destroy();
    assert!(scale.add_mark(5.0, ScalePosition::Top, None).is_err());
    assert!(scale.user_apply(RangeAction::StepForward).is_err());
    assert!(scale.input_value(9.0).is_err());
    assert_eq!(
        scale.value(),
        2.0,
        "refused actions after destroy change nothing"
    );
    other.widget().destroy();
}

fn sized(minimum: u32, natural: u32) -> RequestedSize {
    RequestedSize::new(minimum, natural).unwrap()
}

#[test]
fn scale_measurement_adds_value_and_mark_borders_and_refuses_bad_metrics() {
    let scale = Scale::horizontal_with_range(0.0, 10.0, 1.0).unwrap();
    let contents = BoxMeasurement {
        horizontal: sized(40, 60),
        vertical: sized(10, 10),
    };
    let measure = |scale: &Scale| {
        let snapshot = scale.snapshot();
        snapshot.measure(contents, &metrics(&snapshot)).map(|m| {
            (
                m.horizontal.minimum(),
                m.horizontal.natural(),
                m.vertical.minimum(),
                m.vertical.natural(),
            )
        })
    };
    scale.set_value_position(ScalePosition::Top);
    assert_eq!(
        measure(&scale),
        Ok((40, 60, 22, 22)),
        "a top value adds its height"
    );
    scale.set_value_position(ScalePosition::Left);
    assert_eq!(
        measure(&scale),
        Ok((70, 90, 12, 12)),
        "a left value adds its width"
    );
    scale.set_draw_value(false).unwrap();
    assert_eq!(measure(&scale), Ok((40, 60, 10, 10)));
    scale.add_mark(1.0, ScalePosition::Bottom, None).unwrap();
    scale.add_mark(2.0, ScalePosition::Bottom, None).unwrap();
    assert_eq!(
        measure(&scale),
        Ok((40, 60, 16, 16)),
        "marks add their cross extent; two 8-wide marks need less than the contents"
    );
    let snapshot = scale.snapshot();
    let mut huge = metrics(&snapshot);
    huge.slider.width = u32::MAX;
    assert_eq!(
        snapshot.measure(contents, &huge).err(),
        Some(ScaleError::InvalidMetrics)
    );
    let mut indicator = metrics(&snapshot);
    indicator.marks[0].indicator.width = 9;
    assert_eq!(
        snapshot.measure(contents, &indicator).err(),
        Some(ScaleError::InvalidMetrics),
        "an indicator larger than its mark gadget"
    );
    scale.widget().destroy();
    assert_eq!(
        snapshot
            .measure(contents, &metrics(&snapshot))
            .map(|m| m.vertical.minimum()),
        Ok(16),
        "measurement needs only the owned snapshot"
    );
}

#[test]
fn scale_format_providers_digits_and_shared_adjustments_end_with_destruction() {
    let scale = Scale::horizontal_with_range(0.0, 10.0, 0.5).unwrap();
    assert_eq!(scale.format_value(2.5), "2.5");
    scale.set_digits(-7).unwrap();
    assert_eq!(scale.digits(), -1, "digits clamp to GTK's -1..64");
    scale.set_digits(99).unwrap();
    assert_eq!(scale.digits(), 64);
    scale.set_digits(2).unwrap();
    assert_eq!(scale.format_value(2.5), "2.50");
    let log = Log::default();
    let (first, later) = (log.clone(), log.clone());
    let handler = scale.connect_format_value(move |value| {
        first.push(format!("handler {value}"));
        (value > 5.0).then(|| format!("big {value}"))
    });
    scale.connect_format_value_after(move |value| {
        later.push(format!("after {value}"));
        Some(format!("after {value}"))
    });
    assert_eq!(scale.format_value(7.0), "big 7");
    assert_eq!(scale.format_value(1.0), "after 1");
    assert_eq!(
        log.take(),
        ["handler 7", "handler 1", "after 1"],
        "the first non-None result stops the emission"
    );
    assert!(scale.disconnect_format_value(handler));
    assert!(!scale.disconnect_format_value(handler));
    let reentrant = scale.clone();
    scale.set_formatter(move |value| {
        let _ = reentrant.set_value(value / 2.0);
        Some(format!("f{value}"))
    });
    assert_eq!(
        scale.format_value(8.0),
        "f8",
        "the single provider wins over handlers"
    );
    assert_eq!(scale.value(), 4.0, "its reentrant write is retained");
    scale.clear_formatter();
    let shared = scale.adjustment();
    let twin = Scale::horizontal(Some(shared.clone())).unwrap();
    let changes = Log::default();
    let sink = changes.clone();
    twin.connect_changed(move |kind| {
        if *kind == ScaleChangeKind::ValueChanged {
            sink.push("twin value")
        }
    });
    scale.set_value(6.0).unwrap();
    assert_eq!(twin.value(), 6.0, "both scales share one adjustment");
    assert!(changes.len() >= 1);
    scale.widget().destroy();
    assert!(scale.set_digits(3).is_err());
    assert_eq!(
        scale.format_value(1.0),
        "1.00",
        "a destroyed scale formats with defaults"
    );
    log.take();
    changes.take();
    shared.set_value(3.0).unwrap();
    assert_eq!(
        twin.value(),
        3.0,
        "the twin keeps the adjustment after its peer is gone"
    );
    assert_eq!(log.len(), 0, "no handler of the destroyed scale runs");
    twin.widget().destroy();
    shared.set_value(4.0).unwrap();
    assert_eq!(
        changes.len(),
        1,
        "only the live twin observed the earlier change"
    );
}

//! Module: hex_toolkit.tests.verify_hex.h07b.scales
//! Purpose: Verify the Scale input adapter: frame admission, slider capture and drags with a
//! kept grab offset, trough pages, keyboard bindings with focus and orientation, coordinate
//! overflow and target loss.
//! Created: 2026-11-24
//! Architecture: A standalone 110x20 scale with a 10 px slider and no value label, so the
//! slider moves over 100 px for 0..100 and every value follows GTK's trough-minus-slider
//! formula; events are explicit local coordinates and normalized keys.

use crate::hex_h07_support::pixels;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::scale::{Scale, ScaleLayoutInput, ScaleLayoutMetrics, ScaleSize};
use hex_toolkit::scale_input::{
    ScaleInputAdapter, ScaleInputApplicationKind, ScaleInputError, ScaleInputKey,
    ScaleInputOutcome, ScaleTroughAction,
};
use hex_toolkit::widget::WidgetError;
use hex_toolkit::widget_paint::WidgetPaintPadding;

fn metrics() -> ScaleLayoutMetrics {
    ScaleLayoutMetrics {
        slider: ScaleSize {
            width: 10,
            height: 10,
        },
        value: ScaleSize {
            width: 0,
            height: 0,
        },
        highlight_minimum_length: 0,
        mark_separation: 0,
        marks: Vec::new(),
        marks_insets: [WidgetPaintPadding::default(); 2],
    }
}

fn input(bounds: PixelRect) -> ScaleLayoutInput {
    ScaleLayoutInput {
        widget_bounds: bounds,
        range_margin: bounds,
        contents_margin: bounds,
        trough_content: bounds,
    }
}

fn scale() -> Scale {
    let scale = Scale::horizontal_with_range(0.0, 100.0, 1.0).unwrap();
    scale.set_draw_value(false).unwrap();
    scale.set_digits(0).unwrap();
    scale.widget().show().unwrap();
    scale
}

const APPLIED_DRAG: ScaleInputOutcome =
    ScaleInputOutcome::Applied(ScaleInputApplicationKind::PointerDrag);

#[test]
fn scale_drags_keep_their_grab_offset_and_releases_keep_committed_values() {
    let scale = scale();
    let adapter = ScaleInputAdapter::new(&scale);
    assert_eq!(
        adapter.primary_press(5, 10, ScaleTroughAction::Warp),
        Err(ScaleInputError::MissingFrame),
        "no frame, no admission"
    );
    let geometry = adapter
        .install_frame(input(pixels(0, 0, 110, 20)), metrics())
        .unwrap();
    let slider = geometry.slider.unwrap();
    assert_eq!(
        (slider.x(), slider.width()),
        (-5, 10),
        "a scale slider half extends over the trough edge, as gtkrange.c does for scales"
    );
    assert_eq!(
        adapter.primary_press(2, 10, ScaleTroughAction::Warp),
        Ok(ScaleInputOutcome::Captured)
    );
    assert_eq!(scale.value(), 0.0, "a slider press writes nothing");
    assert!(adapter.is_capturing() && adapter.is_focused());
    assert_eq!(
        adapter.primary_press(50, 10, ScaleTroughAction::Warp),
        Err(ScaleInputError::CaptureAlreadyActive)
    );
    assert_eq!(adapter.pointer_move(52, 10), Ok(APPLIED_DRAG));
    assert_eq!(
        scale.value(),
        50.0,
        "the grab offset from the clamped slider start is kept: 0 + (52 - 2)"
    );
    assert_eq!(
        adapter.pointer_move(900, -40),
        Ok(APPLIED_DRAG),
        "drags may leave the widget"
    );
    assert_eq!(scale.value(), 100.0, "the range clamps");
    assert_eq!(adapter.primary_release(), ScaleInputOutcome::Released);
    assert_eq!(adapter.primary_release(), ScaleInputOutcome::Ignored);
    assert_eq!(
        adapter.pointer_move(10, 10),
        Ok(ScaleInputOutcome::Ignored),
        "no drag after release"
    );
    assert_eq!(scale.value(), 100.0);
    assert_eq!(
        adapter.primary_press(3, 10, ScaleTroughAction::Page),
        Ok(ScaleInputOutcome::Applied(
            ScaleInputApplicationKind::TroughPage
        ))
    );
    assert_eq!(scale.value(), 90.0, "one page toward the press");
    assert!(!adapter.is_capturing(), "pages do not capture");
    assert_eq!(
        adapter.primary_press(300, 10, ScaleTroughAction::Page),
        Ok(ScaleInputOutcome::Ignored)
    );
    assert_eq!(
        adapter.primary_press(95, 10, ScaleTroughAction::Warp),
        Ok(ScaleInputOutcome::Captured)
    );
    assert_eq!(adapter.pointer_move(45, 10), Ok(APPLIED_DRAG));
    assert_eq!(scale.value(), 44.0, "slider start 94 + (45 - 95)");
    assert_eq!(
        adapter.key(ScaleInputKey::Escape, false),
        Ok(ScaleInputOutcome::Cancelled)
    );
    assert_eq!(scale.value(), 44.0, "cancelling keeps the committed value");
    assert_eq!(
        adapter.key(ScaleInputKey::Escape, false),
        Ok(ScaleInputOutcome::Ignored)
    );
    // A changed frame ends a drag; an identical one keeps it.
    assert_eq!(
        adapter.primary_press(45, 10, ScaleTroughAction::Warp),
        Ok(ScaleInputOutcome::Captured)
    );
    adapter
        .install_frame(input(pixels(0, 0, 110, 20)), metrics())
        .unwrap();
    assert!(adapter.is_capturing(), "same track boxes keep the drag");
    adapter
        .install_frame(input(pixels(0, 0, 210, 20)), metrics())
        .unwrap();
    assert!(
        !adapter.is_capturing(),
        "different track boxes end the drag"
    );
    assert_eq!(
        adapter.primary_press(90, 10, ScaleTroughAction::Warp),
        Ok(ScaleInputOutcome::Captured)
    );
    adapter.set_focused(false);
    assert!(!adapter.is_capturing(), "losing focus ends the drag");
    let clone = adapter.clone();
    clone.clear_frame();
    assert_eq!(
        adapter.primary_press(85, 10, ScaleTroughAction::Warp),
        Err(ScaleInputError::MissingFrame),
        "clones share one frame"
    );
    scale.widget().destroy();
    let _ = adapter.install_frame(input(pixels(0, 0, 110, 20)), metrics());
    assert_eq!(
        adapter.primary_press(45, 10, ScaleTroughAction::Warp),
        Err(ScaleInputError::Widget(WidgetError::Destroyed))
    );
    assert_eq!(scale.value(), 44.0);
    drop(scale);
    assert_eq!(
        adapter.primary_press(45, 10, ScaleTroughAction::Warp),
        Err(ScaleInputError::TargetDropped)
    );
    assert_eq!(
        adapter.key(ScaleInputKey::Escape, false),
        Ok(ScaleInputOutcome::Ignored)
    );
}

#[test]
fn scale_keys_need_focus_follow_orientation_and_inversion_and_end_drags() {
    let scale = scale();
    let adapter = ScaleInputAdapter::new(&scale);
    adapter
        .install_frame(input(pixels(0, 0, 110, 20)), metrics())
        .unwrap();
    scale.set_value(50.0).unwrap();
    assert_eq!(
        adapter.key(ScaleInputKey::Right, false),
        Ok(ScaleInputOutcome::Ignored),
        "unfocused"
    );
    adapter.set_focused(true);
    let keyboard = Ok(ScaleInputOutcome::Applied(
        ScaleInputApplicationKind::Keyboard,
    ));
    let mut steps = Vec::new();
    for (key, control) in [
        (ScaleInputKey::Right, false),
        (ScaleInputKey::Right, true),
        (ScaleInputKey::Left, false),
        (ScaleInputKey::PageDown, true),
        (ScaleInputKey::Minus, true),
        (ScaleInputKey::Plus, false),
    ] {
        assert_eq!(
            adapter.key(key, control),
            keyboard,
            "{key:?} control {control}"
        );
        steps.push(scale.value());
    }
    assert_eq!(steps, [51.0, 61.0, 60.0, 70.0, 60.0, 61.0]);
    assert_eq!(
        adapter.key(ScaleInputKey::Home, true),
        Ok(ScaleInputOutcome::Ignored),
        "no Control+Home binding"
    );
    scale.set_inverted(true);
    adapter.key(ScaleInputKey::Right, false).unwrap();
    assert_eq!(scale.value(), 60.0, "inversion flips visual keys");
    adapter.key(ScaleInputKey::Plus, false).unwrap();
    assert_eq!(scale.value(), 61.0, "logical keys ignore inversion");
    scale.set_inverted(false);
    scale.set_orientation(BoxOrientation::Vertical);
    let vertical = pixels(0, 0, 20, 110);
    adapter.install_frame(input(vertical), metrics()).unwrap();
    adapter.key(ScaleInputKey::Down, false).unwrap();
    assert_eq!(
        scale.value(),
        62.0,
        "down moves toward the bottom, the upper end"
    );
    adapter.key(ScaleInputKey::End, false).unwrap();
    assert_eq!(scale.value(), 100.0);
    adapter.key(ScaleInputKey::Home, false).unwrap();
    assert_eq!(scale.value(), 0.0);
    // Vertical drags use the y axis.
    assert_eq!(
        adapter.primary_press(10, 4, ScaleTroughAction::Warp),
        Ok(ScaleInputOutcome::Captured)
    );
    assert_eq!(adapter.pointer_move(500, 54), Ok(APPLIED_DRAG));
    assert_eq!(scale.value(), 50.0);
    assert_eq!(adapter.key(ScaleInputKey::Up, false), keyboard);
    assert!(
        !adapter.is_capturing(),
        "keyboard movement ends the drag first"
    );
    assert_eq!(scale.value(), 49.0);
    scale.widget().set_sensitive(false).unwrap();
    assert!(matches!(
        adapter.key(ScaleInputKey::Up, false),
        Err(ScaleInputError::Widget(_))
    ));
    assert_eq!(
        scale.value(),
        49.0,
        "insensitive scales refuse before dispatch"
    );
    scale.widget().set_sensitive(true).unwrap();
    // Coordinates that cannot be made local are refused before any write.
    adapter
        .install_frame(input(pixels(10, 10, 20, 110)), metrics())
        .unwrap();
    assert_eq!(
        adapter.primary_press(i64::MIN, 0, ScaleTroughAction::Warp),
        Ok(ScaleInputOutcome::Ignored)
    );
    scale.set_value(0.0).unwrap();
    assert_eq!(
        adapter.primary_press(20, 12, ScaleTroughAction::Warp),
        Ok(ScaleInputOutcome::Captured)
    );
    assert_eq!(
        adapter.pointer_move(0, i64::MIN),
        Err(ScaleInputError::ArithmeticOverflow)
    );
    assert_eq!(scale.value(), 0.0);
    assert!(adapter.is_capturing(), "a refused move keeps the drag");
    scale.widget().destroy();
}

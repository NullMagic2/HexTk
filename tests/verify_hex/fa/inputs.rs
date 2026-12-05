//! Module: hex_toolkit.tests.verify_hex.fa.inputs
//! Purpose: Verify viewport scroll bindings under axis invalidation, shared editable buffer
//! deletion lifecycles, combo Entry traversal boundaries, Scale format and drag reentry, spin
//! input hook boundaries, atomic tree filter refilters and Entry display capture boundaries.
//! Created: 2026-12-02
//! Architecture: Each scenario drives the public widget API with caller events and records
//! callbacks in a Log; reentrant callbacks mutate or destroy their own source mid-dispatch and
//! the test checks which committed effects survive, as the contracts require.

use crate::hex_h06b_support::{BLACK, dejavu, raster, text_style};
use crate::hex_h07_support::{Log, leaf, owned, pixels, rect};
use hex_toolkit::combo_box::{ComboBoxError, ComboBoxModel};
use hex_toolkit::editable::{EditableBuffer, EditableError, EditableModel};
use hex_toolkit::entry::{Entry, EntryDisplayKind};
use hex_toolkit::list_model::ListModel;
use hex_toolkit::scale::{Scale, ScaleChangeKind, ScaleLayoutInput, ScaleLayoutMetrics, ScaleSize};
use hex_toolkit::scale_input::{
    ScaleInputAdapter, ScaleInputApplicationKind, ScaleInputError, ScaleInputOutcome,
    ScaleTroughAction,
};
use hex_toolkit::scroll_event::{
    ScrollEvent, ScrollEventController, ScrollEventFlags, ScrollInput,
};
use hex_toolkit::spin_button::{SpinButton, SpinButtonInput, SpinButtonUpdatePolicy};
use hex_toolkit::tree_model::{TreeModel, TreeRowSnapshot};
use hex_toolkit::tree_model_filter::TreeModelFilter;
use hex_toolkit::vector_path::FlattenOptions;
use hex_toolkit::viewport::{Viewport, ViewportScrollEventUnits, ViewportScrollUnit};
use hex_toolkit::widget::WidgetError;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::widget_paint::{WidgetPaintPadding, WidgetPaintSnapshot};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const MS: u64 = 1_000_000;

fn smooth(dx: f64, dy: f64, at_ms: u64) -> ScrollEvent {
    ScrollEvent {
        input: ScrollInput::Smooth {
            dx,
            dy,
            sequence_capable: true,
            stop: false,
        },
        timestamp_ns: at_ms * MS,
    }
}

/// A shown 100x50 viewport over a 300x200 leaf with a two-axis logical binding.
fn bound_viewport() -> (
    Viewport,
    ScrollEventController,
    hex_toolkit::viewport::ViewportScrollBinding,
) {
    let viewport = Viewport::new(None, None);
    viewport.widget().show().unwrap();
    viewport
        .set_child(Some(owned(&leaf("content", 300, 200))))
        .unwrap();
    viewport
        .widget()
        .size_allocate(rect(0, 0, 100, 50))
        .unwrap();
    let controller =
        ScrollEventController::new(&viewport.widget(), ScrollEventFlags::BOTH_AXES).unwrap();
    let units = ViewportScrollEventUnits {
        smooth: ViewportScrollUnit::Logical,
        discrete: ViewportScrollUnit::Steps,
    };
    let binding = viewport.bind_scroll_events(&controller, units).unwrap();
    (viewport, controller, binding)
}

/// Counts consumer calls that the binding left unconsumed (later consumers run only then).
fn unconsumed(controller: &ScrollEventController) -> Rc<Cell<u32>> {
    let count = Rc::new(Cell::new(0));
    let counter = count.clone();
    controller.connect_consumer(move |_| {
        counter.set(counter.get() + 1);
        false
    });
    count
}

#[test]
fn viewport_bindings_commit_horizontal_then_vertical_from_one_delta() {
    let (viewport, controller, _binding) = bound_viewport();
    let log = Log::default();
    for (name, adjustment) in [("h", viewport.hadjustment()), ("v", viewport.vadjustment())] {
        let sink = log.clone();
        adjustment
            .connect_value_changed(move |numbers| sink.push(format!("{name} {}", numbers.value)));
    }
    let missed = unconsumed(&controller);
    controller.handle(smooth(10.0, 20.0, 1)).unwrap();
    assert_eq!(
        log.take(),
        ["h 10", "v 20"],
        "horizontal commits before vertical"
    );
    assert_eq!(missed.get(), 0, "a moving delta is consumed");
    controller.handle(smooth(0.0, 5.0, 2)).unwrap();
    assert_eq!(log.take(), ["v 25"], "a zero axis is skipped");
    viewport.widget().destroy();
}

#[test]
fn viewport_bindings_keep_earlier_axis_effects_and_suppress_later_axes_after_invalidation() {
    let (viewport, controller, _binding) = bound_viewport();
    let missed = unconsumed(&controller);
    viewport
        .scroll_to(
            hex_toolkit::widget_layout::WidgetLayoutAxis::Horizontal,
            1e6,
        )
        .unwrap();
    assert_eq!(viewport.hadjustment().get_value(), 200.0);
    controller.handle(smooth(5.0, 5.0, 1)).unwrap();
    assert_eq!(
        (
            viewport.hadjustment().get_value(),
            viewport.vadjustment().get_value()
        ),
        (200.0, 5.0),
        "a clamped horizontal axis keeps the vertical effect"
    );
    assert_eq!(missed.get(), 0);
    let weak = viewport.downgrade();
    let fired = Rc::new(Cell::new(false));
    let once = fired.clone();
    viewport.hadjustment().connect_value_changed(move |_| {
        if !once.replace(true) {
            weak.upgrade()
                .unwrap()
                .widget()
                .set_sensitive(false)
                .unwrap();
        }
    });
    controller.handle(smooth(-10.0, 10.0, 2)).unwrap();
    assert!(fired.get());
    assert_eq!(
        (
            viewport.hadjustment().get_value(),
            viewport.vadjustment().get_value()
        ),
        (190.0, 5.0),
        "the horizontal commit stays; the invalidated vertical axis is suppressed"
    );
    assert!(
        viewport.take_class_error().is_some(),
        "the suppressed axis error is retained for the owner"
    );
    assert_eq!(missed.get(), 0, "the delta that moved an axis was consumed");
    viewport.widget().destroy();
}

#[test]
fn viewport_bindings_end_with_the_viewport_or_an_explicit_disconnect() {
    let (viewport, controller, mut binding) = bound_viewport();
    let missed = unconsumed(&controller);
    viewport.widget().set_sensitive(false).unwrap();
    assert_eq!(
        controller.handle(smooth(3.0, 3.0, 1)).err(),
        Some(hex_toolkit::scroll_event::ScrollEventError::Widget(
            WidgetError::Insensitive
        )),
        "an insensitive viewport's controller refuses the event"
    );
    assert_eq!(missed.get(), 0);
    viewport.widget().set_sensitive(true).unwrap();
    assert!(binding.disconnect());
    assert!(!binding.disconnect(), "disconnection is once-only");
    controller.handle(smooth(3.0, 3.0, 2)).unwrap();
    assert_eq!(viewport.hadjustment().get_value(), 0.0);
    assert_eq!(
        missed.get(),
        1,
        "without the binding the delta reaches later consumers"
    );
    let (other, other_controller, other_binding) = bound_viewport();
    let hadjustment = other.hadjustment();
    other.widget().destroy();
    drop(other);
    let _ = other_controller.handle(smooth(3.0, 3.0, 3));
    assert_eq!(
        hadjustment.get_value(),
        0.0,
        "a destroyed viewport scrolls nothing"
    );
    drop(other_controller);
    drop(other_binding);
    viewport.widget().destroy();
}

#[test]
fn shared_buffer_deletions_reach_every_model_reenter_and_outlive_their_models() {
    let buffer = EditableBuffer::new("abcdef").unwrap();
    let first = EditableModel::new_with_buffer(&buffer).unwrap();
    let second = EditableModel::new_with_buffer(&buffer).unwrap();
    let log = Log::default();
    let sink = log.clone();
    let nested = buffer.downgrade();
    let once = Rc::new(Cell::new(false));
    let guard = once.clone();
    buffer.connect_deleted_text(move |deleted| {
        sink.push(format!(
            "deleted {}+{}",
            deleted.position, deleted.characters
        ));
        if !guard.replace(true) {
            nested.upgrade().unwrap().delete_text(0, Some(1)).unwrap();
        }
    });
    assert_eq!(buffer.delete_text(1, Some(3)), Ok(2));
    assert_eq!(
        log.take(),
        ["deleted 1+2", "deleted 0+1"],
        "a reentrant deletion runs inside the outer emission"
    );
    assert_eq!((first.text(), second.text()), ("def".into(), "def".into()));
    let weak = first.downgrade();
    drop(first);
    drop(second);
    assert!(weak.upgrade().is_none());
    assert_eq!(
        buffer.delete_text(1, None),
        Ok(2),
        "None deletes the remainder"
    );
    assert_eq!(buffer.text(), "d");
    assert_eq!(
        buffer.delete_text(9, None),
        Ok(0),
        "a start past the end clamps to nothing"
    );
    assert_eq!(
        buffer.delete_text(1, Some(0)),
        Err(EditableError::InvertedRange)
    );
    assert_eq!(buffer.delete_text(0, Some(99)), Ok(1));
    assert_eq!(buffer.delete_text(0, None), Ok(0));
    assert_eq!(
        log.take(),
        ["deleted 1+2", "deleted 0+1"],
        "empty deletions emit nothing"
    );
    let weak_buffer = buffer.downgrade();
    drop(buffer);
    assert!(
        weak_buffer.upgrade().is_none(),
        "handlers hold the buffer only weakly"
    );
}

fn rows() -> ListModel<&'static str> {
    let model = ListModel::new();
    model.append("one").ok().unwrap();
    model
}

#[test]
fn combo_traversal_exposes_only_its_adopted_entry_and_refuses_foreign_or_dead_entries() {
    let plain = ComboBoxModel::new(rows()).unwrap();
    let body = OwnedWidget::new(plain.clone());
    assert!(
        body.children().unwrap().is_empty(),
        "no entry, no public child"
    );
    plain.widget().show_all().unwrap();
    let held = Entry::new("held").unwrap();
    let parent = WidgetBox::new(hex_toolkit::box_layout::BoxOrientation::Horizontal, 0);
    parent.add(OwnedWidget::new(held.clone())).unwrap();
    assert!(matches!(
        ComboBoxModel::new_with_entry(rows(), held.clone()),
        Err(ComboBoxError::Widget(WidgetError::AlreadyParented))
    ));
    assert!(
        held.widget().container_parent().is_some(),
        "the refusal leaves it parented"
    );
    let dead = Entry::new("dead").unwrap();
    dead.widget().destroy();
    assert!(ComboBoxModel::new_with_entry(rows(), dead).is_err());
    let entry = Entry::new("typed").unwrap();
    entry.widget().set_no_show_all(true).unwrap();
    let combo = ComboBoxModel::new_with_entry(rows(), entry.clone()).unwrap();
    combo.widget().show_all().unwrap();
    assert!(
        !entry.widget().is_visible(),
        "show_all respects the entry's no-show-all"
    );
    let body = OwnedWidget::new(combo.clone());
    let children = body.children().unwrap();
    assert_eq!(children.len(), 1);
    let adopted = children[0]
        .downcast_ref::<Entry>()
        .expect("the child is the Entry");
    adopted.set_text("shared").unwrap();
    assert_eq!(
        entry.get_text().unwrap(),
        "shared",
        "the same adopted Entry state"
    );
    let visits = Rc::new(Cell::new(0));
    let count = visits.clone();
    let doomed = combo.clone();
    body.foreach(move |child| {
        count.set(count.get() + 1);
        doomed.widget().destroy();
        assert!(
            child.widget_state().is_destroyed(),
            "the snapshot child died with the combo"
        );
    })
    .unwrap();
    assert_eq!(
        visits.get(),
        1,
        "the foreach snapshot is visited exactly once"
    );
    plain.widget().destroy();
}

#[test]
fn scale_format_phases_keep_empty_text_stops_and_reentrant_replacement() {
    let scale = Scale::horizontal_with_range(0.0, 10.0, 1.0).unwrap();
    scale.set_digits(1).unwrap();
    let handler = scale.connect_format_value(|_| Some(String::new()));
    assert_eq!(scale.format_value(2.0), "", "empty text is an answer");
    assert!(scale.disconnect_format_value(handler));
    let stopper = scale.clone();
    let stop = scale.connect_format_value(move |_| {
        assert!(stopper.stop_format_value_emission());
        None
    });
    scale.connect_format_value_after(|_| Some("after".into()));
    assert_eq!(
        scale.format_value(2.0),
        "2.0",
        "a stopped emission falls back to digits"
    );
    assert!(
        !scale.stop_format_value_emission(),
        "no emission is running"
    );
    assert!(scale.disconnect_format_value(stop));
    let replacing = scale.clone();
    scale.set_formatter(move |value| {
        replacing.set_formatter(|value| Some(format!("second {value}")));
        Some(format!("first {value}"))
    });
    assert_eq!(
        scale.format_value(3.0),
        "first 3",
        "the running formatter answers"
    );
    assert_eq!(
        scale.format_value(3.0),
        "second 3",
        "its replacement serves later calls"
    );
    let doomed = scale.clone();
    let marker = Rc::new(());
    let held = marker.clone();
    scale.set_formatter(move |value| {
        let _ = &held;
        doomed.widget().destroy();
        Some(format!("last {value}"))
    });
    assert_eq!(
        scale.format_value(4.0),
        "last 4",
        "destruction keeps the answer"
    );
    assert!(scale.widget().is_destroyed());
    assert_eq!(
        Rc::strong_count(&marker),
        1,
        "destruction releases the formatter and its captures"
    );
    assert_eq!(
        scale.format_value(4.0),
        "4.0",
        "a destroyed scale formats with defaults"
    );
}

fn scale_metrics() -> ScaleLayoutMetrics {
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

fn scale_input() -> ScaleLayoutInput {
    let bounds = pixels(0, 0, 110, 20);
    ScaleLayoutInput {
        widget_bounds: bounds,
        range_margin: bounds,
        contents_margin: bounds,
        trough_content: bounds,
    }
}

#[test]
fn scale_drag_dispatch_keeps_callback_effects_and_reads_fresh_state_next_time() {
    let scale = Scale::horizontal_with_range(0.0, 100.0, 1.0).unwrap();
    scale.set_draw_value(false).unwrap();
    scale.set_digits(0).unwrap();
    scale.widget().show().unwrap();
    let adapter = ScaleInputAdapter::new(&scale);
    adapter
        .install_frame(scale_input(), scale_metrics())
        .unwrap();
    assert_eq!(
        adapter.primary_press(2, 10, ScaleTroughAction::Warp),
        Ok(ScaleInputOutcome::Captured)
    );
    let weak = scale.downgrade();
    let fired = Rc::new(Cell::new(false));
    let once = fired.clone();
    scale.connect_changed(move |kind| {
        if *kind == ScaleChangeKind::ValueChanged && !once.replace(true) {
            weak.upgrade().unwrap().set_value(10.0).unwrap();
        }
    });
    let drag = ScaleInputOutcome::Applied(ScaleInputApplicationKind::PointerDrag);
    assert_eq!(adapter.pointer_move(52, 10), Ok(drag));
    assert_eq!(
        scale.value(),
        10.0,
        "the callback's later write is kept, not discarded"
    );
    assert!(adapter.is_capturing(), "the drag survives its callback");
    assert_eq!(adapter.pointer_move(62, 10), Ok(drag));
    assert_eq!(
        scale.value(),
        60.0,
        "the next move recomputes from the kept grab offset"
    );
    let hider = scale.downgrade();
    let hide = Rc::new(Cell::new(false));
    let armed = hide.clone();
    scale.connect_changed(move |kind| {
        if *kind == ScaleChangeKind::ValueChanged && !armed.replace(true) {
            hider.upgrade().unwrap().widget().hide().unwrap();
        }
    });
    assert_eq!(
        adapter.pointer_move(72, 10),
        Ok(drag),
        "the hiding dispatch completes"
    );
    assert_eq!(scale.value(), 70.0);
    assert_eq!(
        adapter.pointer_move(82, 10),
        Err(ScaleInputError::Widget(WidgetError::Hidden)),
        "the next dispatch sees the fresh hidden state"
    );
    assert_eq!(scale.value(), 70.0);
    scale.widget().destroy();
}

#[test]
fn spin_input_hooks_keep_nan_output_clamp_infinity_and_survive_replacement() {
    let spin = SpinButton::with_range(0.0, 10.0, 1.0).unwrap();
    spin.widget().show().unwrap();
    spin.set_value(4.0).unwrap();
    let text = || spin.entry().get_text().unwrap();
    spin.set_input_hook(|_| SpinButtonInput::Value(f64::NAN))
        .unwrap();
    spin.entry().set_text("7").unwrap();
    spin.update().unwrap();
    assert_eq!(
        (spin.value(), text()),
        (4.0, "4".into()),
        "NaN only refreshes the output"
    );
    spin.set_input_hook(|_| SpinButtonInput::Value(f64::INFINITY))
        .unwrap();
    spin.update().unwrap();
    assert_eq!(spin.value(), 10.0, "infinity clamps to the upper bound");
    spin.set_update_policy(SpinButtonUpdatePolicy::IfValid)
        .unwrap();
    spin.set_input_hook(|_| SpinButtonInput::Invalid(2.0))
        .unwrap();
    spin.entry().set_text("2x").unwrap();
    spin.update().unwrap();
    assert_eq!(
        (spin.value(), text()),
        (10.0, "10".into()),
        "IfValid restores the output"
    );
    spin.set_update_policy(SpinButtonUpdatePolicy::Always)
        .unwrap();
    spin.update().unwrap();
    assert_eq!(spin.value(), 2.0, "Always applies the supplied prefix");
    let calls = Rc::new(Cell::new(0));
    let counter = calls.clone();
    let replacing = spin.clone();
    spin.set_input_hook(move |_| {
        counter.set(counter.get() + 1);
        replacing.clear_input_hook().unwrap();
        SpinButtonInput::Value(3.0)
    })
    .unwrap();
    spin.update().unwrap();
    assert_eq!(
        (spin.value(), calls.get()),
        (3.0, 1),
        "the running hook still answers"
    );
    spin.entry().set_text("6").unwrap();
    spin.update().unwrap();
    assert_eq!(
        (spin.value(), calls.get()),
        (6.0, 1),
        "the cleared hook is gone"
    );
    let handled = spin.connect_input(|_| SpinButtonInput::Value(8.0));
    spin.set_input_hook(|_| SpinButtonInput::Value(1.0))
        .unwrap();
    spin.update().unwrap();
    assert_eq!(spin.value(), 8.0, "connected handlers precede the hook");
    assert!(spin.disconnect_input(handled));
    let doomed = spin.clone();
    spin.set_input_hook(move |_| {
        doomed.widget().destroy();
        SpinButtonInput::Value(5.0)
    })
    .unwrap();
    assert!(
        spin.update().is_err(),
        "a hook that destroys its spin cannot commit"
    );
    assert!(spin.widget().is_destroyed());
    assert!(spin.update().is_err());
}

#[test]
fn refilters_commit_one_atomic_projection_even_when_rows_vanish_mid_pass() {
    let source = TreeModel::new();
    assert!(
        TreeModelFilter::new(&source, None, |_: &TreeRowSnapshot<&'static str>| true)
            .unwrap()
            .refilter()
            .is_ok(),
        "an empty source refilters to nothing"
    );
    let a = source.append(None, "a").unwrap();
    source.append(None, "b").unwrap();
    let c = source.append(None, "c").unwrap();
    let hidden = Rc::new(RefCell::new(Vec::<&str>::new()));
    let rule = hidden.clone();
    let remover = Rc::new(RefCell::new(None::<TreeModel<&'static str>>));
    let removing = remover.clone();
    let filter = TreeModelFilter::new(&source, None, move |row: &TreeRowSnapshot<&'static str>| {
        if *row.value == "a" {
            if let Some(source) = removing.borrow_mut().take() {
                source.remove(c).unwrap();
            }
        }
        !rule.borrow().contains(&*row.value)
    })
    .unwrap();
    let before = filter.snapshot().unwrap();
    assert_eq!(before.len(), 3);
    let commits = Log::default();
    let sink = commits.clone();
    filter.connect_changed(move |change| {
        sink.push(format!("{}->{}", change.before.len(), change.after.len()));
    });
    filter.refilter().unwrap();
    assert!(
        commits.take().is_empty(),
        "an unchanged projection publishes nothing"
    );
    *hidden.borrow_mut() = vec!["b"];
    filter.refilter().unwrap();
    assert_eq!(
        commits.take(),
        ["3->2"],
        "one complete commit for the whole pass"
    );
    *hidden.borrow_mut() = vec!["a", "b"];
    *remover.borrow_mut() = Some(source.clone());
    filter.refilter().unwrap();
    let published = commits.take();
    assert_eq!(
        published,
        ["2->1", "2->0"],
        "the mid-pass removal commits on its own, then the pass commits its complete projection \
         measured from the projection it started with"
    );
    let after = filter.snapshot().unwrap();
    assert_eq!(after.len(), 0, "c vanished mid-pass and a, b are hidden");
    assert_eq!(before.len(), 3, "earlier snapshots are immutable");
    hidden.borrow_mut().clear();
    filter.refilter().unwrap();
    assert_eq!(filter.snapshot().unwrap().len(), 2);
    let rooted =
        TreeModelFilter::new(&source, Some(a), |_: &TreeRowSnapshot<&'static str>| true).unwrap();
    source.remove(a).unwrap();
    assert!(
        rooted.refilter().is_ok(),
        "a vanished virtual root refilters to nothing"
    );
    let missing = rooted.snapshot().unwrap();
    assert!(missing.root_missing() && missing.is_empty());
}

fn display(entry: &Entry, focused: bool, direction: WidgetLayoutDirection) -> WidgetPaintSnapshot {
    WidgetPaintSnapshot::capture_entry_with_context(
        entry,
        pixels(0, 0, 200, 44),
        focused,
        direction,
    )
    .unwrap()
}

#[test]
fn entry_display_captures_choose_placeholders_masks_and_mirrored_alignment() {
    let entry = Entry::new("").unwrap();
    entry.widget().set_visible(true).unwrap();
    entry.set_visibility(false);
    entry.set_placeholder_text(Some("hint")).unwrap();
    let ltr = WidgetLayoutDirection::LeftToRight;
    let unfocused = display(&entry, false, ltr);
    assert_eq!(
        unfocused.entry().unwrap().kind,
        EntryDisplayKind::Placeholder
    );
    assert_eq!(
        unfocused.display_text(),
        "hint",
        "an obscured empty entry shows its hint"
    );
    let focused = display(&entry, true, ltr);
    assert_ne!(focused.entry().unwrap().kind, EntryDisplayKind::Placeholder);
    assert_eq!(focused.display_text(), "", "focus hides the placeholder");
    entry.set_text("secret").unwrap();
    let masked = display(&entry, false, ltr);
    assert_eq!(masked.entry().unwrap().kind, EntryDisplayKind::Masked);
    let mask = entry.get_invisible_char();
    assert_eq!(
        masked.display_text(),
        mask.to_string().repeat(6),
        "never the cleartext"
    );
    entry.set_visibility(true);
    entry.set_text("l").unwrap();
    entry.set_alignment(0.0).unwrap();
    let ink_start = |direction| {
        let paint = display(&entry, false, direction)
            .paint(dejavu(), text_style(BLACK), FlattenOptions::default())
            .unwrap();
        let surface = raster(&paint, 200, 44);
        (0..200)
            .find(|x| (0..44).any(|y| surface.pixel(*x, y) == Some(BLACK)))
            .unwrap()
    };
    let rtl = display(&entry, false, WidgetLayoutDirection::RightToLeft);
    assert_eq!(
        rtl.entry().unwrap().xalign,
        0.0,
        "the stored alignment is kept unmirrored"
    );
    assert!(
        ink_start(ltr) < 100 && ink_start(WidgetLayoutDirection::RightToLeft) > 100,
        "RTL mirrors the stored start alignment to the right edge"
    );
    entry.widget().destroy();
}

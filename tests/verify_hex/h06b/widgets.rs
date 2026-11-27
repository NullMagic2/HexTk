//! Module: hex_toolkit.tests.verify_hex.h06b.widgets
//! Purpose: Prove base layout commits, Label selection actions and text extraction, Label
//! width requests, and Button alignment, relief and caption histories through their whole
//! lifecycle, including equal writes, reentrant callbacks and destroyed widgets.
//! Created: 2026-11-24
//! Architecture: Real widgets are mutated through public setters while typed callbacks read
//! the committed state back from inside the callback, so every assertion proves the commit
//! precedes the callback; destroyed widgets must refuse and deliver nothing.

use crate::hex_h06b_support::Log;
use hex_toolkit::widget::{
    Button, ButtonAlignmentAxis, ButtonAlignmentError, ButtonRelief, Label, LabelPolicyError,
    LabelSelectionAction, LabelWidthMetrics, WidgetChange, WidgetError,
};
use std::cell::RefCell;
use std::rc::Rc;

#[test]
fn layout_policy_commits_before_callbacks_dedupes_equal_writes_and_ends_at_destroy() {
    let label = Label::new("x");
    let widget = label.widget();
    let log = Log::default();
    let reader = widget.clone();
    let sink = log.clone();
    let handler = widget
        .connect_changed(move |change| {
            if let WidgetChange::Layout(change) = change {
                sink.push(format!(
                    "{}->{} committed={}",
                    change.previous.margins().left,
                    change.current.margins().left,
                    reader.layout_properties().margins().left
                ));
            }
        })
        .unwrap();
    widget.set_margin_left(4).unwrap();
    widget.set_margin_left(4).unwrap();
    widget.set_margin_top(2).unwrap();
    assert_eq!(
        log.take(),
        ["0->4 committed=4", "4->4 committed=4"],
        "the equal write is skipped; the top change still reports left 4"
    );
    // gtk_widget_set_margin_start only guards the upper bound; the i16 domain is the guard.
    widget.set_margin_start(-1).unwrap();
    assert_eq!(widget.margin_start(), -1);
    assert_eq!(
        log.take(),
        ["4->-1 committed=-1"],
        "start is left in left-to-right"
    );
    widget.set_margin_start(i16::MAX).unwrap();
    assert_eq!(widget.margin_start(), i16::MAX);
    log.take();
    let nested = Rc::new(RefCell::new(Vec::new()));
    let inner = widget.clone();
    let order = nested.clone();
    let reentrant = widget
        .connect_changed(move |change| {
            if let WidgetChange::Layout(change) = change {
                order.borrow_mut().push(change.current.margins().bottom);
                if change.current.margins().bottom == 1 {
                    inner.set_margin_bottom(9).unwrap();
                }
            }
        })
        .unwrap();
    widget.set_margin_bottom(1).unwrap();
    assert_eq!(
        *nested.borrow(),
        [1, 9],
        "a nested commit runs after the outer one"
    );
    assert_eq!(widget.layout_properties().margins().bottom, 9);
    log.take();
    assert!(widget.disconnect_changed(reentrant));
    let kept = widget.layout_properties();
    widget.destroy();
    assert_eq!(
        widget.set_margin_left(7),
        Err(WidgetError::Destroyed.into())
    );
    assert_eq!(
        widget.layout_properties(),
        kept,
        "a destroyed widget keeps its last layout"
    );
    assert!(log.take().is_empty(), "nothing is delivered after destroy");
    let _ = handler;
}

#[test]
fn label_selection_actions_commit_endpoints_before_changed_only_callbacks() {
    let label = Label::new("h\u{e9}llo");
    label.set_selectable(true).unwrap();
    let log = Log::default();
    let sink = log.clone();
    let reader = label.clone();
    label.connect_changed(move |change| {
        let (before, after) = (change.before.selection, change.after.selection);
        if before != after {
            sink.push(format!(
                "{}..{}->{}..{} live={:?}",
                before.anchor,
                before.cursor,
                after.anchor,
                after.cursor,
                reader.selection_bounds()
            ));
        }
    });
    label
        .selection_action(LabelSelectionAction::SelectAll)
        .unwrap();
    label
        .selection_action(LabelSelectionAction::SelectAll)
        .unwrap();
    assert_eq!(
        log.take(),
        ["0..0->0..5 live=Some(0..5)"],
        "equal selections stay silent"
    );
    assert_eq!(
        label.selected_text().unwrap().as_deref(),
        Some("h\u{e9}llo")
    );
    label
        .selection_action(LabelSelectionAction::Move {
            count: -1,
            extend: false,
        })
        .unwrap();
    assert_eq!(
        label.selection_bounds(),
        None,
        "a plain move collapses to the start"
    );
    assert_eq!(label.cursor_position(), 0);
    label
        .selection_action(LabelSelectionAction::Move {
            count: 2,
            extend: true,
        })
        .unwrap();
    assert_eq!(label.selected_text().unwrap().as_deref(), Some("h\u{e9}"));
    label
        .selection_action(LabelSelectionAction::End { extend: true })
        .unwrap();
    assert_eq!(
        label.selection_bounds(),
        Some(0..5),
        "the anchor stays at 0"
    );
    label.select_region(4, 1).unwrap();
    assert_eq!(
        (label.selection_bound(), label.cursor_position()),
        (4, 1),
        "directional endpoints are kept"
    );
    assert_eq!(
        label.selected_text().unwrap().as_deref(),
        Some("\u{e9}ll"),
        "extraction normalizes the byte range of scalars 1..4"
    );
    label.select_region(-1, 99).unwrap();
    assert_eq!(
        label.selection_bounds(),
        None,
        "out-of-range offsets clamp to the end"
    );
    label
        .selection_action(LabelSelectionAction::Move {
            count: i32::MIN,
            extend: true,
        })
        .unwrap();
    assert_eq!(label.selection_bounds(), Some(0..5), "huge moves saturate");
    log.take();
    label.set_text("h\u{e9}llo").unwrap();
    assert_eq!(
        label.selection_bounds(),
        Some(0..5),
        "equal display text keeps endpoints"
    );
    label.set_text("other").unwrap();
    assert_eq!(
        label.selection_bounds(),
        None,
        "new display text clears endpoints"
    );
    assert_eq!(
        log.take().len(),
        1,
        "one changed commit for the reconciliation"
    );
    label.select_region(0, 2).unwrap();
    label.set_selectable(false).unwrap();
    assert_eq!(
        label.selected_text().unwrap(),
        None,
        "disabling clears the selection"
    );
    label
        .selection_action(LabelSelectionAction::SelectAll)
        .unwrap();
    assert_eq!(
        label.selection_bounds(),
        None,
        "nonselectable actions do nothing"
    );
    label.set_selectable(true).unwrap();
    label.select_region(1, 3).unwrap();
    log.take();
    label.widget().destroy();
    let refused = label.selection_action(LabelSelectionAction::SelectAll);
    assert_eq!(
        refused,
        Err(LabelPolicyError::Widget(WidgetError::Destroyed))
    );
    assert!(label.select_region(0, 1).is_err());
    assert!(log.take().is_empty());
    assert_eq!(
        label.selected_text().unwrap().as_deref(),
        Some("th"),
        "the destroyed label keeps its last selection"
    );
}

#[test]
fn label_width_requests_query_the_provider_in_source_order_and_refuse_bad_metrics() {
    let label = Label::new("words words words");
    let metrics = LabelWidthMetrics {
        approximate_character_width: 8.0,
        approximate_digit_width: 7.5,
    };
    let queries = RefCell::new(Vec::new());
    let provider = |width: Option<f64>| -> Result<f64, ()> {
        queries.borrow_mut().push(width);
        Ok(width.map_or(170.0, |width| width.max(50.0)))
    };
    let plain = label.horizontal_request(metrics, provider).unwrap();
    assert_eq!((plain.minimum(), plain.natural()), (170, 170));
    assert_eq!(*queries.borrow(), [None], "unwrapped labels measure once");
    queries.borrow_mut().clear();
    label.set_line_wrap(true).unwrap();
    label.set_width_chars(3).unwrap();
    label.set_max_width_chars(10).unwrap();
    let wrapped = label.horizontal_request(metrics, provider).unwrap();
    assert_eq!(
        *queries.borrow(),
        [None, Some(24.0), Some(80.0)],
        "unconstrained, smallest at width-chars, then natural capped at max-width-chars"
    );
    assert_eq!((wrapped.minimum(), wrapped.natural()), (50, 80));
    for bad in [f64::NAN, -1.0, f64::INFINITY] {
        let metrics = LabelWidthMetrics {
            approximate_character_width: bad,
            approximate_digit_width: 1.0,
        };
        assert!(
            label.horizontal_request(metrics, provider).is_err(),
            "{bad}"
        );
    }
    let negative = label.horizontal_request(metrics, |_| Ok::<f64, ()>(-3.0));
    assert!(negative.is_err(), "negative widths refuse");
    let failing = label.horizontal_request(metrics, |_| Err::<f64, &str>("provider"));
    assert!(failing.is_err(), "provider errors stay owned");
    let huge = label.horizontal_request(metrics, |_| Ok::<f64, ()>(1e300));
    assert!(huge.is_err(), "overflowing requests refuse");
}

#[test]
fn button_alignment_commits_both_axes_before_unconditional_y_then_x_observers() {
    let button = Button::new("b");
    let log = Log::default();
    let sink = log.clone();
    let reader = button.clone();
    let handler = button
        .connect_alignment_changed(move |change| {
            sink.push(format!(
                "{:?} {}->{} now={:?}",
                change.axis,
                change.previous,
                change.current,
                reader.alignment()
            ));
        })
        .unwrap();
    button.set_alignment(0.25, 0.75).unwrap();
    assert_eq!(
        log.take(),
        [
            "Y 0.5->0.75 now=(0.25, 0.75)",
            "X 0.5->0.25 now=(0.25, 0.75)"
        ],
        "both axes commit first; GLib thaws Y before X"
    );
    button.set_alignment(0.25, 0.75).unwrap();
    assert_eq!(
        log.take().len(),
        2,
        "equal writes notify both axes, as GTK does"
    );
    button.set_alignment(2.0, -1.0).unwrap();
    assert_eq!(
        button.alignment(),
        (2.0, -1.0),
        "the direct setter keeps literal values"
    );
    button.set_xalign(3.0).unwrap();
    assert_eq!(button.xalign(), 1.0, "the property setter clamps");
    log.take();
    assert_eq!(
        button.set_alignment(f32::NAN, 0.0),
        Err(ButtonAlignmentError::NonFinite {
            axis: ButtonAlignmentAxis::X
        })
    );
    assert_eq!(
        button.set_alignment(0.0, f32::INFINITY),
        Err(ButtonAlignmentError::NonFinite {
            axis: ButtonAlignmentAxis::Y
        })
    );
    assert!(
        log.take().is_empty(),
        "refused writes change and deliver nothing"
    );
    assert_eq!(button.alignment(), (1.0, -1.0));
    assert!(button.disconnect_alignment_changed(handler));
    assert!(!button.disconnect_alignment_changed(handler));
    button.set_alignment(0.0, 0.0).unwrap();
    assert!(log.take().is_empty());
    button.widget().destroy();
    assert_eq!(
        button.set_alignment(0.5, 0.5),
        Err(ButtonAlignmentError::Widget(WidgetError::Destroyed))
    );
    assert_eq!(
        button.alignment(),
        (0.0, 0.0),
        "the destroyed button keeps its alignment"
    );
    assert!(
        button.connect_alignment_changed(|_| {}).is_err(),
        "destroyed buttons admit no new observers"
    );
}

#[test]
fn button_relief_canonicalizes_half_and_nested_changes_deliver_in_commit_order() {
    let button = Button::new("b");
    assert_eq!(button.relief(), ButtonRelief::Normal);
    let log = Log::default();
    let sink = log.clone();
    let nested = button.clone();
    button
        .connect_relief_changed(move |change| {
            sink.push(format!(
                "{:?}:{:?}->{:?} now={:?}",
                change.requested,
                change.previous,
                change.current,
                nested.relief()
            ));
            if change.current == ButtonRelief::None {
                nested.set_relief(ButtonRelief::Half).unwrap();
            }
        })
        .unwrap();
    button.set_relief(ButtonRelief::Half).unwrap();
    button.set_relief(ButtonRelief::Normal).unwrap();
    assert_eq!(
        log.take(),
        ["Half:Normal->Normal now=Normal"],
        "Half differs from the Normal getter, so it notifies while keeping Normal, as GTK; \
         an equal Normal is silent"
    );
    button.set_relief(ButtonRelief::None).unwrap();
    assert_eq!(
        log.take(),
        ["None:Normal->None now=None", "Half:None->Normal now=Normal"],
        "the nested Half request lands after the outer callback started"
    );
    assert_eq!(button.relief(), ButtonRelief::Normal);
    button.widget().destroy();
    assert!(button.set_relief(ButtonRelief::None).is_err());
    assert!(log.take().is_empty());
}

#[test]
fn button_captions_parse_mnemonics_and_keep_raw_labels_through_failures_and_destroy() {
    let button = Button::new_with_mnemonic("_Save _As");
    let caption = button.capture_caption();
    assert_eq!(caption.label, "_Save _As");
    assert_eq!(caption.text, "Save As");
    assert!(caption.use_underline);
    assert_eq!(caption.underline_positions, [0, 5]);
    assert_eq!(caption.mnemonic, Some('S'));
    let log = Log::default();
    let sink = log.clone();
    let reader = button.clone();
    button
        .connect_use_underline_changed(move |change| {
            sink.push(format!(
                "{}->{} text={}",
                change.previous,
                change.current,
                reader.capture_caption().text
            ));
        })
        .unwrap();
    button.set_use_underline(true).unwrap();
    button.set_use_underline(false).unwrap();
    assert_eq!(
        log.take(),
        ["true->false text=_Save _As"],
        "changed-only, with the caption rebuilt first"
    );
    button.set_label("a__b_").unwrap();
    button.set_use_underline(true).unwrap();
    let escaped = button.capture_caption();
    assert_eq!(escaped.label, "a__b_", "the raw label is kept");
    assert_eq!(
        escaped.text, "a_b",
        "escaped and trailing underscores, as GTK parses them"
    );
    assert_eq!(escaped.mnemonic, None);
    let long = "x".repeat(70_000);
    button.set_label(long.as_str()).unwrap();
    assert_eq!(
        button.label().len(),
        long.len(),
        "raw labels are not narrowed"
    );
    log.take();
    button.widget().destroy();
    assert!(button.set_label("after").is_err());
    assert!(button.set_use_underline(false).is_err());
    assert_eq!(
        button.label().len(),
        long.len(),
        "destroyed buttons keep the raw label"
    );
    assert!(log.take().is_empty());
}

//! Module: hex_toolkit.tests.verify_hex.h06.widgets
//! Purpose: Prove Label, Button and base widget policies and owning child traversal.
//! Created: 2026-11-18
//! Architecture: Concrete widgets are mutated through their public setters while typed change
//! observers record committed histories; WidgetBox supplies a real owning container for
//! visibility, recursive showing and foreach/forall traversal.

use crate::hex_h06_support::Log;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::text_layout::TextEllipsizeMode;
use hex_toolkit::widget::{
    Button, ButtonAlignmentAxis, ButtonAlignmentError, ButtonRelief, Label, LabelJustification,
    LabelMeasureError, LabelPolicyError, LabelSelection, LabelSelectionAction, LabelWidthMetrics,
    LabelWrapMode, WidgetChange, WidgetError, WidgetState,
};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::{OwnedWidget, WidgetForeachError};
use std::cell::RefCell;
use std::rc::Rc;

const KEYVAL_LOWER_F: u32 = 0x66;
const KEYVAL_LOWER_S: u32 = 0x73;
const CHARACTER_WIDTH: f64 = 7.5;
const DIGIT_WIDTH: f64 = 8.25;

fn owned_label(text: &str) -> (Label, OwnedWidget) {
    let label = Label::new(text);
    let owned = OwnedWidget::new(label.clone());
    (label, owned)
}

fn row() -> (WidgetBox, OwnedWidget) {
    let container = WidgetBox::new(BoxOrientation::Horizontal, 0);
    let owned = OwnedWidget::new(container.clone());
    (container, owned)
}

fn change_names(widget: &WidgetState) -> Log {
    let log = Log::default();
    let sink = log.clone();
    widget
        .connect_changed(move |change| {
            let name = match change {
                WidgetChange::Visible(c) => format!("visible {}", c.current),
                WidgetChange::ChildVisible(c) => format!("child-visible {}", c.current),
                WidgetChange::Sensitive(c) => format!("sensitive {}", c.current),
                WidgetChange::FocusOnClick(c) => format!("focus-on-click {}", c.current),
                WidgetChange::CanDefault(c) => format!("can-default {}", c.current),
                WidgetChange::ReceivesDefault(c) => format!("receives-default {}", c.current),
                WidgetChange::Layout(_) => "layout".to_owned(),
                WidgetChange::Destroyed => "destroyed".to_owned(),
            };
            sink.push(name);
        })
        .unwrap();
    log
}

#[test]
fn labels_keep_raw_and_mnemonic_processed_text_with_typed_histories() {
    let label = Label::new_with_mnemonic("_File __x_").unwrap();
    let snapshot = label.snapshot();
    assert_eq!(&*snapshot.label, "_File __x_");
    assert_eq!(
        &*snapshot.text, "File _x",
        "escapes stay literal; GTK drops a trailing marker"
    );
    assert_eq!(&*snapshot.underline_positions, &[0]);
    assert_eq!(snapshot.mnemonic, Some('F'));
    assert_eq!(snapshot.mnemonic_keyval, KEYVAL_LOWER_F);
    let history = Rc::new(RefCell::new(Vec::new()));
    let sink = history.clone();
    label.connect_changed(move |change| {
        sink.borrow_mut().push((
            change.before.text.to_string(),
            change.after.text.to_string(),
        ))
    });
    let raw = Log::default();
    let sink = raw.clone();
    label.connect_label_changed(move |change| {
        sink.push(format!("{}>{}", change.previous, change.current))
    });
    label.set_use_underline(false).unwrap();
    assert_eq!(
        label.text(),
        "_File __x_",
        "literal policy shows the raw source"
    );
    assert!(raw.take().is_empty(), "the raw source did not change");
    label.set_text_with_mnemonic("Sa_ve").unwrap();
    assert_eq!(label.text(), "Save");
    assert_eq!(label.mnemonic(), Some('v'));
    assert_eq!(raw.take(), ["_File __x_>Sa_ve"]);
    let reentrant = label.clone();
    let once = Rc::new(RefCell::new(false));
    label.connect_changed(move |_| {
        if !once.replace(true) {
            reentrant.set_label("Nested").unwrap();
        }
    });
    label.set_label("Outer").unwrap();
    let entries = history.borrow().clone();
    assert_eq!(entries[0], ("File _x".to_owned(), "_File __x_".to_owned()));
    assert!(entries.contains(&("Save".to_owned(), "Outer".to_owned())));
    assert!(entries.contains(&("Outer".to_owned(), "Nested".to_owned())));
    assert_eq!(
        label.label(),
        "Nested",
        "the reentrant write is the ending state"
    );
    let length = history.borrow().len();
    label.set_label("Nested").unwrap();
    assert_eq!(
        history.borrow().len(),
        length,
        "equal writes commit nothing"
    );
}

#[test]
fn label_layout_policies_clamp_validate_and_notify_only_changes() {
    let label = Label::new("text");
    let count = Rc::new(RefCell::new(0));
    let sink = count.clone();
    label.connect_changed(move |_| *sink.borrow_mut() += 1);
    label.set_xalign(1.5).unwrap();
    assert_eq!(label.xalign(), 1.0);
    assert_eq!(
        label.set_yalign(f32::NAN),
        Err(LabelPolicyError::NonfiniteAlignment)
    );
    assert_eq!(label.yalign(), 0.5, "a refused write changes nothing");
    assert_eq!(
        label.set_lines_property(-2),
        Err(LabelPolicyError::InvalidLines)
    );
    label.set_lines(-5).unwrap();
    assert_eq!(label.lines(), -5, "direct line counts are stored literally");
    assert_eq!(label.justify(), LabelJustification::Left);
    label.set_justify(LabelJustification::Center).unwrap();
    label.set_justify(LabelJustification::Center).unwrap();
    label.set_line_wrap_mode(LabelWrapMode::Character).unwrap();
    assert!(!label.single_line_mode());
    label.set_single_line_mode(true).unwrap();
    label.set_ellipsize(TextEllipsizeMode::Middle).unwrap();
    label.set_ellipsize(TextEllipsizeMode::Middle).unwrap();
    assert_eq!(
        *count.borrow(),
        6,
        "xalign, lines, justify, wrap mode, single line, ellipsize"
    );
    let snapshot = label.snapshot();
    assert_eq!(snapshot.ellipsize, TextEllipsizeMode::Middle);
    assert_eq!(snapshot.wrap_mode, LabelWrapMode::Character);
    assert!(!snapshot.wrap, "wrap mode does not enable wrapping");
    assert_eq!(
        &*snapshot.text, "text",
        "policy changes keep the display text"
    );
    label.widget().destroy();
    assert!(
        label.set_xalign(0.0).is_err(),
        "terminal labels refuse policy writes"
    );
}

#[test]
fn label_width_requests_use_source_ordered_provider_passes_and_round_up() {
    let label = Label::new("abc");
    let metrics = LabelWidthMetrics {
        approximate_character_width: CHARACTER_WIDTH,
        approximate_digit_width: DIGIT_WIDTH,
    };
    let queries = Rc::new(RefCell::new(Vec::new()));
    let sink = queries.clone();
    let plain = label
        .horizontal_request(metrics, move |width| {
            sink.borrow_mut().push(width);
            Ok::<_, ()>(10.2)
        })
        .unwrap();
    assert_eq!((plain.minimum(), plain.natural()), (11, 11));
    assert_eq!(*queries.borrow(), [None], "unwrapped labels measure once");
    label.set_width_chars(4).unwrap();
    label.set_max_width_chars(10).unwrap();
    label.set_line_wrap(true).unwrap();
    queries.borrow_mut().clear();
    let sink = queries.clone();
    let wrapped = label
        .horizontal_request(metrics, move |width| {
            sink.borrow_mut().push(width);
            Ok::<_, ()>(match width {
                None => 120.0,
                Some(_) => 50.0,
            })
        })
        .unwrap();
    let minimum_hint = DIGIT_WIDTH * 4.0;
    let natural_hint = DIGIT_WIDTH * 10.0;
    assert_eq!(
        *queries.borrow(),
        [None, Some(minimum_hint), Some(natural_hint)]
    );
    assert_eq!((wrapped.minimum(), wrapped.natural()), (50, 50));
    let bad = LabelWidthMetrics {
        approximate_character_width: f64::NAN,
        approximate_digit_width: 1.0,
    };
    assert!(matches!(
        label.horizontal_request(bad, |_| Ok::<_, ()>(1.0)),
        Err(LabelMeasureError::Policy(
            LabelPolicyError::InvalidWidthMetrics
        ))
    ));
    assert!(matches!(
        label.horizontal_request(metrics, |_| Ok::<_, ()>(-1.0)),
        Err(LabelMeasureError::InvalidWidth(_))
    ));
    assert!(matches!(
        label.horizontal_request(metrics, |_| Err::<f64, _>("provider")),
        Err(LabelMeasureError::Provider("provider"))
    ));
    label.set_width_chars(-3).unwrap();
    assert_eq!(
        label.width_chars(),
        -3,
        "negative selectors are stored and omit the hint"
    );
}

#[test]
fn label_selection_regions_actions_and_extraction_follow_display_scalars() {
    let label = Label::new("Héllo wörld");
    label.select_region(1, 4).unwrap();
    assert_eq!(
        label.selection(),
        LabelSelection::default(),
        "nonselectable labels ignore"
    );
    label.set_selectable(true).unwrap();
    let draws = Rc::new(RefCell::new(Vec::new()));
    let sink = draws.clone();
    label.connect_changed(move |change| {
        sink.borrow_mut()
            .push((change.before.selection, change.after.selection))
    });
    label.select_region(4, 1).unwrap();
    assert_eq!(
        label.selection(),
        LabelSelection {
            anchor: 4,
            cursor: 1
        }
    );
    assert_eq!(
        label.snapshot().selected_text().unwrap().as_deref(),
        Some("éll")
    );
    label.select_region(-1, 6).unwrap();
    assert_eq!(
        label.selection(),
        LabelSelection {
            anchor: 11,
            cursor: 6
        },
        "negative is the end"
    );
    label.select_region(2, 500).unwrap();
    assert_eq!(label.selection().cursor, 11, "positive offsets clamp");
    label
        .selection_action(LabelSelectionAction::Move {
            count: i32::MIN,
            extend: false,
        })
        .unwrap();
    assert_eq!(
        label.selection(),
        LabelSelection {
            anchor: 2,
            cursor: 2
        },
        "collapse to the start"
    );
    label
        .selection_action(LabelSelectionAction::Move {
            count: i32::MIN,
            extend: true,
        })
        .unwrap();
    assert_eq!(
        label.selection(),
        LabelSelection {
            anchor: 2,
            cursor: 0
        },
        "saturates at zero"
    );
    label
        .selection_action(LabelSelectionAction::End { extend: true })
        .unwrap();
    assert_eq!(
        label.selection(),
        LabelSelection {
            anchor: 2,
            cursor: 11
        }
    );
    label
        .selection_action(LabelSelectionAction::SelectAll)
        .unwrap();
    assert_eq!(
        label.snapshot().selected_text().unwrap().as_deref(),
        Some("Héllo wörld")
    );
    label.selection_action(LabelSelectionAction::Clear).unwrap();
    assert_eq!(
        label.snapshot().selected_text().unwrap(),
        None,
        "collapsed is absent"
    );
    let before = draws.borrow().len();
    label
        .selection_action(LabelSelectionAction::Move {
            count: 0,
            extend: true,
        })
        .unwrap();
    assert_eq!(draws.borrow().len(), before, "zero moves commit nothing");
    label.select_region(0, 3).unwrap();
    label.set_text("Héllo wörld").unwrap();
    assert_eq!(
        label.selection(),
        LabelSelection {
            anchor: 0,
            cursor: 3
        },
        "equal text keeps"
    );
    label.set_text("Other").unwrap();
    assert_eq!(
        label.selection(),
        LabelSelection::default(),
        "new display text clears"
    );
    label.select_region(1, 2).unwrap();
    label.set_selectable(false).unwrap();
    assert_eq!(
        label.selection(),
        LabelSelection::default(),
        "disabling clears first"
    );
}

#[test]
fn button_captions_parse_mnemonics_without_changing_the_raw_label() {
    let button = Button::new_with_mnemonic("_Save");
    let caption = button.capture_caption();
    assert_eq!(caption.label, "_Save");
    assert_eq!(caption.text, "Save");
    assert_eq!(caption.underline_positions, [0]);
    assert_eq!(
        (caption.mnemonic, caption.mnemonic_keyval),
        (Some('S'), KEYVAL_LOWER_S)
    );
    let policy = Log::default();
    let sink = policy.clone();
    button
        .connect_use_underline_changed(move |change| sink.push(format!("{}", change.current)))
        .unwrap();
    let labels = Log::default();
    let sink = labels.clone();
    let observed = button.clone();
    button
        .connect_label_changed(move |change| {
            sink.push(format!(
                "{} {}",
                change.current,
                observed.capture_caption().text
            ))
        })
        .unwrap();
    button.set_use_underline(false).unwrap();
    button.set_use_underline(false).unwrap();
    assert_eq!(policy.take(), ["false"], "changed-only policy history");
    assert_eq!(button.capture_caption().text, "_Save");
    assert_eq!(button.capture_caption().mnemonic, None);
    button.set_label("Op_en").unwrap();
    assert_eq!(
        labels.take(),
        ["Op_en Op_en"],
        "the caption commits before the callback"
    );
    button.set_use_underline(true).unwrap();
    assert_eq!(button.capture_caption().text, "Open");
    assert_eq!(button.label(), "Op_en");
    let plain = Button::new("");
    assert_eq!(plain.capture_caption().text, "");
    assert!(!plain.use_underline(), "underline defaults off");
}

#[test]
fn button_alignment_and_relief_store_raw_values_and_notify_each_write() {
    let button = Button::new("b");
    let default = button.alignment_snapshot();
    assert_eq!(
        (default.xalign, default.yalign, default.explicit),
        (0.5, 0.5, false)
    );
    let axes = Rc::new(RefCell::new(Vec::new()));
    let sink = axes.clone();
    let handler = button
        .connect_alignment_changed(move |change| {
            sink.borrow_mut()
                .push((change.axis, change.previous, change.current))
        })
        .unwrap();
    button.set_alignment(2.0, -1.0).unwrap();
    let stored = button.alignment_snapshot();
    assert_eq!(
        (stored.xalign, stored.yalign, stored.explicit),
        (2.0, -1.0, true)
    );
    assert_eq!(
        axes.borrow_mut().drain(..).collect::<Vec<_>>(),
        [
            (ButtonAlignmentAxis::Y, 0.5, -1.0),
            (ButtonAlignmentAxis::X, 0.5, 2.0)
        ]
    );
    button.set_xalign(7.0).unwrap();
    assert_eq!(button.xalign(), 1.0, "the property setter clamps");
    assert_eq!(
        button.set_alignment(f32::NAN, 0.0),
        Err(ButtonAlignmentError::NonFinite {
            axis: ButtonAlignmentAxis::X
        })
    );
    assert_eq!(button.xalign(), 1.0, "a refused write changes nothing");
    assert!(button.disconnect_alignment_changed(handler));
    axes.borrow_mut().clear();
    button.set_alignment(0.0, 0.0).unwrap();
    assert!(
        axes.borrow().is_empty(),
        "disconnected observers are silent"
    );
    let reliefs = Rc::new(RefCell::new(Vec::new()));
    let sink = reliefs.clone();
    button
        .connect_relief_changed(move |change| {
            sink.borrow_mut()
                .push((change.requested, change.previous, change.current))
        })
        .unwrap();
    assert_eq!(button.relief(), ButtonRelief::Normal);
    button.set_relief(ButtonRelief::Half).unwrap();
    assert_eq!(
        button.relief(),
        ButtonRelief::Normal,
        "Half is canonical Normal"
    );
    button.set_relief(ButtonRelief::None).unwrap();
    button.set_relief(ButtonRelief::None).unwrap();
    assert_eq!(
        reliefs.borrow().clone(),
        [
            (
                ButtonRelief::Half,
                ButtonRelief::Normal,
                ButtonRelief::Normal
            ),
            (ButtonRelief::None, ButtonRelief::Normal, ButtonRelief::None),
        ],
        "Half on Normal notifies; equal None does not"
    );
    button.widget().destroy();
    assert!(matches!(
        button.set_alignment(0.1, 0.1),
        Err(ButtonAlignmentError::Widget(WidgetError::Destroyed))
    ));
    assert!(button.connect_alignment_changed(|_| {}).is_err());
}

#[test]
fn click_focus_and_default_selectors_commit_changed_only_shared_state() {
    let base = WidgetState::new();
    let button = Button::new("b");
    assert!(base.focus_on_click() && button.focus_on_click());
    assert!(!base.can_default() && !base.receives_default());
    assert!(
        button.widget().receives_default(),
        "Buttons receive the default"
    );
    let changes = change_names(&button.widget());
    button.set_focus_on_click(false).unwrap();
    button.set_focus_on_click(false).unwrap();
    assert!(
        !button.widget().focus_on_click(),
        "Button delegates to its base state"
    );
    button.widget().set_can_default(true).unwrap();
    button.widget().set_receives_default(false).unwrap();
    button.widget().set_receives_default(false).unwrap();
    assert_eq!(
        changes.take(),
        [
            "focus-on-click false",
            "can-default true",
            "receives-default false"
        ]
    );
    let reentrant = button.widget().clone();
    let nested = Log::default();
    let sink = nested.clone();
    button
        .widget()
        .connect_changed(move |change| {
            if let WidgetChange::CanDefault(c) = change {
                sink.push(format!("seen {}", c.current));
                if !c.current {
                    reentrant.set_can_default(true).unwrap();
                }
            }
        })
        .unwrap();
    button.widget().set_can_default(false).unwrap();
    assert_eq!(
        nested.take(),
        ["seen false", "seen true"],
        "reentrant writes keep history"
    );
    assert!(button.widget().can_default());
    button.widget().destroy();
    assert!(button.widget().is_destroyed(), "destroy is terminal");
    assert_eq!(
        button.widget().set_can_default(false),
        Err(WidgetError::Destroyed)
    );
    assert_eq!(
        button.widget().set_focus_on_click(true),
        Err(WidgetError::Destroyed)
    );
}

#[test]
fn child_visibility_gates_ancestry_and_resets_on_detach() {
    let (container, owner) = row();
    let (label, child) = owned_label("child");
    let id = container
        .pack_start(child.clone(), false, false, 0)
        .unwrap();
    owner.widget_state().set_visible(true).unwrap();
    label.widget().set_visible(true).unwrap();
    assert!(label.widget().is_effectively_visible());
    let changes = change_names(&label.widget());
    label.widget().set_child_visible(false).unwrap();
    label.widget().set_child_visible(false).unwrap();
    assert!(!label.widget().is_effectively_visible());
    assert!(
        label.widget().is_visible(),
        "visible and child-visible stay independent"
    );
    assert_eq!(changes.take(), ["child-visible false"]);
    owner.widget_state().set_sensitive(false).unwrap();
    assert!(
        !label.widget().is_effectively_sensitive(),
        "ancestor sensitivity gates"
    );
    owner.widget_state().set_sensitive(true).unwrap();
    container.remove(id).unwrap();
    assert!(
        label.widget().is_child_visible(),
        "detaching resets child-visible"
    );
    assert!(label.widget().is_effectively_visible());
    let toplevel = hex_toolkit::window::Window::new();
    assert_eq!(
        toplevel.widget().set_child_visible(false),
        Err(WidgetError::ToplevelParent)
    );
    label.widget().destroy();
    assert_eq!(
        label.widget().set_child_visible(true),
        Err(WidgetError::Destroyed)
    );
}

#[test]
fn show_all_visits_children_first_and_skips_excluded_subtrees() {
    let (outer, outer_owned) = row();
    let (first, first_owned) = owned_label("a");
    let (inner, inner_owned) = row();
    let (hidden, hidden_owned) = owned_label("b");
    outer.pack_start(first_owned, false, false, 0).unwrap();
    outer
        .pack_start(inner_owned.clone(), false, false, 0)
        .unwrap();
    inner.pack_start(hidden_owned, false, false, 0).unwrap();
    assert!(!inner.widget().no_show_all(), "no-show-all defaults false");
    let flags = Log::default();
    let sink = flags.clone();
    inner
        .widget()
        .connect_no_show_all_changed(move |change| sink.push(format!("{}", change.current)))
        .unwrap();
    inner.widget().set_no_show_all(true).unwrap();
    inner.widget().set_no_show_all(true).unwrap();
    assert_eq!(flags.take(), ["true"]);
    let order = Log::default();
    for (widget, name) in [(first.widget().clone(), "a"), (outer.widget(), "outer")] {
        let sink = order.clone();
        widget
            .connect_changed(move |change| {
                if matches!(change, WidgetChange::Visible(c) if c.current) {
                    sink.push(name);
                }
            })
            .unwrap();
    }
    outer_owned.show_all().unwrap();
    assert_eq!(
        order.take(),
        ["a", "outer"],
        "children show before their parent"
    );
    assert!(first.widget().is_visible() && outer.widget().is_visible());
    assert!(!inner.widget().is_visible() && !hidden.widget().is_visible());
    inner_owned.show_all_default().unwrap();
    assert!(inner.widget().is_visible() && hidden.widget().is_visible());
    assert!(
        inner.widget().no_show_all(),
        "the default policy ignores only the root flag"
    );
}

#[test]
fn owning_children_traverse_frozen_snapshots_with_prefix_errors() {
    let (container, owner) = row();
    let labels: Vec<_> = ["a", "b", "c"]
        .iter()
        .map(|text| owned_label(text))
        .collect();
    let mut ids = Vec::new();
    for (_, owned) in &labels {
        ids.push(
            container
                .pack_start(owned.clone(), false, false, 0)
                .unwrap(),
        );
    }
    let children = owner.children().unwrap();
    assert_eq!(children.len(), 3);
    assert!(
        children[0].shares_object_with(&labels[0].1),
        "exact owning bodies return"
    );
    assert_eq!(children[1].downcast_ref::<Label>().unwrap().label(), "b");
    assert!(
        children[1].downcast_ref::<Button>().is_none(),
        "checked concrete reads"
    );
    let visited = Log::default();
    let sink = visited.clone();
    let remover = container.clone();
    let later = ids[2];
    owner
        .foreach(move |child| {
            let text = child.downcast_ref::<Label>().unwrap().label();
            if text == "a" {
                remover.remove(later).unwrap();
            }
            sink.push(text);
        })
        .unwrap();
    assert_eq!(
        visited.take(),
        ["a", "b"],
        "a later removed child is not delivered"
    );
    let attempts = Rc::new(RefCell::new(0));
    let sink = attempts.clone();
    let result = owner.try_foreach(|child| {
        *sink.borrow_mut() += 1;
        if child.downcast_ref::<Label>().unwrap().label() == "a" {
            Err("stop")
        } else {
            Ok(())
        }
    });
    assert!(matches!(result, Err(WidgetForeachError::Callback("stop"))));
    assert_eq!(*attempts.borrow(), 1, "the first error stops delivery");
    let all = owner.all_children().unwrap();
    assert_eq!(all.len(), 2);
    let weak = labels[2].1.downgrade();
    drop(labels);
    drop(children);
    drop(all);
    assert!(weak.upgrade().is_none(), "removed bodies are released");
    owner.widget_state().destroy();
    assert!(matches!(owner.children(), Err(WidgetError::Destroyed)));
}

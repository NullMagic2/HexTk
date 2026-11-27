//! Module: hex_toolkit.tests.verify_hex.h07b.containers
//! Purpose: Verify container lifecycles: notebook commit snapshots and child terminals, fixed
//! coordinates, overlay stacking, event box policy, expander disclosure and titles, stack
//! fallback, grid lines, paned packing and frame titles, each through destroy.
//! Created: 2026-11-24
//! Architecture: Containers hold support Leaf children; each test destroys a child (the
//! container must forget it) and then the container (children are destroyed with it and later
//! writes are refused), and checks callbacks see committed state.

use crate::hex_h07_support::{Log, all_children_names, leaf, owned};
use hex_toolkit::event_box::EventBox;
use hex_toolkit::expander::{Expander, ExpanderSlot};
use hex_toolkit::fixed::{Fixed, FixedError};
use hex_toolkit::frame::{Frame, FrameSlot};
use hex_toolkit::grid::{Grid, GridAttachment, GridAxis};
use hex_toolkit::notebook::{Notebook, NotebookChangeKind, NotebookError};
use hex_toolkit::overlay::{Overlay, OverlayError};
use hex_toolkit::paned::{Paned, PanedSlot};
use hex_toolkit::paned_layout::PanedChildPolicy;
use hex_toolkit::stack::Stack;
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

/// A refusal caused by terminal destroy, whatever wrapper the container uses.
fn refused_as_destroyed<T, E: std::fmt::Debug>(result: Result<T, E>) -> bool {
    matches!(result, Err(error) if format!("{error:?}").contains("Destroyed"))
}

fn same(object: &OwnedWidget, widget: &WidgetState) -> bool {
    object.widget_state().get_name() == widget.get_name()
}

#[test]
fn notebook_callbacks_keep_their_commit_snapshot_and_child_terminals_remove_pairs() {
    let notebook = Notebook::new();
    notebook.widget().show().unwrap();
    let log = Log::default();
    let (sink, weak, armed) = (log.clone(), notebook.downgrade(), Rc::new(Cell::new(true)));
    let arm = armed.clone();
    notebook.connect_changed(move |change| {
        let current = |snapshot: &hex_toolkit::notebook::NotebookSnapshot| snapshot.current_page();
        sink.push(format!(
            "{:?} {:?}->{:?}",
            change.kind,
            current(&*change.before),
            current(&*change.after)
        ));
        if let NotebookChangeKind::Added(id) = change.kind {
            if change.after.pages.len() == 2 && arm.replace(false) {
                weak.upgrade().unwrap().set_current(id).unwrap();
            }
        }
    });
    let (a, b, c) = (leaf("a", 10, 10), leaf("b", 10, 10), leaf("c", 10, 10));
    let (ta, tb, tc) = (leaf("ta", 5, 5), leaf("tb", 5, 5), leaf("tc", 5, 5));
    notebook.append_page(&owned(&a), &owned(&ta)).unwrap();
    let id_b = notebook.append_page(&owned(&b), &owned(&tb)).unwrap();
    let entries = log.take();
    let added_b = entries
        .iter()
        .position(|entry| entry.starts_with(&format!("{:?}", NotebookChangeKind::Added(id_b))))
        .unwrap();
    assert!(
        entries[added_b + 1..]
            .iter()
            .any(|entry| entry.starts_with("Current Some(0)->Some(1)")),
        "the nested selection is a separate later commit: {entries:?}"
    );
    assert_eq!(
        entries[added_b],
        format!("{:?} Some(0)->Some(0)", NotebookChangeKind::Added(id_b)),
        "the Added event keeps its own snapshot"
    );
    assert_eq!(notebook.current_page(), 1);
    let id_c = notebook.append_page(&owned(&c), &owned(&tc)).unwrap();
    assert_eq!(
        all_children_names(&OwnedWidget::new(notebook.clone())),
        ["a", "ta", "b", "tb", "c", "tc"]
    );
    log.take();
    b.destroy();
    assert_eq!(
        notebook
            .page_num(id_b)
            .err()
            .map(|error| format!("{error:?}")),
        Some("MissingPage".to_owned())
    );
    assert!(
        tb.container_parent().is_none() && !tb.is_destroyed(),
        "the tab of a destroyed content is released"
    );
    assert_eq!(
        notebook.current_page(),
        1,
        "selection falls to the next visible page (c, now index 1)"
    );
    assert!(
        log.names()
            .iter()
            .any(|entry| entry.starts_with(&format!("{:?}", NotebookChangeKind::Removed(id_b))))
    );
    tc.destroy();
    assert!(
        matches!(notebook.page_num(id_c), Err(NotebookError::MissingPage)),
        "a destroyed tab removes its pair too"
    );
    assert!(c.container_parent().is_none() && !c.is_destroyed());
    assert_eq!(
        all_children_names(&OwnedWidget::new(notebook.clone())),
        ["a", "ta"]
    );
    log.take();
    notebook.widget().destroy();
    assert!(
        log.names()
            .iter()
            .any(|entry| entry.starts_with("Destroyed")),
        "{:?}",
        log.names()
    );
    assert!(a.is_destroyed(), "owner destruction destroys page content");
    assert!(refused_as_destroyed(notebook.append_page(
        &owned(&leaf("late", 1, 1)),
        &owned(&leaf("tl", 1, 1))
    )));
    assert!(refused_as_destroyed(notebook.set_current_page(0)));
    // Dropping the last body without destroy detaches pages without destroying them.
    let dropped = Notebook::new();
    let kept = leaf("kept", 1, 1);
    dropped
        .append_page(&owned(&kept), None::<&OwnedWidget>)
        .unwrap();
    drop(dropped);
    assert!(!kept.is_destroyed(), "a dropped notebook destroys nothing");
}

#[test]
fn fixed_children_keep_signed_positions_and_ids_and_die_with_their_container() {
    let fixed = Fixed::new();
    fixed.widget().show().unwrap();
    let (a, b) = (leaf("a", 4, 4), leaf("b", 4, 4));
    let id_a = fixed.put(&owned(&a), -5, 7).unwrap();
    assert_eq!(
        fixed.child_position(id_a).unwrap(),
        (-5, 7),
        "signed source positions"
    );
    fixed.move_child(id_a, 3, -2).unwrap();
    assert_eq!(fixed.child_position(id_a).unwrap(), (3, -2));
    assert_eq!(
        fixed.child_id(&owned(&a)),
        Some(id_a),
        "a move keeps the identity"
    );
    let body = fixed.remove(id_a).unwrap();
    assert!(
        same(&body, &a) && a.container_parent().is_none() && !a.is_destroyed(),
        "removal returns the owned body"
    );
    assert!(matches!(fixed.remove(id_a), Err(FixedError::MissingChild)));
    assert!(matches!(
        fixed.child_position(id_a),
        Err(FixedError::MissingChild)
    ));
    let again = fixed.add(&body).unwrap();
    assert_ne!(again, id_a, "ids are never reused");
    assert_eq!(
        fixed.child_position(again).unwrap(),
        (0, 0),
        "add places at the origin"
    );
    let id_b = fixed.put(&owned(&b), 1, 1).unwrap();
    let other = Fixed::new();
    assert!(matches!(
        other.move_child(id_b, 0, 0),
        Err(FixedError::ForeignChild)
    ));
    b.destroy();
    assert_eq!(
        fixed.child_id(&owned(&b)),
        None,
        "a destroyed child is forgotten"
    );
    assert_eq!(fixed.children().len(), 1);
    fixed.widget().destroy();
    assert!(a.is_destroyed(), "owner destruction destroys the children");
    assert!(refused_as_destroyed(fixed.put(
        &owned(&leaf("late", 1, 1)),
        0,
        0
    )));
    assert!(refused_as_destroyed(fixed.move_child(again, 9, 9)));
    let weak = fixed.downgrade();
    drop(fixed);
    assert!(weak.upgrade().is_none());
}

#[test]
fn overlays_stack_in_source_order_reorder_and_forget_destroyed_layers() {
    let overlay = Overlay::new();
    overlay.widget().show().unwrap();
    let (main, top, middle) = (
        leaf("main", 20, 20),
        leaf("top", 5, 5),
        leaf("middle", 5, 5),
    );
    let id_main = overlay.add(&owned(&main)).unwrap();
    assert!(matches!(
        overlay.add(&owned(&leaf("second", 1, 1))),
        Err(OverlayError::MainOccupied)
    ));
    let id_top = overlay.add_overlay(&owned(&top)).unwrap();
    let id_middle = overlay.add_overlay(&owned(&middle)).unwrap();
    assert_eq!(
        (
            overlay.child_index(id_top).unwrap(),
            overlay.child_index(id_middle).unwrap()
        ),
        (0, 1)
    );
    assert!(
        !overlay.overlay_pass_through(id_top).unwrap(),
        "pass-through defaults to false"
    );
    overlay.reorder_overlay(id_middle, 0).unwrap();
    assert_eq!(
        (
            overlay.child_index(id_middle).unwrap(),
            overlay.child_index(id_top).unwrap()
        ),
        (0, 1)
    );
    overlay.reorder_overlay(id_middle, -1).unwrap();
    assert_eq!(
        overlay.child_index(id_middle).unwrap(),
        1,
        "negative positions move to the end"
    );
    overlay.set_overlay_pass_through(id_top, true).unwrap();
    assert!(overlay.overlay_pass_through(id_top).unwrap());
    let kinds = Log::default();
    let sink = kinds.clone();
    overlay.connect_changed(move |kind| sink.push(format!("{kind:?}")));
    top.destroy();
    assert!(
        matches!(overlay.child_index(id_top), Err(OverlayError::MissingChild)),
        "destroyed layers are forgotten"
    );
    assert_eq!(overlay.snapshot().overlays().len(), 1);
    assert!(!kinds.names().is_empty(), "the removal was announced");
    let body = overlay.remove(id_main).unwrap();
    assert!(same(&body, &main) && !main.is_destroyed() && main.container_parent().is_none());
    assert!(overlay.snapshot().main().is_none());
    overlay.add(&body).unwrap();
    overlay.widget().destroy();
    assert!(
        main.is_destroyed() && middle.is_destroyed(),
        "owner destruction destroys every layer"
    );
    assert!(refused_as_destroyed(
        overlay.add_overlay(&owned(&leaf("late", 1, 1)))
    ));
    assert!(refused_as_destroyed(overlay.reorder_overlay(id_middle, 0)));
}

#[test]
fn event_boxes_keep_idempotent_window_policies_and_refuse_after_destroy() {
    let event_box = EventBox::new();
    event_box.widget().show().unwrap();
    assert!(
        event_box.visible_window() && !event_box.above_child(),
        "GTK defaults"
    );
    let changes = Log::default();
    let sink = changes.clone();
    event_box.connect_changed(move |change| sink.push(format!("{change:?}")));
    event_box.set_visible_window(true).unwrap();
    event_box.set_above_child(false).unwrap();
    assert!(changes.names().is_empty(), "equal policies are no-ops");
    event_box.set_above_child(true).unwrap();
    event_box.set_visible_window(false).unwrap();
    assert_eq!(changes.take().len(), 2);
    let child = leaf("child", 3, 3);
    event_box.add(&owned(&child)).unwrap();
    assert!(
        event_box.add(&owned(&leaf("other", 1, 1))).is_err(),
        "single-child bin"
    );
    child.destroy();
    assert!(event_box.child().is_none(), "a destroyed child is released");
    let next = leaf("next", 3, 3);
    event_box.add(&owned(&next)).unwrap();
    event_box.widget().destroy();
    assert!(next.is_destroyed());
    assert!(refused_as_destroyed(event_box.set_visible_window(true)));
    assert!(refused_as_destroyed(event_box.set_above_child(false)));
    assert!(refused_as_destroyed(
        event_box.add(&owned(&leaf("late", 1, 1)))
    ));
    assert!(
        !event_box.visible_window() && event_box.above_child(),
        "policies stay as last set"
    );
}

#[test]
fn expanders_gate_content_on_expansion_and_replace_titles_with_fresh_labels() {
    let expander = Expander::new(Some("Title")).unwrap();
    expander.widget().show().unwrap();
    let content = leaf("content", 10, 10);
    expander
        .set_child(ExpanderSlot::Content, Some(owned(&content)))
        .unwrap();
    assert!(
        !expander.expanded() && !content.is_child_visible(),
        "collapsed content is gated"
    );
    let log = Log::default();
    let (sink, watched) = (log.clone(), content.clone());
    expander.connect_changed(move |change| {
        sink.push(format!(
            "{:?} child-visible {}",
            change.kind,
            watched.is_child_visible()
        ))
    });
    expander.set_expanded(true).unwrap();
    assert!(content.is_child_visible());
    assert!(
        log.take()
            .iter()
            .any(|entry| entry.ends_with("child-visible true")),
        "child visibility is committed before callbacks"
    );
    let first_title = expander.label_widget().unwrap();
    first_title
        .widget_state()
        .set_name(Some("first title"))
        .unwrap();
    expander.set_label(Some("Other")).unwrap();
    let second_title = expander.label_widget().unwrap();
    assert!(
        second_title.widget_state().get_name().as_ref() != "first title",
        "a fresh label body"
    );
    assert_eq!(expander.label().as_deref(), Some("Other"));
    let custom = leaf("custom", 4, 4);
    expander.set_label_widget(Some(owned(&custom))).unwrap();
    assert_eq!(expander.label(), None, "a custom title has no literal text");
    expander.set_spacing(12).unwrap();
    expander.set_label_fill(true).unwrap();
    assert_eq!(
        (expander.spacing(), expander.label_fill()),
        (12, true),
        "deprecated properties are stored"
    );
    content.destroy();
    assert!(expander.child(ExpanderSlot::Content).is_none());
    expander.widget().destroy();
    assert!(
        custom.is_destroyed(),
        "the title body dies with the expander"
    );
    assert!(refused_as_destroyed(expander.set_expanded(false)));
    assert!(refused_as_destroyed(expander.set_label(Some("late"))));
    assert!(refused_as_destroyed(expander.set_spacing(1)));
    assert!(
        expander.expanded() && expander.spacing() == 12,
        "terminal state kept"
    );
}

#[test]
fn stacks_fall_back_to_the_first_visible_child_and_keep_first_name_matches() {
    let stack = Stack::new();
    stack.widget().show().unwrap();
    let (a, b, c) = (leaf("a", 1, 1), leaf("b", 1, 1), leaf("c", 1, 1));
    let id_a = stack.add_named(owned(&a), "page".to_owned()).unwrap();
    let id_b = stack.add_named(owned(&b), "page".to_owned()).unwrap();
    stack.add_named(owned(&c), "last".to_owned()).unwrap();
    assert_eq!(
        stack.child_by_name("page").map(|child| child.id),
        Some(id_a),
        "duplicates: first match"
    );
    assert_eq!(stack.visible_child().map(|child| child.id), Some(id_a));
    stack.set_visible_child_name("last").unwrap();
    assert_eq!(stack.visible_child_name().as_deref(), Some("last"));
    stack.set_child_position(id_b, 0).unwrap();
    assert_eq!(
        stack.child_by_name("page").map(|child| child.id),
        Some(id_b),
        "reordering changes the first match"
    );
    c.destroy();
    assert_eq!(
        stack.visible_child().map(|child| child.id),
        Some(id_b),
        "losing the visible child falls back to the first visible one"
    );
    b.hide().unwrap();
    assert_eq!(
        stack.visible_child().map(|child| child.id),
        Some(id_a),
        "hiding it moves on"
    );
    stack.set_visible_child(id_b).unwrap();
    assert_eq!(
        stack.visible_child().map(|child| child.id),
        Some(id_a),
        "selecting a hidden child is a no-op"
    );
    stack.remove(id_a).unwrap();
    assert!(!a.is_destroyed() && a.container_parent().is_none());
    assert!(
        stack.visible_child().is_none(),
        "only a hidden child remains"
    );
    stack.widget().destroy();
    assert!(b.is_destroyed());
    assert!(refused_as_destroyed(stack.add(owned(&leaf("late", 1, 1)))));
}

#[test]
fn grids_shift_lines_forget_destroyed_children_and_die_with_their_children() {
    let grid = Grid::new();
    grid.widget().show().unwrap();
    let cell = |left, top, width, height| GridAttachment::new(left, top, width, height).unwrap();
    let (a, b, wide) = (leaf("a", 1, 1), leaf("b", 1, 1), leaf("wide", 1, 1));
    let id_a = grid.attach(a.clone(), cell(0, 0, 1, 1)).unwrap();
    let id_b = grid.attach(b.clone(), cell(0, 2, 1, 1)).unwrap();
    let id_wide = grid.attach(wide.clone(), cell(0, 0, 1, 3)).unwrap();
    grid.insert_row(1).unwrap();
    let rows = |id| {
        let attachment = grid.child(id).unwrap().attachment;
        (attachment.top(), attachment.height())
    };
    assert_eq!(
        (rows(id_a), rows(id_b), rows(id_wide)),
        ((0, 1), (3, 1), (0, 4)),
        "spans crossing the line grow"
    );
    grid.remove_row(0).unwrap();
    assert!(
        grid.child(id_a).is_err(),
        "a single-row child on a removed line is detached"
    );
    assert!(a.container_parent().is_none() && !a.is_destroyed());
    assert_eq!((rows(id_b), rows(id_wide)), ((2, 1), (0, 3)));
    grid.set_row_spacing(4).unwrap();
    grid.set_row_homogeneous(true);
    assert!(grid.snapshot().row_homogeneous && grid.snapshot().row_spacing == 4);
    b.destroy();
    assert!(grid.child(id_b).is_err(), "destroyed children are removed");
    let snapshot = grid.snapshot();
    grid.widget().destroy();
    assert!(wide.is_destroyed(), "the grid destroys its children");
    assert_eq!(snapshot.children.len(), 1, "a committed snapshot is owned");
    assert!(refused_as_destroyed(
        grid.attach(leaf("late", 1, 1), cell(0, 0, 1, 1))
    ));
    assert!(refused_as_destroyed(grid.insert_line(GridAxis::Columns, 0)));
}

#[test]
fn paned_policy_replacement_and_wide_handles_survive_until_destroy() {
    let paned = Paned::vertical();
    paned.widget().show().unwrap();
    let (a, b) = (leaf("a", 1, 1), leaf("b", 1, 1));
    let first = paned.pack_first(owned(&a), true, false).unwrap();
    let second = paned.add_second(owned(&b)).unwrap();
    assert_eq!(
        paned.child(PanedSlot::First).unwrap().policy,
        PanedChildPolicy {
            resize: true,
            shrink: false
        }
    );
    paned
        .set_child_policy(
            first,
            PanedChildPolicy {
                resize: false,
                shrink: true,
            },
        )
        .unwrap();
    assert_eq!(
        paned.child(PanedSlot::First).unwrap().policy,
        PanedChildPolicy::FIRST_DEFAULT
    );
    assert!(!paned.wide_handle());
    paned.set_wide_handle(true).unwrap();
    assert!(
        paned.wide_handle(),
        "the request is stored without CSS metrics"
    );
    paned.set_position(40).unwrap();
    paned.set_position(-7).unwrap();
    let history = paned.snapshot().history;
    assert_eq!(
        (history.explicitly_set, history.position),
        (false, 40),
        "a negative setter only clears the flag"
    );
    paned.remove(second).unwrap();
    assert!(
        !b.is_destroyed() && b.container_parent().is_none(),
        "removal does not destroy"
    );
    a.destroy();
    assert!(
        paned.child(PanedSlot::First).is_none(),
        "a destroyed child leaves its slot"
    );
    let c = leaf("c", 1, 1);
    paned.add_first(owned(&c)).unwrap();
    paned.widget().destroy();
    assert!(c.is_destroyed());
    assert!(refused_as_destroyed(paned.set_wide_handle(false)));
    assert!(refused_as_destroyed(
        paned.add_second(owned(&leaf("late", 1, 1)))
    ));
    assert!(paned.wide_handle());
}

#[test]
fn frames_build_fresh_title_labels_and_release_children_with_destroy() {
    let frame = Frame::new(Some("One")).unwrap();
    frame.widget().show().unwrap();
    let first = frame.get_label_widget().unwrap();
    first.widget_state().set_name(Some("first title")).unwrap();
    assert!(
        first.widget_state().is_visible(),
        "the built title label is shown"
    );
    frame.set_label(Some("Two")).unwrap();
    let second = frame.get_label_widget().unwrap();
    assert!(
        second.widget_state().get_name().as_ref() != "first title",
        "a fresh label per literal title"
    );
    assert_eq!(frame.label().as_deref(), Some("Two"));
    let custom = leaf("custom", 3, 3);
    frame.set_label_widget(Some(owned(&custom))).unwrap();
    assert_eq!(
        frame.label(),
        None,
        "a custom title body has no literal text"
    );
    frame.set_label_alignment(f32::MAX, -2.0).unwrap();
    assert_eq!(
        (frame.label_alignment().x(), frame.label_alignment().y()),
        (1.0, 0.0),
        "finite values clamp"
    );
    assert!(frame.set_label_alignment(f32::NAN, 0.5).is_err());
    assert_eq!(
        frame.label_alignment().x(),
        1.0,
        "a refused alignment changes nothing"
    );
    let content = leaf("content", 5, 5);
    frame.set_content(Some(owned(&content))).unwrap();
    content.destroy();
    assert!(
        frame.child(FrameSlot::Content).is_none(),
        "destroyed content is released"
    );
    frame.widget().destroy();
    assert!(
        custom.is_destroyed(),
        "the custom title dies with the frame"
    );
    assert!(refused_as_destroyed(frame.set_label(Some("late"))));
    assert!(refused_as_destroyed(frame.set_label_alignment(0.5, 0.5)));
    assert_eq!(frame.label_alignment().x(), 1.0);
}

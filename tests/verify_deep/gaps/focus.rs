//! Module: hex_toolkit.tests.verify_deep.gaps.focus
//! Purpose: Verify GTK 3.24 keyboard focus navigation: the window move-focus bindings,
//! gtk_window_focus wrapping, gtk_container_focus tab and direction order, focus chains,
//! focus-child memory, focus adjustments, Notebook, TreeView and Paned chains, keynav-failed
//! and the initial focus of a newly mapped window.
//! Created: 2026-11-17
//! Architecture: Every scene is a real Xvfb toplevel from the d01 harness; XTEST keys take
//! GDK's path through the window key handler, so each step proves the binding, the move-focus
//! emission and the container traversal together.

use crate::deep_d01_harness::{QUIET_PERIOD, Scene, named_event_box};
use crate::deep_d06_harness::{name_column, named_list};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::dialog::{DialogWindow, ResponseId};
use hex_toolkit::entry::Entry;
use hex_toolkit::event_box::EventBox;
use hex_toolkit::grid::{Grid, GridAttachment};
use hex_toolkit::notebook::Notebook;
use hex_toolkit::paned::Paned;
use hex_toolkit::tree_view::TreeView;
use hex_toolkit::widget::{Button, Label, WidgetFocusDirection, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::WidgetLayoutDirection;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::cell::Cell;
use std::rc::Rc;

const CELL_WIDTH: i32 = 60;
const CELL_HEIGHT: i32 = 30;
/// Focus adjustment for a column of CELL_HEIGHT cells showing two of them.
const PAGE_SIZE: f64 = 60.0;
const SCROLL_UPPER: f64 = 600.0;
const STEP_INCREMENT: f64 = 10.0;

/// A focusable EventBox with a name and a fixed size.
fn cell(name: &str) -> EventBox {
    let event_box = named_event_box(name, CELL_WIDTH, CELL_HEIGHT);
    event_box.widget().set_can_focus(true).unwrap();
    event_box
}

fn owned(widget: &EventBox) -> OwnedWidget {
    OwnedWidget::new(widget.clone())
}

fn column_of(widgets: &[OwnedWidget]) -> WidgetBox {
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    for widget in widgets {
        column.add(widget.clone()).unwrap();
    }
    column
}

fn row_of(widgets: &[OwnedWidget]) -> WidgetBox {
    let row = WidgetBox::new(BoxOrientation::Horizontal, 0);
    for widget in widgets {
        row.add(widget.clone()).unwrap();
    }
    row
}

fn focus_name(window: &Window) -> Option<String> {
    window
        .get_focus()
        .map(|focus| focus.widget_state().get_name().to_string())
}

/// Presses a key chord and waits until the named widget holds the window focus.
fn step(scene: &Scene, chord: &str, expected: &str) {
    scene.key(chord);
    assert!(
        scene.settle_until(|| focus_name(&scene.window).as_deref() == Some(expected)),
        "{chord} should focus {expected}, focus is {:?}",
        focus_name(&scene.window)
    );
}

/// Presses a key chord and checks, after a quiet period, that the focus did not move.
fn stays(scene: &Scene, chord: &str, expected: &str) {
    scene.key(chord);
    scene.settle_for(QUIET_PERIOD);
    assert_eq!(
        focus_name(&scene.window).as_deref(),
        Some(expected),
        "{chord} keeps the focus"
    );
}

/// Opens a scene with X focus and the focus on the named widget.
fn open_on(content: &OwnedWidget, first: &WidgetState) -> Scene {
    let scene = Scene::open(content);
    scene.focus_native();
    assert!(first.grab_focus().unwrap());
    assert!(scene.settle_until(|| first.has_focus()));
    scene
}

/// Logs set-focus emissions as "set-focus:<name or none>".
fn trace_set_focus(window: &Window, log: &NameLog) {
    let sink = log.clone();
    window.connect_set_focus(false, move |request| {
        let target = request.target.as_ref().map_or("none".to_owned(), |target| {
            target.widget_state().get_name().to_string()
        });
        sink.push(&format!("set-focus:{target}"));
    });
}

#[test]
fn tab_and_shift_tab_walk_nested_boxes_in_allocation_order_and_wrap() {
    on_scenario_stack(|| {
        let [a, b, c, d, e] = ["a", "b", "c", "d", "e"].map(cell);
        let top = row_of(&[owned(&a), owned(&b)]);
        let inner = column_of(&[owned(&d), owned(&e)]);
        let bottom = row_of(&[owned(&c), OwnedWidget::new(inner)]);
        let content = column_of(&[OwnedWidget::new(top), OwnedWidget::new(bottom)]);
        let scene = open_on(&OwnedWidget::new(content), &a.widget());
        for name in ["b", "c", "d", "e", "a"] {
            step(&scene, "Tab", name);
        }
        for name in ["e", "d", "c", "b", "a"] {
            step(&scene, "shift+Tab", name);
        }
        // Control+Tab and Control+Shift+Tab are the same bindings.
        step(&scene, "ctrl+Tab", "b");
        step(&scene, "ctrl+shift+Tab", "a");
    });
}

#[test]
fn tab_order_follows_grid_geometry_and_mirrors_columns_right_to_left() {
    on_scenario_stack(|| {
        let grid = Grid::new();
        let [a, b, c, d] = ["a", "b", "c", "d"].map(cell);
        // Attached in scrambled order: d, a, c, b at (1,1), (0,0), (0,1), (1,0).
        for (widget, left, top) in [(&d, 1, 1), (&a, 0, 0), (&c, 0, 1), (&b, 1, 0)] {
            grid.attach(
                widget.widget(),
                GridAttachment::new(left, top, 1, 1).unwrap(),
            )
            .unwrap();
        }
        let scene = open_on(&OwnedWidget::new(grid.clone()), &a.widget());
        for name in ["b", "c", "d", "a"] {
            step(&scene, "Tab", name);
        }
        grid.widget()
            .set_direction(Some(WidgetLayoutDirection::RightToLeft))
            .unwrap();
        assert!(scene.settle_until(|| { a.widget().allocation().x > b.widget().allocation().x }));
        // Right to left mirrors the columns and the tab sort alike: the logical order stays.
        for name in ["b", "c", "d", "a"] {
            step(&scene, "Tab", name);
        }
    });
}

#[test]
fn arrow_keys_move_by_geometry_and_stop_at_the_edges_without_wrapping() {
    on_scenario_stack(|| {
        let grid = Grid::new();
        let [a, b, c, d] = ["a", "b", "c", "d"].map(cell);
        for (widget, left, top) in [(&a, 0, 0), (&b, 1, 0), (&c, 0, 1), (&d, 1, 1)] {
            grid.attach(
                widget.widget(),
                GridAttachment::new(left, top, 1, 1).unwrap(),
            )
            .unwrap();
        }
        let scene = open_on(&OwnedWidget::new(grid), &a.widget());
        let log = NameLog::default();
        trace_set_focus(&scene.window, &log);
        step(&scene, "Right", "b");
        step(&scene, "Down", "d");
        step(&scene, "Left", "c");
        step(&scene, "Up", "a");
        // Keypad arrows and Control+arrows are bound too.
        step(&scene, "KP_Down", "c");
        step(&scene, "ctrl+Right", "d");
        log.clear();
        // At the bottom-right corner Down and Right fail: no wrap and no set-focus.
        stays(&scene, "Down", "d");
        stays(&scene, "Right", "d");
        assert!(log.names().is_empty(), "{:?}", log.names());
    });
}

#[test]
fn tab_keys_emit_move_focus_on_the_window_with_the_bound_direction() {
    on_scenario_stack(|| {
        let [a, b] = ["a", "b"].map(cell);
        let content = column_of(&[owned(&a), owned(&b)]);
        let scene = open_on(&OwnedWidget::new(content), &a.widget());
        let log = NameLog::default();
        let sink = log.clone();
        scene
            .toplevel()
            .connect_move_focus(move |request| {
                sink.push(&format!("{:?}", request.direction));
            })
            .unwrap();
        for chord in [
            "Tab",
            "shift+Tab",
            "ctrl+Tab",
            "ctrl+shift+Tab",
            "Down",
            "Up",
        ] {
            scene.key(chord);
        }
        assert!(scene.settle_until(|| log.len() == 6), "{:?}", log.names());
        assert_eq!(
            log.names(),
            [
                "TabForward",
                "TabBackward",
                "TabForward",
                "TabBackward",
                "Down",
                "Up"
            ]
        );
        // A key the window does not bind emits nothing.
        scene.key("x");
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(log.len(), 6);
    });
}

#[test]
fn tab_wrap_clears_the_focus_then_focuses_the_first_widget() {
    on_scenario_stack(|| {
        let [a, b, c] = ["a", "b", "c"].map(cell);
        let column = column_of(&[owned(&a), owned(&b), owned(&c)]);
        column.widget().set_name(Some("column")).unwrap();
        let scene = open_on(&OwnedWidget::new(column.clone()), &c.widget());
        let log = NameLog::default();
        trace_set_focus(&scene.window, &log);
        step(&scene, "Tab", "a");
        assert_eq!(log.names(), ["set-focus:none", "set-focus:a"]);
        // Shift+Tab from the first widget wraps to the last the same way.
        log.clear();
        step(&scene, "shift+Tab", "c");
        assert_eq!(log.names(), ["set-focus:none", "set-focus:c"]);
        // child_focus on the toplevel wraps as the binding does.
        assert!(
            scene
                .toplevel()
                .child_focus(WidgetFocusDirection::TabForward)
                .unwrap()
        );
        assert_eq!(focus_name(&scene.window).as_deref(), Some("a"));
        // An arrow from the edge returns FALSE and keeps the focus.
        assert!(
            !scene
                .toplevel()
                .child_focus(WidgetFocusDirection::Up)
                .unwrap()
        );
        assert_eq!(focus_name(&scene.window).as_deref(), Some("a"));
    });
}

#[test]
fn insensitive_hidden_and_unfocusable_widgets_are_skipped() {
    on_scenario_stack(|| {
        let [a, insensitive, hidden, plain, nested, z] =
            ["a", "insensitive", "hidden", "plain", "nested", "z"].map(cell);
        plain.widget().set_can_focus(false).unwrap();
        // A focusable child of an insensitive container is skipped with it.
        let locked = column_of(&[owned(&nested)]);
        let content = column_of(&[
            owned(&a),
            owned(&insensitive),
            owned(&hidden),
            owned(&plain),
            OwnedWidget::new(locked.clone()),
            owned(&z),
        ]);
        let scene = open_on(&OwnedWidget::new(content), &a.widget());
        insensitive.widget().set_sensitive(false).unwrap();
        hidden.widget().hide().unwrap();
        locked.widget().set_sensitive(false).unwrap();
        step(&scene, "Tab", "z");
        step(&scene, "shift+Tab", "a");
        // Sensitive again, the nested child joins the chain in order.
        locked.widget().set_sensitive(true).unwrap();
        step(&scene, "Tab", "nested");
    });
}

#[test]
fn set_focus_chain_orders_tab_but_arrows_still_sort_its_members_by_geometry() {
    on_scenario_stack(|| {
        let [a, b, c, d] = ["a", "b", "c", "d"].map(cell);
        let column = column_of(&[owned(&a), owned(&b), owned(&c), owned(&d)]);
        let widget = column.widget();
        widget
            .set_focus_chain(&[d.widget(), b.widget(), a.widget()])
            .unwrap();
        assert_eq!(
            widget
                .get_focus_chain()
                .unwrap()
                .iter()
                .map(|member| member.get_name().to_string())
                .collect::<Vec<_>>(),
            ["d", "b", "a"]
        );
        let scene = open_on(&OwnedWidget::new(column.clone()), &d.widget());
        // Tab follows the chain; c is not in it.
        step(&scene, "Tab", "b");
        step(&scene, "Tab", "a");
        step(&scene, "Tab", "d");
        step(&scene, "shift+Tab", "a");
        // Arrows sort the chain by geometry: from a, Down skips c and b is next.
        step(&scene, "Down", "b");
        step(&scene, "Down", "d");
        widget.unset_focus_chain();
        assert!(widget.get_focus_chain().is_none());
        step(&scene, "shift+Tab", "c");
    });
}

#[test]
fn containers_remember_the_focus_child_and_resume_traversal_inside_it() {
    on_scenario_stack(|| {
        let [a1, a2, a3, b1, b2] = ["a1", "a2", "a3", "b1", "b2"].map(cell);
        let left = column_of(&[owned(&a1), owned(&a2), owned(&a3)]);
        let right = column_of(&[owned(&b1), owned(&b2)]);
        let outer = row_of(&[
            OwnedWidget::new(left.clone()),
            OwnedWidget::new(right.clone()),
        ]);
        let scene = open_on(&OwnedWidget::new(outer.clone()), &a2.widget());
        let remembered = |container: &WidgetState| {
            container
                .get_focus_child()
                .map(|child| child.get_name().to_string())
        };
        let (left, right, outer) = (left.widget(), right.widget(), outer.widget());
        left.set_name(Some("left")).unwrap();
        right.set_name(Some("right")).unwrap();
        outer.set_name(Some("outer")).unwrap();
        // grab_focus records the whole path, from the window down to the focus widget.
        assert_eq!(remembered(&scene.toplevel()).as_deref(), Some("outer"));
        assert_eq!(remembered(&outer).as_deref(), Some("left"));
        assert_eq!(remembered(&left).as_deref(), Some("a2"));
        assert!(right.get_focus_child().is_none());
        // Tab resumes after a2 inside the left column, then leaves it for the right one.
        step(&scene, "Tab", "a3");
        step(&scene, "Tab", "b1");
        assert!(left.get_focus_child().is_none(), "the old path is cleared");
        assert_eq!(remembered(&right).as_deref(), Some("b1"));
        assert_eq!(remembered(&outer).as_deref(), Some("right"));
        // Unsetting the window focus clears the remembered path; Tab starts again at the top.
        scene.window.set_focus(None).unwrap();
        assert!(right.get_focus_child().is_none() && outer.get_focus_child().is_none());
        assert!(scene.toplevel().get_focus_child().is_none());
        step(&scene, "Tab", "a1");
    });
}

#[test]
fn focus_adjustments_scroll_the_new_focus_child_into_view() {
    on_scenario_stack(|| {
        let cells = ["a", "b", "c", "d", "e"].map(cell);
        let column = column_of(&cells.iter().map(owned).collect::<Vec<_>>());
        let adjustment =
            Adjustment::new(0.0, 0.0, SCROLL_UPPER, STEP_INCREMENT, PAGE_SIZE, PAGE_SIZE).unwrap();
        column
            .widget()
            .set_focus_vadjustment(Some(adjustment.clone()));
        assert!(column.widget().get_focus_vadjustment().is_some());
        let scene = open_on(&OwnedWidget::new(column.clone()), &cells[0].widget());
        assert_eq!(adjustment.get_value(), 0.0, "a is already in the page");
        for name in ["b", "c", "d"] {
            step(&scene, "Tab", name);
        }
        // clamp_page(top, bottom) of d: the page ends at d's bottom edge.
        let d = cells[3].widget().allocation();
        let bottom = f64::from(d.y + d.height);
        assert_eq!(adjustment.get_value(), bottom - PAGE_SIZE);
        // Moving back up to a scrolls back to its top edge.
        for name in ["c", "b", "a"] {
            step(&scene, "shift+Tab", name);
        }
        assert_eq!(
            adjustment.get_value(),
            f64::from(cells[0].widget().allocation().y)
        );
        column.widget().set_focus_vadjustment(None);
        assert!(column.widget().get_focus_vadjustment().is_none());
    });
}

#[test]
fn notebook_chain_is_tabs_then_page_and_arrows_on_the_tabs_switch_pages() {
    on_scenario_stack(|| {
        let [before, inside, second, after] = ["before", "inside", "second", "after"].map(cell);
        let notebook = Notebook::new();
        notebook.widget().set_name(Some("notebook")).unwrap();
        for (page, tab) in [(&inside, "one"), (&second, "two")] {
            let label = OwnedWidget::new(Label::new(tab));
            notebook.append_page(&owned(page), &label).unwrap();
        }
        let content = column_of(&[
            owned(&before),
            OwnedWidget::new(notebook.clone()),
            owned(&after),
        ]);
        let scene = open_on(&OwnedWidget::new(content), &before.widget());
        step(&scene, "Tab", "notebook");
        step(&scene, "Tab", "inside");
        step(&scene, "Tab", "after");
        step(&scene, "shift+Tab", "inside");
        step(&scene, "shift+Tab", "notebook");
        // With the tabs focused, Right moves to the next page and keeps the focus on the tabs.
        scene.key("Right");
        assert!(scene.settle_until(|| notebook.current_page() == 1));
        assert_eq!(focus_name(&scene.window).as_deref(), Some("notebook"));
        step(&scene, "Tab", "second");
    });
}

#[test]
fn tree_view_takes_the_focus_first_and_shift_tab_reaches_its_headers() {
    on_scenario_stack(|| {
        let [before, after] = ["before", "after"].map(cell);
        let store = named_list(&["row"]);
        let view = TreeView::new_with_model(&store).unwrap();
        view.widget().set_name(Some("view")).unwrap();
        let mut buttons = Vec::new();
        for title in ["first", "second"] {
            let (column, _) = name_column(title);
            column.set_clickable(true);
            view.append_column(&column).unwrap();
            let button = column.get_button().widget().clone();
            button.set_name(Some(title)).unwrap();
            buttons.push(button);
        }
        let content = column_of(&[
            owned(&before),
            OwnedWidget::new(view.clone()),
            owned(&after),
        ]);
        let scene = open_on(&OwnedWidget::new(content), &before.widget());
        assert!(scene.settle_until(|| buttons.iter().all(WidgetState::get_mapped)));
        // Tab enters the rows, not the headers, and leaves after them.
        step(&scene, "Tab", "view");
        step(&scene, "Tab", "after");
        step(&scene, "shift+Tab", "view");
        // From the focused rows Shift+Tab focuses the first header; Right steps along them.
        step(&scene, "shift+Tab", "first");
        assert!(view.widget().get_focus_child().is_some());
        step(&scene, "Right", "second");
        stays(&scene, "Right", "second");
        step(&scene, "Tab", "view");
        // The focused header became the focus column, so Shift+Tab returns to it.
        step(&scene, "shift+Tab", "second");
        // Up from a header leaves the view; the box moves on to the widget above.
        step(&scene, "Up", "before");
    });
}

#[test]
fn paned_traversal_runs_through_both_panes() {
    on_scenario_stack(|| {
        let [a, b, c, d] = ["a", "b", "c", "d"].map(cell);
        let paned = Paned::horizontal();
        paned
            .add_first(OwnedWidget::new(column_of(&[owned(&a), owned(&b)])))
            .unwrap();
        paned
            .add_second(OwnedWidget::new(column_of(&[owned(&c), owned(&d)])))
            .unwrap();
        let scene = open_on(&OwnedWidget::new(paned.clone()), &a.widget());
        step(&scene, "Tab", "b");
        step(&scene, "Tab", "c");
        step(&scene, "Tab", "d");
        step(&scene, "Tab", "a");
        // Arrows cross the panes beside the old focus: a sits left of c, b left of d.
        step(&scene, "Right", "c");
        step(&scene, "Down", "d");
        step(&scene, "Left", "b");
    });
}

#[test]
fn keynav_failed_runs_when_an_entry_cursor_cannot_move_and_the_class_rings_the_bell() {
    on_scenario_stack(|| {
        let entry = Entry::new("ab").unwrap();
        entry.widget().set_name(Some("entry")).unwrap();
        let next = cell("next");
        let content = row_of(&[OwnedWidget::new(entry.clone()), owned(&next)]);
        let scene = open_on(&OwnedWidget::new(content), &entry.widget());
        entry.editable().set_position(None);
        let log = NameLog::default();
        let answer = Rc::new(Cell::new(true));
        let sink = log.clone();
        let reply = answer.clone();
        entry.widget().connect_keynav_failed(move |request| {
            sink.push(&format!("keynav-failed:{:?}", request.direction));
            reply.get()
        });
        let sink = log.clone();
        entry.widget().connect_keynav_failed_after(move |_| {
            sink.push("after");
            false
        });
        // Handled by the handler: the focus stays in the entry.
        stays(&scene, "Right", "entry");
        assert_eq!(log.names(), ["keynav-failed:Right"]);
        // Unhandled: the class handler still claims an arrow (bell, TRUE), which ends the
        // emission before the after handler, so the entry keeps the focus.
        answer.set(false);
        stays(&scene, "Right", "entry");
        assert_eq!(log.names(), ["keynav-failed:Right", "keynav-failed:Right"]);
        // A cursor that can move emits nothing; the toplevel fallback then moves rightward.
        log.clear();
        stays(&scene, "Left", "entry");
        assert!(log.names().is_empty(), "{:?}", log.names());
        assert!(
            scene
                .toplevel()
                .child_focus(WidgetFocusDirection::Right)
                .unwrap()
        );
        assert_eq!(focus_name(&scene.window).as_deref(), Some("next"));
    });
}

#[test]
fn a_newly_mapped_window_focuses_the_first_focusable_widget_in_tab_order() {
    on_scenario_stack(|| {
        let label = Label::new("caption");
        let insensitive = Button::new("off");
        insensitive.widget().set_sensitive(false).unwrap();
        let hidden = Button::new("hidden");
        hidden.widget().set_no_show_all(true).unwrap();
        let plain = named_event_box("plain", CELL_WIDTH, CELL_HEIGHT);
        let entry = Entry::new("").unwrap();
        entry.widget().set_name(Some("entry")).unwrap();
        let last = Button::new("last");
        let content = column_of(&[
            OwnedWidget::new(label),
            OwnedWidget::new(insensitive),
            OwnedWidget::new(hidden),
            OwnedWidget::new(plain),
            OwnedWidget::new(entry.clone()),
            OwnedWidget::new(last),
        ]);
        let scene = Scene::open(&OwnedWidget::new(content));
        assert_eq!(focus_name(&scene.window).as_deref(), Some("entry"));
        assert!(entry.widget().is_focus());
    });
}

#[test]
fn a_window_without_focusable_widgets_keeps_no_focus_and_tab_changes_nothing() {
    on_scenario_stack(|| {
        let plain = named_event_box("plain", CELL_WIDTH, CELL_HEIGHT);
        let content = column_of(&[owned(&plain), OwnedWidget::new(Label::new("text"))]);
        let scene = Scene::open(&OwnedWidget::new(content));
        scene.focus_native();
        assert!(scene.window.get_focus().is_none());
        scene.key("Tab");
        scene.key("Down");
        scene.settle_for(QUIET_PERIOD);
        assert!(scene.window.get_focus().is_none());
        assert!(scene.toplevel().get_focus_child().is_none());
    });
}

#[test]
fn child_focus_enters_containers_and_a_focusable_container_takes_the_focus_itself() {
    on_scenario_stack(|| {
        let [a, b] = ["a", "b"].map(cell);
        let holder = EventBox::new();
        holder.widget().set_name(Some("holder")).unwrap();
        holder.add(&owned(&b)).unwrap();
        let column = column_of(&[owned(&a), OwnedWidget::new(holder.clone())]);
        let scene = open_on(&OwnedWidget::new(column.clone()), &a.widget());
        let direction = WidgetFocusDirection::TabForward;
        // A container that cannot focus passes the move to its children.
        assert!(holder.widget().child_focus(direction).unwrap());
        assert_eq!(focus_name(&scene.window).as_deref(), Some("b"));
        assert!(
            !holder.widget().child_focus(direction).unwrap(),
            "b is last"
        );
        // A focusable container takes the focus, then returns FALSE once it has it.
        holder.widget().set_can_focus(true).unwrap();
        assert!(holder.widget().child_focus(direction).unwrap());
        assert_eq!(focus_name(&scene.window).as_deref(), Some("holder"));
        assert!(!holder.widget().child_focus(direction).unwrap());
        // The box resumes after its remembered child and fails at the end.
        assert!(
            !column
                .widget()
                .child_focus(WidgetFocusDirection::TabForward)
                .unwrap()
        );
        assert!(
            column
                .widget()
                .child_focus(WidgetFocusDirection::TabBackward)
                .unwrap()
        );
        assert_eq!(focus_name(&scene.window).as_deref(), Some("a"));
    });
}

#[test]
fn a_dialog_skips_labels_and_prefers_its_default_button_on_map() {
    on_scenario_stack(|| {
        let scene = Scene::open(&OwnedWidget::new(cell("host")));
        let environment = scene.runtime.window_environment();
        let dialog = DialogWindow::with_environment(Some("focus"), false, &environment).unwrap();
        let caption = Label::new("selectable caption");
        caption.set_selectable(true).unwrap();
        caption.widget().set_name(Some("caption")).unwrap();
        dialog
            .get_content_area()
            .add(OwnedWidget::new(caption.clone()))
            .unwrap();
        let cancel = dialog.add_button("_Cancel", ResponseId::CANCEL).unwrap();
        cancel.widget().set_name(Some("cancel")).unwrap();
        let ok = dialog.add_button("_OK", ResponseId::OK).unwrap();
        ok.widget().set_name(Some("ok")).unwrap();
        dialog.set_default_response(ResponseId::OK).unwrap();
        let window = dialog.window();
        window.widget().show_all().unwrap();
        // The map finishes asynchronously; its last step chooses the initial focus. The
        // selectable label is passed over, Cancel is reached first, and the default wins.
        assert!(scene.settle_until(|| window.get_focus().is_some()));
        assert_eq!(focus_name(&window).as_deref(), Some("ok"));
        assert!(caption.widget().can_focus());
        window.widget().destroy();
    });
}

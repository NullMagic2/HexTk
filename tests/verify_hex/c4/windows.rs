//! Module: hex_toolkit.tests.verify_hex.c4.windows
//! Purpose: Prove Window chrome slot boundaries, stale chrome geometry, reentrant chrome
//! callbacks and the default/focus activation choice across handler and lifecycle orders.
//! Created: 2026-11-30
//! Architecture: Local Window, HeaderBar, Box, Button and Entry bodies driven through public
//! setters; typed WindowChange observers and Button/Entry activation hooks record the outcome.
//! Default activation follows the GTK 3.24.52 probe V/probes/hex4-c/defact.c.

use crate::hex_h06b_support::Log;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::entry::Entry;
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::header_bar::{HeaderBar, HeaderBarDecorationContext, HeaderBarDecorationKind};
use hex_toolkit::widget::{Button, ButtonAction, Label, WidgetError};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::{
    Window, WindowActivationKind, WindowChangeKind, WindowError, WindowSlot,
    WindowTitlebarDecorationError,
};
use std::cell::RefCell;
use std::rc::Rc;

fn shown_label(text: &str) -> (Label, OwnedWidget) {
    let label = Label::new(text);
    label.widget().set_visible(true).unwrap();
    let owned = OwnedWidget::new(label.clone());
    (label, owned)
}

fn shown_bar() -> (HeaderBar, OwnedWidget) {
    let bar = HeaderBar::new().unwrap();
    bar.widget().set_visible(true).unwrap();
    let owned = OwnedWidget::new(bar.clone());
    (bar, owned)
}

fn decoration_context() -> HeaderBarDecorationContext {
    HeaderBarDecorationContext {
        is_toplevel: true,
        sovereign: true,
        resizable: true,
        deletable: true,
        maximized: false,
        window_icon_available: true,
        application_menu_available: true,
        shell_shows_application_menu: false,
    }
}

fn bounds() -> PixelRect {
    PixelRect::new(0, 0, 100, 80).unwrap()
}

#[test]
fn chrome_slots_refuse_foreign_cyclic_and_cross_slot_bodies_and_keep_both_slots() {
    let window = Window::new();
    let (_, content) = shown_label("content");
    let (_, bar_owned) = shown_bar();
    window.set_child(Some(&content)).unwrap();
    window.set_titlebar(Some(&bar_owned)).unwrap();
    let held = |window: &Window| {
        (
            window
                .child()
                .is_some_and(|child| child.shares_object_with(&content)),
            window
                .titlebar()
                .is_some_and(|bar| bar.shares_object_with(&bar_owned)),
        )
    };

    // The content body cannot also become the titlebar, nor the titlebar the content.
    assert!(window.set_titlebar(Some(&content)).is_err());
    assert!(window.set_child(Some(&bar_owned)).is_err());
    // A body owned by another container, the window itself and another toplevel refuse.
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    let (_, packed) = shown_label("packed");
    column.pack_start(packed.clone(), false, false, 0).unwrap();
    assert!(window.set_child(Some(&packed)).is_err());
    assert!(
        window
            .set_titlebar(Some(&OwnedWidget::new(window.clone())))
            .is_err()
    );
    assert!(
        window
            .set_child(Some(&OwnedWidget::new(Window::new())))
            .is_err()
    );
    assert_eq!(held(&window), (true, true), "refusals leave both slots");
    assert_eq!(
        column.snapshot().children.len(),
        1,
        "the foreign body stays with its container"
    );

    // Same-object writes are no-ops; replacement returns the detached old body, and that
    // body's later destruction does not touch the new slot occupant.
    assert!(window.set_titlebar(Some(&bar_owned)).unwrap().is_none());
    let (_, second_bar) = shown_bar();
    let old = window.set_titlebar(Some(&second_bar)).unwrap().unwrap();
    assert!(old.shares_object_with(&bar_owned));
    assert!(old.widget_state().container_parent().is_none());
    old.widget_state().destroy();
    assert!(
        window
            .titlebar()
            .is_some_and(|bar| bar.shares_object_with(&second_bar))
    );
    // Destroying the current occupant removes only its own slot.
    second_bar.widget_state().destroy();
    assert!(window.titlebar().is_none());
    assert_eq!(held(&window).0, true);
    // A destroyed body cannot be admitted.
    assert!(window.set_titlebar(Some(&bar_owned)).is_err());
    assert!(window.titlebar().is_none());
}

#[test]
fn stale_chrome_geometry_never_picks_removed_hidden_or_destroyed_slots() {
    let window = Window::new();
    let (_, content) = shown_label("content");
    let (_, bar_owned) = shown_bar();
    window.set_child(Some(&content)).unwrap();
    window.set_titlebar(Some(&bar_owned)).unwrap();
    window.widget().set_visible(true).unwrap();
    let geometry = window.chrome_geometry(bounds(), 20).unwrap();
    assert_eq!(
        window.pick_chrome(&geometry, 5, 5),
        Some(WindowSlot::Titlebar)
    );

    // Geometry values are owned; after the titlebar leaves, the old rectangle picks nothing
    // and a new geometry must drop the titlebar height.
    let removed = window.set_titlebar(None).unwrap().unwrap();
    assert!(removed.shares_object_with(&bar_owned));
    assert_eq!(geometry.titlebar.unwrap().height(), 20);
    assert_eq!(window.pick_chrome(&geometry, 5, 5), None);
    assert_eq!(
        window.pick_chrome(&geometry, 5, 30),
        Some(WindowSlot::Content)
    );
    assert_eq!(
        window.chrome_geometry(bounds(), 20),
        Err(WindowError::InvalidTitlebarHeight)
    );
    let flat = window.chrome_geometry(bounds(), 0).unwrap();
    assert_eq!(flat.content, Some(bounds()));

    // A hidden window or slot picks nothing; destruction ends picking for every geometry.
    content.widget_state().set_visible(false).unwrap();
    assert_eq!(window.pick_chrome(&flat, 5, 30), None);
    content.widget_state().set_visible(true).unwrap();
    window.widget().set_visible(false).unwrap();
    assert_eq!(window.pick_chrome(&flat, 5, 30), None);
    window.widget().set_visible(true).unwrap();
    assert_eq!(window.pick_chrome(&flat, 5, 30), Some(WindowSlot::Content));
    window.widget().destroy();
    assert_eq!(window.pick_chrome(&flat, 5, 30), None);
    assert_eq!(window.pick_chrome(&geometry, 5, 30), None);
    assert!(content.widget_state().is_destroyed());
    assert!(
        !removed.widget_state().is_destroyed(),
        "a body detached before destroy is not destroyed with the window"
    );
}

#[test]
fn resizable_snapshots_keep_their_selector_and_plans_need_a_header_bar_titlebar() {
    let window = Window::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    window.connect_changed(move |change| {
        if change.kind == WindowChangeKind::Resizable {
            sink.borrow_mut()
                .push((change.before.resizable, change.after.resizable));
        }
    });
    window.set_resizable(false);
    window.set_resizable(false);
    window.set_resizable(true);
    assert_eq!(*seen.borrow(), [(true, false), (false, true)]);
    let frozen = window.snapshot();
    window.set_resizable(false);
    assert!(frozen.resizable, "an earlier snapshot keeps its selector");

    // A plan needs an admitted HeaderBar titlebar; another body refuses without mutation.
    let context = decoration_context();
    assert!(matches!(
        window.capture_titlebar_decorations(context, None),
        Err(WindowTitlebarDecorationError::Window(
            WindowError::MissingHeaderBar
        ))
    ));
    let (_, label_bar) = shown_label("custom");
    window.set_titlebar(Some(&label_bar)).unwrap();
    assert!(window.capture_titlebar_decorations(context, None).is_err());
    let (bar, bar_owned) = shown_bar();
    bar.set_show_close_button(true);
    window.set_titlebar(Some(&bar_owned)).unwrap();
    let plan = window
        .capture_titlebar_decorations(context, Some("menu:minimize,maximize,close"))
        .unwrap();
    assert!(
        plan.items()
            .iter()
            .all(|item| item.kind != HeaderBarDecorationKind::Maximize),
        "a fixed-size window plans no maximize control"
    );
    window.set_resizable(true);
    let resizable = window
        .capture_titlebar_decorations(context, Some("menu:minimize,maximize,close"))
        .unwrap();
    assert!(
        resizable
            .items()
            .iter()
            .any(|item| item.kind == HeaderBarDecorationKind::Maximize)
    );

    // Destroy keeps the last selector and ignores later writes.
    window.widget().destroy();
    seen.borrow_mut().clear();
    window.set_resizable(false);
    assert!(window.resizable());
    assert!(seen.borrow().is_empty());
}

#[test]
fn chrome_callbacks_run_outside_borrows_and_tolerate_reentrant_replacement_and_destroy() {
    let window = Window::new();
    let (_, first) = shown_label("first");
    let (_, second) = shown_label("second");
    let log = Log::default();
    let replacement = second.clone();
    let weak = window.downgrade();
    let sink = log.clone();
    window.connect_changed(move |change| {
        sink.push(format!("{:?}", change.kind));
        let Some(window) = weak.upgrade() else {
            return;
        };
        // A titlebar change replaces the content from inside the callback.
        if change.kind == WindowChangeKind::Slot(WindowSlot::Titlebar)
            && change.after.titlebar.is_some()
        {
            let _ = window.set_child(Some(&replacement));
            sink.push(format!(
                "inner content {}",
                window
                    .child()
                    .is_some_and(|child| child.shares_object_with(&replacement))
            ));
        }
    });
    window.set_child(Some(&first)).unwrap();
    let (_, bar_owned) = shown_bar();
    window.set_titlebar(Some(&bar_owned)).unwrap();
    let entries = log.take();
    assert_eq!(
        entries
            .iter()
            .filter(|e| e.starts_with("Slot(Content)"))
            .count(),
        2,
        "{entries:?}"
    );
    assert!(
        entries.contains(&"inner content true".to_owned()),
        "{entries:?}"
    );
    assert!(
        window
            .child()
            .is_some_and(|child| child.shares_object_with(&second))
    );
    assert!(first.widget_state().container_parent().is_none());

    // Refused writes deliver nothing.
    assert!(window.set_child(Some(&bar_owned)).is_err());
    assert!(log.take().is_empty());

    // A callback destroying the window during a slot change: no panic, terminal afterwards.
    let doomed = Window::new();
    let weak = doomed.downgrade();
    let seen = Log::default();
    let sink = seen.clone();
    doomed.connect_changed(move |change| {
        sink.push(format!("{:?}", change.kind));
        if change.kind == WindowChangeKind::Slot(WindowSlot::Content) {
            if let Some(window) = weak.upgrade() {
                window.widget().destroy();
            }
        }
    });
    let (child, child_owned) = shown_label("child");
    let _ = doomed.set_child(Some(&child_owned));
    assert!(doomed.widget().is_destroyed());
    assert!(
        child.widget().is_destroyed(),
        "admitted child destroyed with it"
    );
    let entries = seen.take();
    assert_eq!(entries.first().map(String::as_str), Some("Slot(Content)"));
    assert!(entries.contains(&"Destroyed".to_owned()), "{entries:?}");
    assert!(matches!(
        doomed.set_titlebar(Some(&shown_bar().1)),
        Err(WindowError::Widget(WidgetError::Destroyed))
    ));
}

struct DefaultHost {
    window: Window,
    ok: Button,
    other: Button,
    entry: Entry,
    ok_owned: OwnedWidget,
    other_owned: OwnedWidget,
    entry_owned: OwnedWidget,
    column: WidgetBox,
    log: Log,
}

fn default_host() -> DefaultHost {
    let window = Window::new();
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    window
        .set_child(Some(&OwnedWidget::new(column.clone())))
        .unwrap();
    let ok = Button::new("ok");
    let other = Button::new("other");
    let entry = Entry::new("").unwrap();
    let ok_owned = OwnedWidget::new(ok.clone());
    let other_owned = OwnedWidget::new(other.clone());
    let entry_owned = OwnedWidget::new(entry.clone());
    for owned in [&ok_owned, &other_owned, &entry_owned] {
        column.pack_start(owned.clone(), false, false, 0).unwrap();
    }
    window.widget().show_all().unwrap();
    let log = Log::default();
    for (button, name) in [(&ok, "ok"), (&other, "other")] {
        let sink = log.clone();
        button
            .connect_action(ButtonAction::Activate, move |_| sink.push(name))
            .unwrap();
        button.widget().set_can_default(true).unwrap();
    }
    let sink = log.clone();
    entry.connect_activate(move |_| sink.push("entry"));
    window.set_default_widget(Some(&ok_owned)).unwrap();
    DefaultHost {
        window,
        ok,
        other,
        entry,
        ok_owned,
        other_owned,
        entry_owned,
        column,
        log,
    }
}

#[test]
fn default_activation_reads_the_selection_after_unit_handlers_and_never_substitutes() {
    let host = default_host();
    let DefaultHost {
        window, log, ok, ..
    } = &host;
    assert!(window.activate_default());
    assert_eq!(log.take(), ["ok"]);

    // GTK runs activate-default handlers first; the class step reads the default they left.
    let other = host.other_owned.clone();
    let weak = window.downgrade();
    let handler = window.connect_activate_default(move |_| {
        if let Some(window) = weak.upgrade() {
            window.set_default_widget(Some(&other)).unwrap();
        }
    });
    window.emit_activate_action(WindowActivationKind::Default);
    assert_eq!(log.take(), ["other"]);
    assert!(window.disconnect_activate_default(handler));
    window.set_default_widget(Some(&host.ok_owned)).unwrap();

    // An insensitive default falls to the sensitive focus widget (GTK: entry activates).
    ok.widget().set_sensitive(false).unwrap();
    window.set_focus(Some(&host.entry_owned)).unwrap();
    assert!(window.activate_default());
    assert_eq!(log.take(), ["entry"]);
    ok.widget().set_sensitive(true).unwrap();

    // A focused receives-default button takes precedence; without receives-default the
    // default wins; with nothing eligible nothing is substituted.
    window.set_focus(Some(&host.other_owned)).unwrap();
    assert!(window.activate_default());
    assert_eq!(log.take(), ["other"]);
    host.other.widget().set_receives_default(false).unwrap();
    assert!(window.activate_default());
    assert_eq!(log.take(), ["ok"]);
    ok.widget().set_sensitive(false).unwrap();
    host.other.widget().set_sensitive(false).unwrap();
    assert!(!window.activate_default());
    assert!(log.take().is_empty());
    ok.widget().set_sensitive(true).unwrap();
    host.other.widget().set_sensitive(true).unwrap();
    window.set_focus(None).unwrap();

    // Stopping the emission in a handler skips the window's own activation.
    let weak = window.downgrade();
    let stopper = window.connect_activate_default(move |_| {
        if let Some(window) = weak.upgrade() {
            assert!(window.stop_activate_action(WindowActivationKind::Default));
        }
    });
    window.emit_activate_action(WindowActivationKind::Default);
    assert!(log.take().is_empty());
    assert!(window.disconnect_activate_default(stopper));

    // A handler destroying the window: no activation, no panic, and nothing afterwards.
    let weak = window.downgrade();
    window.connect_activate_default(move |_| {
        if let Some(window) = weak.upgrade() {
            window.widget().destroy();
        }
    });
    window.emit_activate_action(WindowActivationKind::Default);
    assert!(log.take().is_empty());
    assert!(!window.activate_default());
    assert!(!window.activate_focus());
    assert!(window.get_default_widget().is_none());
    let _ = &host.entry;
}

#[test]
fn default_permission_is_checked_for_equal_targets_and_live_getters_refuse_departed_buttons() {
    let host = default_host();
    let DefaultHost {
        window, ok, log, ..
    } = &host;
    // gtk_window_set_default checks can-default before comparing (defact probe): an equal
    // target refuses once permission is gone, while the existing selection stays.
    ok.widget().set_can_default(false).unwrap();
    assert!(
        window.get_default_widget().is_some(),
        "later changes keep it"
    );
    assert_eq!(
        window.set_default_widget(Some(&host.ok_owned)),
        Err(WindowError::CannotDefault)
    );
    assert!(window.get_default_button().is_some());
    assert!(window.activate_default());
    assert_eq!(log.take(), ["ok"]);

    // Silent removal from the window: live getters refuse at once, activation fails closed,
    // and reconciliation clears the stale binding exactly once.
    window.set_default_widget(Some(&host.other_owned)).unwrap();
    let removed = host
        .column
        .snapshot()
        .children
        .into_iter()
        .find(|child| child.object.shares_object_with(&host.other_owned))
        .unwrap();
    host.column.remove(removed.id).unwrap();
    assert!(window.get_default_widget().is_none());
    assert!(window.get_default_binding().is_none());
    assert!(!window.activate_default());
    assert!(log.take().is_empty());
    // The window observed the structural removal, so explicit reconciliation finds nothing
    // left to clear (GTK unsets a default that leaves the tree, defact probe).
    assert!(window.snapshot().default_widget.is_none());
    assert!(!window.reconcile_default_widget());

    // A foreign button (another window) is refused as a default and as focus.
    let foreign_window = Window::new();
    let foreign = Button::new("foreign");
    foreign.widget().set_can_default(true).unwrap();
    let foreign_owned = OwnedWidget::new(foreign.clone());
    foreign_window.set_child(Some(&foreign_owned)).unwrap();
    assert!(window.set_focus(Some(&foreign_owned)).is_err());
    let _ = window.set_default_widget(Some(&foreign_owned));
    assert!(!window.activate_default() || log.take().is_empty());
    assert!(log.take().is_empty(), "a foreign default never activates");

    // Destroyed buttons retire; a destroyed window refuses selection.
    ok.widget().set_can_default(true).unwrap();
    window.set_default_widget(Some(&host.ok_owned)).unwrap();
    ok.widget().destroy();
    assert!(window.get_default_widget().is_none());
    assert!(!window.activate_default());
    window.widget().destroy();
    assert!(window.set_default_widget(None).is_err());
    assert!(window.set_focus(None).is_err());
}

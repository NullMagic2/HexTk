//! Module: hex_toolkit.tests.verify_hex.h06b.actions
//! Purpose: Prove direct user actions through concrete ancestry: toggle callbacks before
//! clicks, refusal under hidden, insensitive or destroyed ancestors, and Entry default
//! activation discovered through the live containing Window.
//! Created: 2026-11-24
//! Architecture: Real buttons and entries are packed in real boxes and windows; each action
//! is attempted in every ancestor state and the typed callbacks record what ran and in which
//! order.

use crate::hex_h06b_support::Log;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::entry::Entry;
use hex_toolkit::widget::{Button, ButtonAction, ToggleButton, WidgetError};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;

#[test]
fn toggle_callbacks_precede_click_callbacks_and_both_end_at_destroy() {
    let toggle = ToggleButton::new("t");
    toggle.widget().set_visible(true).unwrap();
    let log = Log::default();
    let sink = log.clone();
    let reader = toggle.clone();
    toggle
        .connect_toggled(move |change| {
            sink.push(format!(
                "toggled {} active={}",
                change.current,
                reader.is_active()
            ))
        })
        .unwrap();
    let sink = log.clone();
    toggle
        .connect_clicked(move |_| sink.push("clicked"))
        .unwrap();
    toggle.button().clicked().unwrap();
    assert_eq!(log.take(), ["toggled true active=true", "clicked"]);
    let nested = toggle.clone();
    let sink = log.clone();
    toggle
        .connect_toggled(move |change| {
            if change.current {
                sink.push("nested");
                nested.set_active(false).unwrap();
            }
        })
        .unwrap();
    toggle.set_active(false).unwrap();
    log.take();
    toggle.button().clicked().unwrap();
    let order = log.take();
    assert_eq!(
        order.first().map(String::as_str),
        Some("toggled true active=true")
    );
    assert!(order.contains(&"nested".to_owned()));
    assert!(
        !toggle.is_active(),
        "the reentrant interruption leaves the toggle off"
    );
    assert_eq!(
        order.last().map(String::as_str),
        Some("clicked"),
        "clicks still come last"
    );
    toggle.widget().destroy();
    assert_eq!(toggle.button().clicked(), Err(WidgetError::Destroyed));
    assert!(toggle.set_active(true).is_err());
    assert!(
        log.take().is_empty(),
        "a destroyed toggle runs no callbacks"
    );
}

#[test]
fn direct_actions_refuse_under_hidden_insensitive_or_destroyed_ancestry() {
    let outer = WidgetBox::new(BoxOrientation::Vertical, 0);
    let inner = WidgetBox::new(BoxOrientation::Vertical, 0);
    let button = Button::new("b");
    outer
        .pack_start(OwnedWidget::new(inner.clone()), false, false, 0)
        .unwrap();
    inner
        .pack_start(OwnedWidget::new(button.clone()), false, false, 0)
        .unwrap();
    OwnedWidget::new(outer.clone()).show_all().unwrap();
    let log = Log::default();
    let sink = log.clone();
    button
        .connect_clicked(move |_| sink.push("clicked"))
        .unwrap();
    button.activate().unwrap();
    assert_eq!(log.take(), ["clicked"], "a user activation clicks");
    outer.widget().set_sensitive(false).unwrap();
    assert_eq!(
        button.activate(),
        Err(WidgetError::Insensitive),
        "insensitive grandparent"
    );
    assert!(!button.widget().is_effectively_sensitive());
    assert!(
        button.clicked().is_ok(),
        "programmatic clicked emission is not a user action, as gtk_button_clicked"
    );
    assert_eq!(log.take(), ["clicked"]);
    outer.widget().set_sensitive(true).unwrap();
    inner.widget().set_visible(false).unwrap();
    assert_eq!(button.activate(), Err(WidgetError::Hidden), "hidden parent");
    inner.widget().set_visible(true).unwrap();
    button.activate().unwrap();
    assert_eq!(log.take(), ["clicked"]);
    outer.widget().destroy();
    assert!(
        button.widget().is_destroyed(),
        "descendants die with the ancestor"
    );
    assert_eq!(button.activate(), Err(WidgetError::Destroyed));
    assert_eq!(button.clicked(), Err(WidgetError::Destroyed));
    assert!(log.take().is_empty());
}

#[test]
fn entries_activate_the_default_of_their_live_containing_window_only() {
    let window = Window::new();
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    window
        .set_child(Some(&OwnedWidget::new(column.clone())))
        .unwrap();
    let entry = Entry::new("text").unwrap();
    let ok = Button::new("OK");
    column
        .pack_start(OwnedWidget::new(entry.clone()), false, false, 0)
        .unwrap();
    column
        .pack_start(OwnedWidget::new(ok.clone()), false, false, 0)
        .unwrap();
    window.widget().show_all().unwrap();
    ok.widget().set_can_default(true).unwrap();
    window.set_default_button(Some(&ok)).unwrap();
    let log = Log::default();
    let sink = log.clone();
    ok.connect_action(ButtonAction::Activate, move |_| sink.push("default"))
        .unwrap();
    let sink = log.clone();
    entry.connect_activate(move |_| sink.push("entry"));
    entry.activate().unwrap();
    assert_eq!(log.take(), ["entry"], "activates-default is off by default");
    entry.set_activates_default(true);
    entry.activate().unwrap();
    assert_eq!(
        log.take(),
        ["entry", "default"],
        "the window default follows the entry"
    );
    let loose = Entry::new("x").unwrap();
    loose.widget().set_visible(true).unwrap();
    loose.set_activates_default(true);
    let sink = log.clone();
    loose.connect_activate(move |_| sink.push("loose"));
    loose.activate().unwrap();
    assert_eq!(log.take(), ["loose"], "no containing window, no default");
    ok.widget().set_sensitive(false).unwrap();
    entry.activate().unwrap();
    assert_eq!(
        log.take(),
        ["entry"],
        "an insensitive default does not activate"
    );
    ok.widget().set_sensitive(true).unwrap();
    window.widget().destroy();
    assert!(
        entry.activate().is_err(),
        "the destroyed entry refuses activation"
    );
    assert!(log.take().is_empty());
}

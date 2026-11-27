//! Module: hex_toolkit.tests.verify_hex.h05b.entry_more
//! Purpose: Prove Entry default activation through its containing Window, lazy buffer acquisition
//! for direct and routed edits, owned display captures that outlive the Entry, and buffer
//! replacement admission with clipped endpoints and reentrant replacement histories.
//! Created: 2026-11-24
//! Architecture: Windows are offscreen (no display); a vertical box holds the Entry and a Button
//! so the Entry finds its containing Window through real concrete ancestry. Captures are the
//! clipboard request payloads, which are owned values.

use crate::hex_h05_support::Log;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::editable::EditableBuffer;
use hex_toolkit::entry::{Entry, EntryClipboardRequest, EntryDisplayKind, EntryError};
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::input::{InputRouter, InputTextAction};
use hex_toolkit::widget::{Button, ButtonAction, WidgetError};
use hex_toolkit::widget_box::{WidgetBox, WidgetBoxChildId};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::cell::RefCell;
use std::rc::Rc;

const DESTROYED: EntryError = EntryError::Widget(WidgetError::Destroyed);

struct Composed {
    window: Window,
    column: WidgetBox,
    entry_id: WidgetBoxChildId,
    entry: Entry,
    button: Button,
    log: Log,
}

fn composed() -> Composed {
    let window = Window::new();
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    let entry = Entry::new("go").unwrap();
    let button = Button::new("Default");
    let entry_id = column.add(OwnedWidget::new(entry.clone())).unwrap();
    column.add(OwnedWidget::new(button.clone())).unwrap();
    window
        .set_child(Some(&OwnedWidget::new(column.clone())))
        .unwrap();
    window.widget().show_all().unwrap();
    button.widget().set_can_default(true).unwrap();
    window
        .set_default_widget(Some(&OwnedWidget::new(button.clone())))
        .unwrap();
    let log = Log::default();
    let sink = log.clone();
    button
        .connect_action(ButtonAction::Activate, move |_| sink.push("default"))
        .unwrap();
    let sink = log.clone();
    entry.connect_activate(move |_| sink.push("entry"));
    Composed {
        window,
        column,
        entry_id,
        entry,
        button,
        log,
    }
}

#[test]
fn containing_window_activation_follows_the_default_focus_and_sensitivity_rules() {
    let scene = composed();
    let (entry, log) = (&scene.entry, &scene.log);
    entry.activate().unwrap();
    assert_eq!(log.take(), ["entry"], "activates-default is off by default");
    entry.set_activates_default(true);
    entry.activate().unwrap();
    assert_eq!(
        log.take(),
        ["entry", "default"],
        "the window default follows the handlers"
    );

    // A focused Entry with an insensitive default never re-activates itself through the window.
    scene
        .window
        .set_focus(Some(&OwnedWidget::new(entry.clone())))
        .unwrap();
    scene.button.widget().set_sensitive(false).unwrap();
    entry.activate().unwrap();
    assert_eq!(
        log.take(),
        ["entry"],
        "recursive default activation is suppressed"
    );
    scene.button.widget().set_sensitive(true).unwrap();

    // The Entry itself as the window default is never forwarded.
    entry.widget().set_can_default(true).unwrap();
    scene
        .window
        .set_default_widget(Some(&OwnedWidget::new(entry.clone())))
        .unwrap();
    entry.activate().unwrap();
    assert_eq!(log.take(), ["entry"]);
    scene
        .window
        .set_default_widget(Some(&OwnedWidget::new(scene.button.clone())))
        .unwrap();

    // An explicit bound Button overrides the window and a refused one never falls back.
    let bound = Button::new("Bound");
    bound.widget().show().unwrap();
    let sink = log.clone();
    bound
        .connect_action(ButtonAction::Activate, move |_| sink.push("bound"))
        .unwrap();
    entry.bind_default_button(Some(&bound)).unwrap();
    entry.activate().unwrap();
    assert_eq!(log.take(), ["entry", "bound"]);
    bound.widget().set_sensitive(false).unwrap();
    assert_eq!(
        entry.activate(),
        Err(EntryError::Widget(WidgetError::Insensitive))
    );
    assert_eq!(log.take(), ["entry"], "no fallback to the window default");
    entry.bind_default_button(None).unwrap();

    // Leaving the window removes the forwarding target; destroying the window ends the Entry.
    scene.column.remove(scene.entry_id).unwrap();
    entry.widget().show().unwrap();
    entry.activate().unwrap();
    assert_eq!(
        log.take(),
        ["entry"],
        "an Entry outside any window has no default"
    );
    scene.column.add(OwnedWidget::new(entry.clone())).unwrap();
    scene.window.widget().destroy();
    assert!(
        entry.widget().is_destroyed(),
        "the window destroys its descendants"
    );
    assert_eq!(entry.activate(), Err(DESTROYED));
    assert!(log.names().is_empty());
}

#[test]
fn lazy_entries_acquire_one_buffer_on_demand_for_direct_and_routed_edits() {
    let entry = Entry::new_lazy().unwrap();
    let log = Log::default();
    let sink = log.clone();
    entry.connect_buffer_changed(move |change| {
        sink.push(format!(
            "buffer:{}->{}",
            change.previous.is_some(),
            change.current.is_some()
        ))
    });
    assert!(entry.peek_buffer().is_none());
    assert_eq!(entry.display_text(), "", "display does not acquire");
    assert_eq!(entry.width_chars(), -1);
    assert!(entry.peek_buffer().is_none());
    assert_eq!(entry.get_text().unwrap(), "", "reading acquires");
    let first = entry.peek_buffer().expect("acquired");
    assert_eq!(log.take(), ["buffer:false->true"]);
    assert_eq!(entry.text_length().unwrap(), 0);
    assert!(log.names().is_empty(), "acquisition happens once");

    let routed = Entry::new_lazy().unwrap();
    routed.widget().show().unwrap();
    let router = InputRouter::new();
    let id = router
        .register_entry(&routed, PixelRect::new(0, 0, 10, 10).unwrap())
        .unwrap();
    router.set_focus(Some(id)).unwrap();
    router
        .text_action(id, InputTextAction::Commit("typed"))
        .unwrap();
    assert_eq!(
        routed.get_text().unwrap(),
        "typed",
        "a routed edit acquires then edits"
    );
    assert_eq!(
        router.text_action(id, InputTextAction::Commit("a\0")),
        Err(hex_toolkit::input::InputError::Entry(EntryError::Editable(
            hex_toolkit::editable::EditableError::EmbeddedNul
        )))
    );
    let hidden = Entry::new_lazy().unwrap();
    assert_eq!(
        hidden.commit_text("x"),
        Err(EntryError::Widget(WidgetError::Hidden))
    );

    entry.widget().destroy();
    assert_ne!(
        entry.peek_buffer(),
        Some(first.clone()),
        "dispose swaps in its own buffer"
    );
    assert_eq!(entry.set_text("late"), Err(DESTROYED));
    assert_eq!(first.text(), "");
}

#[test]
fn display_captures_are_owned_snapshots_without_cleartext_that_outlive_the_entry() {
    let entry = Entry::new("secret").unwrap();
    let captured: Rc<RefCell<Vec<EntryClipboardRequest>>> = Rc::default();
    let sink = captured.clone();
    entry.connect_copy_clipboard(move |request| {
        sink.borrow_mut().push(request.clone());
        true
    });
    entry.editable().select_region(1, Some(4));
    entry.copy_clipboard().unwrap();
    entry.set_visibility(false);
    entry.set_invisible_char('*');
    entry.copy_clipboard().unwrap();
    entry.set_invisible_char('\0');
    entry.copy_clipboard().unwrap();
    entry.set_text("").unwrap();
    entry.set_placeholder_text(Some("hint")).unwrap();
    entry.copy_clipboard().unwrap();
    let weak = entry.downgrade();
    drop(entry);
    assert!(weak.upgrade().is_none(), "captures keep no Entry alive");

    let requests = captured.borrow();
    let rows: Vec<_> = requests
        .iter()
        .map(|request| {
            let display = &request.display;
            (
                display.kind,
                display.text.clone(),
                display.selected_text(),
                (
                    display.selection_anchor,
                    display.cursor,
                    display.character_count,
                ),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            (
                EntryDisplayKind::Text,
                "secret".to_owned(),
                Some("ecr".to_owned()),
                (1, 4, 6)
            ),
            (
                EntryDisplayKind::Masked,
                "******".to_owned(),
                None,
                (1, 4, 6)
            ),
            (EntryDisplayKind::Masked, String::new(), None, (0, 0, 0)),
            (EntryDisplayKind::Masked, String::new(), None, (0, 0, 0)),
        ],
        "masked captures never hold cleartext; clipboard captures are focused, so no hint"
    );
}

#[test]
fn buffer_replacement_clips_endpoints_before_callbacks_and_reentrant_replacement_wins() {
    let entry = Entry::new("a long text").unwrap();
    entry.editable().select_region(2, Some(9));
    let short = EditableBuffer::new("abc").unwrap();
    short.set_max_length_clamped(5);
    let log = Log::default();
    let weak = entry.downgrade();
    let sink = log.clone();
    entry.connect_buffer_changed(move |change| {
        let entry = weak.upgrade().unwrap();
        let bounds = entry.editable().get_selection_bounds();
        sink.push(format!(
            "replaced:{}->{}:{}..{}:{}",
            change
                .previous
                .as_ref()
                .map_or("none".to_owned(), EditableBuffer::text),
            change
                .current
                .as_ref()
                .map_or("none".to_owned(), EditableBuffer::text),
            bounds.anchor,
            bounds.cursor,
            entry.editable().snapshot().max_length
        ));
    });
    entry.set_buffer(&short).unwrap();
    assert_eq!(
        log.take(),
        ["replaced:a long text->abc:2..3:5"],
        "endpoints are clipped to the adopted text before callbacks"
    );
    assert_eq!(entry.editable().get_position(), 0, "the cursor then resets");
    assert_eq!(
        entry.get_max_length().unwrap(),
        5,
        "adoption keeps the limit"
    );

    // Equal authority still publishes; a reentrant replacement inside the callback wins.
    entry.set_buffer(&short).unwrap();
    assert_eq!(log.take(), ["replaced:abc->abc:0..0:5"]);
    let other = EditableBuffer::new("other").unwrap();
    let swap_to = other.clone();
    let weak = entry.downgrade();
    let swapped = Rc::new(std::cell::Cell::new(false));
    let once = swapped.clone();
    entry.connect_buffer_changed(move |_| {
        if !once.replace(true) {
            weak.upgrade().unwrap().set_buffer(&swap_to).unwrap();
        }
    });
    let third = EditableBuffer::new("third").unwrap();
    entry.set_buffer(&third).unwrap();
    assert_eq!(
        entry.peek_buffer(),
        Some(other),
        "the nested replacement is final"
    );
    let names = log.take();
    assert_eq!(names.len(), 2, "{names:?}");
    assert!(names[0].starts_with("replaced:abc->third"), "{names:?}");
    assert!(names[1].starts_with("replaced:third->other"), "{names:?}");
    assert_eq!(
        third.text(),
        "third",
        "replaced authorities are never edited"
    );
}

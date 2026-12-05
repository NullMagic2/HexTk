//! Module: hex_toolkit.tests.verify_hex.fb.entry
//! Purpose: Verify delayed Entry paste requests (current-selection default, strict attachment,
//! unchanged-source guard, once-only completion) and the reported containing-Window activation.
//! Created: 2026-12-02
//! Architecture: Shown, unparented entries take requests; the source changes between request
//! and completion (selection moves, buffer swaps, restored edits, masking), then completion
//! reports are compared with the entry's final state.

use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::editable::{EditableBuffer, EditableError};
use hex_toolkit::entry::{
    Entry, EntryError, EntryPastePolicy, EntryPasteRefusal, EntryWindowActivationCondition,
};
use hex_toolkit::widget::{Button, ButtonAction, WidgetError};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::{Window, WindowDefaultTarget};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn shown_entry(text: &str) -> Entry {
    let entry = Entry::new(text).unwrap();
    entry.widget().set_visible(true).unwrap();
    entry
}

#[test]
fn a_default_delayed_paste_uses_the_selection_current_at_completion_once() {
    let entry = shown_entry("hello world");
    entry.editable().select_region(0, Some(5));
    let request = entry.request_paste(EntryPastePolicy::default()).unwrap();
    assert_eq!(request.source().policy, EntryPastePolicy::CurrentSelection);
    entry.editable().select_region(6, Some(11));
    let completion = request.complete("there\nsecond line");
    assert_eq!(completion.result, Ok(()));
    assert_eq!(entry.get_text().unwrap(), "hello there\nsecond line");
    let before = completion.precommit.expect("display before the paste");
    assert_eq!(
        (before.cursor, before.selection_anchor),
        (11, 6),
        "current selection"
    );
    let ending = completion.ending.expect("display after callbacks");
    assert_eq!(ending.display_text, entry.display_text());
    assert_eq!(
        completion.text, "there\nsecond line",
        "the original input is kept"
    );
    assert!(request.is_consumed());
    let again = request.complete("x");
    assert_eq!(again.result, Err(EntryPasteRefusal::AlreadyCompleted));
    assert!(again.precommit.is_none() && again.ending.is_none());
    assert_eq!(entry.get_text().unwrap(), "hello there\nsecond line");

    entry.set_truncate_multiline(true);
    entry.editable().set_position(Some(0));
    let request = entry
        .request_paste(EntryPastePolicy::CurrentSelection)
        .unwrap();
    entry.get_buffer().unwrap().set_text("swapped").unwrap();
    let replacement = EditableBuffer::new("other buffer").unwrap();
    entry.set_buffer(&replacement).unwrap();
    entry.editable().set_position(Some(5));
    let completion = request.complete("A\nB");
    assert_eq!(
        completion.result,
        Ok(()),
        "the default uses the current authority"
    );
    assert_eq!(
        replacement.text(),
        "otherA buffer",
        "first line only, current buffer"
    );
}

#[test]
fn completion_rechecks_the_live_editing_policy_before_pasting() {
    let entry = shown_entry("abc");
    let readonly = entry
        .request_paste(EntryPastePolicy::CurrentSelection)
        .unwrap();
    entry.editable().set_editable(false);
    assert_eq!(
        entry
            .request_paste(EntryPastePolicy::CurrentSelection)
            .unwrap_err(),
        EntryError::Editable(EditableError::ReadOnly)
    );
    let refused = readonly.complete("zz");
    assert_eq!(
        refused.result,
        Err(EntryPasteRefusal::NotEditable(EntryError::Editable(
            EditableError::ReadOnly
        )))
    );
    assert!(refused.precommit.is_none(), "refused before any paste");
    assert_eq!(refused.ending.unwrap().display_text, "abc");
    entry.editable().set_editable(true);
    let hidden = entry
        .request_paste(EntryPastePolicy::CurrentSelection)
        .unwrap();
    entry.widget().set_visible(false).unwrap();
    assert!(matches!(
        hidden.complete("zz").result,
        Err(EntryPasteRefusal::NotEditable(EntryError::Widget(_)))
    ));
    assert_eq!(entry.get_text().unwrap(), "abc");
    entry.widget().set_visible(true).unwrap();
    let insensitive = entry
        .request_paste(EntryPastePolicy::CurrentSelection)
        .unwrap();
    entry.widget().set_sensitive(false).unwrap();
    assert_eq!(
        insensitive.complete("zz").result,
        Err(EntryPasteRefusal::NotEditable(EntryError::Widget(
            WidgetError::Insensitive
        )))
    );
    entry.widget().set_sensitive(true).unwrap();
    let destroyed = entry
        .request_paste(EntryPastePolicy::CurrentSelection)
        .unwrap();
    entry.widget().destroy();
    assert!(matches!(
        destroyed.complete("zz").result,
        Err(EntryPasteRefusal::NotEditable(_))
    ));
    let gone = {
        let short = shown_entry("short");
        let request = short
            .request_paste(EntryPastePolicy::CurrentSelection)
            .unwrap();
        short.widget().destroy();
        request
    };
    let completion = gone.complete("zz");
    assert_eq!(completion.result, Err(EntryPasteRefusal::EntryGone));
    assert!(
        completion.ending.is_none(),
        "a dropped entry has no display"
    );
    assert!(gone.is_consumed());
}

#[test]
fn strict_pastes_refuse_reassigned_buffers_and_same_buffer_reattachment() {
    let entry = shown_entry("strict");
    let original = entry.get_buffer().unwrap();
    let request = entry
        .request_paste(EntryPastePolicy::StrictAttachment)
        .unwrap();
    let generation = request.source().attachment_generation;
    entry
        .set_buffer(&EditableBuffer::new("temp").unwrap())
        .unwrap();
    entry.set_buffer(&original).unwrap();
    assert!(entry.editable().attachment_generation() > generation);
    let completion = request.complete("X");
    assert_eq!(completion.result, Err(EntryPasteRefusal::AttachmentChanged));
    assert_eq!(original.text(), "strict", "ABA is refused, nothing pasted");

    let request = entry
        .request_paste(EntryPastePolicy::StrictAttachment)
        .unwrap();
    let other = EditableBuffer::new("other").unwrap();
    entry.set_buffer(&other).unwrap();
    assert_eq!(
        request.complete("X").result,
        Err(EntryPasteRefusal::AttachmentChanged)
    );
    assert_eq!(other.text(), "other");

    let request = entry
        .request_paste(EntryPastePolicy::StrictAttachment)
        .unwrap();
    entry.editable().set_position(Some(5));
    entry.get_buffer().unwrap().insert_text(0, ">").unwrap();
    let completion = request.complete("X");
    assert_eq!(
        completion.result,
        Ok(()),
        "edits within the attachment are allowed"
    );
    assert_eq!(
        other.text(),
        ">otherX",
        "the cursor moved with the insertion before it"
    );
}

#[test]
fn unchanged_source_pastes_refuse_restored_edits_and_presentation_changes_without_cleartext() {
    let entry = shown_entry("secret");
    entry.set_visibility(false);
    let request = entry
        .request_paste(EntryPastePolicy::UnchangedSource)
        .unwrap();
    entry.editable().set_position(Some(3));
    entry.editable().set_position(Some(0));
    let completion = request.complete("X");
    assert_eq!(
        completion.result,
        Err(EntryPasteRefusal::SourceChanged),
        "a restored cursor still advanced the revision"
    );
    let ending = completion.ending.unwrap();
    assert!(
        !ending.display_text.contains("secret"),
        "masked display only"
    );
    assert_eq!(ending.display_text.chars().count(), 6);

    let request = entry
        .request_paste(EntryPastePolicy::UnchangedSource)
        .unwrap();
    entry.set_visibility(true);
    entry.set_visibility(false);
    assert_eq!(
        request.complete("X").result,
        Err(EntryPasteRefusal::SourceChanged),
        "a restored presentation advanced the epoch"
    );
    let epoch = entry.presentation_epoch();
    entry.set_visibility(false);
    entry.set_truncate_multiline(false);
    assert_eq!(entry.presentation_epoch(), epoch, "no-ops keep the epoch");
    let request = entry
        .request_paste(EntryPastePolicy::UnchangedSource)
        .unwrap();
    entry.set_truncate_multiline(true);
    entry.set_truncate_multiline(false);
    assert_eq!(
        request.complete("X").result,
        Err(EntryPasteRefusal::SourceChanged)
    );
    let request = entry
        .request_paste(EntryPastePolicy::UnchangedSource)
        .unwrap();
    let completion = request.complete("X");
    assert_eq!(completion.result, Ok(()));
    let precommit = completion.precommit.unwrap();
    assert_eq!(precommit.identity, request.source().identity);
    assert!(!precommit.display_text.contains("secret"));
    assert_eq!(entry.get_text().unwrap(), "Xsecret");
}

#[test]
fn completion_reports_keep_the_post_callback_ending_and_refused_edits() {
    let entry = shown_entry("abc");
    let weak = entry.downgrade();
    let log = Rc::new(RefCell::new(Vec::new()));
    let sink = log.clone();
    entry.editable().connect_text_changed(move |snapshot| {
        sink.borrow_mut().push(snapshot.text.clone());
        if let Some(entry) = weak.upgrade() {
            if snapshot.text.starts_with("Z") {
                entry.editable().set_position(Some(1));
            }
        }
    });
    let request = entry
        .request_paste(EntryPastePolicy::CurrentSelection)
        .unwrap();
    let completion = request.complete("Z");
    assert_eq!(*log.borrow(), ["Zabc"]);
    let ending = completion.ending.unwrap();
    assert_eq!(
        ending.cursor, 1,
        "the ending is read after the callback moved it"
    );
    assert_eq!(completion.precommit.unwrap().character_count, 3);
    let request = entry
        .request_paste(EntryPastePolicy::CurrentSelection)
        .unwrap();
    entry.get_buffer().unwrap().set_max_length_clamped(4);
    let completion = request.complete("long");
    assert_eq!(
        completion.result,
        Ok(()),
        "the buffer gate admits nothing silently"
    );
    assert_eq!(entry.get_text().unwrap(), "Zabc");
}

#[test]
fn reported_window_activation_keeps_the_original_window_default_condition_and_result() {
    let window = Window::new();
    window.set_title(Some("fb activation")).unwrap();
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    window
        .set_child(Some(&OwnedWidget::new(column.clone())))
        .unwrap();
    let ok = Button::new("ok");
    let entry = Entry::new("").unwrap();
    let ok_owned = OwnedWidget::new(ok.clone());
    let entry_owned = OwnedWidget::new(entry.clone());
    column
        .pack_start(ok_owned.clone(), false, false, 0)
        .unwrap();
    column
        .pack_start(entry_owned.clone(), false, false, 0)
        .unwrap();
    window.widget().show_all().unwrap();
    ok.widget().set_can_default(true).unwrap();
    let presses = Rc::new(Cell::new(0));
    let sink = presses.clone();
    ok.connect_action(ButtonAction::Activate, move |_| sink.set(sink.get() + 1))
        .unwrap();
    window.set_default_widget(Some(&ok_owned)).unwrap();
    entry.set_activates_default(true);
    let report = entry.activate_containing_window().unwrap().unwrap();
    assert_eq!(report.condition, EntryWindowActivationCondition::Admitted);
    assert_eq!(report.activated, Some(true));
    assert_eq!(report.window.title().as_deref(), Some("fb activation"));
    let captured = match &report.default {
        Some(WindowDefaultTarget::Widget(target)) => target.shares_object_with(&ok_owned),
        Some(WindowDefaultTarget::Button(button)) => button.label() == "ok",
        None => false,
    };
    assert!(
        captured,
        "the default captured before activation is retained"
    );
    assert_eq!(presses.get(), 1);

    ok.widget().set_sensitive(false).unwrap();
    window.set_focus(Some(&entry_owned)).unwrap();
    let report = entry.activate_containing_window().unwrap().unwrap();
    assert_eq!(
        report.condition,
        EntryWindowActivationCondition::FocusedWithoutSensitiveDefault
    );
    assert_eq!(report.activated, None, "refused without asking the window");
    ok.widget().set_sensitive(true).unwrap();
    entry.widget().set_can_default(true).unwrap();
    window.set_default_widget(Some(&entry_owned)).unwrap();
    let report = entry.activate_containing_window().unwrap().unwrap();
    assert_eq!(
        report.condition,
        EntryWindowActivationCondition::DefaultIsEntry
    );
    assert_eq!(report.activated, None);
    assert_eq!(presses.get(), 1);

    let loose = Entry::new("").unwrap();
    assert!(loose.activate_containing_window().unwrap().is_none());
    entry.widget().destroy();
    assert_eq!(
        entry.activate_containing_window().err(),
        Some(EntryError::Widget(WidgetError::Destroyed))
    );
    drop(window);
}

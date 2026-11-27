//! Module: hex_toolkit.tests.verify_hex.h05b.misc_more
//! Purpose: Prove reentrant editable change histories across peers, SearchBar content adoption and
//! changed-only close/mode policy, tag factory admission histories, and calendar detail sizes
//! whose changed callbacks destroy the calendar mid-sequence.
//! Created: 2026-11-24
//! Architecture: Each scenario records committed callbacks into one Log and asserts frozen
//! before/after images, exact change order and the state left after a refusal.

use crate::hex_h05_support::Log;
use hex_toolkit::calendar::{
    Calendar, CalendarChangeKind, CalendarDate, CalendarError, CalendarPropertyValue,
    MAX_CALENDAR_DETAIL_PROPERTY,
};
use hex_toolkit::editable::{EditableBuffer, EditableChangeKind, EditableError, EditableModel};
use hex_toolkit::entry::Entry;
use hex_toolkit::search_bar::{SearchBar, SearchBarProperty};
use hex_toolkit::search_entry::SearchEntry;
use hex_toolkit::text_attributes::TextTagValue;
use hex_toolkit::text_tag::{TextTagPropertyAssignment, TextTagTable, TextTagTableChangeKind};
use hex_toolkit::widget::WidgetError;
use hex_toolkit::widget_object::OwnedWidget;

#[test]
fn reentrant_changes_publish_separate_frozen_events_to_every_peer() {
    let shared = EditableBuffer::new("ab").unwrap();
    let first = EditableModel::new_with_buffer(&shared).unwrap();
    let second = EditableModel::new_with_buffer(&shared).unwrap();
    first.set_position(Some(2));
    second.set_position(Some(1));
    let log = Log::default();
    let editor = shared.clone();
    let once = std::cell::Cell::new(false);
    let sink = log.clone();
    first.connect_change(move |change| {
        if let EditableChangeKind::Inserted { position, .. } = change.kind {
            sink.push(format!(
                "first:{position}:{}->{}:{}",
                change.before.text, change.after.text, change.after.cursor
            ));
            if !once.replace(true) {
                editor.insert_text(1, "!").unwrap();
            }
        }
    });
    let sink = log.clone();
    second.connect_change(move |change| {
        if let EditableChangeKind::Inserted { position, .. } = change.kind {
            sink.push(format!("second:{position}:{}", change.after.cursor));
        }
    });
    shared.insert_text(0, ">").unwrap();
    // GtkEntry-style emission order: the nested insertion reaches every peer before the rest of
    // the outer one, and each payload keeps the snapshots captured for its own interval.
    assert_eq!(
        log.take(),
        ["first:0:>ab->>ab:3", "first:1:>!ab->>!ab:4", "second:0:2"],
        "the nested edit is its own event"
    );
    assert_eq!(shared.text(), ">!ab");
    assert_eq!((first.get_position(), second.get_position()), (4, 2));

    // A refused edit publishes nothing to any peer; a dropped peer stops receiving.
    assert_eq!(shared.insert_text(0, "\0"), Err(EditableError::EmbeddedNul));
    assert!(log.names().is_empty());
    drop(first);
    shared.insert_text(0, "x").unwrap();
    assert_eq!(
        log.take(),
        ["second:0:3"],
        "the dropped peer left the membership"
    );
}

#[test]
fn search_bar_content_auto_connects_and_policy_writes_are_changed_only() {
    let bar = SearchBar::new().unwrap();
    let log = Log::default();
    let sink = log.clone();
    bar.connect_changed(move |change| sink.push(format!("{:?}", change.kind)));
    let sink = log.clone();
    bar.connect_property_notify(move |event| {
        sink.push(format!("notify:{:?}={}", event.property, event.value))
    });
    let plain = Entry::new("").unwrap();
    let plain_id = bar.add(&OwnedWidget::new(plain.clone())).unwrap();
    assert!(
        bar.connected_entry().is_some(),
        "a direct Entry child connects itself"
    );
    let search = SearchEntry::new(|| 0).unwrap();
    bar.add(&OwnedWidget::new(search.clone())).unwrap();
    assert_eq!(log.take(), ["EntryConnection", "EntryConnection"]);
    bar.remove(plain_id).unwrap();
    assert!(
        bar.connected_entry().is_some(),
        "removal keeps the latest connection"
    );

    bar.set_show_close_button(true).unwrap();
    bar.set_show_close_button(true).unwrap();
    bar.set_property(SearchBarProperty::SearchModeEnabled, true)
        .unwrap();
    bar.set_search_mode(true).unwrap();
    let names = log.take();
    assert_eq!(
        names
            .iter()
            .filter(|name| name.starts_with("notify:ShowCloseButton"))
            .count(),
        1,
        "{names:?}"
    );
    assert_eq!(
        names.iter().filter(|name| *name == "SearchMode").count(),
        1,
        "{names:?}"
    );
    assert!(names.contains(&"ShowCloseButton".to_owned()), "{names:?}");

    bar.widget().destroy();
    assert!(
        search.widget().is_destroyed(),
        "content dies with the bar's real body"
    );
    assert!(!plain.widget().is_destroyed(), "a removed child survives");
    assert_eq!(
        log.take().last().map(String::as_str),
        Some("Destroyed"),
        "the terminal change is the last delivery"
    );
}

#[test]
fn tag_factory_admits_before_assignment_and_observers_see_both_images() {
    let table = TextTagTable::new();
    let log = Log::default();
    let sink = log.clone();
    table.connect_changed(move |change| match change.kind {
        TextTagTableChangeKind::Added(handle) => {
            let entry = change.after.entry(handle).unwrap();
            sink.push(format!(
                "added:{}:{:?}:before-has={}",
                entry.priority,
                entry.tag.properties.font_weight,
                change.before.entry(handle).is_ok()
            ));
        }
        TextTagTableChangeKind::PropertiesChanged { .. } => sink.push("properties"),
        _ => sink.push("other"),
    });
    table.create_with_values(None, &[]).unwrap();
    let weight = TextTagPropertyAssignment {
        name: "weight".to_owned(),
        value: TextTagValue::I32(800),
    };
    let tag = table.create_with_values(Some("heavy"), &[weight]).unwrap();
    assert_eq!(
        log.take(),
        [
            "added:0:None:before-has=false",
            "added:1:None:before-has=false",
            "properties"
        ],
        "admission at the highest priority precedes the assigned values"
    );
    assert_eq!(tag.snapshot().properties.font_weight, Some(800));
    let refused = table.create_with_values(
        Some("broken"),
        &[TextTagPropertyAssignment {
            name: "weight".to_owned(),
            value: TextTagValue::Bool(true),
        }],
    );
    assert!(refused.is_err());
    let broken = table
        .lookup_tag("broken")
        .expect("admitted before the refused value");
    assert_eq!(broken.snapshot().properties.font_weight, None);
    assert_eq!(log.take(), ["added:2:None:before-has=false"]);

    // The table never outlives its last handle through its tags.
    let handle = tag.admission().unwrap();
    let weak = table.downgrade();
    drop(table);
    assert!(weak.upgrade().is_none());
    assert_eq!(tag.admission(), None, "a dropped table detaches its tags");
    assert_eq!(
        tag.snapshot().properties.font_weight,
        Some(800),
        "the body keeps its values"
    );
    assert_ne!(Some(handle), tag.admission());
}

#[test]
fn a_detail_size_callback_that_destroys_the_calendar_keeps_the_committed_prefix() {
    let calendar = Calendar::with_date(
        CalendarDate {
            year: 2026,
            month: 0,
            day: 1,
        },
        0,
    )
    .unwrap();
    let weak = calendar.downgrade();
    let log = Log::default();
    let sink = log.clone();
    calendar.connect_changed(move |change| {
        sink.push(format!("{:?}", change.kind));
        if change.kind == CalendarChangeKind::DetailWidth {
            weak.upgrade().unwrap().widget().destroy();
        }
    });
    let too_wide = CalendarPropertyValue::Number(MAX_CALENDAR_DETAIL_PROPERTY + 1);
    assert!(matches!(
        calendar.set_property("detail-width-chars", too_wide),
        Err(CalendarError::InvalidProperty(_))
    ));
    assert_eq!(
        calendar.detail_width_chars(),
        0,
        "property admission is 0..127"
    );
    assert!(log.names().is_empty());
    calendar
        .set_property("detail-width-chars", CalendarPropertyValue::Number(5))
        .unwrap();
    assert_eq!(
        calendar.detail_width_chars(),
        5,
        "the committed width is kept"
    );
    assert_eq!(
        calendar.set_detail_height_rows(3),
        Err(CalendarError::Widget(WidgetError::Destroyed))
    );
    assert_eq!(calendar.detail_height_rows(), 0);
    assert_eq!(log.take(), ["DetailWidth"]);
}

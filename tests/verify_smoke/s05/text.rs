//! Module: hex_toolkit.tests.verify_smoke.s05.text
//! Purpose: Smoke TargetEntry, TargetList, TextAttributes, TextTagTable and TextView.
//! Created: 2026-11-16
//! Architecture: Target tables are in-memory advertisement lists (no selection owner or portal
//! query); TextView maps under the Xvfb fixture (its text window is a native child) with the
//! fixture font services and reports notifications through its property-notify signal.

use crate::fixture::{NameLog, NativeFixture, bind_text_services, on_scenario_stack};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::entry::{EntryInputHints, EntryInputPurpose};
use hex_toolkit::selection_data::{
    SELECTION_PNG, SELECTION_TEXT_PLAIN, SELECTION_URI_LIST, SelectionTarget, SelectionTargetEntry,
    SelectionTargetFlags, SharedTargetList, TargetEntry,
};
use hex_toolkit::text_attributes::{
    TextAttributeWrap, TextAttributes, TextJustification, TextTabArray, TextTagValue,
};
use hex_toolkit::text_buffer::TextBuffer;
use hex_toolkit::text_tag::{TextTag, TextTagError, TextTagTable};
use hex_toolkit::text_view::{TextView, TextViewPropertyValue, TextViewWindowType};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const TARGET: &str = "application/x-smoke";
const OTHER_TARGET: &str = "application/x-other";
const TARGET_INFO: u32 = 7;
const OTHER_INFO: u32 = 9;
const TEXT_INFO: u32 = 11;
const RAW_FLAGS: u32 = 0x100;
const TEXT_TARGETS: [&str; 6] = [
    "UTF8_STRING",
    "COMPOUND_TEXT",
    "TEXT",
    "STRING",
    "text/plain;charset=utf-8",
    "text/plain",
];
const MARGIN: i32 = 6;
const INDENT: i32 = -4;
const PIXELS: i32 = 3;
const TAB_STOP: i32 = 40;
const VIEW_TEXT: &str = "First line\nSecond line";

fn names(list: &SharedTargetList) -> Vec<String> {
    list.to_table()
        .iter()
        .map(|entry| entry.target.name().to_owned())
        .collect()
}

#[test]
fn target_entries_copy_and_convert() {
    let entry = TargetEntry::new(Some(TARGET), RAW_FLAGS, TARGET_INFO).unwrap();
    assert_eq!(entry.target(), Some(TARGET.as_bytes()));
    assert_eq!((entry.flags(), entry.info()), (RAW_FLAGS, TARGET_INFO));
    let copy = entry.copy();
    assert_eq!(copy, entry);
    drop(copy);
    let unnamed = TargetEntry::new(None, 0, 0).unwrap();
    assert!(unnamed.target().is_none(), "GTK tables keep NULL names");
    assert!(
        unnamed.to_advertisement().is_err(),
        "a NULL name is never advertised"
    );
    let plain = TargetEntry::new(Some(TARGET), 0, TARGET_INFO).unwrap();
    let advertised = plain.to_advertisement().unwrap();
    assert_eq!(advertised.target.name(), TARGET);
    assert_eq!(advertised.info, TARGET_INFO);
}

#[test]
fn target_lists_add_find_remove_and_helpers() {
    let first =
        SelectionTargetEntry::new(TARGET, SelectionTargetFlags::default(), TARGET_INFO).unwrap();
    let list = SharedTargetList::new(&[first.clone()]);
    assert_eq!(list.find(TARGET), Some(TARGET_INFO));
    assert!(list.find(OTHER_TARGET).is_none());
    let alias = list.r#ref();
    let other =
        SelectionTargetEntry::new(OTHER_TARGET, SelectionTargetFlags::default(), OTHER_INFO)
            .unwrap();
    alias.add(other.clone());
    assert_eq!(
        names(&list),
        vec![TARGET, OTHER_TARGET],
        "a ref shares the list"
    );
    alias.unref();
    let duplicate =
        SelectionTargetEntry::new(TARGET, SelectionTargetFlags::default(), OTHER_INFO).unwrap();
    list.add_table(&[duplicate]);
    assert_eq!(names(&list)[0], TARGET, "add_table prepends");
    assert_eq!(
        list.find(TARGET),
        Some(OTHER_INFO),
        "find returns the first match"
    );
    assert!(list.remove(TARGET).is_some());
    assert_eq!(
        list.find(TARGET),
        Some(TARGET_INFO),
        "remove takes the first match"
    );
    assert!(list.remove("application/x-missing").is_none());

    let text = SharedTargetList::new(&[]);
    text.add_text_targets_explicit(TEXT_INFO, None).unwrap();
    assert_eq!(names(&text), TEXT_TARGETS.to_vec());
    assert!(text.to_table().iter().all(|entry| entry.info == TEXT_INFO));
    let uris = SharedTargetList::new(&[]);
    uris.add_uri_targets(TEXT_INFO, false);
    assert_eq!(names(&uris), vec![SELECTION_URI_LIST]);
    let images = SharedTargetList::new(&[]);
    images.add_image_targets(TEXT_INFO, false);
    assert_eq!(
        names(&images).first().map(String::as_str),
        Some(SELECTION_PNG),
        "PNG first"
    );
    let rich = SharedTargetList::new(&[]);
    let format = SelectionTarget::new("application/x-smoke-rich").unwrap();
    rich.add_rich_text_targets(TEXT_INFO, &[format.clone()]);
    assert_eq!(names(&rich), vec![format.name().to_owned()]);
    assert!(names(&text).iter().any(|name| name == SELECTION_TEXT_PLAIN));
    assert!(SelectionTarget::new("").is_err());
}

#[test]
fn text_attributes_defaults_copy_and_refs() {
    let attributes = TextAttributes::new();
    let values = attributes.values();
    assert!(values.editable && !values.invisible && values.fallback);
    assert_eq!(values.font_scale, 1.0);
    assert_eq!(values.justification, TextJustification::Left);
    assert_eq!(values.wrap_mode, TextAttributeWrap::None);
    assert!(
        values.language.is_some(),
        "the default language is captured"
    );
    assert_eq!((values.left_margin, values.indent, values.rise), (0, 0, 0));

    let shared = attributes.clone();
    let mut changed = attributes.values();
    changed.indent = INDENT;
    changed.editable = false;
    shared.replace_values(changed);
    assert_eq!(
        attributes.values().indent,
        INDENT,
        "a ref aliases the values"
    );
    let copy = attributes.copy();
    copy.replace_values(TextAttributes::new().values());
    assert_eq!(attributes.values().indent, INDENT, "a copy is independent");
    let destination = TextAttributes::new();
    attributes.copy_values(&destination);
    assert!(!destination.values().editable && destination.values().indent == INDENT);
    attributes.copy_values(&attributes);
    assert!(TextAttributes::new_with_language("en").is_ok());
}

#[test]
fn text_tag_table_add_lookup_remove_and_signals() {
    let table = TextTagTable::new();
    assert_eq!(table.len(), 0);
    let added = Rc::new(Cell::new(0));
    let removed = Rc::new(Cell::new(0));
    let changed = Rc::new(Cell::new(0));
    let counter = added.clone();
    table.connect_tag_added(move |_| counter.set(counter.get() + 1));
    let counter = removed.clone();
    table.connect_tag_removed(move |_| counter.set(counter.get() + 1));
    let counter = changed.clone();
    table.connect_tag_changed(move |_| counter.set(counter.get() + 1));

    let bold = TextTag::new(Some("bold")).unwrap();
    let anonymous = TextTag::new(None).unwrap();
    let bold_handle = table.add(&bold).unwrap();
    let anonymous_handle = table.add(&anonymous).unwrap();
    assert_eq!(table.len(), 2);
    assert_eq!(added.get(), 2);
    assert_eq!(table.lookup("bold"), Some(bold_handle));
    assert!(table.lookup_tag("bold").is_some());
    assert!(table.lookup("missing").is_none());
    assert_eq!(anonymous.get_priority(), 1, "priorities follow insertion");
    assert!(matches!(
        table.add(&bold),
        Err(TextTagError::AlreadyAttached)
    ));
    let clash = TextTag::new(Some("bold")).unwrap();
    assert!(matches!(
        table.add(&clash),
        Err(TextTagError::DuplicateName)
    ));

    bold.set_property("weight", TextTagValue::I32(700)).unwrap();
    assert!(changed.get() >= 1, "tag-changed follows a property change");
    let mut visited = 0;
    table.foreach(|_| visited += 1);
    assert_eq!(visited, 2);

    table.remove(anonymous_handle).unwrap();
    assert_eq!((table.len(), removed.get()), (1, 1));
    assert!(
        table.remove(anonymous_handle).is_err(),
        "a handle is removed once"
    );
    let other = TextTagTable::new();
    assert!(
        other.remove(bold_handle).is_err(),
        "a foreign handle is refused"
    );
}

fn view_log(view: &TextView) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    view.connect_property_notify(move |name| sink.push(name));
    log
}

#[test]
fn text_view_defaults_and_round_trips() {
    on_scenario_stack(|| {
        let view = TextView::new().unwrap();
        assert!(view.get_editable() && view.get_cursor_visible() && view.get_accepts_tab());
        assert!(!view.get_overwrite() && !view.get_monospace() && !view.get_populate_all());
        assert_eq!(view.get_wrap_mode(), TextAttributeWrap::None);
        assert_eq!(view.get_justification(), TextJustification::Left);
        assert_eq!(
            [
                view.get_left_margin(),
                view.get_right_margin(),
                view.get_top_margin(),
                view.get_bottom_margin(),
                view.get_indent(),
            ],
            [0; 5]
        );
        assert_eq!(
            [
                view.get_pixels_above_lines(),
                view.get_pixels_below_lines(),
                view.get_pixels_inside_wrap(),
            ],
            [0; 3]
        );
        assert!(view.get_tabs().is_none() && view.get_im_module().is_none());
        assert_eq!(view.get_input_purpose(), EntryInputPurpose::FreeForm);
        assert_eq!(view.get_input_hints(), EntryInputHints::NONE);
        assert_eq!(view.get_buffer().text(), "", "a buffer is created lazily");
        assert_eq!(
            view.get_default_attributes().values().wrap_mode,
            TextAttributeWrap::None
        );

        let log = view_log(&view);
        let tabs = TextTabArray::new(true, &[TAB_STOP]).unwrap();
        for _ in 0..2 {
            view.set_editable(false).unwrap();
            view.set_cursor_visible(false).unwrap();
            view.set_accepts_tab(false).unwrap();
            view.set_overwrite(true).unwrap();
            view.set_monospace(true).unwrap();
            view.set_wrap_mode(TextAttributeWrap::Word).unwrap();
            view.set_justification(TextJustification::Center).unwrap();
            view.set_left_margin(MARGIN).unwrap();
            view.set_right_margin(MARGIN).unwrap();
            view.set_top_margin(MARGIN).unwrap();
            view.set_bottom_margin(MARGIN).unwrap();
            view.set_indent(INDENT).unwrap();
            view.set_pixels_above_lines(PIXELS).unwrap();
            view.set_pixels_below_lines(PIXELS).unwrap();
            view.set_pixels_inside_wrap(PIXELS).unwrap();
            view.set_input_purpose(EntryInputPurpose::Digits).unwrap();
            view.set_input_hints(EntryInputHints::SPELLCHECK).unwrap();
            view.set_populate_all(true).unwrap();
        }
        view.set_tabs(Some(tabs.clone())).unwrap();
        assert!(!view.get_editable() && !view.get_cursor_visible() && !view.get_accepts_tab());
        assert!(view.get_overwrite() && view.get_monospace() && view.get_populate_all());
        assert_eq!(view.get_wrap_mode(), TextAttributeWrap::Word);
        assert_eq!(view.get_justification(), TextJustification::Center);
        assert_eq!(view.get_left_margin(), MARGIN);
        assert_eq!(view.get_bottom_margin(), MARGIN);
        assert_eq!(view.get_indent(), INDENT);
        assert_eq!(view.get_pixels_inside_wrap(), PIXELS);
        assert_eq!(view.get_input_purpose(), EntryInputPurpose::Digits);
        assert_eq!(view.get_input_hints(), EntryInputHints::SPELLCHECK);
        assert!(view.get_tabs().is_some());
        for name in [
            "editable",
            "cursor-visible",
            "accepts-tab",
            "overwrite",
            "monospace",
            "wrap-mode",
            "justification",
            "left-margin",
            "right-margin",
            "top-margin",
            "bottom-margin",
            "indent",
            "pixels-above-lines",
            "pixels-below-lines",
            "pixels-inside-wrap",
            "input-purpose",
            "input-hints",
            "populate-all",
        ] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        assert!(log.count("tabs") >= 1);
        assert!(matches!(
            view.property("wrap-mode"),
            Some(TextViewPropertyValue::Wrap(TextAttributeWrap::Word))
        ));
        assert!(
            view.set_property("pixels-above-lines", TextViewPropertyValue::Number(-1))
                .is_err(),
            "pixel spacing is never negative"
        );
        assert!(view.property("missing").is_none());

        let buffer = TextBuffer::new();
        buffer.set_text(VIEW_TEXT).unwrap();
        view.set_buffer(Some(buffer.clone())).unwrap();
        assert_eq!(view.get_buffer().text(), VIEW_TEXT);
        assert_eq!(log.count("buffer"), 1);
        let source = Adjustment::new(0.0, 0.0, 10.0, 1.0, 1.0, 1.0).unwrap();
        view.set_vadjustment(Some(source.clone())).unwrap();
        assert!(view.get_vadjustment().same_owner(&source));
        let other = TextView::new_with_buffer(buffer.clone()).unwrap();
        assert_eq!(other.get_buffer().text(), VIEW_TEXT);
    });
}

/// The text and border windows are native child windows, so this runs under Xvfb.
#[test]
fn text_view_maps_and_reports_geometry() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let window = fixture.window();
        bind_text_services(&window.widget());
        let buffer = TextBuffer::new();
        buffer.set_text(VIEW_TEXT).unwrap();
        let view = TextView::new_with_buffer(buffer.clone()).unwrap();
        view.widget().show().unwrap();
        window
            .set_child(Some(&OwnedWidget::new(view.clone())))
            .unwrap();
        window.widget().show().unwrap();
        assert!(fixture.pump_until(|| view.widget().get_mapped()));
        assert!(
            view.get_window(TextViewWindowType::Text).is_some(),
            "the text window exists"
        );
        assert!(
            view.get_window(TextViewWindowType::Left).is_none(),
            "no border windows"
        );
        let start = buffer.start_iter();
        let location = view.get_iter_location(start).unwrap();
        assert!(location.height > 0, "a line has height");
        let (top, height) = view.get_line_yrange(start).unwrap();
        assert!(top == 0 && height > 0);
        let (_, line_top) = view.get_line_at_y(height + 1).unwrap();
        assert!(line_top >= height, "the second line starts below the first");
        assert!(view.starts_display_line(start).unwrap());
        let mut iter = start;
        assert!(view.forward_display_line(&mut iter).unwrap());
        assert!(view.backward_display_line(&mut iter).unwrap());
        let rect = view.get_visible_rect().unwrap();
        assert!(rect.width > 0 && rect.height > 0);
        assert!(view.place_cursor_onscreen().is_ok());
        window.widget().destroy();
        assert!(view.widget().is_destroyed());
        let _ = (view.get_editable(), view.get_buffer().text());
    });
}

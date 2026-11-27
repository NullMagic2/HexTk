//! Module: hex_toolkit.tests.verify_deep.d04.label
//! Purpose: Verify GTK 3.24 Label markup errors, mnemonics, selection notifications,
//! activate-link handler order and wrap/ellipsize/width-chars/angle size requests.
//! Created: 2026-11-17
//! Architecture: Pure property scenarios use a bare Label; size scenarios map it in the smoke
//! OffscreenHost so the fixture font measures real text; mnemonic activation maps a Label and
//! an Entry in one box. Expectations follow gtklabel.c.

use crate::fixture::{NameLog, OffscreenHost};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::entry::Entry;
use hex_toolkit::text_layout::TextEllipsizeMode;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::WidgetAxisSize;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

/// GDK_KEY_VoidSymbol: the keyval of a label without a mnemonic.
const VOID_SYMBOL: u32 = 0x00ff_ffff;
const KEY_S: u32 = 0x73;
const KEY_F: u32 = 0x66;
const SENTENCE: &str = "a fairly long sentence made of several short words";

fn width(label: &Label) -> WidgetAxisSize {
    label.widget().get_preferred_width().unwrap()
}

fn height(label: &Label) -> WidgetAxisSize {
    label.widget().get_preferred_height().unwrap()
}

/// A label mapped in a fresh host, so measurements use the fixture font.
fn mapped(text: &str) -> (OffscreenHost, Label) {
    let label = Label::new(text);
    let host = OffscreenHost::new();
    host.map(&OwnedWidget::new(label.clone()));
    (host, label)
}

#[test]
fn malformed_markup_keeps_the_label_string_and_reports_the_error() {
    let label = Label::new("plain");
    label.set_markup("<b>fine</b>").unwrap();
    assert_eq!(label.text(), "fine");
    assert!(label.take_markup_error().is_none());
    // gtk_label_set_markup_internal warns and returns: the label property holds the raw
    // string, the displayed text stays as it was.
    let _ = label.set_markup("<b>broken");
    assert_eq!(label.label(), "<b>broken");
    assert!(label.use_markup());
    assert_eq!(label.text(), "fine");
    assert!(label.take_markup_error().is_some());
    assert!(
        label.take_markup_error().is_none(),
        "the error is taken once"
    );
    label.set_markup("&lt;ok&gt;").unwrap();
    assert_eq!(label.text(), "<ok>");
}

#[test]
fn mnemonics_follow_use_underline_and_escaped_underscores() {
    let label = Label::new_with_mnemonic("_Save").unwrap();
    assert_eq!(label.text(), "Save");
    assert_eq!(label.mnemonic_keyval(), KEY_S, "keyvals are lowered");
    label.set_text_with_mnemonic("Not__here").unwrap();
    assert_eq!(label.text(), "Not_here");
    assert_eq!(label.mnemonic_keyval(), VOID_SYMBOL);
    label.set_markup_with_mnemonic("<b>_File</b>").unwrap();
    assert_eq!(label.text(), "File");
    assert_eq!(label.mnemonic_keyval(), KEY_F);
    let notified = NameLog::watch_widget(&label.widget());
    label.set_use_underline(false).unwrap();
    assert_eq!(notified.count("use-underline"), 1);
    assert_eq!(label.mnemonic_keyval(), VOID_SYMBOL);
    assert_eq!(label.text(), "_File");
    label.set_use_underline(false).unwrap();
    assert_eq!(
        notified.count("use-underline"),
        1,
        "an equal value is ignored"
    );
}

#[test]
fn mnemonic_activation_focuses_the_mnemonic_widget() {
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    let label = Label::new_with_mnemonic("_Name").unwrap();
    let entry = Entry::new("").unwrap();
    column.add(OwnedWidget::new(label.clone())).unwrap();
    column.add(OwnedWidget::new(entry.clone())).unwrap();
    label.widget().show().unwrap();
    entry.widget().show().unwrap();
    let host = OffscreenHost::new();
    let content = OwnedWidget::new(column);
    host.map(&content);
    let notified = NameLog::watch_widget(&label.widget());
    label.set_mnemonic_widget(Some(&entry.widget())).unwrap();
    assert_eq!(notified.count("mnemonic-widget"), 1);
    assert!(!entry.widget().is_focus());
    assert!(label.widget().mnemonic_activate(false).unwrap());
    assert!(entry.widget().is_focus(), "the entry grabbed focus");
    // An insensitive widget reports the mnemonic handled without emitting.
    let emitted = Rc::new(std::cell::Cell::new(false));
    let flag = emitted.clone();
    label
        .widget()
        .connect_mnemonic_activate(move |_| {
            flag.set(true);
            false
        })
        .unwrap();
    label.widget().set_sensitive(false).unwrap();
    assert!(label.widget().mnemonic_activate(false).unwrap());
    assert!(!emitted.get());
    label.widget().set_sensitive(true).unwrap();
    assert!(label.widget().mnemonic_activate(false).unwrap());
    assert!(emitted.get());
    host.unmap_and_destroy(&content);
}

#[test]
fn selection_notifies_endpoints_and_clears_when_unselectable() {
    let label = Label::new("select me please");
    let notified = NameLog::watch_widget(&label.widget());
    label.select_region(0, 6).unwrap();
    assert!(
        label.selection_bounds().is_none(),
        "not selectable: ignored"
    );
    label.set_selectable(true).unwrap();
    assert_eq!(notified.count("selectable"), 1);
    notified.clear();
    label.select_region(7, 9).unwrap();
    assert_eq!(label.selection_bounds(), Some(7..9));
    assert_eq!(label.selected_text().unwrap().as_deref(), Some("me"));
    assert_eq!(notified.count("cursor-position"), 1);
    assert_eq!(notified.count("selection-bound"), 1);
    // Negative offsets mean the end of the text.
    label.select_region(10, -1).unwrap();
    assert_eq!(label.selection_bounds(), Some(10..16));
    notified.clear();
    label.select_region(10, -1).unwrap();
    assert_eq!(notified.len(), 0, "unchanged endpoints do not notify");
    label.set_selectable(false).unwrap();
    assert!(label.selection_bounds().is_none());
    assert_eq!(notified.count("selectable"), 1);
}

#[test]
fn activate_link_handlers_run_in_order_until_one_handles_it() {
    let label = Label::new("");
    label
        .set_markup("Go <a href=\"https://one.example\">one</a> or <a href=\"two\">two</a>")
        .unwrap();
    assert_eq!(label.text(), "Go one or two");
    let seen = Rc::new(RefCell::new(Vec::new()));
    let sink = seen.clone();
    label.connect_activate_link(move |uri| {
        sink.borrow_mut().push(format!("first:{uri}"));
        false
    });
    let sink = seen.clone();
    label.connect_activate_link(move |uri| {
        sink.borrow_mut().push(format!("second:{uri}"));
        uri == "two"
    });
    let sink = seen.clone();
    label.connect_activate_link(move |uri| {
        sink.borrow_mut().push(format!("third:{uri}"));
        true
    });
    assert!(label.activate_link("two").unwrap());
    assert_eq!(*seen.borrow(), ["first:two", "second:two"]);
    seen.borrow_mut().clear();
    assert!(label.activate_link("https://one.example").unwrap());
    assert_eq!(
        *seen.borrow(),
        [
            "first:https://one.example",
            "second:https://one.example",
            "third:https://one.example"
        ]
    );
}

#[test]
fn wrapping_and_ellipsizing_lower_the_minimum_width_only() {
    let (_host, label) = mapped(SENTENCE);
    let plain = width(&label);
    assert_eq!(
        plain.minimum, plain.natural,
        "unwrapped text needs its whole width"
    );
    label.set_line_wrap(true).unwrap();
    let wrapped = width(&label);
    assert!(wrapped.minimum < plain.minimum, "{wrapped:?} vs {plain:?}");
    assert_eq!(wrapped.natural, plain.natural);
    label.set_line_wrap(false).unwrap();
    label.set_ellipsize(TextEllipsizeMode::End).unwrap();
    let ellipsized = width(&label);
    assert!(
        ellipsized.minimum < wrapped.minimum,
        "{ellipsized:?} vs {wrapped:?}"
    );
    assert_eq!(ellipsized.natural, plain.natural);

    // width-chars raises the minimum; max-width-chars caps the natural width.
    label.set_width_chars(20).unwrap();
    let widened = width(&label);
    assert!(widened.minimum > ellipsized.minimum);
    label.set_width_chars(-1).unwrap();
    label.set_max_width_chars(10).unwrap();
    let capped = width(&label);
    assert!(capped.natural < plain.natural, "{capped:?}");
    assert!(capped.natural >= capped.minimum);
}

#[test]
fn wrapped_height_for_width_grows_and_lines_limit_an_ellipsized_label() {
    let (_host, label) = mapped(SENTENCE);
    label.set_line_wrap(true).unwrap();
    let one_line = height(&label).minimum;
    let narrow = width(&label).minimum;
    let tall = label
        .widget()
        .get_preferred_height_for_width(narrow)
        .unwrap()
        .minimum;
    assert!(
        tall > one_line * 2,
        "narrow wrapping needs several lines: {tall}"
    );
    label.set_ellipsize(TextEllipsizeMode::End).unwrap();
    label.set_lines(2).unwrap();
    let limited = label
        .widget()
        .get_preferred_height_for_width(narrow)
        .unwrap()
        .minimum;
    assert!(limited < tall, "{limited} vs {tall}");
    assert!(limited >= one_line);
}

#[test]
fn a_ninety_degree_angle_swaps_the_axes_of_the_request() {
    let (_host, label) = mapped("rotate");
    let flat_width = width(&label).natural;
    let flat_height = height(&label).natural;
    let notified = NameLog::watch_widget(&label.widget());
    label.set_angle(90.0).unwrap();
    assert_eq!(notified.count("angle"), 1);
    assert_eq!(width(&label).natural, flat_height);
    assert_eq!(height(&label).natural, flat_width);
    // Out-of-range angles wrap into 0..360 and non-finite ones are refused.
    label.set_angle(450.0).unwrap();
    assert_eq!(label.angle(), 90.0);
    assert!(label.set_angle(f64::NAN).is_err());
}

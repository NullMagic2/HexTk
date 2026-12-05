//! Module: hex_toolkit.tests.verify_gtk.fin.text
//! Purpose: The construct-only properties of GtkTextMark (name, left-gravity) and
//! GtkTreeModelSort (model) refuse later writes and notify nothing, and gtk_text_iter_copy/free
//! (NULL included) leave the source iterator alone, as GTK 3.24.
//! Created: 2026-12-02
//! Architecture: Rows come from the gtk3-s02 probes (V/probes/gtk3-s02/text3.c, tree3.c), copied
//! as probes/text3.out and probes/tree3.out: a notify recorder is connected before the writes.

use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::text_buffer::{
    TextBuffer, TextBufferError, TextIter, TextMarkGravity, TextMarkPropertyValue,
};
use hex_toolkit::tree_model::TreeModel;
use hex_toolkit::tree_model_sort::{TreeModelSort, TreeSortError, TreeSortPropertyValue};
use std::cell::RefCell;
use std::rc::Rc;

const TEXT_TABLE: &str = include_str!("probes/text3.out");
const TREE_TABLE: &str = include_str!("probes/tree3.out");
const KEY_FIELDS: usize = 2;

type Names = Rc<RefCell<Vec<&'static str>>>;

fn take(names: &Names) -> String {
    format!("[{}]", names.take().join(","))
}

#[test]
fn text_mark_construct_only_properties_refuse_writes_without_notify_like_gtk() {
    let table = ProbeTable::parse(TEXT_TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("TextMark construct-only properties");
    let buffer = TextBuffer::new();
    buffer.set_text("abcdef").unwrap();
    let at = buffer.iter_at_offset(2).unwrap();
    let mark = buffer
        .create_mark_object(Some("named"), at, TextMarkGravity::Left)
        .unwrap();
    let names: Names = Rc::default();
    let sink = names.clone();
    let handler = mark.connect_notify(move |name| sink.borrow_mut().push(name));
    let gravity = mark.set_property("left-gravity", TextMarkPropertyValue::LeftGravity(false));
    let name = mark.set_property(
        "name",
        TextMarkPropertyValue::Name(Some(Rc::from("renamed"))),
    );
    assert_eq!(gravity, Err(TextBufferError::ConstructOnly));
    assert_eq!(name, Err(TextBufferError::ConstructOnly));
    let read = match (mark.property("name"), mark.property("left-gravity")) {
        (Ok(TextMarkPropertyValue::Name(name)), Ok(TextMarkPropertyValue::LeftGravity(left))) => {
            format!("{} {}", name.as_deref().unwrap_or("null"), u8::from(left))
        }
        other => format!("unreadable {other:?}"),
    };
    let got = format!("{read} {}", take(&names));
    sweep.check(
        "construct-only writes",
        "mark",
        got.as_str(),
        table.want("mark|construct-only writes"),
    );
    assert!(mark.disconnect_notify(handler));
    sweep.finish();
}

#[test]
fn tree_model_sort_model_refuses_a_later_write_without_notify_like_gtk() {
    let table = ProbeTable::parse(TREE_TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("TreeModelSort construct-only model");
    let source: TreeModel<String> = TreeModel::new();
    let other: TreeModel<String> = TreeModel::new();
    let sorted = TreeModelSort::new(source.clone()).unwrap();
    let names: Names = Rc::default();
    let sink = names.clone();
    let handler = sorted.connect_notify(move |name| sink.borrow_mut().push(name));
    let refused = sorted.set_property("model", TreeSortPropertyValue::Model(other));
    assert_eq!(refused.err(), Some(TreeSortError::ConstructOnly));
    let same = match sorted.property("model") {
        Ok(TreeSortPropertyValue::Model(model)) if model.same_model(&source) => "same",
        _ => "other",
    };
    let got = format!("{same} {}", take(&names));
    sweep.check(
        "set model",
        "sort",
        got.as_str(),
        table.want("sort|set model"),
    );
    assert!(sorted.disconnect_notify(handler));
    sweep.finish();
}

#[test]
fn text_iter_copy_and_free_including_none_leave_the_source_like_gtk() {
    let table = ProbeTable::parse(TEXT_TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("TextIter copy and free");
    let buffer = TextBuffer::new();
    buffer.set_text("abcdef").unwrap();
    let source = buffer.iter_at_offset(3).unwrap();
    let copy = source.copy();
    TextIter::free(Some(copy));
    let got = source.get_offset(&buffer.snapshot()).unwrap().to_string();
    sweep.check("free", "copy", got.as_str(), table.want("iter|free copy"));
    TextIter::free(None);
    let unchanged = buffer.text() == "abcdef" && source.offset() == 3;
    let got = if unchanged { "ok" } else { "changed" };
    sweep.check("free", "null", got, table.want("iter|free null"));
    sweep.finish();
}

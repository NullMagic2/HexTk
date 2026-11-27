//! Module: hex_toolkit.tests.verify_gtk.k13.target_list
//! Purpose: Sweep GtkTargetList, GtkTargetEntry and the target table functions: construction,
//! add, add_table, find, remove, ref and unref sharing, the text, URI, image and rich-text
//! helpers, table conversion and the boxed entry copy and free.
//! Created: 2026-11-24
//! Architecture: Rows come from probes/seldata.out (V/probes/gtk-k13/seldata.c, LC_ALL=C). The
//! text helper runs with the probe's C locale charset so the locale target matches; GTK's image
//! targets come from the host's gdk-pixbuf loaders, so only their PNG-first order and HexTk's
//! formats being among them are compared.

use crate::gtk_k13_support::KEY_FIELDS;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::selection_data::{
    SelectionTargetEntry, SelectionTargetFlags, SelectionTargetList, SelectionTextLocale,
    SharedTargetList, TargetEntry,
};
use hex_toolkit::text_buffer::TextBuffer;

const TABLE: &str = include_str!("probes/seldata.out");
/// The probe's LC_ALL=C charset, as g_get_charset names it.
const C_CHARSET: &str = "ANSI_X3.4-1968";

fn entry(name: &str, flags: u32, info: u32) -> SelectionTargetEntry {
    SelectionTargetEntry::new(name, SelectionTargetFlags::from_bits_retain(flags), info).unwrap()
}

/// The probe's list_dump(): "target:flags:info" joined with ',', "-" when empty.
fn dump(entries: &[SelectionTargetEntry]) -> String {
    if entries.is_empty() {
        return "-".to_owned();
    }
    entries
        .iter()
        .map(|entry| {
            format!(
                "{}:{}:{}",
                entry.target.name(),
                entry.flags.bits(),
                entry.info
            )
        })
        .collect::<Vec<_>>()
        .join(",")
}

#[test]
fn target_list_add_find_remove_and_ref_match_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("TargetList");
    let list = SharedTargetList::new(&[entry("a", 0, 1), entry("b", 1, 2), entry("a", 8, 3)]);
    sweep.check(
        "new",
        "table",
        dump(&list.to_table()),
        table.want("list|new").into(),
    );
    let empty = SharedTargetList::new(&[]);
    sweep.check(
        "new",
        "empty",
        dump(&empty.to_table()),
        table.want("list|new_empty").into(),
    );
    list.add(entry("c", 4, 4));
    sweep.check(
        "add",
        "append",
        dump(&list.to_table()),
        table.want("list|add").into(),
    );
    list.add_table(&[entry("x", 0, 7), entry("y", 0, 8)]);
    sweep.check(
        "add_table",
        "prepends",
        dump(&list.to_table()),
        table.want("list|add_table").into(),
    );
    list.add_table(&[]);
    sweep.check(
        "add_table",
        "empty table",
        dump(&list.to_table()),
        table.want("list|add_table_empty").into(),
    );
    let find = |name: &str| match list.find(name) {
        Some(info) => format!("1|{info}"),
        None => "0|99".to_owned(),
    };
    sweep.check(
        "find",
        "first of duplicates",
        find("a"),
        table.want("list|find_a").into(),
    );
    sweep.check(
        "find",
        "missing",
        find("zz"),
        table.want("list|find_missing").into(),
    );
    sweep.check(
        "find",
        "without info",
        flag_of(list.find("x").is_some()),
        table.want("list|find_null_info").into(),
    );
    list.remove("a");
    sweep.check(
        "remove",
        "first match only",
        dump(&list.to_table()),
        table.want("list|remove_a").into(),
    );
    assert_eq!(list.remove("zz"), None);
    sweep.check(
        "remove",
        "missing",
        dump(&list.to_table()),
        table.want("list|remove_missing").into(),
    );
    let shared = list.r#ref();
    shared.add(entry("via_ref", 0, 9));
    sweep.check(
        "ref",
        "shares mutations",
        format!("1|{}", dump(&list.to_table())),
        table.want("list|ref_shared").into(),
    );
    shared.unref();
    sweep.check(
        "unref",
        "list survives",
        dump(&list.to_table()),
        table.want("list|after_unref").into(),
    );
    // The owned list keeps GTK's order rules too: add_table prepends, append_table appends.
    let mut owned = SelectionTargetList::from_table(&[entry("a", 0, 1)]);
    owned.add_table(&[entry("x", 0, 7)]);
    owned.append_table(&[entry("z", 0, 9)]);
    sweep.check(
        "SelectionTargetList",
        "order",
        dump(owned.entries()),
        "x:0:7,a:0:1,z:0:9".to_owned(),
    );
    sweep.finish();
}

fn flag_of(value: bool) -> String {
    u8::from(value).to_string()
}

#[test]
fn target_list_helpers_add_gtk_targets() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("TargetList helpers");
    let locale = SelectionTextLocale::new(C_CHARSET, false).unwrap();
    let text = SharedTargetList::with_text_locale(&[], locale);
    text.add_text_targets(5, None).unwrap();
    sweep.check(
        "add_text_targets",
        "C locale",
        dump(&text.to_table()),
        table.want("list|text_targets").into(),
    );
    // No document portal runs on the probe's private bus, so GTK adds the URI list only.
    let uri = SharedTargetList::new(&[]);
    uri.add_uri_targets(6, false);
    sweep.check(
        "add_uri_targets",
        "no portal",
        dump(&uri.to_table()),
        table.want("list|uri_targets").into(),
    );
    let buffer = TextBuffer::new();
    let rich = SharedTargetList::new(&[]);
    rich.add_rich_text_targets_for_buffer(9, true, &buffer)
        .unwrap();
    sweep.check(
        "add_rich_text_targets",
        "no formats",
        dump(&rich.to_table()),
        table.want("list|rich_none").into(),
    );
    buffer.register_deserialize_tagset(Some("k13")).unwrap();
    buffer.register_serialize_tagset(None).unwrap();
    rich.add_rich_text_targets_for_buffer(9, true, &buffer)
        .unwrap();
    rich.add_rich_text_targets_for_buffer(10, false, &buffer)
        .unwrap();
    sweep.check(
        "add_rich_text_targets",
        "deserialize then serialize",
        dump(&rich.to_table()),
        table.want("list|rich").into(),
    );
    for (writable, key, info) in [
        (true, "list|image_targets_w", 7),
        (false, "list|image_targets_r", 8),
    ] {
        let image = SharedTargetList::new(&[]);
        image.add_image_targets(info, writable);
        let got = image.to_table();
        let want = table.want(key);
        let gtk_names: Vec<&str> = want
            .split(',')
            .map(|item| item.split(':').next().unwrap())
            .collect();
        let state = if writable { "writable" } else { "readable" };
        sweep.check(
            "add_image_targets",
            &format!("{state} first"),
            dump(&got[..1]),
            want.split(',').next().unwrap().to_owned(),
        );
        for item in &got {
            sweep.check(
                "add_image_targets",
                &format!("{state} {} among GTK's", item.target.name()),
                gtk_names.contains(&item.target.name()) && item.info == info,
                true,
            );
        }
    }
    sweep.finish();
}

#[test]
fn target_tables_and_entries_copy_and_free_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("TargetEntry and tables");
    let empty = SharedTargetList::new(&[]);
    let converted = empty.to_table();
    sweep.check(
        "target_table_new_from_list",
        "empty",
        format!(
            "n={}|null={}",
            converted.len(),
            flag_of(converted.is_empty())
        ),
        table.want("table|from_empty").into(),
    );
    // target_table_free: dropping the table leaves the list intact.
    let list = SharedTargetList::new(&[entry("a", 0, 1)]);
    let copy = list.to_table();
    drop(copy);
    sweep.check(
        "target_table_free",
        "list kept",
        dump(&list.to_table()),
        "a:0:1".to_owned(),
    );
    let line = |entry: &TargetEntry| {
        format!(
            "{}|{}|{}",
            String::from_utf8_lossy(entry.target().unwrap_or_default()),
            entry.flags(),
            entry.info()
        )
    };
    let source = TargetEntry::new(Some("t1"), 2, 42).unwrap();
    let copy = source.copy();
    sweep.check(
        "TargetEntry::new",
        "fields",
        line(&source),
        table.want("entry|new").into(),
    );
    sweep.check(
        "TargetEntry::copy",
        "fields",
        format!("{}|distinct=1", line(&copy)),
        table.want("entry|copy").into(),
    );
    drop(source);
    sweep.check(
        "TargetEntry::free",
        "copy after source free",
        line(&copy),
        table.want("entry|copy_after_free").into(),
    );
    let unusual = TargetEntry::new(Some(""), 0xff, 0).unwrap();
    sweep.check(
        "TargetEntry::new",
        "empty name, every flag bit",
        line(&unusual),
        table.want("entry|empty_name").into(),
    );
    // HexTk refuses what GTK cannot represent: an embedded NUL (GTK's char* ends there), and an
    // empty or absent name as a list advertisement (GTK interns no atom for it).
    assert!(TargetEntry::from_bytes(Some(b"a\0b"), 0, 0).is_err());
    assert!(unusual.to_advertisement().is_err());
    assert!(
        TargetEntry::new(None, 0, 0)
            .unwrap()
            .to_advertisement()
            .is_err()
    );
    sweep.finish();
}

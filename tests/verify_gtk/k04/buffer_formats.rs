//! Module: hex_toolkit.tests.verify_gtk.k04.buffer_formats
//! Purpose: Prove the GtkTextBuffer rich-text format registry (tagsets, custom formats,
//! unregistering, can-create-tags), serialize and deserialize, the copy and paste target lists
//! and the tag-table property against GTK 3.24.
//! Created: 2026-11-22
//! Architecture: The rows follow probes/buffer_formats.out (V/probes/gtk-k04/buffer_formats.c
//! under LC_ALL=C) in order: a HexTk buffer's selection text locale is explicit and defaults to
//! C, so its text targets name the C charset. The source holds "ab\ncd" with tag "b" on [1,4).

use crate::fixture::on_scenario_stack;
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::gdk_values::{GdkAtom, GdkAtomTable};
use hex_toolkit::selection_data::SharedTargetList;
use hex_toolkit::text_attributes::TextTagValue;
use hex_toolkit::text_buffer::{TextBufferDeserializer, TextBufferSerializer};
use hex_toolkit::text_tag::TextTagPropertyAssignment;
use hex_toolkit::text_view::TextView;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::{TextBuffer, TextTagTable};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/buffer_formats.out");

fn names(atoms: Vec<GdkAtom>) -> String {
    atoms
        .iter()
        .map(GdkAtom::name)
        .collect::<Vec<_>>()
        .join(" ")
}

fn targets(list: Result<SharedTargetList, impl std::fmt::Debug>) -> String {
    list.map_or("refused".to_owned(), |list| {
        list.to_table()
            .iter()
            .map(|e| format!("{}:{}", e.target.name(), e.info))
            .collect::<Vec<_>>()
            .join(" ")
    })
}

fn atom<E>(result: &Result<GdkAtom, E>) -> String {
    result.as_ref().map_or("refused".to_owned(), GdkAtom::name)
}

fn text(buffer: &TextBuffer) -> String {
    buffer.text().replace('\n', "/")
}

/// The probe's rows on the source buffer; orphan, when given, first shows it in a mapped view
/// and destroys the view (the buffer outlives its owner).
fn rows(orphan: Option<&Scene>) -> Vec<(&'static str, String)> {
    let mut rows = Vec::new();
    let b = TextBuffer::from_text("ab\ncd").unwrap();
    if let Some(scene) = orphan {
        let view = TextView::new_with_buffer(b.clone()).unwrap();
        drop(scene.place(&OwnedWidget::new(view), Phase::Destroyed));
    }
    let weight = TextTagPropertyAssignment {
        name: "weight".to_owned(),
        value: TextTagValue::I32(700),
    };
    let bold = b.create_tag_with_values(Some("b"), &[weight]).unwrap();
    let (s, e) = (b.iter_at_offset(1).unwrap(), b.iter_at_offset(4).unwrap());
    b.apply_tag(bold.admission().unwrap(), s, e).unwrap();
    let serializer: Rc<TextBufferSerializer> = Rc::new(|_, content, start, end| {
        let image = content.snapshot();
        Ok(format!("<{}>", start.get_text(end, &image).unwrap()).into_bytes())
    });
    let deserializer: Rc<TextBufferDeserializer> = Rc::new(|_, content, at, data, _| {
        let text = String::from_utf8_lossy(data).into_owned();
        content.insert(at, &text).map_err(Into::into)
    });
    rows.push(("serialize formats fresh", names(b.get_serialize_formats())));
    rows.push((
        "deserialize formats fresh",
        names(b.get_deserialize_formats()),
    ));
    let tagset = b.register_serialize_tagset(None);
    rows.push(("register serialize tagset", atom(&tagset)));
    rows.push((
        "register serialize tagset named",
        atom(&b.register_serialize_tagset(Some("k04"))),
    ));
    let dtagset = b.register_deserialize_tagset(None);
    rows.push(("register deserialize tagset", atom(&dtagset)));
    let custom = b.register_serialize_format("text/x-k04", serializer.clone());
    rows.push(("register serialize format", atom(&custom)));
    let dcustom = b.register_deserialize_format("text/x-k04", deserializer.clone());
    rows.push(("register deserialize format", atom(&dcustom)));
    let again = b.register_serialize_format("text/x-k04", serializer);
    rows.push(("register serialize format twice", atom(&again)));
    rows.push((
        "serialize formats registered",
        names(b.get_serialize_formats()),
    ));
    rows.push((
        "deserialize formats registered",
        names(b.get_deserialize_formats()),
    ));
    let (tagset, dtagset, custom, dcustom) = (
        tagset.unwrap(),
        dtagset.unwrap(),
        custom.unwrap(),
        dcustom.unwrap(),
    );
    let flag =
        |value: Result<bool, _>| value.map_or("refused".to_owned(), |v| u8::from(v).to_string());
    rows.push((
        "can create tags default",
        flag(b.deserialize_get_can_create_tags(&dtagset)),
    ));
    let set = b.deserialize_set_can_create_tags(&dtagset, true);
    let got = flag(b.deserialize_get_can_create_tags(&dtagset));
    rows.push((
        "can create tags set",
        if set.is_ok() {
            got
        } else {
            format!("refused {got}")
        },
    ));
    let set = b.deserialize_set_can_create_tags(&dcustom, true);
    let got = flag(b.deserialize_get_can_create_tags(&dcustom));
    let row = if set.is_ok() {
        got
    } else {
        format!("refused {got}")
    };
    rows.push(("can create tags custom format", row));
    let (start, end) = b.bounds();
    let serialized = b.serialize(&b, &custom, start, end);
    let row = serialized.map_or("refused".to_owned(), |data| {
        format!(
            "{} {}",
            String::from_utf8_lossy(&data).replace('\n', "/"),
            data.len()
        )
    });
    rows.push(("serialize custom", row));
    let unknown = GdkAtomTable::new().intern("text/x-unknown", false).unwrap();
    let row = b
        .serialize(&b, &unknown, start, end)
        .map_or("null 0".to_owned(), |data| format!("data {}", data.len()));
    rows.push(("serialize unregistered", row));
    let data = b.serialize(&b, &tagset, start, end).unwrap();
    let target = TextBuffer::new();
    target.register_deserialize_tagset(None).unwrap();
    let tdeser = target.register_deserialize_tagset(None).unwrap();
    target
        .deserialize_set_can_create_tags(&tdeser, true)
        .unwrap();
    let ok = target
        .deserialize(&target, &tdeser, target.start_iter(), &data)
        .is_ok();
    let image = target.snapshot();
    let tags = image.iter_at_offset(2).unwrap().get_tags(&image).unwrap();
    let weight = tags
        .first()
        .map_or(0, |entry| match entry.tag.style.get_property("weight") {
            Ok(TextTagValue::I32(weight)) => weight,
            _ => 0,
        });
    let row = format!("{} {} {} {weight}", u8::from(ok), text(&target), tags.len());
    rows.push(("rich text round trip", row));
    let garbage = target.deserialize(&target, &tdeser, target.start_iter(), b"garbage");
    let row = format!(
        "{} {}",
        u8::from(garbage.is_ok()),
        if garbage.is_err() { "error" } else { "none" }
    );
    rows.push(("rich text garbage", row));
    let tcustom = target
        .register_deserialize_format("text/x-k04", deserializer)
        .unwrap();
    let ok = target
        .deserialize(&target, &tcustom, target.start_iter(), b"zz")
        .is_ok();
    rows.push((
        "deserialize custom",
        format!("{} {}", u8::from(ok), text(&target)),
    ));
    b.unregister_serialize_format(&custom);
    rows.push((
        "unregister serialize format",
        names(b.get_serialize_formats()),
    ));
    b.unregister_deserialize_format(&dcustom);
    rows.push((
        "unregister deserialize format",
        names(b.get_deserialize_formats()),
    ));
    b.unregister_serialize_format(&custom);
    rows.push(("unregister twice", names(b.get_serialize_formats())));
    let plain = TextBuffer::new();
    rows.push(("copy target list", targets(plain.get_copy_target_list())));
    rows.push(("paste target list", targets(plain.get_paste_target_list())));
    rows.push((
        "copy target list registered",
        targets(b.get_copy_target_list()),
    ));
    rows.push((
        "paste target list registered",
        targets(b.get_paste_target_list()),
    ));
    use hex_toolkit::text_buffer::TextBufferTargetListProperty as P;
    rows.push((
        "copy-target-list property",
        targets(plain.target_list_property(P::CopyTargetList)),
    ));
    rows.push((
        "paste-target-list property",
        targets(plain.target_list_property(P::PasteTargetList)),
    ));
    let table = plain.tag_table();
    let same = table.same_table(&plain.tag_table());
    rows.push((
        "tag-table property",
        format!("{} {}", if same { "same" } else { "other" }, table.len()),
    ));
    let shared = TextTagTable::new();
    let with = TextBuffer::with_tag_table(shared.clone());
    let same = with.tag_table().same_table(&shared);
    rows.push((
        "new with table",
        if same { "same" } else { "other" }.to_owned(),
    ));
    rows
}

fn sweep_rows(title: &str, wanted: impl Fn(&str) -> bool) {
    sweep_rows_on(title, None, wanted);
}

fn sweep_rows_on(title: &str, orphan: Option<&Scene>, wanted: impl Fn(&str) -> bool) {
    let table = ProbeTable::parse(TABLE, 1);
    let mut sweep = Sweep::new(title);
    let got = rows(orphan);
    let probe: Vec<_> = table.rows().collect();
    assert_eq!(probe.len(), got.len(), "one row per probe row");
    for ((key, want), (name, got)) in probe.into_iter().zip(got) {
        assert_eq!(key, name, "row order");
        if wanted(name) {
            sweep.check(name, "row", got.as_str(), want);
        }
    }
    sweep.finish();
}

#[test]
fn text_buffer_format_registry_registers_lists_and_unregisters_like_gtk() {
    sweep_rows("buffer format registry", |name| {
        name.contains("register") || name.contains("formats") || name.contains("can create")
    });
}

#[test]
fn text_buffer_serialize_and_deserialize_round_trip_and_refuse_like_gtk() {
    sweep_rows("buffer serialization", |name| {
        name.starts_with("serialize ") && !name.contains("formats")
            || name.starts_with("rich text")
            || name == "deserialize custom"
    });
}

#[test]
fn text_buffer_target_lists_and_tag_table_property_match_gtk() {
    sweep_rows("buffer targets", |name| {
        name.contains("target") || name.contains("table")
    });
}

#[test]
fn text_buffer_formats_and_target_lists_work_on_a_buffer_orphaned_by_its_view() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        sweep_rows_on("orphaned buffer formats", Some(&scene), |_| true);
    });
}

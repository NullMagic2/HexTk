//! Module: hex_toolkit.tests.verify_gtk.r09.seldlife
//! Purpose: Sweep GtkSelectionData's typed members and targets_include_* classifiers through the
//! value's life states (fresh, set, set again, copy of a dropped original, failed set), and the
//! target list add_*_targets helpers with gtk_targets_include_* through the list's life,
//! against GTK 3.24.
//! Created: 2026-11-29
//! Architecture: probes/seldlife.out (V/probes/gtk2-r09/seldlife.c, LC_ALL=C.UTF-8, so HexTk's
//! text locale is UTF-8). Selection data has no destroy (lifecycle = these value states). Atoms of
//! the TARGETS payloads are interned on the runner's Xvfb.

use crate::fixture::NativeFixture;
use crate::gtk_k13_support::{NATIVE_WAIT, intern_atoms, target};
use crate::gtk_r09_support::flag;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::image::ImagePixels;
use hex_toolkit::selection_data::{
    DisplaySelectionData, SelectionByteOrder, SelectionData, SelectionFormat, SelectionTarget,
    SelectionTextLocale, SharedTargetList, targets_include_image, targets_include_rich_text,
    targets_include_text, targets_include_uri,
};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::text_buffer::TextBuffer;

const TABLE: &str = include_str!("probes/seldlife.out");
const KEY_FIELDS: usize = 2;
const STATES: [&str; 5] = ["fresh", "set", "set_again", "copy_after_free", "failed"];
const UTF8_TARGET: &str = "text/plain;charset=utf-8";
/// PNG encoders differ in compression, so encoded pixbuf payloads compare as "png" (k12:
/// generated files compare structurally; the decoded size is compared beside it).
const PNG_LENGTH: &str = "png";
/// GTK's client-side ATOM/32 payload holds one GdkAtom pointer (8 bytes on LP64) per target;
/// HexTk keeps the 4-byte wire atoms. TARGETS lengths compare as atom counts.
const GTK_ATOM_BYTES: i64 = 8;
const WIRE_ATOM_BYTES: i64 = 4;
/// GTK lists one image target per gdk-pixbuf loader of the host (host configuration, k07
/// lesson); the image list rows compare its first entry and the classifier columns only.
const IMAGE_LIST: &str = "image";

/// The length field of a row in units comparable across the two representations.
fn normalize(member: &str, row: &str, atom_bytes: i64) -> String {
    let Some(start) = row.find("length=") else {
        return row.to_owned();
    };
    let tail = &row[start + "length=".len()..];
    let end = tail.find('|').unwrap_or(tail.len());
    let length: i64 = tail[..end].parse().unwrap();
    let shown = match member {
        "pixbuf" if length > 0 => PNG_LENGTH.to_owned(),
        "targets" if length > 0 => format!("{}atoms", length / atom_bytes),
        _ => length.to_string(),
    };
    format!("{}length={shown}{}", &row[..start], &tail[end..])
}

fn pixbuf() -> ImagePixels {
    let dimensions = PixelDimensions::new(2, 1).unwrap();
    let surface = CpuSurface::new(dimensions, RgbaPixel::new(0x11, 0x22, 0x33, 0x44)).unwrap();
    ImagePixels::new(surface, RgbProfile::Srgb)
}

fn dump(data: &SelectionData) -> String {
    format!(
        "type={}|length={}",
        data.data_type().map_or("null", SelectionTarget::name),
        data.get_length()
    )
}

struct Classes<'a> {
    fixture: &'a NativeFixture,
    buffer: &'a TextBuffer,
}

impl Classes<'_> {
    fn block<F: std::future::Future>(&self, future: F) -> F::Output {
        self.fixture
            .context
            .wait_future(future, NATIVE_WAIT)
            .expect("native reply within the bound")
    }

    /// The probe's targets_of(): get_targets, then the four classifiers.
    fn targets(&self, data: &SelectionData) -> String {
        let native = self.fixture.display();
        let order = SelectionByteOrder::Little;
        let payload = DisplaySelectionData::new(native.identity(), data.copy());
        let names = self
            .block(payload.target_names(native, order))
            .ok()
            .flatten();
        let locale = target(UTF8_TARGET);
        let text = self
            .block(payload.targets_include_text(native, order, Some(&locale)))
            .unwrap_or(false);
        let image = self
            .block(payload.targets_include_image(native, order, false))
            .unwrap_or(false);
        let uri = self
            .block(payload.targets_include_uri(native, order))
            .unwrap_or(false);
        let rich = self
            .block(payload.targets_include_rich_text(native, order, self.buffer))
            .unwrap_or(false);
        format!(
            "ok={}|n={}|text={}|image={}|uri={}|rich={}",
            flag(names.is_some()),
            names.map_or(-1, |n| n.len() as i64),
            flag(text),
            flag(image),
            flag(uri),
            flag(rich)
        )
    }

    fn row(&self, data: &SelectionData) -> String {
        let text = data.text().unwrap_or_else(|_| "null".to_owned());
        let uris = data.uris().map_or("null".to_owned(), |uris| {
            format!(
                "{}:{}",
                uris.len(),
                uris.first().map_or("-", String::as_str)
            )
        });
        let pixbuf = data.get_pixbuf().map_or("null".to_owned(), |p| {
            format!("{}x{}", p.dimensions().width(), p.dimensions().height())
        });
        format!(
            "{}|text={text}|uris={uris}|pixbuf={pixbuf}|{}",
            dump(data),
            self.targets(data)
        )
    }
}

/// One member's write in the probe's order (-1: the member is read-only here).
fn write(member: &str, data: &mut SelectionData, step: usize, atoms: &[u32]) -> i32 {
    let ok = |done: bool| i32::from(done);
    match member {
        "text" => ok(data
            .set_text(if step == 1 { "r09 text" } else { "again" })
            .is_ok()),
        "uris" => {
            let uris: &[&str] = if step == 1 {
                &["file:///r09/a", "file:///r09/b"]
            } else {
                &["file:///r09/z"]
            };
            ok(data.set_uris(uris).is_ok())
        }
        "pixbuf" => ok(data.set_pixbuf(&pixbuf()).is_ok()),
        _ => {
            let count = if step == 1 { atoms.len() } else { 1 };
            data.set_targets(&atoms[..count], SelectionByteOrder::Little);
            1
        }
    }
}

fn late_write(member: &str, data: &mut SelectionData) -> i32 {
    let ok = |done: bool| i32::from(done);
    match member {
        "text" => ok(data.set_text("late").is_ok()),
        "uris" => ok(data.set_uris(&["file:///r09/z"]).is_ok()),
        "pixbuf" => ok(data.set_pixbuf(&pixbuf()).is_ok()),
        _ => -1,
    }
}

#[test]
fn selection_data_members_through_value_life_states_match_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("SelectionData life states");
    let fixture = NativeFixture::open();
    let buffer = TextBuffer::new();
    buffer.register_deserialize_tagset(Some("r09")).unwrap();
    let classes = Classes {
        fixture: &fixture,
        buffer: &buffer,
    };
    let atoms = intern_atoms(&["UTF8_STRING", "image/png", "text/uri-list"]);
    for (member, name) in [
        ("text", "UTF8_STRING"),
        ("uris", "text/uri-list"),
        ("pixbuf", "image/png"),
        ("targets", "TARGETS"),
    ] {
        let mut data = SelectionData::new(target("CLIPBOARD"), target(name));
        for (step, state) in STATES.iter().enumerate() {
            let mut ret = -1;
            if step == 1 || step == 2 {
                ret = write(member, &mut data, step, &atoms);
            }
            if step == 3 {
                let copy = data.copy();
                drop(std::mem::replace(&mut data, copy));
            }
            if step == 4 {
                data.set_failed(target("ATOM"), SelectionFormat::Bits8, -1)
                    .unwrap();
            }
            sweep.check(
                member,
                state,
                normalize(
                    member,
                    &format!("ret={ret}|{}", classes.row(&data)),
                    WIRE_ATOM_BYTES,
                ),
                normalize(
                    member,
                    table.want(&format!("{member}|{state}")),
                    GTK_ATOM_BYTES,
                ),
            );
        }
        let ret = late_write(member, &mut data);
        sweep.check(
            member,
            "write after failed",
            normalize(
                member,
                &format!("ret={ret}|{}", dump(&data)),
                WIRE_ATOM_BYTES,
            ),
            normalize(
                member,
                table.want(&format!("{member}|write_after_failed")),
                GTK_ATOM_BYTES,
            ),
        );
        let mut other = SelectionData::new(target("CLIPBOARD"), target("x-r09-other"));
        let ret = late_write(member, &mut other);
        sweep.check(
            member,
            "wrong target",
            format!("ret={ret}|{}", dump(&other)),
            table.want(&format!("{member}|wrong_target")).to_owned(),
        );
    }
    sweep.finish();
}

fn list_dump(list: &SharedTargetList) -> String {
    let entries = list.to_table();
    if entries.is_empty() {
        return "-".to_owned();
    }
    entries
        .iter()
        .map(|e| format!("{}:{}", e.target.name(), e.info))
        .collect::<Vec<_>>()
        .join(",")
}

fn includes(list: &SharedTargetList, buffer: &TextBuffer) -> String {
    let targets: Vec<SelectionTarget> = list.to_table().iter().map(|e| e.target.clone()).collect();
    format!(
        "text={}|image={}|uri={}|rich={}",
        flag(targets_include_text(&targets, Some(&target(UTF8_TARGET))).unwrap()),
        flag(targets_include_image(&targets, false)),
        flag(targets_include_uri(&targets)),
        flag(targets_include_rich_text(&targets, buffer))
    )
}

fn add(kind: &str, list: &SharedTargetList, info: u32, pass: usize, buffer: &TextBuffer) {
    match kind {
        "text" => list.add_text_targets(info, None).unwrap(),
        "uri" => list.add_uri_targets(info, false),
        "image" => list.add_image_targets(info, pass < 2),
        _ => list
            .add_rich_text_targets_for_buffer(info, pass == 0, buffer)
            .unwrap(),
    }
}

/// The host-dependent image list compares as its first entry plus the classifier columns.
fn image_view(row: &str) -> String {
    let (entries, classes) = row.split_once("|text=").unwrap();
    let first = entries.split(',').next().unwrap();
    format!("{first}|text={classes}")
}

#[test]
fn target_list_helpers_and_include_functions_through_list_life_match_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("target list life");
    let buffer = TextBuffer::new();
    buffer.register_deserialize_tagset(Some("r09")).unwrap();
    let locale = SelectionTextLocale::new("UTF-8", true).unwrap();
    for (kind, info) in [("text", 3), ("uri", 4), ("image", 5), ("rich_text", 6)] {
        let list = SharedTargetList::with_text_locale(&[], locale.clone());
        let mut rows = vec![(
            "empty",
            format!("{}|{}", list_dump(&list), includes(&list, &buffer)),
        )];
        for (pass, case) in ["fresh", "again"].iter().enumerate() {
            add(kind, &list, info, pass, &buffer);
            rows.push((
                case,
                format!("{}|{}", list_dump(&list), includes(&list, &buffer)),
            ));
        }
        let second = list.r#ref();
        list.unref();
        add(kind, &second, 7, 2, &buffer);
        rows.push((
            "after_first_unref",
            format!("{}|{}", list_dump(&second), includes(&second, &buffer)),
        ));
        for (case, got) in rows {
            let want = table.want(&format!("list|{kind}.{case}"));
            if kind == IMAGE_LIST && case != "empty" {
                sweep.check(kind, case, image_view(&got), image_view(want));
            } else {
                sweep.check(kind, case, got, want.to_owned());
            }
        }
    }
    sweep.finish();
}

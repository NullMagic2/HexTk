//! Module: hex_toolkit.tests.verify_gtk.k13.selection
//! Purpose: Sweep GtkSelectionData: the getters of fresh, set, empty and failed payloads, copy and
//! free, set_text and get_text over every text target, the URI list, pixbuf payloads, TARGETS
//! payloads and the selection-data and free gtk_targets_include_* classifiers.
//! Created: 2026-11-24
//! Architecture: Rows come from probes/seldata.out (LC_ALL=C) and, for the text rows,
//! probes/seldata_utf8.out (LC_ALL=C.UTF-8): HexTk's COMPOUND_TEXT follows a UTF-8 locale, so the
//! text rows compare with GTK in that locale. TARGETS payloads hold atoms interned on the
//! runner's Xvfb server and resolve through DisplaySelectionData on that display only.

use crate::fixture::NativeFixture;
use crate::gtk_k13_support::{KEY_FIELDS, NATIVE_WAIT, flag, hex, intern_atoms, join, target};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::image::ImagePixels;
use hex_toolkit::selection_data::{
    DisplaySelectionData, SelectionByteOrder, SelectionData, SelectionFormat, SelectionTarget,
    targets_include_image, targets_include_rich_text, targets_include_text, targets_include_uri,
};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::text_buffer::TextBuffer;

const TABLE: &str = include_str!("probes/seldata.out");
const TEXT_TABLE: &str = include_str!("probes/seldata_utf8.out");
const TEXT_TARGETS: [&str; 9] = [
    "UTF8_STRING",
    "STRING",
    "TEXT",
    "COMPOUND_TEXT",
    "text/plain",
    "text/plain;charset=utf-8",
    "text/plain;charset=ISO-8859-1",
    "image/png",
    "text/html",
];
const TEXTS: [(&str, &str); 7] = [
    ("ascii", "hello"),
    ("latin", "h\u{e9}llo"),
    ("crlf", "a\r\nb\nc\rd"),
    ("euro", "1\u{20ac}"),
    ("ctrl", "t\tx\u{1}y"),
    ("nul", "a\0b"),
    ("empty", ""),
];
/// libX11's UTF-8 locale writes the euro sign as ISO 8859-15 and HexTk as a UTF-8 segment; both
/// decode back alike, and the choice is the X locale database's, not GTK's (k07 lesson).
const COMPOUND_EURO_ROWS: [&str; 2] = ["TEXT/euro", "COMPOUND_TEXT/euro"];
const HEX_COMPOUND_EURO: &str = "type=COMPOUND_TEXT|format=8|length=10|data=1b254731e282ac1b2540";
/// (case, payload type, format bits, bytes) of the get_text probe rows.
const GET_TEXT_ROWS: [(&str, &str, u8, &[u8]); 18] = [
    ("utf8", "UTF8_STRING", 8, b"h\xc3\xa9"),
    ("utf8_f16", "UTF8_STRING", 16, b"h\xc3\xa9x"),
    ("utf8_f32", "UTF8_STRING", 32, b"abcd"),
    ("utf8_invalid", "UTF8_STRING", 8, b"a\xffb"),
    ("utf8_nul", "UTF8_STRING", 8, b"a\0b"),
    ("string_latin", "STRING", 8, b"h\xe9"),
    ("string_crlf", "STRING", 8, b"a\r\nb"),
    (
        "plain_utf8_crlf",
        "text/plain;charset=utf-8",
        8,
        b"a\r\nb\rc",
    ),
    (
        "plain_utf8_invalid",
        "text/plain;charset=utf-8",
        8,
        b"a\xff",
    ),
    ("plain_ascii", "text/plain", 8, b"abc"),
    ("plain_ascii_high", "text/plain", 8, b"a\xe9"),
    ("plain_latin1", "text/plain;charset=ISO-8859-1", 8, b"a\xe9"),
    ("html", "text/html", 8, b"<b>x</b>"),
    ("uri", "text/uri-list", 8, b"file:///a\r\n"),
    ("empty_utf8", "UTF8_STRING", 8, b""),
    ("compound_latin1", "COMPOUND_TEXT", 8, b"h\xe9"),
    ("compound_latin9", "COMPOUND_TEXT", 8, b"1\x1b-b\xa4"),
    (
        "compound_utf8_segment",
        "COMPOUND_TEXT",
        8,
        b"1\x1b%G\xe2\x82\xac\x1b%@",
    ),
];
/// Targets every host saves or refuses alike (PNG, BMP; no GIF, XPM, text). GTK's JPEG saver
/// depends on the host's loaders (glycin refuses it here), so image/jpeg is left out.
const PIXBUF_TARGETS: [&str; 5] = [
    "image/png",
    "image/bmp",
    "image/gif",
    "text/plain",
    "image/x-xpixmap",
];
/// Rows that need a BMP decoder, checked by the ignored bmp test.
const BMP_READ_ROWS: [&str; 2] = ["image/bmp", "bmp"];
const RICH_FORMAT: &str = "application/x-gtk-text-buffer-rich-text;format=k13";
/// The classifier sets of the probe, by case.
const TARGET_SETS: [(&str, &[&str]); 18] = [
    ("none", &[]),
    ("utf8", &["UTF8_STRING"]),
    ("plain", &["text/plain"]),
    ("plain_utf8", &["text/plain;charset=utf-8"]),
    ("compound", &["COMPOUND_TEXT"]),
    ("text_atom", &["TEXT"]),
    ("string", &["STRING"]),
    ("locale_c", &["text/plain;charset=ANSI_X3.4-1968"]),
    ("html", &["text/html"]),
    ("uri", &["text/uri-list"]),
    ("portal", &["application/vnd.portal.filetransfer"]),
    ("portal_files", &["application/vnd.portal.files"]),
    ("png", &["image/png"]),
    ("jpeg", &["image/jpeg"]),
    ("bmp", &["image/bmp"]),
    ("svg", &["image/svg+xml"]),
    ("rich", &[RICH_FORMAT]),
    (
        "mixed",
        &["TARGETS", "text/html", "image/png", "text/uri-list"],
    ),
];
/// The probe's C locale charset target, given to the text classifier as GTK's locale.
const C_LOCALE_TARGET: &str = "text/plain;charset=ANSI_X3.4-1968";

fn data(name: &str) -> SelectionData {
    SelectionData::new(target("CLIPBOARD"), target(name))
}

fn format_bits(format: Option<SelectionFormat>) -> u8 {
    format.map_or(0, SelectionFormat::bits)
}

fn format_of(bits: u8) -> SelectionFormat {
    match bits {
        8 => SelectionFormat::Bits8,
        16 => SelectionFormat::Bits16,
        _ => SelectionFormat::Bits32,
    }
}

/// The probe's dump(): type, format, length and the data bytes.
fn dump(data: &SelectionData) -> String {
    format!(
        "type={}|format={}|length={}|data={}",
        data.data_type().map_or("null", SelectionTarget::name),
        format_bits(data.format()),
        data.get_length(),
        hex(data.data())
    )
}

/// gtk_selection_data_get_text as the probe prints it: the UTF-8 bytes, or null.
fn text_of(data: &SelectionData) -> String {
    data.text()
        .map_or("null".to_owned(), |text| hex(Some(text.as_bytes())))
}

#[test]
fn selection_data_getters_copy_and_free_match_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("SelectionData getters");
    let mut payload = data("UTF8_STRING");
    let fresh = format!(
        "selection={}|target={}|type={}|format={}|length={}|data_null={}|display=1",
        payload.selection().name(),
        payload.target().name(),
        payload.data_type().map_or("null", SelectionTarget::name),
        format_bits(payload.format()),
        payload.get_length(),
        flag(payload.data().is_none())
    );
    sweep.check(
        "getters",
        "fresh",
        fresh,
        table.want("getters|fresh").into(),
    );
    let with_length = payload.data_with_length();
    sweep.check(
        "get_data_with_length",
        "fresh",
        format!(
            "null={}|len={}",
            flag(with_length.is_none()),
            with_length.map_or(-1, |(_, length)| length as i32)
        ),
        table.want("getters|fresh_with_length").into(),
    );
    payload.set(target("x-raw"), SelectionFormat::Bits16, b"abc");
    sweep.check(
        "set",
        "odd16",
        dump(&payload),
        table.want("getters|set_odd16").into(),
    );
    sweep.check(
        "get_data",
        "terminated",
        payload.terminated_data().map(|bytes| bytes[3]).unwrap_or(1),
        table.want("getters|set_odd16_terminated").parse().unwrap(),
    );
    payload.set(target("x-raw"), SelectionFormat::Bits8, b"");
    sweep.check(
        "set",
        "empty",
        dump(&payload),
        table.want("getters|set_empty").into(),
    );
    sweep.check(
        "get_data",
        "empty is not null",
        flag(payload.data().is_none()),
        table.want("getters|set_empty_data_null").into(),
    );
    payload
        .set_failed(target("x-raw"), SelectionFormat::Bits8, -1)
        .unwrap();
    sweep.check(
        "set",
        "failed",
        dump(&payload),
        table.want("getters|set_failed").into(),
    );
    sweep.check(
        "get_data",
        "failed is null",
        flag(payload.data().is_none()),
        table.want("getters|set_failed_data_null").into(),
    );
    sweep.check(
        "get_selection/get_target",
        "after sets",
        format!(
            "selection={}|target={}",
            payload.selection().name(),
            payload.target().name()
        ),
        table.want("getters|after_sets").into(),
    );
    // A non-negative length is not a failed request: set_failed refuses and keeps the payload.
    assert!(
        payload
            .set_failed(target("x-raw"), SelectionFormat::Bits8, 0)
            .is_err()
    );
    sweep.check(
        "set_failed",
        "refused",
        dump(&payload),
        table.want("getters|set_failed").into(),
    );

    payload.set(target("x-raw"), SelectionFormat::Bits8, b"xyz");
    let copy = payload.copy();
    sweep.check("copy", "copy", dump(&copy), table.want("copy|copy").into());
    payload.set(target("x-new"), SelectionFormat::Bits8, b"q");
    sweep.check(
        "copy",
        "after source set",
        dump(&copy),
        table.want("copy|copy_after_source_set").into(),
    );
    sweep.check(
        "set",
        "source after set",
        dump(&payload),
        table.want("copy|source_after_set").into(),
    );
    // gtk_selection_data_free: the copy outlives its freed source unchanged.
    drop(payload);
    sweep.check(
        "free",
        "copy after source free",
        dump(&copy),
        table.want("copy|copy_after_source_set").into(),
    );
    let unset = data("UTF8_STRING").copy();
    sweep.check(
        "copy",
        "unset",
        dump(&unset),
        table.want("copy|copy_unset").into(),
    );
    sweep.finish();
}

#[test]
fn selection_data_set_text_matches_gtk_for_every_target() {
    let table = ProbeTable::parse(TEXT_TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("SelectionData set_text");
    for name in TEXT_TARGETS {
        for (label, text) in TEXTS {
            let case = format!("{name}/{label}");
            let mut payload = data(name);
            let accepted = payload.set_text(text).is_ok();
            sweep.check(
                "set_text",
                &case,
                format!("ret={}", flag(accepted)),
                table.want(&format!("set_text|{case}")).into(),
            );
            let want_data = if COMPOUND_EURO_ROWS.contains(&case.as_str()) {
                HEX_COMPOUND_EURO.to_owned()
            } else {
                table.want(&format!("set_text_data|{case}")).to_owned()
            };
            sweep.check("set_text payload", &case, dump(&payload), want_data);
            sweep.check(
                "get_text after set_text",
                &case,
                text_of(&payload),
                table.want(&format!("set_text_back|{case}")).into(),
            );
        }
    }
    sweep.finish();
}

#[test]
fn selection_data_get_text_decodes_like_gtk() {
    let table = ProbeTable::parse(TEXT_TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("SelectionData get_text");
    for (case, data_type, bits, bytes) in GET_TEXT_ROWS {
        let mut payload = data(data_type);
        payload.set(target(data_type), format_of(bits), bytes);
        sweep.check(
            "get_text",
            case,
            text_of(&payload),
            table.want(&format!("get_text|{case}")).into(),
        );
    }
    sweep.check(
        "get_text",
        "unset",
        text_of(&data("UTF8_STRING")),
        table.want("get_text|unset").into(),
    );
    sweep.finish();
}

#[test]
fn selection_data_uri_lists_match_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("SelectionData URIs");
    let lists: [(&str, &str, &[&str]); 4] = [
        (
            "two",
            "text/uri-list",
            &["file:///a%20b", "http://x.org/p?q=1"],
        ),
        ("nonascii", "text/uri-list", &["file:///\u{e9}"]),
        ("empty", "text/uri-list", &[]),
        (
            "wrong_target",
            "UTF8_STRING",
            &["file:///a%20b", "http://x.org/p?q=1"],
        ),
    ];
    for (case, name, uris) in lists {
        let mut payload = data(name);
        let accepted = payload.set_uris(uris).is_ok();
        sweep.check(
            "set_uris",
            case,
            format!("ret={}", flag(accepted)),
            table.want(&format!("set_uris|{case}")).into(),
        );
        sweep.check(
            "set_uris payload",
            case,
            dump(&payload),
            table.want(&format!("set_uris_data|{case}")).into(),
        );
        sweep.check(
            "get_uris after set_uris",
            case,
            uris_of(&payload),
            table.want(&format!("set_uris_back|{case}")).into(),
        );
    }
    let payloads: [(&str, &str, u8, &str); 6] = [
        ("lf", "text/uri-list", 8, "file:///a\nfile:///b\n"),
        (
            "comments",
            "text/uri-list",
            8,
            "# c\r\nfile:///a\r\n\r\n  file:///b  \r\n",
        ),
        ("no_newline", "text/uri-list", 8, "file:///a"),
        ("format16", "text/uri-list", 16, "file:///a\r\n"),
        ("wrong_type", "UTF8_STRING", 8, "file:///a\r\n"),
        ("empty", "text/uri-list", 8, ""),
    ];
    for (case, data_type, bits, text) in payloads {
        let mut payload = data("text/uri-list");
        payload.set(target(data_type), format_of(bits), text.as_bytes());
        sweep.check(
            "get_uris",
            case,
            uris_of(&payload),
            table.want(&format!("get_uris|{case}")).into(),
        );
    }
    sweep.check(
        "get_uris",
        "unset",
        uris_of(&data("text/uri-list")),
        table.want("get_uris|unset").into(),
    );
    sweep.finish();
}

/// gtk_selection_data_get_uris as the probe prints it; an empty list is NULL in GTK.
fn uris_of(data: &SelectionData) -> String {
    match data.uris() {
        Ok(uris) if !uris.is_empty() => join(Some(&uris)),
        _ => "null".to_owned(),
    }
}

fn probe_pixbuf() -> ImagePixels {
    let dimensions = PixelDimensions::new(3, 2).unwrap();
    let surface = CpuSurface::new(dimensions, RgbaPixel::new(0x11, 0x22, 0x33, 0x44)).unwrap();
    ImagePixels::new(surface, RgbProfile::Srgb)
}

fn pixbuf_line(pixels: Option<&ImagePixels>) -> String {
    let Some(pixels) = pixels else {
        return "null".to_owned();
    };
    let first = pixels.surface().pixels()[0];
    format!(
        "{}x{}|alpha={}|px={:02x}{:02x}{:02x}",
        pixels.dimensions().width(),
        pixels.dimensions().height(),
        flag(pixels.has_alpha()),
        first.red,
        first.green,
        first.blue
    )
}

#[test]
fn selection_data_pixbuf_payloads_match_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("SelectionData pixbuf");
    let source = probe_pixbuf();
    for name in PIXBUF_TARGETS {
        let mut payload = data(name);
        let accepted = payload.set_pixbuf(&source).is_ok();
        sweep.check(
            "set_pixbuf",
            name,
            format!(
                "ret={}|type={}|format={}|nonempty={}",
                flag(accepted),
                payload.data_type().map_or("null", SelectionTarget::name),
                format_bits(payload.format()),
                flag(payload.get_length() > 0)
            ),
            table.want(&format!("set_pixbuf|{name}")).into(),
        );
        if BMP_READ_ROWS.contains(&name) {
            continue;
        }
        sweep.check(
            "get_pixbuf after set_pixbuf",
            name,
            pixbuf_line(payload.get_pixbuf().as_deref()),
            table.want(&format!("set_pixbuf_back|{name}")).into(),
        );
    }
    let mut garbage = data("image/png");
    garbage.set(target("image/png"), SelectionFormat::Bits8, b"garbage");
    sweep.check(
        "get_pixbuf",
        "garbage",
        if garbage.get_pixbuf().is_some() {
            "pixbuf"
        } else {
            "null"
        },
        table.want("get_pixbuf|garbage"),
    );
    sweep.check(
        "get_pixbuf",
        "unset",
        if data("image/png").get_pixbuf().is_some() {
            "pixbuf"
        } else {
            "null"
        },
        table.want("get_pixbuf|unset"),
    );
    sweep.finish();
}

fn targets(names: &[&str]) -> Vec<SelectionTarget> {
    names.iter().map(|name| target(name)).collect()
}

/// A buffer with the probe's deserialize tagset "k13".
fn rich_buffer() -> TextBuffer {
    let buffer = TextBuffer::new();
    let atom = buffer.register_deserialize_tagset(Some("k13")).unwrap();
    assert_eq!(atom.name(), RICH_FORMAT);
    buffer
}

#[test]
fn targets_include_functions_classify_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("gtk_targets_include_*");
    let buffer = rich_buffer();
    let locale = target(C_LOCALE_TARGET);
    for (case, names) in TARGET_SETS {
        if BMP_READ_ROWS.contains(&case) {
            continue;
        }
        let list = targets(names);
        let got = format!(
            "text={}|uri={}|image_r={}|image_w={}|rich={}",
            flag(targets_include_text(&list, Some(&locale)).unwrap()),
            flag(targets_include_uri(&list)),
            flag(targets_include_image(&list, false)),
            flag(targets_include_image(&list, true)),
            flag(targets_include_rich_text(&list, &buffer))
        );
        sweep.check(
            "targets_include",
            case,
            got,
            table.want(&format!("include|{case}")).into(),
        );
    }
    // GTK takes the locale charset of the process; an invalid charset target is refused.
    assert!(targets_include_text(&targets(&["UTF8_STRING"]), Some(&target("text/html"))).is_err());
    sweep.finish();
}

/// Drives one atom-name future on the fixture's context (bounded; atom reads are idempotent).
fn block<F: std::future::Future>(fixture: &NativeFixture, future: F) -> F::Output {
    fixture
        .context
        .wait_future(future, NATIVE_WAIT)
        .expect("native reply within the bound")
}

/// The probe's classifier columns for one TARGETS payload.
fn classify(
    fixture: &NativeFixture,
    payload: &DisplaySelectionData,
    buffer: &TextBuffer,
) -> String {
    let native = fixture.display();
    let order = SelectionByteOrder::Little;
    let locale = target(C_LOCALE_TARGET);
    let text = block(
        fixture,
        payload.targets_include_text(native, order, Some(&locale)),
    );
    let uri = block(fixture, payload.targets_include_uri(native, order));
    let image_r = block(fixture, payload.targets_include_image(native, order, false));
    let image_w = block(fixture, payload.targets_include_image(native, order, true));
    let rich = block(
        fixture,
        payload.targets_include_rich_text(native, order, buffer),
    );
    format!(
        "text={}|uri={}|image_r={}|image_w={}|rich={}",
        flag(text.unwrap()),
        flag(uri.unwrap()),
        flag(image_r.unwrap()),
        flag(image_w.unwrap()),
        flag(rich.unwrap())
    )
}

#[test]
fn selection_data_targets_payloads_resolve_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("SelectionData get_targets");
    let fixture = NativeFixture::open();
    let native = fixture.display();
    let display = native.identity();
    let buffer = rich_buffer();
    let order = SelectionByteOrder::Little;
    for (case, names) in TARGET_SETS {
        if BMP_READ_ROWS.contains(&case) {
            continue;
        }
        let mut payload = data("TARGETS");
        payload.set_targets(&intern_atoms(names), order);
        let payload = DisplaySelectionData::new(display.clone(), payload);
        let resolved = block(&fixture, payload.target_names(native, order))
            .expect("names resolve")
            .expect("ATOM payload");
        let resolved: Vec<String> = resolved.iter().map(|t| t.name().to_owned()).collect();
        let got = format!(
            "ret=1|n={}|{}|{}",
            resolved.len(),
            join(Some(&resolved)),
            classify(&fixture, &payload, &buffer)
        );
        sweep.check(
            "get_targets",
            case,
            got,
            table.want(&format!("sd_targets|{case}")).into(),
        );
    }
    // A STRING-typed, an 8-bit and an unset payload are no TARGETS list: get_targets fails and
    // every classifier answers FALSE.
    let utf8 = intern_atoms(&["UTF8_STRING"])[0].to_le_bytes();
    for case in ["wrong_type", "wrong_format", "unset"] {
        let mut payload = data("TARGETS");
        match case {
            "wrong_type" => payload.set(target("STRING"), SelectionFormat::Bits32, &utf8),
            "wrong_format" => payload.set(target("ATOM"), SelectionFormat::Bits8, &utf8),
            _ => {}
        }
        let payload = DisplaySelectionData::new(display.clone(), payload);
        let names = block(&fixture, payload.target_names(native, order)).unwrap();
        let classes = classify(&fixture, &payload, &buffer);
        let got = format!(
            "ret={}|n=-1|null={}|{}",
            flag(names.is_some()),
            flag(names.is_none()),
            classes.split('|').next().unwrap()
        );
        sweep.check(
            "get_targets",
            case,
            got,
            table.want(&format!("sd_targets_bad|{case}")).into(),
        );
        sweep.check(
            "targets_include_*",
            case,
            classes,
            "text=0|uri=0|image_r=0|image_w=0|rich=0".to_owned(),
        );
    }
    // get_display: the payload and its copy keep the display they were received on.
    let payload = DisplaySelectionData::new(display.clone(), data("TARGETS"));
    assert!(payload.get_display() == &display);
    assert!(payload.copy().get_display() == &display);
    sweep.finish();
}

#[test]
#[ignore = "HexTk has no BMP decoder (image.rs ImageFormat::Bmp is save-only): GTK reads BMP \
            payloads back and counts image/bmp as a readable image target"]
fn selection_data_bmp_payloads_read_back_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("SelectionData BMP");
    let mut payload = data("image/bmp");
    payload.set_pixbuf(&probe_pixbuf()).unwrap();
    sweep.check(
        "get_pixbuf after set_pixbuf",
        "image/bmp",
        pixbuf_line(payload.get_pixbuf().as_deref()),
        table.want("set_pixbuf_back|image/bmp").into(),
    );
    let list = targets(&["image/bmp"]);
    sweep.check(
        "targets_include_image",
        "bmp readable",
        format!("image_r={}", flag(targets_include_image(&list, false))),
        table
            .want("include|bmp")
            .split('|')
            .nth(2)
            .unwrap()
            .to_owned(),
    );
    sweep.finish();
}

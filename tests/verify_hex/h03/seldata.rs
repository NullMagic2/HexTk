//! Module: hex_toolkit.tests.verify_hex.h03.seldata
//! Purpose: Prove portable selection payloads, text/URI/atom/image conversions and target
//! tables, advertisement groups and negotiation.
//! Created: 2026-11-18
//! Architecture: Pure SelectionData and SelectionTargetList values; no display is opened.
//! Image payloads reuse the named PNG fixtures of the png group.

use crate::hex_h03_png::{GRAY_UNTAGGED, PALETTE_ALPHA};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::png::PngEncodeError;
use hex_toolkit::selection_data::{
    SelectionByteOrder, SelectionData, SelectionDataError, SelectionFormat, SelectionImageError,
    SelectionTarget, SelectionTargetEntry, SelectionTargetFlags, SelectionTargetList, TargetEntry,
    compound_text_to_utf8, selection_targets, selection_targets_include, selection_text,
    selection_uris, targets_include_image, targets_include_text, targets_include_uri,
};
use hex_toolkit::surface::RgbaPixel;

const LOCALE: &str = "text/plain;charset=ISO-8859-1";
const TEXT_GROUP: [&str; 7] = [
    "UTF8_STRING",
    "COMPOUND_TEXT",
    "TEXT",
    "STRING",
    "text/plain;charset=utf-8",
    LOCALE,
    "text/plain",
];
const PORTAL_GROUP: [&str; 3] = [
    "text/uri-list",
    "application/vnd.portal.filetransfer",
    "application/vnd.portal.files",
];

fn target(name: &str) -> SelectionTarget {
    SelectionTarget::new(name).unwrap()
}

fn data(name: &str) -> SelectionData {
    SelectionData::new(target("CLIPBOARD"), target(name))
}

fn names(list: &SelectionTargetList) -> Vec<&str> {
    list.entries()
        .iter()
        .map(|entry| entry.target.name())
        .collect()
}

fn entry(name: &str, flags: u8, info: u32) -> SelectionTargetEntry {
    SelectionTargetEntry::new(name, SelectionTargetFlags::new(flags).unwrap(), info).unwrap()
}

#[test]
fn payloads_distinguish_empty_data_from_failed_requests_and_copy_independently() {
    assert_eq!(
        SelectionTarget::new(""),
        Err(SelectionDataError::InvalidTarget)
    );
    assert_eq!(
        SelectionTarget::new("a\0b"),
        Err(SelectionDataError::InvalidTarget)
    );
    assert_eq!(
        (
            SelectionFormat::Bits16.bits(),
            SelectionFormat::Bits32.bytes()
        ),
        (16, 4)
    );
    let mut selection = data("UTF8_STRING");
    assert_eq!(selection.selection().name(), "CLIPBOARD");
    assert_eq!(
        (selection.data(), selection.length(), selection.get_length()),
        (None, None, -1)
    );
    assert_eq!(selection.text(), Err(SelectionDataError::Unavailable));
    selection.set(target("UTF8_STRING"), SelectionFormat::Bits8, b"");
    assert_eq!(selection.data(), Some(&[][..]));
    assert_eq!((selection.length(), selection.get_length()), (Some(0), 0));
    assert_eq!(selection.terminated_data(), Some(&[0][..]));
    assert_eq!(selection.data_with_length(), Some((&[][..], 0)));
    selection.set(target("STRING"), SelectionFormat::Bits8, b"keep");
    assert_eq!(
        selection.set_failed(target("STRING"), SelectionFormat::Bits8, 0),
        Err(SelectionDataError::UnsupportedConversion)
    );
    assert_eq!(
        selection.data(),
        Some(&b"keep"[..]),
        "refusal keeps the payload"
    );
    let copy = selection.copy();
    selection
        .set_failed(target("INCR"), SelectionFormat::Bits32, -1)
        .unwrap();
    assert_eq!((selection.data(), selection.get_length()), (None, -1));
    assert_eq!(
        selection.data_type().map(SelectionTarget::name),
        Some("INCR")
    );
    assert_eq!(selection.format(), Some(SelectionFormat::Bits32));
    assert_eq!(copy.data(), Some(&b"keep"[..]), "copies are independent");
    selection.clear();
    assert_eq!((selection.data_type(), selection.get_length()), (None, -1));

    let mut atoms = data("TARGETS");
    atoms.set(target("ATOM"), SelectionFormat::Bits32, &[1, 0, 0, 0, 9]);
    assert_eq!(
        atoms.data(),
        Some(&[1, 0, 0, 0, 9][..]),
        "raw bytes keep a partial unit"
    );
    assert_eq!(
        atoms.targets(SelectionByteOrder::Little),
        Err(SelectionDataError::MisalignedData)
    );
}

#[test]
fn text_conversions_cover_utf8_string_compound_and_plain_targets() {
    let mut utf8 = data("UTF8_STRING");
    utf8.set_text("a\0b").unwrap();
    assert_eq!(utf8.data(), Some(&b"a\0b"[..]));
    assert_eq!(utf8.text().unwrap(), "a");
    utf8.set(target("UTF8_STRING"), SelectionFormat::Bits8, &[0xff, 0xfe]);
    assert_eq!(utf8.text(), Err(SelectionDataError::InvalidUtf8));

    let mut string = data("STRING");
    string.set_text("é\r\nx\u{1}\u{85}☃").unwrap();
    assert_eq!(string.data(), Some(&b"\xe9\nx\\u2603"[..]));
    assert_eq!(string.text().unwrap(), "é\nx\\u2603");

    let mut compound = data("TEXT");
    compound.set_text("Grüße ☃").unwrap();
    assert_eq!(
        compound.data_type().map(SelectionTarget::name),
        Some("COMPOUND_TEXT")
    );
    assert_eq!(compound.text().unwrap(), "Grüße ☃");
    let latin = hex_toolkit::selection_data::utf8_to_compound_text("Grüße");
    assert_eq!(latin, b"Gr\xfc\xdfe");
    assert_eq!(compound_text_to_utf8(&latin).unwrap(), "Grüße");
    assert!(
        compound_text_to_utf8(b"\x1b").is_err(),
        "a truncated escape publishes nothing"
    );

    let mut plain = data("text/plain;charset=utf-8");
    plain.set_text("a\nb\r\nc\0hidden").unwrap();
    assert_eq!(plain.data(), Some(&b"a\r\nb\r\nc"[..]));
    assert_eq!(plain.text().unwrap(), "a\nb\nc");
    let mut ascii = data("text/plain");
    ascii.set_text("ü\n").unwrap();
    assert_eq!(ascii.data(), Some(&b"\\u00fc\r\n"[..]));
    plain.set(
        target("text/plain;charset=utf-8"),
        SelectionFormat::Bits8,
        b"x\ry\r\nz",
    );
    assert_eq!(plain.text().unwrap(), "x\ny\nz");

    let mut image = data("image/png");
    image.set(target("image/png"), SelectionFormat::Bits8, b"kept");
    assert_eq!(
        image.set_text("x"),
        Err(SelectionDataError::UnsupportedConversion)
    );
    assert_eq!(image.data(), Some(&b"kept"[..]));
    assert_eq!(
        selection_text(&target("image/png"), SelectionFormat::Bits8, b"x"),
        Err(SelectionDataError::UnsupportedConversion)
    );
    assert_eq!(
        selection_text(&target("UTF8_STRING"), SelectionFormat::Bits8, b""),
        Err(SelectionDataError::Unavailable)
    );
}

#[test]
fn uri_lists_use_crlf_records_and_extract_noncomment_lines() {
    let mut uris = data("text/uri-list");
    uris.set_uris(&["file:///tmp/a", "http://example.invalid/b\0ignored"])
        .unwrap();
    assert_eq!(
        uris.data(),
        Some(&b"file:///tmp/a\r\nhttp://example.invalid/b\r\n"[..])
    );
    assert_eq!(
        uris.uris().unwrap(),
        vec![
            "file:///tmp/a".to_owned(),
            "http://example.invalid/b".to_owned()
        ]
    );
    assert_eq!(
        uris.set_uris(&["file:///ü"]),
        Err(SelectionDataError::UnrepresentableText)
    );
    assert_eq!(
        uris.uris().unwrap().len(),
        2,
        "a refused write keeps the old list"
    );
    assert_eq!(
        data("STRING").set_uris(&["file:///a"]),
        Err(SelectionDataError::UnsupportedConversion)
    );
    let list = target("text/uri-list");
    let parsed = selection_uris(
        &list,
        SelectionFormat::Bits8,
        b"# comment\r\n  file:///b  \r\nx\r\n\r\nfile:///c",
    )
    .unwrap();
    assert_eq!(parsed, vec!["file:///b".to_owned(), "file:///c".to_owned()]);
    assert_eq!(
        selection_uris(&list, SelectionFormat::Bits32, b""),
        Err(SelectionDataError::Unavailable)
    );
    assert_eq!(
        selection_uris(&list, SelectionFormat::Bits8, b"\xff\0file:///d"),
        Ok(vec!["file:///d".to_owned()])
    );
    assert_eq!(
        selection_uris(&target("STRING"), SelectionFormat::Bits8, b"file:///a"),
        Err(SelectionDataError::UnsupportedConversion)
    );
}

#[test]
fn atom_targets_keep_explicit_byte_order_and_bounded_membership() {
    let mut targets = data("TARGETS");
    targets.set_targets(&[1, 0x0102_0304], SelectionByteOrder::Big);
    assert_eq!(targets.data(), Some(&[0, 0, 0, 1, 1, 2, 3, 4][..]));
    assert_eq!(targets.format(), Some(SelectionFormat::Bits32));
    assert_eq!(
        targets.targets(SelectionByteOrder::Big).unwrap(),
        vec![1, 0x0102_0304]
    );
    assert_eq!(
        targets.targets(SelectionByteOrder::Little).unwrap(),
        vec![0x0100_0000, 0x0403_0201]
    );
    assert!(
        targets
            .targets_include(SelectionByteOrder::Big, &[7, 0x0102_0304])
            .unwrap()
    );
    assert!(
        !targets
            .targets_include(SelectionByteOrder::Big, &[])
            .unwrap()
    );
    let atom = target("ATOM");
    let words = [5u8, 0, 0, 0, 6, 0, 0, 0];
    assert_eq!(
        selection_targets(
            &atom,
            SelectionFormat::Bits32,
            &words,
            SelectionByteOrder::Little
        )
        .unwrap(),
        vec![5, 6]
    );
    assert!(
        selection_targets_include(
            &atom,
            SelectionFormat::Bits32,
            &words,
            SelectionByteOrder::Little,
            &[6]
        )
        .unwrap()
    );
    assert_eq!(
        selection_targets_include(
            &atom,
            SelectionFormat::Bits32,
            &words[..7],
            SelectionByteOrder::Little,
            &[5]
        ),
        Err(SelectionDataError::MisalignedData),
        "validation precedes an early match"
    );
    assert_eq!(
        selection_targets(
            &atom,
            SelectionFormat::Bits16,
            &words,
            SelectionByteOrder::Little
        ),
        Err(SelectionDataError::UnsupportedConversion)
    );
    assert_eq!(
        selection_targets(
            &target("INTEGER"),
            SelectionFormat::Bits32,
            &words,
            SelectionByteOrder::Little
        ),
        Err(SelectionDataError::UnsupportedConversion)
    );
    targets.set_targets(&[], SelectionByteOrder::Little);
    assert_eq!(
        targets.targets(SelectionByteOrder::Little).unwrap(),
        Vec::<u32>::new()
    );
}

#[test]
fn target_tables_keep_order_duplicates_flags_and_first_match_semantics() {
    assert_eq!(
        SelectionTargetFlags::new(1 << 4),
        Err(SelectionDataError::InvalidFlags)
    );
    assert_eq!(
        SelectionTargetFlags::new(SelectionTargetFlags::SAME_APP | SelectionTargetFlags::OTHER_APP),
        Err(SelectionDataError::InvalidFlags)
    );
    let same_app = SelectionTargetFlags::new(SelectionTargetFlags::SAME_APP).unwrap();
    assert!(same_app.permits(true, false) && !same_app.permits(false, false));
    let raw = SelectionTargetFlags::from_bits_retain(0xf0);
    assert_eq!(raw.bits(), 0xf0);

    let mut list = SelectionTargetList::new();
    list.add(entry("text/plain", 0, 1));
    list.add(entry("text/plain", SelectionTargetFlags::SAME_APP, 2));
    list.add_table(&[entry("first", 0, 3), entry("second", 0, 4)]);
    list.append_table(&[entry("last", SelectionTargetFlags::OTHER_WIDGET, 5)]);
    assert_eq!(
        names(&list),
        vec!["first", "second", "text/plain", "text/plain", "last"]
    );
    assert_eq!(list.find("text/plain"), Some(1));
    assert_eq!(list.find("absent"), None);
    let table = list.to_table();
    assert_eq!(SelectionTargetList::from_table(&table), list);
    let removed = list.remove("text/plain").unwrap();
    assert_eq!(removed.info, 1);
    assert_eq!(list.find("text/plain"), Some(2));
    assert_eq!(table.len(), 5, "exported tables are independent");
    assert!(list.remove("absent").is_none());
    let preferred = [target("text/plain"), target("last")];
    assert_eq!(
        list.negotiate(&preferred, true, false)
            .map(|entry| entry.info),
        Some(2)
    );
    assert_eq!(
        list.negotiate(&preferred, false, false)
            .map(|entry| entry.info),
        Some(5)
    );
    assert_eq!(list.negotiate(&preferred, false, true), None);

    let entry_raw = TargetEntry::new(Some("raw"), 0xdead_0001, 9).unwrap();
    assert_eq!(
        (entry_raw.target(), entry_raw.flags(), entry_raw.info()),
        (Some(&b"raw"[..]), 0xdead_0001, 9)
    );
    assert_eq!(entry_raw.copy(), entry_raw);
    let advertised = entry_raw.to_advertisement().unwrap();
    assert_eq!(advertised.flags.bits(), 0xdead_0001);
    assert_eq!(advertised.copy(), advertised);
    assert_eq!(
        TargetEntry::from_bytes(Some(b"a\0"), 0, 0),
        Err(SelectionDataError::EmbeddedNul)
    );
    let empty = TargetEntry::new(None, 0, 0).unwrap();
    assert_eq!(empty.target(), None);
    assert_eq!(
        empty.to_advertisement(),
        Err(SelectionDataError::InvalidTarget)
    );
    assert_eq!(
        TargetEntry::from_bytes(Some(b""), 0, 0)
            .unwrap()
            .to_advertisement(),
        Err(SelectionDataError::InvalidTarget)
    );
    assert_eq!(
        TargetEntry::from_bytes(Some(&[0xff]), 0, 0)
            .unwrap()
            .to_advertisement(),
        Err(SelectionDataError::InvalidUtf8)
    );
    let imported = SelectionTargetList::from_raw_table(&[
        entry_raw.clone(),
        TargetEntry::new(Some("raw"), 0, 10).unwrap(),
    ])
    .unwrap();
    assert_eq!(names(&imported), vec!["raw", "raw"]);
    assert_eq!(imported.entries()[0].flags.bits(), 0xdead_0001);
    assert_eq!(
        SelectionTargetList::from_raw_table(&[empty]),
        Err(SelectionDataError::InvalidTarget)
    );
}

#[test]
fn standard_target_groups_advertise_text_uri_image_png_and_rich_formats() {
    let mut text = SelectionTargetList::new();
    text.add_text_targets_explicit(7, Some(&target(LOCALE)))
        .unwrap();
    assert_eq!(names(&text), TEXT_GROUP.to_vec());
    assert!(
        text.entries()
            .iter()
            .all(|entry| entry.info == 7 && entry.flags.bits() == 0)
    );
    assert!(text.includes_text());
    assert!(text.advertises_text(Some(&target(LOCALE))).unwrap());
    assert_eq!(
        text.add_text_targets_explicit(1, Some(&target("text/plain;charset="))),
        Err(SelectionDataError::InvalidTarget)
    );
    assert_eq!(
        text.entries().len(),
        TEXT_GROUP.len(),
        "a refused group adds nothing"
    );
    assert_eq!(
        text.advertises_text(Some(&target("STRING"))),
        Err(SelectionDataError::InvalidTarget)
    );
    let mut no_locale = SelectionTargetList::new();
    no_locale.add_text_targets_explicit(1, None).unwrap();
    assert_eq!(no_locale.entries().len(), TEXT_GROUP.len() - 1);

    let mut uris = SelectionTargetList::new();
    uris.add_uri_targets(3, false);
    assert_eq!(names(&uris), vec![PORTAL_GROUP[0]]);
    uris.add_uri_targets(4, true);
    assert_eq!(names(&uris)[1..], PORTAL_GROUP);
    assert!(uris.includes_uri() && uris.advertises_uri());
    assert!(!uris.includes_text());
    let portal_only = [target(PORTAL_GROUP[2])];
    assert!(targets_include_uri(&portal_only));
    assert!(!targets_include_uri(&[target("STRING")]));

    let formats = [target("application/x-rich"), target("application/x-rich")];
    let mut rich = SelectionTargetList::new();
    rich.add_rich_text_targets(5, &formats);
    assert_eq!(names(&rich), vec!["application/x-rich"; 2]);
    assert!(rich.advertises_rich_text(&formats[..1]));
    assert!(!rich.advertises_rich_text(&[target("text/html")]));

    let mut png = SelectionTargetList::new();
    assert!(!png.includes_png());
    png.add_png_target(11);
    assert_eq!(
        (names(&png), png.find("image/png")),
        (vec!["image/png"], Some(11))
    );
    assert!(targets_include_image(&[target("image/png")], true));
    assert!(!targets_include_image(&[target("text/plain")], false));
    let mut images = SelectionTargetList::new();
    images.add_image_targets(2, true);
    assert_eq!(names(&images)[0], "image/png", "PNG is advertised first");
    assert!(targets_include_text(&[target("text/plain")], None).unwrap());
    assert!(!targets_include_text(&[target(LOCALE)], None).unwrap());
    assert!(targets_include_text(&[target(LOCALE)], Some(&target(LOCALE))).unwrap());
}

#[test]
fn png_selection_payloads_adopt_exact_image_targets_and_decode_their_layouts() {
    let pixels = [
        RgbaPixel::new(1, 2, 3, 4),
        RgbaPixel::new(250, 251, 252, 255),
    ];
    let dimensions = PixelDimensions::new(2, 1).unwrap();
    let mut image = data("image/png");
    image
        .set_image_rgba(dimensions, &pixels, RgbProfile::Srgb)
        .unwrap();
    assert_eq!(
        image.data_type().map(SelectionTarget::name),
        Some("image/png")
    );
    assert_eq!(image.format(), Some(SelectionFormat::Bits8));
    let decoded = image.get_image_rgba(None).unwrap();
    assert_eq!(decoded.pixels(), &pixels);
    let previous = image.data().unwrap().to_vec();
    assert!(matches!(
        image.set_image_rgba(dimensions, &pixels[..1], RgbProfile::Srgb),
        Err(SelectionImageError::Encode(
            PngEncodeError::PixelCountMismatch
        ))
    ));
    assert_eq!(
        image.data().unwrap(),
        previous.as_slice(),
        "refusal keeps the payload"
    );
    let encoded = hex_toolkit::png::encode_png_rgba(
        dimensions,
        &pixels,
        RgbProfile::Srgb,
        Default::default(),
    )
    .unwrap();
    let mut wrong = data("image/jpeg");
    assert_eq!(
        wrong.set_png(&encoded),
        Err(SelectionDataError::UnsupportedConversion)
    );
    assert!(matches!(
        wrong.set_image_rgba(dimensions, &pixels, RgbProfile::Srgb),
        Err(SelectionImageError::Data(
            SelectionDataError::UnsupportedConversion
        ))
    ));
    assert_eq!(wrong.data(), None);

    let mut palette = data("image/png");
    palette.set(target("image/png"), SelectionFormat::Bits8, PALETTE_ALPHA);
    let indexed = palette.get_image_rgba(None).unwrap();
    assert_eq!(indexed.palette().map(<[RgbaPixel]>::len), Some(3));
    assert_eq!(indexed.pixels()[0], RgbaPixel::new(255, 0, 0, 128));
    let mut untagged = data("TARGETS");
    untagged.set(target("image/png"), SelectionFormat::Bits8, GRAY_UNTAGGED);
    assert!(matches!(
        untagged.get_image_rgba(None),
        Err(SelectionImageError::Decode(_))
    ));
    assert_eq!(
        untagged
            .get_image_rgba(Some(RgbProfile::Srgb))
            .unwrap()
            .profile(),
        RgbProfile::Srgb,
        "the returned type qualifies decoding even for another target"
    );
    let mut mistyped = data("image/png");
    mistyped.set(target("STRING"), SelectionFormat::Bits8, PALETTE_ALPHA);
    assert!(matches!(
        mistyped.get_image_rgba(None),
        Err(SelectionImageError::Data(
            SelectionDataError::UnsupportedConversion
        ))
    ));
    mistyped.set(target("image/png"), SelectionFormat::Bits16, PALETTE_ALPHA);
    assert!(matches!(
        mistyped.get_image_rgba(None),
        Err(SelectionImageError::Data(
            SelectionDataError::UnsupportedConversion
        ))
    ));
    assert!(matches!(
        data("image/png").get_image_rgba(None),
        Err(SelectionImageError::Data(SelectionDataError::Unavailable))
    ));
}

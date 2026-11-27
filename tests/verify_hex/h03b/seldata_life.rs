//! Module: hex_toolkit.tests.verify_hex.h03b.seldata_life
//! Purpose: Prove selection payload, target table and advertisement lifecycles: replacement,
//! refusal, copy, clear, reuse and shared-table reference counting.
//! Created: 2026-11-25
//! Architecture: Pure SelectionData, SelectionTargetList, SharedTargetList and TargetEntry
//! values; no display is opened. Each scenario drives one value through every state the API
//! allows and checks that earlier copies and refusals never change other owners.

use crate::hex_h03_png::{GRAY_ALPHA_SPLIT, GRAY_TRANSPARENT, PALETTE_ALPHA, RGB_TRANSPARENT};
use hex_toolkit::color::RgbProfile;
use hex_toolkit::geometry::PixelDimensions;
use hex_toolkit::png::encode_png_rgba;
use hex_toolkit::selection_data::{
    SelectionByteOrder, SelectionData, SelectionDataError, SelectionFormat, SelectionImageError,
    SelectionTarget, SelectionTargetEntry, SelectionTargetFlags, SelectionTargetList,
    SelectionTextLocale, SharedTargetList, TargetEntry, selection_targets_include,
};
use hex_toolkit::surface::RgbaPixel;

const LATIN1_LOCALE: &str = "text/plain;charset=ISO-8859-1";
const TEXT_PREFIX: [&str; 5] = [
    "UTF8_STRING",
    "COMPOUND_TEXT",
    "TEXT",
    "STRING",
    "text/plain;charset=utf-8",
];
const URI_GROUP: [&str; 3] = [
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

fn entry(name: &str, flags: u8, info: u32) -> SelectionTargetEntry {
    SelectionTargetEntry::new(name, SelectionTargetFlags::new(flags).unwrap(), info).unwrap()
}

fn names(entries: &[SelectionTargetEntry]) -> Vec<String> {
    entries
        .iter()
        .map(|entry| entry.target.name().to_owned())
        .collect()
}

fn text_group(locale: Option<&str>) -> Vec<String> {
    let mut group: Vec<String> = TEXT_PREFIX.iter().map(|name| (*name).to_owned()).collect();
    group.extend(locale.map(str::to_owned));
    group.push("text/plain".to_owned());
    group
}

#[test]
fn payload_replacement_copies_and_clear_keep_every_owner_independent() {
    let mut selection = data("TARGETS");
    let unanswered = selection.copy();
    assert_eq!(
        (unanswered.get_length(), unanswered.data_type()),
        (-1, None)
    );
    selection.set(target("STRING"), SelectionFormat::Bits8, b"one");
    let bytes8 = selection.copy();
    selection.set(target("INTEGER"), SelectionFormat::Bits16, &[1, 0, 2, 0]);
    let words16 = selection.copy();
    selection.set_targets(&[0x0102_0304, 7], SelectionByteOrder::Big);
    let atoms = selection.copy();
    selection
        .set_failed(target("INCR"), SelectionFormat::Bits32, -1)
        .unwrap();
    let failed = selection.copy();
    selection.clear();

    assert_eq!(
        (bytes8.format(), bytes8.data(), bytes8.terminated_data()),
        (
            Some(SelectionFormat::Bits8),
            Some(&b"one"[..]),
            Some(&b"one\0"[..])
        )
    );
    assert_eq!(
        (words16.format(), words16.data(), words16.get_length()),
        (Some(SelectionFormat::Bits16), Some(&[1, 0, 2, 0][..]), 4)
    );
    assert_eq!(
        atoms.data(),
        Some(&[1, 2, 3, 4, 0, 0, 0, 7][..]),
        "big-endian words keep their explicit order"
    );
    assert_eq!(
        atoms.targets(SelectionByteOrder::Big),
        Ok(vec![0x0102_0304, 7])
    );
    assert_eq!(
        atoms.targets(SelectionByteOrder::Little),
        Ok(vec![0x0403_0201, 0x0700_0000])
    );
    assert_eq!(
        (failed.data(), failed.get_length(), failed.terminated_data()),
        (None, -1, None)
    );
    assert_eq!(
        failed.data_type().map(SelectionTarget::name),
        Some("INCR"),
        "a failed answer keeps its returned type"
    );
    assert_eq!(
        (failed.selection().name(), failed.target().name()),
        ("CLIPBOARD", "TARGETS"),
        "copies keep the request names"
    );

    assert_eq!((selection.data_type(), selection.get_length()), (None, -1));
    assert_eq!(selection.text(), Err(SelectionDataError::Unavailable));
    assert_eq!(
        selection.targets(SelectionByteOrder::Little),
        Err(SelectionDataError::Unavailable)
    );
    assert_eq!(
        failed.targets(SelectionByteOrder::Little),
        Err(SelectionDataError::Unavailable),
        "a failed payload has no bytes to convert"
    );
    selection.set(target("ATOM"), SelectionFormat::Bits32, &[9, 0, 0, 0]);
    assert_eq!(
        selection.targets(SelectionByteOrder::Little),
        Ok(vec![9]),
        "a cleared value accepts a new payload"
    );
    assert_eq!(
        bytes8.data(),
        Some(&b"one"[..]),
        "copies outlive replacement"
    );
    drop(selection);
    assert_eq!(
        words16.data(),
        Some(&[1, 0, 2, 0][..]),
        "copies outlive the source"
    );
}

#[test]
fn copies_of_boundary_payloads_keep_empty_partial_and_negative_lengths() {
    let mut empty = data("UTF8_STRING");
    empty.set(target("UTF8_STRING"), SelectionFormat::Bits8, b"");
    let copy = empty.copy();
    assert_eq!(
        (copy.data(), copy.length(), copy.terminated_data()),
        (Some(&[][..]), Some(0), Some(&[0][..]))
    );
    assert_eq!(
        copy.text(),
        Err(SelectionDataError::Unavailable),
        "an empty property list has no first string"
    );

    let mut partial = data("TARGETS");
    partial.set(target("ATOM"), SelectionFormat::Bits32, &[1, 0, 0, 0, 2, 0]);
    let copy = partial.copy();
    assert_eq!(copy.data(), Some(&[1, 0, 0, 0, 2, 0][..]));
    assert_eq!(
        copy.targets(SelectionByteOrder::Little),
        Err(SelectionDataError::MisalignedData)
    );

    let mut negative = data("STRING");
    for length in [0, 5] {
        assert_eq!(
            negative.set_failed(target("STRING"), SelectionFormat::Bits8, length),
            Err(SelectionDataError::UnsupportedConversion)
        );
    }
    assert_eq!(
        negative.get_length(),
        -1,
        "refused lengths leave no payload"
    );
    negative
        .set_failed(target("STRING"), SelectionFormat::Bits16, i32::MIN)
        .unwrap();
    let copy = negative.copy();
    assert_eq!(
        (copy.get_length(), copy.format(), copy.data()),
        (i32::MIN, Some(SelectionFormat::Bits16), None)
    );
    let mut binary = data("application/octet-stream");
    let all_bytes: Vec<u8> = (0..=u8::MAX).collect();
    binary.set(
        target("application/octet-stream"),
        SelectionFormat::Bits8,
        &all_bytes,
    );
    let copy = binary.copy();
    binary.clear();
    assert_eq!(
        copy.data(),
        Some(all_bytes.as_slice()),
        "every byte value survives"
    );
}

#[test]
fn text_and_plain_payloads_replace_atomically_and_reencode_after_refusals() {
    let mut utf8 = data("UTF8_STRING");
    utf8.set_text("first\0hidden").unwrap();
    assert_eq!(utf8.data(), Some(&b"first\0hidden"[..]));
    assert_eq!(utf8.text().as_deref(), Ok("first"));
    let kept = utf8.copy();
    utf8.set_text("second").unwrap();
    assert_eq!(utf8.text().as_deref(), Ok("second"));
    assert_eq!(
        kept.text().as_deref(),
        Ok("first"),
        "copy keeps the old text"
    );

    let mut plain = data("text/plain;charset=utf-8");
    plain.set_text("a\r\rb\nc").unwrap();
    assert_eq!(
        plain.data(),
        Some(&b"a\r\n\rb\r\nc"[..]),
        "GTK consumes the byte after a CR, so a second CR stays bare"
    );
    assert_eq!(plain.text().as_deref(), Ok("a\n\nb\nc"));
    plain.set_text("x\r").unwrap();
    assert_eq!(plain.data(), Some(&b"x\r\n"[..]));
    let before = plain.data().unwrap().to_vec();

    let mut unsupported = data("application/x-other");
    assert_eq!(
        unsupported.set_text("ignored"),
        Err(SelectionDataError::UnsupportedConversion)
    );
    assert_eq!(unsupported.get_length(), -1);
    unsupported.set(target("STRING"), SelectionFormat::Bits8, b"raw");
    assert_eq!(
        unsupported.set_text("again"),
        Err(SelectionDataError::UnsupportedConversion)
    );
    assert_eq!(
        unsupported.data(),
        Some(&b"raw"[..]),
        "a refused conversion keeps the previous payload"
    );
    assert_eq!(
        unsupported.text().as_deref(),
        Ok("raw"),
        "the returned type decodes"
    );

    let mut string = data("STRING");
    string.set_text("caf\u{e9}").unwrap();
    assert_eq!(string.data(), Some(&b"caf\xe9"[..]));
    assert_eq!(string.text().as_deref(), Ok("caf\u{e9}"));
    string.set(
        target("UTF8_STRING"),
        SelectionFormat::Bits8,
        &[0xff, 0, b'o', b'k'],
    );
    assert_eq!(
        string.text().as_deref(),
        Ok("ok"),
        "a malformed first segment is skipped as GDK does"
    );
    string.set(target("UTF8_STRING"), SelectionFormat::Bits8, &[0xff]);
    assert_eq!(string.text(), Err(SelectionDataError::InvalidUtf8));
    string.clear();
    assert_eq!(string.text(), Err(SelectionDataError::Unavailable));
    string.set_text("back").unwrap();
    assert_eq!(string.text().as_deref(), Ok("back"));
    assert_eq!(plain.data(), Some(before.as_slice()));
}

#[test]
fn uri_lists_survive_copies_refusals_and_reencode_after_clear() {
    let mut uris = data("text/uri-list");
    uris.set_uris(&["file:///a", "x", "http://b/c\0tail"])
        .unwrap();
    assert_eq!(uris.data(), Some(&b"file:///a\r\nx\r\nhttp://b/c\r\n"[..]));
    assert_eq!(
        uris.uris(),
        Ok(vec!["file:///a".to_owned(), "http://b/c".to_owned()]),
        "one-byte lines are dropped like GLib's extractor"
    );
    let copy = uris.copy();
    assert_eq!(
        uris.set_uris(&["file:///\u{e9}"]),
        Err(SelectionDataError::UnrepresentableText)
    );
    assert_eq!(
        uris.data(),
        copy.data(),
        "a refused list keeps the old payload"
    );
    uris.set(
        target("text/uri-list"),
        SelectionFormat::Bits8,
        b"# comment\r\n  file:///spaced  \r\n",
    );
    assert_eq!(uris.uris(), Ok(vec!["file:///spaced".to_owned()]));
    uris.set(target("text/uri-list"), SelectionFormat::Bits8, b"");
    assert_eq!(uris.uris(), Err(SelectionDataError::Unavailable));
    uris.set_uris(&[]).unwrap();
    assert_eq!(
        uris.data(),
        Some(&[][..]),
        "an empty list encodes no records"
    );
    uris.clear();
    assert_eq!(uris.uris(), Err(SelectionDataError::Unavailable));
    uris.set_uris(&["file:///again"]).unwrap();
    assert_eq!(uris.uris(), Ok(vec!["file:///again".to_owned()]));
    assert_eq!(
        copy.uris(),
        Ok(vec!["file:///a".to_owned(), "http://b/c".to_owned()])
    );
    let mut wrong = data("STRING");
    assert_eq!(
        wrong.set_uris(&["file:///a"]),
        Err(SelectionDataError::UnsupportedConversion)
    );
    assert_eq!(wrong.get_length(), -1);
}

#[test]
fn raw_atom_membership_revalidates_after_every_payload_replacement() {
    let supported = [3, 5];
    let mut atoms = data("TARGETS");
    assert_eq!(
        atoms.targets_include(SelectionByteOrder::Little, &supported),
        Err(SelectionDataError::Unavailable)
    );
    atoms.set_targets(&[1, 5, 5, 0], SelectionByteOrder::Little);
    assert_eq!(
        atoms.targets_include(SelectionByteOrder::Little, &supported),
        Ok(true)
    );
    assert_eq!(
        atoms.targets_include(SelectionByteOrder::Big, &supported),
        Ok(false),
        "the byte order is explicit, not guessed"
    );
    assert_eq!(
        atoms.targets_include(SelectionByteOrder::Little, &[]),
        Ok(false)
    );
    assert_eq!(
        atoms.targets_include(SelectionByteOrder::Little, &[0]),
        Ok(true),
        "a zero word is an ordinary member"
    );
    let snapshot = atoms.copy();
    atoms.set(target("ATOM"), SelectionFormat::Bits32, &[5, 0, 0]);
    assert_eq!(
        atoms.targets_include(SelectionByteOrder::Little, &supported),
        Err(SelectionDataError::MisalignedData),
        "a partial unit is refused before any early match"
    );
    atoms.set(target("ATOM"), SelectionFormat::Bits16, &[5, 0, 0, 0]);
    assert_eq!(
        atoms.targets_include(SelectionByteOrder::Little, &supported),
        Err(SelectionDataError::UnsupportedConversion)
    );
    atoms.set(target("INTEGER"), SelectionFormat::Bits32, &[5, 0, 0, 0]);
    assert_eq!(
        atoms.targets_include(SelectionByteOrder::Little, &supported),
        Err(SelectionDataError::UnsupportedConversion)
    );
    atoms.set_targets(&[], SelectionByteOrder::Little);
    assert_eq!(
        atoms.targets_include(SelectionByteOrder::Little, &supported),
        Ok(false)
    );
    atoms.clear();
    assert_eq!(
        atoms.targets_include(SelectionByteOrder::Little, &supported),
        Err(SelectionDataError::Unavailable)
    );
    assert_eq!(
        snapshot.targets_include(SelectionByteOrder::Little, &supported),
        Ok(true)
    );
    let raw = snapshot.data().unwrap();
    assert_eq!(
        selection_targets_include(
            &target("ATOM"),
            SelectionFormat::Bits32,
            raw,
            SelectionByteOrder::Little,
            &[1]
        ),
        Ok(true),
        "the borrowed form agrees with the owned payload"
    );
}

#[test]
fn shared_target_lists_mutate_through_refs_and_survive_unref() {
    let shared = SharedTargetList::new(&[entry("a", 0, 1), entry("b", 0, 2)]);
    let second = shared.r#ref();
    second.add(entry("c", SelectionTargetFlags::SAME_APP, 3));
    assert_eq!(names(&shared.to_table()), ["a", "b", "c"]);
    let exported = shared.to_table();
    shared.add_table(&[entry("first", 0, 4)]);
    assert_eq!(names(&second.to_table()), ["first", "a", "b", "c"]);
    assert_eq!(names(&exported), ["a", "b", "c"], "exports are snapshots");
    shared.unref();
    assert_eq!(
        second.find("c"),
        Some(3),
        "the remaining ref keeps the table"
    );
    assert_eq!(second.remove("a").map(|entry| entry.info), Some(1));
    assert_eq!(second.remove("a"), None);
    second.add_uri_targets(9, false);
    second.add_text_targets_explicit(8, None).unwrap();
    assert_eq!(
        second.add_text_targets_explicit(8, Some(&target("STRING"))),
        Err(SelectionDataError::InvalidTarget)
    );
    let mut expected = vec![
        "first".to_owned(),
        "b".to_owned(),
        "c".to_owned(),
        "text/uri-list".to_owned(),
    ];
    expected.extend(text_group(None));
    assert_eq!(names(&second.to_table()), expected);
    let rebuilt = SelectionTargetList::from_table(&second.to_table());
    second.unref();
    assert_eq!(
        names(rebuilt.entries()),
        expected,
        "a copied table outlives every ref"
    );
    assert_eq!(rebuilt.find("c"), Some(3));
    assert_eq!(SelectionTargetList::from_table(&[]).to_table(), Vec::new());
}

#[test]
fn negotiation_follows_live_table_changes_and_relationship_flags() {
    let mut list = SelectionTargetList::new();
    let preferred = [target("image/png"), target("text/plain")];
    assert_eq!(list.negotiate(&preferred, true, true), None);
    list.add(entry("text/plain", SelectionTargetFlags::OTHER_APP, 1));
    list.add(entry("image/png", SelectionTargetFlags::SAME_WIDGET, 2));
    list.add(entry("text/plain", 0, 3));
    let pick = |list: &SelectionTargetList, app, widget| {
        list.negotiate(&preferred, app, widget)
            .map(|entry| entry.info)
    };
    assert_eq!(pick(&list, true, true), Some(2));
    assert_eq!(pick(&list, false, false), Some(1));
    assert_eq!(pick(&list, true, false), Some(3));
    assert_eq!(list.negotiate(&[], true, true), None);
    let removed = list.remove("image/png").unwrap();
    assert_eq!(pick(&list, true, true), Some(3));
    list.add_table(&[removed.copy()]);
    assert_eq!(
        pick(&list, true, true),
        Some(2),
        "re-added entries negotiate again"
    );
    let frozen = list.clone();
    list.remove("text/plain");
    list.remove("text/plain");
    assert_eq!(pick(&list, false, false), None);
    assert_eq!(
        pick(&frozen, false, false),
        Some(1),
        "a clone keeps its own table"
    );
    let raw = SelectionTargetFlags::from_bits_retain(0xffff_0000);
    let mut retained = SelectionTargetList::new();
    retained.add(SelectionTargetEntry::new("image/png", raw, 7).unwrap());
    assert_eq!(
        retained
            .negotiate(&preferred, false, false)
            .map(|entry| entry.info),
        Some(7),
        "unknown retained bits do not constrain negotiation"
    );
}

#[test]
fn standard_groups_append_repeatedly_and_refusals_leave_tables_unchanged() {
    let locale = SelectionTextLocale::new("ISO-8859-1", false).unwrap();
    let mut list = SelectionTargetList::with_text_locale(locale.clone());
    list.add_text_targets(1, None).unwrap();
    assert_eq!(names(list.entries()), text_group(Some(LATIN1_LOCALE)));
    locale.set_charset("KOI8-R", false).unwrap();
    list.add_text_targets(2, None).unwrap();
    let mut expected = text_group(Some(LATIN1_LOCALE));
    expected.extend(text_group(Some(LATIN1_LOCALE)));
    assert_eq!(
        names(list.entries()),
        expected,
        "the first use freezes the locale target as GTK's atom cache does"
    );
    locale.set_charset("UTF-8", true).unwrap();
    list.add_text_targets(3, None).unwrap();
    expected.extend(text_group(None));
    assert_eq!(names(list.entries()), expected);
    assert!(list.entries()[..7].iter().all(|entry| entry.info == 1));
    assert!(list.entries()[14..].iter().all(|entry| entry.info == 3));
    assert_eq!(
        list.text_locale().initialized_target(),
        Ok(target(LATIN1_LOCALE))
    );
    assert_eq!(
        locale.set_charset("", false),
        Err(SelectionDataError::InvalidTarget)
    );
    assert_eq!(
        list.add_text_targets(4, Some(&target("text/plain;charset="))),
        Err(SelectionDataError::InvalidTarget)
    );
    assert_eq!(
        names(list.entries()),
        expected,
        "a refused group adds nothing"
    );

    let mut uris = SelectionTargetList::new();
    assert!(!uris.includes_uri() && !uris.advertises_uri());
    uris.add_uri_targets(5, true);
    uris.add_uri_targets(6, false);
    assert_eq!(
        names(uris.entries()),
        [URI_GROUP[0], URI_GROUP[1], URI_GROUP[2], URI_GROUP[0]]
    );
    assert_eq!(uris.find("text/uri-list"), Some(5), "first match wins");
    uris.remove("text/uri-list");
    uris.remove("text/uri-list");
    assert!(
        !uris.includes_uri(),
        "conversion support needs the URI list itself"
    );
    assert!(uris.advertises_uri(), "portal names still advertise URIs");

    let mut rich = SelectionTargetList::new();
    rich.add_rich_text_targets(7, &[]);
    assert!(rich.entries().is_empty(), "an empty registry adds nothing");
    let formats = [target("application/x-a"), target("application/x-a")];
    rich.add_rich_text_targets(7, &formats);
    rich.add_rich_text_targets(8, &formats[..1]);
    assert_eq!(names(rich.entries()), ["application/x-a"; 3]);
    assert!(!rich.advertises_rich_text(&[]));
    assert!(rich.advertises_rich_text(&formats[1..]));
    rich.append_table(&[]);
    rich.add_table(&[]);
    assert_eq!(rich.entries().len(), 3, "empty tables change nothing");
    let snapshot = rich.to_table();
    rich.append_table(&snapshot);
    assert_eq!(rich.entries().len(), 6, "a list can append its own export");
    assert_eq!(names(&snapshot), ["application/x-a"; 3]);
}

#[test]
fn raw_target_entries_copy_independently_and_convert_after_the_source_drops() {
    let raw = TargetEntry::new(Some("image/png"), 0x8000_0005, 11).unwrap();
    let copied = raw.copy();
    let advertised = raw.to_advertisement().unwrap();
    drop(raw);
    assert_eq!(
        (copied.target(), copied.flags(), copied.info()),
        (Some(&b"image/png"[..]), 0x8000_0005, 11)
    );
    assert_eq!(advertised.flags.bits(), 0x8000_0005);
    assert_eq!(copied.to_advertisement().unwrap(), advertised);
    let table = SelectionTargetList::from_raw_table(&[copied.clone(), copied.copy()]).unwrap();
    assert_eq!(table.entries(), &[advertised.clone(), advertised.clone()]);
    let mut list = SelectionTargetList::new();
    list.add(advertised.copy());
    let detached = list.to_table();
    drop(list);
    assert_eq!(detached, vec![advertised]);

    for (name, error) in [
        (Some(&b"a\0"[..]), SelectionDataError::EmbeddedNul),
        (Some(&[0u8][..]), SelectionDataError::EmbeddedNul),
    ] {
        assert_eq!(TargetEntry::from_bytes(name, 0, 0), Err(error));
    }
    let empty = TargetEntry::from_bytes(Some(b""), 1, 2).unwrap();
    assert_eq!(
        empty.copy().to_advertisement(),
        Err(SelectionDataError::InvalidTarget)
    );
    let latin = TargetEntry::from_bytes(Some(&[0xe9]), 0, 0).unwrap();
    assert_eq!(latin.copy(), latin);
    assert_eq!(
        latin.to_advertisement(),
        Err(SelectionDataError::InvalidUtf8)
    );
    assert_eq!(
        SelectionTargetList::from_raw_table(&[copied, latin]),
        Err(SelectionDataError::InvalidUtf8),
        "one bad entry refuses the whole table"
    );
    assert_eq!(
        SelectionTargetEntry::new("", SelectionTargetFlags::default(), 0),
        Err(SelectionDataError::InvalidTarget)
    );
}

#[test]
fn png_payloads_survive_failed_encodes_copies_and_source_drop() {
    let dimensions = PixelDimensions::new(2, 1).unwrap();
    let pixels = vec![RgbaPixel::new(9, 8, 7, 6), RgbaPixel::new(1, 2, 3, 255)];
    let mut image = data("image/png");
    image
        .set_image_rgba(dimensions, &pixels, RgbProfile::Srgb)
        .unwrap();
    drop(pixels);
    let copy = image.copy();
    let first = image.data().unwrap().to_vec();
    assert!(matches!(
        image.set_image_rgba(dimensions, &[], RgbProfile::Srgb),
        Err(SelectionImageError::Encode(_))
    ));
    assert_eq!(
        image.data(),
        Some(first.as_slice()),
        "a failed encode keeps the payload"
    );
    image.set(target("image/png"), SelectionFormat::Bits8, PALETTE_ALPHA);
    assert_eq!(
        image
            .get_image_rgba(None)
            .unwrap()
            .palette()
            .map(<[RgbaPixel]>::len),
        Some(3)
    );
    image.set(
        target("image/png"),
        SelectionFormat::Bits8,
        &PALETTE_ALPHA[..40],
    );
    assert!(matches!(
        image.get_image_rgba(None),
        Err(SelectionImageError::Decode(_))
    ));
    assert_eq!(
        image.data(),
        Some(&PALETTE_ALPHA[..40]),
        "a failed decode changes nothing"
    );
    let decoded = copy.get_image_rgba(None).unwrap();
    assert_eq!(
        decoded.pixels(),
        &[RgbaPixel::new(9, 8, 7, 6), RgbaPixel::new(1, 2, 3, 255)]
    );
    drop(copy);
    assert_eq!(decoded.dimensions(), dimensions, "decoded pixels are owned");

    for (fixture, expected) in [
        (
            GRAY_ALPHA_SPLIT,
            vec![
                RgbaPixel::new(10, 10, 10, 20),
                RgbaPixel::new(30, 30, 30, 40),
            ],
        ),
        (
            RGB_TRANSPARENT,
            vec![RgbaPixel::new(1, 2, 3, 0), RgbaPixel::new(4, 5, 6, 255)],
        ),
        (
            GRAY_TRANSPARENT,
            vec![RgbaPixel::new(7, 7, 7, 0), RgbaPixel::new(8, 8, 8, 255)],
        ),
    ] {
        image.set(target("image/png"), SelectionFormat::Bits8, fixture);
        let decoded = image.get_image_rgba(None).unwrap();
        assert_eq!(decoded.pixels(), expected.as_slice());
        assert_eq!(decoded.palette(), None);
    }
    image.clear();
    assert!(matches!(
        image.get_image_rgba(Some(RgbProfile::Srgb)),
        Err(SelectionImageError::Data(SelectionDataError::Unavailable))
    ));
    let encoded = encode_png_rgba(
        dimensions,
        &[RgbaPixel::TRANSPARENT; 2],
        RgbProfile::Srgb,
        Default::default(),
    )
    .unwrap();
    image.set_png(&encoded).unwrap();
    drop(encoded);
    assert_eq!(
        image.get_image_rgba(None).unwrap().pixels(),
        &[RgbaPixel::TRANSPARENT; 2],
        "the payload owns its PNG bytes"
    );

    let mut advertised = SelectionTargetList::new();
    advertised.add(entry("text/plain", 0, 1));
    advertised.add_png_target(2);
    advertised.add_png_target(3);
    assert_eq!(
        names(advertised.entries()),
        ["text/plain", "image/png", "image/png"]
    );
    assert_eq!(advertised.find("image/png"), Some(2));
    advertised.remove("image/png");
    assert!(
        advertised.includes_png(),
        "the duplicate keeps PNG advertised"
    );
    advertised.remove("image/png");
    assert!(!advertised.includes_png());
    assert_eq!(names(advertised.entries()), ["text/plain"]);
}

#[test]
fn shared_text_locales_freeze_for_every_list_and_classify_consistently() {
    let locale = SelectionTextLocale::new("KOI8-R", false).unwrap();
    let first = SharedTargetList::with_text_locale(&[], locale.clone());
    let mut second = SelectionTargetList::with_text_locale(locale.clone());
    let koi8 = target("text/plain;charset=KOI8-R");
    assert_eq!(
        locale.initialized_target(),
        Ok(koi8.clone()),
        "first use freezes the target"
    );
    locale.set_charset("ISO-8859-2", false).unwrap();
    first.add_text_targets(1, None).unwrap();
    second.add_text_targets(2, None).unwrap();
    assert_eq!(
        names(&first.to_table()),
        text_group(Some("text/plain;charset=KOI8-R"))
    );
    assert_eq!(
        names(second.entries()),
        text_group(Some("text/plain;charset=KOI8-R"))
    );
    assert!(second.advertises_text_for_locale(&locale).unwrap());
    assert!(
        hex_toolkit::selection_data::targets_include_text_for_locale(&[koi8.clone()], &locale)
            .unwrap()
    );
    assert!(
        !hex_toolkit::selection_data::targets_include_text_for_locale(
            &[target("text/plain;charset=ISO-8859-2")],
            &locale
        )
        .unwrap(),
        "a later charset never replaces the frozen target"
    );
    let snapshot = locale.snapshot().unwrap();
    assert_eq!(
        snapshot.charset_target,
        target("text/plain;charset=ISO-8859-2")
    );
    assert_eq!(snapshot.initialized_target, koi8);
    assert_eq!(
        snapshot.advertised_locale_target(),
        Some(&snapshot.initialized_target)
    );
    locale.set_charset("UTF-8", true).unwrap();
    assert_eq!(locale.snapshot().unwrap().advertised_locale_target(), None);
    assert!(
        first.text_locale().snapshot().unwrap().is_utf8,
        "lists share one authority"
    );
    drop(first);
    assert!(
        second.text_locale().snapshot().unwrap().is_utf8,
        "dropping a list keeps it"
    );
    let portable = SelectionTextLocale::portable();
    let mut plain = SelectionTargetList::with_text_locale(portable);
    plain.add_text_targets(3, None).unwrap();
    assert_eq!(
        names(plain.entries()),
        text_group(None),
        "a UTF-8 locale adds no locale target"
    );
    assert_eq!(
        SelectionTextLocale::new("", true).err(),
        Some(SelectionDataError::InvalidTarget)
    );
}

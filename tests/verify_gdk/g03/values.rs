//! Module: hex_toolkit.tests.verify_gdk.g03.values
//! Purpose: Prove atoms and the key value functions (names, case conversion, Unicode) against the
//! values GTK 3.24.52 returns on an X11 display.
//! Created: 2026-11-21
//! Architecture: Expected tables come from V/probes/g03/keyval_probe.c run on a private Xvfb. The
//! functions are pure, so each test also calls them before any display exists and after a fake
//! display was opened and closed, which must not change any answer.

use crate::fakes::{FakeSession, FakeX};
use hex_toolkit::gdk_values::{GdkAtomTable, GdkValueError};
use hex_toolkit::keysym::{
    KEYVAL_VOID_SYMBOL, keyval_case, keyval_from_name, keyval_is_lower, keyval_is_upper,
    keyval_name, keyval_to_unicode, lower_keyval, unicode_to_keyval, upper_keyval,
};

/// One probed key value: name, lower, upper, is_lower, is_upper and gdk_keyval_to_unicode, where
/// 0 means "no character" (None in Rust).
struct KeyvalRow {
    keyval: u32,
    name: Option<&'static str>,
    lower: u32,
    upper: u32,
    is_lower: bool,
    is_upper: bool,
    unicode: u32,
}

const fn row(
    keyval: u32,
    name: Option<&'static str>,
    lower: u32,
    upper: u32,
    flags: (bool, bool),
    unicode: u32,
) -> KeyvalRow {
    KeyvalRow {
        keyval,
        name,
        lower,
        upper,
        is_lower: flags.0,
        is_upper: flags.1,
        unicode,
    }
}

const LOWER: (bool, bool) = (true, false);
const UPPER: (bool, bool) = (false, true);
const CASELESS: (bool, bool) = (true, true);
const NEITHER: (bool, bool) = (false, false);

/// gdk_keyval_name/convert_case/is_lower/is_upper/to_unicode as probed on GTK 3.24.52.
const PROBED: &[KeyvalRow] = &[
    row(0, None, 0, 0, NEITHER, 0),
    row(0x20, Some("space"), 0x20, 0x20, CASELESS, 0x20),
    row(0x41, Some("A"), 0x61, 0x41, UPPER, 0x41),
    row(0x61, Some("a"), 0x61, 0x41, LOWER, 0x61),
    row(0xc0, Some("Agrave"), 0xe0, 0xc0, UPPER, 0xc0),
    row(0xe0, Some("agrave"), 0xe0, 0xc0, LOWER, 0xe0),
    row(0xdf, Some("ssharp"), 0xdf, 0xdf, CASELESS, 0xdf),
    row(0xff, Some("ydiaeresis"), 0xff, 0xff, CASELESS, 0xff),
    row(0x1a1, Some("Aogonek"), 0x1b1, 0x1a1, UPPER, 0x104),
    row(0x1b1, Some("aogonek"), 0x1b1, 0x1a1, LOWER, 0x105),
    row(0x7c1, Some("Greek_ALPHA"), 0x7e1, 0x7c1, UPPER, 0x391),
    row(0x7e1, Some("Greek_alpha"), 0x7e1, 0x7c1, LOWER, 0x3b1),
    row(
        0x7a5,
        Some("Greek_IOTAdiaeresis"),
        0x7b5,
        0x7a5,
        UPPER,
        0x3aa,
    ),
    row(
        0x7b5,
        Some("Greek_iotadieresis"),
        0x7b5,
        0x7a5,
        LOWER,
        0x3ca,
    ),
    row(0x6c1, Some("Cyrillic_a"), 0x6c1, 0x6e1, LOWER, 0x430),
    row(0x6e1, Some("Cyrillic_A"), 0x6c1, 0x6e1, UPPER, 0x410),
    row(0x13bc, Some("OE"), 0x13bc, 0x13bc, CASELESS, 0x152),
    row(0x13bd, Some("oe"), 0x13bd, 0x13bd, CASELESS, 0x153),
    row(0x20ac, Some("EuroSign"), 0x20ac, 0x20ac, CASELESS, 0x20ac),
    row(0xff0d, Some("Return"), 0xff0d, 0xff0d, CASELESS, 0xd),
    row(0xff1b, Some("Escape"), 0xff1b, 0xff1b, CASELESS, 0x1b),
    row(0xff55, Some("Page_Up"), 0xff55, 0xff55, CASELESS, 0),
    row(0xff56, Some("Page_Down"), 0xff56, 0xff56, CASELESS, 0),
    row(0xff9a, Some("KP_Page_Up"), 0xff9a, 0xff9a, CASELESS, 0),
    row(0xffb5, Some("KP_5"), 0xffb5, 0xffb5, CASELESS, 0x35),
    row(0xffe1, Some("Shift_L"), 0xffe1, 0xffe1, CASELESS, 0),
    row(0xfe20, Some("ISO_Left_Tab"), 0xfe20, 0xfe20, CASELESS, 0),
    row(0x8a4, Some("topintegral"), 0x8a4, 0x8a4, CASELESS, 0x2320),
    row(
        0x1008ff13,
        Some("AudioRaiseVolume"),
        0x1008ff13,
        0x1008ff13,
        CASELESS,
        0,
    ),
    row(0xfd01, Some("3270_Duplicate"), 0xfd01, 0xfd01, CASELESS, 0),
    row(0x1000041, Some("U+0041"), 0x61, 0x41, NEITHER, 0x41),
    row(0x1000061, Some("U+0061"), 0x61, 0x41, NEITHER, 0x61),
    row(0x10020ac, Some("U+20AC"), 0x20ac, 0x20ac, NEITHER, 0x20ac),
    row(0x1000391, Some("U+0391"), 0x7e1, 0x7c1, NEITHER, 0x391),
    row(0x10003b1, Some("U+03B1"), 0x7e1, 0x7c1, NEITHER, 0x3b1),
    row(0x10000df, Some("U+00DF"), 0xdf, 0xdf, NEITHER, 0xdf),
    row(0x1001e9e, Some("U+1E9E"), 0xdf, 0x1001e9e, UPPER, 0x1e9e),
    row(0x1000130, Some("U+0130"), 0x69, 0x2a9, NEITHER, 0x130),
    row(0x1000131, Some("U+0131"), 0x2b9, 0x49, NEITHER, 0x131),
    row(
        0x10001c5,
        Some("U+01C5"),
        0x10001c6,
        0x10001c4,
        NEITHER,
        0x1c5,
    ),
    row(0x10000a9, Some("U+00A9"), 0xa9, 0xa9, NEITHER, 0xa9),
    row(0x10000e9, Some("U+00E9"), 0xe9, 0xc9, NEITHER, 0xe9),
    row(
        0x100ffff,
        Some("U+FFFF"),
        0x100ffff,
        0x100ffff,
        CASELESS,
        0xffff,
    ),
];

/// EcuSign's keysym: GTK has no name for it but maps it to U+20A0.
const CURRENCY_ECU: u32 = 0x20a0;

/// Values outside the name table: GTK formats them as hexadecimal, leaves their case alone and
/// (except EcuSign) has no character for them.
const UNNAMED: &[(u32, &str)] = &[
    (0xffffff, "0xffffff"),
    (0xfffffe, "0xfffffe"),
    (0x2000000, "0x2000000"),
    (0x12345678, "0x12345678"),
    (0x1008ff00, "0x1008ff00"),
    (CURRENCY_ECU, "0x20a0"),
];

/// gdk_keyval_from_name as probed: aliases, the XF86 prefix and VoidSymbol for anything else.
const FROM_NAME: &[(&str, u32)] = &[
    ("A", 0x41),
    ("a", 0x61),
    ("space", 0x20),
    ("Return", 0xff0d),
    ("KP_Enter", 0xff8d),
    ("Page_Up", 0xff55),
    ("Prior", 0xff55),
    ("Next", 0xff56),
    ("Page_Down", 0xff56),
    ("KP_Page_Up", 0xff9a),
    ("KP_Prior", 0xff9a),
    ("EuroSign", 0x20ac),
    ("XF86AudioMute", 0x1008ff12),
    ("AudioMute", 0x1008ff12),
    ("XF86Back", 0x1008ff26),
    ("ISO_Left_Tab", 0xfe20),
    ("Greek_ALPHA", 0x7c1),
    ("dead_acute", 0xfe51),
    ("", KEYVAL_VOID_SYMBOL),
    ("U20AC", KEYVAL_VOID_SYMBOL),
    ("U+20AC", KEYVAL_VOID_SYMBOL),
    ("u20ac", KEYVAL_VOID_SYMBOL),
    ("U0041", KEYVAL_VOID_SYMBOL),
    ("0x41", KEYVAL_VOID_SYMBOL),
    ("0x1234", KEYVAL_VOID_SYMBOL),
    ("0xffffff", KEYVAL_VOID_SYMBOL),
    ("nonsense", KEYVAL_VOID_SYMBOL),
    ("VoidSymbol", KEYVAL_VOID_SYMBOL),
];

/// gdk_unicode_to_keyval as probed: Latin-1 stays, legacy keysyms win, the rest is encoded.
const FROM_UNICODE: &[(char, u32)] = &[
    ('\0', 0x1000000),
    (' ', 0x20),
    ('A', 0x41),
    ('\u{e9}', 0xe9),
    ('\u{ff}', 0xff),
    ('\u{a0}', 0xa0),
    ('\u{9f}', 0x100009f),
    ('\u{7f}', 0x100007f),
    ('\u{100}', 0x3c0),
    ('\u{20ac}', 0x20ac),
    ('\u{391}', 0x7c1),
    ('\u{3b1}', 0x7e1),
    ('\u{5d0}', 0xce0),
    ('\u{1e9e}', 0x1001e9e),
    ('\u{2028}', 0x1002028),
    ('\u{3000}', 0x1003000),
    ('\u{d7ff}', 0x100d7ff),
    ('\u{1f600}', 0x101f600),
    ('\u{10ffff}', 0x110ffff),
];

fn unicode_value(keyval: u32) -> u32 {
    keyval_to_unicode(keyval).map_or(0, u32::from)
}

/// Runs the checks before any display, with a fake display open, and after it closed.
fn around_a_display(check: impl Fn()) {
    check();
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    check();
    session.display.close();
    drop(session);
    drop(fake);
    check();
}

#[test]
fn keyval_names_round_trip_and_unknown_names_give_void_symbol() {
    around_a_display(|| {
        for row in PROBED {
            assert_eq!(
                keyval_name(row.keyval).as_deref(),
                row.name,
                "name of {:#x}",
                row.keyval
            );
        }
        for (keyval, name) in UNNAMED {
            assert_eq!(keyval_name(*keyval).as_deref(), Some(*name));
        }
        for (name, keyval) in FROM_NAME {
            assert_eq!(keyval_from_name(name), *keyval, "keyval of {name:?}");
        }
        // Every canonical name leads back to its value; formatted names are not parsed back.
        for row in PROBED.iter().filter(|row| row.keyval < 0x1000000) {
            if let Some(name) = row.name {
                assert_eq!(keyval_from_name(name), row.keyval, "{name} round trips");
            }
        }
        assert_eq!(keyval_from_name("U+0041"), KEYVAL_VOID_SYMBOL);
    });
}

#[test]
fn keyval_case_conversion_matches_gdk_tables() {
    around_a_display(|| {
        for row in PROBED {
            let case = keyval_case(row.keyval);
            assert_eq!(
                (case.lower, case.upper),
                (row.lower, row.upper),
                "convert_case {:#x}",
                row.keyval
            );
            assert_eq!(lower_keyval(row.keyval), row.lower);
            assert_eq!(upper_keyval(row.keyval), row.upper);
            assert_eq!(
                (keyval_is_lower(row.keyval), keyval_is_upper(row.keyval)),
                (row.is_lower, row.is_upper),
                "is_lower/is_upper {:#x}",
                row.keyval
            );
        }
        for (keyval, _) in UNNAMED {
            assert_eq!(keyval_case(*keyval).lower, *keyval);
            assert_eq!(keyval_case(*keyval).upper, *keyval);
            assert!(keyval_is_lower(*keyval) && keyval_is_upper(*keyval));
        }
        // Converting twice is stable: upper of lower of an upper letter is the letter again.
        for row in PROBED {
            assert_eq!(lower_keyval(lower_keyval(row.keyval)), row.lower);
            assert_eq!(upper_keyval(upper_keyval(row.keyval)), row.upper);
        }
    });
}

#[test]
fn keyvals_and_unicode_convert_both_ways() {
    around_a_display(|| {
        for row in PROBED {
            assert_eq!(
                unicode_value(row.keyval),
                row.unicode,
                "to_unicode {:#x}",
                row.keyval
            );
        }
        for (keyval, _) in UNNAMED.iter().filter(|(keyval, _)| *keyval != CURRENCY_ECU) {
            assert_eq!(keyval_to_unicode(*keyval), None);
        }
        // An unnamed legacy currency keysym still has its character.
        assert_eq!(unicode_value(CURRENCY_ECU), CURRENCY_ECU);
        // GTK returns 0xd800 and 0x110000 here; neither is a Unicode scalar, so Rust has none.
        assert_eq!(keyval_to_unicode(0x100d800), None);
        assert_eq!(keyval_to_unicode(0x1110000), None);
        for (character, keyval) in FROM_UNICODE {
            assert_eq!(
                unicode_to_keyval(*character),
                *keyval,
                "to_keyval {:#x}",
                u32::from(*character)
            );
        }
        // A character survives the trip through its key value.
        for (character, _) in FROM_UNICODE
            .iter()
            .filter(|(character, _)| *character != '\0')
        {
            assert_eq!(
                keyval_to_unicode(unicode_to_keyval(*character)),
                Some(*character)
            );
        }
    });
}

#[test]
fn atoms_intern_once_keep_their_names_and_refuse_nul() {
    let mut table = GdkAtomTable::new();
    let text = table.intern("text/plain", false).unwrap();
    let again = table.intern("text/plain", true).unwrap();
    assert_eq!(text, again, "interning a name twice gives the same atom");
    assert_eq!(text.name(), "text/plain");
    assert_eq!(text.as_str(), "text/plain");
    // GDK3 ignores only_if_exists: a new name is interned either way.
    let fresh = table.intern("GDK_G03_NEW", true).unwrap();
    assert_eq!(fresh.name(), "GDK_G03_NEW");
    assert_ne!(fresh, text);
    // The empty name is a valid atom name; NUL cannot be part of one.
    let empty = table.intern("", false).unwrap();
    assert_eq!(empty.name(), "");
    assert_eq!(table.intern("", false).unwrap(), empty);
    assert_eq!(
        table.intern("bad\0name", false),
        Err(GdkValueError::InvalidName)
    );
    assert_eq!(
        table.intern("\0", true),
        Err(GdkValueError::InvalidName),
        "a refused name interns nothing"
    );
    assert_eq!(table.intern("bad", false).unwrap().name(), "bad");
    // Names are case sensitive and kept exactly, including non-ASCII text.
    let upper = table.intern("TEXT/PLAIN", false).unwrap();
    assert_ne!(upper, text);
    let unicode = table.intern("application/x-\u{e9}t\u{e9}", false).unwrap();
    assert_eq!(unicode.name(), "application/x-\u{e9}t\u{e9}");

    // Atoms outlive their table with their names; a new table gives new identities.
    drop(table);
    assert_eq!(text.name(), "text/plain");
    assert_eq!(empty.as_str(), "");
    let mut other = GdkAtomTable::new();
    let other_text = other.intern("text/plain", false).unwrap();
    assert_eq!(other_text.name(), text.name());
    assert_ne!(
        other_text, text,
        "identity belongs to the table that interned it"
    );
}

#[test]
fn static_atom_names_intern_like_any_other_name() {
    const STATIC_NAMES: [&str; 3] = ["UTF8_STRING", "TARGETS", "XdndSelection"];
    let mut table = GdkAtomTable::default();
    let first: Vec<_> = STATIC_NAMES
        .iter()
        .map(|name| table.intern(name, false).unwrap())
        .collect();
    let second: Vec<_> = STATIC_NAMES
        .iter()
        .map(|name| table.intern(name, true).unwrap())
        .collect();
    assert_eq!(first, second);
    for (atom, name) in first.iter().zip(STATIC_NAMES) {
        assert_eq!(atom.name(), name);
    }
    // Distinct static names are distinct atoms; a long name is kept whole.
    assert_ne!(first[0], first[1]);
    let long = "N".repeat(4096);
    assert_eq!(table.intern(&long, false).unwrap().name(), long);
    drop(table);
    assert_eq!(first[2].name(), "XdndSelection");
}

#[test]
fn latin1_keyvals_are_their_own_characters_and_other_scalars_round_trip() {
    const PRINTABLE_ASCII: std::ops::RangeInclusive<u32> = 0x20..=0x7e;
    const LATIN1_UPPER_HALF: std::ops::RangeInclusive<u32> = 0xa0..=0xff;
    around_a_display(|| {
        for value in PRINTABLE_ASCII.chain(LATIN1_UPPER_HALF) {
            let character = char::from_u32(value).unwrap();
            assert_eq!(keyval_to_unicode(value), Some(character), "{value:#x}");
            assert_eq!(unicode_to_keyval(character), value);
            assert!(keyval_name(value).is_some(), "Latin-1 keyvals are named");
        }
        // Scalars without a legacy keysym encode as 0x01000000 plus the scalar and come back.
        for scalar in [0x100u32, 0x1f600, 0x10fffd, 0x2603, 0xfb01] {
            let character = char::from_u32(scalar).unwrap();
            let keyval = unicode_to_keyval(character);
            assert_eq!(keyval_to_unicode(keyval), Some(character));
            assert!(keyval == scalar | 0x0100_0000 || keyval < 0x0100_0000);
        }
    });
}

//! Module: hex_toolkit.tests.verify_gdk.g04.values
//! Purpose: Prove GdkColor, GdkRGBA, GdkRectangle and the error quarks against the values GTK
//! 3.24.52 returns: parsing, formatting, hashing, equality, copies, intersection and union.
//! Created: 2026-11-21
//! Architecture: Expected values come from V/probes/g04/values_probe.c. The functions are pure,
//! so each table is also checked again after a fake display was opened and closed, which must
//! not change any answer.

use crate::fakes::{FakeSession, FakeX};
use hex_toolkit::color::GdkRgba;
use hex_toolkit::gdk_values::{GdkColor, GdkValueError};
use hex_toolkit::geometry::{GdkRectangle, GeometryError};
use hex_toolkit::{ToolkitDomainError, ToolkitErrorDomain, gl_error_quark, quark};
use std::collections::HashSet;

/// (input, parsed channels or None, GTK string, GTK hash).
type RgbaRow = (&'static str, Option<[f64; 4]>, &'static str, u32);

const RGBA_ROWS: [RgbaRow; 18] = [
    ("red", Some([1.0, 0.0, 0.0, 1.0]), "rgb(255,0,0)", 66558),
    ("#f00", Some([1.0, 0.0, 0.0, 1.0]), "rgb(255,0,0)", 66558),
    (
        "#fff000000",
        Some([1.0, 0.0, 0.0, 1.0]),
        "rgb(255,0,0)",
        66558,
    ),
    (
        "#ffff00000000",
        Some([1.0, 0.0, 0.0, 1.0]),
        "rgb(255,0,0)",
        66558,
    ),
    (
        "rgba(255,0,0,0.5)",
        Some([1.0, 0.0, 0.0, 0.5]),
        "rgba(255,0,0,0.5)",
        66046,
    ),
    (
        "rgb(100%,50%,0%)",
        Some([1.0, 0.5, 0.0, 1.0]),
        "rgb(255,128,0)",
        67173374,
    ),
    (
        "rgba(0,0,0,0)",
        Some([0.0, 0.0, 0.0, 0.0]),
        "rgba(0,0,0,0)",
        0,
    ),
    (
        "rgb(300,-5,0)",
        Some([1.0, 0.0, 0.0, 1.0]),
        "rgb(255,0,0)",
        66558,
    ),
    (
        "rgb(50%,0,0)",
        Some([0.5, 0.0, 0.0, 1.0]),
        "rgb(128,0,0)",
        33790,
    ),
    (" red", Some([1.0, 0.0, 0.0, 1.0]), "rgb(255,0,0)", 66558),
    ("RGB(1,2,3)", None, "", 0),
    ("red ", None, "", 0),
    ("", None, "", 0),
    ("#12", None, "", 0),
    ("rgb(1,2)", None, "", 0),
    ("rgba(1,2,3)", None, "", 0),
    ("rgb(1,2,3,4)", None, "", 0),
    ("nonsense", None, "", 0),
];

/// (input, channels or None).
const COLOR_ROWS: [(&str, Option<[u16; 3]>); 12] = [
    ("red", Some([65535, 0, 0])),
    ("#f00", Some([65535, 0, 0])),
    ("#fff", Some([65535, 65535, 65535])),
    ("#123456789abc", Some([4660, 22136, 39612])),
    ("RED", Some([65535, 0, 0])),
    ("dark slate gray", Some([12079, 20303, 20303])),
    ("#1234567890abc", None),
    ("#12", None),
    ("Red ", None),
    ("", None),
    ("nonsense", None),
    ("#ggg", None),
];

fn check_rgba_table() {
    for (input, channels, text, hash) in RGBA_ROWS {
        let parsed = GdkRgba::parse(input);
        match channels {
            Some([red, green, blue, alpha]) => {
                let color = parsed.unwrap_or_else(|error| panic!("{input}: {error}"));
                assert_eq!(color, GdkRgba::new(red, green, blue, alpha), "{input}");
                assert_eq!(color.to_string().unwrap(), text, "{input}");
                assert_eq!(color.hash().unwrap(), hash, "{input}");
            }
            None => assert!(parsed.is_err(), "{input} is refused"),
        }
    }
}

fn check_color_table() {
    for (input, channels) in COLOR_ROWS {
        match channels {
            Some([red, green, blue]) => {
                let color = GdkColor::parse(input).unwrap_or_else(|_| panic!("{input}"));
                assert_eq!((color.red, color.green, color.blue), (red, green, blue));
            }
            None => assert_eq!(GdkColor::parse(input), Err(GdkValueError::InvalidColor)),
        }
    }
}

fn after_a_display_closed(check: impl Fn()) {
    check();
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    session.display.close();
    check();
}

#[test]
fn rgba_parse_format_and_hash_match_gtk() {
    after_a_display_closed(check_rgba_table);
    // Names and widths not in the table above.
    let slate = GdkRgba::parse("Dark Slate Gray").unwrap();
    assert_eq!(slate.to_string().unwrap(), "rgb(47,79,79)");
    assert_eq!(slate.hash().unwrap(), 3594169134);
    let spaced = GdkRgba::parse("rgb( 1 , 2 , 3 )").unwrap();
    assert_eq!(spaced.to_string().unwrap(), "rgb(1,2,3)");
    assert_eq!(spaced.hash().unwrap(), 3234862336);
    // Alpha above one is clamped; alpha just above 0.999 prints as opaque rgb().
    let clamped = GdkRgba::parse("rgba(1,2,3,2)").unwrap();
    assert_eq!(clamped.alpha, 1.0);
    assert_eq!(clamped.hash().unwrap(), 3234862336);
    let nearly = GdkRgba::parse("rgba(10,20,30,0.9995)").unwrap();
    assert_eq!(nearly.to_string().unwrap(), "rgb(10,20,30)");
    assert_eq!(nearly.hash().unwrap(), 2283843081);
    let translucent = GdkRgba::parse("rgba(10,20,30,0.999)").unwrap();
    assert_eq!(translucent.to_string().unwrap(), "rgba(10,20,30,0.999)");
    assert_eq!(translucent.hash().unwrap(), 2283843080);
    // Six significant alpha digits and rounded bytes, as GTK's printf.
    let odd = GdkRgba::new(0.5, 0.25, 1.0 / 3.0, 0.123456789);
    assert_eq!(odd.to_string().unwrap(), "rgba(128,64,85,0.123457)");
    // Out-of-range channels clamp when printed; NaN cannot be printed or hashed.
    let wild = GdkRgba::new(2.0, -1.0, 0.5, 0.5);
    assert_eq!(wild.to_string().unwrap(), "rgba(255,0,128,0.5)");
    assert!(GdkRgba::new(f64::NAN, 0.0, 0.0, 1.0).to_string().is_err());
    assert!(GdkRgba::new(f64::NAN, 0.0, 0.0, 1.0).hash().is_err());
    assert!(GdkRgba::parse("re\0d").is_err());
    // A failed parse leaves the destination untouched.
    let mut target = GdkRgba::new(0.1, 0.2, 0.3, 0.4);
    assert!(target.parse_into("bogus").is_err());
    assert_eq!(target, GdkRgba::new(0.1, 0.2, 0.3, 0.4));
    target.parse_into("#00ff00").unwrap();
    assert_eq!(target, GdkRgba::new(0.0, 1.0, 0.0, 1.0));
}

#[test]
fn rgba_copies_compare_equal_and_hash_alike() {
    let color = GdkRgba::new(0.5, 0.25, 1.0 / 3.0, 0.123456789);
    let copy = color.copy();
    assert!(copy.equal(&color) && color.equal(&copy));
    assert_eq!(copy.hash().unwrap(), color.hash().unwrap());
    let mut changed = *copy;
    changed.blue = 0.0;
    assert!(!changed.equal(&color), "the copy is independent");
    assert!(color.equal(&color.copy()), "the original is unchanged");
    GdkRgba::free(copy);
    // Signed zero compares equal and hashes alike (GTK hash 1023 for opaque black).
    let negative = GdkRgba::new(-0.0, 0.0, 0.0, 1.0);
    let positive = GdkRgba::new(0.0, 0.0, 0.0, 1.0);
    assert!(negative.equal(&positive));
    assert_eq!(negative.hash().unwrap(), 1023);
    assert_eq!(positive.hash().unwrap(), 1023);
    let nan = GdkRgba::new(f64::NAN, 0.0, 0.0, 1.0);
    assert!(!nan.equal(&nan), "IEEE equality");
    // Hash collisions exist but distinct common colours mostly differ.
    let hashes: HashSet<u32> = ["red", "green", "blue", "white", "black", "yellow"]
        .iter()
        .map(|name| GdkRgba::parse(name).unwrap().hash().unwrap())
        .collect();
    assert_eq!(hashes.len(), 6);
    // Many copies freed in any order leave the source intact.
    let copies: Vec<_> = (0..8).map(|_| color.copy()).collect();
    for copy in copies.into_iter().rev() {
        assert!(copy.equal(&color));
        GdkRgba::free(copy);
    }
}

#[test]
fn gdk_colors_parse_print_hash_and_compare_like_gtk() {
    after_a_display_closed(check_color_table);
    let red = GdkColor::parse("red").unwrap();
    assert_eq!(red.to_string(), "#ffff00000000");
    assert_eq!(red.hash(), 65535);
    let white = GdkColor::parse("white").unwrap();
    assert_eq!(white.hash(), 130087934);
    let slate = GdkColor::parse("dark slate gray").unwrap();
    assert_eq!(slate.to_string(), "#2f2f4f4f4f4f");
    assert_eq!(slate.hash(), 3594168428);
    // gdk_color_parse keeps the destination, pixel included, on failure and the pixel always.
    let mut target = GdkColor {
        pixel: 7,
        red: 1,
        green: 2,
        blue: 3,
    };
    assert_eq!(
        target.parse_into("nonsense"),
        Err(GdkValueError::InvalidColor)
    );
    assert_eq!(
        (target.pixel, target.red, target.green, target.blue),
        (7, 1, 2, 3)
    );
    assert_eq!(target.to_string(), "#000100020003");
    assert_eq!(target.hash(), 12587009);
    target.parse_into("#f00").unwrap();
    assert_eq!(
        (target.pixel, target.red, target.green, target.blue),
        (7, 65535, 0, 0)
    );
    // Equality and hashing ignore the obsolete pixel; copies keep it.
    let first = GdkColor {
        pixel: 1,
        red: 10,
        green: 20,
        blue: 30,
    };
    let second = GdkColor { pixel: 2, ..first };
    let third = GdkColor { blue: 31, ..first };
    assert_eq!(first, second);
    assert_ne!(first, third);
    assert_eq!(first.hash(), second.hash());
    let copy = first;
    assert_eq!(copy.pixel, 1);
    assert_eq!(copy, first);
    let boxed = Box::new(first);
    assert_eq!(*boxed, first);
    drop(boxed);
    // Default colour: black.
    assert_eq!(GdkColor::default().to_string(), "#000000000000");
    assert_eq!(GdkColor::default().hash(), 0);
}

#[test]
fn rectangles_intersect_and_unite_like_gtk() {
    let rect = |x, y, width, height| GdkRectangle {
        x,
        y,
        width,
        height,
    };
    let check = || {
        let cases = [
            // (a, b, intersection, union) from the probe.
            (
                rect(0, 0, 10, 10),
                rect(5, 5, 10, 10),
                Some(rect(5, 5, 5, 5)),
                rect(0, 0, 15, 15),
            ),
            (
                rect(0, 0, 10, 10),
                rect(10, 0, 5, 5),
                None,
                rect(0, 0, 15, 10),
            ),
            (
                rect(0, 0, 10, 10),
                rect(2, 2, 0, 0),
                None,
                rect(0, 0, 10, 10),
            ),
            (
                rect(0, 0, 0, 0),
                rect(20, 20, 0, 0),
                None,
                rect(0, 0, 20, 20),
            ),
            (
                rect(0, 0, 10, 10),
                rect(0, 0, 10, 10),
                Some(rect(0, 0, 10, 10)),
                rect(0, 0, 10, 10),
            ),
            (
                rect(0, 0, -5, 10),
                rect(-3, 0, 5, 10),
                None,
                rect(-3, 0, 5, 10),
            ),
            (
                rect(-5, -5, 3, 3),
                rect(1, 1, 2, 2),
                None,
                rect(-5, -5, 8, 8),
            ),
        ];
        for (a, b, intersection, union) in cases {
            assert_eq!(a.intersect(&b).unwrap(), intersection, "{a:?} {b:?}");
            assert_eq!(b.intersect(&a).unwrap(), intersection, "symmetric");
            assert_eq!(a.union(&b).unwrap(), union, "{a:?} {b:?}");
            assert_eq!(b.union(&a).unwrap(), union, "symmetric");
            assert_eq!(a.equal(&b), a == b);
            // The C form: no intersection zeroes only width and height of the destination.
            let mut destination = rect(7, 7, 7, 7);
            let found = a.intersect_into(&b, &mut destination).unwrap();
            assert_eq!(found, intersection.is_some());
            assert_eq!(destination, intersection.unwrap_or(rect(7, 7, 0, 0)));
        }
        assert!(rect(1, 2, 3, 4).equal(&rect(1, 2, 3, 4)));
        assert!(!rect(1, 2, 3, 4).equal(&rect(1, 2, 3, 5)));
        assert!(
            !rect(0, 0, 0, 0).equal(&rect(1, 1, 0, 0)),
            "empty rects differ by position"
        );
        // Results that do not fit i32 are errors instead of C overflow.
        let far = rect(i32::MAX - 1, 0, 10, 10);
        assert_eq!(
            rect(i32::MIN, 0, 1, 1).union(&far),
            Err(GeometryError::CoordinateOverflow)
        );
        assert_eq!(
            far.intersect(&rect(i32::MAX - 1, 0, 1, 1)).unwrap(),
            Some(rect(i32::MAX - 1, 0, 1, 1))
        );
    };
    after_a_display_closed(check);
}

#[test]
fn error_quarks_are_stable_distinct_domains() {
    assert_eq!(quark(), quark());
    assert_eq!(quark(), ToolkitErrorDomain::Toolkit);
    assert_eq!(gl_error_quark(), ToolkitErrorDomain::Gl);
    assert_ne!(quark(), gl_error_quark());
    assert_eq!(quark().name(), "hex-toolkit-error");
    assert_eq!(gl_error_quark().name(), "hex-toolkit-gl-error");
    // GL error codes in the GL domain, GDK_GL_ERROR_* order; unknown codes have no error.
    let codes = [
        (0, hex_toolkit::GdkGlError::NotAvailable),
        (1, hex_toolkit::GdkGlError::UnsupportedFormat),
        (2, hex_toolkit::GdkGlError::UnsupportedProfile),
    ];
    for (code, error) in codes {
        assert_eq!(hex_toolkit::GdkGlError::from_code(code), Some(error));
        assert_eq!(error.domain(), gl_error_quark());
        assert_eq!(error as i32, code);
    }
    assert_eq!(hex_toolkit::GdkGlError::from_code(3), None);
    assert_eq!(hex_toolkit::GdkGlError::from_code(-1), None);
    assert_eq!(hex_toolkit::GdkGlError::quark(), gl_error_quark());
    // The domains do not depend on any display.
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    session.display.close();
    assert_eq!(quark(), ToolkitErrorDomain::Toolkit);
    assert_eq!(gl_error_quark(), ToolkitErrorDomain::Gl);
}

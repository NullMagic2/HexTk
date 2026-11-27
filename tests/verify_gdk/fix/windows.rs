//! Module: hex_toolkit.tests.verify_gdk.fix.windows
//! Purpose: Prove the GDK X11 toplevel properties earlier batches left different: legacy window
//! names as libX11 COMPOUND_TEXT, user times on the _NET_WM_USER_TIME_WINDOW and geometry hints
//! written unchecked.
//! Created: 2026-11-21
//! Architecture: Values are read back from the fake server with xprop/xwininfo. GTK facts from
//! V/probes/gdk-fix-rest: ct_probe.c and misc_a_probe.c (title, usertime, hints) against GTK
//! 3.24.52, run without a window manager and under xfwm4.

use crate::fakes::{FakeSession, FakeX};
use crate::gdk_fix_support::{
    environment_locale_is_utf8, property_bytes, property_type, property_words,
};
use crate::gdk_g05_support::WmScene;
use hex_toolkit::gdk_window::{GdkGeometryHints, GdkNativeWindowType, GdkWindowAttr};
use hex_toolkit::x11::X11FocusTime;
use hex_toolkit::{GdkWindow, GdkWindowDisplay};

/// WM_NAME bytes GTK 3.24.52 writes in a UTF-8 locale (ct_probe.c, misc_a_probe.c title).
const COMPOUND_TITLES: [(&str, &[u8]); 14] = [
    ("€ uro", b"\x1b%G\xe2\x82\xac\x1b%@ uro"),
    ("Ωmega", b"\x1b$(B&8\x1b(Bmega"),
    ("При", b"\x1b$(B'1'b'Z"),
    ("日本", b"\x1b$(BF|K\\"),
    ("a😀b", b"a\x1b%G\xf0\x9f\x98\x80\x1b%@b"),
    ("Łódź", b"\x1b$(C()\xf3\x1b(Bd\x1b%G\xc5\xba\x1b%@"),
    ("שx", b"\x1b%G\xd7\xa9\x1b%@x"),
    ("€€", b"\x1b%G\xe2\x82\xac\xe2\x82\xac\x1b%@"),
    ("Ω한", b"\x1b$(B&8\x1b$(CGQ"),
    ("们", b"\x1b$(ACG"),
    ("ｱé", b"\x1b)I\xb1\x1b-A\xe9"),
    ("Ω€a", b"\x1b$(B&8\x1b%G\xe2\x82\xac\x1b%@\x1b(Ba"),
    ("～", b"\x1b$(C\"&"),
    ("ā", b"\x1b$(A(!"),
];
const SIZE: i32 = 40;
/// GTK's WM_NORMAL_HINTS words for each hints case of misc_a_probe.c hints.
const HINT_WORDS: [[i64; 18]; 5] = [
    [
        496, 0, 0, 0, 0, -5, -7, 1, 1, -2, 0, -65536, 65536, 0, 65536, -3, -4, 0,
    ],
    [48, 0, 0, 0, 0, -5, -7, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    [
        128, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 32768, 65536, -131072, 65536, 0, 0, 0,
    ],
    [64, 0, 0, 0, 0, 0, 0, 0, 0, 0, -1, 0, 0, 0, 0, 0, 0, 0],
    [16, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
];

fn id(window: &GdkWindow) -> u32 {
    window.native_window().id()
}

#[test]
fn legacy_window_names_are_latin1_strings_or_libx11_compound_text() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = session.toplevel(0, 0, SIZE, SIZE);
    let s = &session;
    s.run(window.set_title("Café")).unwrap();
    assert_eq!(
        property_bytes(&fake, id(&window), "WM_NAME").unwrap(),
        b"Caf\xe9"
    );
    assert_eq!(property_type(&fake, id(&window), "WM_NAME"), "STRING");
    let utf8 = environment_locale_is_utf8();
    for (title, expected) in COMPOUND_TITLES {
        s.run(window.set_title(title)).unwrap();
        assert_eq!(
            property_bytes(&fake, id(&window), "_NET_WM_NAME").unwrap(),
            title.as_bytes()
        );
        for name in ["WM_NAME", "WM_ICON_NAME"] {
            let written = property_bytes(&fake, id(&window), name).unwrap();
            if utf8 {
                assert_eq!(written, expected, "{name} of {title}");
                assert_eq!(property_type(&fake, id(&window), name), "COMPOUND_TEXT");
            } else {
                // The C locale cannot convert: GTK leaves the previous Latin-1 name.
                assert_eq!(written, b"Caf\xe9", "{name} of {title}");
            }
        }
    }
    // An explicit icon name follows the same rule; Latin-1 text is a STRING again.
    s.run(window.set_icon_name(Some("日本"))).unwrap();
    if utf8 {
        assert_eq!(
            property_bytes(&fake, id(&window), "WM_ICON_NAME").unwrap(),
            b"\x1b$(BF|K\\"
        );
    }
    s.run(window.set_title("a\tb")).unwrap();
    assert_eq!(
        property_bytes(&fake, id(&window), "WM_NAME").unwrap(),
        b"a\tb"
    );
    assert_eq!(property_type(&fake, id(&window), "WM_NAME"), "STRING");
    assert_eq!(
        property_bytes(&fake, id(&window), "_NET_WM_ICON_NAME").unwrap(),
        "日本".as_bytes(),
        "an explicit icon name is kept"
    );
}

/// The user time window a toplevel names, and xwininfo's description of it.
fn user_time_window(fake: &FakeX, window: &GdkWindow) -> (u32, String) {
    let words = property_words(fake, id(window), "_NET_WM_USER_TIME_WINDOW")
        .expect("_NET_WM_USER_TIME_WINDOW is set at creation");
    assert_eq!(words.len(), 1);
    let user = words[0] as u32;
    let info = fake.tool_ok("xwininfo", &["-id", &user.to_string()]);
    (user, info)
}

#[test]
fn toplevels_name_an_input_only_user_time_window_used_only_with_window_manager_support() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = session.toplevel(10, 10, SIZE, SIZE);
    let (user, info) = user_time_window(&fake, &window);
    // GTK's focus window: an input-only child pixel at (-1, -1), mapped with its toplevel.
    assert!(info.contains("Class: InputOnly"), "{info}");
    assert!(info.contains("Relative upper-left X:  -1"), "{info}");
    assert!(info.contains("Relative upper-left Y:  -1"), "{info}");
    assert!(
        info.contains("Width: 1") && info.contains("Height: 1"),
        "{info}"
    );
    assert!(info.contains("Map State: IsUnviewable"), "{info}");
    let tree = fake.tool_ok("xwininfo", &["-children", "-id", &user.to_string()]);
    assert!(
        tree.contains(&format!("Parent window id: {:#x}", id(&window))),
        "{tree}"
    );
    // Without a window manager the time goes on the toplevel itself.
    let time = X11FocusTime::timestamp(1234).unwrap();
    session.run(window.set_user_time(time)).unwrap();
    assert_eq!(
        property_words(&fake, id(&window), "_NET_WM_USER_TIME"),
        Some(vec![1234])
    );
    assert_eq!(property_words(&fake, user, "_NET_WM_USER_TIME"), None);
    // Temporary windows get one too; children do not.
    let windows = GdkWindowDisplay::from_native(&session.display).unwrap();
    let attributes = GdkWindowAttr {
        width: SIZE,
        height: SIZE,
        window_type: GdkNativeWindowType::Temporary,
        ..GdkWindowAttr::default()
    };
    let popup = session
        .run(GdkWindow::new(&windows, None, &attributes))
        .unwrap();
    let (popup_user, _) = user_time_window(&fake, &popup);
    assert_ne!(popup_user, user);
    let child = crate::gdk_g06_support::child(&session, &window, (0, 0, 5, 5));
    assert_eq!(
        property_words(&fake, id(&child), "_NET_WM_USER_TIME_WINDOW"),
        None
    );
    // Destroying the toplevel takes its user time window along.
    session.run(window.destroy()).unwrap();
    session.run(session.display.sync()).unwrap();
    let gone = fake.tool("xwininfo", &["-id", &user.to_string()]);
    assert!(!gone.status.success());
}

#[test]
fn a_supporting_window_manager_reads_user_times_from_the_user_time_window() {
    let scene = WmScene::start("fix_user_time_window");
    let s = &scene.session;
    let window = scene.managed(20, 30, 80, 60);
    let (user, _) = user_time_window(&scene.fake, &window);
    let before = property_words(&scene.fake, id(&window), "_NET_WM_USER_TIME");
    s.run(window.set_user_time(X11FocusTime::timestamp(4321).unwrap()))
        .unwrap();
    assert_eq!(
        property_words(&scene.fake, user, "_NET_WM_USER_TIME"),
        Some(vec![4321])
    );
    assert_eq!(
        property_words(&scene.fake, id(&window), "_NET_WM_USER_TIME"),
        before,
        "the toplevel's own property is left alone"
    );
    s.run(window.set_user_time(X11FocusTime::current_time()))
        .unwrap();
    assert_eq!(
        property_words(&scene.fake, user, "_NET_WM_USER_TIME"),
        Some(vec![0])
    );
}

#[test]
fn geometry_hints_are_written_unchecked_with_a_maximum_of_at_least_one() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let window = session.toplevel(0, 0, SIZE, SIZE);
    let negative = GdkGeometryHints {
        minimum: Some((-5, -7)),
        maximum: Some((-1, -2)),
        base: Some((-3, -4)),
        increments: Some((-2, 0)),
        aspect: Some((-1.0, 0.0)),
        ..GdkGeometryHints::default()
    };
    let cases = [
        negative,
        GdkGeometryHints {
            minimum: negative.minimum,
            maximum: negative.maximum,
            ..GdkGeometryHints::default()
        },
        GdkGeometryHints {
            aspect: Some((0.5, -2.0)),
            ..GdkGeometryHints::default()
        },
        GdkGeometryHints {
            increments: Some((0, -1)),
            ..GdkGeometryHints::default()
        },
        GdkGeometryHints {
            minimum: Some((0, 0)),
            ..GdkGeometryHints::default()
        },
    ];
    for (hints, expected) in cases.into_iter().zip(HINT_WORDS) {
        session.run(window.set_geometry_hints(hints)).unwrap();
        assert_eq!(
            property_words(&fake, id(&window), "WM_NORMAL_HINTS").unwrap(),
            expected,
            "{hints:?}"
        );
    }
    // Only aspects a C cast leaves undefined are refused, and they change nothing.
    let refused = GdkGeometryHints {
        aspect: Some((f64::NAN, 1.0)),
        ..GdkGeometryHints::default()
    };
    assert!(session.run(window.set_geometry_hints(refused)).is_err());
    assert_eq!(
        property_words(&fake, id(&window), "WM_NORMAL_HINTS").unwrap(),
        HINT_WORDS[4]
    );
}

//! Module: hex_toolkit.tests.verify_gdk.g04.launch
//! Purpose: Prove GdkAppLaunchContext on fake displays: construction for a display and for the
//! default display, the construct-only display property, the screen, desktop, timestamp and icon
//! setters, the display name handed to launched applications, and lifetimes across closing.
//! Created: 2026-11-21
//! Architecture: Contexts only record launch intentions; nothing is launched. GTK facts from
//! V/probes/g04/draw_probe.c (GTK 3.24.52): every get_app_launch_context call makes a new context,
//! the launch display is the display name (":N") or with a screen the screen name (":N.0").

use crate::fakes::{FakeSession, FakeX};
use hex_toolkit::gdk_desktop::{
    GdkAppLaunchContext, GdkAppLaunchProperty, GdkDesktopError, GdkLaunchIcon, GdkLaunchIconObject,
    GdkLaunchIconSource, GdkNativeDisplayManager,
};
use std::rc::Rc;

/// GDK_CURRENT_TIME, the default launch timestamp.
const CURRENT_TIME: u32 = 0;

struct CustomIcon;

impl GdkLaunchIconSource for CustomIcon {}

#[test]
fn a_new_context_names_its_display_and_starts_with_gdk_defaults() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.identity();
    let context = session.display.get_app_launch_context().unwrap();
    let again = session.display.get_app_launch_context().unwrap();
    let snapshot = context.snapshot();
    assert_eq!(snapshot.display, display);
    assert!(snapshot.screen.is_none());
    assert_eq!(snapshot.desktop, -1, "no workspace preference");
    assert_eq!(snapshot.timestamp, CURRENT_TIME);
    assert!(snapshot.icon.is_none() && snapshot.icon_name.is_none());
    assert_eq!(context.property(GdkAppLaunchProperty::Display), display);
    assert_eq!(GdkAppLaunchProperty::Display.name(), "display");
    assert_eq!(context.launch_display_name(), fake.name());
    assert!(
        context
            .native_display()
            .is_some_and(|native| native.identity() == display),
        "the native owner is kept"
    );
    // Each call makes a separate context.
    again.set_desktop(3);
    assert_eq!(context.snapshot().desktop, -1);
    // The identity constructor and the default-display constructor agree.
    let plain = GdkAppLaunchContext::new(&display).unwrap();
    assert_eq!(plain.snapshot().display, display);
    assert!(plain.native_display().is_none());
    let default = GdkAppLaunchContext::new_for_default_display(&session.manager)
        .unwrap()
        .expect("the manager has a default display");
    assert_eq!(default.snapshot().display, display);
    // Without a default display there is nothing to launch on.
    let empty = GdkNativeDisplayManager::new();
    assert!(
        GdkAppLaunchContext::new_for_default_display(&empty)
            .unwrap()
            .is_none()
    );
}

#[test]
fn the_display_property_is_construct_only() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let other_fake = FakeX::plain();
    let other = FakeSession::open(&other_fake);
    let display = session.display.identity();
    let context = session.display.get_app_launch_context().unwrap();
    assert_eq!(
        context.set_property(GdkAppLaunchProperty::Display, other.display.identity()),
        Err(GdkDesktopError::ConstructOnly)
    );
    // The deprecated setter accepts the same display or NULL and refuses another one.
    context.set_display(Some(&display)).unwrap();
    context.set_display(None).unwrap();
    assert_eq!(
        context.set_display(Some(&other.display.identity())),
        Err(GdkDesktopError::ConstructOnly)
    );
    assert_eq!(context.property(GdkAppLaunchProperty::Display), display);
    // Neither refused write nor closing another display changes it.
    other.display.close();
    assert_eq!(context.snapshot().display, display);
    assert_eq!(context.launch_display_name(), fake.name());
}

#[test]
fn screen_desktop_timestamp_and_icons_are_recorded_and_replaced() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let other_fake = FakeX::plain();
    let other = FakeSession::open(&other_fake);
    let context = session.display.get_app_launch_context().unwrap();
    let screen = session.display.get_default_screen().identity();
    context.set_screen(Some(&screen)).unwrap();
    assert_eq!(context.snapshot().screen.as_ref(), Some(&screen));
    assert_eq!(context.launch_display_name(), format!("{}.0", fake.name()));
    // A screen of another display is refused and the previous screen stays.
    let foreign = other.display.get_default_screen().identity();
    assert_eq!(
        context.set_screen(Some(&foreign)),
        Err(GdkDesktopError::DisplayMismatch)
    );
    assert_eq!(context.snapshot().screen.as_ref(), Some(&screen));
    context.set_screen(None).unwrap();
    assert!(context.snapshot().screen.is_none());
    assert_eq!(context.launch_display_name(), fake.name());
    // Desktop and timestamp take any value, last write wins.
    for desktop in [0, 7, i32::MAX, -1, i32::MIN] {
        context.set_desktop(desktop);
        assert_eq!(context.snapshot().desktop, desktop);
    }
    for timestamp in [12_345, u32::MAX, CURRENT_TIME] {
        context.set_timestamp(timestamp);
        assert_eq!(context.snapshot().timestamp, timestamp);
    }
    // Icons: themed, file and custom objects keep identity; names are separate and nullable.
    let themed = Rc::new(GdkLaunchIcon::Themed(vec!["text-editor".to_owned()]));
    context.set_icon(Some(themed.clone()));
    assert!(
        context
            .snapshot()
            .icon
            .is_some_and(|icon| Rc::ptr_eq(&icon, &themed))
    );
    let custom = Rc::new(CustomIcon);
    let object = GdkLaunchIconObject::new(custom.clone());
    let wrapped = Rc::new(GdkLaunchIcon::Custom(object));
    context.set_icon(Some(wrapped));
    assert_eq!(
        Rc::strong_count(&themed),
        1,
        "the replaced icon is released"
    );
    match context.snapshot().icon.as_deref() {
        Some(GdkLaunchIcon::Custom(icon)) => {
            assert!(
                icon.downcast::<CustomIcon>()
                    .is_some_and(|got| Rc::ptr_eq(&got, &custom))
            )
        }
        other => panic!("the custom icon is kept: {other:?}"),
    }
    context.set_icon(None);
    assert!(context.snapshot().icon.is_none());
    assert_eq!(Rc::strong_count(&custom), 1, "cleared icons are released");
    context.set_icon_name(Some("web-browser")).unwrap();
    assert_eq!(context.snapshot().icon_name.as_deref(), Some("web-browser"));
    context.set_icon_name(Some("")).unwrap();
    assert_eq!(context.snapshot().icon_name.as_deref(), Some(""));
    assert_eq!(
        context.set_icon_name(Some("bad\0name")),
        Err(GdkDesktopError::InvalidName)
    );
    assert_eq!(context.snapshot().icon_name.as_deref(), Some(""));
    context.set_icon_name(None).unwrap();
    assert!(context.snapshot().icon_name.is_none());
}

#[test]
fn contexts_outlive_their_display_but_none_are_made_for_a_closed_one() {
    let fake = FakeX::plain();
    let session = FakeSession::open(&fake);
    let display = session.display.identity();
    let context = session.display.get_app_launch_context().unwrap();
    let screen = session.display.get_default_screen().identity();
    context.set_screen(Some(&screen)).unwrap();
    context.set_timestamp(99);
    let weak = context.downgrade();
    session.display.close();
    // The recorded intentions stay readable after the display closed.
    let snapshot = context.snapshot();
    assert_eq!(snapshot.display, display);
    assert_eq!(snapshot.timestamp, 99);
    assert_eq!(context.launch_display_name(), format!("{}.0", fake.name()));
    context.set_desktop(2);
    assert_eq!(context.snapshot().desktop, 2);
    context.set_timestamp(100);
    assert_eq!(context.snapshot().timestamp, 100);
    context.set_icon_name(Some("late")).unwrap();
    context.set_icon(Some(Rc::new(GdkLaunchIcon::File(
        "/nonexistent.png".to_owned(),
    ))));
    assert!(context.snapshot().icon.is_some());
    context.set_display(Some(&display)).unwrap();
    context.set_screen(None).unwrap();
    assert_eq!(context.launch_display_name(), fake.name());
    assert_eq!(context.property(GdkAppLaunchProperty::Display), display);
    assert!(matches!(session.display.get_app_launch_context(), Err(_)));
    assert_eq!(
        GdkAppLaunchContext::new(&display).err(),
        Some(GdkDesktopError::DisplayClosed)
    );
    assert_eq!(
        GdkAppLaunchContext::for_display(&display).err(),
        Some(GdkDesktopError::DisplayClosed)
    );
    assert!(
        GdkAppLaunchContext::new_for_default_display(&session.manager)
            .unwrap()
            .is_none(),
        "the closed display is no longer the default"
    );
    drop(context);
    assert!(weak.upgrade().is_none(), "the last reference frees it");
}

#[test]
fn contexts_on_two_displays_stay_independent() {
    let first_fake = FakeX::plain();
    let second_fake = FakeX::plain();
    let session = FakeSession::open(&first_fake);
    let second = session.open_more(&second_fake.name());
    let one = session.display.get_app_launch_context().unwrap();
    let two = second.get_app_launch_context().unwrap();
    assert_eq!(one.launch_display_name(), first_fake.name());
    assert_eq!(two.launch_display_name(), second_fake.name());
    let screen_two = second.get_default_screen().identity();
    assert_eq!(
        one.set_screen(Some(&screen_two)),
        Err(GdkDesktopError::DisplayMismatch)
    );
    two.set_screen(Some(&screen_two)).unwrap();
    one.set_timestamp(5);
    assert_eq!(two.snapshot().timestamp, CURRENT_TIME);
    // Closing one display leaves the other context fully usable.
    session.display.close();
    assert_eq!(
        two.launch_display_name(),
        format!("{}.0", second_fake.name())
    );
    two.set_icon_name(Some("still-here")).unwrap();
    assert_eq!(two.snapshot().icon_name.as_deref(), Some("still-here"));
    assert!(second.get_app_launch_context().is_ok());
    assert_eq!(one.snapshot().timestamp, 5);
}

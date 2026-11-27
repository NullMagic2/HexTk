//! Module: hex_toolkit.tests.verify_gdk.fix.support
//! Purpose: Shared helpers of the gdk-fix-rest batch: the environment locale rule GDK's text
//! properties follow, server-side property reads through xprop and bounded frame driving.
//! Created: 2026-11-21
//! Architecture: Properties are read by xprop on the fake server, independent of HexTk; frames
//! run by driving a window clock at its own wakeup, never by sleeping.

use crate::fakes::FakeX;
use crate::gdk_g05_support::numbers;
use hex_toolkit::GdkFrameClock;

/// setlocale(LC_ALL, "") as gtk_init runs it: LC_ALL, LC_CTYPE, then LANG names the codeset.
const LOCALE_ENVIRONMENT: [&str; 3] = ["LC_ALL", "LC_CTYPE", "LANG"];

/// Whether the test's locale is UTF-8, so libX11 can convert text to COMPOUND_TEXT.
pub fn environment_locale_is_utf8() -> bool {
    let Some(locale) = LOCALE_ENVIRONMENT
        .iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty())
    else {
        return false;
    };
    let codeset = locale.split_once('.').map_or("", |(_, rest)| rest);
    let codeset = codeset.split('@').next().unwrap_or_default();
    codeset.eq_ignore_ascii_case("UTF-8") || codeset.eq_ignore_ascii_case("UTF8")
}

/// The bytes of an 8-bit property of a server window, None when it is absent.
pub fn property_bytes(fake: &FakeX, window: u32, name: &str) -> Option<Vec<u8>> {
    let id = window.to_string();
    let output = fake.tool_ok("xprop", &["-id", &id, "-f", name, "8c", " = $0+", name]);
    if output.contains("not found") {
        return None;
    }
    Some(
        numbers(&output)
            .into_iter()
            .map(|byte| byte as u8)
            .collect(),
    )
}

/// The signed 32-bit words of a property, None when it is absent.
pub fn property_words(fake: &FakeX, window: u32, name: &str) -> Option<Vec<i64>> {
    let id = window.to_string();
    let output = fake.tool_ok("xprop", &["-id", &id, "-f", name, "32i", " = $0+", name]);
    (!output.contains("not found")).then(|| numbers(&output))
}

/// The type atom name xprop reports for a property.
pub fn property_type(fake: &FakeX, window: u32, name: &str) -> String {
    let id = window.to_string();
    let output = fake.tool_ok("xprop", &["-id", &id, name]);
    output
        .split_once('(')
        .and_then(|(_, rest)| rest.split_once(')'))
        .map(|(kind, _)| kind.to_owned())
        .unwrap_or_default()
}

/// Runs the clock's pending frame at its wakeup; false when nothing is scheduled.
pub fn drive_due(clock: &GdkFrameClock) -> bool {
    let Some(due) = clock.next_wakeup_us() else {
        return false;
    };
    let now = clock.get_frame_time().expect("monotonic time");
    clock.drive_at(due.max(now)).expect("the clock drives")
}

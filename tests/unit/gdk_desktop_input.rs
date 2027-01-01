use super::*;

#[test]
fn wayland_cursor_defaults_are_logical_and_respect_the_environment() {
    use std::ffi::OsStr;
    assert_eq!(wayland_cursor_size(None).0, 24);
    assert_eq!(wayland_cursor_size(Some(OsStr::new("0"))).0, 24);
    assert_eq!(wayland_cursor_size(Some(OsStr::new("32"))).0, 32);
}

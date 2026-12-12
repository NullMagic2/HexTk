//! Exercise real xdg-shell configure, reconfiguration, retirement and focus without XWayland.
use hex_toolkit::wayland::{Client, Event, input::InputEvent};
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

struct Keyboard(Child);
impl Drop for Keyboard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
#[ignore = "requires private compositor"]
fn application_window() {
    assert_eq!(std::env::var("HEXTK_WAYLAND_PRIVATE").unwrap(), "1");
    assert!(std::env::var_os("DISPLAY").is_none());
    // Headless Sway has no keyboard until the private virtual seat is present.
    let root = std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap())
        .join("application-peer");
    let mut peer = Keyboard(
        Command::new("/usr/bin/python3")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/wayland_native_peer.py"
            ))
            .arg(root)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut ready = String::new();
    BufReader::new(peer.0.stdout.take().unwrap())
        .read_line(&mut ready)
        .unwrap();
    assert_eq!(ready.trim(), "ready");
    let mut c = Client::connect_application(Duration::from_secs(3)).unwrap();
    let id = c
        .create_toplevel("HexTk application", "org.hexface.Probe", [400, 240])
        .unwrap();
    let mut ticket = None;
    let mut focused = false;
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        for e in c.poll().unwrap() {
            match e {
                Event::Configure(t) if t.surface == id && c.is_current(&t) => {
                    let [w, h] = t.geometry.pixels;
                    c.present(&t, &vec![0xff32649a; (w * h) as usize]).unwrap();
                    ticket = Some(t);
                }
                Event::Input(InputEvent::Focus {
                    surface: Some(s), ..
                }) if s == id => focused = true,
                _ => (),
            }
        }
        if ticket.is_some() && focused {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(focused);
    c.retire_surface(id).unwrap();
    assert!(!c.is_current(&ticket.unwrap()));
    c.shutdown();
}

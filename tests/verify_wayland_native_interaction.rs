//! Module: hex_toolkit.tests.verify_wayland_native_interaction
//! Purpose: Qualify native popup constraints, keyboard focus and independent client clipboard FD I/O.
//! Created: 2026-12-11
//! Architecture: Explicit private Sway owns two outputs and virtual input; a separate Python
//! client supplies the second surface, seat events and clipboard peer without using this SDK.
use hex_toolkit::wayland::{
    Client, Configure, Event,
    data_device::Offer,
    input::{InputEvent, InputReceipt},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader},
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
struct Peer {
    root: PathBuf,
    child: Child,
    sequence: u64,
}

impl Peer {
    fn new() -> Self {
        assert_eq!(std::env::var("HEXTK_WAYLAND_PRIVATE").as_deref(), Ok("1"));
        assert!(std::env::var_os("DISPLAY").is_none());
        let root = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap())
            .join(format!("peer-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let mut child = Command::new("/usr/bin/python3")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/wayland_native_peer.py"
            ))
            .arg(&root)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        assert_eq!(line.trim(), "ready");
        Self {
            root,
            child,
            sequence: 0,
        }
    }

    fn command(&mut self, mut value: Value) {
        self.sequence += 1;
        value["sequence"] = json!(self.sequence);
        let path = self.root.join("command.tmp");
        std::fs::write(&path, serde_json::to_vec(&value).unwrap()).unwrap();
        std::fs::rename(path, self.root.join("command.json")).unwrap();
    }

    fn status(&self) -> Value {
        serde_json::from_slice(&std::fs::read(self.root.join("status.json")).unwrap()).unwrap()
    }

    fn until<T>(
        &self,
        c: &mut Client,
        mut predicate: impl FnMut(&mut Client, Event) -> Option<T>,
    ) -> T {
        let until = Instant::now() + Duration::from_secs(4);
        loop {
            for e in c.poll().unwrap() {
                if let Some(result) = predicate(c, e) {
                    return result;
                }
            }
            assert!(
                Instant::now() < until,
                "native compositor event timeout; {:?}",
                self.status()
            );
        }
    }

    fn configure(&self, c: &mut Client, surface: u32) -> Configure {
        self.until(c, |_, e| {
            if let Event::Configure(t) = e {
                (t.surface == surface).then_some(t)
            } else {
                None
            }
        })
    }

    fn press(&mut self, c: &mut Client, position: [u32; 2]) -> InputReceipt {
        self.command(json!({"op":"press","x":position[0],"y":position[1]}));
        self.until(c, |_, e| {
            if let Event::Input(InputEvent::Button {
                pressed: true,
                receipt,
                ..
            }) = e
            {
                receipt
            } else {
                None
            }
        })
    }

    fn sync(&self, c: &mut Client) {
        let until = Instant::now() + Duration::from_secs(4);
        loop {
            c.poll().unwrap();
            if self.status()["command"] == self.sequence {
                return;
            }
            assert!(Instant::now() < until);
        }
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
#[ignore = "requires explicitly provisioned private Sway with virtual-input protocols"]
fn native_compositor_qualifies_popup_grabs_keys_and_bidirectional_independent_clipboard() {
    let mut peer = Peer::new();
    let mut c = Client::connect_environment(Duration::from_secs(2)).unwrap();
    let output = c
        .outputs()
        .into_iter()
        .find(|o| o.name == "HEADLESS-1")
        .unwrap();
    let surface = c.create_background(output.global).unwrap();
    let ticket = peer.configure(&mut c, surface);
    c.interactive_surface(surface).unwrap();
    c.present(
        &ticket,
        &vec![0xff5a284a; ticket.geometry.pixels.iter().map(|n| *n as usize).product()],
    )
    .unwrap();
    let grant = peer.press(&mut c, [635, 315]);
    assert_eq!(grant.surface(), surface);
    let ticket = c.configured(surface).unwrap();
    let popup = c
        .create_popup(&ticket, &grant, [630, 310, 1, 1], [180, 96])
        .unwrap();
    let configured = peer.configure(&mut c, popup);
    let placement = c.popup(popup).unwrap();
    assert!(placement.position[0] >= 0 && placement.position[1] >= 0);
    assert!(placement.position[0] + placement.logical[0] as i32 <= 640);
    assert!(placement.position[1] + placement.logical[1] as i32 <= 320);
    c.present(
        &configured,
        &vec![
            0xffd8e9f5;
            configured
                .geometry
                .pixels
                .iter()
                .map(|n| *n as usize)
                .product()
        ],
    )
    .unwrap();
    peer.command(json!({"op":"release","x":635,"y":315}));
    peer.sync(&mut c);
    let configured = c.configured(popup).unwrap();
    let child = c
        .create_submenu(&configured, [170, 60, 1, 1], [160, 96])
        .unwrap();
    let child_ticket = peer.configure(&mut c, child);
    c.present(
        &child_ticket,
        &vec![
            0xffe8eee0;
            child_ticket
                .geometry
                .pixels
                .iter()
                .map(|n| *n as usize)
                .product()
        ],
    )
    .unwrap();
    peer.command(json!({"op":"key","key":1}));
    peer.until(&mut c, |c, e| {
        if let Event::Input(InputEvent::Key {
            symbol,
            pressed: true,
            surface: focus,
            ..
        }) = e
        {
            assert_eq!(symbol.as_deref(), Some("Escape"));
            // A layer-shell compositor may retain keyboard focus on the parent layer.
            // Dispatch must follow the active seat menu rather than invent popup focus.
            assert!(focus == surface || focus == popup || focus == child);
            assert!(c.seats().iter().any(|s| s.keyboard_focus == Some(focus)));
            Some(())
        } else {
            None
        }
    });
    c.retire_surface(popup).unwrap();
    assert!(c.popup(child).is_none());
    assert!(!c.is_current(&child_ticket));
    // Publish from the Rust client, consume with an independent raw-protocol client.
    let grant = peer.press(&mut c, [25, 25]);
    let bytes = b"copy\nfile:///tmp/a%20literal\nfile:///tmp/%24name\n".to_vec();
    c.set_selection(
        &grant,
        BTreeMap::from([
            ("x-special/gnome-copied-files".into(), bytes.clone()),
            (
                "text/uri-list".into(),
                b"file:///tmp/a%20literal\r\n".to_vec(),
            ),
        ]),
    )
    .unwrap();
    peer.command(json!({"op":"release"}));
    peer.sync(&mut c);
    peer.command(
        json!({"op":"press","output":"HEADLESS-2","x":20,"y":20,"width":534,"height":400}),
    );
    peer.sync(&mut c);
    let until = Instant::now() + Duration::from_secs(4);
    loop {
        c.poll().unwrap();
        if peer.status()["selection"].as_u64().unwrap_or(0) != 0 {
            break;
        }
        assert!(Instant::now() < until);
    }
    peer.command(json!({"op":"receive","mime":"x-special/gnome-copied-files"}));
    let until = Instant::now() + Duration::from_secs(4);
    loop {
        c.poll().unwrap();
        if peer.status()["received"].is_string() {
            break;
        }
        assert!(Instant::now() < until);
    }
    // Compare the actual decoded payload rather than the client's own renderer/state.
    let encoded = peer.status()["received"].as_str().unwrap().to_owned();
    let decoded = Command::new("/usr/bin/python3")
        .args([
            "-c",
            "import base64,sys;sys.stdout.buffer.write(base64.b64decode(sys.argv[1]))",
            &encoded,
        ])
        .output()
        .unwrap();
    assert_eq!(decoded.stdout, bytes);
    // Replace owner using the independent client, return focus and read native cut data in Rust.
    peer.command(json!({"op":"selection","mimes":["x-special/gnome-copied-files","text/uri-list"],"bytes":"cut\nfile:///tmp/native-peer%20item\n"}));
    peer.sync(&mut c);
    peer.command(json!({"op":"release","output":"HEADLESS-2","width":534,"height":400}));
    peer.sync(&mut c);
    let previous = c
        .seats()
        .first()
        .and_then(|seat| c.selection_offer(seat.id))
        .map(|o| o.receipt);
    let grant = peer.press(&mut c, [25, 25]);
    let until = Instant::now() + Duration::from_secs(4);
    let offer: Offer = loop {
        c.poll().unwrap();
        if let Some(offer) = c.selection_offer(grant.seat()) {
            if previous.as_ref() != Some(&offer.receipt) && c.offer_current(&offer.receipt) {
                break offer;
            }
        }
        assert!(
            Instant::now() < until,
            "native selection owner was not replaced"
        );
    };
    let mut transfer = c
        .receive_offer(&offer.receipt, "x-special/gnome-copied-files")
        .unwrap();
    let until = Instant::now() + Duration::from_secs(4);
    loop {
        c.poll().unwrap();
        if let Some(data) = transfer.poll(&c).unwrap() {
            assert_eq!(data, b"cut\nfile:///tmp/native-peer%20item\n");
            break;
        }
        assert!(Instant::now() < until);
    }
    peer.command(json!({"op":"release"}));
    peer.sync(&mut c);
    c.shutdown();
}

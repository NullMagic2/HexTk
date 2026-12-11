//! Module: hex_toolkit.tests.verify_wayland_interaction
//! Purpose: Qualify seat receipts, native popup grabs and cancellable data streams independently.
//! Created: 2026-12-11
//! Architecture: A disposable wire peer drives multiple seats, keymaps and descriptor ownership;
//! no X11 display, host pointer, clipboard or real files are changed.
use hex_toolkit::wayland::{
    Client, Configure, Event,
    data_device::{COPY, DataEvent, Offer},
    input::{InputEvent, InputReceipt, Keymap},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::PathBuf,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
struct Fixture {
    root: PathBuf,
    child: Child,
    sequence: u64,
}

impl Fixture {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "hextk-interaction-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        let mut child = Command::new("/usr/bin/python3")
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/tests/wayland_interaction_fixture.py"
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

    fn client(&self) -> Client {
        Client::from_stream(
            UnixStream::connect(self.root.join("wayland-test")).unwrap(),
            self.root.clone(),
            Duration::from_secs(2),
        )
        .unwrap()
    }

    fn command(&mut self, mut value: Value) {
        self.sequence += 1;
        value["sequence"] = json!(self.sequence);
        let temp = self.root.join("command.tmp");
        let command = serde_json::to_string(&value).unwrap();
        std::fs::write(&temp, &command).unwrap();
        std::fs::rename(temp, self.root.join("command.json")).unwrap();
        let until = Instant::now() + Duration::from_secs(2);
        while std::fs::read_to_string(self.root.join("command.ack"))
            .ok()
            .as_deref()
            != Some(&command)
        {
            assert!(
                Instant::now() < until,
                "fixture command acknowledgment timeout"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn trace(&self) -> Value {
        serde_json::from_slice(&std::fs::read(self.root.join("trace.json")).unwrap()).unwrap()
    }

    fn until<T>(
        &self,
        c: &mut Client,
        mut predicate: impl FnMut(&mut Client, Event) -> Option<T>,
    ) -> T {
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            for e in c.poll().unwrap() {
                if let Some(result) = predicate(c, e) {
                    return result;
                }
            }
            assert!(Instant::now() < until, "private compositor event timeout");
        }
    }

    fn pump(&self, client: &mut Client) -> Vec<Event> {
        let mut events = vec![];
        for _ in 0..3 {
            events.extend(client.poll().unwrap());
        }
        events
    }

    fn wait_trace(&self, client: &mut Client, predicate: impl Fn(&Value) -> bool) {
        let until = Instant::now() + Duration::from_secs(2);
        loop {
            client.poll().unwrap();
            if predicate(&self.trace()) {
                return;
            }
            assert!(Instant::now() < until, "private request trace timeout");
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

    fn root(&self, c: &mut Client) -> Configure {
        let surface = c.create_background(20).unwrap();
        let ticket = self.configure(c, surface);
        c.interactive_surface(surface).unwrap();
        ticket
    }

    fn press(&mut self, c: &mut Client, surface: u32, seat: u32) -> InputReceipt {
        self.command(json!({"op":"press","surface":surface,"seat":seat}));
        self.until(c, |_, e| {
            if let Event::Input(InputEvent::Button {
                receipt: Some(r), ..
            }) = e
            {
                Some(r)
            } else {
                None
            }
        })
    }

    fn selection(&mut self, c: &mut Client, value: Value) -> Offer {
        self.command(value);
        self.until(c, |_, e| match e {
            Event::Data(DataEvent::Selection { offer: Some(o), .. })
            | Event::Data(DataEvent::DragEnter { offer: Some(o), .. }) => Some(o),
            _ => None,
        })
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn resolved_keymaps_preserve_layout_and_unresolved_maps_are_unavailable() {
    let source=b"xkb_keymap { xkb_keycodes { <AC01> = 38; }; xkb_symbols { key <AC01> { symbols[Group1] = [ q, Q ], symbols[Group2] = [ a, A ] }; }; };\0";
    let map = Keymap::parse(source).unwrap();
    assert_eq!(map.symbol(30, 0, 0).as_deref(), Some("q"));
    assert_eq!(map.symbol(30, 0, 1).as_deref(), Some("Q"));
    assert_eq!(map.symbol(30, 1, 0).as_deref(), Some("a"));
    assert_eq!(map.symbol(30, 0, 2).as_deref(), Some("Q"));
    assert_eq!(map.symbol(30, 0, 3).as_deref(), Some("q"));
    assert_eq!(map.symbol(99, 0, 0), None);
    assert!(Keymap::parse(b"xkb_keymap { include \"us\"; };").is_err());
    assert!(Keymap::parse(&vec![b'x'; 1024 * 1024 + 1]).is_err());
}

#[test]
fn current_seat_grabs_place_nested_popups_and_dismiss_children_before_parents() {
    let mut f = Fixture::new();
    let mut c = f.client();
    let root = f.root(&mut c);
    let first = f.press(&mut c, root.surface, 31);
    assert!(c.input_current(&first));
    let other = f.press(&mut c, root.surface, 32);
    assert!(c.input_current(&first));
    assert!(c.input_current(&other));
    assert!(
        c.create_popup(&root, &first, [640, 0, 1, 1], [180, 96])
            .is_err()
    );
    let popup = c
        .create_popup(&root, &first, [620, 300, 1, 1], [180, 96])
        .unwrap();
    assert!(
        c.create_popup(&root, &first, [0, 0, 1, 1], [180, 96])
            .is_err()
    );
    let configured = f.configure(&mut c, popup);
    assert_eq!(configured.geometry.logical, [180, 96]);
    assert_eq!(c.popup(popup).unwrap().position, [600, 290]);
    let submenu = c
        .create_submenu(&configured, [170, 30, 1, 1], [180, 96])
        .unwrap();
    f.configure(&mut c, submenu);
    assert!(
        c.create_submenu(&configured, [0, 0, 1, 1], [180, 96])
            .is_err()
    );
    f.command(json!({"op":"dismiss","surface":popup}));
    f.until(&mut c, |_, e| {
        matches!(e,Event::Input(InputEvent::PopupDone(id))if id==popup).then_some(())
    });
    assert!(c.popup(popup).is_none());
    assert!(c.popup(submenu).is_none());
    assert!(!c.is_current(&configured));
    f.command(json!({"op":"late-configure","surface":popup}));
    f.pump(&mut c);
    assert!(
        !f.trace()
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["interface"] == "xdg_surface" && v["opcode"] == 4 && v["words"][0] == 777)
    );
    assert!(
        c.create_submenu(&configured, [0, 0, 1, 1], [180, 96])
            .is_err()
    );
    f.command(json!({"op":"leave","surface":root.surface,"seat":31}));
    f.until(&mut c, |_, e| {
        matches!(e, Event::Input(InputEvent::Leave { seat: 31, .. })).then_some(())
    });
    assert!(!c.input_current(&first));
    f.command(json!({"op":"remove","global":32}));
    f.until(&mut c, |_, e| {
        matches!(e, Event::Input(InputEvent::Removed(32))).then_some(())
    });
    assert!(!c.input_current(&other));
    let trace = f.trace();
    assert!(
        trace
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["interface"] == "popup" && v["opcode"] == 1)
    );
}

#[test]
fn key_focus_uses_compositor_map_and_keyboard_serial_cannot_start_native_drag() {
    let mut f = Fixture::new();
    let mut c = f.client();
    let root = f.root(&mut c);
    f.command(json!({"op":"key","surface":root.surface,"key":30,"mods":1}));
    let receipt = f.until(&mut c, |_, e| {
        if let Event::Input(InputEvent::Key {
            symbol, receipt, ..
        }) = e
        {
            assert_eq!(symbol.as_deref(), Some("A"));
            receipt
        } else {
            None
        }
    });
    assert!(
        c.start_drag(
            &receipt,
            BTreeMap::from([("text/uri-list".into(), b"file:///tmp/a".to_vec())])
        )
        .is_err()
    );
    f.command(json!({"op":"focus-out","surface":root.surface}));
    f.until(&mut c, |_, e| {
        matches!(e, Event::Input(InputEvent::Focus { surface: None, .. })).then_some(())
    });
    assert!(!c.input_current(&receipt));
}

#[test]
fn data_offers_cancel_on_replacement_and_finish_only_after_explicit_drop_completion() {
    let mut f = Fixture::new();
    let mut c = f.client();
    let root = f.root(&mut c);
    let first = f.selection(&mut c, json!({"op":"selection"}));
    let mut pending = c.receive_offer(&first.receipt, "text/uri-list").unwrap();
    assert!(pending.poll(&c).unwrap().is_none());
    let second = f.selection(
        &mut c,
        json!({"op":"selection","bytes":"copy\nfile:///tmp/replacement\n"}),
    );
    assert!(!c.offer_current(&first.receipt));
    assert!(pending.poll(&c).is_err());
    let mut transfer = c.receive_offer(&second.receipt, "text/uri-list").unwrap();
    f.command(json!({"op":"flush"}));
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        c.poll().unwrap();
        if let Some(bytes) = transfer.poll(&c).unwrap() {
            assert_eq!(bytes, b"copy\nfile:///tmp/replacement\n");
            break;
        }
        assert!(Instant::now() < until);
    }
    assert!(transfer.poll(&c).is_err());
    let drag = f.selection(&mut c, json!({"op":"drag","surface":root.surface}));
    assert!(c.receive_offer(&drag.receipt, "text/uri-list").is_err());
    assert!(c.finish_drop(&drag.receipt).is_err());
    c.accept_drag(&drag.receipt, "text/uri-list", COPY).unwrap();
    f.command(json!({"op":"drop"}));
    let dropped = f.until(&mut c, |_, e| {
        if let Event::Data(DataEvent::Drop(o)) = e {
            Some(o)
        } else {
            None
        }
    });
    let mut transfer = c.receive_offer(&dropped.receipt, "text/uri-list").unwrap();
    // Receipt admission is not operation completion: no finish request before the caller opts in.
    c.poll().unwrap();
    assert!(
        !f.trace()
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["finished"].is_number())
    );
    transfer.cancel();
    c.cancel_offer(&dropped.receipt).unwrap();
    assert!(c.finish_drop(&dropped.receipt).is_err());
}

#[test]
fn native_source_writes_owned_payloads_and_cancellation_retires_source_lifetimes() {
    let mut f = Fixture::new();
    let mut c = f.client();
    let root = f.root(&mut c);
    let receipt = f.press(&mut c, root.surface, 31);
    let source = c
        .set_selection(
            &receipt,
            BTreeMap::from([(
                "text/uri-list".into(),
                b"file:///tmp/native%20item\r\n".to_vec(),
            )]),
        )
        .unwrap();
    f.command(json!({"op":"source-send","source":source}));
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        c.poll().unwrap();
        if f.trace()
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["sent"] == source && v["bytes"] == "file:///tmp/native%20item\r\n")
        {
            break;
        }
        assert!(Instant::now() < until);
    }
    f.command(json!({"op":"source-cancel","source":source}));
    f.until(&mut c, |_, e| {
        matches!(e,Event::Data(DataEvent::SourceCancelled(id))if id==source).then_some(())
    });
}

#[test]
fn releasing_the_implicit_button_grab_ends_drag_authority_without_losing_popup_grants() {
    let mut f = Fixture::new();
    let mut c = f.client();
    let root = f.root(&mut c);
    let press = f.press(&mut c, root.surface, 31);
    f.command(json!({"op":"release","surface":root.surface,"seat":31}));
    f.until(&mut c, |_, e| {
        matches!(e, Event::Input(InputEvent::Button { pressed: false, .. })).then_some(())
    });
    assert!(c.input_current(&press));
    assert!(
        c.start_drag(
            &press,
            BTreeMap::from([("text/uri-list".into(), b"file:///tmp/native".to_vec())])
        )
        .is_err()
    );
    let popup = c
        .create_popup(&root, &press, [0, 0, 1, 1], [180, 96])
        .unwrap();
    f.configure(&mut c, popup);
}

#[test]
fn retired_capability_proxies_cannot_change_the_new_seat_focus_or_keymap() {
    let mut f = Fixture::new();
    let mut c = f.client();
    let root = f.root(&mut c);
    let old = f.press(&mut c, root.surface, 31);
    f.command(json!({"op":"capabilities","seat":31,"caps":0}));
    f.until(&mut c,|_,e|matches!(e,Event::Input(InputEvent::Seat(ref seat))if seat.id==31&&!seat.pointer&&!seat.keyboard).then_some(()));
    assert!(!c.input_current(&old));
    f.command(json!({"op":"capabilities","seat":31,"caps":3}));
    f.until(&mut c, |_, e| {
        matches!(e,Event::Input(InputEvent::Seat(ref seat))if seat.id==31&&seat.keymap_ready)
            .then_some(())
    });
    let current = f.press(&mut c, root.surface, 31);
    f.command(json!({"op":"late-proxies","seat":31,"surface":root.surface}));
    let events = f.pump(&mut c);
    assert!(c.input_current(&current));
    assert!(!events.iter().any(|e| matches!(
        e,
        Event::Input(InputEvent::Button { .. } | InputEvent::Seat(_))
    )));
}

#[test]
fn a_removed_seats_queued_keymap_fd_does_not_steal_a_later_source_send_fd() {
    let mut f = Fixture::new();
    let mut c = f.client();
    let root = f.root(&mut c);
    let receipt = f.press(&mut c, root.surface, 31);
    let source = c
        .set_selection(
            &receipt,
            BTreeMap::from([("text/uri-list".into(), b"file:///tmp/fd-owner\r\n".to_vec())]),
        )
        .unwrap();
    f.command(json!({"op":"remove","global":32}));
    f.until(&mut c, |_, e| {
        matches!(e, Event::Input(InputEvent::Removed(32))).then_some(())
    });
    f.wait_trace(&mut c, |trace| {
        trace
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["interface"] == "wl_seat" && v["opcode"] == 3)
    });
    f.command(json!({"op":"late-keymap","seat":32}));
    f.command(json!({"op":"source-send","source":source}));
    f.wait_trace(&mut c, |trace| {
        trace
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["sent"] == source && v["bytes"] == "file:///tmp/fd-owner\r\n")
    });
}

#[test]
fn server_offer_id_reuse_and_connection_nonces_never_revive_retired_authority() {
    let mut first = Fixture::new();
    let mut one = first.client();
    let root = first.root(&mut one);
    let input = first.press(&mut one, root.surface, 31);
    let old = first.selection(&mut one, json!({"op":"selection"}));
    one.cancel_offer(&old.receipt).unwrap();
    first.wait_trace(&mut one, |trace| {
        trace.as_array().unwrap().iter().any(|v| {
            v["object"] == old.receipt.identity()
                && v["interface"] == "wl_data_offer"
                && v["opcode"] == 2
        })
    });
    let reused = first.selection(
        &mut one,
        json!({"op":"selection","offer":old.receipt.identity()}),
    );
    assert_eq!(old.receipt.identity(), reused.receipt.identity());
    assert_ne!(old.receipt, reused.receipt);
    assert!(!one.offer_current(&old.receipt));
    assert!(one.offer_current(&reused.receipt));
    let mut second = Fixture::new();
    let mut two = second.client();
    second.root(&mut two);
    let own = second.selection(
        &mut two,
        json!({"op":"selection","offer":reused.receipt.identity()}),
    );
    assert!(two.offer_current(&own.receipt));
    assert!(!two.offer_current(&reused.receipt));
    assert!(two.receive_offer(&reused.receipt, "text/uri-list").is_err());
    assert!(
        two.set_selection(
            &input,
            BTreeMap::from([("text/plain".into(), b"cross-client".to_vec())])
        )
        .is_err()
    );
}

#[test]
fn retired_data_devices_cannot_replace_new_offers_and_owned_proxies_are_destroyed() {
    let mut f = Fixture::new();
    let mut c = f.client();
    let root = f.root(&mut c);
    let press = f.press(&mut c, root.surface, 31);
    let source = c
        .set_selection(
            &press,
            BTreeMap::from([("text/plain".into(), b"owned".to_vec())]),
        )
        .unwrap();
    let old = f.selection(&mut c, json!({"op":"selection"}));
    f.command(json!({"op":"remove","global":33}));
    let until = Instant::now() + Duration::from_secs(2);
    while c.data_supported() {
        c.poll().unwrap();
        assert!(Instant::now() < until);
    }
    assert!(!c.offer_current(&old.receipt));
    f.wait_trace(&mut c, |trace| {
        trace.as_array().unwrap().iter().any(|v| {
            v["object"] == source && v["interface"] == "wl_data_source" && v["opcode"] == 1
        })
    });
    f.command(json!({"op":"manager-add"}));
    let until = Instant::now() + Duration::from_secs(2);
    while !c.data_supported() {
        c.poll().unwrap();
        assert!(Instant::now() < until);
    }
    let current = f.selection(&mut c, json!({"op":"selection"}));
    assert!(c.offer_current(&current.receipt));
    f.command(json!({"op":"late-device","seat":31}));
    f.pump(&mut c);
    assert_eq!(c.selection_offer(31).unwrap().receipt, current.receipt);
    assert!(c.offer_current(&current.receipt));
    let trace = f.trace();
    assert!(
        trace
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["interface"] == "wl_data_device" && v["opcode"] == 2)
    );
}

#[test]
fn focus_and_target_lifetimes_gate_clipboard_and_drag_receipts() {
    let mut f = Fixture::new();
    let mut c = f.client();
    let root = f.root(&mut c);
    let selection = f.selection(&mut c, json!({"op":"selection"}));
    let mut transfer = c
        .receive_offer(&selection.receipt, "text/uri-list")
        .unwrap();
    f.command(json!({"op":"focus-out","surface":root.surface}));
    f.until(&mut c, |_, e| {
        matches!(e, Event::Input(InputEvent::Focus { surface: None, .. })).then_some(())
    });
    assert!(!c.offer_current(&selection.receipt));
    assert!(transfer.poll(&c).is_err());
    f.command(json!({"op":"focus-in","surface":root.surface}));
    f.pump(&mut c);
    assert!(c.offer_current(&selection.receipt));
    let drag = f.selection(&mut c, json!({"op":"drag","surface":root.surface}));
    assert!(c.offer_current(&drag.receipt));
    c.retire_surface(root.surface).unwrap();
    assert!(!c.offer_current(&drag.receipt));
    assert!(c.receive_offer(&drag.receipt, "text/uri-list").is_err());
}

#[test]
fn a_data_offer_from_another_seat_cannot_be_admitted_as_current_selection() {
    let mut f = Fixture::new();
    let mut c = f.client();
    f.root(&mut c);
    let offer = f.selection(&mut c, json!({"op":"selection","seat":31}));
    f.command(json!({"op":"foreign-selection","seat":32,"offer":offer.receipt.identity()}));
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        match c.poll() {
            Err(e) => {
                assert!(e.to_string().contains("foreign"));
                break;
            }
            Ok(_) => assert!(Instant::now() < until),
        }
    }
}

#[test]
fn compositor_data_offers_cannot_use_a_future_client_object_id() {
    let mut f = Fixture::new();
    let mut c = f.client();
    f.root(&mut c);
    f.command(json!({"op":"selection","offer":4096}));
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        match c.poll() {
            Err(error) => {
                assert!(error.to_string().contains("offer budget/id"));
                break;
            }
            Ok(_) => assert!(Instant::now() < until),
        }
    }
}

#[test]
fn a_native_drag_consumes_its_implicit_press_instead_of_replaying_it() {
    let mut f = Fixture::new();
    let mut c = f.client();
    let root = f.root(&mut c);
    let press = f.press(&mut c, root.surface, 31);
    let payload = BTreeMap::from([(
        "text/uri-list".into(),
        b"file:///tmp/native-drag\r\n".to_vec(),
    )]);
    c.start_drag(&press, payload.clone()).unwrap();
    assert!(c.start_drag(&press, payload).is_err());
    assert!(
        c.create_popup(&root, &press, [0, 0, 1, 1], [180, 96])
            .is_err()
    );
}

#[test]
fn a_drop_with_no_accepted_mime_cannot_issue_an_invalid_finish_request() {
    let mut f = Fixture::new();
    let mut c = f.client();
    let root = f.root(&mut c);
    let drag = f.selection(&mut c, json!({"op":"drag","surface":root.surface}));
    f.command(json!({"op":"drop"}));
    f.until(&mut c, |_, e| {
        matches!(e, Event::Data(DataEvent::Drop(_))).then_some(())
    });
    assert!(c.finish_drop(&drag.receipt).is_err());
    assert!(c.receive_offer(&drag.receipt, "text/uri-list").is_err());
    f.pump(&mut c);
    assert!(
        !f.trace()
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["finished"].is_number())
    );
    c.cancel_offer(&drag.receipt).unwrap();
}

#[test]
fn resolved_numeric_and_unicode_keysyms_use_the_same_semantic_sdk_names() {
    let named = Keymap::parse(b"xkb_keymap { xkb_keycodes { <ESC> = 9; <AC01> = 38; <EURO> = 40; }; xkb_symbols { key <ESC> { [ Escape ] }; key <AC01> { [ a, A ] }; key <EURO> { [ EuroSign ] }; }; };").unwrap();
    let numeric = Keymap::parse(b"xkb_keymap { xkb_keycodes { <ESC> = 9; <AC01> = 38; <EURO> = 40; <UNKNOWN> = 41; }; xkb_symbols { key <ESC> { [ 0xff1b ] }; key <AC01> { [ 0x61, 0x41 ] }; key <EURO> { [ U20AC ] }; key <UNKNOWN> { [ 0x12345678 ] }; }; };").unwrap();
    for (key, modifiers) in [(1, 0), (30, 0), (30, 1), (30, 2), (30, 3), (32, 0)] {
        assert_eq!(
            numeric.symbol(key, 0, modifiers),
            named.symbol(key, 0, modifiers)
        );
    }
    assert_eq!(numeric.symbol(1, 0, 0).as_deref(), Some("Escape"));
    assert_eq!(numeric.symbol(33, 0, 0).as_deref(), Some("0x12345678"));
}

#[test]
fn unsupported_unquoted_unicode_keymap_tokens_return_errors_without_panicking() {
    let source = "xkb_keymap { xkb_keycodes { <é> = 38; }; xkb_symbols { key <é> { [ a ] }; }; };";
    let result = std::panic::catch_unwind(|| Keymap::parse(source.as_bytes()));
    assert!(result.is_ok());
    assert!(result.unwrap().is_err());
    let quoted = "xkb_keymap \"é\" { /* Unicode é comment */ xkb_keycodes { <ESC> = 9; }; xkb_symbols { key <ESC> { [ Escape ] }; }; };";
    assert_eq!(
        Keymap::parse(quoted.as_bytes())
            .unwrap()
            .symbol(1, 0, 0)
            .as_deref(),
        Some("Escape")
    );
}

#[test]
fn oversized_peer_payload_is_cancelled_at_the_receive_bound_without_panicking() {
    let mut f = Fixture::new();
    let mut c = f.client();
    f.root(&mut c);
    let offer = f.selection(&mut c, json!({"op":"selection","bytes":"x".repeat(hex_toolkit::wayland::data_device::MAX_TRANSFER+1)}));
    let mut transfer = c.receive_offer(&offer.receipt, "text/uri-list").unwrap();
    f.command(json!({"op":"flush"}));
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        c.poll().unwrap();
        match transfer.poll(&c) {
            Err(error) => {
                assert!(error.to_string().contains("exceeds bounds"));
                break;
            }
            Ok(None) => assert!(
                Instant::now() < until,
                "peer payload did not reach receive bound"
            ),
            Ok(Some(_)) => panic!("oversized native data payload was accepted"),
        }
    }
    assert!(transfer.poll(&c).is_err());
}

#[test]
fn expired_input_receipts_cannot_create_popup_drag_or_selection_authority() {
    let mut f = Fixture::new();
    let mut c = f.client();
    let root = f.root(&mut c);
    let receipt = f.press(&mut c, root.surface, 31);
    std::thread::sleep(Duration::from_millis(2100));
    assert!(!c.input_current(&receipt));
    assert!(
        c.create_popup(&root, &receipt, [0, 0, 1, 1], [180, 96])
            .is_err()
    );
    let payload = BTreeMap::from([("text/uri-list".into(), b"file:///tmp/expired\r\n".to_vec())]);
    assert!(c.start_drag(&receipt, payload.clone()).is_err());
    assert!(c.set_selection(&receipt, payload).is_err());
}

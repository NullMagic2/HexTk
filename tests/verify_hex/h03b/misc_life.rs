//! Module: hex_toolkit.tests.verify_hex.h03b.misc_life
//! Purpose: Prove remaining lifecycles: image upload tokens across GC free, window destroy and
//! connection closure; select-all stages under reentrant focus loss; overwrite routing per
//! target kind; generic events at the exact suffix bound; selection timeout refusals.
//! Created: 2026-11-25
//! Architecture: Real Xvfb windows and readback for image paths, a fake server for framing,
//! and real Entry/Label widgets behind the X11 input adapter for text routing.

use crate::hex_h03_support::{FakeServer, GENERIC_EVENT_CODE};
use crate::hex_h03b_support::{connect, key, keymap, next_event, wait, window};
use hex_toolkit::Label;
use hex_toolkit::entry::{Entry, EntryProperty};
use hex_toolkit::geometry::{PixelDimensions, PixelRect};
use hex_toolkit::input::{InputError, InputTextAction};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::x11::{
    MAX_X11_SERVER_PAYLOAD_BYTES, X11Error, X11EventKind, X11EventMask, X11ImagePosition,
    X11ServerMessage, X11WindowGeometry,
};
use hex_toolkit::x11_input::{
    X11CoreTextRoutingOutcome, X11InputAdapter, X11InputError, X11SyntheticInputPolicy,
    X11WindowInputMetadata,
};
use hex_toolkit::x11_keyboard::{
    X11CoreTextPolicy, X11KeyReleaseDisposition, X11TextKeyboardMapper,
};
use hex_toolkit::x11_selection::{
    X11SelectionError, X11SelectionOperation, X11SelectionReply, X11SelectionSession,
    X11SelectionStoreTargets, X11SelectionWorker,
};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const ROOT: u32 = 0x0000_0999;
const RED: RgbaPixel = RgbaPixel::new(0xc0, 0x10, 0x20, 0xff);
const GREEN: RgbaPixel = RgbaPixel::new(0x10, 0xc0, 0x20, 0xff);
const CONTROL: u16 = 1 << 2;
const KEY_A: u8 = 10;
const EXTENSION_OPCODE: u8 = 140;

fn metadata() -> X11WindowInputMetadata {
    X11WindowInputMetadata {
        root: ROOT,
        eligible: true,
        event_bounds: PixelRect::new(0, 0, 100, 100).unwrap(),
        router_offset_x: 0,
        router_offset_y: 0,
        primary_button: 1,
        synthetic_input: X11SyntheticInputPolicy::Reject,
    }
}

fn visible_entry(text: &str) -> Entry {
    let entry = Entry::new(text).unwrap();
    entry.widget().set_visible(true).unwrap();
    entry
}

#[test]
fn image_uploads_refuse_freed_contexts_destroyed_windows_and_closed_connections() {
    let mut connection = connect();
    let target = window(&mut connection, X11EventMask::STRUCTURE);
    connection.map_window(target).unwrap();
    let mut errors = Vec::new();
    next_event(&mut connection, &mut errors, |event| {
        matches!(event.kind, X11EventKind::Map { .. })
    })
    .expect("mapped");
    let (context, _) = connection.create_graphics_context(target).unwrap();
    let mut surface = CpuSurface::new(PixelDimensions::new(4, 2).unwrap(), RED).unwrap();
    surface.fill_rect(PixelRect::new(2, 0, 2, 2).unwrap(), GREEN);
    for position in [
        X11ImagePosition { x: 0, y: 0 },
        X11ImagePosition { x: 6, y: 1 },
    ] {
        assert!(
            connection
                .upload_surface(target, context, &surface, position)
                .unwrap()
                .is_some()
        );
    }
    assert!(connection.synchronize().unwrap().errors.is_empty());
    let mut observer = connect();
    let peer = observer.peer_window(target.id()).unwrap();
    let readback = observer
        .read_image(
            peer,
            X11WindowGeometry {
                x: 6,
                y: 1,
                width: 4,
                height: 2,
            },
        )
        .unwrap();
    assert_eq!(
        (readback.pixel(0, 0), readback.pixel(3, 1)),
        (Some(RED), Some(GREEN)),
        "the reused scratch encodes the second upload exactly"
    );
    let (second_context, _) = connection.create_graphics_context(target).unwrap();
    connection.free_graphics_context(context).unwrap();
    assert!(matches!(
        connection.upload_surface(target, context, &surface, X11ImagePosition::default()),
        Err(X11Error::InvalidGraphicsContext)
    ));
    assert!(matches!(
        connection.free_graphics_context(context),
        Err(X11Error::InvalidGraphicsContext)
    ));
    let mut other = connect();
    let foreign_window = window(&mut other, X11EventMask::DEFAULT);
    let (foreign_context, _) = other.create_graphics_context(foreign_window).unwrap();
    assert!(matches!(
        connection.upload_surface(
            target,
            foreign_context,
            &surface,
            X11ImagePosition::default()
        ),
        Err(X11Error::InvalidGraphicsContext)
    ));
    connection.destroy_window(target).unwrap();
    assert!(matches!(
        connection.upload_surface(
            target,
            second_context,
            &surface,
            X11ImagePosition::default()
        ),
        Err(X11Error::InvalidWindow)
    ));
    let replacement = window(&mut connection, X11EventMask::DEFAULT);
    assert!(
        connection
            .upload_surface(
                replacement,
                second_context,
                &surface,
                X11ImagePosition::default()
            )
            .unwrap()
            .is_some(),
        "a context outlives the window it was created for"
    );
    assert!(connection.synchronize().unwrap().errors.is_empty());

    let (mut fake, server) = FakeServer::open();
    let fake_window = fake
        .create_window(
            crate::hex_h03_support::WINDOW_GEOMETRY,
            X11EventMask::DEFAULT,
        )
        .unwrap()
        .0;
    drop(server);
    let _ = fake.synchronize();
    assert!(fake.is_closed());
    assert!(matches!(
        fake.upload_surface(
            fake_window,
            second_context,
            &surface,
            X11ImagePosition::default()
        ),
        Err(X11Error::Closed)
    ));
    assert!(matches!(
        fake.create_graphics_context(fake_window),
        Err(X11Error::Closed)
    ));
}

#[test]
fn select_all_second_stage_rechecks_focus_after_a_reentrant_first_stage() {
    let mut connection = connect();
    let native = window(&mut connection, X11EventMask::DEFAULT);
    let adapter = X11InputAdapter::new();
    let id = adapter.register_window(native, metadata()).unwrap();
    let entry = visible_entry("hello");
    let target = adapter
        .register_entry(id, &entry, PixelRect::new(0, 0, 50, 20).unwrap())
        .unwrap();
    adapter.set_local_focus(id, Some(target)).unwrap();
    let rows: [&[u32]; 1] = [&[0x0061, 0x0041]];
    let mut mapper = X11TextKeyboardMapper::new(
        native,
        ROOT,
        keymap(KEY_A, 2, &rows),
        X11CoreTextPolicy::default(),
    )
    .unwrap();
    mapper.set_selection_shortcuts(true);
    let stroke = |mapper: &mut X11TextKeyboardMapper| {
        let outcome = adapter
            .route_with_text_keyboard(
                id,
                native,
                &key(native, ROOT, true, KEY_A, CONTROL),
                mapper,
                X11KeyReleaseDisposition::Genuine,
            )
            .unwrap();
        adapter
            .route_with_text_keyboard(
                id,
                native,
                &key(native, ROOT, false, KEY_A, CONTROL),
                mapper,
                X11KeyReleaseDisposition::Genuine,
            )
            .unwrap();
        outcome
    };
    assert_eq!(
        stroke(&mut mapper),
        X11CoreTextRoutingOutcome::Edited(Ok(()))
    );
    let bounds = entry.editable().get_selection_bounds();
    assert_eq!(
        (bounds.bounds.start, bounds.bounds.end, bounds.cursor),
        (0, 5, 5),
        "start minus one then end plus one, as GTK's select-all"
    );

    entry.editable().select_region(2, Some(2));
    let armed = Rc::new(Cell::new(true));
    let hook_adapter = adapter.clone();
    let hook_armed = Rc::clone(&armed);
    let handler = entry.connect_property_notify(move |notification| {
        if notification.property == EntryProperty::CursorPosition && hook_armed.replace(false) {
            hook_adapter.set_local_focus(id, None).unwrap();
        }
    });
    let outcome = stroke(&mut mapper);
    assert!(!armed.get(), "the first stage moved the cursor");
    assert_eq!(
        outcome,
        X11CoreTextRoutingOutcome::Edited(Err(InputError::FocusChanged)),
        "the second stage needs renewed focus"
    );
    let bounds = entry.editable().get_selection_bounds();
    assert_eq!(
        (bounds.selected, bounds.cursor),
        (false, 0),
        "only the first stage ran"
    );
    entry.disconnect_property_notify(handler);
    assert_eq!(adapter.focused(id).unwrap(), None);
    assert_eq!(
        stroke(&mut mapper),
        X11CoreTextRoutingOutcome::MappedWithoutCommand,
        "without focus no stage runs"
    );
    adapter.set_local_focus(id, Some(target)).unwrap();
    assert!(adapter.unregister_target(id, target).unwrap());
    assert_eq!(
        stroke(&mut mapper),
        X11CoreTextRoutingOutcome::MappedWithoutCommand,
        "an unregistered target loses focus before any stage"
    );
}

#[test]
fn overwrite_toggles_route_only_to_focused_entries_and_stop_after_destroy() {
    let mut connection = connect();
    let native = window(&mut connection, X11EventMask::DEFAULT);
    let adapter = X11InputAdapter::new();
    let id = adapter.register_window(native, metadata()).unwrap();
    let entry = visible_entry("abc");
    let entry_id = adapter
        .register_entry(id, &entry, PixelRect::new(0, 0, 50, 20).unwrap())
        .unwrap();
    let label = Label::new("label");
    label.widget().set_visible(true).unwrap();
    label.set_selectable(true).unwrap();
    let label_id = adapter
        .register_label(id, &label, PixelRect::new(0, 30, 50, 20).unwrap())
        .unwrap();
    let toggle = InputTextAction::ToggleOverwrite;
    assert!(matches!(
        adapter.text_action(id, native, entry_id, toggle),
        Err(X11InputError::Router(InputError::FocusChanged))
    ));
    assert!(!entry.overwrite_mode(), "an unfocused entry is not toggled");
    adapter.set_local_focus(id, Some(entry_id)).unwrap();
    adapter.text_action(id, native, entry_id, toggle).unwrap();
    assert!(entry.overwrite_mode());
    adapter
        .text_action(id, native, entry_id, InputTextAction::Commit("Z"))
        .unwrap();
    assert_eq!(
        entry.get_text().unwrap(),
        "Zbc",
        "overwrite replaces the next character"
    );
    adapter.text_action(id, native, entry_id, toggle).unwrap();
    assert!(!entry.overwrite_mode());
    adapter.set_local_focus(id, Some(label_id)).unwrap();
    assert!(
        adapter.text_action(id, native, label_id, toggle).is_err(),
        "a label has no overwrite action"
    );
    adapter
        .set_metadata(
            id,
            X11WindowInputMetadata {
                eligible: false,
                ..metadata()
            },
        )
        .unwrap();
    assert!(matches!(
        adapter.text_action(id, native, entry_id, toggle),
        Err(X11InputError::Router(InputError::UnavailableTarget))
    ));
    adapter.set_metadata(id, metadata()).unwrap();
    adapter.set_local_focus(id, Some(entry_id)).unwrap();
    entry.widget().destroy();
    assert!(adapter.text_action(id, native, entry_id, toggle).is_err());
    assert!(
        !entry.overwrite_mode(),
        "a destroyed entry is never toggled"
    );
}

#[test]
fn generic_events_at_the_exact_suffix_bound_keep_their_whole_payload() {
    let (mut connection, mut server) = FakeServer::open();
    let suffix = MAX_X11_SERVER_PAYLOAD_BYTES;
    let mut packet = vec![GENERIC_EVENT_CODE, EXTENSION_OPCODE, 1, 0];
    packet.extend(((suffix / 4) as u32).to_le_bytes());
    packet.extend(7u16.to_le_bytes());
    packet.resize(32, 0xab);
    packet.extend((0..suffix).map(|index| (index % 253) as u8));
    server.send(&packet);
    let message = connection.poll_message(Duration::from_secs(2)).unwrap();
    let Some(X11ServerMessage::Event(event)) = message else {
        panic!("expected the bounded generic event: {message:?}");
    };
    let X11EventKind::Generic(raw) = &event.kind else {
        panic!("not generic: {:?}", event.kind);
    };
    assert_eq!(raw.extension_opcode(), EXTENSION_OPCODE);
    assert_eq!(raw.event_type(), 7);
    assert_eq!(
        raw.header()[..],
        packet[..32],
        "the original header is kept"
    );
    assert_eq!(raw.additional().len(), suffix);
    assert_eq!(raw.additional()[suffix - 1], ((suffix - 1) % 253) as u8);
    assert!(
        !connection.is_closed(),
        "a payload at the bound is ordinary traffic"
    );
}

#[test]
fn selection_timeouts_beyond_the_clock_refuse_before_any_conversion() {
    let worker = X11SelectionWorker::with_factory(|| {
        let mut connection = connect();
        let window = window(&mut connection, X11EventMask::DEFAULT);
        X11SelectionSession::new(connection, window)
    })
    .unwrap();
    let atom = |name: &str| match wait(
        &mut worker
            .submit(X11SelectionOperation::InternAtom(
                crate::hex_h03b_support::atom_name(name),
            ))
            .unwrap(),
    ) {
        Ok(X11SelectionReply::Atom(atom)) => atom,
        other => panic!("unexpected {other:?}"),
    };
    let selection = atom("HEX_H03B_TIMEOUTS");
    let target = atom("UTF8_STRING");
    let mut read = worker
        .submit(X11SelectionOperation::Read {
            selection,
            target,
            time_ms: 0,
            timeout: Duration::MAX,
        })
        .unwrap();
    assert!(matches!(
        wait(&mut read),
        Err(X11SelectionError::Invalid(_))
    ));
    let mut store = worker
        .submit(X11SelectionOperation::Store {
            time_ms: 1,
            timeout: Duration::MAX,
            targets: X11SelectionStoreTargets::All,
        })
        .unwrap();
    assert!(matches!(
        wait(&mut store),
        Err(X11SelectionError::Invalid(_))
    ));
    let mut after = worker
        .submit(X11SelectionOperation::Read {
            selection,
            target,
            time_ms: 0,
            timeout: Duration::from_secs(1),
        })
        .unwrap();
    assert!(
        matches!(wait(&mut after), Err(X11SelectionError::Refused)),
        "an unowned selection is refused by the server after the refusals"
    );
}

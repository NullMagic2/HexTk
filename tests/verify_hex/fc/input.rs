//! Module: hex_toolkit.tests.verify_hex.fc.input
//! Purpose: Prove X11 input routing reports: key text routes keep the complete original event
//! and expected registration beside the edit, core text routes keep the mapper report and focus,
//! and owned-window TakeFocus offers keep timestamp validity, sequence and synthetic metadata.
//! Created: 2026-12-02
//! Architecture: Native window tokens come from one Xvfb connection; core events and keymaps are
//! synthesized exactly as the h03b input lifecycle tests do. No native focus is requested.

use crate::hex_h03b_support::{connect, key, keymap, window};
use hex_toolkit::PixelRect;
use hex_toolkit::entry::Entry;
use hex_toolkit::input::{InputError, InputTextAction};
use hex_toolkit::x11::{X11Event, X11EventKind, X11EventMask, X11InputEvent};
use hex_toolkit::x11_input::{
    X11CoreTextRoutingOutcome, X11CoreTextRoutingReport, X11InputAdapter, X11InputIgnoreReason,
    X11InputRoutingOutcome, X11KeyAction, X11SyntheticInputPolicy, X11TakeFocusOffer,
    X11TextRoutingOutcome, X11WindowInputMetadata,
};
use hex_toolkit::x11_keyboard::{
    X11CoreTextCommand, X11CoreTextPolicy, X11KeyReleaseDisposition, X11TextKeyboardMapper,
};

const ROOT: u32 = 0x0000_0666;
const KEY_RETURN: u8 = 10;
const KEY_A: u8 = 13;
const KEY_ROWS: [[u32; 2]; 4] = [[0xff0d, 0], [0xff09, 0xfe20], [0x0020, 0], [0x0061, 0x0041]];
const GENUINE: X11KeyReleaseDisposition = X11KeyReleaseDisposition::Genuine;
const OFFER_SEQUENCE: u16 = 41;

fn metadata(synthetic_input: X11SyntheticInputPolicy) -> X11WindowInputMetadata {
    X11WindowInputMetadata {
        root: ROOT,
        eligible: true,
        event_bounds: PixelRect::new(0, 0, 200, 100).unwrap(),
        router_offset_x: 0,
        router_offset_y: 0,
        primary_button: 1,
        synthetic_input,
    }
}

fn slot() -> PixelRect {
    PixelRect::new(10, 10, 60, 20).unwrap()
}

fn visible_entry() -> Entry {
    let entry = Entry::new("").unwrap();
    entry.widget().set_visible(true).unwrap();
    entry
}

fn ignore(_: &X11InputEvent) -> X11KeyAction {
    X11KeyAction::Ignore
}

#[test]
fn key_text_reports_keep_the_original_event_and_registration_beside_the_edit() {
    let mut connection = connect();
    let native = window(&mut connection, X11EventMask::DEFAULT);
    let adapter = X11InputAdapter::new();
    let id = adapter
        .register_window(native, metadata(X11SyntheticInputPolicy::Reject))
        .unwrap();
    let entry = visible_entry();
    let target = adapter.register_entry(id, &entry, slot()).unwrap();
    adapter.set_local_focus(id, Some(target)).unwrap();
    let commit = |_: &X11InputEvent| Some(InputTextAction::Commit("x"));

    let press = key(native, ROOT, true, KEY_A, 0);
    let report = adapter
        .route_key_text_report(id, native, &press, target, commit)
        .unwrap();
    assert_eq!(report.event, press, "the complete native event is kept");
    assert_eq!(report.expected, target);
    assert_eq!(report.outcome, X11TextRoutingOutcome::Routed(Ok(())));
    assert_eq!(entry.get_text().unwrap(), "x");

    let release = key(native, ROOT, false, KEY_A, 0);
    let report = adapter
        .route_key_text_report(id, native, &release, target, commit)
        .unwrap();
    assert_eq!(
        (report.event, report.outcome),
        (release, X11TextRoutingOutcome::NotKeyPress),
        "a release keeps its event and never edits"
    );
    let unmapped = adapter
        .route_key_text_report(id, native, &press, target, |_| None)
        .unwrap();
    assert_eq!(unmapped.outcome, X11TextRoutingOutcome::UnmappedKey);
    assert_eq!(unmapped.expected, target);
    let mut synthetic = press.clone();
    synthetic.synthetic = true;
    let refused = adapter
        .route_key_text_report(id, native, &synthetic, target, commit)
        .unwrap();
    assert_eq!(
        refused.outcome,
        X11TextRoutingOutcome::Ignored(X11InputIgnoreReason::SyntheticInput)
    );
    assert!(
        refused.event.synthetic,
        "the synthetic flag stays with the event"
    );
    assert_eq!(
        entry.get_text().unwrap(),
        "x",
        "no fallthrough edit happened"
    );
    assert_eq!(
        adapter.focused(id).unwrap(),
        Some(target),
        "no traversal happened"
    );
    adapter.set_local_focus(id, None).unwrap();
    let stale = adapter
        .route_key_text_report(id, native, &press, target, commit)
        .unwrap();
    assert_eq!(
        stale.outcome,
        X11TextRoutingOutcome::Routed(Err(InputError::FocusChanged))
    );
    assert_eq!(stale.expected, target, "the expected registration is kept");
}

#[test]
fn core_text_reports_keep_the_mapping_focus_and_event_beside_each_outcome() {
    let mut connection = connect();
    let native = window(&mut connection, X11EventMask::DEFAULT);
    let adapter = X11InputAdapter::new();
    let id = adapter
        .register_window(native, metadata(X11SyntheticInputPolicy::Reject))
        .unwrap();
    let entry = visible_entry();
    let target = adapter.register_entry(id, &entry, slot()).unwrap();
    adapter.set_local_focus(id, Some(target)).unwrap();
    let rows: Vec<&[u32]> = KEY_ROWS.iter().map(|row| row.as_slice()).collect();
    let mut mapper = X11TextKeyboardMapper::new(
        native,
        ROOT,
        keymap(KEY_RETURN, 2, &rows),
        X11CoreTextPolicy::default(),
    )
    .unwrap();
    let mut route = |event: &X11Event| -> X11CoreTextRoutingReport {
        adapter
            .route_with_text_keyboard_report(id, native, event, &mut mapper, GENUINE)
            .unwrap()
    };
    let press = key(native, ROOT, true, KEY_A, 0);
    let first = route(&press);
    assert_eq!(first.event, press);
    assert_eq!(first.focus, Some(target));
    assert_eq!(
        first.mapping,
        Some(Ok(Some(X11CoreTextCommand::Character('a'))))
    );
    assert_eq!(first.outcome, X11CoreTextRoutingOutcome::Edited(Ok(())));
    let held = route(&press);
    assert_eq!(
        held.mapping,
        Some(Ok(None)),
        "a held key maps to no command"
    );
    assert_eq!(
        held.outcome,
        X11CoreTextRoutingOutcome::MappedWithoutCommand
    );
    let release = key(native, ROOT, false, KEY_A, 0);
    let released = route(&release);
    assert_eq!(released.event, release);
    assert_eq!(
        released.mapping,
        Some(Ok(None)),
        "releases never repeat editing"
    );
    assert_eq!(
        released.outcome,
        X11CoreTextRoutingOutcome::MappedWithoutCommand
    );
    assert_eq!(entry.get_text().unwrap(), "a");

    let mut synthetic = press.clone();
    synthetic.synthetic = true;
    let refused = route(&synthetic);
    assert_eq!(
        (refused.focus, refused.mapping),
        (None, None),
        "gates refuse before the mapper runs"
    );
    assert_eq!(
        refused.outcome,
        X11CoreTextRoutingOutcome::Ignored(X11InputIgnoreReason::SyntheticInput)
    );
    let focus_out = X11Event {
        sequence: Some(9),
        synthetic: false,
        kind: X11EventKind::Focus {
            window: native.id(),
            focused: false,
            detail: 3,
            mode: 0,
        },
    };
    let observed = route(&focus_out);
    assert_eq!(observed.event, focus_out);
    assert_eq!(observed.mapping, None);
    assert!(matches!(
        observed.outcome,
        X11CoreTextRoutingOutcome::Observation(X11InputRoutingOutcome::Focus {
            focused: false,
            ..
        })
    ));
    let again = route(&press);
    assert_eq!(
        again.outcome,
        X11CoreTextRoutingOutcome::Edited(Ok(())),
        "genuine focus loss retired the held key"
    );
    assert_eq!(entry.get_text().unwrap(), "aa");
}

#[test]
fn take_focus_reports_keep_validity_sequence_and_synthetic_metadata_apart() {
    let mut connection = connect();
    let native = window(&mut connection, X11EventMask::DEFAULT);
    let foreign = window(&mut connection, X11EventMask::DEFAULT);
    let adapter = X11InputAdapter::new();
    let id = adapter
        .register_window(native, metadata(X11SyntheticInputPolicy::Reject))
        .unwrap();
    let offer = |target, time_ms, synthetic| X11Event {
        sequence: Some(OFFER_SEQUENCE),
        synthetic,
        kind: X11EventKind::TakeFocusRequested {
            window: target,
            time_ms,
        },
    };
    let report = adapter
        .route_event_report(id, native, &offer(native, 4_321, true), ignore)
        .unwrap();
    assert_eq!(
        report.outcome,
        X11InputRoutingOutcome::TakeFocusRequested { time_ms: 4_321 }
    );
    assert_eq!(
        report.take_focus,
        Some(X11TakeFocusOffer {
            time_ms: 4_321,
            timestamp_valid: true,
            sequence: Some(OFFER_SEQUENCE),
            synthetic: true,
        })
    );
    assert_eq!(report.event, offer(native, 4_321, true));
    let zero = adapter
        .route_event_report(id, native, &offer(native, 0, false), ignore)
        .unwrap();
    assert_eq!(
        zero.take_focus,
        Some(X11TakeFocusOffer {
            time_ms: 0,
            timestamp_valid: false,
            sequence: Some(OFFER_SEQUENCE),
            synthetic: false,
        }),
        "a zero time is kept and marked invalid"
    );
    let elsewhere = adapter
        .route_event_report(id, native, &offer(foreign, 5, false), ignore)
        .unwrap();
    assert_eq!(
        (elsewhere.outcome, elsewhere.take_focus),
        (
            X11InputRoutingOutcome::Ignored(X11InputIgnoreReason::OtherWindow),
            None
        ),
        "only the exact owned window yields an offer"
    );
    let close = X11Event {
        sequence: Some(OFFER_SEQUENCE),
        synthetic: false,
        kind: X11EventKind::CloseRequested {
            window: native,
            time_ms: 7,
        },
    };
    let closed = adapter
        .route_event_report(id, native, &close, ignore)
        .unwrap();
    assert_eq!(
        closed.take_focus, None,
        "close offers carry no focus metadata"
    );
    let press = key(native, ROOT, true, KEY_A, 0);
    let mapped = std::cell::Cell::new(0);
    let keyed = adapter
        .route_event_report(id, native, &press, |_| {
            mapped.set(mapped.get() + 1);
            X11KeyAction::Ignore
        })
        .unwrap();
    assert_eq!(keyed.take_focus, None);
    assert_eq!(mapped.get(), 1, "key mapping runs separately and once");
    assert_eq!(adapter.focused(id).unwrap(), None, "no offer grants focus");
    assert!(adapter.remove_window(id));
    assert!(
        adapter
            .route_event_report(id, native, &offer(native, 1, false), ignore)
            .is_err(),
        "a removed registration reports nothing"
    );
}

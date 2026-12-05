//! Module: hex_toolkit.tests.verify_hex.clip.entry
//! Purpose: Prove Entry display selection offers and the typed Entry paste read: checked
//! admission keeping a local weak token, once-owned collection, strict validation and apply.
//! Created: 2026-11-30
//! Architecture: Display snapshots come from real Entry widgets through their copy-clipboard
//! hook (and hand-edited copies for impossible states). Pastes read a test selection owned by
//! a raw Xvfb peer that answers with chosen type, format and bytes, directly or with INCR.

use crate::hex_clip_support::{
    Data, NATIVE_WAIT, SelectionPeer, answer_text, connect, hold_receive, put, run,
    send_incremental, session_worker, wait, wait_deleted, watch, worker_atom,
};
use crate::hex_h01_support::{counting_waker, poll_once};
use crate::hex_h03b_support::atom;
use hex_toolkit::entry::{Entry, EntryDisplayKind, EntryDisplaySnapshot, WeakEntry};
use hex_toolkit::x11::X11PropertyData;
use hex_toolkit::x11_selection::{
    MAX_X11_SELECTION_BYTES, X11_ENTRY_PASTE_MAX_BYTES, X11_SELECTION_QUEUE_LIMIT,
    X11EntryOfferError, X11EntryPasteInvalid, X11EntryPasteRequest, X11EntryPasteTarget,
    X11EntrySelectionOffer, X11SelectionCancel, X11SelectionCollectError, X11SelectionError,
    X11SelectionOperation, X11SelectionWorker,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::task::Poll;

const SELECTION: &str = "HEX_CLIP_ENTRY_SELECTION";
const HELD: &str = "HEX_CLIP_ENTRY_HELD";
const TEXT: &str = "UTF8_STRING";
const BULLET: char = '\u{25cf}';

/// The display snapshot an Entry hands its copy-clipboard hooks; the hook handles the copy.
fn copy_display(entry: &Entry) -> EntryDisplaySnapshot {
    let captured = Rc::new(RefCell::new(None));
    let sink = Rc::clone(&captured);
    let id = entry.connect_copy_clipboard(move |request| {
        *sink.borrow_mut() = Some(request.display.clone());
        true
    });
    entry.copy_clipboard().unwrap();
    assert!(entry.disconnect_copy_clipboard(id));
    captured.take().expect("copy hook ran")
}

fn paste_target(worker: &X11SelectionWorker) -> X11EntryPasteTarget {
    X11EntryPasteTarget {
        selection: worker_atom(worker, SELECTION),
        utf8_string: worker_atom(worker, TEXT),
        time_ms: 0,
        timeout: NATIVE_WAIT,
    }
}

/// Answer the next paste conversion with one typed property value.
fn answer(owner: &mut SelectionPeer, kind: &str, data: X11PropertyData) {
    let request = owner.next_request().expect("paste request");
    let requestor = owner
        .connection
        .peer_window(request.requestor_window)
        .unwrap();
    let property = owner
        .connection
        .observed_atom(request.property.unwrap())
        .unwrap();
    let kind = owner.atom(kind);
    owner
        .connection
        .change_peer_property(requestor, property, kind, &data)
        .unwrap();
    owner.notify(request, request.property);
}

fn append(weak: WeakEntry, text: String) -> String {
    let entry = weak.upgrade().expect("entry alive");
    let joined = entry.get_text().unwrap() + &text;
    entry.set_text(&joined).unwrap();
    joined
}

#[test]
fn entry_offers_convert_visible_selections_and_never_expose_masked_text() {
    let mut connection = connect();
    let utf8 = atom(&mut connection, TEXT);
    let entry = Entry::new("hello w\u{f6}rld").unwrap();
    entry.editable().select_region(6, None);
    let display = copy_display(&entry);
    let offer = X11EntrySelectionOffer::from_display(display.clone(), utf8).unwrap();
    assert_eq!(offer.text(), "w\u{f6}rld");
    assert_eq!(
        offer.offer().ready_targets()[0].data.bytes(),
        "w\u{f6}rld".as_bytes(),
        "exact original UTF-8 bytes"
    );
    assert_eq!(offer.source(), &display);
    entry.set_text("changed").unwrap();
    assert_eq!(offer.text(), "w\u{f6}rld", "the offer is immutable");

    entry.set_text("secret").unwrap();
    entry.set_visibility(false);
    entry.set_invisible_char(BULLET);
    entry.editable().select_region(1, Some(4));
    let masked = copy_display(&entry);
    match X11EntrySelectionOffer::from_display(masked.clone(), utf8) {
        Err(X11EntryOfferError::Obscured { masked }) => {
            assert_eq!(masked, BULLET.to_string().repeat(3), "GTK's PRIMARY masks")
        }
        other => panic!("obscured selection: {other:?}"),
    }
    let mut zero_mask = masked.clone();
    zero_mask.presentation.mask_character = '\0';
    assert!(matches!(
        X11EntrySelectionOffer::from_display(zero_mask, utf8),
        Err(X11EntryOfferError::Obscured { masked }) if masked == "***"
    ));
    let mut revealed = masked;
    revealed.kind = EntryDisplayKind::Text;
    assert!(
        matches!(
            X11EntrySelectionOffer::from_display(revealed, utf8),
            Err(X11EntryOfferError::Obscured { .. })
        ),
        "a hidden presentation refuses even when the snapshot kind says Text"
    );

    entry.set_visibility(true);
    entry.editable().select_region(2, Some(2));
    assert!(matches!(
        X11EntrySelectionOffer::from_display(copy_display(&entry), utf8),
        Err(X11EntryOfferError::Collapsed)
    ));
    let mut placeholder = display.clone();
    placeholder.kind = EntryDisplayKind::Placeholder;
    assert!(matches!(
        X11EntrySelectionOffer::from_display(placeholder, utf8),
        Err(X11EntryOfferError::Placeholder)
    ));
    let mut beyond = display.clone();
    beyond.cursor = 99;
    assert!(matches!(
        X11EntrySelectionOffer::from_display(beyond, utf8),
        Err(X11EntryOfferError::InvalidBounds)
    ));
    let mut huge = display;
    huge.text = "h".repeat(MAX_X11_SELECTION_BYTES + 1);
    huge.selection_anchor = 0;
    huge.cursor = MAX_X11_SELECTION_BYTES + 1;
    assert!(matches!(
        X11EntrySelectionOffer::from_display(huge, utf8),
        Err(X11EntryOfferError::Offer(X11SelectionError::Limit(_)))
    ));
}

#[test]
fn entry_paste_collects_without_editing_and_applies_a_valid_completion_once() {
    let worker = session_worker();
    let mut owner = SelectionPeer::open();
    owner.own(SELECTION);
    let entry = Entry::new("ab").unwrap();
    let target = paste_target(&worker);
    let request = X11EntryPasteRequest::new(target, entry.downgrade());
    assert!(matches!(
        request.operation(),
        X11SelectionOperation::Read { selection, target: read, time_ms: 0, timeout }
            if selection == target.selection && read == target.utf8_string
                && timeout == NATIVE_WAIT
    ));
    let mut future = request.submit(&worker).unwrap();
    let id = future.id();
    answer(
        &mut owner,
        TEXT,
        X11PropertyData::from_bytes(b"c\xc3\xa9".to_vec()).unwrap(),
    );
    let completion = wait(&mut future).unwrap();
    assert_eq!(completion.id, id);
    assert_eq!(completion.target, target);
    assert_eq!(entry.get_text().unwrap(), "ab", "collection never edits");
    assert_eq!(completion.validate().unwrap(), "c\u{e9}");
    assert_eq!(completion.text().unwrap(), "c\u{e9}");
    assert!(completion.diagnosis.is_clean());
    let (_, waker) = counting_waker();
    assert!(matches!(
        poll_once(&mut future, &waker),
        Poll::Ready(Err(X11SelectionCollectError::AlreadyCollected))
    ));
    let calls = Cell::new(0);
    let applied = completion
        .apply(|weak, text| {
            calls.set(calls.get() + 1);
            append(weak, text)
        })
        .unwrap_or_else(|_| panic!("valid paste applies"));
    assert_eq!((applied.as_str(), calls.get()), ("abc\u{e9}", 1));
    assert_eq!(entry.get_text().unwrap(), "abc\u{e9}");
}

#[test]
fn entry_paste_validation_keeps_the_token_and_native_value_unapplied() {
    let worker = session_worker();
    let mut owner = SelectionPeer::open();
    owner.own(SELECTION);
    let entry = Entry::new("keep").unwrap();
    let target = paste_target(&worker);
    let cases: [(&str, X11PropertyData); 4] = [
        (
            "STRING",
            X11PropertyData::from_bytes(b"latin".to_vec()).unwrap(),
        ),
        (TEXT, X11PropertyData::from_words(vec![7]).unwrap()),
        (
            TEXT,
            X11PropertyData::from_bytes(b"a\xffb".to_vec()).unwrap(),
        ),
        (
            TEXT,
            X11PropertyData::from_bytes(b"ab\0cd".to_vec()).unwrap(),
        ),
    ];
    let mut reasons = Vec::new();
    for (kind, data) in cases {
        let raw = data.encoded().to_vec();
        let mut future = X11EntryPasteRequest::new(target, entry.downgrade())
            .submit(&worker)
            .unwrap();
        answer(&mut owner, kind, data);
        let completion = wait(&mut future).unwrap();
        let unapplied = match completion.apply(|_, _| panic!("invalid paste applied")) {
            Err(unapplied) => unapplied,
            Ok(()) => unreachable!(),
        };
        assert_eq!(unapplied.completion.native.as_ref().unwrap().bytes, raw);
        assert!(
            unapplied.completion.token().upgrade().is_some(),
            "token returned"
        );
        reasons.push(unapplied.reason);
    }
    assert!(matches!(
        reasons[0],
        X11EntryPasteInvalid::PropertyType { actual } if actual == owner.atom("STRING").id()
    ));
    assert!(matches!(
        reasons[1],
        X11EntryPasteInvalid::Format { actual: 32 }
    ));
    assert!(matches!(
        reasons[2],
        X11EntryPasteInvalid::Utf8 { valid_up_to: 1 }
    ));
    assert!(matches!(
        reasons[3],
        X11EntryPasteInvalid::Nul { offset: 2 }
    ));

    let mut refused = X11EntryPasteRequest::new(target, entry.downgrade())
        .submit(&worker)
        .unwrap();
    let request = owner.next_request().unwrap();
    owner.notify(request, None);
    let completion = wait(&mut refused).unwrap();
    assert!(matches!(
        completion.validate(),
        Err(X11EntryPasteInvalid::Native(X11SelectionError::Refused))
    ));

    let oversized = vec![b'a'; X11_ENTRY_PASTE_MAX_BYTES + 1];
    let mut large = X11EntryPasteRequest::new(target, entry.downgrade())
        .submit(&worker)
        .unwrap();
    let request = owner.next_request().unwrap();
    let window = owner
        .connection
        .peer_window(request.requestor_window)
        .unwrap();
    watch(&mut owner, window);
    let property = request.property.unwrap();
    put(
        &mut owner,
        window,
        property,
        "INCR",
        Data::Words(vec![oversized.len() as u32]),
    );
    owner.notify(request, request.property);
    assert!(wait_deleted(&mut owner, window.id(), property));
    let chunks: Vec<&[u8]> = oversized.chunks(16_384).collect();
    send_incremental(&mut owner, window, property, TEXT, &chunks, true);
    let completion = wait(&mut large).unwrap();
    assert!(matches!(
        completion.validate(),
        Err(X11EntryPasteInvalid::TooLarge { bytes }) if bytes == oversized.len()
    ));
    assert_eq!(entry.get_text().unwrap(), "keep", "nothing was applied");
}

#[test]
fn entry_paste_admission_and_cancellation_keep_the_local_token() {
    let worker = session_worker();
    let target = paste_target(&worker);
    let entry = Entry::new("local").unwrap();
    let mut owner = SelectionPeer::open();
    owner.own(HELD);
    owner.own(SELECTION);
    let (mut held, event) = hold_receive(&worker, &mut owner, HELD);
    let queued = X11EntryPasteRequest::new(target, entry.downgrade())
        .submit(&worker)
        .unwrap();
    let dropped = X11EntryPasteRequest::new(target, entry.downgrade())
        .submit(&worker)
        .unwrap();
    drop(dropped);
    let mut fillers = Vec::new();
    for _ in 1..X11_SELECTION_QUEUE_LIMIT {
        fillers.push(
            X11EntryPasteRequest::new(target, entry.downgrade())
                .submit(&worker)
                .unwrap(),
        );
    }
    let rejected = X11EntryPasteRequest::new(target, entry.downgrade())
        .submit(&worker)
        .unwrap_err();
    assert!(matches!(rejected.error, X11SelectionError::Backpressure));
    assert!(matches!(
        rejected.operation,
        X11SelectionOperation::Read { target: read, .. } if read == target.utf8_string
    ));
    assert!(
        rejected.request.token.upgrade().is_some(),
        "the weak token comes back"
    );
    for filler in &fillers {
        assert_eq!(filler.cancel(), X11SelectionCancel::Cancelled);
    }
    assert_eq!(queued.cancel(), X11SelectionCancel::Cancelled);
    let mut queued = queued;
    let completion = wait(&mut queued).unwrap();
    assert!(matches!(
        completion.native,
        Err(X11SelectionError::Cancelled)
    ));
    let unapplied = completion
        .apply(|_, _| panic!("a cancelled paste applied"))
        .err()
        .expect("unapplied");
    assert!(matches!(
        unapplied.reason,
        X11EntryPasteInvalid::Native(X11SelectionError::Cancelled)
    ));

    let mut after = X11EntryPasteRequest::new(target, entry.downgrade())
        .submit(&worker)
        .unwrap();
    answer_text(&mut owner, event, b"held");
    wait(&mut held).unwrap();
    let request = owner.next_request().expect("next paste");
    assert_eq!(
        request.selection,
        owner.atom(SELECTION).id(),
        "the first paste the owner sees is the kept one"
    );
    assert_eq!(after.cancel(), X11SelectionCancel::Running);
    answer_text(&mut owner, request, b"!");
    let completion = wait(&mut after).unwrap();
    assert_eq!(completion.apply(append).ok().unwrap(), "local!");

    run(&worker, X11SelectionOperation::Close);
    let closed = X11EntryPasteRequest::new(target, entry.downgrade())
        .submit(&worker)
        .unwrap_err();
    assert!(matches!(closed.error, X11SelectionError::Closed));
    assert!(closed.request.token.upgrade().is_some());
}

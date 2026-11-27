//! Module: hex_toolkit.tests.verify_hex.b3.routes
//! Purpose: Prove NativeRoutes on standalone fake control workers: recipe validation against
//! fresh enum capabilities, observations bracketed by metadata checks, once-only futures, the
//! shared busy gate, changed card or element metadata, item qualification after the label read,
//! and selection outcomes for refused, indeterminate and read-only writes.
//! Created: 2026-11-25
//! Architecture: AudioDeviceWorkers own ReadWrite or ReadOnly fake control nodes of the hex3-b
//! card; FakeGates park one ELEM_INFO or ELEM_READ so metadata changes land between the
//! library's reads; a second fake card with the same index supplies a different identity.

use crate::fake_alsa::abi::{CTL_ELEM_INFO, CTL_ELEM_READ, CTL_ELEM_WRITE};
use crate::fake_alsa::harness::{assert_clean_process, block_on};
use crate::fake_alsa::{FakeCard, FakeCardIdentity, FakeFault, FakeRepeat, call_names};
use crate::hex_a3_support::{poll_once, poll_until};
use crate::hex_b3_support::{
    CARD, EIO, LINE_MODE, LOCKED_MODE, MASTER_VOLUME, SOURCE_MAP, SPEAKER_ITEMS, SPEAKER_MODE,
    UNMAPPED_ITEM, card, choices, control_worker, route_binding, worker_card, worker_info,
};
use hex_toolkit::{
    AudioControlOpenMode, AudioDeviceError, AudioDeviceWorker, AudioDeviceWorkerError,
    NativeRouteBinding, NativeRouteChoice, NativeRouteError, NativeRoutes, SoundMode,
};
use std::task::Poll;

const RENAMED_CARD: &str = "Renamed Fake Card";

fn routes(worker: &AudioDeviceWorker, name: &str, slot: usize) -> NativeRoutes {
    block_on(NativeRoutes::attach(
        worker.clone(),
        worker_card(worker),
        route_binding(worker_info(worker, name), slot),
    ))
    .expect("standalone routes")
}

fn choice(mode: SoundMode, item_index: u32) -> NativeRouteChoice {
    NativeRouteChoice { mode, item_index }
}

#[test]
fn route_recipes_need_an_active_writable_mixer_enum_and_unique_in_range_choices() {
    let card = card();
    let worker = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let speaker = worker_info(&worker, SPEAKER_MODE);
    let line = worker_info(&worker, LINE_MODE);
    let invalid = [
        NativeRouteBinding::new(worker_info(&worker, MASTER_VOLUME), 0, choices()),
        NativeRouteBinding::new(worker_info(&worker, SOURCE_MAP), 0, choices()),
        NativeRouteBinding::new(worker_info(&worker, LOCKED_MODE), 0, choices()),
        NativeRouteBinding::new(speaker.clone(), 1, choices()),
        NativeRouteBinding::new(speaker.clone(), 0, Vec::new()),
        NativeRouteBinding::new(
            speaker.clone(),
            0,
            vec![choice(SoundMode::Stereo, 0), choice(SoundMode::Stereo, 1)],
        ),
        NativeRouteBinding::new(
            speaker.clone(),
            0,
            vec![
                choice(SoundMode::Stereo, 1),
                choice(SoundMode::Surround51, 1),
            ],
        ),
        NativeRouteBinding::new(
            speaker.clone(),
            0,
            vec![choice(SoundMode::Stereo, SPEAKER_ITEMS.len() as u32)],
        ),
    ];
    for refused in invalid {
        assert!(
            matches!(refused, Err(NativeRouteError::InvalidBinding)),
            "{refused:?}"
        );
    }
    let binding = NativeRouteBinding::new(line.clone(), 1, choices()).expect("second slot");
    assert_eq!((binding.slot(), binding.choices().len()), (1, 3));
    assert_eq!(binding.control_info(), &line);
    card.set_inactive(SPEAKER_MODE, true);
    let inactive = worker_info(&worker, SPEAKER_MODE);
    assert!(matches!(
        NativeRouteBinding::new(inactive, 0, choices()),
        Err(NativeRouteError::InvalidBinding)
    ));
    let stale = route_binding(speaker, 0);
    let attach = block_on(NativeRoutes::attach(
        worker.clone(),
        worker_card(&worker),
        stale.clone(),
    ));
    assert!(matches!(
        attach.map(drop).unwrap_err().cause,
        NativeRouteError::MetadataChanged
    ));
    card.remove_element(SPEAKER_MODE);
    let attach = block_on(NativeRoutes::attach(
        worker.clone(),
        worker_card(&worker),
        stale,
    ));
    assert!(matches!(
        attach.map(drop).unwrap_err().cause,
        NativeRouteError::Worker(AudioDeviceWorkerError::Device(
            AudioDeviceError::RemovedControl
        ))
    ));
    assert!(!call_names(&card.calls()).contains(&"ELEM_WRITE"));
    drop(worker);
    assert_clean_process();
}

#[test]
fn standalone_routes_bracket_reads_with_metadata_checks_and_futures_finish_once() {
    let card = card();
    let worker = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let routes = routes(&worker, LINE_MODE, 0);
    assert!(!routes.is_read_only() && !routes.is_baseline_invalidated());
    assert!(matches!(
        routes.observe_control_events(&Ok(hex_toolkit::AudioControlEventRead::WouldBlock)),
        Err(NativeRouteError::EventSourceUnavailable)
    ));
    card.set_values(LINE_MODE, &[2, i64::from(UNMAPPED_ITEM)]);
    card.clear_calls();
    let mut read = routes.read();
    let observation = block_on(&mut read).expect("observation");
    assert_eq!(observation.values, [2, UNMAPPED_ITEM]);
    assert_eq!(observation.mode, Some(SoundMode::Surround71));
    assert_eq!(
        call_names(&card.calls()),
        ["ELEM_INFO", "ELEM_INFO", "ELEM_READ", "ELEM_INFO"],
        "fresh metadata before and after the value read"
    );
    assert!(matches!(
        poll_once(&mut read),
        Poll::Ready(Err(failure)) if matches!(failure.cause, NativeRouteError::AlreadyTaken)
    ));

    let gate = card.gate(CTL_ELEM_READ, 0);
    let mut held = routes.read();
    assert!(poll_until(&mut held, || {}, |_| gate.is_held()));
    let clone = routes.clone();
    assert!(matches!(
        poll_once(&mut clone.select(SoundMode::Stereo)),
        Poll::Ready(Err(failure)) if matches!(failure.cause, NativeRouteError::Busy)
    ));
    assert!(matches!(
        poll_once(&mut clone.enumerated_item(0)),
        Poll::Ready(Err(failure)) if matches!(failure.cause, NativeRouteError::Busy)
    ));
    gate.release();
    assert!(block_on(&mut held).is_ok());
    assert!(
        block_on(clone.read()).is_ok(),
        "the gate reopens after completion"
    );

    let label = card.gate(CTL_ELEM_INFO, 3);
    let mut item = routes.enumerated_item(1);
    assert!(poll_until(&mut item, || {}, |_| label.is_held()));
    card.set_inactive(LINE_MODE, true);
    label.release();
    let failure = block_on(&mut item).expect_err("qualification after the label read");
    let NativeRouteError::EnumeratedItemQualification { item, source } = failure.cause else {
        panic!("item qualification failure");
    };
    assert_eq!((item.index(), item.name().as_ref()), (1, SPEAKER_ITEMS[1]));
    assert!(matches!(*source, NativeRouteError::MetadataChanged));
    assert!(matches!(
        block_on(routes.read()).unwrap_err().cause,
        NativeRouteError::MetadataChanged
    ));
    drop((routes, clone, worker));
    assert_clean_process();
}

#[test]
fn route_attachment_compares_cached_card_identity_and_selection_reports_write_outcomes() {
    let card = card();
    let worker = control_worker(&card, AudioControlOpenMode::ReadWrite);
    let renamed = FakeCard::new(CARD)
        .identity(FakeCardIdentity {
            name: RENAMED_CARD.to_owned(),
            ..FakeCardIdentity::default()
        })
        .build();
    let renamed_card = worker_card(&control_worker(&renamed, AudioControlOpenMode::ReadOnly));
    let attach = block_on(NativeRoutes::attach(
        worker.clone(),
        renamed_card,
        route_binding(worker_info(&worker, SPEAKER_MODE), 0),
    ));
    assert!(matches!(
        attach.map(drop).unwrap_err().cause,
        NativeRouteError::CardChanged
    ));
    let routes = routes(&worker, SPEAKER_MODE, 0);
    card.inject(CTL_ELEM_WRITE, FakeFault::ErrnoAfter(EIO), FakeRepeat::Once);
    let failure = block_on(routes.select(SoundMode::Surround71)).expect_err("indeterminate");
    assert!(matches!(
        failure.cause,
        NativeRouteError::Worker(AudioDeviceWorkerError::Device(
            AudioDeviceError::WriteIndeterminate {
                acknowledged: false,
                ..
            }
        ))
    ));
    assert_eq!(
        failure.indeterminate,
        Some(*routes.binding().control_info().id())
    );
    assert!(failure.confirmed.is_none());
    assert_eq!(card.values(SPEAKER_MODE), [2]);
    let selection = block_on(routes.select(SoundMode::Stereo)).expect("selection");
    assert!(selection.wrote_control && selection.matches_requested);

    let reader = control_worker(&card, AudioControlOpenMode::ReadOnly);
    let read_only = routes_of(&reader);
    card.clear_calls();
    let failure = block_on(read_only.select(SoundMode::Surround51)).expect_err("read-only node");
    assert!(matches!(
        failure.cause,
        NativeRouteError::Worker(AudioDeviceWorkerError::Device(
            AudioDeviceError::NotWritable
        ))
    ));
    assert!(
        failure.indeterminate.is_none(),
        "a refusal before dispatch is not uncertain"
    );
    assert!(!call_names(&card.calls()).contains(&"ELEM_WRITE"));
    assert_eq!(card.values(SPEAKER_MODE), [0]);
    drop((routes, read_only, reader, worker));
    assert_clean_process();
}

fn routes_of(worker: &AudioDeviceWorker) -> NativeRoutes {
    routes(worker, SPEAKER_MODE, 0)
}

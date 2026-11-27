//! Module: hex_toolkit.tests.verify_hex.b3.device_worker
//! Purpose: Prove the AudioDeviceWorker lifecycle for enumerated-item, channel-map TLV and
//! current-map requests on fake nodes: serialized one-at-a-time dispatch, queued cancellation,
//! last-owner drop that rejects queued work without joining, a shared factory failure, and weak
//! handles that never keep the queue alive.
//! Created: 2026-11-25
//! Architecture: Workers own fake control nodes of the hex3-b card; a FakeGate parks the first
//! ELEM_INFO so later requests stay queued; a disconnected card makes the factory fail.

use crate::fake_alsa::abi::CTL_ELEM_INFO;
use crate::fake_alsa::harness::{assert_clean_process, block_on, eventually};
use crate::hex_b3_support::{
    LINE_MODE, SOURCE_DEVICE, SOURCE_MAP, card, control_worker, finish, id_named, pcm_session,
    proposal, worker_ids,
};
use hex_toolkit::{
    AudioControlOpenMode, AudioControlPcmAssociation, AudioDeviceError, AudioDeviceRejection,
    AudioDeviceReply, AudioDeviceRequest, AudioDeviceWorker, AudioDeviceWorkerError,
    AudioPcmDirection,
};

#[test]
fn queued_item_and_map_requests_cancel_or_end_with_the_last_owner() {
    let card = card();
    let worker = control_worker(&card, AudioControlOpenMode::ReadOnly);
    let ids = worker_ids(&worker);
    let line = id_named(&ids, LINE_MODE);
    let map = *ids
        .iter()
        .find(|id| id.name() == SOURCE_MAP && id.device() == SOURCE_DEVICE)
        .unwrap();
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    let association = AudioControlPcmAssociation::from_pcm_info(session.configuration().info(), 0);
    let gate = card.gate(CTL_ELEM_INFO, 0);
    let mut running = worker
        .submit(AudioDeviceRequest::ControlInfo(line))
        .unwrap();
    assert!(gate.wait_held());
    let item = worker
        .submit(AudioDeviceRequest::EnumeratedItem { id: line, index: 2 })
        .unwrap();
    let tlv = worker
        .submit(AudioDeviceRequest::ReadChannelMapTlv(map))
        .unwrap();
    let current = worker
        .submit(AudioDeviceRequest::ReadChannelMap {
            id: map,
            association,
        })
        .unwrap();
    assert!(
        item.cancel(),
        "a queued request can be removed before dispatch"
    );
    assert!(!running.cancel(), "the dispatched request cannot");
    assert!(matches!(
        block_on(item),
        Err(AudioDeviceWorkerError::Cancelled)
    ));
    let weak = worker.downgrade();
    assert!(weak.upgrade().is_some());
    drop(worker);
    assert!(weak.upgrade().is_none(), "weak handles never own the queue");
    for future in [tlv, current] {
        assert!(matches!(
            block_on(future),
            Err(AudioDeviceWorkerError::WorkerDropped)
        ));
    }
    gate.release();
    assert!(matches!(
        block_on(&mut running),
        Ok(AudioDeviceReply::ControlInfo(_))
    ));
    assert!(
        eventually(|| card.clients() == 0),
        "the detached worker closed its node"
    );
    let names: Vec<_> = crate::fake_alsa::call_names(&card.calls());
    assert!(
        !names.contains(&"TLV_READ"),
        "queued work never dispatched: {names:?}"
    );
    finish(session);
    assert_clean_process();
}

#[test]
fn a_failed_factory_is_shared_by_every_request_and_admission() {
    let card = card();
    let reader = control_worker(&card, AudioControlOpenMode::ReadOnly);
    let ids = worker_ids(&reader);
    let line = id_named(&ids, LINE_MODE);
    let map = *ids
        .iter()
        .find(|id| id.name() == SOURCE_MAP && id.device() == SOURCE_DEVICE)
        .unwrap();
    let session = pcm_session(&card, proposal(SOURCE_DEVICE, AudioPcmDirection::Playback));
    let association = AudioControlPcmAssociation::from_pcm_info(session.configuration().info(), 0);
    finish(session);
    drop(reader);
    card.disconnect();
    let worker = AudioDeviceWorker::new(card.control_factory(AudioControlOpenMode::ReadOnly))
        .expect("worker thread");
    let mut causes = Vec::new();
    for request in [
        AudioDeviceRequest::EnumeratedItem { id: line, index: 0 },
        AudioDeviceRequest::ReadChannelMapTlv(map),
        AudioDeviceRequest::ReadChannelMap {
            id: map,
            association,
        },
    ] {
        match worker.submit(request) {
            Ok(future) => match block_on(future) {
                Err(AudioDeviceWorkerError::InitializationFailed(cause)) => causes.push(cause),
                other => panic!("initialization failure expected, got {other:?}"),
            },
            Err(rejected) => match rejected.reason() {
                AudioDeviceRejection::InitializationFailed(cause) => causes.push(cause.clone()),
                other => panic!("initialization rejection expected, got {other:?}"),
            },
        }
    }
    assert!(
        causes
            .iter()
            .all(|cause| std::sync::Arc::ptr_eq(cause, &causes[0])),
        "one owned error is shared"
    );
    assert!(matches!(*causes[0], AudioDeviceError::Io { .. }));
    let Err(rejected) = worker.submit(AudioDeviceRequest::ListPcmEndpoints) else {
        panic!("admission after a failed factory is refused");
    };
    assert!(matches!(
        rejected.request(),
        AudioDeviceRequest::ListPcmEndpoints
    ));
    assert!(matches!(
        rejected.into_parts().1,
        AudioDeviceRejection::InitializationFailed(_)
    ));
    assert_eq!(card.clients(), 0);
    drop(worker);
    assert_clean_process();
}

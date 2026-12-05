//! Module: hex_toolkit.tests.verify_hex.ab.pooled
//! Purpose: Prove PcmFramePool generations and pooled native FLOAT submission: lease admission
//! that returns the exact lease, once-owned terminal reports, cancellation, relinquishment of
//! only the original storage, slot retirement and the pooled readiness streaming path.
//! Created: 2026-12-04
//! Architecture: PCM workers on fake playback/capture nodes (hex3-a fixtures); a FakeGate holds
//! the worker inside a STATUS call so later requests stay queued; the fake clock serves
//! streaming transfers and its byte log shows the declared map order reached the driver.

use crate::fake_alsa::abi::PCM_STATUS;
use crate::fake_alsa::harness::{assert_clean_process, block_on};
use crate::hex_a3_support::{
    BUFFER, PERIOD, STEREO, SWAPPED, drive, finish, float_bytes, pcm, reply, run, signal, worker,
};
use hex_toolkit::audio_pcm_worker::AudioPcmPooledRejectionReason;
use hex_toolkit::{
    AudioPcmAccess, AudioPcmDirection, AudioPcmFormat, AudioPcmStreamingCancellation,
    AudioPcmStreamingTermination, AudioPcmTransfer, AudioPcmWorkerError, AudioPcmWorkerReply,
    AudioPcmWorkerRequest, PcmFramePool, PcmFramePoolError,
};

const BLOCKS: usize = 2;
const FRAMES: usize = PERIOD;

fn pool() -> PcmFramePool {
    PcmFramePool::new(&STEREO, BLOCKS, BUFFER).unwrap()
}

fn filled(pool: &PcmFramePool, frames: usize, seed: usize) -> hex_toolkit::PcmFrameLease {
    let mut lease = pool.acquire(frames).unwrap();
    lease
        .samples_mut()
        .unwrap()
        .copy_from_slice(&signal(frames, seed));
    lease
}

#[test]
fn frame_pool_generations_seal_owner_slot_and_retire_detached_storage() {
    let first_pool = pool();
    let other_pool = pool();
    let lease = first_pool.acquire(FRAMES).unwrap();
    let first = lease.identity();
    assert_eq!((first.slot(), first.generation()), (0, 1));
    let foreign = other_pool.acquire(FRAMES).unwrap().identity();
    assert_eq!((foreign.slot(), foreign.generation()), (0, 1));
    assert_ne!(
        first, foreign,
        "same slot and generation of another pool differ"
    );
    assert!(!first.same_pool(&foreign));
    lease.recycle().unwrap();
    let again = first_pool.acquire(FRAMES).unwrap();
    assert_eq!(again.identity().slot(), first.slot());
    assert_eq!(
        again.identity().generation(),
        2,
        "recycling never reuses a generation"
    );
    assert_ne!(again.identity(), first);
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = worker(&pcm, AudioPcmFormat::FloatLe, AudioPcmAccess::RwInterleaved);
    reply(&worker, AudioPcmWorkerRequest::Prepare);
    let report = block_on(worker.submit_pooled_float(again).unwrap()).unwrap();
    assert_eq!(first_pool.available_blocks(), 1, "the pooled block is away");
    drop(report);
    assert_eq!(
        first_pool.retired_blocks(),
        1,
        "an abandoned report retires its slot"
    );
    assert_eq!(first_pool.available_blocks(), 1);
    let second = first_pool.acquire(FRAMES).unwrap();
    assert_eq!(
        second.identity().slot(),
        1,
        "the retired slot gets no replacement storage"
    );
    assert_eq!(
        first_pool.acquire(FRAMES).unwrap_err(),
        PcmFramePoolError::Unavailable
    );
    drop(second);
    first_pool.close();
    assert_eq!(
        first_pool.acquire(FRAMES).unwrap_err(),
        PcmFramePoolError::Closed
    );
    finish(worker);
    assert_clean_process();
}

#[test]
fn pooled_admission_returns_the_exact_lease_for_every_refusal() {
    let pool = pool();
    let swapped = PcmFramePool::new(&SWAPPED, 1, BUFFER).unwrap();
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = worker(&pcm, AudioPcmFormat::FloatLe, AudioPcmAccess::RwInterleaved);
    let lease = filled(&swapped, FRAMES, 3);
    let identity = lease.identity();
    let samples = lease.samples().unwrap().to_vec();
    let refused = worker.submit_pooled_float(lease).unwrap_err();
    assert!(matches!(
        refused.reason,
        AudioPcmPooledRejectionReason::ChannelMap
    ));
    assert_eq!(refused.lease.identity(), identity);
    assert_eq!(refused.lease.samples().unwrap(), samples.as_slice());
    let integer = crate::hex_a3_support::pcm(AudioPcmDirection::Playback);
    let s16 = worker_for(
        &integer,
        AudioPcmFormat::Signed16Le,
        AudioPcmAccess::RwInterleaved,
    );
    let refused = s16
        .submit_pooled_float(filled(&pool, FRAMES, 1))
        .unwrap_err();
    assert!(matches!(
        refused.reason,
        AudioPcmPooledRejectionReason::Format
    ));
    drop(refused);
    let planar_pcm = crate::hex_a3_support::pcm(AudioPcmDirection::Playback);
    let planar = worker_for(
        &planar_pcm,
        AudioPcmFormat::FloatLe,
        AudioPcmAccess::RwNonInterleaved,
    );
    let refused = planar
        .submit_pooled_float(filled(&pool, FRAMES, 1))
        .unwrap_err();
    assert!(matches!(
        refused.reason,
        AudioPcmPooledRejectionReason::Access
    ));
    drop(refused);
    reply(&worker, AudioPcmWorkerRequest::Prepare);
    let lease = filled(&pool, FRAMES, 5);
    let expected = float_bytes(lease.samples().unwrap());
    let mark = pcm.written().len();
    let report = block_on(worker.submit_pooled_float(lease).unwrap()).unwrap();
    assert!(matches!(
        &report.result,
        Ok(AudioPcmWorkerReply::FloatTransferred { outcome: Ok(AudioPcmTransfer::Frames { frames, .. }), .. })
            if *frames == FRAMES
    ));
    assert_eq!(
        &pcm.written()[mark..],
        expected.as_slice(),
        "declared map order kept"
    );
    let lease = report.relinquish().unwrap();
    worker.request_shutdown();
    assert_eq!(block_on(worker.completion()), Ok(()));
    let closed = worker.submit_pooled_float(lease).unwrap_err();
    assert!(matches!(
        closed.reason,
        AudioPcmPooledRejectionReason::Submission(_)
    ));
    assert!(
        !closed.lease.is_detached(),
        "lifecycle refusal restores the storage"
    );
    drop(closed);
    for worker in [s16, planar] {
        finish(worker);
    }
    assert_clean_process();
}

fn worker_for(
    pcm: &crate::fake_alsa::FakePcm,
    format: AudioPcmFormat,
    access: AudioPcmAccess,
) -> hex_toolkit::AudioPcmWorker {
    worker(pcm, format, access)
}

#[test]
fn pooled_reports_are_once_owned_cancellable_and_retire_unclaimed_slots() {
    let pool = pool();
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = worker(&pcm, AudioPcmFormat::FloatLe, AudioPcmAccess::RwInterleaved);
    reply(&worker, AudioPcmWorkerRequest::Prepare);
    let gate = pcm.gate(PCM_STATUS, 0);
    let mut busy = worker.submit(AudioPcmWorkerRequest::Status).unwrap();
    assert!(gate.wait_held(), "the worker is inside STATUS");
    let lease = filled(&pool, FRAMES, 7);
    let identity = lease.identity();
    let mut queued = worker.submit_pooled_float(lease).unwrap();
    assert_eq!(queued.lease_identity(), Some(identity));
    assert!(queued.cancel(), "queued work cancels");
    let report = block_on(&mut queued).unwrap();
    assert_eq!(report.lease_identity(), identity);
    assert!(matches!(
        &report.result,
        Err(AudioPcmWorkerError::Cancelled { request: AudioPcmWorkerRequest::WriteFloat(buffer) })
            if buffer.len() == FRAMES * STEREO.len()
    ));
    assert!(matches!(
        block_on(&mut queued),
        Err(AudioPcmWorkerError::AlreadyTaken)
    ));
    let recovered = report.relinquish().unwrap();
    assert_eq!(
        recovered.identity(),
        identity,
        "the original lease comes back"
    );
    let abandoned = worker.submit_pooled_float(recovered).unwrap();
    drop(abandoned);
    gate.release();
    block_on(&mut busy).unwrap();
    let mut idle = 0;
    while pool.retired_blocks() == 0 && idle < 1_000 {
        let _ = reply(&worker, AudioPcmWorkerRequest::Status);
        idle += 1;
    }
    assert_eq!(
        pool.retired_blocks(),
        1,
        "a dropped pending future retires its slot"
    );
    finish(worker);
    assert_clean_process();
}

#[test]
fn relinquishment_accepts_only_the_original_storage_and_otherwise_keeps_the_report() {
    let pool = pool();
    let pcm = pcm(AudioPcmDirection::Capture);
    let worker = worker(&pcm, AudioPcmFormat::FloatLe, AudioPcmAccess::RwInterleaved);
    reply(&worker, AudioPcmWorkerRequest::Prepare);
    reply(&worker, AudioPcmWorkerRequest::Start);
    pcm.advance(FRAMES as u64);
    let lease = pool.acquire(FRAMES).unwrap();
    let identity = lease.identity();
    let mut report = block_on(worker.submit_pooled_float(lease).unwrap()).unwrap();
    let Ok(AudioPcmWorkerReply::FloatTransferred {
        buffer, direction, ..
    }) = &mut report.result
    else {
        panic!("capture reply");
    };
    assert_eq!(
        *direction,
        AudioPcmDirection::Capture,
        "capture leases read"
    );
    let original = std::mem::replace(buffer, vec![0.0; FRAMES * STEREO.len()]);
    let mut report = report.relinquish().unwrap_err();
    assert_eq!(
        report.lease_identity(),
        identity,
        "foreign storage keeps the full report"
    );
    let Ok(AudioPcmWorkerReply::FloatTransferred { buffer, .. }) = &mut report.result else {
        panic!("report intact");
    };
    let mut shorter = original;
    shorter.truncate(STEREO.len());
    let shorter = std::mem::replace(buffer, shorter);
    let mut report = report.relinquish().unwrap_err();
    let Ok(AudioPcmWorkerReply::FloatTransferred { buffer, .. }) = &mut report.result else {
        panic!("report intact");
    };
    let mut exact = std::mem::take(buffer);
    exact.resize(FRAMES * STEREO.len(), 0.0);
    drop(shorter);
    *buffer = exact;
    let lease = report.relinquish().unwrap();
    assert_eq!(lease.identity(), identity);
    assert!(!lease.is_detached() && lease.samples().unwrap().len() == FRAMES * STEREO.len());
    let mut missing = block_on(worker.submit_pooled_float(lease).unwrap()).unwrap();
    missing.result = Err(AudioPcmWorkerError::AlreadyTaken);
    let missing = missing.relinquish().unwrap_err();
    assert!(matches!(
        missing.result,
        Err(AudioPcmWorkerError::AlreadyTaken)
    ));
    drop(missing);
    assert_eq!(pool.retired_blocks(), 1);
    finish(worker);
    assert_clean_process();
}

#[test]
fn pooled_streaming_reports_progress_and_recovers_storage_after_completion_or_cancel() {
    let pool = PcmFramePool::new(&STEREO, BLOCKS, 2 * BUFFER).unwrap();
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = worker(&pcm, AudioPcmFormat::FloatLe, AudioPcmAccess::RwInterleaved);
    run(&worker, AudioPcmFormat::FloatLe, false);
    let swapped = PcmFramePool::new(&SWAPPED, 1, BUFFER).unwrap();
    let refused = worker
        .submit_pooled_streaming(swapped.acquire(FRAMES).unwrap())
        .unwrap_err();
    assert!(matches!(
        refused.reason,
        AudioPcmPooledRejectionReason::ChannelMap
    ));
    let lease = filled(&pool, 2 * BUFFER, 9);
    let identity = lease.identity();
    let mut future = worker.submit_pooled_streaming(lease).unwrap();
    let report = drive(&mut future, &pcm).unwrap();
    let Ok(completion) = &report.result else {
        panic!("streaming completion");
    };
    assert_eq!(completion.progress.requested_frames, 2 * BUFFER);
    assert_eq!(completion.progress.confirmed_frames, 2 * BUFFER);
    assert_eq!(
        completion.progress.termination,
        AudioPcmStreamingTermination::AllTransferred
    );
    assert!(matches!(
        drive(&mut future, &pcm),
        Err(AudioPcmWorkerError::AlreadyTaken)
    ));
    let lease = report.relinquish().unwrap();
    assert_eq!(lease.identity(), identity);
    let gate = pcm.gate(PCM_STATUS, 0);
    let mut busy = worker.submit(AudioPcmWorkerRequest::Status).unwrap();
    assert!(gate.wait_held());
    let queued = worker.submit_pooled_streaming(lease).unwrap();
    assert_eq!(queued.cancel(), AudioPcmStreamingCancellation::Queued);
    gate.release();
    block_on(&mut busy).unwrap();
    let mut queued = queued;
    let report = block_on(&mut queued).unwrap();
    let Err(failure) = &report.result else {
        panic!("cancelled before dispatch");
    };
    assert_eq!(failure.progress.confirmed_frames, 0);
    assert_eq!(
        failure.progress.termination,
        AudioPcmStreamingTermination::Cancelled
    );
    let lease = report.relinquish().unwrap();
    assert_eq!(
        lease.identity(),
        identity,
        "the same lease survives cancellation"
    );
    let abandoned = worker.submit_pooled_streaming(lease).unwrap();
    drop(abandoned);
    finish(worker);
    assert_eq!(
        pool.retired_blocks(),
        1,
        "detached streaming storage retires its slot"
    );
    assert_clean_process();
}

#[test]
fn pooled_capture_streaming_reports_validated_counts_and_refuses_foreign_storage() {
    let pool = PcmFramePool::new(&STEREO, BLOCKS, BUFFER).unwrap();
    let pcm = pcm(AudioPcmDirection::Capture);
    let worker = worker(&pcm, AudioPcmFormat::FloatLe, AudioPcmAccess::RwInterleaved);
    let early = worker
        .submit_pooled_streaming(pool.acquire(FRAMES).unwrap())
        .unwrap();
    let mut early = early;
    let report = drive(&mut early, &pcm).unwrap();
    let progress = match &report.result {
        Ok(completion) => completion.progress,
        Err(failure) => failure.progress,
    };
    assert_eq!(
        progress.confirmed_frames, 0,
        "no frames before an explicit start"
    );
    assert_ne!(
        progress.termination,
        AudioPcmStreamingTermination::AllTransferred
    );
    let lease = report.relinquish().unwrap();
    run(&worker, AudioPcmFormat::FloatLe, false);
    pcm.push_capture(&float_bytes(&signal(FRAMES, 4)));
    let mut future = worker.submit_pooled_streaming(lease).unwrap();
    let mut report = drive(&mut future, &pcm).unwrap();
    let Ok(completion) = &mut report.result else {
        panic!("capture completion");
    };
    assert_eq!(completion.progress.confirmed_frames, FRAMES);
    assert_eq!(
        completion.progress.validated_frames, FRAMES,
        "validity is report-qualified"
    );
    let AudioPcmWorkerReply::FloatTransferred { buffer, .. } = &mut completion.reply else {
        panic!("float reply");
    };
    assert_eq!(
        &buffer[..],
        signal(FRAMES, 4).as_slice(),
        "the captured frames are in place"
    );
    let original = std::mem::replace(buffer, vec![0.0; FRAMES * STEREO.len()]);
    let report = report.relinquish().unwrap_err();
    assert!(
        report.result.is_ok(),
        "foreign storage keeps the full streaming report"
    );
    drop(original);
    drop(report);
    assert_eq!(
        pool.retired_blocks(),
        1,
        "unrecovered storage retires the slot"
    );
    worker.request_shutdown();
    assert_eq!(block_on(worker.completion()), Ok(()));
    let closed = worker
        .submit_pooled_streaming(pool.acquire(FRAMES).unwrap())
        .unwrap_err();
    assert!(matches!(
        closed.reason,
        AudioPcmPooledRejectionReason::Submission(_)
    ));
    assert!(
        !closed.lease.is_detached(),
        "a closed worker returns the lease intact"
    );
    drop(closed);
    assert_clean_process();
}

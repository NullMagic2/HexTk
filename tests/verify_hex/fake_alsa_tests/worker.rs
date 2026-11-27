//! Module: hex_toolkit.tests.verify_hex.fake_alsa_tests.worker
//! Purpose: Prove the fake's socketpair readiness against the real AudioPcmWorker poll loop.
//! Created: 2026-11-25
//! Architecture: Streaming requests block the worker in poll() on the fake's readiness end;
//! the test advances the manual clock (or forces xrun/removal) from its own thread and waits,
//! bounded, for the worker's next transfer. A final test counts descriptors across full
//! open/configure/xrun/shutdown cycles to prove the fake leaks no socketpair.

use crate::fake_alsa::abi::{EAGAIN, PCM_READI, PCM_WRITEI};
use crate::fake_alsa::harness::{assert_clean_process, block_on, eventually, open_descriptors};
use crate::fake_alsa::{FakeFault, FakePcm, FakeRepeat};
use crate::hex_fake_support::{
    BUFFER, CHANNELS, PERIOD, bytes_of, endpoint, frame_bytes, pcm_reply, ramp, request,
    standard_card,
};
use hex_toolkit::{
    AudioControlOpenMode, AudioDeviceWorker, AudioPcmDirection, AudioPcmFormat, AudioPcmState,
    AudioPcmStreamingTermination, AudioPcmTransfer, AudioPcmWorker, AudioPcmWorkerReply,
    AudioPcmWorkerRequest,
};

const STREAMED_BUFFERS: usize = 3;

fn playback_worker(pcm: &FakePcm) -> AudioPcmWorker {
    AudioPcmWorker::new(
        endpoint(AudioPcmDirection::Playback),
        request(AudioPcmFormat::Signed16Le),
        pcm.factory(),
    )
    .expect("worker thread")
}

fn finish(worker: AudioPcmWorker) {
    worker.request_shutdown();
    assert_eq!(block_on(worker.completion()), Ok(()));
}

/// The last transfer of command returned EAGAIN, so the worker is waiting on readiness.
fn blocked_on(pcm: &FakePcm, command: u32) -> bool {
    pcm.calls()
        .iter()
        .rev()
        .find(|call| call.command == command)
        .is_some_and(|call| call.errno == Some(EAGAIN))
}

fn prefilled_running(worker: &AudioPcmWorker) {
    assert!(matches!(
        pcm_reply(worker, AudioPcmWorkerRequest::Prepare),
        AudioPcmWorkerReply::Prepared
    ));
    let AudioPcmWorkerReply::IntegerTransferred { outcome, .. } =
        pcm_reply(worker, AudioPcmWorkerRequest::WriteInteger(ramp(BUFFER, 0)))
    else {
        panic!("prefill reply");
    };
    assert_eq!(
        outcome.unwrap(),
        AudioPcmTransfer::Frames {
            frames: BUFFER,
            requested_frames: BUFFER
        }
    );
    assert!(matches!(
        pcm_reply(worker, AudioPcmWorkerRequest::Start),
        AudioPcmWorkerReply::Started
    ));
}

#[test]
fn streaming_playback_sleeps_in_poll_until_the_clock_frees_space() {
    let card = standard_card();
    let pcm = card.pcm(0, AudioPcmDirection::Playback);
    let worker = playback_worker(&pcm);
    prefilled_running(&worker);
    let samples = ramp(STREAMED_BUFFERS * BUFFER, 5);
    let mut streaming = worker
        .submit_streaming(AudioPcmWorkerRequest::WriteInteger(samples.clone()))
        .expect("admitted");
    let rounds = STREAMED_BUFFERS * BUFFER / PERIOD;
    for round in 0..=rounds {
        let settled = eventually(|| {
            pcm.written().len() == frame_bytes(BUFFER + round * PERIOD)
                && (round == rounds
                    || (pcm.pointers().3 == 0 && (round > 0 || blocked_on(&pcm, PCM_WRITEI))))
        });
        assert!(
            settled,
            "round {round}: the worker did not fill the freed period and wait again"
        );
        if round < rounds {
            pcm.advance(PERIOD as u64);
        }
    }
    let completion = block_on(&mut streaming).expect("streaming completed");
    let writes: Vec<Option<i32>> = pcm
        .calls()
        .iter()
        .filter(|call| call.command == PCM_WRITEI)
        .map(|call| call.errno)
        .collect();
    let successes = writes.iter().filter(|errno| errno.is_none()).count();
    assert_eq!(
        (successes, writes.len()),
        (rounds + 1, rounds + 2),
        "prefill, one EAGAIN, then one write per readiness wakeup"
    );
    assert_eq!(
        completion.progress.termination,
        AudioPcmStreamingTermination::AllTransferred
    );
    assert_eq!(
        completion.progress.confirmed_frames,
        STREAMED_BUFFERS * BUFFER
    );
    let mut expected = bytes_of(&ramp(BUFFER, 0));
    expected.extend(bytes_of(&samples));
    assert_eq!(pcm.written(), expected);
    finish(worker);
    assert_clean_process();
}

#[test]
fn streaming_capture_wakes_when_captured_frames_arrive() {
    let card = standard_card();
    let pcm = card.pcm(0, AudioPcmDirection::Capture);
    let worker = AudioPcmWorker::new(
        endpoint(AudioPcmDirection::Capture),
        request(AudioPcmFormat::Signed16Le),
        pcm.factory(),
    )
    .expect("worker thread");
    assert!(matches!(
        pcm_reply(&worker, AudioPcmWorkerRequest::Prepare),
        AudioPcmWorkerReply::Prepared
    ));
    assert!(matches!(
        pcm_reply(&worker, AudioPcmWorkerRequest::Start),
        AudioPcmWorkerReply::Started
    ));
    let source = ramp(BUFFER, 3);
    pcm.push_capture(&bytes_of(&source));
    let mut streaming = worker
        .submit_streaming(AudioPcmWorkerRequest::ReadInteger(vec![
            0;
            BUFFER * CHANNELS
        ]))
        .expect("admitted");
    let rounds = BUFFER / PERIOD;
    for round in 0..=rounds {
        let settled = eventually(|| {
            let (_, _, appl, avail) = pcm.pointers();
            appl == (round * PERIOD) as u64
                && avail == 0
                && (round > 0 || blocked_on(&pcm, PCM_READI))
        });
        assert!(
            settled,
            "round {round}: the worker did not read the captured period and wait again"
        );
        if round < rounds {
            pcm.advance(PERIOD as u64);
        }
    }
    let completion = block_on(&mut streaming).expect("capture completed");
    let AudioPcmWorkerReply::IntegerTransferred { buffer, .. } = completion.reply else {
        panic!("capture reply");
    };
    assert_eq!(buffer, source);
    assert_eq!(
        completion.progress.termination,
        AudioPcmStreamingTermination::AllTransferred
    );
    finish(worker);
    assert_clean_process();
}

#[test]
fn xrun_and_removal_hang_up_the_readiness_end_and_wake_a_blocked_stream() {
    let card = standard_card();
    let pcm = card.pcm(0, AudioPcmDirection::Playback);
    let worker = playback_worker(&pcm);
    prefilled_running(&worker);
    let mut streaming = worker
        .submit_streaming(AudioPcmWorkerRequest::WriteInteger(ramp(BUFFER, 0)))
        .expect("admitted");
    assert!(eventually(|| blocked_on(&pcm, PCM_WRITEI)));
    pcm.force_xrun().unwrap();
    let completion = block_on(&mut streaming).expect("terminated by xrun");
    assert_eq!(
        completion.progress.termination,
        AudioPcmStreamingTermination::NativeBoundary
    );
    let AudioPcmWorkerReply::IntegerTransferred { outcome, .. } = completion.reply else {
        panic!("transfer reply");
    };
    assert_eq!(outcome.unwrap(), AudioPcmTransfer::Xrun);
    prefilled_running(&worker);
    let mut second = worker
        .submit_streaming(AudioPcmWorkerRequest::WriteInteger(ramp(BUFFER, 0)))
        .expect("admitted");
    assert!(
        eventually(|| blocked_on(&pcm, PCM_WRITEI)),
        "a fresh readiness pair after prepare"
    );
    pcm.disconnect();
    let removed = block_on(&mut second).expect("terminated by removal");
    let AudioPcmWorkerReply::IntegerTransferred { outcome, .. } = removed.reply else {
        panic!("transfer reply");
    };
    assert_eq!(outcome.unwrap(), AudioPcmTransfer::Disconnected);
    assert_eq!(
        removed.progress.termination,
        AudioPcmStreamingTermination::NativeBoundary
    );
    finish(worker);
    assert_clean_process();
}

#[test]
fn nonblocking_writes_report_would_block_and_faults_reach_the_worker() {
    let card = standard_card();
    let pcm = card.pcm(0, AudioPcmDirection::Playback);
    let worker = playback_worker(&pcm);
    prefilled_running(&worker);
    let AudioPcmWorkerReply::IntegerTransferred { outcome, .. } = pcm_reply(
        &worker,
        AudioPcmWorkerRequest::WriteInteger(ramp(PERIOD, 0)),
    ) else {
        panic!("transfer reply");
    };
    assert_eq!(outcome.unwrap(), AudioPcmTransfer::WouldBlock);
    pcm.advance(PERIOD as u64);
    pcm.inject(
        PCM_WRITEI,
        FakeFault::ShortTransfer(PERIOD / 4),
        FakeRepeat::Once,
    );
    let AudioPcmWorkerReply::IntegerTransferred { outcome, .. } = pcm_reply(
        &worker,
        AudioPcmWorkerRequest::WriteInteger(ramp(PERIOD, 0)),
    ) else {
        panic!("transfer reply");
    };
    assert_eq!(
        outcome.unwrap(),
        AudioPcmTransfer::Frames {
            frames: PERIOD / 4,
            requested_frames: PERIOD
        }
    );
    let AudioPcmWorkerReply::StatusObserved(status) =
        pcm_reply(&worker, AudioPcmWorkerRequest::Status)
    else {
        panic!("status reply");
    };
    assert_eq!(
        (status.state, status.available_frames),
        (AudioPcmState::Running, (PERIOD - PERIOD / 4) as u64)
    );
    assert_eq!(pcm.written().len(), frame_bytes(BUFFER + PERIOD / 4));
    finish(worker);
    assert_clean_process();
}

#[test]
fn full_cycles_leave_no_descriptor_behind() {
    let baseline = open_descriptors();
    {
        let card = standard_card();
        let pcm = card.pcm(0, AudioPcmDirection::Playback);
        for _ in 0..3 {
            let worker = playback_worker(&pcm);
            prefilled_running(&worker);
            pcm.advance(PERIOD as u64);
            pcm.force_xrun().unwrap();
            assert!(matches!(
                pcm_reply(&worker, AudioPcmWorkerRequest::Prepare),
                AudioPcmWorkerReply::Prepared
            ));
            finish(worker);
            assert!(eventually(|| !pcm.is_open()));
        }
        let control = AudioDeviceWorker::new(card.control_factory(AudioControlOpenMode::ReadWrite))
            .expect("control worker");
        let client = card.client().expect("foreign client");
        client.subscribe(true).unwrap();
        drop(control);
        drop(client);
        let paired = AudioPcmWorker::new_with_controls(
            endpoint(AudioPcmDirection::Playback),
            request(AudioPcmFormat::Signed16Le),
            card.paired_factory(
                0,
                AudioPcmDirection::Playback,
                AudioControlOpenMode::ReadOnly,
            ),
        )
        .expect("paired worker");
        assert!(matches!(
            pcm_reply(&paired, AudioPcmWorkerRequest::Prepare),
            AudioPcmWorkerReply::Prepared
        ));
        finish(paired);
    }
    assert!(
        eventually(|| open_descriptors() == baseline),
        "descriptors before {baseline}, after {}",
        open_descriptors()
    );
    assert_clean_process();
}

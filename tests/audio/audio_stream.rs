//! Module: hex_toolkit.tests.audio_stream
//! Purpose: Independently verify complete-frame transport and endpoint lifecycle.
//! Created: 2026-10-05
//! Architecture: Known PCM vectors exercise bounded SPSC worker transport only.
//! These checks do not open sound devices or establish realtime deadlines.

use hex_toolkit::audio_stream::{PcmStreamError, PcmUnderflow, pcm_stream};
use hex_toolkit::{ChannelPosition, MAX_PCM_FRAMES, SoundMode};
use std::thread;

const SMALL_CAPACITY: usize = 3;
const SINGLE_FRAME_CAPACITY: usize = 1;
const THREAD_CAPACITY: usize = 7;
const THREAD_FRAME_COUNT: usize = 20_000;
const WRAP_CYCLES: usize = 1_000;
const MARKER: f32 = 0.75;
const FRAME_A: [f32; 2] = [0.25, -0.25];
const FRAME_B: [f32; 2] = [0.5, -0.5];
const FRAME_C: [f32; 2] = [1.0, -1.0];
const STEREO_SAMPLE_COUNT: usize = FRAME_A.len();

#[test]
fn pcm_stream_preserves_known_frames_and_explicit_channel_order() {
    let custom_map = [ChannelPosition::FrontRight, ChannelPosition::FrontLeft];
    let (mut producer, mut consumer) = pcm_stream(&custom_map, SMALL_CAPACITY).unwrap();
    assert_eq!(producer.channels(), custom_map);
    assert_eq!(consumer.channels(), custom_map);
    assert_eq!(producer.capacity_frames(), SMALL_CAPACITY);
    assert_eq!(consumer.capacity_frames(), SMALL_CAPACITY);
    let input = [FRAME_A[0], FRAME_A[1], FRAME_B[0], FRAME_B[1]];
    assert_eq!(producer.push_interleaved(&input), Ok(input.len() / custom_map.len()));
    let mut output = [MARKER; STEREO_SAMPLE_COUNT * SMALL_CAPACITY];
    let read = consumer.pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled).unwrap();
    assert_eq!(read.frames_read, input.len() / custom_map.len());
    assert_eq!(read.frames_silenced, 0);
    assert!(!read.producer_closed);
    assert_eq!(&output[..input.len()], input);
    assert_eq!(&output[input.len()..], [MARKER; STEREO_SAMPLE_COUNT]);

    let map = SoundMode::Surround71.channels();
    let (mut producer, mut consumer) = pcm_stream(map, SINGLE_FRAME_CAPACITY).unwrap();
    let input = [0.125, -0.125, 0.25, -0.25, 0.5, -0.5, 1.0, -1.0];
    producer.push_interleaved(&input).unwrap();
    let mut output = [MARKER; SoundMode::Surround71.channels().len()];
    let read = consumer.pop_interleaved(&mut output, PcmUnderflow::Silence).unwrap();
    assert_eq!(read.frames_read, 1);
    assert_eq!(output, input);
    assert_eq!(producer.channels(), map);
}

#[test]
fn pcm_stream_full_rejects_whole_request_and_accepts_after_read() {
    let (mut producer, mut consumer) = pcm_stream(SoundMode::Stereo.channels(), SMALL_CAPACITY).unwrap();
    let initial = [FRAME_A[0], FRAME_A[1], FRAME_B[0], FRAME_B[1]];
    producer.push_interleaved(&initial).unwrap();
    assert_eq!(producer.push_interleaved(&initial), Err(PcmStreamError::Full));
    assert_eq!(producer.stats().frames_published, (initial.len() / STEREO_SAMPLE_COUNT) as u64);
    assert_eq!(producer.stats().backpressure_events, 1);
    assert_eq!(producer.push_interleaved(&FRAME_C), Ok(1));
    assert_eq!(producer.push_interleaved(&FRAME_C), Err(PcmStreamError::Full));
    assert_eq!(producer.push_interleaved(&[]), Ok(0));
    let mut frame = [0.0; STEREO_SAMPLE_COUNT];
    for expected in [FRAME_A, FRAME_B, FRAME_C] {
        assert_eq!(consumer.pop_interleaved(&mut frame, PcmUnderflow::LeaveUnfilled).unwrap().frames_read, 1);
        assert_eq!(frame, expected);
    }
    producer.push_interleaved(&FRAME_B).unwrap();
    consumer.pop_interleaved(&mut frame, PcmUnderflow::LeaveUnfilled).unwrap();
    assert_eq!(frame, FRAME_B);
}

#[test]
fn pcm_stream_non_power_of_two_capacity_wraps_without_reordering() {
    let (mut producer, mut consumer) = pcm_stream(SoundMode::Stereo.channels(), SMALL_CAPACITY).unwrap();
    let input = [FRAME_A[0], FRAME_A[1], FRAME_B[0], FRAME_B[1], FRAME_C[0], FRAME_C[1]];
    for cycle in 0..WRAP_CYCLES {
        producer.push_interleaved(&input).unwrap();
        let mut first = [MARKER; STEREO_SAMPLE_COUNT];
        consumer.pop_interleaved(&mut first, PcmUnderflow::LeaveUnfilled).unwrap();
        assert_eq!(first, FRAME_A, "cycle {cycle}");
        producer.push_interleaved(&FRAME_A).unwrap();
        let mut remaining = [MARKER; STEREO_SAMPLE_COUNT * SMALL_CAPACITY];
        let read = consumer.pop_interleaved(&mut remaining, PcmUnderflow::LeaveUnfilled).unwrap();
        assert_eq!(read.frames_read, SMALL_CAPACITY);
        assert_eq!(remaining, [FRAME_B[0], FRAME_B[1], FRAME_C[0], FRAME_C[1], FRAME_A[0], FRAME_A[1]]);
    }
}

#[test]
fn pcm_stream_single_frame_capacity_distinguishes_full_from_empty() {
    let (mut producer, mut consumer) = pcm_stream(SoundMode::Stereo.channels(), SINGLE_FRAME_CAPACITY).unwrap();
    let mut output = [MARKER; STEREO_SAMPLE_COUNT];
    for _ in 0..WRAP_CYCLES {
        let empty = consumer.pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled).unwrap();
        assert_eq!(empty.frames_read, 0);
        producer.push_interleaved(&FRAME_C).unwrap();
        assert_eq!(producer.push_interleaved(&FRAME_C), Err(PcmStreamError::Full));
        consumer.pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled).unwrap();
        assert_eq!(output, FRAME_C);
    }
}

#[test]
fn pcm_stream_rejects_invalid_configurations_and_bounds() {
    assert!(matches!(pcm_stream(SoundMode::Stereo.channels(), 0), Err(PcmStreamError::InvalidCapacity)));
    assert!(matches!(pcm_stream(SoundMode::Stereo.channels(), MAX_PCM_FRAMES + 1), Err(PcmStreamError::InvalidCapacity)));
    assert!(matches!(pcm_stream(&[], SINGLE_FRAME_CAPACITY), Err(PcmStreamError::InvalidChannelMap)));
    let duplicate = [ChannelPosition::FrontLeft, ChannelPosition::FrontLeft];
    assert!(matches!(pcm_stream(&duplicate, SINGLE_FRAME_CAPACITY), Err(PcmStreamError::InvalidChannelMap)));
    let oversized = [ChannelPosition::FrontLeft; SoundMode::Surround71.channels().len() + 1];
    assert!(matches!(pcm_stream(&oversized, SINGLE_FRAME_CAPACITY), Err(PcmStreamError::InvalidChannelMap)));
    let (producer, consumer) = pcm_stream(SoundMode::Surround71.channels(), MAX_PCM_FRAMES).unwrap();
    assert_eq!(producer.channels(), SoundMode::Surround71.channels());
    assert_eq!(consumer.capacity_frames(), MAX_PCM_FRAMES);
}

#[test]
fn pcm_stream_invalid_input_cannot_publish_a_valid_prefix() {
    let (mut producer, mut consumer) = pcm_stream(SoundMode::Stereo.channels(), SMALL_CAPACITY).unwrap();
    for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, NORMALIZED_OUTSIDE] {
        let samples = [FRAME_A[0], FRAME_A[1], FRAME_B[0], bad];
        assert_eq!(producer.push_interleaved(&samples), Err(PcmStreamError::InvalidSample));
        let mut output = [MARKER; STEREO_SAMPLE_COUNT];
        assert_eq!(consumer.pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled).unwrap().frames_read, 0);
        assert_eq!(output, [MARKER; STEREO_SAMPLE_COUNT]);
    }
    assert_eq!(producer.push_interleaved(&[FRAME_A[0]]), Err(PcmStreamError::InvalidFrameShape));
    let excessive = [0.0; STEREO_SAMPLE_COUNT * (SMALL_CAPACITY + 1)];
    assert_eq!(producer.push_interleaved(&excessive), Err(PcmStreamError::RequestTooLarge));
    assert_eq!(producer.stats().frames_published, 0);
    assert_eq!(producer.stats().backpressure_events, 0);
    producer.push_interleaved(&FRAME_C).unwrap();
    let mut output = [0.0; STEREO_SAMPLE_COUNT];
    consumer.pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled).unwrap();
    assert_eq!(output, FRAME_C);
}

const NORMALIZED_OUTSIDE: f32 = 1.25;

#[test]
fn pcm_stream_invalid_output_preserves_buffer_and_queued_frames() {
    let (mut producer, mut consumer) = pcm_stream(SoundMode::Stereo.channels(), SMALL_CAPACITY).unwrap();
    producer.push_interleaved(&FRAME_A).unwrap();
    let mut malformed = [MARKER];
    assert_eq!(consumer.pop_interleaved(&mut malformed, PcmUnderflow::Silence), Err(PcmStreamError::InvalidFrameShape));
    assert_eq!(malformed, [MARKER]);
    let mut excessive = [MARKER; STEREO_SAMPLE_COUNT * (SMALL_CAPACITY + 1)];
    assert_eq!(consumer.pop_interleaved(&mut excessive, PcmUnderflow::Silence), Err(PcmStreamError::RequestTooLarge));
    assert_eq!(excessive, [MARKER; STEREO_SAMPLE_COUNT * (SMALL_CAPACITY + 1)]);
    assert_eq!(consumer.stats().frames_read, 0);
    assert_eq!(consumer.stats().underflow_events, 0);
    let mut output = [0.0; STEREO_SAMPLE_COUNT];
    consumer.pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled).unwrap();
    assert_eq!(output, FRAME_A);
}

#[test]
fn pcm_stream_silence_is_explicit_and_not_counted_as_received_frames() {
    let (mut producer, mut consumer) = pcm_stream(SoundMode::Stereo.channels(), SMALL_CAPACITY).unwrap();
    let initial = consumer.pop_interleaved(&mut [], PcmUnderflow::Silence).unwrap();
    assert_eq!(initial.frames_read, 0);
    assert_eq!(consumer.stats().underflow_events, 0);
    producer.push_interleaved(&FRAME_B).unwrap();
    let mut output = [MARKER; STEREO_SAMPLE_COUNT * SMALL_CAPACITY];
    let read = consumer.pop_interleaved(&mut output, PcmUnderflow::Silence).unwrap();
    assert_eq!(read.frames_read, 1);
    assert_eq!(read.frames_silenced, SMALL_CAPACITY - 1);
    assert_eq!(&output[..STEREO_SAMPLE_COUNT], FRAME_B);
    assert!(output[STEREO_SAMPLE_COUNT..].iter().all(|sample| sample.to_bits() == 0.0_f32.to_bits()));
    assert_eq!(consumer.stats().frames_read, 1);
    assert_eq!(consumer.stats().frames_silenced, (SMALL_CAPACITY - 1) as u64);
    assert_eq!(consumer.stats().underflow_events, 1);
}

#[test]
fn pcm_stream_producer_drop_drains_pending_before_terminal_close() {
    let (mut producer, mut consumer) = pcm_stream(SoundMode::Stereo.channels(), SMALL_CAPACITY).unwrap();
    producer.push_interleaved(&[FRAME_A[0], FRAME_A[1], FRAME_B[0], FRAME_B[1]]).unwrap();
    drop(producer);
    let mut output = [MARKER; STEREO_SAMPLE_COUNT];
    let first = consumer.pop_interleaved(&mut output, PcmUnderflow::Silence).unwrap();
    assert_eq!(output, FRAME_A);
    assert!(!first.producer_closed);
    let last = consumer.pop_interleaved(&mut output, PcmUnderflow::Silence).unwrap();
    assert_eq!(output, FRAME_B);
    assert!(last.producer_closed);
    let empty = consumer.pop_interleaved(&mut output, PcmUnderflow::Silence).unwrap();
    assert!(empty.producer_closed);
    assert_eq!(empty.frames_read, 0);
    assert_eq!(empty.frames_silenced, 1);
    assert_eq!(output, [0.0; STEREO_SAMPLE_COUNT]);
}

#[test]
fn pcm_stream_consumer_drop_rejects_new_requests_including_empty() {
    let (mut producer, consumer) = pcm_stream(SoundMode::Stereo.channels(), SINGLE_FRAME_CAPACITY).unwrap();
    producer.push_interleaved(&FRAME_A).unwrap();
    drop(consumer);
    assert_eq!(producer.push_interleaved(&FRAME_B), Err(PcmStreamError::ConsumerClosed));
    assert_eq!(producer.push_interleaved(&[]), Err(PcmStreamError::ConsumerClosed));
    assert_eq!(producer.stats().frames_published, 1);
    assert_eq!(producer.stats().backpressure_events, 0);
}

#[test]
fn pcm_stream_preserves_normalized_extremes_and_signed_zero_bits() {
    let (mut producer, mut consumer) = pcm_stream(SoundMode::Stereo.channels(), SMALL_CAPACITY).unwrap();
    let input = [-1.0, 1.0, -0.0, 0.0];
    producer.push_interleaved(&input).unwrap();
    let mut output = [MARKER; FRAME_A.len() + FRAME_B.len()];
    consumer.pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled).unwrap();
    assert_eq!(output.map(f32::to_bits), input.map(f32::to_bits));
}

#[test]
fn pcm_stream_simultaneous_workers_preserve_thousands_of_complete_frames() {
    let (mut producer, mut consumer) = pcm_stream(SoundMode::Stereo.channels(), THREAD_CAPACITY).unwrap();
    let writer = thread::spawn(move || {
        for frame_index in 0..THREAD_FRAME_COUNT {
            let value = frame_index as f32 / THREAD_FRAME_COUNT as f32;
            let frame = [value, -value];
            loop {
                match producer.push_interleaved(&frame) {
                    Ok(1) => break,
                    Err(PcmStreamError::Full) => thread::yield_now(),
                    other => panic!("unexpected producer result: {other:?}"),
                }
            }
        }
        assert_eq!(producer.stats().frames_published, THREAD_FRAME_COUNT as u64);
    });
    let reader = thread::spawn(move || {
        let mut received = 0;
        let mut frame = [MARKER; STEREO_SAMPLE_COUNT];
        loop {
            let read = consumer.pop_interleaved(&mut frame, PcmUnderflow::LeaveUnfilled).unwrap();
            if read.frames_read == 1 {
                let expected = received as f32 / THREAD_FRAME_COUNT as f32;
                assert_eq!(frame.map(f32::to_bits), [expected, -expected].map(f32::to_bits));
                received += 1;
            }
            if read.producer_closed { break; }
            if read.frames_read == 0 { thread::yield_now(); }
        }
        assert_eq!(received, THREAD_FRAME_COUNT);
        assert_eq!(consumer.stats().frames_read, THREAD_FRAME_COUNT as u64);
    });
    writer.join().unwrap();
    reader.join().unwrap();
}

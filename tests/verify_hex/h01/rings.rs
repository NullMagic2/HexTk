//! Module: hex_toolkit.tests.verify_hex.h01.rings
//! Purpose: Prove bounded PCM ring transport, notified ring wakes and the FLOAT frame pool.
//! Created: 2026-11-18
//! Architecture: Known interleaved vectors pass through pcm_stream and pcm_notified_stream
//! endpoints on this thread; counting wakers observe notification order. The frame pool is
//! driven through acquire, write, drop and close without any native device.

use crate::hex_h01_support::{STEREO, counting_waker};
use hex_toolkit::ChannelPosition::{FrontCenter, FrontLeft, FrontRight};
use hex_toolkit::{
    MAX_PCM_FRAME_POOL_BLOCKS, MAX_PCM_FRAMES, MAX_PCM_STREAM_CHANNELS, PcmFramePool,
    PcmFramePoolError, PcmStreamError, PcmUnderflow, SoundMode, pcm_notified_stream, pcm_stream,
};
use std::task::Poll;
use std::thread;

const CAPACITY: usize = 4;
const MARKER: f32 = 0.875;
const FRAME_A: [f32; 2] = [0.25, -0.25];
const FRAME_B: [f32; 2] = [0.5, -0.5];
const FRAME_C: [f32; 2] = [0.75, -0.75];
const STEREO_SAMPLES: usize = 2;
const THREAD_FRAMES: usize = 4_096;
const POOL_FRAMES: usize = 8;
const SHORT_EXTENT: usize = 2;
const LONG_EXTENT: usize = 5;

fn frames(list: &[[f32; 2]]) -> Vec<f32> {
    list.iter().flatten().copied().collect()
}

#[test]
fn ring_configuration_rejects_bad_maps_and_capacities_and_keeps_order() {
    assert_eq!(
        pcm_stream(&[], CAPACITY).err(),
        Some(PcmStreamError::InvalidChannelMap)
    );
    let duplicate = [FrontLeft, FrontRight, FrontLeft];
    assert_eq!(
        pcm_stream(&duplicate, CAPACITY).err(),
        Some(PcmStreamError::InvalidChannelMap)
    );
    let mut oversized = SoundMode::Surround71.channels().to_vec();
    oversized.push(hex_toolkit::ChannelPosition::RearLeftCenter);
    assert_eq!(oversized.len(), MAX_PCM_STREAM_CHANNELS + 1);
    assert_eq!(
        pcm_stream(&oversized, CAPACITY).err(),
        Some(PcmStreamError::InvalidChannelMap)
    );
    assert_eq!(
        pcm_stream(&STEREO, 0).err(),
        Some(PcmStreamError::InvalidCapacity)
    );
    assert_eq!(
        pcm_stream(&STEREO, MAX_PCM_FRAMES + 1).err(),
        Some(PcmStreamError::InvalidCapacity)
    );

    let (producer, consumer) = pcm_stream(&[FrontCenter], MAX_PCM_FRAMES).unwrap();
    assert_eq!(producer.capacity_frames(), MAX_PCM_FRAMES);
    assert_eq!(producer.writable_frames(), Ok(MAX_PCM_FRAMES));
    assert_eq!(consumer.readiness().frames_available, 0);

    let reversed = [FrontRight, FrontLeft];
    let (producer, consumer) = pcm_stream(&reversed, CAPACITY).unwrap();
    assert_eq!(producer.channels(), reversed);
    assert_eq!(consumer.channels(), reversed);
    assert_eq!(consumer.capacity_frames(), CAPACITY);
    drop(producer);
    assert!(consumer.readiness().producer_closed);
}

#[test]
fn ring_whole_frame_publication_validates_before_publishing_and_reports_backpressure() {
    let (mut producer, mut consumer) = pcm_stream(&STEREO, CAPACITY).unwrap();
    assert_eq!(
        producer.push_interleaved(&[0.0; 3]),
        Err(PcmStreamError::InvalidFrameShape)
    );
    let too_large = vec![0.0; (CAPACITY + 1) * STEREO_SAMPLES];
    assert_eq!(
        producer.push_interleaved(&too_large),
        Err(PcmStreamError::RequestTooLarge)
    );
    for invalid in [f32::NAN, f32::INFINITY, 1.5, -1.0001] {
        let samples = [0.25, 0.25, 0.5, invalid];
        assert_eq!(
            producer.push_interleaved(&samples),
            Err(PcmStreamError::InvalidSample)
        );
    }
    assert_eq!(producer.stats().frames_published, 0);
    assert_eq!(consumer.readiness().frames_available, 0);

    assert_eq!(
        producer.push_interleaved(&frames(&[FRAME_A, FRAME_B, FRAME_C])),
        Ok(3)
    );
    assert_eq!(producer.writable_frames(), Ok(1));
    let two = frames(&[FRAME_A, FRAME_B]);
    assert_eq!(producer.push_interleaved(&two), Err(PcmStreamError::Full));
    assert_eq!(producer.stats().backpressure_events, 1);
    assert_eq!(producer.push_interleaved(&[]), Ok(0));
    assert_eq!(producer.stats().frames_published, 3);
    assert_eq!(consumer.readiness().frames_available, 3);

    let mut output = [MARKER; STEREO_SAMPLES * 3];
    let read = consumer
        .pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert_eq!(read.frames_read, 3);
    assert_eq!(output.to_vec(), frames(&[FRAME_A, FRAME_B, FRAME_C]));

    drop(consumer);
    assert_eq!(
        producer.writable_frames(),
        Err(PcmStreamError::ConsumerClosed)
    );
    assert_eq!(
        producer.push_interleaved(&FRAME_A),
        Err(PcmStreamError::ConsumerClosed)
    );
    let full = vec![0.0; (CAPACITY + 1) * STEREO_SAMPLES];
    assert_eq!(
        producer.push_interleaved(&full),
        Err(PcmStreamError::RequestTooLarge)
    );
}

#[test]
fn ring_caller_buffers_keep_or_silence_unfilled_frames_and_reject_atomically() {
    let (mut producer, mut consumer) = pcm_stream(&STEREO, CAPACITY).unwrap();
    producer.push_interleaved(&FRAME_A).unwrap();
    let mut output = [MARKER; STEREO_SAMPLES * 3];
    let read = consumer
        .pop_interleaved(&mut output, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert_eq!((read.frames_read, read.frames_silenced), (1, 0));
    assert_eq!(output[..2], FRAME_A);
    assert_eq!(output[2..], [MARKER; STEREO_SAMPLES * 2]);

    producer.push_interleaved(&FRAME_B).unwrap();
    let mut output = [MARKER; STEREO_SAMPLES * 3];
    let read = consumer
        .pop_interleaved(&mut output, PcmUnderflow::Silence)
        .unwrap();
    assert_eq!((read.frames_read, read.frames_silenced), (1, 2));
    assert_eq!(output[..2], FRAME_B);
    assert!(output[2..].iter().all(|sample| sample.to_bits() == 0));

    producer.push_interleaved(&FRAME_C).unwrap();
    let mut odd = [MARKER; 3];
    assert_eq!(
        consumer.pop_interleaved(&mut odd, PcmUnderflow::Silence),
        Err(PcmStreamError::InvalidFrameShape)
    );
    assert_eq!(odd, [MARKER; 3]);
    let mut oversized = vec![MARKER; (CAPACITY + 1) * STEREO_SAMPLES];
    assert_eq!(
        consumer.pop_interleaved(&mut oversized, PcmUnderflow::Silence),
        Err(PcmStreamError::RequestTooLarge)
    );
    assert!(oversized.iter().all(|sample| *sample == MARKER));
    assert_eq!(consumer.readiness().frames_available, 1);

    let stats = consumer.stats();
    assert_eq!(
        (
            stats.frames_read,
            stats.underflow_events,
            stats.frames_silenced
        ),
        (2, 2, 2)
    );
    let mut empty: [f32; 0] = [];
    let read = consumer
        .pop_interleaved(&mut empty, PcmUnderflow::Silence)
        .unwrap();
    assert_eq!((read.frames_read, read.frames_silenced), (0, 0));
    assert_eq!(consumer.stats().underflow_events, 2);
}

#[test]
fn ring_readiness_is_nonconsuming_and_reports_closure_with_retained_frames() {
    let (mut producer, mut consumer) = pcm_stream(&STEREO, CAPACITY).unwrap();
    let initial = consumer.readiness();
    assert_eq!(
        (initial.frames_available, initial.producer_closed),
        (0, false)
    );
    producer
        .push_interleaved(&frames(&[FRAME_A, FRAME_B]))
        .unwrap();
    for _ in 0..3 {
        assert_eq!(consumer.readiness().frames_available, 2);
    }
    assert_eq!(consumer.stats().frames_read, 0);
    drop(producer);
    let closed = consumer.readiness();
    assert_eq!((closed.frames_available, closed.producer_closed), (2, true));

    let mut one = [0.0; STEREO_SAMPLES];
    let read = consumer
        .pop_interleaved(&mut one, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert!(
        !read.producer_closed,
        "a retained frame remains after this read"
    );
    let read = consumer
        .pop_interleaved(&mut one, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert_eq!(one, FRAME_B);
    assert!(read.producer_closed);
    assert_eq!(consumer.readiness().frames_available, 0);
}

#[test]
fn ring_transfers_known_frames_in_order_across_threads_with_wrapping_cursors() {
    let (mut producer, mut consumer) = pcm_stream(&[FrontCenter], CAPACITY).unwrap();
    let writer = thread::spawn(move || {
        let mut next = 0;
        while next < THREAD_FRAMES {
            let sample = next as f32 / THREAD_FRAMES as f32;
            match producer.push_interleaved(&[sample]) {
                Ok(1) => next += 1,
                Err(PcmStreamError::Full) => thread::yield_now(),
                other => panic!("unexpected push result {other:?}"),
            }
        }
        producer.stats()
    });
    let mut received = Vec::with_capacity(THREAD_FRAMES);
    let mut buffer = [0.0; CAPACITY];
    loop {
        let read = consumer
            .pop_interleaved(&mut buffer, PcmUnderflow::LeaveUnfilled)
            .unwrap();
        received.extend_from_slice(&buffer[..read.frames_read]);
        if read.producer_closed {
            break;
        }
        if read.frames_read == 0 {
            thread::yield_now();
        }
    }
    let stats = writer.join().unwrap();
    assert_eq!(stats.frames_published, THREAD_FRAMES as u64);
    assert_eq!(received.len(), THREAD_FRAMES);
    for (index, sample) in received.iter().enumerate() {
        assert_eq!(*sample, index as f32 / THREAD_FRAMES as f32);
    }
}

#[test]
fn notified_ring_wakes_consumer_after_publication_and_reads_known_frames() {
    let (mut producer, mut consumer) = pcm_notified_stream(&STEREO, CAPACITY).unwrap();
    assert_eq!(producer.channels(), STEREO);
    assert_eq!(consumer.capacity_frames(), CAPACITY);
    let (wake, waker) = counting_waker();
    let mut output = [MARKER; STEREO_SAMPLES * 2];
    let mut context = std::task::Context::from_waker(&waker);
    assert!(
        consumer
            .poll_pop_interleaved(&mut context, &mut output)
            .is_pending()
    );
    assert_eq!(output, [MARKER; STEREO_SAMPLES * 2]);
    assert_eq!(wake.count(), 0);

    assert_eq!(producer.push_interleaved(&[]), Ok(0));
    assert_eq!(wake.count(), 0, "an empty push publishes nothing");
    assert_eq!(producer.push_interleaved(&FRAME_A), Ok(1));
    assert_eq!(wake.count(), 1);
    producer.push_interleaved(&FRAME_B).unwrap();
    assert_eq!(
        wake.count(),
        1,
        "the single readable registration was consumed"
    );

    match consumer.poll_pop_interleaved(&mut context, &mut output) {
        Poll::Ready(Ok(read)) => assert_eq!(read.frames_read, 2),
        other => panic!("expected published frames, got {other:?}"),
    }
    assert_eq!(output.to_vec(), frames(&[FRAME_A, FRAME_B]));
    let mut empty: [f32; 0] = [];
    match consumer.poll_pop_interleaved(&mut context, &mut empty) {
        Poll::Ready(Ok(read)) => assert_eq!(read.frames_read, 0),
        other => panic!("empty request must complete at once, got {other:?}"),
    }
    assert_eq!(producer.stats().frames_published, 2);
    assert_eq!(consumer.stats().frames_read, 2);
}

#[test]
fn notified_ring_capacity_release_wakes_the_writable_waiter() {
    let (mut producer, mut consumer) = pcm_notified_stream(&STEREO, CAPACITY).unwrap();
    producer
        .push_interleaved(&frames(&[FRAME_A, FRAME_B, FRAME_C, FRAME_A]))
        .unwrap();
    let (wake, waker) = counting_waker();
    let mut context = std::task::Context::from_waker(&waker);
    assert!(producer.poll_writable(&mut context, 2).is_pending());
    assert_eq!(
        producer.poll_writable(&mut context, CAPACITY + 1),
        Poll::Ready(Err(PcmStreamError::RequestTooLarge))
    );
    assert!(producer.poll_writable(&mut context, 2).is_pending());

    let mut one = [0.0; STEREO_SAMPLES];
    consumer
        .pop_interleaved(&mut one, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert_eq!(wake.count(), 1);
    assert!(producer.poll_writable(&mut context, 2).is_pending());
    consumer
        .pop_interleaved(&mut one, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert_eq!(wake.count(), 2);
    assert_eq!(producer.poll_writable(&mut context, 2), Poll::Ready(Ok(())));
    assert_eq!(producer.writable_frames(), Ok(2));

    let mut drain = [MARKER; STEREO_SAMPLES * 4];
    let read = consumer
        .pop_interleaved(&mut drain, PcmUnderflow::Silence)
        .unwrap();
    assert_eq!((read.frames_read, read.frames_silenced), (2, 2));
    assert_eq!(
        wake.count(),
        2,
        "a ready poll removed the writable registration"
    );
}

#[test]
fn notified_ring_endpoint_death_publishes_before_waking_the_counterpart() {
    let (mut producer, mut consumer) = pcm_notified_stream(&STEREO, CAPACITY).unwrap();
    producer.push_interleaved(&FRAME_C).unwrap();
    let mut output = [MARKER; STEREO_SAMPLES * 2];
    let (wake, waker) = counting_waker();
    let mut context = std::task::Context::from_waker(&waker);
    match consumer.poll_pop_interleaved(&mut context, &mut output) {
        Poll::Ready(Ok(read)) => assert_eq!((read.frames_read, read.producer_closed), (1, false)),
        other => panic!("expected the retained frame, got {other:?}"),
    }
    assert!(
        consumer
            .poll_pop_interleaved(&mut context, &mut output)
            .is_pending()
    );
    drop(producer);
    assert_eq!(wake.count(), 1);
    match consumer.poll_pop_interleaved(&mut context, &mut output) {
        Poll::Ready(Ok(read)) => assert_eq!((read.frames_read, read.producer_closed), (0, true)),
        other => panic!("expected producer closure, got {other:?}"),
    }

    let (mut producer, consumer) = pcm_notified_stream(&STEREO, CAPACITY).unwrap();
    let (closed_wake, closed_waker) = counting_waker();
    let mut closed_context = std::task::Context::from_waker(&closed_waker);
    assert!(
        producer
            .poll_consumer_closed(&mut closed_context)
            .is_pending()
    );
    drop(consumer);
    assert_eq!(closed_wake.count(), 1);
    assert_eq!(
        producer.poll_consumer_closed(&mut closed_context),
        Poll::Ready(())
    );
    assert_eq!(
        producer.poll_writable(&mut closed_context, 1),
        Poll::Ready(Err(PcmStreamError::ConsumerClosed))
    );
    assert_eq!(
        producer.push_interleaved(&FRAME_A),
        Err(PcmStreamError::ConsumerClosed)
    );
}

#[test]
fn notified_ring_keeps_one_waiter_per_endpoint_and_clear_removes_it() {
    let (mut producer, mut consumer) = pcm_notified_stream(&STEREO, CAPACITY).unwrap();
    let (old_wake, old_waker) = counting_waker();
    let (new_wake, new_waker) = counting_waker();
    let mut output = [0.0; STEREO_SAMPLES];
    let mut old_context = std::task::Context::from_waker(&old_waker);
    let mut new_context = std::task::Context::from_waker(&new_waker);
    assert!(
        consumer
            .poll_pop_interleaved(&mut old_context, &mut output)
            .is_pending()
    );
    assert!(
        consumer
            .poll_pop_interleaved(&mut new_context, &mut output)
            .is_pending()
    );
    producer.push_interleaved(&FRAME_A).unwrap();
    assert_eq!((old_wake.count(), new_wake.count()), (0, 1));

    let mut drain = [0.0; STEREO_SAMPLES];
    consumer
        .pop_interleaved(&mut drain, PcmUnderflow::LeaveUnfilled)
        .unwrap();
    assert!(
        consumer
            .poll_pop_interleaved(&mut new_context, &mut output)
            .is_pending()
    );
    consumer.clear_waiter();
    producer.push_interleaved(&FRAME_B).unwrap();
    assert_eq!(new_wake.count(), 1, "a cleared registration is never woken");
    assert!(format!("{producer:?}").contains("PcmNotifiedProducer"));
    assert!(format!("{consumer:?}").contains("capacity_frames"));
}

#[test]
fn frame_pool_allocates_one_through_sixteen_blocks_for_exact_unique_maps() {
    assert_eq!(MAX_PCM_FRAME_POOL_BLOCKS, 16);
    assert_eq!(
        PcmFramePool::new(&STEREO, 0, POOL_FRAMES).err(),
        Some(PcmFramePoolError::InvalidCapacity)
    );
    assert_eq!(
        PcmFramePool::new(&STEREO, MAX_PCM_FRAME_POOL_BLOCKS + 1, POOL_FRAMES).err(),
        Some(PcmFramePoolError::InvalidCapacity)
    );
    assert_eq!(
        PcmFramePool::new(&STEREO, 1, 0).err(),
        Some(PcmFramePoolError::InvalidCapacity)
    );
    assert_eq!(
        PcmFramePool::new(&STEREO, 1, MAX_PCM_FRAMES + 1).err(),
        Some(PcmFramePoolError::InvalidCapacity)
    );
    assert_eq!(
        PcmFramePool::new(&[FrontLeft, FrontLeft], 1, POOL_FRAMES).err(),
        Some(PcmFramePoolError::InvalidChannelMap)
    );
    assert_eq!(
        PcmFramePool::new(&[], 1, POOL_FRAMES).err(),
        Some(PcmFramePoolError::InvalidChannelMap)
    );

    let reversed = [FrontRight, FrontLeft];
    let pool = PcmFramePool::new(&reversed, MAX_PCM_FRAME_POOL_BLOCKS, POOL_FRAMES).unwrap();
    assert_eq!(pool.channels(), reversed);
    assert_eq!(pool.capacity_frames(), POOL_FRAMES);
    assert_eq!(pool.available_blocks(), MAX_PCM_FRAME_POOL_BLOCKS);
    let lease = pool.acquire(POOL_FRAMES).unwrap();
    assert_eq!(lease.channels(), reversed);
    assert_eq!(lease.capacity_frames(), POOL_FRAMES);
    assert!(
        lease
            .samples()
            .unwrap()
            .iter()
            .all(|sample| sample.to_bits() == 0)
    );
    assert_eq!(pool.available_blocks(), MAX_PCM_FRAME_POOL_BLOCKS - 1);
}

#[test]
fn frame_pool_lease_exposes_requested_prefix_preserving_reused_data_and_zeroing_growth() {
    let pool = PcmFramePool::new(&STEREO, 1, POOL_FRAMES).unwrap();
    assert_eq!(
        pool.acquire(POOL_FRAMES + 1).err(),
        Some(PcmFramePoolError::InvalidExtent)
    );
    let mut lease = pool.acquire(SHORT_EXTENT).unwrap();
    assert_eq!(lease.requested_frames(), SHORT_EXTENT);
    assert_eq!(
        lease.samples().unwrap().len(),
        SHORT_EXTENT * STEREO_SAMPLES
    );
    lease
        .samples_mut()
        .unwrap()
        .copy_from_slice(&frames(&[FRAME_A, FRAME_B]));
    assert!(format!("{lease:?}").contains("requested_frames"));
    assert!(lease.recycle().is_ok());
    assert_eq!(pool.available_blocks(), 1);

    let lease = pool.acquire(LONG_EXTENT).unwrap();
    let samples = lease.samples().unwrap();
    assert_eq!(samples.len(), LONG_EXTENT * STEREO_SAMPLES);
    assert_eq!(samples[..4].to_vec(), frames(&[FRAME_A, FRAME_B]));
    assert!(samples[4..].iter().all(|sample| sample.to_bits() == 0));
    drop(lease);

    let lease = pool.acquire(1).unwrap();
    assert_eq!(lease.samples().unwrap(), FRAME_A);
    drop(lease);
    let empty = pool.acquire(0).unwrap();
    assert_eq!(empty.samples().unwrap().len(), 0);
    drop(empty);
    let regrown = pool.acquire(1).unwrap();
    assert!(
        regrown
            .samples()
            .unwrap()
            .iter()
            .all(|sample| sample.to_bits() == 0)
    );
}

#[test]
fn frame_pool_close_and_exhaustion_refuse_acquisition_while_leases_keep_storage() {
    let pool = PcmFramePool::new(&STEREO, 2, POOL_FRAMES).unwrap();
    let mut first = pool.acquire(1).unwrap();
    let second = pool.acquire(1).unwrap();
    assert_eq!(pool.acquire(1).err(), Some(PcmFramePoolError::Unavailable));
    first.samples_mut().unwrap().copy_from_slice(&FRAME_C);
    drop(second);
    assert_eq!(pool.available_blocks(), 1);

    pool.close();
    pool.close();
    assert_eq!(pool.acquire(1).err(), Some(PcmFramePoolError::Closed));
    assert_eq!(
        first.samples().unwrap(),
        FRAME_C,
        "close leaves outstanding storage intact"
    );
    drop(pool);
    assert_eq!(first.samples().unwrap(), FRAME_C);
    assert!(
        first.recycle().is_ok(),
        "a lease outliving its pool still releases safely"
    );
}

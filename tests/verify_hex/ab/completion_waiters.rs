//! Module: hex_toolkit.tests.verify_hex.ab.completion_waiters
//! Purpose: Prove the eight-registration bound of AudioPcmWorker completion waiters: a ninth
//! registration is refused without storage, a freed slot is reusable with a new id, and every
//! registered waiter is woken on completion.
//! Created: 2026-12-04
//! Architecture: A PCM worker on a fake playback node; futures are polled by hand with counting
//! wakers so registration and wake order are observable.

use crate::fake_alsa::harness::{assert_clean_process, block_on, eventually};
use crate::hex_a3_support::{pcm, worker};
use hex_toolkit::audio_pcm_worker::MAX_PCM_COMPLETION_WAITERS;
use hex_toolkit::{
    AudioPcmAccess, AudioPcmDirection, AudioPcmFormat, AudioPcmWorkerCompletionError,
};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll, Wake, Waker};

#[derive(Default)]
struct Counter(AtomicUsize);

impl Wake for Counter {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

fn poll<F: Future + Unpin>(future: &mut F, counter: &Arc<Counter>) -> Poll<F::Output> {
    let waker = Waker::from(counter.clone());
    Pin::new(future).poll(&mut Context::from_waker(&waker))
}

#[test]
fn completion_waiters_are_bounded_to_eight_registrations_without_lost_wakes() {
    let pcm = pcm(AudioPcmDirection::Playback);
    let worker = worker(&pcm, AudioPcmFormat::FloatLe, AudioPcmAccess::RwInterleaved);
    let counters: Vec<Arc<Counter>> = (0..=MAX_PCM_COMPLETION_WAITERS)
        .map(|_| Arc::new(Counter::default()))
        .collect();
    let mut futures: Vec<_> = (0..=MAX_PCM_COMPLETION_WAITERS)
        .map(|_| worker.completion())
        .collect();
    for index in 0..MAX_PCM_COMPLETION_WAITERS {
        assert!(poll(&mut futures[index], &counters[index]).is_pending());
    }
    let extra = MAX_PCM_COMPLETION_WAITERS;
    assert_eq!(
        poll(&mut futures[extra], &counters[extra]),
        Poll::Ready(Err(AudioPcmWorkerCompletionError::WaiterLimit))
    );
    assert!(
        poll(&mut futures[0], &counters[0]).is_pending(),
        "a registered waiter re-polls without a new slot"
    );
    drop(futures.remove(1));
    let extra = extra - 1;
    assert!(
        poll(&mut futures[extra], &counters[MAX_PCM_COMPLETION_WAITERS]).is_pending(),
        "a freed slot accepts the refused future"
    );
    worker.request_shutdown();
    let registered: Vec<&Arc<Counter>> = counters
        .iter()
        .enumerate()
        .filter(|(index, _)| *index != 1)
        .map(|(_, counter)| counter)
        .collect();
    assert_eq!(registered.len(), MAX_PCM_COMPLETION_WAITERS);
    assert!(
        eventually(|| registered
            .iter()
            .all(|counter| counter.0.load(Ordering::SeqCst) > 0)),
        "every registered waiter is woken once the worker returns"
    );
    assert_eq!(
        counters[1].0.load(Ordering::SeqCst),
        0,
        "the dropped waiter is gone"
    );
    for future in futures.iter_mut() {
        assert_eq!(block_on(&mut *future), Ok(()));
    }
    drop(worker);
    assert_clean_process();
}

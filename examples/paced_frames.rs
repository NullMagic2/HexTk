//! Module: hex_toolkit::examples::paced_frames
//! Purpose: Connect synthetic frame deadlines with real owned render futures.
//! Created: 2026-10-05
//! Architecture: Synthetic caller deadlines drive FrameQueue rendering; captured frames are
//! headless.

use hex_toolkit::{FrameCadence, FrameFeedback, FramePacer, FramePacingConfig,
    FrameQueue, PacingDecision, PixelDimensions, ProfiledColor, RenderRequest,
    RenderSettings, RgbProfile, RgbaPixel};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread;

const REFRESH_HZ: u32 = 60;
const RENDER_LEAD_NS: u64 = 2_000_000;
const SYNTHETIC_LATENCY_NS: u64 = 1_000_000;
const DEMONSTRATION_FRAMES: usize = 3;
const FRAME_SIDE: u32 = 8;

struct ThreadWake(thread::Thread);

impl Wake for ThreadWake {
    fn wake(self: Arc<Self>) { self.0.unpark(); }

    fn wake_by_ref(self: &Arc<Self>) { self.0.unpark(); }
}

fn main() {
    let config = FramePacingConfig::new(FrameCadence::from_refresh_rate(REFRESH_HZ, 1).unwrap(),
        RENDER_LEAD_NS, DEMONSTRATION_FRAMES).unwrap();
    let mut pacer = FramePacer::new(config, 0).unwrap();
    let queue = FrameQueue::new().unwrap();
    let waker = Waker::from(Arc::new(ThreadWake(thread::current())));
    for _ in 0..DEMONSTRATION_FRAMES {
        let now = pacer.next_deadline_ns().unwrap() - RENDER_LEAD_NS;
        let PacingDecision::Ready(opportunity) = pacer.request(now).unwrap() else {
            panic!("synthetic fixture must issue one due frame");
        };
        let mut future = queue.submit(RenderRequest {
            logical_dimensions: PixelDimensions::new(FRAME_SIDE, FRAME_SIDE).unwrap(),
            background: ProfiledColor::from_pixel(RgbaPixel::BLACK, RgbProfile::Srgb),
            fills: Vec::new(), settings: RenderSettings::default(),
        }).expect("submit bounded headless frame");
        let frame = loop {
            match Pin::new(&mut future).poll(&mut Context::from_waker(&waker)) {
                Poll::Ready(result) => break result.expect("complete headless frame"),
                Poll::Pending => thread::park(),
            }
        };
        // Headless output is intentionally not presented. Feedback timestamps
        // are synthetic fixtures, not GPU or display latency measurements.
        pacer.complete(opportunity.id, now + SYNTHETIC_LATENCY_NS, FrameFeedback::Dropped).unwrap();
        println!("Synthetic slot {} deadline {} ns; actual renderer {:?}/{:?}; headless pixels captured",
            opportunity.slot, opportunity.deadline_ns, frame.report.backend, frame.report.technique);
    }
    queue.request_shutdown();
    println!("Synthetic pacing metrics only: {:?}", pacer.metrics());
}

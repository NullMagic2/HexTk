//! Module: hex_toolkit.tests.verify_gdk.g04.clock
//! Purpose: Prove the GDK frame clock and frame timings: phase order and selection, the layout
//! repeat limit, updating, frame time, the sixteen-frame history, presentation feedback, refresh
//! prediction, reentrant handlers and the lifetime of clocks and timings.
//! Created: 2026-11-21
//! Architecture: Clocks read a test-controlled microsecond source and are driven explicitly, so
//! every frame is deterministic. GTK facts come from V/probes/g04/clock_probe.c on a private
//! Xvfb (GTK 3.24.52): counter -1 before the first frame, history start counter + 1 - frames,
//! sixteen timings kept, at most four layout passes, 16667 us default refresh interval.

use hex_toolkit::frame_pacing::{GDK_DEFAULT_REFRESH_INTERVAL_US, GDK_FRAME_HISTORY_LENGTH};
use hex_toolkit::{GdkFrameClock, GdkFrameClockError, GdkFramePhase, GdkFramePhases};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const START_US: i64 = 1_000_000;
const REFRESH: i64 = GDK_DEFAULT_REFRESH_INTERVAL_US;
const ALL_PHASES: [GdkFramePhase; 7] = [
    GdkFramePhase::FlushEvents,
    GdkFramePhase::BeforePaint,
    GdkFramePhase::Update,
    GdkFramePhase::Layout,
    GdkFramePhase::Paint,
    GdkFramePhase::AfterPaint,
    GdkFramePhase::ResumeEvents,
];

/// A clock on a settable microsecond source.
struct TestClock {
    clock: GdkFrameClock,
    now: Rc<Cell<i64>>,
}

impl TestClock {
    fn new() -> Self {
        let now = Rc::new(Cell::new(START_US));
        let source = now.clone();
        Self {
            clock: GdkFrameClock::with_source(move || source.get()),
            now,
        }
    }

    fn advance(&self, microseconds: i64) {
        self.now.set(self.now.get() + microseconds);
    }

    /// Drives at the current source time; true when a frame or event phase ran.
    fn drive(&self) -> bool {
        self.clock.drive().expect("the clock drives")
    }

    /// Drives at the next wakeup, moving the source there first.
    fn drive_due(&self) -> bool {
        match self.clock.next_wakeup_us() {
            Some(due) => {
                self.now.set(self.now.get().max(due));
                self.drive()
            }
            None => false,
        }
    }
}

fn phases(list: &[GdkFramePhase]) -> GdkFramePhases {
    list.iter().fold(GdkFramePhases::NONE, |all, phase| {
        all.union(GdkFramePhases::phase(*phase))
    })
}

fn name(phase: GdkFramePhase) -> &'static str {
    match phase {
        GdkFramePhase::FlushEvents => "flush-events",
        GdkFramePhase::BeforePaint => "before-paint",
        GdkFramePhase::Update => "update",
        GdkFramePhase::Layout => "layout",
        GdkFramePhase::Paint => "paint",
        GdkFramePhase::AfterPaint => "after-paint",
        GdkFramePhase::ResumeEvents => "resume-events",
    }
}

/// Records "SIGNAL@COUNTER" for every phase signal of the clock.
fn record(clock: &GdkFrameClock) -> Rc<RefCell<Vec<String>>> {
    let log = Rc::new(RefCell::new(Vec::new()));
    for phase in ALL_PHASES {
        let log = log.clone();
        clock.connect_phase(phase, move |clock| {
            log.borrow_mut()
                .push(format!("{}@{}", name(phase), clock.get_frame_counter()));
        });
    }
    log
}

fn take(log: &Rc<RefCell<Vec<String>>>) -> Vec<String> {
    std::mem::take(&mut *log.borrow_mut())
}

#[test]
fn a_fresh_clock_has_no_frame_history_or_wakeup() {
    let test = TestClock::new();
    let clock = &test.clock;
    assert_eq!(clock.get_frame_counter(), -1, "GTK starts at -1");
    assert_eq!(clock.get_history_start(), 0, "counter + 1 with no frames");
    assert!(clock.get_current_timings().is_none());
    for counter in [-1, 0, 1, i64::MIN, i64::MAX] {
        assert!(clock.get_timings(counter).is_none(), "{counter}");
    }
    let info = clock.get_refresh_info(START_US);
    assert_eq!(info.refresh_interval_us, REFRESH);
    assert_eq!(info.predicted_presentation_time_us, 0);
    assert_eq!(clock.get_refresh_info(0), info, "any base time");
    assert_eq!(clock.next_wakeup_us(), None);
    assert!(!test.drive(), "nothing is due");
    assert_eq!(clock.get_frame_time(), Ok(START_US), "outside a frame: now");
    // An empty request schedules nothing; out-of-range phase bits are refused.
    clock.request_phase(GdkFramePhases::NONE).unwrap();
    assert_eq!(clock.next_wakeup_us(), None);
    assert_eq!(
        GdkFramePhases::from_bits(1 << 7),
        Err(GdkFrameClockError::InvalidPhase)
    );
    assert_eq!(
        GdkFramePhases::from_bits(0x7f).unwrap(),
        phases(&ALL_PHASES)
    );
    assert_eq!(clock.get_frame_counter(), -1, "nothing ran");
}

#[test]
fn every_requested_phase_runs_in_gdk_order_in_one_frame() {
    let test = TestClock::new();
    let log = record(&test.clock);
    test.clock.request_phase(phases(&ALL_PHASES)).unwrap();
    assert_eq!(test.clock.next_wakeup_us(), Some(START_US), "due at once");
    assert!(test.drive());
    assert_eq!(
        take(&log),
        [
            "flush-events@-1",
            "before-paint@0",
            "update@0",
            "layout@0",
            "paint@0",
            "after-paint@0",
            "resume-events@0",
        ],
        "flush-events precedes the frame, resume-events follows it"
    );
    assert_eq!(test.clock.get_frame_counter(), 0);
    assert_eq!(test.clock.next_wakeup_us(), None, "all requests consumed");
    assert!(!test.drive(), "no second frame");
    assert!(take(&log).is_empty());
}

#[test]
fn only_requested_phases_run_and_frame_phases_start_frames() {
    let test = TestClock::new();
    let log = record(&test.clock);
    let run = |list: &[GdkFramePhase]| {
        test.advance(REFRESH * 2);
        test.clock.request_phase(phases(list)).unwrap();
        assert!(test.drive_due());
        take(&log)
    };
    // Event phases alone do not begin a frame.
    assert_eq!(run(&[GdkFramePhase::FlushEvents]), ["flush-events@-1"]);
    assert_eq!(run(&[GdkFramePhase::ResumeEvents]), ["resume-events@-1"]);
    assert_eq!(test.clock.get_frame_counter(), -1);
    // Any frame phase begins a frame with before-paint and after-paint around it (probe).
    assert_eq!(
        run(&[GdkFramePhase::BeforePaint]),
        ["before-paint@0", "after-paint@0"]
    );
    assert_eq!(
        run(&[GdkFramePhase::Update]),
        ["before-paint@1", "update@1", "after-paint@1"]
    );
    assert_eq!(
        run(&[GdkFramePhase::Paint]),
        ["before-paint@2", "paint@2", "after-paint@2"]
    );
    assert_eq!(
        run(&[GdkFramePhase::AfterPaint]),
        ["before-paint@3", "after-paint@3"]
    );
    assert_eq!(
        run(&[GdkFramePhase::Layout, GdkFramePhase::Paint]),
        ["before-paint@4", "layout@4", "paint@4", "after-paint@4"]
    );
    assert_eq!(test.clock.get_frame_counter(), 4);
}

#[test]
fn layout_repeats_at_most_four_times_per_frame_and_continues_next_frame() {
    let test = TestClock::new();
    let log = record(&test.clock);
    let remaining = Rc::new(Cell::new(10));
    let counter = remaining.clone();
    test.clock
        .connect_phase(GdkFramePhase::Layout, move |clock| {
            if counter.get() > 0 {
                counter.set(counter.get() - 1);
                let layout = GdkFramePhases::phase(GdkFramePhase::Layout);
                clock.request_phase(layout).unwrap();
            }
        });
    test.clock
        .request_phase(GdkFramePhases::phase(GdkFramePhase::Layout))
        .unwrap();
    let mut layouts_per_frame = Vec::new();
    while test.drive_due() {
        let frame = take(&log);
        layouts_per_frame.push(
            frame
                .iter()
                .filter(|entry| entry.starts_with("layout"))
                .count(),
        );
        assert_eq!(
            frame.first().map(String::as_str),
            Some(&*format!("before-paint@{}", test.clock.get_frame_counter()))
        );
        assert!(
            frame
                .last()
                .is_some_and(|entry| entry.starts_with("after-paint"))
        );
        assert!(layouts_per_frame.len() < 10, "the requests run out");
    }
    // Eleven layout passes (the request plus ten re-requests), as GTK: 4, 4 and 3 per frame.
    assert_eq!(layouts_per_frame, [4, 4, 3]);
    assert_eq!(remaining.get(), 0);
}

#[test]
fn handlers_requesting_phases_are_served_in_the_same_or_the_next_frame() {
    let test = TestClock::new();
    let log = record(&test.clock);
    let once = Rc::new(Cell::new(true));
    let first = once.clone();
    // A later phase requested from before-paint runs within the same frame.
    test.clock
        .connect_phase(GdkFramePhase::BeforePaint, move |clock| {
            if first.replace(false) {
                let later = phases(&[GdkFramePhase::Update, GdkFramePhase::Paint]);
                clock.request_phase(later).unwrap();
            }
        });
    let repaint = Rc::new(Cell::new(true));
    let again = repaint.clone();
    // Paint requested from paint itself waits for the next frame (probe: "paint rerequest").
    test.clock
        .connect_phase(GdkFramePhase::Paint, move |clock| {
            if again.replace(false) {
                let paint = GdkFramePhases::phase(GdkFramePhase::Paint);
                clock.request_phase(paint).unwrap();
            }
        });
    test.clock
        .request_phase(GdkFramePhases::phase(GdkFramePhase::BeforePaint))
        .unwrap();
    assert!(test.drive_due());
    assert_eq!(
        take(&log),
        ["before-paint@0", "update@0", "paint@0", "after-paint@0"]
    );
    let due = test
        .clock
        .next_wakeup_us()
        .expect("the repaint is scheduled");
    assert_eq!(
        due,
        START_US + REFRESH,
        "one refresh interval after the frame"
    );
    assert!(!test.drive(), "not before the interval");
    assert!(test.drive_due());
    assert_eq!(take(&log), ["before-paint@1", "paint@1", "after-paint@1"]);
    assert_eq!(test.clock.next_wakeup_us(), None);
}

#[test]
fn updating_runs_update_every_frame_until_the_last_end() {
    let test = TestClock::new();
    let log = record(&test.clock);
    test.clock.begin_updating().unwrap();
    test.clock.begin_updating().unwrap();
    for frame in 0..3 {
        assert!(test.drive_due(), "frame {frame}");
        assert_eq!(
            take(&log),
            [
                format!("before-paint@{frame}"),
                format!("update@{frame}"),
                format!("after-paint@{frame}")
            ]
        );
    }
    // Frames are paced one refresh interval apart.
    let timings = |counter| test.clock.get_timings(counter).unwrap().get_frame_time();
    assert_eq!(timings(1) - timings(0), REFRESH);
    assert_eq!(timings(2) - timings(1), REFRESH);
    test.clock.end_updating().unwrap();
    assert!(test.clock.next_wakeup_us().is_some(), "one updater remains");
    test.clock.end_updating().unwrap();
    assert_eq!(
        test.clock.next_wakeup_us(),
        None,
        "the last end stops frames"
    );
    assert!(!test.drive_due());
    // An unmatched end is refused (GTK: critical) and does not disturb later updating.
    assert_eq!(
        test.clock.end_updating(),
        Err(GdkFrameClockError::UpdateUnderflow)
    );
    test.clock.begin_updating().unwrap();
    assert!(test.drive_due());
    assert!(take(&log).contains(&"update@3".to_owned()));
    test.clock.end_updating().unwrap();
    assert_eq!(test.clock.next_wakeup_us(), None);
}

#[test]
fn frame_time_is_fixed_within_a_frame_and_monotonic_outside() {
    let test = TestClock::new();
    let seen = Rc::new(RefCell::new(Vec::new()));
    for phase in [
        GdkFramePhase::BeforePaint,
        GdkFramePhase::Update,
        GdkFramePhase::Paint,
        GdkFramePhase::AfterPaint,
    ] {
        let (seen, now) = (seen.clone(), test.now.clone());
        test.clock.connect_phase(phase, move |clock| {
            // Time passing during the frame does not move the frame time.
            now.set(now.get() + 1_000);
            let timings = clock.get_current_timings().unwrap();
            seen.borrow_mut()
                .push((clock.get_frame_time().unwrap(), timings.get_frame_time()));
        });
    }
    test.clock
        .request_phase(phases(&[GdkFramePhase::Update, GdkFramePhase::Paint]))
        .unwrap();
    assert!(test.drive());
    let seen = seen.borrow().clone();
    assert_eq!(seen.len(), 4);
    assert!(seen.iter().all(|times| *times == (START_US, START_US)));
    // Outside a frame the time is the source, which never runs backwards.
    assert_eq!(test.clock.get_frame_time(), Ok(START_US + 4_000));
    test.now.set(START_US);
    assert_eq!(test.clock.get_frame_time(), Ok(START_US + 4_000));
    test.now.set(-5);
    assert_eq!(
        test.clock.get_frame_time(),
        Err(GdkFrameClockError::InvalidTime)
    );
    assert_eq!(
        test.clock.drive_at(START_US),
        Err(GdkFrameClockError::InvalidTime),
        "driving before an observed time is refused"
    );
    let timings = test.clock.get_timings(0).unwrap();
    assert_eq!(timings.get_frame_time(), START_US, "kept after the frame");
}

#[test]
fn history_keeps_the_last_sixteen_frames_and_held_timings_outlive_it() {
    let test = TestClock::new();
    test.clock.begin_updating().unwrap();
    assert!(test.drive_due());
    let first = test.clock.get_current_timings().unwrap();
    let held = first.ref_timings();
    first.unref();
    for _ in 1..20 {
        assert!(test.drive_due());
    }
    test.clock.end_updating().unwrap();
    let length = GDK_FRAME_HISTORY_LENGTH as i64;
    assert_eq!(length, 16);
    assert_eq!(test.clock.get_frame_counter(), 19);
    assert_eq!(test.clock.get_history_start(), 20 - length);
    assert!(test.clock.get_timings(3).is_none(), "evicted");
    assert!(test.clock.get_timings(20).is_none(), "not yet run");
    for counter in 4..20 {
        let timings = test.clock.get_timings(counter).unwrap();
        assert_eq!(timings.get_frame_counter(), counter);
        assert_eq!(timings.get_frame_time(), START_US + counter * REFRESH);
        assert!(!timings.get_complete(), "no presentation feedback");
        assert_eq!(timings.get_presentation_time(), 0);
        assert_eq!(timings.get_refresh_interval(), 0);
    }
    assert_eq!(
        test.clock
            .get_current_timings()
            .unwrap()
            .get_frame_counter(),
        19
    );
    // A reference taken before eviction keeps the frame's values.
    assert_eq!(held.get_frame_counter(), 0);
    assert_eq!(held.get_frame_time(), START_US);
    assert!(!held.get_complete());
    let copy = held.ref_timings();
    held.unref();
    assert_eq!(copy.get_frame_counter(), 0, "the other reference survives");
    drop(test);
    assert_eq!(copy.get_frame_time(), START_US, "and outlives the clock");
    copy.unref();
}

#[test]
fn presentation_feedback_completes_timings_and_feeds_refresh_info() {
    let test = TestClock::new();
    test.clock
        .request_phase(GdkFramePhases::phase(GdkFramePhase::Paint))
        .unwrap();
    assert!(test.drive());
    let timings = test.clock.get_current_timings().unwrap();
    assert_eq!(timings.get_predicted_presentation_time(), 0, "no history");
    // Incomplete feedback may be revised; negative times are refused.
    test.clock
        .set_prediction(&timings, START_US + 20_000)
        .unwrap();
    assert_eq!(timings.get_predicted_presentation_time(), START_US + 20_000);
    assert_eq!(
        test.clock.set_prediction(&timings, -1),
        Err(GdkFrameClockError::InvalidTime)
    );
    assert_eq!(
        test.clock.observe_presentation(&timings, -1, 0, true),
        Err(GdkFrameClockError::InvalidTime)
    );
    assert!(!timings.get_complete());
    let presented = START_US + 10_000;
    let interval = 20_000;
    test.clock
        .observe_presentation(&timings, presented, interval, true)
        .unwrap();
    assert!(timings.get_complete());
    assert_eq!(timings.get_presentation_time(), presented);
    assert_eq!(timings.get_refresh_interval(), interval);
    // Complete timings are frozen.
    assert_eq!(
        test.clock
            .observe_presentation(&timings, presented + 1, 1, true),
        Err(GdkFrameClockError::AlreadyComplete)
    );
    assert_eq!(
        test.clock.set_prediction(&timings, 1),
        Err(GdkFrameClockError::AlreadyComplete)
    );
    assert_eq!(timings.get_presentation_time(), presented);
    // Refresh info predicts the next presentation after the base time on the reported grid.
    let info = test.clock.get_refresh_info(presented + 1);
    assert_eq!(info.refresh_interval_us, interval);
    assert_eq!(info.predicted_presentation_time_us, presented + interval);
    let info = test.clock.get_refresh_info(presented + 2 * interval + 5);
    assert_eq!(
        info.predicted_presentation_time_us,
        presented + 3 * interval
    );
    let info = test.clock.get_refresh_info(presented - 7);
    assert_eq!(info.predicted_presentation_time_us, presented);
    // Feedback older than the history age gives no prediction, only the interval.
    let info = test.clock.get_refresh_info(presented + 1_000_000);
    assert_eq!(info.predicted_presentation_time_us, 0);
    assert_eq!(info.refresh_interval_us, interval);
    // The next frame's timings start with that prediction.
    test.advance(15_000);
    test.clock
        .request_phase(GdkFramePhases::phase(GdkFramePhase::Paint))
        .unwrap();
    assert!(test.drive_due());
    let next = test.clock.get_current_timings().unwrap();
    assert_eq!(next.get_frame_counter(), 1);
    let expected = test
        .clock
        .get_refresh_info(next.get_frame_time())
        .predicted_presentation_time_us;
    assert_eq!(next.get_predicted_presentation_time(), expected);
    assert_eq!(expected, presented + interval);
    assert!(!next.get_complete());
}

#[test]
fn reentrant_handlers_see_consistent_state_and_cannot_redrive() {
    let test = TestClock::new();
    let log = record(&test.clock);
    let nested = Rc::new(RefCell::new(Vec::new()));
    for phase in ALL_PHASES {
        let nested = nested.clone();
        test.clock.connect_phase(phase, move |clock| {
            // Driving from inside a phase is refused; reads see the current frame.
            nested
                .borrow_mut()
                .push((clock.drive_at(i64::MAX), clock.get_frame_counter()));
        });
    }
    // A handler that disconnects itself runs once; one ending the updater stops the frames.
    let self_id = Rc::new(Cell::new(None));
    let slot = self_id.clone();
    let runs = Rc::new(Cell::new(0));
    let count = runs.clone();
    let id = test
        .clock
        .connect_phase(GdkFramePhase::Update, move |clock| {
            count.set(count.get() + 1);
            if let Some(id) = slot.get() {
                assert!(clock.disconnect(id));
            }
            clock.end_updating().unwrap();
        });
    self_id.set(Some(id));
    test.clock.begin_updating().unwrap();
    test.clock.request_phase(phases(&ALL_PHASES)).unwrap();
    assert!(test.drive_due());
    assert_eq!(runs.get(), 1);
    assert!(!test.clock.disconnect(id), "already gone");
    assert_eq!(take(&log).len(), 7);
    let nested = nested.borrow().clone();
    assert_eq!(nested.len(), 7);
    assert!(
        nested
            .iter()
            .all(|(result, _)| *result == Err(GdkFrameClockError::Reentered))
    );
    assert_eq!(nested[0].1, -1, "flush-events runs before the frame begins");
    assert!(nested[1..].iter().all(|(_, counter)| *counter == 0));
    assert_eq!(
        test.clock.next_wakeup_us(),
        None,
        "end_updating from update stopped further frames"
    );
    // A phase requested from after-paint schedules exactly one more frame.
    test.clock.connect_phase(GdkFramePhase::AfterPaint, {
        let once = Cell::new(true);
        move |clock| {
            if once.replace(false) {
                let paint = GdkFramePhases::phase(GdkFramePhase::Paint);
                clock.request_phase(paint).unwrap();
            }
        }
    });
    test.clock
        .request_phase(GdkFramePhases::phase(GdkFramePhase::BeforePaint))
        .unwrap();
    assert!(test.drive_due());
    assert!(test.drive_due());
    assert!(!test.drive_due());
    assert_eq!(test.clock.get_frame_counter(), 2);
}

#[test]
fn dropping_a_clock_releases_its_handlers_and_weak_references() {
    let test = TestClock::new();
    let token = Rc::new(());
    for phase in ALL_PHASES {
        let token = token.clone();
        test.clock.connect_phase(phase, move |_| {
            let _ = &token;
        });
    }
    assert_eq!(Rc::strong_count(&token), 8);
    let weak = test.clock.downgrade();
    let other = test.clock.clone();
    assert!(
        weak.upgrade()
            .is_some_and(|clock| clock.same_object(&other))
    );
    test.clock
        .request_phase(GdkFramePhases::phase(GdkFramePhase::Paint))
        .unwrap();
    assert!(test.drive());
    let timings = other.get_current_timings().unwrap();
    drop(other);
    drop(test);
    assert!(weak.upgrade().is_none());
    assert_eq!(
        Rc::strong_count(&token),
        1,
        "handlers dropped with the clock"
    );
    assert_eq!(timings.get_frame_counter(), 0, "timings outlive the clock");
}

#[test]
fn refresh_info_follows_the_newest_interval_and_the_newest_presentation() {
    // Values from V/probes/g04/refresh_probe.c, which wrote GTK's private timings directly.
    let test = TestClock::new();
    test.clock.begin_updating().unwrap();
    for _ in 0..3 {
        assert!(test.drive_due());
    }
    test.clock.end_updating().unwrap();
    let newest = test.clock.get_timings(2).unwrap();
    let older = test.clock.get_timings(1).unwrap();
    let base = START_US + 1_000_000;
    let info = |base| {
        let info = test.clock.get_refresh_info(base);
        (
            info.refresh_interval_us,
            info.predicted_presentation_time_us,
        )
    };
    assert_eq!(info(base), (REFRESH, 0), "no feedback at all");
    // An unpresented newest frame still sets the interval.
    test.clock
        .observe_presentation(&newest, 0, 12_000, false)
        .unwrap();
    assert_eq!(info(base), (12_000, 0));
    // The newest presented frame gives the prediction; the newest interval wins (GTK: 12000).
    test.clock
        .observe_presentation(&older, base - 5_000, 0, false)
        .unwrap();
    assert_eq!(info(base), (12_000, base + 7_000));
    test.clock
        .observe_presentation(&newest, 0, 0, false)
        .unwrap();
    test.clock
        .observe_presentation(&older, base - 5_000, 10_000, false)
        .unwrap();
    assert_eq!(info(base), (10_000, base + 5_000));
    // Steps of the interval up to the base; equal and future presentations stay.
    test.clock
        .observe_presentation(&older, base - 40_001, 20_000, false)
        .unwrap();
    assert_eq!(info(base), (20_000, base + 19_999));
    test.clock
        .observe_presentation(&older, base, 20_000, false)
        .unwrap();
    assert_eq!(info(base), (20_000, base));
    test.clock
        .observe_presentation(&older, base + 7, 20_000, false)
        .unwrap();
    assert_eq!(info(base), (20_000, base + 7));
    // Presentations 150 ms old or more give no prediction but keep their interval.
    test.clock
        .observe_presentation(&older, base - 149_999, 20_000, false)
        .unwrap();
    assert_eq!(info(base), (20_000, base + 10_001));
    test.clock
        .observe_presentation(&older, base - 150_000, 20_000, true)
        .unwrap();
    assert_eq!(info(base), (20_000, 0));
    assert!(older.get_complete());
}

#[test]
fn wakeups_are_announced_and_paced_by_the_refresh_interval() {
    let test = TestClock::new();
    let announced = Rc::new(RefCell::new(Vec::new()));
    let log = announced.clone();
    let handler = test
        .clock
        .connect_schedule(move |deadline| log.borrow_mut().push(*deadline));
    let paint = GdkFramePhases::phase(GdkFramePhase::Paint);
    test.clock.request_phase(paint).unwrap();
    test.clock.request_phase(paint).unwrap();
    assert_eq!(
        *announced.borrow(),
        [Some(START_US)],
        "one announcement per change"
    );
    // Driving consumes the announced wakeup itself; idle needs no further announcement.
    assert!(test.drive());
    assert_eq!(test.clock.next_wakeup_us(), None);
    assert_eq!(announced.borrow().len(), 1);
    // Right after a frame the next one waits one refresh interval.
    test.clock.request_phase(paint).unwrap();
    assert_eq!(test.clock.next_wakeup_us(), Some(START_US + REFRESH));
    assert!(test.drive_due());
    // After a long idle the next frame is due at once.
    test.advance(1_000_000);
    test.clock.request_phase(paint).unwrap();
    assert_eq!(test.clock.next_wakeup_us(), Some(test.now.get()));
    assert!(test.drive());
    // Presentation feedback with another interval paces the following frames.
    let last = test.clock.get_current_timings().unwrap();
    test.clock
        .observe_presentation(&last, last.get_frame_time() + 1_000, 25_000, true)
        .unwrap();
    test.clock.request_phase(paint).unwrap();
    assert_eq!(
        test.clock.next_wakeup_us(),
        Some(last.get_frame_time() + 25_000)
    );
    assert!(test.clock.disconnect(handler));
    let before = announced.borrow().len();
    assert!(test.drive_due());
    assert_eq!(
        announced.borrow().len(),
        before,
        "no announcements after disconnecting"
    );
    assert!(!test.clock.disconnect(handler));
}

#[test]
fn event_phase_handlers_can_start_and_extend_the_same_drive() {
    let test = TestClock::new();
    let log = record(&test.clock);
    // Paint requested from flush-events runs in the frame of the same drive.
    test.clock
        .connect_phase(GdkFramePhase::FlushEvents, |clock| {
            clock
                .request_phase(GdkFramePhases::phase(GdkFramePhase::Paint))
                .unwrap();
        });
    // Resume-events requested from after-paint closes that same drive.
    test.clock
        .connect_phase(GdkFramePhase::AfterPaint, |clock| {
            let resume = GdkFramePhases::phase(GdkFramePhase::ResumeEvents);
            clock.request_phase(resume).unwrap();
        });
    test.clock
        .request_phase(GdkFramePhases::phase(GdkFramePhase::FlushEvents))
        .unwrap();
    assert!(test.drive());
    assert_eq!(
        take(&log),
        [
            "flush-events@-1",
            "before-paint@0",
            "paint@0",
            "after-paint@0",
            "resume-events@0"
        ]
    );
    assert_eq!(test.clock.next_wakeup_us(), None, "nothing left over");
    // Requests made during resume-events wait for the next drive.
    test.clock
        .connect_phase(GdkFramePhase::ResumeEvents, |clock| {
            let update = GdkFramePhases::phase(GdkFramePhase::Update);
            clock.request_phase(update).unwrap();
        });
    test.clock
        .request_phase(GdkFramePhases::phase(GdkFramePhase::ResumeEvents))
        .unwrap();
    assert!(test.drive_due());
    assert_eq!(take(&log), ["resume-events@0"]);
    assert!(test.clock.next_wakeup_us().is_some());
    assert!(test.drive_due());
    let next = take(&log);
    assert_eq!(&next[..3], ["before-paint@1", "update@1", "after-paint@1"]);
}

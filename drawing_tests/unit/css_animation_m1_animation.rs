use super::*;
use crate::css::{CssNode, CssState, CssStylesheet, resolve_css};
use crate::frame_pacing::GdkFrameClock;
use crate::style_context::StyleContext;
use crate::widget::WidgetState;
use std::cell::Cell;
use std::rc::Rc;

#[test]
fn m1_zero_duration_infinite_animation_settles_with_zero_wakeups() {
    let sheet = CssStylesheet::parse(
        "@keyframes flash { from { opacity: 0.2; } to { opacity: 1.0; } } \
         button { animation: flash 0s linear 0s infinite forwards; }",
        0,
    ).unwrap();
    let node = CssNode::new("button", None, &[], CssState::default()).unwrap();
    let base = resolve_css(&[&sheet], &[node]).unwrap();
    let kf = CssKeyframeStyles {
        frames: vec![(0.0, base.clone(), vec![CssAnimatedProperty::Opacity]), (1.0, base.clone(), vec![CssAnimatedProperty::Opacity])],
    };
    let mut animator = StyleAnimator::default();
    let (_, running) = animator.advance(base, 1_000, &|_| Some(kf.clone()));
    assert!(!running, "zero-duration infinite animation must not keep waking frames");
    assert!(!animator.running());
}

#[test]
fn m1_transition_settles_and_stops_frame_clock_wakeups() {
    let now = Rc::new(Cell::new(0_i64));
    let clock_now = now.clone();
    let clock = GdkFrameClock::with_source(move || clock_now.get());
    let scheduled = Rc::new(Cell::new(Some(0_i64)));
    let sched_out = scheduled.clone();
    clock.connect_schedule(move |deadline| sched_out.set(*deadline));

    let widget = WidgetState::new();
    let ctx = StyleContext::new(&widget, "button", None, &[], CssState::default()).unwrap();
    ctx.set_frame_clock(Some(&clock));
    let sheet = Arc::new(CssStylesheet::parse(
        "button { opacity: 0.2; transition: opacity 100ms linear; } button:hover { opacity: 1.0; }",
        0,
    ).unwrap());
    ctx.add_provider(sheet);

    let _ = ctx.capture().unwrap();
    assert_eq!(clock.next_wakeup_us(), None);

    ctx.set_state(CssState { hover: true, ..CssState::default() });
    let mid = ctx.capture().unwrap();
    assert!(mid.computed().opacity < 0.99);
    assert!(clock.next_wakeup_us().is_some(), "active transition must schedule clock");

    now.set(150_000);
    assert!(clock.drive_at(150_000).unwrap());
    assert_eq!(clock.next_wakeup_us(), None, "settled transition must leave zero pending frame clock wakeups");
    assert_eq!(scheduled.get(), None);
}

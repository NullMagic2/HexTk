//! Module: hex_toolkit.tests.ui_islands
//! Purpose: Verify MT07 Thread-per-Window UI Islands, event routing, and cross-island broadcasts.
//! Created: 2026-12-25
//! Architecture: Proves two top-level windows run on independent OS threads so a blocking stall
//! on Window A leaves Window B completely responsive, verifies global theme/effects/motion/GPU
//! preference broadcasts reach all active islands, and tests clean surface route & island exit.

#![deny(unsafe_code)]

use hex_toolkit::effects::{EffectSettings, current_effect_settings, set_effect_settings, subscribe_effects};
use hex_toolkit::gpu::{GpuPreference, gpu_preference, reset_gpu_preference, set_gpu_preference};
use hex_toolkit::motion::{MotionSettings, current_motion_settings, set_motion_settings, subscribe_motion};
use hex_toolkit::prelude::*;
use hex_toolkit::theme::{Theme, ThemeVariant, current_theme, set_theme, subscribe};
use hex_toolkit::widget_object::{OwnedWidget, WidgetObject};
use hex_toolkit::{Label, Window, WindowGroup};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

struct GlobalSettingsGuard {
    theme: Theme,
    effects: EffectSettings,
    motion: MotionSettings,
    gpu: GpuPreference,
}

impl GlobalSettingsGuard {
    fn capture() -> Self {
        Self {
            theme: current_theme(),
            effects: current_effect_settings(),
            motion: current_motion_settings(),
            gpu: gpu_preference(),
        }
    }
}

impl Drop for GlobalSettingsGuard {
    fn drop(&mut self) {
        set_theme(self.theme.clone());
        set_effect_settings(self.effects);
        set_motion_settings(self.motion);
        set_gpu_preference(self.gpu);
        reset_gpu_preference();
    }
}

fn wait_until(timeout: Duration, mut predicate: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if predicate() {
            return true;
        }
        thread::sleep(Duration::from_millis(5));
    }
    predicate()
}

#[test]
fn two_windows_on_independent_islands_isolate_blocking_ui_stall() {
    let thread_a: Arc<Mutex<Option<ThreadId>>> = Arc::new(Mutex::new(None));
    let thread_b: Arc<Mutex<Option<ThreadId>>> = Arc::new(Mutex::new(None));
    let events_b = Arc::new(AtomicUsize::new(0));
    let stalled_a = Arc::new(AtomicBool::new(false));
    let shared_counter = Observable::new(0_u64);

    let ta = thread_a.clone();
    let island_a = Window::spawn_on_own_thread("editor-a", move |_window, _session| {
        *ta.lock().unwrap() = Some(thread::current().id());
    })
    .expect("spawn window A island");

    let tb = thread_b.clone();
    let eb = events_b.clone();
    let counter_b = shared_counter.clone();
    let label_seen = Arc::new(Mutex::new(String::new()));
    let label_seen_b = label_seen.clone();
    let surface_b = IslandSurfaceKey::X11(0x1002);

    let island_b = Window::spawn_on_own_thread("preview-b", move |window, session| {
        *tb.lock().unwrap() = Some(thread::current().id());
        let label = Label::new("init");
        let _ = window.add_child(&OwnedWidget::new(label.clone()));
        let seen = label_seen_b.clone();
        let binding = counter_b.bind(session.context(), &label, move |lbl, v| {
            let text = format!("tick-{v}");
            let _ = lbl.set_text(&text);
            *seen.lock().unwrap() = text;
        });
        let route_events = eb.clone();
        let guard = IslandEventRouter::register_local(surface_b, move |ev| {
            if matches!(ev, IslandWindowEvent::PointerMotion { .. }) {
                route_events.fetch_add(1, Ordering::AcqRel);
            }
        });
        session.retain(guard);
        session.retain(binding);
    })
    .expect("spawn window B island");

    assert_ne!(island_a.id(), island_b.id());
    assert_ne!(
        *thread_a.lock().unwrap(),
        *thread_b.lock().unwrap(),
        "Window A and Window B must run on distinct OS threads"
    );
    assert_eq!(IslandEventRouter::owner_of(surface_b), Some(island_b.id()));

    // Deliberately block Window A's UI thread for 400 ms.
    let stall_flag = stalled_a.clone();
    island_a
        .post(move || {
            stall_flag.store(true, Ordering::Release);
            thread::sleep(Duration::from_millis(400));
        })
        .expect("post stall to window A");
    assert!(wait_until(Duration::from_secs(1), || {
        stalled_a.load(Ordering::Acquire)
    }));

    // While Window A is completely frozen, Window B must handle 20 routed input events
    // and observable updates promptly with zero freeze.
    let start = Instant::now();
    for i in 1..=20u64 {
        assert!(IslandEventRouter::route_event(
            surface_b,
            IslandWindowEvent::PointerMotion {
                x: i as f64,
                y: i as f64 * 2.0,
            },
        ));
        shared_counter.set(i);
    }

    assert!(
        wait_until(Duration::from_millis(250), || {
            events_b.load(Ordering::Acquire) == 20
                && label_seen.lock().unwrap().as_str() == "tick-20"
        }),
        "Window B must process all 20 events and observable updates while Window A is stalled"
    );
    let elapsed_b = start.elapsed();
    assert!(
        elapsed_b < Duration::from_millis(300),
        "Window B must finish well before Window A's 400 ms stall ends (took {elapsed_b:?})"
    );

    island_b.join();
    assert_eq!(IslandEventRouter::owner_of(surface_b), None);
    assert!(!IslandEventRouter::route_event(surface_b, IslandWindowEvent::Expose));
    island_a.join();
}

#[test]
fn global_theme_effects_motion_and_gpu_broadcast_across_all_islands() {
    let _guard = GlobalSettingsGuard::capture();
    set_theme(Theme::light());
    set_effect_settings(EffectSettings::full());
    set_motion_settings(MotionSettings::full());
    set_gpu_preference(GpuPreference::Cpu);

    let theme_hits_1 = Arc::new(AtomicUsize::new(0));
    let theme_hits_2 = Arc::new(AtomicUsize::new(0));
    let effect_hits_1 = Arc::new(AtomicUsize::new(0));
    let motion_hits_2 = Arc::new(AtomicUsize::new(0));

    let t1 = theme_hits_1.clone();
    let e1 = effect_hits_1.clone();
    let island_1 = Window::spawn_on_own_thread("broadcast-1", move |_window, session| {
        let sub_t = subscribe(move |change| {
            if change.current.variant == ThemeVariant::Dark {
                t1.fetch_add(1, Ordering::AcqRel);
            }
        });
        let sub_e = subscribe_effects(move |change| {
            if !change.current.enabled {
                e1.fetch_add(1, Ordering::AcqRel);
            }
        });
        session.retain((sub_t, sub_e));
    })
    .expect("spawn broadcast island 1");

    let t2 = theme_hits_2.clone();
    let m2 = motion_hits_2.clone();
    let island_2 = WindowGroup::spawn_island("broadcast-2", move |group, session| {
        let win = Window::new();
        let _ = group.add_window(&win);
        let sub_t = subscribe(move |change| {
            if change.current.variant == ThemeVariant::Dark {
                t2.fetch_add(1, Ordering::AcqRel);
            }
        });
        let sub_m = subscribe_motion(move |change| {
            if change.current.reduced_motion {
                m2.fetch_add(1, Ordering::AcqRel);
            }
        });
        session.retain((sub_t, sub_m, win, group.clone()));
    })
    .expect("spawn broadcast island 2");

    // Trigger global updates from a foreign thread.
    let broadcaster = thread::spawn(|| {
        assert!(set_theme(Theme::dark()));
        assert!(set_effect_settings(EffectSettings::off()));
        assert!(set_motion_settings(MotionSettings::reduced()));
        set_gpu_preference(GpuPreference::Auto);
    });
    broadcaster.join().expect("broadcaster thread");

    assert!(
        wait_until(Duration::from_secs(2), || {
            theme_hits_1.load(Ordering::Acquire) >= 1
                && theme_hits_2.load(Ordering::Acquire) >= 1
                && effect_hits_1.load(Ordering::Acquire) >= 1
                && motion_hits_2.load(Ordering::Acquire) >= 1
                && island_1.gpu_preference_sync_count() >= 1
                && island_2.gpu_preference_sync_count() >= 1
        }),
        "global theme, effects, motion, and GPU preference changes must reach all active islands"
    );

    island_1.join();
    island_2.join();
}

#[test]
fn closing_window_via_routed_event_exits_island_and_cancels_scoped_threads() {
    let worker_exited = Arc::new(AtomicBool::new(false));
    let worker_ticks = Arc::new(AtomicU64::new(0));
    let exited_flag = worker_exited.clone();
    let ticks_flag = worker_ticks.clone();
    let close_surface = IslandSurfaceKey::Wayland(0x9001);

    let island = Window::spawn_on_own_thread("auto-close", move |window, session| {
        let exited = exited_flag.clone();
        let ticks = ticks_flag.clone();
        let handle = thread!("island-worker", scope: window, use exited, ticks => |ctx| {
            while ctx.every(5.ms()) {
                ticks.fetch_add(1, Ordering::AcqRel);
            }
            exited.store(true, Ordering::Release);
        });
        handle.detach();

        let weak = window.downgrade();
        let guard = IslandEventRouter::register_local(close_surface, move |ev| {
            if matches!(ev, IslandWindowEvent::CloseRequested)
                && let Some(win) = weak.upgrade()
            {
                win.widget().destroy();
            }
        });
        session.retain(guard);
    })
    .expect("spawn auto-close island");

    assert!(wait_until(Duration::from_secs(1), || {
        worker_ticks.load(Ordering::Acquire) >= 2
    }));

    // Deliver CloseRequested from platform I/O router; window destroy must exit island + worker.
    assert!(IslandEventRouter::route_event(
        close_surface,
        IslandWindowEvent::CloseRequested,
    ));

    assert!(
        wait_until(Duration::from_secs(2), || {
            worker_exited.load(Ordering::Acquire) && !island.is_running()
        }),
        "destroying window must cancel its scoped worker and stop its UI island"
    );
    island.join();
}

//! Module: hex_toolkit.tests.observable
//! Purpose: Verify MT02 Observable frame coalescing, UiProxy batching, and Window/Widget TaskScope.
//! Created: 2026-12-25
//! Architecture: Exercises Observable bindings, Send+Sync UiProxy handles, and scoped cancellation.

use hex_toolkit::context::{MainContext, MainLoop};
use hex_toolkit::prelude::*;
use hex_toolkit::ProgressBar;
use hex_toolkit::scale::Scale;
use hex_toolkit::widget::{Label, WidgetState};
use hex_toolkit::window::Window;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

fn pump_until(context: &MainContext, timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let _ = context.iteration();
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    done()
}

#[test]
fn observable_coalesces_100k_background_updates_into_one_ui_pass() {
    let context = MainContext::new();
    let counter = Observable::new(0u64);
    let label = Label::new("init");
    let ui_calls = Rc::new(Cell::new(0usize));
    let calls_ref = ui_calls.clone();

    let _binding = counter.bind(&context, &label, move |lbl, value| {
        calls_ref.set(calls_ref.get() + 1);
        let _ = lbl.set_text(value.to_string());
    });
    // Initial synchronous application + first poll to register waker.
    assert_eq!(label.text(), "0");
    assert_eq!(ui_calls.get(), 1);
    let _ = context.iteration();

    // Hammer 100,000 updates from a background thread before the next UI turn.
    let writer = counter.clone();
    let handle = hex_toolkit::thread!("hammer", use writer => {
        for i in 1..=100_000u64 {
            writer.set(i);
        }
    });
    handle.join();

    assert!(pump_until(&context, Duration::from_secs(2), || {
        label.text() == "100000"
    }));
    // Initial call (1) + single coalesced UI application (1) == 2 total UI calls!
    assert_eq!(ui_calls.get(), 2);
}

#[test]
fn widget_reactive_bindings_cover_label_progress_scale_and_visibility() {
    let context = MainContext::new();
    let status = Observable::new(String::from("Idle"));
    let fraction = Observable::new(0.25_f64);
    let volume = Observable::new(0.50_f64);
    let visible = Observable::new(true);
    let sensitive = Observable::new(true);

    let label = Label::new("");
    let bar = ProgressBar::new();
    let scale = Scale::horizontal_with_range(0.0, 1.0, 0.01).expect("scale");
    let widget = WidgetState::new();

    let b_label = label.bind_text(&context, &status);
    let _b_bar = bar.bind_fraction(&context, &fraction);
    let _b_scale = scale.bind_value(&context, &volume);
    let _b_vis = widget.bind_visible(&context, &visible);
    let _b_sens = widget.bind_sensitive(&context, &sensitive);
    let _ = context.iteration();

    assert_eq!(label.text(), "Idle");
    assert!((bar.fraction() - 0.25).abs() < 1e-6);
    assert!((scale.value() - 0.50).abs() < 1e-6);
    assert!(widget.is_visible());
    assert!(widget.is_sensitive());

    // Push updates from a background thread.
    let h = hex_toolkit::thread!(
        "bg-update",
        use status,
        use fraction,
        use volume,
        use visible,
        use sensitive => {
            status.set(String::from("Running"));
            fraction.set(0.85);
            volume.set(0.75);
            visible.set(false);
            sensitive.set(false);
        }
    );
    h.join();

    assert!(pump_until(&context, Duration::from_secs(2), || {
        label.text() == "Running"
            && (bar.fraction() - 0.85).abs() < 1e-6
            && (scale.value() - 0.75).abs() < 1e-6
            && !widget.is_visible()
            && !widget.is_sensitive()
    }));

    // Two-way Scale binding: moving slider updates Observable immediately.
    scale.set_value(0.20).expect("set scale value");
    assert!((volume.get() - 0.20).abs() < 1e-6);

    // Explicit unbind stops further updates.
    b_label.unbind();
    status.set(String::from("Ignored"));
    let _ = context.iteration();
    assert_eq!(label.text(), "Running");
}

#[test]
fn ui_proxy_batches_foreign_thread_updates_and_handles_dropped_widgets() {
    let context = MainContext::new();
    let label = Label::new("start");
    let bar = ProgressBar::new();
    let window = Window::new();

    let label_proxy = label.proxy(&context);
    let bar_proxy = bar.proxy(&context);
    let win_proxy = window.proxy(&context);
    let _ = context.iteration();

    let h = hex_toolkit::thread!(
        "proxy-sender",
        use label_proxy,
        use bar_proxy,
        use win_proxy => {
            label_proxy.set_text("step-1");
            label_proxy.set_text("final-text");
            bar_proxy.set_fraction(0.9);
            win_proxy.set_title(Some(String::from("HexTk MT02")));
        }
    );
    h.join();

    assert!(pump_until(&context, Duration::from_secs(2), || {
        label.text() == "final-text"
            && (bar.fraction() - 0.9).abs() < 1e-6
            && window.title().as_deref() == Some("HexTk MT02")
    }));

    // Dropping a widget causes proxy commands to no-op cleanly and mark it gone.
    let gone_proxy = {
        let temp = Label::new("temp");
        let p = temp.proxy(&context);
        let _ = context.iteration();
        p
    };
    gone_proxy.set_text("after-drop");
    let _ = context.iteration();
    assert!(!gone_proxy.is_alive());
    assert_eq!(gone_proxy.try_set_text("fail"), Err(WidgetGone));
}

#[test]
fn window_task_scope_cancels_threads_and_scoped_async_on_close() {
    let context = MainContext::new();
    let window = Window::new();
    let started = Arc::new(AtomicBool::new(false));
    let async_finished = Arc::new(AtomicBool::new(false));

    let bg_thread = hex_toolkit::thread!(
        "window-audio",
        realtime,
        scope: &window,
        use started => |ctx| {
            started.store(true, Ordering::Release);
            while ctx.sleep(10.secs()) {}
        }
    );

    let async_flag = async_finished.clone();
    let local_handle = window.spawn_local(&context, async move {
        let _ = offload_io(|| {
            std::thread::sleep(Duration::from_millis(80));
        })
        .await;
        async_flag.store(true, Ordering::Release);
    });
    let _ = context.iteration();

    let deadline = Instant::now() + Duration::from_secs(2);
    while !started.load(Ordering::Acquire) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(started.load(Ordering::Acquire));

    // Closing/destroying the window immediately cancels both dedicated thread & local future.
    let t0 = Instant::now();
    window.widget().destroy();
    let _ = context.iteration();

    while bg_thread.is_running() && t0.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!bg_thread.is_running());
    assert!(t0.elapsed() < Duration::from_millis(500));
    assert!(local_handle.is_cancelled());
    std::thread::sleep(Duration::from_millis(100));
    let _ = context.iteration();
    assert!(!async_finished.load(Ordering::Acquire));
}

#[test]
fn main_loop_post_executes_one_shot_without_bool_return() {
    let context = MainContext::new();
    let main_loop = MainLoop::new(context.clone());
    let handle = main_loop.handle();
    let count = Arc::new(AtomicUsize::new(0));

    let c1 = count.clone();
    main_loop.post(move || {
        c1.fetch_add(1, Ordering::AcqRel);
    }).expect("local post");

    let c2 = count.clone();
    let worker = hex_toolkit::thread!("post-worker", use handle, use c2 => {
        handle.post(move || {
            c2.fetch_add(10, Ordering::AcqRel);
        }).expect("cross-thread post");
    });
    worker.join();

    for _ in 0..5 {
        let _ = main_loop.main_iteration_do(false);
    }
    assert_eq!(count.load(Ordering::Acquire), 11);
}

//! Module: hex_toolkit.tests.concurrency
//! Purpose: Verify MT01 persistent worker pools, ThreadContext cancellation, and macro grammar.
//! Created: 2026-12-25
//! Architecture: Exercises src/concurrency.rs, MainContext UI continuations, and pooled CPU rendering.

use hex_toolkit::color::{ProfiledColor, RgbProfile};
use hex_toolkit::concurrency::{
    TaskError, TaskScope, ThreadPriority, cpu_pool_workers, io, parallel_map, submit_cpu, thread,
    work,
};
use hex_toolkit::context::MainContext;
use hex_toolkit::geometry::{PixelDimensions, PixelRect};
use hex_toolkit::handle::RcHandle;
use hex_toolkit::prelude::*;
use hex_toolkit::renderer::{FillMode, RenderFill, RenderSettings, Renderer};
use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone)]
struct MockWidget(Rc<RefCell<Vec<String>>>);

impl RcHandle for MockWidget {
    type Inner = RefCell<Vec<String>>;

    fn as_rc(&self) -> &Rc<Self::Inner> {
        &self.0
    }

    fn from_rc(rc: Rc<Self::Inner>) -> Self {
        Self(rc)
    }
}

impl MockWidget {
    fn new() -> Self {
        Self(Rc::new(RefCell::new(Vec::new())))
    }

    fn push(&self, value: impl Into<String>) {
        self.0.borrow_mut().push(value.into());
    }

    fn values(&self) -> Vec<String> {
        self.0.borrow().clone()
    }
}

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
fn cpu_pool_reuses_warm_worker_threads() {
    let seen = Arc::new(Mutex::new(HashSet::new()));
    let finished = Arc::new(AtomicUsize::new(0));
    let total_jobs = 32usize;
    for _ in 0..total_jobs {
        let seen = seen.clone();
        let finished = finished.clone();
        submit_cpu(move || {
            seen.lock().unwrap().insert(std::thread::current().id());
            finished.fetch_add(1, Ordering::AcqRel);
        })
        .expect("submit cpu job");
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while finished.load(Ordering::Acquire) < total_jobs && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(finished.load(Ordering::Acquire), total_jobs);
    let unique_threads = seen.lock().unwrap().len();
    assert!(unique_threads >= 1);
    assert!(unique_threads <= cpu_pool_workers());
}

#[test]
fn offload_and_offload_io_wake_main_context() {
    let context = MainContext::new();
    let result = context
        .wait_future(
            async {
                let cpu = offload(|| 21 * 2).await.expect("cpu offload");
                let io_val = offload_io(move || cpu + 8).await.expect("io offload");
                io_val
            },
            2.secs(),
        )
        .expect("wait_future");
    assert_eq!(result, 50);
}

#[test]
fn thread_macro_and_scope_cancel_wake_immediately() {
    let scope = TaskScope::new();
    let ticks = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(AtomicUsize::new(0));
    let label = Arc::new(String::from("synth"));

    let _handle = hex_toolkit::thread!(
        "audio-test",
        realtime,
        scope: &scope,
        use ticks,
        use started,
        move tag = label.clone() => |ctx| {
            assert_eq!(&*tag, "synth");
            while ctx.every(10.secs()) {
                ticks.fetch_add(1, Ordering::AcqRel);
                started.store(1, Ordering::Release);
            }
        }
    );

    let deadline = Instant::now() + Duration::from_secs(2);
    while started.load(Ordering::Acquire) == 0 && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(ticks.load(Ordering::Acquire), 1);

    let cancel_start = Instant::now();
    drop(scope);
    while _handle.is_running() && cancel_start.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(!_handle.is_running());
    assert!(
        cancel_start.elapsed() < Duration::from_millis(500),
        "scope drop must wake sleeping thread immediately"
    );
}

#[test]
fn thread_builder_share_and_give_unpack_captures() {
    let shared = Arc::new(AtomicUsize::new(0));
    let owned = String::from("payload");
    let handle = thread("builder-test")
        .priority(ThreadPriority::High)
        .share(&shared)
        .give(owned)
        .run(|ctx, shared, owned| {
            if ctx.is_alive() && owned == "payload" {
                shared.store(99, Ordering::Release);
            }
        });
    handle.join();
    assert_eq!(shared.load(Ordering::Acquire), 99);
}

#[test]
fn io_and_work_macros_deliver_to_ui_and_handle_errors() {
    let context = MainContext::new();
    let scope = TaskScope::new();
    let list = MockWidget::new();
    let errors = MockWidget::new();
    let query = String::from("hex");

    let _h1 = hex_toolkit::io!(
        scope: &scope,
        use query => {
            format!("raw:{query}")
        }
        work => |raw| {
            raw.to_uppercase()
        }
        ui(&context, &list) => |final_text| {
            list.push(final_text);
        }
    );

    assert!(pump_until(&context, Duration::from_secs(2), || {
        list.values() == vec!["RAW:HEX"]
    }));

    let _h2 = hex_toolkit::work!(
        scope: &scope => {
            panic!("intentional test panic");
            #[allow(unreachable_code)]
            String::new()
        }
        ui(&context, &list) => |value| {
            list.push(value);
        }
        err(&context, &errors) => |err| {
            errors.push(err.to_string());
        }
    );

    assert!(pump_until(&context, Duration::from_secs(2), || {
        errors.values() == vec!["task panicked"]
    }));

    // Verify CPU pool remains healthy after worker panic.
    let recovered = context
        .wait_future(offload(|| 7 * 6), 2.secs())
        .expect("pool healthy after panic")
        .expect("ok");
    assert_eq!(recovered, 42);
}

#[test]
fn latest_wins_key_and_debounce_reject_stale_work() {
    let context = MainContext::new();
    let scope = TaskScope::new();
    let list = MockWidget::new();
    let executed = Arc::new(AtomicUsize::new(0));

    for idx in 1..=5 {
        let executed = executed.clone();
        let _h = io(move || {
            executed.fetch_add(1, Ordering::AcqRel);
            format!("result-{idx}")
        })
        .scoped_to(&scope)
        .key("search")
        .debounce(40.ms())
        .then_ui(&context, &list, |w, val| w.push(val));
    }

    assert!(pump_until(&context, Duration::from_secs(2), || {
        !list.values().is_empty()
    }));
    std::thread::sleep(Duration::from_millis(60));
    let _ = context.iteration();

    assert_eq!(list.values(), vec!["result-5"]);
    assert_eq!(executed.load(Ordering::Acquire), 1);
}

#[test]
fn timeout_cancels_slow_task_and_reports_timed_out() {
    let context = MainContext::new();
    let scope = TaskScope::new();
    let list = MockWidget::new();
    let errors = MockWidget::new();

    let _h = hex_toolkit::io!(
        scope: &scope,
        timeout: 30.ms() => |ctx| {
            let _ = ctx.sleep(5.secs());
            String::from("late")
        }
        ui(&context, &list) => |val| {
            list.push(val);
        }
        err(&context, &errors) => |err| {
            if err == TaskError::TimedOut {
                errors.push("timed_out");
            }
        }
    );

    assert!(pump_until(&context, Duration::from_secs(2), || {
        errors.values() == vec!["timed_out"]
    }));
    assert!(list.values().is_empty());
}

#[test]
fn parallel_macro_and_map_preserve_order_and_report_progress() {
    let context = MainContext::new();
    let scope = TaskScope::new();
    let widget = MockWidget::new();
    let progress_hits = Arc::new(AtomicUsize::new(0));

    let items: Vec<u32> = (1..=16).collect();
    let _h = hex_toolkit::parallel!(
        items,
        |n| n * n,
        scope: &scope,
        ui(&context, &widget) => |squares| {
            widget.push(format!("{squares:?}"));
        }
    );

    assert!(pump_until(&context, Duration::from_secs(2), || {
        !widget.values().is_empty()
    }));
    let expected: Vec<u32> = (1..=16).map(|n| n * n).collect();
    assert_eq!(widget.values(), vec![format!("{expected:?}")]);

    let done_widget = MockWidget::new();
    let hits = progress_hits.clone();
    let _h2 = parallel_map(0..10u32, |n| n + 1)
        .scoped_to(&scope)
        .on_progress(move |p| {
            assert!((0.0..=1.0).contains(&p));
            hits.fetch_add(1, Ordering::AcqRel);
        })
        .then_ui(&context, &done_widget, |w, vals| {
            w.push(format!("{}", vals.iter().sum::<u32>()));
        });

    assert!(pump_until(&context, Duration::from_secs(2), || {
        done_widget.values() == vec!["55"]
    }));
    assert_eq!(progress_hits.load(Ordering::Acquire), 10);
}

#[test]
fn dropped_target_skips_ui_continuation_safely() {
    let context = MainContext::new();
    let scope = TaskScope::new();
    let ran_ui = Arc::new(AtomicUsize::new(0));
    let worker_done = Arc::new(AtomicUsize::new(0));
    {
        let ephemeral = MockWidget::new();
        let ran_ui = ran_ui.clone();
        let worker_done = worker_done.clone();
        let _h = work(move || {
            std::thread::sleep(Duration::from_millis(25));
            worker_done.store(1, Ordering::Release);
            123u32
        })
        .scoped_to(&scope)
        .then_ui(&context, &ephemeral, move |_w, _v| {
            ran_ui.fetch_add(1, Ordering::AcqRel);
        });
    }
    assert!(pump_until(&context, Duration::from_secs(2), || {
        worker_done.load(Ordering::Acquire) == 1
    }));
    std::thread::sleep(Duration::from_millis(20));
    let _ = context.iteration();
    assert_eq!(ran_ui.load(Ordering::Acquire), 0);
}

#[test]
fn specialized_pools_separate_cpu_file_io_and_network_lanes() {
    let context = MainContext::new();
    let scope = TaskScope::new();
    let results = MockWidget::new();

    let (cpu_name, file_name, net_name) = context
        .wait_future(
            async {
                let cpu = offload(|| std::thread::current().name().unwrap_or("").to_owned())
                    .await
                    .expect("cpu lane");
                let file = offload_io(|| std::thread::current().name().unwrap_or("").to_owned())
                    .await
                    .expect("file io lane");
                let net = offload_net(|| std::thread::current().name().unwrap_or("").to_owned())
                    .await
                    .expect("net lane");
                (cpu, file, net)
            },
            2.secs(),
        )
        .expect("wait specialized lanes");

    assert!(cpu_name.starts_with("hex-cpu-"), "got {cpu_name}");
    assert!(file_name.starts_with("hex-file-io-"), "got {file_name}");
    assert!(net_name.starts_with("hex-net-"), "got {net_name}");

    let _h = hex_toolkit::net!(
        scope: &scope => {
            std::thread::current().name().unwrap_or("").to_owned()
        }
        work => |name| {
            format!("{name}->{}", std::thread::current().name().unwrap_or(""))
        }
        ui(&context, &results) => |trace| {
            results.push(trace);
        }
    );

    assert!(pump_until(&context, Duration::from_secs(2), || {
        !results.values().is_empty()
    }));
    let trace = &results.values()[0];
    assert!(trace.starts_with("hex-net-"), "got {trace}");
    assert!(trace.contains("->hex-cpu-"), "got {trace}");
}

#[test]
fn pooled_cpu_renderer_executes_multi_strip_frame() {
    let renderer = Renderer::new();
    let dims = PixelDimensions::new(640, 480).expect("dims");
    let fill = RenderFill {
        rectangle: PixelRect::new(20, 20, 300, 200).expect("rect"),
        color: ProfiledColor::new([0.2, 0.6, 0.9], 1.0, RgbProfile::Srgb).expect("fill color"),
        mode: FillMode::SourceOver,
    };
    let frame = renderer
        .render(
            dims,
            ProfiledColor::new([0.05, 0.05, 0.08], 1.0, RgbProfile::Srgb).expect("bg color"),
            &[fill],
            RenderSettings {
                profile: RgbProfile::Srgb,
                ..RenderSettings::default()
            },
        )
        .expect("render");
    assert_eq!(frame.surface.dimensions(), dims);
    assert!(frame.report.workers >= 1);
}

//! Module: hex_toolkit.examples.async_search_debounce
//! Purpose: Demonstrate debounced latest-wins io! queries, timeouts, and async offload on MainContext.
//! Created: 2026-12-25
//! Architecture: Fires rapid search updates under one scope key so superseded work cancels before
//! execution, exercises TaskError::TimedOut routing, and finishes with an async offload future.
//! Runs deterministically headless without requiring a live X11 or Wayland display.

#![deny(unsafe_code)]

use hex_toolkit::Label;
use hex_toolkit::context::MainContext;
use hex_toolkit::prelude::*;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const SEARCH_DEBOUNCE_MS: u64 = 40;
const SEARCH_TIMEOUT_MS: u64 = 250;
const SLOW_TIMEOUT_MS: u64 = 30;
const SLOW_SLEEP_SECS: u64 = 2;
const PUMP_SLEEP_MS: u64 = 2;
const WAIT_TIMEOUT: Duration = Duration::from_secs(3);

const SAMPLE_CATALOG: &[&str] = &[
    "vulkan-renderer",
    "wayland-compositor",
    "worker-pool",
    "widget-layout",
    "window-island",
    "audio-mixer",
];

fn pump_until(context: &MainContext, timeout: Duration, mut done: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        let _ = context.iteration();
        if done() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(PUMP_SLEEP_MS));
    }
    done()
}

fn main() {
    let context = MainContext::new();
    let scope = TaskScope::new();
    let results_label = Label::new("idle");
    let status_label = Label::new("ready");
    let catalog: Arc<Vec<&'static str>> = Arc::new(SAMPLE_CATALOG.to_vec());
    let executions = Arc::new(AtomicUsize::new(0));

    // Rapid typing triggers latest-wins cancellation under key "search" during debounce.
    for keystroke in ["w", "wi", "win", "window"] {
        let query = keystroke.to_owned();
        let _handle = io!(
            scope: &scope,
            key: "search",
            debounce: SEARCH_DEBOUNCE_MS.ms(),
            timeout: SEARCH_TIMEOUT_MS.ms(),
            use query,
            use catalog,
            use executions => |ctx| {
                executions.fetch_add(1, Ordering::AcqRel);
                let mut matches = Vec::new();
                for entry in catalog.iter() {
                    if ctx.is_cancelled() {
                        break;
                    }
                    if entry.contains(&query) {
                        matches.push((*entry).to_owned());
                    }
                }
                matches
            }
            ui(&context, &results_label) => |matches| {
                let text = format!("{} hit(s): {}", matches.len(), matches.join(", "));
                let _ = results_label.set_text(&text);
            }
            err(&context, &status_label) => |err| {
                let _ = status_label.set_text(&format!("error: {err}"));
            }
        );
    }

    assert!(pump_until(&context, WAIT_TIMEOUT, || {
        results_label.text().starts_with("1 hit(s):")
    }));

    // Demonstrate timeout cancellation routing directly to the error UI handler.
    let _timeout_handle = io!(
        scope: &scope,
        key: "slow-lookup",
        timeout: SLOW_TIMEOUT_MS.ms() => |ctx| {
            let _ = ctx.sleep(SLOW_SLEEP_SECS.secs());
            String::from("never-delivered")
        }
        ui(&context, &results_label) => |value| {
            let _ = results_label.set_text(&value);
        }
        err(&context, &status_label) => |err| {
            if err == TaskError::TimedOut {
                let _ = status_label.set_text("timed out cleanly");
            }
        }
    );

    assert!(pump_until(&context, WAIT_TIMEOUT, || {
        status_label.text() == "timed out cleanly"
    }));

    // Demonstrate async/await offload on the CPU worker pool via MainContext::wait_future.
    let catalog_len = catalog.len();
    let checksum = context
        .wait_future(
            async move {
                offload(move || (1..=catalog_len).sum::<usize>()).await
            },
            WAIT_TIMEOUT,
        )
        .expect("wait_future completed")
        .expect("offload returned checksum");

    println!(
        "async_search_debounce: executions={} results='{}' status='{}' checksum={}",
        executions.load(Ordering::Acquire),
        results_label.text(),
        status_label.text(),
        checksum,
    );
    assert_eq!(executions.load(Ordering::Acquire), 1);
    drop(scope);
}

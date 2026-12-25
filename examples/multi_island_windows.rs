//! Module: hex_toolkit.examples.multi_island_windows
//! Purpose: Demonstrate Thread-per-Window UI Islands, surface event routing, and theme broadcast.
//! Created: 2026-12-25
//! Architecture: Spawns independent UI threads via Window::spawn_on_own_thread and
//! WindowGroup::spawn_island, demultiplexes events through IslandEventRouter, broadcasts global
//! Theme updates across all islands, and tears down cleanly without requiring a display server.

#![deny(unsafe_code)]

use hex_toolkit::prelude::*;
use hex_toolkit::theme::{Theme, ThemeVariant, current_theme, set_theme, subscribe};
use hex_toolkit::widget_object::{OwnedWidget, WidgetObject};
use hex_toolkit::{Label, Window, WindowGroup};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

const EDITOR_SURFACE_ID: u64 = 0x5001;
const INSPECTOR_SURFACE_ID: u64 = 0x5002;
const ROUTED_EVENT_COUNT: usize = 10;
const POLL_SLEEP_MS: u64 = 5;
const WAIT_TIMEOUT: Duration = Duration::from_secs(3);

fn wait_until(timeout: Duration, mut predicate: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if predicate() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(POLL_SLEEP_MS));
    }
    predicate()
}

fn main() {
    let original_theme = current_theme();
    set_theme(Theme::light());

    let editor_surface = IslandSurfaceKey::Custom(EDITOR_SURFACE_ID);
    let inspector_surface = IslandSurfaceKey::Custom(INSPECTOR_SURFACE_ID);
    let editor_events = Arc::new(AtomicUsize::new(0));
    let dark_theme_hits = Arc::new(AtomicUsize::new(0));

    let editor_events_clone = editor_events.clone();
    let editor_theme_hits = dark_theme_hits.clone();
    let editor_island = Window::spawn_on_own_thread("editor-island", move |window, session| {
        let status = Label::new("Editor ready");
        let _ = window.add_child(&OwnedWidget::new(status));

        let theme_sub = subscribe(move |change| {
            if change.current.variant == ThemeVariant::Dark {
                editor_theme_hits.fetch_add(1, Ordering::AcqRel);
            }
        });

        let weak_window = window.downgrade();
        let route_guard = IslandEventRouter::register_local(editor_surface, move |event| match event {
            IslandWindowEvent::PointerMotion { .. } => {
                editor_events_clone.fetch_add(1, Ordering::AcqRel);
            }
            IslandWindowEvent::CloseRequested => {
                if let Some(win) = weak_window.upgrade() {
                    win.widget().destroy();
                }
            }
            _ => {}
        });

        session.retain((theme_sub, route_guard));
    })
    .expect("spawn editor island");

    let inspector_theme_hits = dark_theme_hits.clone();
    let inspector_events = Arc::new(AtomicUsize::new(0));
    let inspector_events_clone = inspector_events.clone();
    let inspector_island = WindowGroup::spawn_island("inspector-island", move |group, session| {
        let inspector = Window::new();
        let _ = group.add_window(&inspector);

        let theme_sub = subscribe(move |change| {
            if change.current.variant == ThemeVariant::Dark {
                inspector_theme_hits.fetch_add(1, Ordering::AcqRel);
            }
        });

        let route_guard = IslandEventRouter::register_local(inspector_surface, move |event| {
            if matches!(event, IslandWindowEvent::Custom(_)) {
                inspector_events_clone.fetch_add(1, Ordering::AcqRel);
            }
        });

        session.retain((inspector, group.clone(), theme_sub, route_guard));
    })
    .expect("spawn inspector island");

    for step in 0..ROUTED_EVENT_COUNT {
        assert!(IslandEventRouter::route_event(
            editor_surface,
            IslandWindowEvent::PointerMotion {
                x: step as f64,
                y: step as f64,
            },
        ));
        assert!(IslandEventRouter::route_event(
            inspector_surface,
            IslandWindowEvent::Custom(step as u64),
        ));
    }

    // Global theme change broadcasts asynchronously to every active UI Island.
    set_theme(Theme::dark());

    assert!(wait_until(WAIT_TIMEOUT, || {
        editor_events.load(Ordering::Acquire) == ROUTED_EVENT_COUNT
            && inspector_events.load(Ordering::Acquire) == ROUTED_EVENT_COUNT
            && dark_theme_hits.load(Ordering::Acquire) >= 2
    }));

    println!(
        "multi_island_windows: editor_id={} inspector_id={} editor_events={} inspector_events={} dark_hits={}",
        editor_island.id().raw(),
        inspector_island.id().raw(),
        editor_events.load(Ordering::Acquire),
        inspector_events.load(Ordering::Acquire),
        dark_theme_hits.load(Ordering::Acquire),
    );

    assert!(IslandEventRouter::route_event(
        editor_surface,
        IslandWindowEvent::CloseRequested,
    ));
    editor_island.join();
    inspector_island.join();
    set_theme(original_theme);
}

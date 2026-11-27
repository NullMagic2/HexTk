//! Module: hex_toolkit.tests.verify_hex.h07b.indicators
//! Purpose: Verify level bars, spinners, progress bars and separators: detailed offset
//! callbacks, measurement and allocation from caller metrics, immutable geometry handoff,
//! reentrant callbacks and terminal destroy.
//! Created: 2026-11-24
//! Architecture: Widgets are standalone (shown, no toplevel); geometry comes from explicit
//! caller metrics so each rectangle follows the GTK source formulas, and callbacks log their
//! payloads to prove ordering, reentry and that nothing is delivered after destroy.

use crate::hex_h07_support::{Log, pixels, show};
use hex_toolkit::box_layout::{BoxMeasurement, BoxOrientation};
use hex_toolkit::layout::RequestedSize;
use hex_toolkit::level_bar::{
    LevelBar, LevelBarBlockMetrics, LevelBarError, LevelBarInsets, LevelBarLayoutMetrics,
    LevelBarMode,
};
use hex_toolkit::progress_bar::{ProgressBar, ProgressBarError, ProgressBarLayoutMetrics};
use hex_toolkit::separator::{Separator, SeparatorError};
use hex_toolkit::spinner::{
    SPINNER_SPOKE_COUNT, Spinner, SpinnerChangeKind, SpinnerError, SpinnerInsets,
    SpinnerLayoutMetrics,
};
use hex_toolkit::vector_path::FlattenOptions;
use hex_toolkit::widget::WidgetError;
use hex_toolkit::widget_layout::WidgetLayoutDirection;

const MS: u64 = 1_000_000;

fn sizes(minimum: u32, natural: u32) -> RequestedSize {
    RequestedSize::new(minimum, natural).unwrap()
}

fn measurement(width: (u32, u32), height: (u32, u32)) -> BoxMeasurement {
    BoxMeasurement {
        horizontal: sizes(width.0, width.1),
        vertical: sizes(height.0, height.1),
    }
}

#[test]
fn level_bar_detailed_offset_handlers_match_the_emitted_name_even_after_reentrant_removal() {
    let bar = LevelBar::new();
    bar.widget().show().unwrap();
    let log = Log::default();
    assert_eq!(
        bar.connect_offset_changed_for("", |_| {}),
        Err(LevelBarError::InvalidOffsetName)
    );
    let (sink, weak) = (log.clone(), bar.downgrade());
    bar.connect_offset_changed(move |change| {
        let name = change.name.as_deref().unwrap_or("<none>").to_owned();
        sink.push(format!(
            "any {name} {:?}->{}",
            change.previous, change.value
        ));
        if name == "mid" {
            // Reentrant removal while the event for "mid" is being delivered.
            weak.upgrade()
                .unwrap()
                .remove_offset_value(Some("mid"))
                .unwrap();
        }
    });
    let sink = log.clone();
    let mid = bar
        .connect_offset_changed_for("mid", move |change| {
            sink.push(format!(
                "mid-detail {:?}->{}",
                change.previous, change.value
            ));
        })
        .unwrap();
    let sink = log.clone();
    bar.connect_offset_changed_for("low", move |change| {
        sink.push(format!(
            "low-detail {:?}->{}",
            change.previous, change.value
        ));
    })
    .unwrap();
    bar.add_offset_value(Some("low"), 0.1).unwrap();
    bar.add_offset_value(Some("mid"), 0.5).unwrap();
    bar.add_offset_value(None, 0.6).unwrap();
    assert_eq!(
        log.take(),
        [
            "any low Some(0.25)->0.1",
            "low-detail Some(0.25)->0.1",
            "any mid None->0.5",
            "mid-detail None->0.5",
            "any <none> None->0.6",
        ],
        "the detail matches the emitted name although the live list lost it; None has no detail"
    );
    assert_eq!(
        bar.get_offset_value(Some("mid")),
        None,
        "the reentrant removal committed"
    );
    assert!(bar.disconnect_offset_changed(mid));
    assert!(!bar.disconnect_offset_changed(mid));
    let changes = Log::default();
    let sink = changes.clone();
    bar.connect_changed(move |change| sink.push(format!("{change:?}")));
    bar.set_value(0.7).unwrap();
    let offsets = bar.offsets();
    bar.widget().destroy();
    let destroyed = Err(LevelBarError::Widget(WidgetError::Destroyed));
    assert_eq!(bar.set_value(0.2), destroyed, "set_value after destroy");
    assert_eq!(
        bar.set_max_value(3.0),
        destroyed,
        "set_max_value after destroy"
    );
    assert_eq!(
        bar.set_mode(LevelBarMode::Discrete),
        destroyed,
        "set_mode after destroy"
    );
    assert_eq!(
        bar.add_offset_value(Some("late"), 0.3),
        destroyed,
        "add_offset_value after destroy"
    );
    assert_eq!(
        bar.remove_offset_value(Some("low")),
        destroyed,
        "remove_offset_value after destroy"
    );
    assert_eq!(
        (bar.value(), bar.offsets()),
        (0.7, offsets),
        "the last state stays readable"
    );
    assert_eq!(
        changes.take(),
        ["Value"],
        "nothing is emitted by refused writes"
    );
    assert!(log.names().is_empty());
    let weak = bar.downgrade();
    drop(bar);
    assert!(weak.upgrade().is_none(), "callbacks hold the bar weakly");
}

#[test]
fn level_bar_blocks_aggregate_resolved_minima_and_keep_handed_off_geometry() {
    let bar = LevelBar::new_for_interval(0.0, 4.0).unwrap();
    bar.widget().show().unwrap();
    bar.set_mode(LevelBarMode::Discrete).unwrap();
    bar.set_value(3.0).unwrap();
    assert_eq!((bar.num_blocks(), bar.num_nodes()), (4, 4));
    let metrics = LevelBarLayoutMetrics {
        blocks: vec![
            LevelBarBlockMetrics {
                minimum_width: 5,
                minimum_height: 3,
            },
            LevelBarBlockMetrics {
                minimum_width: 4,
                minimum_height: 2,
            },
            LevelBarBlockMetrics {
                minimum_width: 5,
                minimum_height: 3,
            },
            LevelBarBlockMetrics {
                minimum_width: 2,
                minimum_height: 1,
            },
        ],
        insets: LevelBarInsets {
            left: 1,
            right: 1,
            top: 2,
            bottom: 2,
        },
        minimum_width: 0,
        minimum_height: 0,
    };
    let measured = bar.measure(&metrics).unwrap();
    assert_eq!(
        (measured.horizontal, measured.vertical),
        (sizes(22, 22), sizes(7, 7)),
        "four largest blocks of 5 px plus the 2 px insets; height 3 + 4"
    );
    let geometry = bar.allocate(pixels(0, 0, 30, 10), &metrics).unwrap();
    assert_eq!(show(geometry.trough), "1,2 28x6");
    let blocks: Vec<_> = geometry
        .blocks
        .iter()
        .map(|block| format!("{} {}", show(block.bounds), block.filled))
        .collect();
    assert_eq!(
        blocks,
        [
            "1,2 7x6 true",
            "8,2 7x6 true",
            "15,2 7x6 true",
            "22,2 7x6 false"
        ]
    );
    bar.set_inverted(true).unwrap();
    let inverted = bar.allocate(pixels(0, 0, 30, 10), &metrics).unwrap();
    let filled: Vec<_> = inverted.blocks.iter().map(|block| block.filled).collect();
    assert_eq!(
        filled,
        [false, true, true, true],
        "inversion fills from the far end"
    );
    assert_eq!(
        geometry.blocks[3].filled, false,
        "handed-off geometry is unaffected"
    );
    let narrow = bar.allocate(pixels(0, 0, 10, 10), &metrics).unwrap();
    assert_eq!(
        narrow
            .blocks
            .last()
            .map(|block| show(block.bounds))
            .as_deref(),
        Some("16,2 5x6"),
        "block minima overflow an undersized trough instead of shrinking"
    );
    bar.set_orientation(BoxOrientation::Vertical).unwrap();
    let measured = bar.measure(&metrics).unwrap();
    assert_eq!(
        (measured.horizontal, measured.vertical),
        (sizes(7, 7), sizes(16, 16))
    );
    let short = LevelBarLayoutMetrics::unstyled(&bar);
    assert_eq!(short.blocks.len(), 4);
    let mut wrong = short.clone();
    wrong.blocks.pop();
    assert_eq!(
        bar.measure(&wrong).err(),
        Some(LevelBarError::InvalidMetrics)
    );
    assert_eq!(
        bar.allocate(pixels(0, 0, 10, 40), &wrong).err(),
        Some(LevelBarError::InvalidMetrics)
    );
    bar.set_mode(LevelBarMode::Continuous).unwrap();
    bar.set_value(0.0).unwrap();
    let continuous = LevelBarLayoutMetrics::unstyled(&bar);
    assert_eq!(
        continuous.blocks.len(),
        2,
        "trough fill plus the empty node"
    );
    let empty = bar.allocate(pixels(0, 0, 10, 40), &continuous).unwrap();
    assert_eq!(empty.node_count, 2);
    assert!(
        empty.blocks.iter().all(|block| !block.filled),
        "zero value suppresses the fill"
    );
    bar.set_max_value(2.0).unwrap();
    bar.set_value(2.0).unwrap();
    bar.set_min_value(2.0).unwrap();
    assert_eq!(
        bar.allocate(pixels(0, 0, 10, 40), &continuous).err(),
        Some(LevelBarError::UndefinedFill),
        "a nonzero value in a zero interval has no fill fraction"
    );
    bar.set_min_value(0.0).unwrap();
    bar.set_max_value(4.0).unwrap();
    bar.set_value(2.0).unwrap();
    let shown = bar.allocate(pixels(0, 0, 10, 40), &continuous).unwrap();
    assert!(
        shown.drawable
            && !shown
                .primitives(FlattenOptions::default())
                .unwrap()
                .is_empty()
    );
    bar.widget().hide().unwrap();
    let hidden = bar.allocate(pixels(0, 0, 10, 40), &continuous).unwrap();
    assert!(
        !hidden.drawable,
        "a hidden bar hands off undrawable geometry"
    );
    assert!(
        hidden
            .primitives(FlattenOptions::default())
            .unwrap()
            .is_empty()
    );
    assert!(shown.drawable, "the earlier geometry is an owned copy");
    bar.widget().destroy();
}

#[test]
fn spinners_paint_twelve_spokes_only_while_running_and_shown() {
    let spinner = Spinner::new();
    spinner.widget().show().unwrap();
    let metrics = SpinnerLayoutMetrics {
        requests: measurement((16, 16), (16, 16)),
        insets: SpinnerInsets {
            left: 2,
            right: 2,
            top: 1,
            bottom: 3,
        },
    };
    let stopped = spinner.allocate(pixels(10, 10, 32, 32), metrics).unwrap();
    assert_eq!(show(stopped.icon), "12,11 28x28");
    assert!(
        !stopped.drawable
            && stopped
                .primitives(FlattenOptions::default())
                .unwrap()
                .is_empty()
    );
    spinner.start().unwrap();
    let id = spinner.animation_id().unwrap();
    spinner.advance_frame(id, 0).unwrap();
    spinner.advance_frame(id, 250 * MS).unwrap();
    let running = spinner.allocate(pixels(10, 10, 32, 32), metrics).unwrap();
    assert_eq!(running.snapshot.phase_ns, 250 * MS);
    let spokes = running.primitives(FlattenOptions::default()).unwrap();
    assert_eq!(spokes.len(), SPINNER_SPOKE_COUNT);
    assert!(
        spokes
            .iter()
            .all(|spoke| spoke.opacity > 0.0 && spoke.opacity <= 1.0)
    );
    let distinct: std::collections::BTreeSet<u64> = spokes
        .iter()
        .map(|spoke| (spoke.opacity * 1000.0).round() as u64)
        .collect();
    assert!(distinct.len() > 1, "spokes fade: {distinct:?}");
    spinner.widget().hide().unwrap();
    let hidden = spinner.allocate(pixels(10, 10, 32, 32), metrics).unwrap();
    assert!(
        !hidden.drawable && !spinner.needs_frame(),
        "concealed spinners paint nothing"
    );
    assert!(
        hidden
            .primitives(FlattenOptions::default())
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        running.primitives(FlattenOptions::default()).unwrap().len(),
        12,
        "owned geometry"
    );
    let tight = SpinnerLayoutMetrics {
        requests: metrics.requests,
        insets: SpinnerInsets {
            left: 20,
            right: 20,
            top: 0,
            bottom: 0,
        },
    };
    assert_eq!(
        spinner.allocate(pixels(0, 0, 32, 32), tight).err(),
        Some(SpinnerError::InsetsDoNotFit)
    );
    let tiny = spinner
        .allocate(pixels(0, 0, 4, 4), SpinnerLayoutMetrics::unstyled())
        .unwrap();
    assert_eq!(show(tiny.icon), "0,0 4x4", "undersized icons are accepted");
    spinner.widget().destroy();
    assert_eq!(
        spinner.allocate(pixels(0, 0, 32, 32), metrics).err(),
        Some(SpinnerError::Widget(WidgetError::Destroyed))
    );
}

#[test]
fn spinner_callbacks_see_committed_state_and_reentrant_stops_keep_history() {
    let spinner = Spinner::new();
    spinner.widget().show().unwrap();
    let log = Log::default();
    let (sink, weak) = (log.clone(), spinner.downgrade());
    spinner.connect_changed(move |kind| {
        let spinner = weak.upgrade().unwrap();
        let snapshot = spinner.snapshot();
        sink.push(format!(
            "{kind:?} running {} phase {}",
            snapshot.running,
            snapshot.phase_ns / MS
        ));
        if *kind == SpinnerChangeKind::Frame && snapshot.phase_ns >= 500 * MS {
            spinner.stop().unwrap();
            sink.push("stopped inside".to_owned());
        }
    });
    let sink = log.clone();
    spinner.connect_changed(move |kind| sink.push(format!("second {kind:?}")));
    spinner.start().unwrap();
    let id = spinner.animation_id().unwrap();
    spinner.advance_frame(id, 100 * MS).unwrap();
    spinner.advance_frame(id, 700 * MS).unwrap();
    assert_eq!(
        log.take(),
        [
            "Running running true phase 0",
            "second Running",
            "Frame running true phase 0",
            "second Frame",
            "Frame running true phase 600",
            "Running running false phase 0",
            "second Running",
            "stopped inside",
            "second Frame"
        ],
        "the nested stop is delivered to every handler before the outer Frame continues"
    );
    assert_eq!(
        spinner.advance_frame(id, 800 * MS),
        Err(SpinnerError::NotRunning)
    );
    assert_eq!(
        spinner.snapshot().last_observed_time_ns,
        Some(700 * MS),
        "history is kept"
    );
    spinner.reset_clock().unwrap();
    assert_eq!(
        log.take(),
        ["ClockReset running false phase 0", "second ClockReset"]
    );
    spinner.start().unwrap();
    log.take();
    spinner.widget().destroy();
    assert_eq!(
        log.take(),
        ["Destroyed running true phase 0", "second Destroyed"]
    );
    assert_eq!(
        spinner.animation_id(),
        None,
        "destroy retires the frame identity"
    );
    assert!(matches!(
        spinner.stop(),
        Err(SpinnerError::Widget(WidgetError::Destroyed))
    ));
    assert!(matches!(
        spinner.set_period_ns(5),
        Err(SpinnerError::Widget(WidgetError::Destroyed))
    ));
    assert!(
        spinner.snapshot().running,
        "a destroyed spinner keeps its last request"
    );
    assert!(log.names().is_empty());
}

#[test]
fn progress_geometry_anchors_the_trough_and_hands_off_owned_rectangles() {
    let bar = ProgressBar::new();
    bar.widget().show().unwrap();
    let metrics = ProgressBarLayoutMetrics {
        trough: measurement((50, 50), (6, 6)),
        text: measurement((20, 40), (10, 10)),
        progress_minimum_width: 4,
        progress_minimum_height: 6,
    };
    bar.set_fraction(0.5).unwrap();
    let snapshot = bar.snapshot();
    let measured = snapshot.measure(metrics).unwrap();
    assert_eq!(
        (measured.horizontal, measured.vertical),
        (sizes(50, 50), sizes(6, 6))
    );
    let geometry = snapshot.geometry(pixels(10, 20, 120, 30), metrics).unwrap();
    assert_eq!(
        show(geometry.trough),
        "10,44 120x6",
        "the trough anchors at the bottom"
    );
    assert_eq!(show(geometry.progress), "10,44 62x6", "4 + (120 - 4) * 0.5");
    assert_eq!(geometry.text, None);
    assert!(geometry.flags.touches_left && !geometry.flags.touches_right);
    assert!(!geometry.flags.empty && !geometry.flags.full && !geometry.flags.pulse);
    bar.set_direction(WidgetLayoutDirection::RightToLeft)
        .unwrap();
    let mirrored = bar
        .snapshot()
        .geometry(pixels(10, 20, 120, 30), metrics)
        .unwrap();
    assert_eq!(show(mirrored.progress), "68,44 62x6");
    assert!(!mirrored.flags.touches_left && mirrored.flags.touches_right);
    assert_eq!(
        show(geometry.progress),
        "10,44 62x6",
        "the earlier geometry is unaffected"
    );
    bar.set_direction(WidgetLayoutDirection::LeftToRight)
        .unwrap();
    bar.set_show_text(true).unwrap();
    let measured = bar.snapshot().measure(metrics).unwrap();
    assert_eq!(
        measured.vertical,
        sizes(16, 16),
        "horizontal bars stack the text above"
    );
    let labelled = bar
        .snapshot()
        .geometry(pixels(10, 20, 120, 30), metrics)
        .unwrap();
    assert_eq!(labelled.text.map(show).as_deref(), Some("50,20 40x10"));
    assert_eq!(
        bar.snapshot().geometry(pixels(0, 0, 40, 30), metrics).err(),
        Some(ProgressBarError::BelowMinimum)
    );
    bar.set_fraction(1.0).unwrap();
    let full = bar
        .snapshot()
        .geometry(pixels(10, 20, 120, 30), metrics)
        .unwrap();
    assert!(full.flags.full && full.flags.touches_left && full.flags.touches_right);
    assert_eq!(show(full.progress), "10,44 120x6");
    bar.pulse(1_000 * MS).unwrap();
    let pulsing = bar
        .snapshot()
        .geometry(pixels(10, 20, 120, 30), metrics)
        .unwrap();
    assert!(pulsing.flags.pulse && !pulsing.flags.full);
    assert_eq!(
        show(pulsing.progress),
        "10,44 27x6",
        "activity blocks are a fifth of the space"
    );
    let vertical = ProgressBarLayoutMetrics::legacy(BoxOrientation::Vertical);
    bar.set_orientation(BoxOrientation::Vertical).unwrap();
    bar.set_show_text(false).unwrap();
    bar.set_fraction(0.0).unwrap();
    let empty = bar
        .snapshot()
        .geometry(pixels(0, 0, 40, 100), vertical)
        .unwrap();
    assert!(empty.flags.empty && empty.flags.touches_top && !empty.flags.touches_bottom);
    assert_eq!(empty.progress.height(), 0);
    bar.widget().destroy();
    assert_eq!(
        bar.set_fraction(0.3),
        Err(ProgressBarError::Widget(WidgetError::Destroyed))
    );
    assert_eq!(
        bar.pulse(2_000 * MS),
        Err(ProgressBarError::Widget(WidgetError::Destroyed))
    );
    assert_eq!(bar.fraction(), 0.0, "destroyed bars keep their state");
    assert!(
        bar.snapshot()
            .geometry(pixels(0, 0, 40, 100), vertical)
            .is_ok(),
        "snapshots stay usable"
    );
}

#[test]
fn separators_refuse_undersized_geometry_and_terminal_changes() {
    let separator = Separator::new(BoxOrientation::Horizontal);
    separator.widget().show().unwrap();
    let log = Log::default();
    let sink = log.clone();
    let handler = separator
        .connect_changed(move |change| sink.push(format!("{:?}", change.orientation)))
        .unwrap();
    separator
        .set_orientation(BoxOrientation::Horizontal)
        .unwrap();
    separator.set_orientation(BoxOrientation::Vertical).unwrap();
    assert_eq!(
        log.take(),
        ["Vertical"],
        "an unchanged orientation is a no-op"
    );
    let requests = measurement((1, 1), (10, 10));
    let geometry = separator.geometry(pixels(5, 5, 1, 40), requests).unwrap();
    assert_eq!(
        (geometry.orientation, show(geometry.bounds)),
        (BoxOrientation::Vertical, "5,5 1x40".to_owned())
    );
    assert_eq!(
        separator.geometry(pixels(0, 0, 1, 9), requests),
        Err(SeparatorError::BelowMinimum)
    );
    assert_eq!(
        separator.geometry(pixels(0, 0, u32::MAX, 10), requests),
        Err(SeparatorError::ExtentLimit)
    );
    separator.widget().destroy();
    assert_eq!(
        separator.set_orientation(BoxOrientation::Horizontal),
        Err(SeparatorError::Widget(WidgetError::Destroyed))
    );
    assert_eq!(separator.orientation(), BoxOrientation::Vertical);
    assert!(log.names().is_empty());
    assert!(matches!(
        separator.connect_changed(|_| {}),
        Err(SeparatorError::Widget(WidgetError::Destroyed))
    ));
    assert_eq!(
        geometry.orientation,
        BoxOrientation::Vertical,
        "geometry is an owned copy"
    );
    let weak = separator.downgrade();
    let _ = separator.disconnect_changed(handler);
    drop(separator);
    assert!(weak.upgrade().is_none());
}

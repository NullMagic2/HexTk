//! Module: hex_toolkit.tests.verify_deep.gaps.input
//! Purpose: Verify GTK 3.24 native pointer input of the Paned handle and of GtkRange (Scale,
//! Scrollbar): the handle's extra grab area, slider drags keeping the grab offset, trough
//! warps and pages with their repeat timer, steppers, the scroll-event class handler with
//! change-value scroll types, and the slider's prelight/active states.
//! Created: 2026-11-20
//! Architecture: Scenes are real Xvfb toplevels from the d01 harness; xdotool input takes GDK's
//! path to the widgets' own input windows and gestures. No test installs input adapters.

use crate::deep_d01_harness::{
    PRIMARY_BUTTON, QUIET_PERIOD, SECONDARY_BUTTON, Scene, named_event_box, xdotool,
};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::css::CssStylesheet;
use hex_toolkit::fixed::Fixed;
use hex_toolkit::paned::Paned;
use hex_toolkit::range::{RangeModel, RangeSensitivity, RangeValueRequest};
use hex_toolkit::range_input::RangeLocation;
use hex_toolkit::scale::{Scale, ScalePosition};
use hex_toolkit::scrollbar::Scrollbar;
use hex_toolkit::scrolled_window::{ScrolledWindow, ScrolledWindowPolicies, ScrolledWindowPolicy};
use hex_toolkit::style_context::STYLE_PROVIDER_PRIORITY_APPLICATION;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::widget::{WidgetState, WidgetStateFlags};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::x11::X11WindowGeometry;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

const DRAG_STEPS: i32 = 6;
const STEP_PAUSE: Duration = Duration::from_millis(40);
const HALVES: i32 = 2;
const PANE_WIDTH: i32 = 120;
const PANE_HEIGHT: i32 = 80;
const PANED_SHIFT: i32 = 30;
/// One logical pixel of the divider may be lost to rounding of the press offset.
const PANED_TOLERANCE: i32 = 1;
const PANED_HANDLE_WIDTH: i32 = 6;
const PANED_HANDLE_CSS: &str = "paned > separator { min-width: 6px; min-height: 6px; }";
/// GTK HANDLE_EXTRA_SIZE.
const HANDLE_EXTRA: i32 = 6;
/// Inside the extra area, and well outside it.
const NEAR_HANDLE: i32 = 4;
const FAR_FROM_HANDLE: i32 = 10;
/// A border around the pane, so the extra area above it lies inside the toplevel.
const PANE_BORDER: u16 = 12;
const MIDDLE_BUTTON: u32 = 2;
/// Without a theme the slider has no size; this gives it a 10 px square.
const RANGE_CSS: &str = "slider { min-width: 10px; min-height: 10px; } \
                         button { min-width: 16px; min-height: 16px; }";
const SCALE_WIDTH: i32 = 210;
const SCALE_HEIGHT: i32 = 40;
const SLIDER: i32 = 10;
const SCALE_UPPER: f64 = 100.0;
const SCALE_STEP: f64 = 1.0;
const SCALE_PAGE: f64 = 10.0;
const SCALE_START: f64 = 50.0;
/// Integer slider positions and the warp's low/high average allow one value unit.
const VALUE_TOLERANCE: f64 = 1.0;
const SLIDER_SHIFT: i32 = 40;
/// GTK's fine-tune factor for scales.
const SCALE_ZOOM: f64 = 0.25;
/// GTK TIMEOUT_INITIAL, then repeats every TIMEOUT_REPEAT times SCROLL_DELAY_FACTOR.
const TIMEOUT_INITIAL: Duration = Duration::from_millis(500);
const TIMEOUT_REPEAT: Duration = Duration::from_millis(250);
/// A short hold ends before the repeat starts; a long one sees two repeats.
const SHORT_HOLD: Duration = Duration::from_millis(300);
const LONG_HOLD: Duration = Duration::from_millis(1100);
const REPEAT_UPPER: f64 = 10_000.0;
const MARK_VALUE: f64 = 50.0;
const NEAR_MARK: f64 = 49.5;
const NEAR_MARK_SHIFT: i32 = 4;
const FILL_LEVEL: f64 = 40.0;
/// A warp here lands the slider on an odd pixel: 32.5 unrounded.
const ROUND_PRESS_X: i32 = 72;
const SCROLLBAR_WIDTH: i32 = 300;
const SCROLLBAR_HEIGHT: i32 = 16;
const STEPPER: i32 = 16;
const BAR_UPPER: f64 = 1000.0;
const BAR_PAGE_SIZE: f64 = 100.0;
const BAR_STEP: f64 = 10.0;
const BAR_PAGE: f64 = 90.0;
/// GTK's scrollbar wheel unit: min(page^(2/3), page/2).
const WHEEL_EXPONENT: f64 = 2.0 / 3.0;
const BAR_SHIFT: i32 = 60;
/// GTK AUTOSCROLL_FACTOR: steppers move a twentieth of a step or page per frame.
const AUTOSCROLL_FACTOR: f64 = 20.0;
const STEPPER_HOLD: Duration = Duration::from_millis(300);
/// A trough press this far into the trough lies just past the slider at value 0.
const PAGE_PRESS_OFFSET: i32 = 40;
/// Long enough for pages at 0, 750, 1000 and 1250 ms.
const PAGE_HOLD: Duration = Duration::from_millis(1450);
const PAGE_REPEATS: usize = 4;
const TIMER_SLACK: Duration = Duration::from_millis(30);
const TIMER_LATENESS: Duration = Duration::from_millis(150);
/// A page size where page^(2/3) lies between page/3 and page/2.
const SMALL_PAGE: i32 = 20;
const TALL_CHILD: i32 = 1000;
const NARROW_CHILD: i32 = 100;
const VIEW_WIDTH: i32 = 200;
/// Distinct gadget colours, a hover colour for the slider, :disabled steppers, an arrow
/// colour and the sizes RANGE_CSS gives.
const BAR_PAINT_CSS: &str = "scrollbar { background-color: #123456; } \
     trough { background-color: #ff0000; } \
     slider { background-color: #00ff00; min-width: 10px; min-height: 10px; } \
     slider:hover { background-color: #0000ff; } \
     button { background-color: #ffff00; color: #000000; min-width: 16px; min-height: 16px; } \
     button:disabled { background-color: #808080; }";
const RED: [u8; 3] = [0xff, 0, 0];
const GREEN: [u8; 3] = [0, 0xff, 0];
const BLUE: [u8; 3] = [0, 0, 0xff];
const YELLOW: [u8; 3] = [0xff, 0xff, 0];
const GRAY: [u8; 3] = [0x80, 0x80, 0x80];
/// A stepper corner pixel, clear of its centred arrow.
const STEPPER_CORNER: i32 = 1;

/// Presses at start, moves in the given number of steps by (dx, dy) and releases there.
fn drag_in_steps(scene: &Scene, start: (i32, i32), dx: i32, dy: i32, steps: i32) {
    scene.press_at(start, PRIMARY_BUTTON);
    scene.settle_for(QUIET_PERIOD);
    for step in 1..=steps {
        scene.move_to((start.0 + dx * step / steps, start.1 + dy * step / steps));
        scene.settle_for(STEP_PAUSE);
    }
    scene.release(PRIMARY_BUTTON);
    scene.settle_for(QUIET_PERIOD);
}

fn drag(scene: &Scene, start: (i32, i32), dx: i32, dy: i32) {
    drag_in_steps(scene, start, dx, dy, DRAG_STEPS);
}

/// A horizontal pane of two event boxes whose handle is PANED_HANDLE_WIDTH wide.
fn handle_pane() -> Paned {
    let paned = Paned::horizontal();
    let first = named_event_box("first", PANE_WIDTH, PANE_HEIGHT);
    let second = named_event_box("second", PANE_WIDTH, PANE_HEIGHT);
    paned.add_first(OwnedWidget::new(first)).unwrap();
    paned.add_second(OwnedWidget::new(second)).unwrap();
    let sheet =
        CssStylesheet::parse(PANED_HANDLE_CSS, STYLE_PROVIDER_PRIORITY_APPLICATION).unwrap();
    paned
        .widget()
        .get_style_context()
        .unwrap()
        .add_provider(Arc::new(sheet));
    paned
}

fn wait<T>(scene: &Scene, future: impl std::future::Future<Output = T>) -> T {
    scene
        .runtime
        .context()
        .wait_future(future, crate::deep_d01_harness::SETTLE_DEADLINE)
        .expect("native request finishes")
}

/// Drags from x (pane coordinates, at the given pane y) by -PANED_SHIFT and reports whether the
/// divider followed.
fn drags_divider(scene: &Scene, paned: &Paned, x: i32, y: i32) -> bool {
    let before = paned.position();
    let start = scene.point_in(&paned.widget(), x, y);
    drag_in_steps(scene, start, -PANED_SHIFT, 0, 1);
    let moved = (paned.position() - (before - PANED_SHIFT)).abs() <= PANED_TOLERANCE;
    assert!(
        moved || paned.position() == before,
        "a drag either follows the pointer or moves nothing: {} from {before} at {x},{y}",
        paned.position()
    );
    moved
}

#[test]
fn a_press_beside_a_narrow_paned_handle_drags_and_its_input_window_carries_the_cursor() {
    on_scenario_stack(|| {
        let paned = handle_pane();
        let scene = Scene::open(&OwnedWidget::new(paned.clone()));
        let middle = PANE_HEIGHT / HALVES;
        // The handle input window is the handle grown by HANDLE_EXTRA on every side.
        let window = paned.get_handle_window().expect("realized handle window");
        let geometry = wait(&scene, window.get_geometry()).unwrap();
        let origin = paned.widget().allocation();
        assert_eq!(
            (geometry.x, geometry.y, geometry.width, geometry.height),
            (
                f64::from(origin.x + paned.position() - HANDLE_EXTRA),
                f64::from(origin.y - HANDLE_EXTRA),
                f64::from(PANED_HANDLE_WIDTH + HANDLE_EXTRA * 2),
                f64::from(origin.height + HANDLE_EXTRA * 2),
            )
        );
        let cursor = window.get_cursor().unwrap();
        assert_eq!(
            cursor.as_ref().and_then(|cursor| cursor.name()),
            Some("col-resize"),
            "the whole grab area shows the resize cursor"
        );
        // Left of the visible handle, inside the extra area: the press offset is kept.
        let position = paned.position();
        assert!(drags_divider(
            &scene,
            &paned,
            position - NEAR_HANDLE,
            middle
        ));
        // Right of the visible handle, inside the extra area.
        let position = paned.position();
        let right = position + PANED_HANDLE_WIDTH + NEAR_HANDLE - 1;
        assert!(drags_divider(&scene, &paned, right, middle));
        // Beyond the extra area the press reaches the pane child: nothing moves.
        let position = paned.position();
        assert!(!drags_divider(
            &scene,
            &paned,
            position - FAR_FROM_HANDLE,
            middle
        ));
    });
}

#[test]
fn a_wide_paned_handle_has_no_extra_grab_area() {
    on_scenario_stack(|| {
        let paned = handle_pane();
        paned.set_wide_handle(true).unwrap();
        let scene = Scene::open(&OwnedWidget::new(paned.clone()));
        let middle = PANE_HEIGHT / HALVES;
        let window = paned.get_handle_window().expect("realized handle window");
        let geometry = wait(&scene, window.get_geometry()).unwrap();
        let origin = paned.widget().allocation();
        let position = paned.position();
        assert_eq!(
            (geometry.x, geometry.y, geometry.width, geometry.height),
            (
                f64::from(origin.x + position),
                f64::from(origin.y),
                f64::from(PANED_HANDLE_WIDTH),
                f64::from(origin.height),
            )
        );
        assert!(!drags_divider(
            &scene,
            &paned,
            position - NEAR_HANDLE,
            middle
        ));
        // The visible handle itself still drags.
        let position = paned.position();
        assert!(drags_divider(
            &scene,
            &paned,
            position + PANED_HANDLE_WIDTH / HALVES,
            middle
        ));
        // Turning wide-handle off re-grows the input window on the next allocation.
        paned.set_wide_handle(false).unwrap();
        assert!(scene.settle_until(|| {
            wait(&scene, window.get_geometry()).is_ok_and(|geometry| {
                geometry.width == f64::from(PANED_HANDLE_WIDTH + HANDLE_EXTRA * 2)
            })
        }));
    });
}

#[test]
fn the_extra_grab_area_reaches_past_the_pane_allocation() {
    on_scenario_stack(|| {
        let paned = handle_pane();
        let frame = WidgetBox::new(BoxOrientation::Vertical, 0);
        frame.set_border_width(PANE_BORDER).unwrap();
        frame.add(OwnedWidget::new(paned.clone())).unwrap();
        let scene = Scene::open(&OwnedWidget::new(frame));
        // GTK does not clamp the grown handle to the pane: a press just above the pane, over
        // the handle column, still grabs it.
        let position = paned.position();
        let above = -NEAR_HANDLE;
        assert!(drags_divider(
            &scene,
            &paned,
            position + PANED_HANDLE_WIDTH / HALVES,
            above
        ));
        let position = paned.position();
        assert!(!drags_divider(
            &scene,
            &paned,
            position + PANED_HANDLE_WIDTH / HALVES,
            -FAR_FROM_HANDLE
        ));
    });
}

/// A range under the fixture CSS giving its slider and steppers a size.
fn styled(widget: &WidgetState) {
    let sheet = CssStylesheet::parse(RANGE_CSS, STYLE_PROVIDER_PRIORITY_APPLICATION).unwrap();
    widget
        .get_style_context()
        .unwrap()
        .add_provider(Arc::new(sheet));
}

/// A horizontal 0..100 scale (step 1, page 10) at 50 without a value label.
fn scale_with(upper: f64) -> (Scale, Adjustment) {
    let adjustment = Adjustment::new(SCALE_START, 0.0, upper, SCALE_STEP, SCALE_PAGE, 0.0).unwrap();
    let scale = Scale::horizontal(Some(adjustment.clone())).unwrap();
    scale.set_draw_value(false).unwrap();
    scale
        .widget()
        .set_size_request(SCALE_WIDTH, SCALE_HEIGHT)
        .unwrap();
    styled(&scale.widget());
    (scale, adjustment)
}

/// Logs "change:<action>" from change-value and "value" from value-changed.
fn log_range(range: &RangeModel, log: &NameLog) {
    let sink = log.clone();
    range.connect_change_value(move |request: &RangeValueRequest| {
        sink.push(&format!("change:{:?}", request.action));
        false
    });
    let sink = log.clone();
    range.connect_value_changed(move |_| sink.push("value"));
}

/// GTK coord_to_value for the fixture scale: the trough spans the allocation and the slider
/// travels over the trough minus its length.
fn scale_value_at(coordinate: f64, width: i32, upper: f64) -> f64 {
    (coordinate.max(0.0) / f64::from(width - SLIDER) * upper).clamp(0.0, upper)
}

/// The slider centre of the fixture scale at a value (the slider overhangs the trough by
/// half its length at both ends).
fn slider_center(value: f64, width: i32, upper: f64) -> i32 {
    let travel = f64::from(width);
    (-SLIDER / HALVES) + (travel * value / upper) as i32 + SLIDER / HALVES
}

fn with_shift(action: impl FnOnce()) {
    xdotool(&["keydown", "shift"]);
    action();
    xdotool(&["keyup", "shift"]);
}

fn count(log: &NameLog, entry: &str) -> usize {
    log.count(entry)
}

#[test]
fn a_real_slider_drag_keeps_the_grab_offset_emits_jump_and_marks_the_slider_active() {
    on_scenario_stack(|| {
        let (scale, adjustment) = scale_with(SCALE_UPPER);
        let log = NameLog::default();
        log_range(&scale.range(), &log);
        let scene = Scene::open(&OwnedWidget::new(scale.clone()));
        let widget = scale.widget();
        let middle = SCALE_HEIGHT / HALVES;
        let width = widget.allocation().width;
        assert_eq!(width, SCALE_WIDTH);
        // Hovering the slider prelights it and the widget.
        let grab_x = slider_center(SCALE_START, width, SCALE_UPPER) + 2;
        let start = scene.point_in(&widget, grab_x, middle);
        scene.move_to(start);
        assert!(scene.settle_until(|| {
            scale
                .input_state()
                .is_some_and(|state| state.mouse_location == RangeLocation::Slider)
        }));
        let state = scale.input_state().unwrap();
        assert!(state.slider_state.contains(WidgetStateFlags::PRELIGHT));
        assert!(!state.trough_state.contains(WidgetStateFlags::PRELIGHT));
        assert!(
            widget
                .get_state_flags()
                .contains(WidgetStateFlags::PRELIGHT)
        );
        // The press grabs the slider without moving it.
        scene.press_at(start, PRIMARY_BUTTON);
        assert!(scene.settle_until(|| {
            scale
                .input_state()
                .is_some_and(|state| state.grab_location == RangeLocation::Slider)
        }));
        let state = scale.input_state().unwrap();
        assert!(state.slider_state.contains(WidgetStateFlags::ACTIVE));
        assert!(widget.get_style_context().unwrap().has_class("dragging"));
        assert!(widget.has_focus(), "a press focuses the range");
        assert_eq!(adjustment.get_value(), SCALE_START);
        assert!(log.names().is_empty(), "{:?}", log.names());
        for step in 1..=DRAG_STEPS {
            scene.move_to((start.0 + SLIDER_SHIFT * step / DRAG_STEPS, start.1));
            scene.settle_for(STEP_PAUSE);
        }
        scene.release(PRIMARY_BUTTON);
        scene.settle_for(QUIET_PERIOD);
        let expected =
            SCALE_START + f64::from(SLIDER_SHIFT) * SCALE_UPPER / f64::from(width - SLIDER);
        assert!(
            (adjustment.get_value() - expected).abs() <= VALUE_TOLERANCE,
            "the slider keeps its grab offset: {} vs {expected}",
            adjustment.get_value()
        );
        let names = log.names();
        assert!(
            names
                .iter()
                .all(|name| name == "change:Jump" || name == "value")
        );
        assert_eq!(names.first().map(String::as_str), Some("change:Jump"));
        assert_eq!(names.last().map(String::as_str), Some("value"));
        let state = scale.input_state().unwrap();
        assert_eq!(state.grab_location, RangeLocation::None);
        assert!(!state.slider_state.contains(WidgetStateFlags::ACTIVE));
        assert!(!widget.get_style_context().unwrap().has_class("dragging"));
        // Leaving the widget clears the prelight.
        scene.move_to(scene.point_in(&widget, width + SCALE_HEIGHT, middle));
        assert!(scene.settle_until(|| {
            !widget
                .get_state_flags()
                .contains(WidgetStateFlags::PRELIGHT)
        }));
        assert_eq!(
            scale.input_state().unwrap().mouse_location,
            RangeLocation::None
        );
    });
}

#[test]
fn trough_presses_warp_by_default_and_page_with_shift_or_the_middle_button() {
    on_scenario_stack(|| {
        let (scale, adjustment) = scale_with(SCALE_UPPER);
        let log = NameLog::default();
        log_range(&scale.range(), &log);
        let scene = Scene::open(&OwnedWidget::new(scale.clone()));
        let widget = scale.widget();
        let middle = SCALE_HEIGHT / HALVES;
        let width = widget.allocation().width;
        // gtk-primary-button-warps-slider defaults to true: the slider centres on the press.
        let press_x = width * 3 / 4;
        scene.click_at(scene.point_in(&widget, press_x, middle), PRIMARY_BUTTON);
        scene.settle_for(QUIET_PERIOD);
        let warped = scale_value_at(f64::from(press_x - SLIDER / HALVES), width, SCALE_UPPER);
        assert!(
            (adjustment.get_value() - warped).abs() <= VALUE_TOLERANCE,
            "{} vs {warped}",
            adjustment.get_value()
        );
        assert_eq!(log.names()[0], "change:Jump");
        // Shift swaps the primary button to one page toward the pointer.
        log.clear();
        let before = adjustment.get_value();
        with_shift(|| scene.click_at(scene.point_in(&widget, SLIDER, middle), PRIMARY_BUTTON));
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(adjustment.get_value(), before - SCALE_PAGE);
        assert_eq!(log.names(), ["change:PageBackward", "value"]);
        // The middle button pages when the primary warps.
        log.clear();
        let before = adjustment.get_value();
        scene.click_at(
            scene.point_in(&widget, width - SLIDER, middle),
            MIDDLE_BUTTON,
        );
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(adjustment.get_value(), before + SCALE_PAGE);
        assert_eq!(log.names(), ["change:PageForward", "value"]);
    });
}

#[test]
fn holding_a_trough_page_repeats_after_the_initial_timeout_until_release() {
    on_scenario_stack(|| {
        let (scale, adjustment) = scale_with(REPEAT_UPPER);
        adjustment.set_value(0.0).unwrap();
        let log = NameLog::default();
        log_range(&scale.range(), &log);
        let scene = Scene::open(&OwnedWidget::new(scale.clone()));
        let widget = scale.widget();
        let point = scene.point_in(&widget, SCALE_WIDTH - SLIDER, SCALE_HEIGHT / HALVES);
        let pages = || count(&log, "change:PageForward");
        // A short hold pages once.
        with_shift(|| {
            scene.press_at(point, PRIMARY_BUTTON);
            scene.settle_for(SHORT_HOLD);
            scene.release(PRIMARY_BUTTON);
        });
        scene.settle_for(TIMEOUT_INITIAL);
        assert_eq!(pages(), 1, "{:?}", log.names());
        assert_eq!(adjustment.get_value(), SCALE_PAGE);
        // A long hold pages at once, then every repeat period after the initial delay.
        log.clear();
        let held = Instant::now();
        with_shift(|| {
            scene.press_at(point, PRIMARY_BUTTON);
            scene.settle_for(LONG_HOLD);
            scene.release(PRIMARY_BUTTON);
        });
        let elapsed = held.elapsed();
        scene.settle_for(TIMEOUT_INITIAL);
        let repeats =
            elapsed.saturating_sub(TIMEOUT_INITIAL).as_millis() / TIMEOUT_REPEAT.as_millis();
        let observed = pages();
        assert!(
            observed >= 2 && observed as u128 <= 1 + repeats,
            "{observed} pages in {elapsed:?}: {:?}",
            log.names()
        );
        assert_eq!(adjustment.get_value(), SCALE_PAGE * (1 + observed) as f64);
        assert_eq!(
            scale.input_state().unwrap().grab_location,
            RangeLocation::None
        );
    });
}

#[test]
fn the_secondary_button_on_the_trough_autoscrolls_toward_the_pointer_while_held() {
    on_scenario_stack(|| {
        let (scale, adjustment) = scale_with(REPEAT_UPPER);
        adjustment.set_value(0.0).unwrap();
        let scene = Scene::open(&OwnedWidget::new(scale.clone()));
        let widget = scale.widget();
        let point = scene.point_in(&widget, SCALE_WIDTH - SLIDER, SCALE_HEIGHT / HALVES);
        scene.press_at(point, SECONDARY_BUTTON);
        assert!(scene.settle_until(|| adjustment.get_value() > SCALE_STEP));
        assert_eq!(
            scale.input_state().unwrap().grab_location,
            RangeLocation::Trough
        );
        assert!(
            scale
                .input_state()
                .unwrap()
                .trough_state
                .contains(WidgetStateFlags::ACTIVE)
        );
        scene.release(SECONDARY_BUTTON);
        scene.settle_for(QUIET_PERIOD);
        let stopped = adjustment.get_value();
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(
            adjustment.get_value(),
            stopped,
            "release stops the autoscroll"
        );
        assert!(stopped < REPEAT_UPPER);
    });
}

#[test]
fn a_dragged_slider_snaps_to_a_nearby_mark_honours_round_digits_and_the_fill_level() {
    on_scenario_stack(|| {
        let (scale, adjustment) = scale_with(SCALE_UPPER);
        scale
            .add_mark(MARK_VALUE, ScalePosition::Bottom, None)
            .unwrap();
        adjustment.set_value(NEAR_MARK).unwrap();
        let scene = Scene::open(&OwnedWidget::new(scale.clone()));
        let widget = scale.widget();
        let middle = scale_trough_middle(&scale);
        let width = widget.allocation().width;
        let start = scene.point_in(
            &widget,
            slider_center(NEAR_MARK, width, SCALE_UPPER),
            middle,
        );
        // Within twelve value-pixels of a mark the current value is near: the drag snaps.
        scene.press_at(start, PRIMARY_BUTTON);
        scene.settle_for(QUIET_PERIOD);
        scene.move_to((start.0 + NEAR_MARK_SHIFT, start.1));
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(adjustment.get_value(), MARK_VALUE);
        // Dragged further, the slider leaves the mark.
        scene.move_to((start.0 + SLIDER_SHIFT, start.1));
        scene.settle_for(QUIET_PERIOD);
        scene.release(PRIMARY_BUTTON);
        scene.settle_for(QUIET_PERIOD);
        assert!(adjustment.get_value() > MARK_VALUE + SCALE_PAGE);
        // round-digits 0 rounds every pointer value.
        scale.clear_marks();
        scale.set_round_digits(0).unwrap();
        scene.settle_for(QUIET_PERIOD);
        let middle = scale_trough_middle(&scale);
        scene.click_at(
            scene.point_in(&widget, ROUND_PRESS_X, middle),
            PRIMARY_BUTTON,
        );
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(
            adjustment.get_value().fract(),
            0.0,
            "{}",
            adjustment.get_value()
        );
        // restrict-to-fill-level caps a warp at the fill level.
        let range = scale.range();
        range.set_show_fill_level(true);
        range.set_fill_level(FILL_LEVEL).unwrap();
        range.set_restrict_to_fill_level(true).unwrap();
        scene.settle_for(QUIET_PERIOD);
        let middle = scale_trough_middle(&scale);
        scene.click_at(
            scene.point_in(&widget, width * 3 / 4, middle),
            PRIMARY_BUTTON,
        );
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(adjustment.get_value(), FILL_LEVEL);
    });
}

/// The cross-axis middle of the scale's slider row (marks move the trough off centre).
fn scale_trough_middle(scale: &Scale) -> i32 {
    let rect = scale.range().get_range_rect().expect("allocated range");
    let origin = scale.widget().allocation();
    (rect.y() as i32 - origin.y) + rect.height() as i32 / HALVES
}

#[test]
fn shift_pressing_the_slider_fine_tunes_the_drag_by_a_quarter() {
    on_scenario_stack(|| {
        let (scale, adjustment) = scale_with(SCALE_UPPER);
        let scene = Scene::open(&OwnedWidget::new(scale.clone()));
        let widget = scale.widget();
        let width = widget.allocation().width;
        let start = scene.point_in(
            &widget,
            slider_center(SCALE_START, width, SCALE_UPPER),
            SCALE_HEIGHT / HALVES,
        );
        with_shift(|| {
            scene.press_at(start, PRIMARY_BUTTON);
            scene.settle_for(QUIET_PERIOD);
        });
        assert!(scale.input_state().unwrap().zoom);
        assert!(widget.get_style_context().unwrap().has_class("fine-tune"));
        for step in 1..=DRAG_STEPS {
            scene.move_to((start.0 + SLIDER_SHIFT * step / DRAG_STEPS, start.1));
            scene.settle_for(STEP_PAUSE);
        }
        scene.release(PRIMARY_BUTTON);
        scene.settle_for(QUIET_PERIOD);
        let expected = SCALE_START
            + SCALE_ZOOM * f64::from(SLIDER_SHIFT) * SCALE_UPPER / f64::from(width - SLIDER);
        assert!(
            (adjustment.get_value() - expected).abs() <= VALUE_TOLERANCE,
            "{} vs {expected}",
            adjustment.get_value()
        );
        assert!(
            !scale.input_state().unwrap().zoom,
            "release ends fine-tuning"
        );
        assert!(!widget.get_style_context().unwrap().has_class("fine-tune"));
    });
}

#[test]
fn the_wheel_moves_a_scale_by_its_page_increment_through_change_value_jump() {
    on_scenario_stack(|| {
        let (scale, adjustment) = scale_with(SCALE_UPPER);
        let log = NameLog::default();
        log_range(&scale.range(), &log);
        let scene = Scene::open(&OwnedWidget::new(scale.clone()));
        let point = scene.point_in(&scale.widget(), SLIDER, SCALE_HEIGHT / HALVES);
        scene.scroll_at(point, false);
        assert!(scene.settle_until(|| adjustment.get_value() == SCALE_START + SCALE_PAGE));
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(adjustment.get_value(), SCALE_START + SCALE_PAGE);
        assert_eq!(log.names(), ["change:Jump", "value"]);
        scene.scroll_at(point, true);
        assert!(scene.settle_until(|| adjustment.get_value() == SCALE_START));
        // Inversion negates only moves along the range: a vertical wheel step on an inverted
        // horizontal scale still adds.
        scale.set_inverted(true);
        scene.scroll_at(point, false);
        assert!(scene.settle_until(|| adjustment.get_value() == SCALE_START + SCALE_PAGE));
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(adjustment.get_value(), SCALE_START + SCALE_PAGE);
    });
}

/// A horizontal scrollbar (0..1000, page size 100) with steppers A and D.
fn scrollbar_scene() -> (Scrollbar, Adjustment, Scene) {
    let adjustment =
        Adjustment::new(0.0, 0.0, BAR_UPPER, BAR_STEP, BAR_PAGE, BAR_PAGE_SIZE).unwrap();
    let scrollbar = Scrollbar::horizontal(Some(adjustment.clone())).unwrap();
    scrollbar
        .widget()
        .set_size_request(SCROLLBAR_WIDTH, SCROLLBAR_HEIGHT)
        .unwrap();
    styled(&scrollbar.widget());
    let scene = Scene::open(&OwnedWidget::new(scrollbar.clone()));
    (scrollbar, adjustment, scene)
}

/// Holds a button at a point for a period, then releases it and lets the release settle.
fn hold(scene: &Scene, point: (i32, i32), button: u32, period: Duration) {
    scene.press_at(point, button);
    scene.settle_for(period);
    scene.release(button);
    scene.settle_for(QUIET_PERIOD);
}

/// Whether a value is a whole number of autoscroll increments (GTK AUTOSCROLL_FACTOR).
fn autoscroll_multiple(value: f64, increment: f64) -> bool {
    let units = value / (increment / AUTOSCROLL_FACTOR);
    (units - units.round()).abs() < 1e-6
}

#[test]
fn scrollbar_steppers_autoscroll_while_held_or_jump_to_an_end_and_the_wheel_uses_the_page_power() {
    on_scenario_stack(|| {
        let (scrollbar, adjustment, scene) = scrollbar_scene();
        let log = NameLog::default();
        log_range(&scrollbar.range(), &log);
        let widget = scrollbar.widget();
        let middle = SCROLLBAR_HEIGHT / HALVES;
        let width = widget.allocation().width;
        let forward = scene.point_in(&widget, width - STEPPER / HALVES, middle);
        let backward = scene.point_in(&widget, STEPPER / HALVES, middle);
        // GTK 3.24 steppers autoscroll: every frame a JUMP by a twentieth of a step.
        scene.press_at(forward, PRIMARY_BUTTON);
        assert!(scene.settle_until(|| adjustment.get_value() > 0.0));
        let state = scrollbar.input_state().unwrap();
        assert_eq!(state.grab_location, RangeLocation::Stepper(3));
        assert!(state.stepper_states[3].contains(WidgetStateFlags::ACTIVE));
        scene.settle_for(STEPPER_HOLD);
        scene.release(PRIMARY_BUTTON);
        scene.settle_for(QUIET_PERIOD);
        let held = adjustment.get_value();
        assert!(held > 0.0 && autoscroll_multiple(held, BAR_STEP), "{held}");
        assert!(
            log.names()
                .iter()
                .all(|name| name == "change:Jump" || name == "value")
        );
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(adjustment.get_value(), held, "release stops the autoscroll");
        log.clear();
        scene.click_at(forward, MIDDLE_BUTTON);
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(adjustment.get_value(), BAR_UPPER - BAR_PAGE_SIZE);
        assert_eq!(log.names(), ["change:End", "value"]);
        // The secondary button autoscrolls by a twentieth of a page.
        log.clear();
        hold(&scene, backward, SECONDARY_BUTTON, STEPPER_HOLD);
        let moved = BAR_UPPER - BAR_PAGE_SIZE - adjustment.get_value();
        assert!(
            moved > 0.0 && autoscroll_multiple(moved, BAR_PAGE),
            "{moved}"
        );
        assert!(
            log.names()
                .iter()
                .all(|name| name == "change:Jump" || name == "value")
        );
        scene.click_at(backward, MIDDLE_BUTTON);
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(adjustment.get_value(), 0.0);
        // One wheel step: min(page^(2/3), page/2) of the page size.
        log.clear();
        let unit = BAR_PAGE_SIZE.powf(WHEEL_EXPONENT).min(BAR_PAGE_SIZE / 2.0);
        scene.scroll_at(scene.point_in(&widget, width / HALVES, middle), false);
        assert!(scene.settle_until(|| adjustment.get_value() > 0.0));
        scene.settle_for(QUIET_PERIOD);
        assert!(
            (adjustment.get_value() - unit).abs() < 1e-9,
            "{}",
            adjustment.get_value()
        );
        assert_eq!(log.names(), ["change:Jump", "value"]);
    });
}

#[test]
fn a_stepper_at_its_end_draws_insensitive_but_a_press_still_requests_values_past_it() {
    on_scenario_stack(|| {
        let (scrollbar, adjustment, scene) = scrollbar_scene();
        let log = NameLog::default();
        log_range(&scrollbar.range(), &log);
        let widget = scrollbar.widget();
        let middle = SCROLLBAR_HEIGHT / HALVES;
        let width = widget.allocation().width;
        let backward = scene.point_in(&widget, STEPPER / HALVES, middle);
        let forward = scene.point_in(&widget, width - STEPPER / HALVES, middle);
        // At the lower end stepper A is insensitive and never prelit; D prelights.
        scene.move_to(backward);
        assert!(scene.settle_until(|| {
            scrollbar
                .input_state()
                .is_some_and(|state| state.mouse_location == RangeLocation::Stepper(0))
        }));
        let state = scrollbar.input_state().unwrap();
        assert!(state.stepper_states[0].contains(WidgetStateFlags::INSENSITIVE));
        assert!(!state.stepper_states[0].contains(WidgetStateFlags::PRELIGHT));
        assert!(!state.stepper_states[3].contains(WidgetStateFlags::INSENSITIVE));
        // GTK does not skip the press: the grab is taken and autoscroll keeps requesting
        // values below the lower end, which the adjustment clamps away.
        scene.press_at(backward, PRIMARY_BUTTON);
        assert!(scene.settle_until(|| log.count("change:Jump") >= 2));
        let state = scrollbar.input_state().unwrap();
        assert_eq!(state.grab_location, RangeLocation::Stepper(0));
        assert!(!state.stepper_states[0].contains(WidgetStateFlags::ACTIVE));
        scene.release(PRIMARY_BUTTON);
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(adjustment.get_value(), 0.0);
        assert_eq!(log.count("value"), 0, "{:?}", log.names());
        // Leaving the end makes stepper A sensitive; reaching the upper end disables D.
        adjustment.set_value(BAR_STEP).unwrap();
        let state = scrollbar.input_state().unwrap();
        assert!(!state.stepper_states[0].contains(WidgetStateFlags::INSENSITIVE));
        assert!(state.stepper_states[0].contains(WidgetStateFlags::PRELIGHT));
        adjustment.set_value(BAR_UPPER).unwrap();
        scene.move_to(forward);
        assert!(scene.settle_until(|| {
            scrollbar
                .input_state()
                .is_some_and(|state| state.mouse_location == RangeLocation::Stepper(3))
        }));
        let state = scrollbar.input_state().unwrap();
        assert!(state.stepper_states[3].contains(WidgetStateFlags::INSENSITIVE));
        assert!(!state.stepper_states[3].contains(WidgetStateFlags::PRELIGHT));
        // lower-stepper-sensitivity On keeps stepper A sensitive at the end.
        adjustment.set_value(0.0).unwrap();
        scrollbar.set_sensitivity(RangeSensitivity::On, RangeSensitivity::Auto);
        let state = scrollbar.input_state().unwrap();
        assert!(!state.stepper_states[0].contains(WidgetStateFlags::INSENSITIVE));
        scrollbar.set_sensitivity(RangeSensitivity::Off, RangeSensitivity::Auto);
        adjustment.set_value(BAR_STEP).unwrap();
        let state = scrollbar.input_state().unwrap();
        assert!(state.stepper_states[0].contains(WidgetStateFlags::INSENSITIVE));
    });
}

/// Instants of every change-value emission of a range.
fn change_times(range: &RangeModel) -> Rc<RefCell<Vec<Instant>>> {
    let times = Rc::new(RefCell::new(Vec::new()));
    let sink = times.clone();
    range.connect_change_value(move |_: &RangeValueRequest| {
        sink.borrow_mut().push(Instant::now());
        false
    });
    times
}

#[test]
fn a_held_trough_page_repeats_750_ms_after_the_first_then_every_250_ms_past_the_pointer() {
    on_scenario_stack(|| {
        let (scrollbar, adjustment, scene) = scrollbar_scene();
        let times = change_times(&scrollbar.range());
        let widget = scrollbar.widget();
        let middle = SCROLLBAR_HEIGHT / HALVES;
        // Just right of the slider: the slider reaches the pointer after one or two pages.
        let point = scene.point_in(&widget, STEPPER + PAGE_PRESS_OFFSET, middle);
        with_shift(|| hold(&scene, point, PRIMARY_BUTTON, PAGE_HOLD));
        let times = times.borrow().clone();
        assert!(times.len() >= PAGE_REPEATS, "{} pages", times.len());
        let gaps: Vec<Duration> = times.windows(2).map(|pair| pair[1] - pair[0]).collect();
        let initial = TIMEOUT_INITIAL + TIMEOUT_REPEAT;
        assert!(
            gaps[0] >= initial - TIMER_SLACK && gaps[0] <= initial + TIMER_LATENESS,
            "initial_timeout only installs the repeat: {gaps:?}"
        );
        for gap in &gaps[1..] {
            assert!(
                *gap >= TIMEOUT_REPEAT - TIMER_SLACK && *gap <= TIMEOUT_REPEAT + TIMER_LATENESS,
                "{gaps:?}"
            );
        }
        // GTK keeps paging after the slider passed the pointer.
        assert_eq!(adjustment.get_value(), BAR_PAGE * times.len() as f64);
        let pointer_value =
            f64::from(PAGE_PRESS_OFFSET) * (BAR_UPPER - BAR_PAGE_SIZE) / f64::from(SCROLLBAR_WIDTH);
        assert!(adjustment.get_value() > pointer_value + BAR_PAGE_SIZE);
        assert_eq!(
            scrollbar.input_state().unwrap().grab_location,
            RangeLocation::None
        );
    });
}

/// Presses the scale's slider at its centre and drags it right by shift pixels in steps;
/// the button stays down. Returns the pointer position.
fn grab_and_drag(scene: &Scene, scale: &Scale, shift: i32) -> (i32, i32) {
    let widget = scale.widget();
    let width = widget.allocation().width;
    let start = scene.point_in(
        &widget,
        slider_center(SCALE_START, width, SCALE_UPPER),
        SCALE_HEIGHT / HALVES,
    );
    scene.press_at(start, PRIMARY_BUTTON);
    scene.settle_for(QUIET_PERIOD);
    move_by(scene, start, shift)
}

fn move_by(scene: &Scene, from: (i32, i32), shift: i32) -> (i32, i32) {
    for step in 1..=DRAG_STEPS {
        scene.move_to((from.0 + shift * step / DRAG_STEPS, from.1));
        scene.settle_for(STEP_PAUSE);
    }
    (from.0 + shift, from.1)
}

/// Scale value per pointer pixel of the fixture scale.
fn per_pixel(scale: &Scale) -> f64 {
    SCALE_UPPER / f64::from(scale.widget().allocation().width - SLIDER)
}

#[test]
fn escape_during_a_slider_drag_ends_the_grab_and_keeps_the_dragged_value() {
    on_scenario_stack(|| {
        let (scrollbar, adjustment, scene) = scrollbar_scene();
        scene.focus_native();
        let widget = scrollbar.widget();
        let middle = SCROLLBAR_HEIGHT / HALVES;
        let width = widget.allocation().width;
        let thumb = (width - STEPPER * 2) * BAR_PAGE_SIZE as i32 / BAR_UPPER as i32;
        let start = scene.point_in(&widget, STEPPER + thumb / HALVES, middle);
        scene.press_at(start, PRIMARY_BUTTON);
        scene.settle_for(QUIET_PERIOD);
        assert!(
            widget.has_grab().unwrap(),
            "range_grab_add takes a GTK grab"
        );
        assert!(!widget.has_focus(), "a scrollbar cannot take the focus");
        let at = move_by(&scene, start, BAR_SHIFT);
        let dragged = adjustment.get_value();
        assert!(dragged > 0.0);
        // The grab routes the key to the unfocused scrollbar first.
        // Plain XTEST keys: --clearmodifiers would also lift the held button.
        xdotool(&["key", "Escape"]);
        assert!(scene.settle_until(|| {
            scrollbar
                .input_state()
                .is_some_and(|state| state.grab_location == RangeLocation::None)
        }));
        assert_eq!(
            adjustment.get_value(),
            dragged,
            "GTK does not restore the value"
        );
        assert!(!widget.has_grab().unwrap());
        move_by(&scene, at, BAR_SHIFT);
        assert_eq!(
            adjustment.get_value(),
            dragged,
            "the ended drag ignores motion"
        );
        scene.release(PRIMARY_BUTTON);
        scene.settle_for(QUIET_PERIOD);
        assert_eq!(adjustment.get_value(), dragged);
    });
}

#[test]
fn shift_during_a_slider_drag_toggles_fine_tune_from_the_slider_position() {
    on_scenario_stack(|| {
        let (scale, adjustment) = scale_with(SCALE_UPPER);
        let scene = Scene::open(&OwnedWidget::new(scale.clone()));
        scene.focus_native();
        let unit = per_pixel(&scale);
        let at = grab_and_drag(&scene, &scale, SLIDER_SHIFT);
        let before = adjustment.get_value();
        assert!((before - (SCALE_START + f64::from(SLIDER_SHIFT) * unit)).abs() <= VALUE_TOLERANCE);
        xdotool(&["keydown", "shift"]);
        assert!(scene.settle_until(|| scale.input_state().unwrap().zoom));
        assert_eq!(adjustment.get_value(), before, "toggling moves nothing");
        let at = move_by(&scene, at, SLIDER_SHIFT);
        let zoomed = adjustment.get_value();
        let expected = before + SCALE_ZOOM * f64::from(SLIDER_SHIFT) * unit;
        assert!(
            (zoomed - expected).abs() <= VALUE_TOLERANCE,
            "{zoomed} vs {expected}"
        );
        // Releasing Shift changes nothing; a second press turns fine-tuning off.
        xdotool(&["keyup", "shift"]);
        scene.settle_for(QUIET_PERIOD);
        assert!(scale.input_state().unwrap().zoom);
        xdotool(&["key", "shift"]);
        assert!(scene.settle_until(|| !scale.input_state().unwrap().zoom));
        assert_eq!(adjustment.get_value(), zoomed);
        // Unzoomed, the slider returns under the pointer at its original grab offset.
        move_by(&scene, at, NEAR_MARK_SHIFT);
        let expected = SCALE_START + f64::from(SLIDER_SHIFT * 2 + NEAR_MARK_SHIFT) * unit;
        assert!(
            (adjustment.get_value() - expected).abs() <= VALUE_TOLERANCE,
            "{} vs {expected}",
            adjustment.get_value()
        );
        scene.release(PRIMARY_BUTTON);
        scene.settle_for(QUIET_PERIOD);
    });
}

#[test]
fn a_gtk_grab_shadowing_a_dragged_range_stops_its_scrolling() {
    on_scenario_stack(|| {
        let (scale, adjustment) = scale_with(SCALE_UPPER);
        let other = named_event_box("other", SCALE_HEIGHT, SCALE_HEIGHT);
        let row = WidgetBox::new(BoxOrientation::Horizontal, 0);
        row.pack_start(OwnedWidget::new(scale.clone()), false, false, 0)
            .unwrap();
        row.pack_start(OwnedWidget::new(other.clone()), false, false, 0)
            .unwrap();
        let scene = Scene::open(&OwnedWidget::new(row));
        let at = grab_and_drag(&scene, &scale, SLIDER_SHIFT);
        assert_eq!(
            scale.input_state().unwrap().grab_location,
            RangeLocation::Slider
        );
        assert!(other.widget().grab_add().unwrap());
        assert_eq!(
            scale.input_state().unwrap().grab_location,
            RangeLocation::None,
            "grab-notify (shadowed) calls stop_scrolling"
        );
        let stopped = adjustment.get_value();
        move_by(&scene, at, SLIDER_SHIFT);
        assert_eq!(adjustment.get_value(), stopped);
        assert!(other.widget().grab_remove().unwrap());
        scene.release(PRIMARY_BUTTON);
        scene.settle_for(QUIET_PERIOD);
    });
}

#[test]
fn a_real_scrollbar_thumb_drag_keeps_its_grab_offset() {
    on_scenario_stack(|| {
        let (scrollbar, adjustment, scene) = scrollbar_scene();
        let widget = scrollbar.widget();
        let middle = SCROLLBAR_HEIGHT / HALVES;
        let width = widget.allocation().width;
        let trough = width - STEPPER * 2;
        let thumb = (f64::from(trough) * BAR_PAGE_SIZE / BAR_UPPER) as i32;
        let start = scene.point_in(&widget, STEPPER + thumb / HALVES, middle);
        scene.move_to(start);
        assert!(scene.settle_until(|| {
            scrollbar
                .input_state()
                .is_some_and(|state| state.mouse_location == RangeLocation::Slider)
        }));
        drag(&scene, start, BAR_SHIFT, 0);
        let expected =
            f64::from(BAR_SHIFT) * (BAR_UPPER - BAR_PAGE_SIZE) / f64::from(trough - thumb);
        assert!(
            (adjustment.get_value() - expected).abs() <= BAR_STEP,
            "{} vs {expected}",
            adjustment.get_value()
        );
        assert_eq!(
            scrollbar.input_state().unwrap().grab_location,
            RangeLocation::None
        );
    });
}

#[test]
fn a_multi_step_paned_handle_drag_lands_exactly_under_the_pointer() {
    on_scenario_stack(|| {
        let paned = handle_pane();
        let scene = Scene::open(&OwnedWidget::new(paned.clone()));
        let middle = PANE_HEIGHT / HALVES;
        for shift in [-PANED_SHIFT, PANED_SHIFT] {
            let before = paned.position();
            let start = scene.point_in(
                &paned.widget(),
                before + PANED_HANDLE_WIDTH / HALVES,
                middle,
            );
            // Motion queued before the native handle window moves is placed by root coordinates:
            // the steps follow each other without waiting for the divider.
            scene.press_at(start, PRIMARY_BUTTON);
            scene.settle_for(QUIET_PERIOD);
            for step in 1..=DRAG_STEPS {
                scene.move_to((start.0 + shift * step / DRAG_STEPS, start.1));
            }
            scene.settle_for(QUIET_PERIOD);
            scene.release(PRIMARY_BUTTON);
            scene.settle_for(QUIET_PERIOD);
            assert!(
                (paned.position() - (before + shift)).abs() <= PANED_TOLERANCE,
                "{} after dragging {shift} from {before}",
                paned.position()
            );
        }
    });
}

#[test]
fn a_scrolled_window_wheel_step_is_the_page_power_capped_at_half_a_page() {
    on_scenario_stack(|| {
        let scrolled = ScrolledWindow::new().unwrap();
        let tall = named_event_box("tall", NARROW_CHILD, TALL_CHILD);
        scrolled.add_with_viewport(OwnedWidget::new(tall)).unwrap();
        scrolled
            .set_policies(ScrolledWindowPolicies {
                horizontal: ScrolledWindowPolicy::Never,
                vertical: ScrolledWindowPolicy::External,
            })
            .unwrap();
        scrolled
            .widget()
            .set_size_request(VIEW_WIDTH, SMALL_PAGE)
            .unwrap();
        let scene = Scene::open(&OwnedWidget::new(scrolled.clone()));
        let vertical = scrolled.vadjustment();
        assert!(scene.settle_until(|| vertical.get_upper() > vertical.get_page_size()));
        let page = vertical.get_page_size();
        let unit = page.powf(WHEEL_EXPONENT).min(page / 2.0);
        assert!(
            page / 3.0 < unit && unit < page / 2.0,
            "page {page} separates the divisors"
        );
        scene.scroll_at(scene.center_of(&scrolled.widget()), false);
        assert!(
            scene.settle_until(|| (vertical.get_value() - unit).abs() < 1e-9),
            "one wheel step is {unit}: {}",
            vertical.get_value()
        );
    });
}

/// The toplevel's server image after exposing and painting it now.
fn toplevel_image(scene: &Scene) -> CpuSurface {
    let window = scene.toplevel().get_window().unwrap();
    wait(scene, window.invalidate_rect(None, true)).unwrap();
    wait(scene, window.process_updates(true)).unwrap();
    let allocation = scene.toplevel().allocation();
    let whole = X11WindowGeometry {
        x: 0,
        y: 0,
        width: allocation.width as u16,
        height: allocation.height as u16,
    };
    wait(scene, window.read_image(whole)).unwrap()
}

fn rgb_at(image: &CpuSurface, point: (i32, i32)) -> [u8; 3] {
    let pixel: RgbaPixel = image.pixel(point.0 as u32, point.1 as u32).unwrap();
    [pixel.red, pixel.green, pixel.blue]
}

#[test]
fn a_scrollbar_draws_its_trough_slider_and_steppers_in_their_gadget_states() {
    on_scenario_stack(|| {
        let adjustment =
            Adjustment::new(0.0, 0.0, BAR_UPPER, BAR_STEP, BAR_PAGE, BAR_PAGE_SIZE).unwrap();
        let scrollbar = Scrollbar::horizontal(Some(adjustment)).unwrap();
        let widget = scrollbar.widget();
        widget
            .set_size_request(SCROLLBAR_WIDTH, SCROLLBAR_HEIGHT)
            .unwrap();
        let sheet =
            CssStylesheet::parse(BAR_PAINT_CSS, STYLE_PROVIDER_PRIORITY_APPLICATION).unwrap();
        widget
            .get_style_context()
            .unwrap()
            .add_provider(Arc::new(sheet));
        // A windowed Fixed between the toplevel and the scrollbar paints its children on expose.
        let canvas = Fixed::new();
        canvas.widget().set_has_window(true).unwrap();
        canvas
            .put(&OwnedWidget::new(scrollbar.clone()), 0, 0)
            .unwrap();
        let scene = Scene::open(&OwnedWidget::new(canvas));
        let middle = SCROLLBAR_HEIGHT / HALVES;
        let width = widget.allocation().width;
        let thumb = (width - STEPPER * 2) * BAR_PAGE_SIZE as i32 / BAR_UPPER as i32;
        let slider = scene.point_in(&widget, STEPPER + thumb / HALVES, middle);
        let trough = scene.point_in(&widget, width / HALVES, middle);
        let backward = scene.point_in(&widget, STEPPER_CORNER, STEPPER_CORNER);
        let forward = scene.point_in(&widget, width - STEPPER_CORNER - 1, STEPPER_CORNER);
        assert!(
            scene.settle_until(|| rgb_at(&toplevel_image(&scene), trough) == RED),
            "the frame clock paints the scrollbar"
        );
        let image = toplevel_image(&scene);
        assert_eq!(rgb_at(&image, slider), GREEN);
        assert_eq!(
            rgb_at(&image, backward),
            GRAY,
            "stepper A is :disabled at the lower end"
        );
        assert_eq!(rgb_at(&image, forward), YELLOW);
        // The builtin arrow inks the forward stepper's content box in the stepper colour.
        let inked = (0..STEPPER).any(|x| {
            (0..SCROLLBAR_HEIGHT).any(|y| {
                rgb_at(&image, scene.point_in(&widget, width - STEPPER + x, y)) == [0, 0, 0]
            })
        });
        assert!(inked, "the forward stepper draws its arrow");
        // Hovering the slider redraws it in its :hover colour.
        scene.move_to(slider);
        assert!(scene.settle_until(|| {
            scrollbar
                .input_state()
                .is_some_and(|state| state.slider_state.contains(WidgetStateFlags::PRELIGHT))
        }));
        assert!(scene.settle_until(|| rgb_at(&toplevel_image(&scene), slider) == BLUE));
        let image = toplevel_image(&scene);
        assert_eq!(rgb_at(&image, trough), RED);
    });
}

//! Module: hex_toolkit.tests.verify_hex.h07.input
//! Purpose: Drive the input contracts with real XTEST pointer and wheel events under Xvfb:
//! Switch clicks, ScrolledWindow wheel scrolling, native wheel events normalized by a
//! ScrollEventController into a Viewport binding, and native presses routed into a Scale's
//! input adapter.
//! Created: 2026-11-18
//! Architecture: The support Scene shows one toplevel on the xvfb-run display and sends XTEST
//! input through xdotool; widgets receive it only by iterating the runtime context. Explicit
//! adapters (scroll controller, scale input) are fed from the native events the toolkit
//! delivers to an EventBox, so the whole path from the X server to the numeric value is real.

use crate::hex_h07_support::{
    PRIMARY_BUTTON, QUIET_PERIOD, Scene, WHEEL_DOWN_BUTTON, WHEEL_UP_BUTTON, leaf,
    on_scenario_stack, owned, pixels,
};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::event_box::EventBox;
use hex_toolkit::gdk_event::{GdkEventMask, GdkEventType, GdkScrollDirection};
use hex_toolkit::scale::{Scale, ScaleLayoutInput, ScaleLayoutMetrics, ScaleSize};
use hex_toolkit::scale_input::{ScaleInputAdapter, ScaleTroughAction};
use hex_toolkit::scroll_event::{
    ScrollDirection, ScrollEvent, ScrollEventController, ScrollEventFlags, ScrollInput,
};
use hex_toolkit::scrolled_window::{ScrolledWindow, ScrolledWindowPolicies, ScrolledWindowPolicy};
use hex_toolkit::switch::Switch;
use hex_toolkit::viewport::{Viewport, ViewportScrollEventUnits, ViewportScrollUnit};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::widget_paint::WidgetPaintPadding;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const NANOSECONDS_PER_MILLISECOND: u64 = 1_000_000;
/// Default size of the wheel scene's toplevel.
const WHEEL_SCENE_SIZE: (i32, i32) = (120, 100);

#[test]
fn real_pointer_clicks_toggle_a_switch_only_while_it_is_eligible() {
    on_scenario_stack(real_pointer_clicks_toggle_a_switch_only_while_it_is_eligible_scenario);
}

fn real_pointer_clicks_toggle_a_switch_only_while_it_is_eligible_scenario() {
    let switch = Switch::new();
    switch.set_animations_enabled(false);
    let scene = Scene::open(&OwnedWidget::new(switch.clone()), 120, 60);
    let widget = switch.widget();
    let center = |scene: &Scene| {
        let allocation = widget.allocation();
        scene.point_in(&widget, allocation.width / 2, allocation.height / 2)
    };
    scene.click_at(center(&scene), PRIMARY_BUTTON);
    assert!(
        scene.settle_until(|| switch.is_active()),
        "a click turns the switch on"
    );
    assert!(
        switch.state(),
        "the default state-set synchronizes the backend"
    );
    scene.click_at(center(&scene), PRIMARY_BUTTON);
    assert!(
        scene.settle_until(|| !switch.is_active()),
        "a second click turns it off"
    );
    switch.set_animations_enabled(true);
    scene.click_at(center(&scene), PRIMARY_BUTTON);
    assert!(
        scene.settle_until(|| switch.snapshot().animating),
        "with animations a click starts the caller-clock transition: {:?}",
        switch.snapshot()
    );
    assert!(
        scene.settle_until(|| switch.is_active() && !switch.snapshot().animating),
        "the realized frame clock completes the 100 ms transition"
    );
    switch.set_animations_enabled(false);
    widget.set_sensitive(false).unwrap();
    scene.click_at(center(&scene), PRIMARY_BUTTON);
    scene.settle_for(QUIET_PERIOD);
    assert!(switch.is_active(), "an insensitive switch ignores clicks");
}

#[test]
fn real_wheel_events_scroll_a_scrolled_window_only_on_admitted_axes() {
    on_scenario_stack(real_wheel_events_scroll_a_scrolled_window_only_on_admitted_axes_scenario);
}

fn real_wheel_events_scroll_a_scrolled_window_only_on_admitted_axes_scenario() {
    let scrolled = ScrolledWindow::new().unwrap();
    scrolled
        .add_with_viewport(owned(&leaf("tall", 100, 1000)))
        .unwrap();
    let scene = Scene::open(&OwnedWidget::new(scrolled.clone()), 200, 150);
    let widget = scrolled.widget();
    let center = scene.point_in(&widget, 50, 50);
    scene.move_to(center);
    scene.settle_for(QUIET_PERIOD);
    let vertical = scrolled.vadjustment();
    scene.click_at(center, WHEEL_DOWN_BUTTON);
    assert!(
        scene.settle_until(|| vertical.get_value() > 0.0),
        "a wheel step moves the vertical axis"
    );
    let after_down = vertical.get_value();
    scene.click_at(center, WHEEL_UP_BUTTON);
    assert!(scene.settle_until(|| vertical.get_value() < after_down));
    scrolled
        .set_policies(ScrolledWindowPolicies {
            horizontal: ScrolledWindowPolicy::Automatic,
            vertical: ScrolledWindowPolicy::Never,
        })
        .unwrap();
    assert!(scene.settle_until(|| {
        scrolled
            .allocation()
            .ok()
            .flatten()
            .is_some_and(|allocation| !allocation.visibility.vertical)
    }));
    let before = vertical.get_value();
    scene.click_at(center, WHEEL_DOWN_BUTTON);
    scene.settle_for(QUIET_PERIOD);
    assert_eq!(vertical.get_value(), before, "a Never axis does not scroll");
}

#[test]
fn native_wheel_events_normalized_by_a_controller_drive_a_viewport_binding() {
    on_scenario_stack(
        native_wheel_events_normalized_by_a_controller_drive_a_viewport_binding_scenario,
    );
}

fn native_wheel_events_normalized_by_a_controller_drive_a_viewport_binding_scenario() {
    let event_box = EventBox::new();
    event_box.widget().set_events(GdkEventMask::SCROLL).unwrap();
    let viewport = Viewport::new(None, None);
    viewport
        .set_child(Some(owned(&leaf("content", 400, 400))))
        .unwrap();
    event_box.add(&OwnedWidget::new(viewport.clone())).unwrap();
    let controller =
        ScrollEventController::new(&viewport.widget(), ScrollEventFlags::BOTH_AXES).unwrap();
    let units = ViewportScrollEventUnits {
        smooth: ViewportScrollUnit::Logical,
        discrete: ViewportScrollUnit::Steps,
    };
    let _binding = viewport.bind_scroll_events(&controller, units).unwrap();
    let delivered = Rc::new(RefCell::new(Vec::new()));
    let sink = delivered.clone();
    let feeder = controller.clone();
    event_box
        .widget()
        .connect_event(move |event| {
            if event.event.get_event_type() != GdkEventType::Scroll {
                return false;
            }
            let direction = match event.event.get_scroll_direction() {
                Some(GdkScrollDirection::Up) => ScrollDirection::Up,
                Some(GdkScrollDirection::Down) => ScrollDirection::Down,
                Some(GdkScrollDirection::Left) => ScrollDirection::Left,
                Some(GdkScrollDirection::Right) => ScrollDirection::Right,
                _ => return false,
            };
            let timestamp_ns = u64::from(event.event.get_time()) * NANOSECONDS_PER_MILLISECOND;
            let handled = feeder.handle(ScrollEvent {
                input: ScrollInput::Discrete(direction),
                timestamp_ns,
            });
            sink.borrow_mut().push(format!("{direction:?} {handled:?}"));
            true
        })
        .unwrap();
    let scene = Scene::open(
        &OwnedWidget::new(event_box.clone()),
        WHEEL_SCENE_SIZE.0,
        WHEEL_SCENE_SIZE.1,
    );
    // The adjustment's step follows the viewport size, so wait for the default-size allocation.
    assert!(
        scene.settle_until(|| viewport.widget().allocation().height == WHEEL_SCENE_SIZE.1),
        "the viewport takes the toplevel's default size"
    );
    let point = scene.point_in(&event_box.widget(), 30, 30);
    scene.move_to(point);
    scene.settle_for(QUIET_PERIOD);
    let vertical = viewport.vadjustment();
    let step = vertical.get_step_increment();
    assert!(step > 0.0, "the allocated viewport configured its axis");
    scene.click_at(point, WHEEL_DOWN_BUTTON);
    assert!(
        scene.settle_until(|| vertical.get_value() == step),
        "one real wheel step moves one step increment: {:?}",
        delivered.borrow()
    );
    scene.click_at(point, WHEEL_UP_BUTTON);
    scene.click_at(point, WHEEL_UP_BUTTON);
    assert!(scene.settle_until(|| delivered.borrow().len() == 3));
    assert_eq!(
        vertical.get_value(),
        0.0,
        "the extra step clamps at the start"
    );
    assert_eq!(
        *delivered.borrow(),
        ["Down Ok(true)", "Up Ok(true)", "Up Ok(true)"]
    );
}

fn scale_metrics() -> ScaleLayoutMetrics {
    ScaleLayoutMetrics {
        slider: ScaleSize {
            width: 10,
            height: 10,
        },
        value: ScaleSize {
            width: 0,
            height: 0,
        },
        highlight_minimum_length: 0,
        mark_separation: 0,
        marks: Vec::new(),
        marks_insets: [WidgetPaintPadding::default(); 2],
    }
}

#[test]
fn native_presses_routed_into_a_scale_adapter_warp_and_page_the_value() {
    on_scenario_stack(native_presses_routed_into_a_scale_adapter_warp_and_page_the_value_scenario);
}

fn native_presses_routed_into_a_scale_adapter_warp_and_page_the_value_scenario() {
    let adjustment = Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 0.0).unwrap();
    let scale = Scale::horizontal(Some(adjustment.clone())).unwrap();
    scale.set_draw_value(false).unwrap();
    let event_box = EventBox::new();
    event_box.add(&OwnedWidget::new(scale.clone())).unwrap();
    let adapter = ScaleInputAdapter::new(&scale);
    let action = Rc::new(Cell::new(ScaleTroughAction::Warp));
    let outcomes = Rc::new(RefCell::new(Vec::new()));
    let (sink, input, chosen) = (outcomes.clone(), adapter.clone(), action.clone());
    event_box
        .widget()
        .connect_event(move |event| {
            match event.event.get_event_type() {
                GdkEventType::ButtonPress => {
                    let Some(point) = event.event.get_coords() else {
                        return false;
                    };
                    let outcome = input.primary_press(point.x as i64, point.y as i64, chosen.get());
                    sink.borrow_mut().push(format!("press {outcome:?}"));
                }
                GdkEventType::ButtonRelease => {
                    sink.borrow_mut()
                        .push(format!("release {:?}", input.primary_release()));
                }
                _ => return false,
            }
            true
        })
        .unwrap();
    let scene = Scene::open(&OwnedWidget::new(event_box.clone()), 210, 40);
    let bounds = scale.widget().allocation();
    let local = pixels(0, 0, bounds.width as u32, bounds.height as u32);
    let geometry = adapter
        .install_frame(
            ScaleLayoutInput {
                widget_bounds: local,
                range_margin: local,
                contents_margin: local,
                trough_content: local,
            },
            scale_metrics(),
        )
        .unwrap();
    assert!(geometry.slider.is_some());
    let target_x = bounds.width * 3 / 4;
    let point = scene.point_in(&event_box.widget(), target_x, bounds.height / 2);
    scene.click_at(point, PRIMARY_BUTTON);
    assert!(
        scene.settle_until(|| outcomes.borrow().len() == 2),
        "{:?}",
        outcomes.borrow()
    );
    let expected = f64::from(target_x - 5) / f64::from(bounds.width - 10) * 100.0;
    assert!(
        (adjustment.get_value() - expected).abs() <= 1.0,
        "the warp centers the slider on the press: {} vs {expected}",
        adjustment.get_value()
    );
    assert!(
        outcomes.borrow()[0].contains("PointerWarp"),
        "{:?}",
        outcomes.borrow()
    );
    assert!(
        outcomes.borrow()[1].contains("Released"),
        "{:?}",
        outcomes.borrow()
    );
    assert!(!adapter.is_capturing());
    let warped = adjustment.get_value();
    action.set(ScaleTroughAction::Page);
    let left = scene.point_in(&event_box.widget(), 3, bounds.height / 2);
    scene.click_at(left, PRIMARY_BUTTON);
    assert!(
        scene.settle_until(|| outcomes.borrow().len() == 4),
        "{:?}",
        outcomes.borrow()
    );
    assert_eq!(
        adjustment.get_value(),
        warped - 10.0,
        "a page press moves one page toward the press"
    );
    drop(scene);
}

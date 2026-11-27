//! Module: hex_toolkit.tests.verify_smoke.s05.scrolling
//! Purpose: Smoke Scrollbar, HScrollbar, VScrollbar and ScrolledWindow, including the CSS size
//! request of scrollbars that lets a ScrolledWindow with visible scrollbars map.
//! Created: 2026-11-16
//! Architecture: Widgets run the shared offscreen host lifecycle; one widget-scoped stylesheet
//! gives the scrollbar gadget tree known CSS sizes; property changes are counted through the
//! ScrolledWindow property-changed signal and widget notify.

use crate::fixture::{NameLog, OffscreenHost, on_scenario_stack};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::css::CssStylesheet;
use hex_toolkit::frame::FrameShadowType;
use hex_toolkit::scrollbar::{Scrollbar, ScrollbarSteppers};
use hex_toolkit::scrolled_window::{
    ScrolledWindow, ScrolledWindowError, ScrolledWindowPlacement, ScrolledWindowPolicies,
    ScrolledWindowPolicy, ScrolledWindowProperty, ScrolledWindowValue,
};
use hex_toolkit::style_context::STYLE_PROVIDER_PRIORITY_APPLICATION;
use hex_toolkit::widget::Label;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

/// Slider 7x9, steppers 5x5, trough padding 1, border 2: vertical 2+max(9,5)+2 by 2+(5+11+5)+2,
/// horizontal 2+(5+9+5)+2 by 2+max(11,5)+2, so 13x25 and 23x15.
const SCROLLBAR_CSS: &str = "scrollbar slider { min-width: 7px; min-height: 9px; } \
    scrollbar button { min-width: 5px; min-height: 5px; } \
    scrollbar trough { padding: 1px; } \
    scrollbar { border: 2px solid black; }";
const STYLED_THICKNESS: i32 = 13;
const STYLED_LENGTH: i32 = 25;
const STYLED_LENGTH_WITHOUT_STEPPERS: i32 = 15;
const STYLED_HORIZONTAL_LENGTH: i32 = 23;
const STYLED_HORIZONTAL_THICKNESS: i32 = 15;
/// GtkBuiltinIcon's size for an unstyled stepper button.
const UNSTYLED_STEPPER: i32 = 16;
const ADJUSTMENT_UPPER: f64 = 100.0;
const ADJUSTMENT_PAGE: f64 = 10.0;
const SCROLL_VALUE: f64 = 30.0;
const CONTENT_SIZE: i32 = 40;
const MAX_CONTENT: i32 = 200;

fn axis() -> Adjustment {
    Adjustment::new(
        0.0,
        0.0,
        ADJUSTMENT_UPPER,
        1.0,
        ADJUSTMENT_PAGE,
        ADJUSTMENT_PAGE,
    )
    .unwrap()
}

fn style(bar: &Scrollbar) {
    let sheet = CssStylesheet::parse(SCROLLBAR_CSS, STYLE_PROVIDER_PRIORITY_APPLICATION).unwrap();
    bar.widget()
        .get_style_context()
        .unwrap()
        .add_provider(Arc::new(sheet));
}

fn request(bar: &Scrollbar) -> (i32, i32) {
    let widget = bar.widget();
    let width = widget.get_preferred_width().unwrap();
    let height = widget.get_preferred_height().unwrap();
    assert_eq!(width.minimum, width.natural);
    assert_eq!(height.minimum, height.natural);
    (width.minimum, height.minimum)
}

#[test]
fn scrollbar_constructors_css_request_and_lifecycle() {
    on_scenario_stack(|| {
        let plain = Scrollbar::new(BoxOrientation::Horizontal, None).unwrap();
        let zero = plain.adjustment();
        assert_eq!(
            [zero.get_value(), zero.get_lower(), zero.get_upper()],
            [0.0; 3]
        );
        assert_eq!(zero.get_page_size(), 0.0, "a NULL adjustment is all zero");
        assert_eq!(plain.range().get_orientation(), BoxOrientation::Horizontal);
        assert!(!plain.range().get_inverted());
        assert_eq!(&*plain.widget().get_name(), "GtkScrollbar");

        let source = axis();
        let horizontal = Scrollbar::horizontal(Some(source.clone())).unwrap();
        assert!(horizontal.adjustment().same_owner(&source));
        assert_eq!(&*horizontal.widget().get_name(), "GtkHScrollbar");
        let vertical = Scrollbar::vertical(None).unwrap();
        assert_eq!(vertical.range().get_orientation(), BoxOrientation::Vertical);
        assert_eq!(&*vertical.widget().get_name(), "GtkVScrollbar");

        // Without a theme only the default A and D stepper icons give the bar a size.
        vertical.widget().show().unwrap();
        assert_eq!(request(&vertical), (UNSTYLED_STEPPER, 2 * UNSTYLED_STEPPER));
        let styled = Scrollbar::vertical(None).unwrap();
        style(&styled);
        styled.widget().show().unwrap();
        assert_eq!(request(&styled), (STYLED_THICKNESS, STYLED_LENGTH));
        styled.set_steppers(ScrollbarSteppers {
            backward_leading: false,
            forward_leading: false,
            backward_trailing: false,
            forward_trailing: false,
        });
        assert_eq!(
            request(&styled),
            (STYLED_THICKNESS, STYLED_LENGTH_WITHOUT_STEPPERS),
            "a stepper change queues a new request"
        );
        style(&horizontal);
        horizontal.widget().show().unwrap();
        assert_eq!(
            request(&horizontal),
            (STYLED_HORIZONTAL_LENGTH, STYLED_HORIZONTAL_THICKNESS)
        );

        let values = Rc::new(Cell::new(0));
        let counter = values.clone();
        horizontal.connect_value_changed(move |_| counter.set(counter.get() + 1));
        horizontal.set_value(SCROLL_VALUE).unwrap();
        horizontal.set_value(SCROLL_VALUE).unwrap();
        assert_eq!(source.get_value(), SCROLL_VALUE);
        assert_eq!(values.get(), 1, "value-changed only on a real change");
        horizontal.set_value(ADJUSTMENT_UPPER * 2.0).unwrap();
        assert_eq!(
            source.get_value(),
            ADJUSTMENT_UPPER - ADJUSTMENT_PAGE,
            "the value clamps to upper - page"
        );

        for bar in [&plain, &horizontal, &vertical, &styled] {
            OffscreenHost::cycle(&OwnedWidget::new(bar.clone()));
            assert!(bar.widget().is_destroyed());
            let _ = (bar.adjustment().get_value(), bar.snapshot());
        }
    });
}

fn property_log(window: &ScrolledWindow) -> NameLog {
    let log = NameLog::default();
    let sink = log.clone();
    window.connect_property_changed(move |change| {
        sink.push(match change.property {
            ScrolledWindowProperty::HorizontalAdjustment => "hadjustment",
            ScrolledWindowProperty::VerticalAdjustment => "vadjustment",
            ScrolledWindowProperty::HorizontalPolicy => "hscrollbar-policy",
            ScrolledWindowProperty::VerticalPolicy => "vscrollbar-policy",
            ScrolledWindowProperty::MinimumContentWidth => "min-content-width",
            ScrolledWindowProperty::MinimumContentHeight => "min-content-height",
            ScrolledWindowProperty::MaximumContentWidth => "max-content-width",
            ScrolledWindowProperty::MaximumContentHeight => "max-content-height",
            ScrolledWindowProperty::PropagateNaturalWidth => "propagate-natural-width",
            ScrolledWindowProperty::PropagateNaturalHeight => "propagate-natural-height",
            ScrolledWindowProperty::ShadowType => "shadow-type",
            ScrolledWindowProperty::Placement => "window-placement",
            ScrolledWindowProperty::PlacementSet => "window-placement-set",
            ScrolledWindowProperty::KineticScrolling => "kinetic-scrolling",
            ScrolledWindowProperty::OverlayScrolling => "overlay-scrolling",
        })
    });
    log
}

#[test]
fn scrolled_window_defaults_and_round_trips() {
    on_scenario_stack(|| {
        let window = ScrolledWindow::new().unwrap();
        let automatic = ScrolledWindowPolicies {
            horizontal: ScrolledWindowPolicy::Automatic,
            vertical: ScrolledWindowPolicy::Automatic,
        };
        assert_eq!(window.policies(), automatic);
        assert_eq!(window.shadow_type(), FrameShadowType::None);
        assert_eq!(window.placement(), ScrolledWindowPlacement::TopLeft);
        assert!(matches!(
            window.property(ScrolledWindowProperty::PlacementSet),
            ScrolledWindowValue::Boolean(true)
        ));
        assert_eq!(
            [
                window.min_content_width(),
                window.min_content_height(),
                window.max_content_width(),
                window.max_content_height(),
            ],
            [-1; 4]
        );
        assert!(!window.propagate_natural_width() && !window.propagate_natural_height());
        assert!(window.get_kinetic_scrolling() && window.get_capture_button_press());
        assert!(window.get_overlay_scrolling());
        assert!(window.child().is_none());
        assert_eq!(
            window.hscrollbar().range().get_orientation(),
            BoxOrientation::Horizontal
        );
        assert_eq!(
            window.vscrollbar().range().get_orientation(),
            BoxOrientation::Vertical
        );
        assert!(
            window
                .hadjustment()
                .same_owner(&window.hscrollbar().adjustment())
        );
        assert!(
            window
                .vadjustment()
                .same_owner(&window.vscrollbar().adjustment())
        );

        let log = property_log(&window);
        let notify = NameLog::watch_widget(&window.widget());
        let always = ScrolledWindowPolicies {
            horizontal: ScrolledWindowPolicy::Never,
            vertical: ScrolledWindowPolicy::Always,
        };
        for _ in 0..2 {
            window.set_policies(always).unwrap();
            window.set_shadow_type(FrameShadowType::In).unwrap();
            window
                .set_placement(ScrolledWindowPlacement::BottomRight)
                .unwrap();
            window.set_min_content_width(CONTENT_SIZE).unwrap();
            window.set_min_content_height(CONTENT_SIZE).unwrap();
            window.set_max_content_width(MAX_CONTENT).unwrap();
            window.set_max_content_height(MAX_CONTENT).unwrap();
            window.set_propagate_natural_width(true).unwrap();
            window.set_propagate_natural_height(true).unwrap();
            window.set_kinetic_scrolling(false).unwrap();
            window.set_overlay_scrolling(false).unwrap();
            window.set_capture_button_press(false);
        }
        assert_eq!(window.policies(), always);
        assert_eq!(window.shadow_type(), FrameShadowType::In);
        assert_eq!(window.placement(), ScrolledWindowPlacement::BottomRight);
        assert_eq!(window.min_content_width(), CONTENT_SIZE);
        assert_eq!(window.min_content_height(), CONTENT_SIZE);
        assert_eq!(window.max_content_width(), MAX_CONTENT);
        assert_eq!(window.max_content_height(), MAX_CONTENT);
        assert!(window.propagate_natural_width() && window.propagate_natural_height());
        assert!(!window.get_kinetic_scrolling() && !window.get_capture_button_press());
        assert!(!window.get_overlay_scrolling());
        for name in [
            "shadow-type",
            "window-placement",
            "min-content-width",
            "min-content-height",
            "max-content-width",
            "max-content-height",
            "propagate-natural-width",
            "propagate-natural-height",
            "kinetic-scrolling",
            "overlay-scrolling",
        ] {
            assert_eq!(log.count(name), 1, "{name}");
        }
        assert!(log.count("hscrollbar-policy") == 1 && log.count("vscrollbar-policy") == 1);
        assert_eq!(notify.count("overlay-scrolling"), 1);

        window.unset_placement().unwrap();
        assert_eq!(window.placement(), ScrolledWindowPlacement::TopLeft);
        assert!(
            window.set_min_content_width(MAX_CONTENT + 1).is_err(),
            "a minimum above the maximum is refused"
        );
        assert_eq!(window.min_content_width(), CONTENT_SIZE);
        window.set_max_content_width(-1).unwrap();
        assert_eq!(window.max_content_width(), -1);
        assert!(matches!(
            window.set_property(
                ScrolledWindowProperty::ShadowType,
                ScrolledWindowValue::Boolean(true)
            ),
            Err(ScrolledWindowError::InvalidProperty)
        ));

        let source = axis();
        window.set_hadjustment(Some(source.clone())).unwrap();
        assert!(window.hadjustment().same_owner(&source));
        assert!(window.hscrollbar().adjustment().same_owner(&source));
        window.set_vadjustment(None).unwrap();
        assert_eq!(window.vadjustment().get_upper(), 0.0, "None installs zero");
        assert_eq!(log.count("hadjustment"), 1);
    });
}

#[test]
fn scrolled_window_maps_visible_scrollbars_and_swaps_children() {
    on_scenario_stack(|| {
        let window = ScrolledWindow::new().unwrap();
        window
            .set_policies(ScrolledWindowPolicies {
                horizontal: ScrolledWindowPolicy::Always,
                vertical: ScrolledWindowPolicy::Always,
            })
            .unwrap();
        let label = Label::new("Scrolled content");
        label.widget().show().unwrap();
        let content = OwnedWidget::new(label.clone());
        window.add(content.clone()).unwrap();
        let viewport = window.viewport().expect("a plain child gets a Viewport");
        assert!(viewport.widget().is_visible());
        assert!(window.add(OwnedWidget::new(Label::new("x"))).is_err());

        window.remove(&content).unwrap();
        assert!(window.child().is_none() && window.viewport().is_none());
        assert!(label.widget().container_parent().is_none());
        let other = Label::new("Other");
        other.widget().show().unwrap();
        window
            .add_with_viewport(OwnedWidget::new(other.clone()))
            .unwrap();
        assert!(
            window.viewport().is_some(),
            "the deprecated helper adds a Viewport"
        );

        let host = OffscreenHost::new();
        let owned = OwnedWidget::new(window.clone());
        host.map(&owned);
        for bar in [window.hscrollbar(), window.vscrollbar()] {
            let widget = bar.widget();
            assert!(widget.get_mapped(), "a visible scrollbar maps");
            assert!(widget.allocation().width > 0 && widget.allocation().height > 0);
        }
        let allocation = window.allocation().unwrap().expect("allocated");
        assert!(allocation.visibility.horizontal && allocation.visibility.vertical);
        assert!(other.widget().get_mapped());
        host.unmap_and_destroy(&owned);
        assert!(window.child().is_none(), "destroy drops the child");
        let _ = (window.policies(), window.hadjustment().get_value());
    });
}

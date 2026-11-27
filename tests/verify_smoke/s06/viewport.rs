//! Module: hex_toolkit.tests.verify_smoke.s06.viewport
//! Purpose: Smoke Viewport, the Scrollable interface, OffscreenWindow and WindowGroup.
//! Created: 2026-11-16
//! Architecture: Viewport runs the offscreen host lifecycle and, for its native view and bin
//! windows, an Xvfb toplevel; Scrollable is reached through the viewport's OwnedWidget view.
//! OffscreenWindow renders a label into its raster surface; WindowGroup grabs use plain
//! windows and the Xvfb seat pointer for device grabs.

use crate::fixture::{
    NameLog, NativeFixture, OffscreenHost, bind_text_services, on_scenario_stack,
};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::frame::FrameShadowType;
use hex_toolkit::viewport::{
    Viewport, ViewportError, ViewportProperty, ViewportScrollPolicy, ViewportValue,
};
use hex_toolkit::widget::Label;
use hex_toolkit::widget_layout::WidgetLayoutAxis;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::{OffscreenWindow, OffscreenWindowError};
use hex_toolkit::window_group::{WindowGroup, WindowGroupError};
use hex_toolkit::{Window, WindowEnvironment};

const ADJUSTMENT_UPPER: f64 = 200.0;
const ADJUSTMENT_STEP: f64 = 1.0;
const ADJUSTMENT_PAGE: f64 = 10.0;

fn shown_label(text: &str) -> OwnedWidget {
    let label = Label::new(text);
    label.widget().show().unwrap();
    OwnedWidget::new(label)
}

fn adjustment() -> Adjustment {
    Adjustment::new(
        0.0,
        0.0,
        ADJUSTMENT_UPPER,
        ADJUSTMENT_STEP,
        ADJUSTMENT_PAGE,
        ADJUSTMENT_PAGE,
    )
    .unwrap()
}

#[test]
fn viewport_defaults_round_trips_and_offscreen_lifecycle() {
    on_scenario_stack(|| {
        let viewport = Viewport::new(None, None);
        assert_eq!(viewport.shadow_type(), FrameShadowType::In);
        assert_eq!(&*viewport.widget().get_name(), "GtkViewport");
        assert!(viewport.get_bin_window().is_none() && viewport.get_view_window().is_none());
        let hadjustment = viewport.hadjustment();
        assert_eq!(
            hadjustment.snapshot().upper,
            0.0,
            "None makes a zero adjustment"
        );
        assert!(!hadjustment.same_owner(&viewport.vadjustment()));

        let notify = NameLog::watch_widget(&viewport.widget());
        for _ in 0..2 {
            viewport
                .set_shadow_type(FrameShadowType::EtchedOut)
                .unwrap();
        }
        assert_eq!(viewport.shadow_type(), FrameShadowType::EtchedOut);
        assert_eq!(notify.count("shadow-type"), 1);
        assert_eq!(
            viewport.property(ViewportProperty::ShadowType),
            ViewportValue::ShadowType(FrameShadowType::EtchedOut)
        );
        viewport
            .set_property(ViewportValue::ShadowType(FrameShadowType::None))
            .unwrap();
        assert_eq!(viewport.shadow_type(), FrameShadowType::None);

        let horizontal = adjustment();
        let vertical = adjustment();
        notify.clear();
        viewport.set_hadjustment(Some(horizontal.clone())).unwrap();
        viewport.set_vadjustment(Some(vertical.clone())).unwrap();
        assert!(viewport.hadjustment().same_owner(&horizontal));
        assert!(viewport.vadjustment().same_owner(&vertical));
        assert_eq!(notify.count("hadjustment"), 1);
        assert_eq!(notify.count("vadjustment"), 1);
        viewport.set_hadjustment(None).unwrap();
        assert!(
            !viewport.hadjustment().same_owner(&horizontal),
            "None installs a fresh adjustment"
        );
        let given = Viewport::new(Some(horizontal.clone()), None);
        assert!(given.hadjustment().same_owner(&horizontal));

        let child = shown_label("Viewed");
        viewport.set_child(Some(child.clone())).unwrap();
        assert!(viewport.child().unwrap().shares_object_with(&child));
        let owned = OwnedWidget::new(viewport.clone());
        let host = OffscreenHost::new();
        host.map(&owned);
        assert!(child.widget_state().get_mapped());
        viewport.remove(&child).unwrap();
        assert!(viewport.child().is_none() && !child.widget_state().get_mapped());
        assert!(matches!(
            viewport.remove(&child),
            Err(ViewportError::MissingChild)
        ));
        viewport.set_child(Some(shown_label("Again"))).unwrap();
        host.unmap_and_destroy(&owned);
        assert!(viewport.child().is_none(), "destroy releases the child");
        let _ = (viewport.shadow_type(), viewport.hadjustment());
        assert!(viewport.take_class_error().is_none());
    });
}

#[test]
fn viewport_opens_view_and_bin_windows_under_xvfb() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let window = fixture.window();
        bind_text_services(&window.widget());
        let viewport = Viewport::new(None, None);
        viewport.set_child(Some(shown_label("Native"))).unwrap();
        viewport.widget().show().unwrap();
        window
            .set_child(Some(&OwnedWidget::new(viewport.clone())))
            .unwrap();
        window.widget().show().unwrap();
        assert!(
            fixture.pump_until(|| viewport.widget().get_mapped()),
            "viewport maps"
        );
        let bin = viewport.get_bin_window().expect("realized bin window");
        let view = viewport.get_view_window().expect("realized view window");
        assert!(!bin.is_destroyed() && !view.is_destroyed());
        window.widget().destroy();
        assert!(viewport.get_bin_window().is_none());
        assert!(viewport.get_view_window().is_none());
    });
}

#[test]
fn scrollable_interface_through_a_viewport() {
    on_scenario_stack(|| {
        let viewport = Viewport::new(None, None);
        let owned = OwnedWidget::new(viewport.clone());
        let scrollable = owned.scrollable().expect("a viewport is scrollable");
        assert!(scrollable.scroll_border().is_none(), "no border by default");
        for axis in [WidgetLayoutAxis::Horizontal, WidgetLayoutAxis::Vertical] {
            assert_eq!(
                scrollable.scroll_policy(axis),
                ViewportScrollPolicy::Minimum
            );
        }
        assert!(
            scrollable
                .scroll_adjustment(WidgetLayoutAxis::Horizontal)
                .same_owner(&viewport.hadjustment())
        );
        let horizontal = adjustment();
        let vertical = adjustment();
        scrollable
            .set_scroll_adjustment(WidgetLayoutAxis::Horizontal, Some(horizontal.clone()))
            .unwrap();
        scrollable
            .set_scroll_adjustment(WidgetLayoutAxis::Vertical, Some(vertical.clone()))
            .unwrap();
        assert!(
            scrollable
                .scroll_adjustment(WidgetLayoutAxis::Horizontal)
                .same_owner(&horizontal)
        );
        assert!(
            scrollable
                .scroll_adjustment(WidgetLayoutAxis::Vertical)
                .same_owner(&vertical)
        );
        assert_eq!(
            viewport.property(ViewportProperty::Vadjustment),
            ViewportValue::Vadjustment(Some(vertical.clone()))
        );

        let notify = NameLog::watch_widget(&viewport.widget());
        for _ in 0..2 {
            viewport
                .set_scroll_policy(WidgetLayoutAxis::Horizontal, ViewportScrollPolicy::Natural)
                .unwrap();
            viewport
                .set_property(ViewportValue::VscrollPolicy(ViewportScrollPolicy::Natural))
                .unwrap();
        }
        assert_eq!(notify.count("hscroll-policy"), 1);
        assert_eq!(notify.count("vscroll-policy"), 1);
        assert_eq!(
            scrollable.scroll_policy(WidgetLayoutAxis::Horizontal),
            ViewportScrollPolicy::Natural
        );
        assert_eq!(
            viewport.property(ViewportProperty::HscrollPolicy),
            ViewportValue::HscrollPolicy(ViewportScrollPolicy::Natural)
        );
        assert_eq!(
            viewport.property(ViewportProperty::VscrollPolicy),
            ViewportValue::VscrollPolicy(ViewportScrollPolicy::Natural)
        );
        scrollable
            .set_scroll_adjustment(WidgetLayoutAxis::Horizontal, None)
            .unwrap();
        assert!(
            !scrollable
                .scroll_adjustment(WidgetLayoutAxis::Horizontal)
                .same_owner(&horizontal)
        );
        assert!(
            OwnedWidget::new(Label::new("leaf")).scrollable().is_none(),
            "a label does not scroll"
        );
    });
}

#[test]
fn offscreen_window_surface_pixbuf_and_lifecycle() {
    on_scenario_stack(|| {
        let offscreen = OffscreenWindow::new().unwrap();
        bind_text_services(&offscreen.widget());
        assert_eq!(&*offscreen.widget().get_name(), "GtkOffscreenWindow");
        assert!(
            offscreen.get_surface().is_none(),
            "no surface before showing"
        );
        assert!(offscreen.get_pixbuf().unwrap().is_none());
        assert!(!offscreen.is_realized());

        let label = shown_label("Rendered");
        offscreen.set_child(Some(&label)).unwrap();
        offscreen.render().unwrap();
        assert!(offscreen.is_realized() && label.widget_state().get_mapped());
        let surface = offscreen.get_surface().expect("realized surface");
        let pixbuf = offscreen.get_pixbuf().unwrap().expect("pixbuf snapshot");
        assert_eq!(pixbuf.dimensions(), surface.dimensions());
        let allocation = offscreen.widget().allocation();
        assert_eq!(pixbuf.dimensions().width(), allocation.width as u32);
        assert_eq!(pixbuf.dimensions().height(), allocation.height as u32);

        let nested = OffscreenWindow::new().unwrap();
        assert!(matches!(
            offscreen.set_child(Some(&OwnedWidget::new(nested.clone()))),
            Err(OffscreenWindowError::NestedToplevel)
        ));
        offscreen.widget().hide().unwrap();
        assert!(!label.widget_state().get_mapped());
        offscreen.widget().destroy();
        assert!(!offscreen.is_realized());
        assert!(offscreen.get_surface().is_none());
        assert!(offscreen.get_pixbuf().unwrap().is_none());
    });
}

#[test]
fn window_group_membership_and_grabs() {
    on_scenario_stack(|| {
        let environment = WindowEnvironment::new();
        let group = WindowGroup::new();
        assert!(group.list_windows().is_empty());
        assert!(group.get_current_grab().is_none());
        let first = Window::with_environment(&environment).unwrap();
        let second = Window::with_environment(&environment).unwrap();
        assert!(!first.get_group().same_group(&group));
        group.add_window(&first).unwrap();
        group.add_window(&second).unwrap();
        group.add_window(&first).unwrap();
        assert_eq!(group.list_windows().len(), 2, "a window joins once");
        assert!(first.get_group().same_group(&group));

        let grabbed = OwnedWidget::new(first.clone());
        assert!(group.add_grab(&grabbed).unwrap());
        let current = group.get_current_grab().expect("current grab");
        assert!(current.shares_object_with(&grabbed));
        assert!(group.remove_grab(&first.widget()));
        assert!(group.get_current_grab().is_none());

        group.remove_window(&second).unwrap();
        assert_eq!(group.list_windows().len(), 1);
        assert!(!second.get_group().same_group(&group));
        assert!(matches!(
            group.remove_window(&second),
            Err(WindowGroupError::NotMember)
        ));
        first.widget().destroy();
        assert!(group.list_windows().is_empty(), "destroyed windows leave");
        assert!(group.add_window(&first).is_err());
    });
}

#[test]
fn window_group_device_grab_under_xvfb() {
    on_scenario_stack(|| {
        let fixture = NativeFixture::open();
        let pointer = fixture
            .display()
            .get_default_seat()
            .and_then(|seat| seat.get_pointer())
            .expect("Xvfb pointer");
        let window = fixture.window();
        let group = WindowGroup::new();
        group.add_window(&window).unwrap();
        assert!(group.get_current_device_grab(&pointer).is_none());
        let grabbed = OwnedWidget::new(window.clone());
        assert!(group.add_device_grab(&grabbed, &pointer, false).unwrap());
        let current = group
            .get_current_device_grab(&pointer)
            .expect("device grab");
        assert!(current.shares_object_with(&grabbed));
        assert!(
            group.get_current_grab().is_none(),
            "a device grab is not an ordinary grab"
        );
        assert!(group.remove_device_grab(&window.widget(), &pointer));
        assert!(group.get_current_device_grab(&pointer).is_none());
        window.widget().destroy();
    });
}

//! Module: hex_toolkit.tests.verify_smoke.s06.tooltip
//! Purpose: Smoke Tooltip content setters and the display tooltip query trigger.
//! Created: 2026-11-16
//! Architecture: Tooltip content is checked through its retained label, image and custom
//! child, then the body runs the offscreen host lifecycle; the query trigger runs on an Xvfb
//! toplevel bound to a WidgetTooltipService on the fixture display.

use crate::fixture::{NativeFixture, OffscreenHost, on_scenario_stack};
use hex_toolkit::EventRuntime;
use hex_toolkit::color::RgbProfile;
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions};
use hex_toolkit::icon_set::IconSize;
use hex_toolkit::image::{ImageGicon, ImagePixels, ImageStorageType};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::tooltip::{Tooltip, TooltipError};
use hex_toolkit::widget::{Label, WidgetTooltipError, WidgetTooltipService};
use hex_toolkit::widget_object::OwnedWidget;
use std::sync::Arc;

const ICON_SIDE: u32 = 8;
const ICON_NAME: &str = "document-open";
const STOCK_ID: &str = "gtk-ok";
const TIP_AREA: GdkRectangle = GdkRectangle {
    x: 10,
    y: 10,
    width: 20,
    height: 5,
};
const BLUE: RgbaPixel = RgbaPixel {
    red: 0,
    green: 0,
    blue: u8::MAX,
    alpha: u8::MAX,
};

fn pixels() -> Arc<ImagePixels> {
    let dimensions = PixelDimensions::new(ICON_SIDE, ICON_SIDE).unwrap();
    Arc::new(ImagePixels::new(
        CpuSurface::new(dimensions, BLUE).unwrap(),
        RgbProfile::Srgb,
    ))
}

#[test]
fn tooltip_text_markup_icons_custom_and_tip_area() {
    on_scenario_stack(|| {
        let tooltip = Tooltip::new();
        let label = tooltip.label();
        let image = tooltip.image();
        assert!(tooltip.custom().is_none() && tooltip.tip_area().is_none());

        tooltip.set_text(Some("Plain <b>tip</b>")).unwrap();
        assert_eq!(label.text(), "Plain <b>tip</b>");
        assert!(!label.use_markup() && label.widget().is_visible());
        tooltip.set_text(None).unwrap();
        assert!(!label.widget().is_visible(), "None hides the label");
        tooltip.set_markup(Some("<b>Bold</b> tip")).unwrap();
        assert_eq!(label.text(), "Bold tip");
        assert!(label.use_markup() && label.widget().is_visible());
        assert!(tooltip.set_markup(Some("<b>broken")).is_err());
        assert!(
            label.widget().is_visible(),
            "invalid markup still shows the label"
        );
        tooltip.set_markup(None).unwrap();
        assert!(!label.widget().is_visible());

        tooltip.set_icon(Some(pixels())).unwrap();
        assert_eq!(image.storage_type(), ImageStorageType::Pixels);
        assert!(image.widget().is_visible());
        tooltip.set_icon(None).unwrap();
        assert!(!image.widget().is_visible(), "None hides the image");
        tooltip
            .set_icon_from_icon_name(Some(ICON_NAME), IconSize::MENU)
            .unwrap();
        assert_eq!(
            image.get_icon_name(),
            (Some(Arc::from(ICON_NAME)), IconSize::MENU)
        );
        tooltip
            .set_icon_from_stock(Some(STOCK_ID), IconSize::BUTTON)
            .unwrap();
        assert_eq!(
            image.get_stock(),
            (Some(Arc::from(STOCK_ID)), IconSize::BUTTON)
        );
        let themed = Arc::new(ImageGicon::Themed(Arc::from([Arc::from(ICON_NAME)])));
        tooltip
            .set_icon_from_gicon(Some(themed), IconSize::DIALOG)
            .unwrap();
        assert_eq!(image.storage_type(), ImageStorageType::Gicon);
        assert_eq!(image.get_gicon().1, IconSize::DIALOG);
        tooltip.set_icon_from_gicon(None, IconSize::DIALOG).unwrap();
        assert!(!image.widget().is_visible());
        tooltip
            .set_icon_from_icon_name(None, IconSize::MENU)
            .unwrap();
        tooltip.set_icon_from_stock(None, IconSize::MENU).unwrap();
        assert!(!image.widget().is_visible());

        let custom = OwnedWidget::new(Label::new("Custom"));
        tooltip.set_custom(Some(&custom)).unwrap();
        assert!(tooltip.custom().unwrap().shares_object_with(&custom));
        assert!(tooltip.custom_was_reset());
        assert!(
            custom.widget_state().is_visible(),
            "the custom widget is shown"
        );
        tooltip.set_custom(Some(&custom)).unwrap();
        assert_eq!(tooltip.body().snapshot().children.len(), 3);
        tooltip.set_custom(None).unwrap();
        assert!(tooltip.custom().is_none());
        assert!(custom.widget_state().container_parent().is_none());

        tooltip.set_tip_area(Some(TIP_AREA)).unwrap();
        assert_eq!(tooltip.tip_area(), Some(TIP_AREA));
        assert!(tooltip.contains_pointer(TIP_AREA.x, TIP_AREA.y));
        assert!(!tooltip.contains_pointer(TIP_AREA.x + TIP_AREA.width, TIP_AREA.y));
        tooltip.reset().unwrap();
        assert!(tooltip.tip_area().is_none() && !tooltip.custom_was_reset());
        assert!(
            tooltip.contains_pointer(i32::MIN, i32::MAX),
            "no area covers all"
        );

        tooltip.set_text(Some("Shown")).unwrap();
        let owned = OwnedWidget::new(tooltip.clone());
        OffscreenHost::cycle(&owned);
        assert!(matches!(
            tooltip.set_text(Some("late")),
            Err(TooltipError::Destroyed)
        ));
        assert!(tooltip.set_tip_area(None).is_err());
        let _ = (tooltip.tip_area(), tooltip.custom());
    });
}

#[test]
fn tooltip_query_trigger_needs_a_display_service() {
    on_scenario_stack(|| {
        let unbound = Label::new("Unbound");
        assert!(matches!(
            unbound.widget().trigger_tooltip_query(),
            Err(WidgetTooltipError::MissingService)
        ));

        let fixture = NativeFixture::open();
        let window = fixture.window();
        let label = Label::new("Tipped");
        label.widget().set_tooltip_text(Some("A tip")).unwrap();
        label.widget().show().unwrap();
        window
            .set_child(Some(&OwnedWidget::new(label.clone())))
            .unwrap();
        window.widget().show().unwrap();
        assert!(fixture.pump_until(|| label.widget().get_mapped()));
        let display = window.widget().get_display().expect("toplevel display");
        let runtime = EventRuntime::new(fixture.context.clone());
        let service = WidgetTooltipService::new(&display, &runtime, |_| Ok(None)).unwrap();
        window
            .widget()
            .bind_tooltip_service(Some(&service))
            .unwrap();
        label.widget().trigger_tooltip_query().unwrap();
        assert!(service.take_error().is_none());
        window.widget().bind_tooltip_service(None).unwrap();
        assert!(matches!(
            label.widget().trigger_tooltip_query(),
            Err(WidgetTooltipError::MissingService)
        ));
        window.widget().destroy();
        assert!(label.widget().trigger_tooltip_query().is_err());
    });
}

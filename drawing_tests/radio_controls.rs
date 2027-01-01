//! Native radio groups, toolbar layout and menu indicator geometry.
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::image::Image;
use hex_toolkit::menu::{Menu, MenuEnvironment, RadioMenuItem};
use hex_toolkit::theme::{StyleEngine, Theme};
use hex_toolkit::tool_item::{RadioToolButton, ToolEnvironment, Toolbar, ToolbarStyle};
use hex_toolkit::widget::ButtonRelief;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;

#[test]
fn menu_selection_is_exclusive_even_on_repeated_activation() {
    let first = RadioMenuItem::new_with_label(None, "First").unwrap();
    let other = RadioMenuItem::new_with_label(Some(&first), "Other").unwrap();
    let items = [first, other];
    for index in [0, 1, 1, 0] {
        items[index].item().activate().unwrap();
        assert_eq!(
            items.each_ref().map(|i| i.check().get_active()),
            [index == 0, index == 1]
        );
    }
}

#[test]
fn toolbar_preserves_group_and_spacing_across_style_changes() {
    let env = ToolEnvironment::new();
    let bar = Toolbar::new(&env);
    let first = RadioToolButton::new(&env, None).unwrap();
    let other = RadioToolButton::new(&env, Some(&first)).unwrap();
    let tools = [first, other];
    let engine = StyleEngine::new(Theme::light());
    for t in &tools {
        t.item().set_is_important(true).unwrap();
        t.tool_button().set_label(Some("View")).unwrap();
        t.tool_button()
            .set_icon_widget(Some(OwnedWidget::new(Image::new())))
            .unwrap();
        bar.insert(t.item(), -1).unwrap();
        let ctx = t.item().widget().get_style_context().unwrap();
        engine.bind_context(&ctx);
        let btn = t.tool_button().button();
        let child = btn.get_child().unwrap();
        assert_eq!(child.downcast_ref::<WidgetBox>().unwrap().spacing(), 8);
    }
    for (index, style) in [
        (1, ToolbarStyle::Text),
        (1, ToolbarStyle::Icons),
        (0, ToolbarStyle::BothHorizontal),
    ] {
        bar.set_style(style).unwrap();
        tools[index].tool_button().clicked().unwrap();
        assert_eq!(
            tools.each_ref().map(|i| i.toggle().get_active()),
            [index == 0, index == 1]
        );
    }
    for orientation in [BoxOrientation::Horizontal, BoxOrientation::Vertical] {
        bar.set_orientation(orientation).unwrap();
        for t in &tools {
            let button = t.tool_button().button();
            assert_eq!(button.relief(), ButtonRelief::None);
            let content = button.get_child().unwrap();
            let layout = content.downcast_ref::<WidgetBox>().unwrap();
            assert_eq!(
                layout.spacing(),
                8,
                "style property {:?}",
                t.item().widget().style_get_property("icon-spacing")
            );
        }
    }
}

#[test]
fn dot_and_ring_have_the_same_center_in_native_menu_pixels() {
    use hex_toolkit::geometry::{GdkRectangle, PixelDimensions};
    use hex_toolkit::scaling::ScaleFactor;
    use hex_toolkit::surface::{CpuSurface, RgbaPixel};
    use hex_toolkit::widget::WidgetDrawContext;
    use std::{cell::RefCell, rc::Rc};

    for theme in [Theme::light(), Theme::dark()] {
        let engine = StyleEngine::new(theme);
        let menu = Menu::new(&MenuEnvironment::default()).unwrap();
        let choice = RadioMenuItem::new_with_label(None, "Fit").unwrap();
        menu.shell().append(choice.item()).unwrap();
        assert!(choice.check().get_active());
        menu.widget().show_all().unwrap();
        for w in [menu.widget(), choice.item().widget()] {
            engine.bind_context(&w.get_style_context().unwrap());
        }
        // 18 px indicator plus the same 10 px gap as a menu icon.
        assert_eq!(choice.item().toggle_size_request(0).unwrap(), 28);
        menu.allocate(
            GdkRectangle {
                x: 0,
                y: 0,
                width: 176,
                height: 48,
            },
            -1,
        )
        .unwrap();
        let popup = menu.toplevel().unwrap();
        popup.widget().show_all().unwrap();
        popup.widget().set_mapped(true).unwrap();
        menu.widget().set_mapped(true).unwrap();
        choice.item().widget().set_mapped(true).unwrap();
        for scale in [1, 2] {
            let dims = PixelDimensions::new(176 * scale, 48 * scale).unwrap();
            let surf = Rc::new(RefCell::new(
                CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap(),
            ));
            let ctx = WidgetDrawContext::new(
                surf.clone(),
                PixelDimensions::new(176, 48).unwrap().bounds(),
            )
            .with_scale(ScaleFactor::new(scale, 1).unwrap())
            .unwrap()
            .with_direct_surface(true);
            menu.widget().draw_checked(&ctx).unwrap();
            let surface = surf.borrow();
            let blue = |x, y| {
                let p = surface.pixel(x, y).unwrap();
                p.blue.saturating_sub(p.red) > 95 && p.alpha > 127
            };
            let ring: Vec<_> = (0..dims.height())
                .flat_map(|y| (0..dims.width()).map(move |x| (x, y)))
                .filter(|&(x, y)| blue(x, y))
                .collect();
            let bounds = |axis: fn(&(u32, u32)) -> u32| {
                (
                    ring.iter().map(axis).min().unwrap(),
                    ring.iter().map(axis).max().unwrap(),
                )
            };
            let (left, right) = bounds(|p| p.0);
            let (top, bottom) = bounds(|p| p.1);
            let (cx, cy) = ((left + right) / 2, (top + bottom) / 2);
            assert_eq!(
                (right - left + 1, bottom - top + 1),
                (18 * scale, 18 * scale)
            );
            let dot = surface.pixel(cx, cy).unwrap();
            assert!(dot.red > 240 && dot.green > 240 && dot.blue > 240);
            // Compare opposite edges of the central hole independently of popup placement.
            for i in 0..9 * scale {
                assert_eq!(
                    blue(left + i, cy),
                    blue(right - i, cy),
                    "horizontal offset at {scale}x"
                );
                assert_eq!(
                    blue(cx, top + i),
                    blue(cx, bottom - i),
                    "vertical offset at {scale}x"
                );
            }
        }
    }
}

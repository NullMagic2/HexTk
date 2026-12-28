//! Render the real bar, including the message box, at a nonzero origin.
use hex_toolkit::effects::{EffectSettings, set_effect_settings};
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions};
use hex_toolkit::gpu::{GpuDrawList, GpuDrawOp};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::theme::{Theme, set_theme};
use hex_toolkit::widget::{Label, WidgetDrawContext};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::{Statusbar, StatusbarStyle};
use std::{cell::RefCell, rc::Rc};

#[test]
fn style_switch_keeps_messages_and_contexts() {
    let bar = Statusbar::new().unwrap();
    assert_eq!(bar.style(), StatusbarStyle::Sunken);
    let count = bar.get_context_id("count").unwrap();
    let save = bar.get_context_id("save").unwrap();
    let id = bar.push(count, "4 notes").unwrap();
    bar.push(save, "Saved").unwrap();
    bar.set_style(StatusbarStyle::Dashed).unwrap();
    assert_eq!(bar.label().text(), "Saved");
    bar.pop(save).unwrap();
    assert_eq!(bar.label().text(), "4 notes");
    bar.remove(count, id).unwrap();
    assert_eq!(bar.label().text(), "");
}

#[test]
fn native_edges_use_theme_and_preserve_content_geometry() {
    use StatusbarStyle::*;
    for theme in [Theme::light(), Theme::dark()] {
        set_theme(theme);
        set_effect_settings(EffectSettings::full());
        let bar = Statusbar::new().unwrap();
        let saved = Label::new("Saved");
        bar.get_message_area()
            .pack_end(OwnedWidget::new(saved.clone()), false, false, 0)
            .unwrap();
        bar.push(
            1,
            "A long message that should leave space for the final indicator",
        )
        .unwrap();
        OwnedWidget::new(bar.clone()).show_all().unwrap();
        let rect = GdkRectangle {
            x: 6,
            y: 5,
            width: 268,
            height: 40,
        };
        bar.widget().size_allocate(rect).unwrap();
        let original = saved.widget().allocation();
        let msg = bar.label().widget().allocation();
        assert!(msg.width > 0 && msg.x + msg.width <= original.x);
        assert!(original.width > 0 && original.x + original.width <= rect.x + rect.width);

        for factor in [1, 2] {
            let dims = PixelDimensions::new(280 * factor, 50 * factor).unwrap();
            let render = |style| {
                bar.set_style(style).unwrap();
                bar.widget().size_allocate(rect).unwrap();
                let surface = Rc::new(RefCell::new(
                    CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap(),
                ));
                let ctx = WidgetDrawContext::new(surface.clone(), dims.bounds())
                    .with_scale(ScaleFactor::new(factor, 1).unwrap())
                    .unwrap()
                    .with_direct_surface(true);
                bar.widget().draw_checked(&ctx).unwrap();
                assert_eq!(original, saved.widget().allocation());
                assert_eq!(msg, bar.label().widget().allocation());
                drop(ctx);
                Rc::try_unwrap(surface).ok().unwrap().into_inner()
            };
            let sunken = render(Sunken);
            let raised = render(Embossed);
            let bevel = render(Bevel);
            let dashed = render(Dashed);
            let flat = render(None);
            let at = |s: &CpuSurface, x: u32, y: u32| {
                s.pixel((x + 6) * factor, (y + 5) * factor).unwrap()
            };
            assert_ne!(at(&sunken, 50, 0), at(&sunken, 50, 1));
            assert_eq!(at(&raised, 50, 0), at(&sunken, 50, 1));
            assert_eq!(at(&raised, 50, 1), at(&sunken, 50, 0));
            assert_ne!(at(&bevel, 50, 2), at(&flat, 50, 2));
            assert_eq!(at(&dashed, 8, 0).alpha, 0);
            assert_eq!(at(&flat, 50, 0).alpha, 0);
            let dots: Vec<_> = (0..268).filter(|&x| at(&dashed, x, 0).alpha > 0).collect();
            assert!(dots.len() > 5);
            assert_eq!(dots[5] - dots[0], 9);
            for image in [&sunken, &raised, &bevel, &dashed] {
                assert_eq!(at(image, 0, 0).alpha, 0);
                assert_eq!(at(image, 267, 0).alpha, 0);
                let offset = (8 * factor * dims.width()) as usize;
                assert_eq!(&image.pixels()[offset..], &flat.pixels()[offset..]);
            }
        }
        set_effect_settings(EffectSettings::off());
        bar.set_style(Sunken).unwrap();
        let dims = PixelDimensions::new(280, 50).unwrap();
        let gpu = Rc::new(RefCell::new(GpuDrawList::new(280, 50, dims.bounds())));
        let target = Rc::new(RefCell::new(
            CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap(),
        ));
        let ctx = WidgetDrawContext::new(target, dims.bounds())
            .with_direct_surface(true)
            .with_gpu_list(gpu.clone());
        bar.widget().draw_checked(&ctx).unwrap();
        let rules = gpu.borrow().ops.iter().filter(|op| matches!(op, GpuDrawOp::FillRect { rect, .. } if rect.y() < 8 && rect.width() == 266)).count();
        assert_eq!(rules, 1);
    }
    set_effect_settings(EffectSettings::full());
    set_theme(Theme::light());
}

#[test]
fn dashed_rule_keeps_its_phase_on_partial_redraw() {
    use hex_toolkit::geometry::PixelRect;
    let bar = Statusbar::new().unwrap();
    bar.set_style(StatusbarStyle::Dashed).unwrap();
    OwnedWidget::new(bar.clone()).show_all().unwrap();
    let dims = PixelDimensions::new(307, 40).unwrap();
    for width in [156, 261, 307] {
        bar.widget()
            .size_allocate(GdkRectangle {
                x: 0,
                y: 0,
                width,
                height: 40,
            })
            .unwrap();
        let render = |clip| {
            let surface = Rc::new(RefCell::new(
                CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap(),
            ));
            let ctx = WidgetDrawContext::new(surface.clone(), clip).with_direct_surface(true);
            bar.widget().draw_checked(&ctx).unwrap();
            drop(ctx);
            Rc::try_unwrap(surface).ok().unwrap().into_inner()
        };
        let full = render(dims.bounds());
        let part = render(PixelRect::new(62, 0, 65, 1).unwrap());
        assert_eq!(&part.pixels()[62..127], &full.pixels()[62..127]);
        assert_eq!(part.pixel(61, 0).unwrap().alpha, 0);
        assert_eq!(part.pixel(127, 0).unwrap().alpha, 0);
    }
}

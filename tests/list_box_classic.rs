//! Render the stock ListBox directly, without gallery-specific styling.
use hex_toolkit::ListBox;
use hex_toolkit::gdk_desktop::{GdkDisplay, GdkScreen};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::style_context::StyleEnvironment;
use hex_toolkit::theme::{AccentColor, StyleEngine, Theme};
use hex_toolkit::widget::{Label, WidgetStateFlags};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;

fn bind(obj: OwnedWidget, screen: &GdkScreen, env: &StyleEnvironment) {
    obj.widget_state().get_style_context().unwrap().set_screen(Some(screen), Some(env));
    for child in obj.all_children().unwrap() {
        bind(child, screen, env);
    }
}

#[test]
fn inset_rows_follow_theme_and_preserve_hit_targets() {
    for theme in [Theme::light(), Theme::dark(), Theme::light().with_accent(AccentColor::ROSE)] {
        let win = Window::new();
        // Offscreen windows only compose their children with base chrome installed.
        win.install_base_header_bar(Some("List"), true).unwrap();
        let list = ListBox::new();
        list.widget().set_margin_start(12);
        list.widget().set_margin_end(12);
        list.widget().set_margin_top(12);
        let first = list.insert(OwnedWidget::new(Label::new("First")), -1).unwrap();
        let next = list.insert(OwnedWidget::new(Label::new("Next")), -1).unwrap();
        win.set_child(Some(&OwnedWidget::new(list.clone()))).unwrap();
        let display = GdkDisplay::new(":99").unwrap();
        let screen = GdkScreen::new(&display, 0, ":99.0").unwrap();
        let env = win.environment().style_environment();
        let engine = StyleEngine::new(theme.clone());
        let _binding = engine.bind_screen(&env, &screen);
        bind(OwnedWidget::new(win.clone()), &screen, &env);

        for scale in [1, 2] {
            let render = || win.render_offscreen_surface(256, 180, ScaleFactor::new(scale, 1).unwrap()).unwrap();
            list.select_row(Some(&first)).unwrap();
            next.widget().set_state_flags(WidgetStateFlags::PRELIGHT, false).unwrap();
            let surface = render();
            let origin = list.widget().allocation();
            let a = first.widget().allocation();
            let b = next.widget().allocation();
            assert!(a.height >= theme.metrics.effective_hit_target());
            assert_eq!(a.y + a.height, b.y);
            assert!(list.row_at_y(b.y - 1).unwrap().same_row(&first));
            assert!(list.row_at_y(b.y).unwrap().same_row(&next));
            let pixel = |x: i32, y: i32| (
                (origin.x + a.x + x) as u32 * scale,
                (origin.y + y) as u32 * scale,
            );
            let at = |x, y| {
                let (x, y) = pixel(x, y);
                surface.pixel(x, y).unwrap()
            };
            let card = theme.palette.surfaces.card.pixel();
            let selected = theme.resolved_accent.soft.pixel();
            let center = a.y + a.height / 2;
            assert_eq!(at(1, center), card);
            assert_eq!(at(4, a.y + 2), card);
            assert_eq!(at(12, center), selected);
            assert_eq!(at(12, b.y - 1), card);
            assert_eq!(at(12, b.y + b.height / 2), theme.resolved_accent.soft_hover.pixel());

            next.widget().unset_state_flags(WidgetStateFlags::PRELIGHT).unwrap();
            list.click_row(&next, 1).unwrap();
            let changed = render();
            assert_eq!(first.widget().allocation(), a);
            assert_eq!(next.widget().allocation(), b);
            let (x, y) = pixel(12, center);
            assert_eq!(changed.pixel(x, y).unwrap(), card);
            let (x, y) = pixel(12, b.y + b.height / 2);
            assert_eq!(changed.pixel(x, y).unwrap(), selected);
        }
    }
}

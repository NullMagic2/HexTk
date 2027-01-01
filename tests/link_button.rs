//! Classic LinkButton presentation and activation on the shared Button.
use hex_toolkit::LinkButton;
use hex_toolkit::accessibility::AccessibleRole;
use hex_toolkit::text_attributes::TextUnderline;
use hex_toolkit::theme::{AccentColor, StyleEngine, Theme};
use hex_toolkit::widget::{ButtonImagePosition, ButtonRelief, WidgetStateFlags};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::Cell;
use std::rc::Rc;

const URI: &str = "https://example.org/a_b?x=1&y=2";

#[test]
fn caption_rebuild_preserves_literal_text_underline_and_icon() {
    let link = LinkButton::new(URI).unwrap();
    let button = link.button();
    assert_eq!(button.relief(), ButtonRelief::None);
    assert_eq!(button.image_position(), ButtonImagePosition::Right);
    assert!(button.always_show_image());
    let accessible = link.widget().get_accessible().unwrap();
    assert_eq!(accessible.get_role(), AccessibleRole::LINK);
    for text in [URI, "Página <A> & Β_1"] {
        if text != URI { button.set_label(text).unwrap(); }
        let label = button.caption_label().unwrap();
        assert_eq!(label.text(), text);
        assert_eq!(accessible.get_name().as_deref(), Some(text));
        let attrs = label.attributes().unwrap();
        let run = &attrs.entries()[0];
        assert_eq!((run.start_byte, run.end_byte), (0, text.len()));
        assert_eq!(run.style.values.underline, TextUnderline::Single);
        let icon = button.image().unwrap();
        assert_eq!(icon.get_icon_name().0.as_deref(), Some("external-link-symbolic"));
        assert!(icon.widget().is_visible());
    }
}

#[test]
fn activation_is_single_and_disabled_links_do_not_launch() {
    let link = LinkButton::new_with_label(URI, Some("Project website")).unwrap();
    OwnedWidget::new(link.clone()).show_all().unwrap();
    let calls = Rc::new(Cell::new(0));
    let seen = calls.clone();
    link.connect_activate_link(move |l| {
        assert_eq!(&*l.get_uri(), URI);
        seen.set(seen.get() + 1);
        true
    });
    link.activate().unwrap();
    assert_eq!(calls.get(), 1);
    link.widget().set_sensitive(false).unwrap();
    assert!(link.activate().is_err());
    assert_eq!(calls.get(), 1);
    link.set_visited(true).unwrap();
    assert!(link.widget().get_state_flags().contains(WidgetStateFlags::VISITED));
    link.set_uri("https://example.org/other").unwrap();
    assert!(!link.get_visited());
    assert!(link.widget().get_state_flags().contains(WidgetStateFlags::LINK));
    assert!(!link.widget().get_state_flags().contains(WidgetStateFlags::VISITED));
}

#[test]
fn caption_and_symbol_share_theme_ink_in_every_state() {
    for theme in [Theme::light(), Theme::dark(), Theme::light().with_accent(AccentColor::TEAL)] {
        let link = LinkButton::new_with_label(URI, Some("Project website")).unwrap();
        OwnedWidget::new(link.clone()).show_all().unwrap();
        let engine = StyleEngine::new(theme);
        let caption = link.button().caption_label().unwrap();
        let icon = link.button().image().unwrap();
        let contexts = [link.widget(), caption.widget(), &icon.widget()].map(|w| {
            let ctx = w.get_style_context().unwrap();
            engine.bind_context(&ctx);
            ctx
        });
        let ink = || {
            let colors = contexts.each_ref().map(|c| c.get_color(c.get_state()).unwrap());
            assert_eq!(colors[0], colors[1]);
            assert_eq!(colors[1], colors[2]);
            colors[0]
        };
        let normal = ink();
        link.set_visited(true).unwrap();
        assert_ne!(normal, ink());
        link.widget().set_state_flags(WidgetStateFlags::PRELIGHT, false).unwrap();
        let hover = ink();
        assert_ne!(normal, hover);
        link.widget().set_state_flags(WidgetStateFlags::ACTIVE, false).unwrap();
        assert_ne!(hover, ink());
        link.widget().set_sensitive(false).unwrap();
        assert_ne!(normal, ink());
    }
}

#[test]
fn narrow_layout_keeps_icon_visible_and_changes_direction() {
    use hex_toolkit::geometry::GdkRectangle;
    use hex_toolkit::widget_layout::WidgetLayoutDirection::{LeftToRight, RightToLeft};
    use hex_toolkit::TextEllipsizeMode;

    let link = LinkButton::new("https://example.org/a-long-link-that-cannot-fit").unwrap();
    OwnedWidget::new(link.clone()).show_all().unwrap();
    let caption = link.button().caption_label().unwrap();
    assert_eq!(caption.ellipsize(), TextEllipsizeMode::End);
    let rect = GdkRectangle { x: 8, y: 4, width: 126, height: 40 };
    let request = link.widget().get_preferred_width().unwrap();
    assert!(request.minimum <= rect.width && rect.width < request.natural);
    for dir in [LeftToRight, RightToLeft] {
        link.widget().set_direction(Some(dir)).unwrap();
        link.widget().size_allocate(rect).unwrap();
        let label = caption.widget().allocation();
        let icon = link.button().image().unwrap().widget().allocation();
        assert!(icon.width >= 14 && icon.x >= rect.x && icon.x + icon.width <= rect.x + rect.width);
        assert!(label.width > 0 && label.x >= rect.x && label.x + label.width <= rect.x + rect.width);
        if dir == LeftToRight {
            assert!(label.x + label.width < icon.x);
        } else {
            assert!(icon.x + icon.width < label.x);
        }
    }
}

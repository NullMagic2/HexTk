use super::*;
use crate::gdk_desktop::{GdkDisplay, GdkScreen};
use crate::style_context::StyleEnvironment;
use crate::widget::Label;

#[test]
fn tab_gadgets_follow_the_screen_and_the_selected_page() {
    let book = Notebook::new();
    let page = |name: &str| {
        let content = Label::new(name);
        content.widget().show().unwrap();
        book.append_page(&OwnedWidget::new(content), &OwnedWidget::new(Label::new(name))).unwrap()
    };
    let first = page("one");
    let second = page("two");
    let display = GdkDisplay::new(":99").unwrap();
    let screen = GdkScreen::new(&display, 0, ":99.0").unwrap();
    let environment = StyleEnvironment::new();
    book.widget().get_style_context().unwrap().set_screen(Some(&screen), Some(&environment));
    book.gadget_boxes().unwrap();
    let style = |id| book.inner.nodes.pages.borrow().get(&id).unwrap().capture().unwrap().computed();
    let active = style(first);
    let inactive = style(second);
    assert!(inactive.background.to_pixel().red < active.background.to_pixel().red);
    assert!(!inactive.border_radii.is_right_angled());
    assert_ne!(inactive.border_radii.top_left, inactive.border_radii.bottom_left);
    book.set_current_page(1).unwrap();
    assert_eq!(style(second).background, active.background);
    assert_eq!(style(first).background, inactive.background);
}

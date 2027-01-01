use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::widget::Button;
use hex_toolkit::widget_object::{OwnedWidget, WidgetObject};
use hex_toolkit::window_group::WindowEnvironment;
use hex_toolkit::{HeaderBar, OffscreenWindow, Window};

#[test]
fn hidpi_fractional_offscreen_render_and_csd_titlebar_work_at_100_to_200_percent() {
    let env = WindowEnvironment::new();
    let offscreen = OffscreenWindow::with_environment(&env).expect("create offscreen window");
    let button = Button::new("Windows Parity");
    button.widget().show_all().expect("show button");
    offscreen.add_child(&OwnedWidget::new(button)).expect("add button");
    offscreen.widget().show_all().expect("show offscreen");

    for (num, den) in [(1, 1), (5, 4), (3, 2), (7, 4), (2, 1)] {
        let scale = ScaleFactor::new(num, den).expect("valid fractional scale");
        offscreen.render_at_scale(scale).expect("render at fractional DPI scale");
        let pixbuf = offscreen.get_pixbuf().expect("pixbuf").expect("surface present");
        assert!(pixbuf.surface().dimensions().width() > 0);
        assert!(pixbuf.surface().dimensions().height() > 0);
    }

    let csd = Window::new();
    csd.set_title(Some("HexTk Win11 CSD")).expect("set title");
    let header = HeaderBar::new().expect("create HeaderBar");
    let _ = header.set_title(Some("HexTk Win11 CSD"));
    csd.set_titlebar(Some(&OwnedWidget::new(header)))
        .expect("install CSD HeaderBar");
    assert!(csd.snapshot().client_decorations_requested());
    assert_eq!(csd.snapshot().title.as_deref(), Some("HexTk Win11 CSD"));
}

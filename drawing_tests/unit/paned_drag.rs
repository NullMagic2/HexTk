use super::*;
use crate::frame_pacing::GdkFrameClock;

#[test]
fn separator_tracks_live_theme_without_changing_drag_area() {
    use crate::theme::{AccentColor, StyleEngine, Theme, ThemeColor};
    let mut custom = Theme::light().with_accent(AccentColor::from_hex(0x128539));
    custom.palette.borders.divider = ThemeColor::rgba(65, 32, 107, 63);
    for pane in [Paned::horizontal(), Paned::vertical()] {
        let engine = StyleEngine::new(Theme::light());
        engine.bind_context(&pane.widget().get_style_context().unwrap());
        let color = || pane.handle_style().unwrap().background.to_pixel();
        let light = Theme::light();
        let dark = Theme::dark();
        for (theme, expected) in [
            (&light, ThemeColor::rgb(198, 199, 204)),
            (&custom, custom.palette.borders.divider),
            (&dark, dark.palette.borders.divider),
        ] {
            engine.set_theme(theme.clone());
            assert_eq!(color(), expected.pixel());
            pane.inner.pointer.borrow_mut().prelit = true;
            assert_eq!(color(), theme.resolved_accent.hover.pixel());
            pane.inner.pointer.borrow_mut().panning = true;
            assert_eq!(color(), theme.resolved_accent.base.pixel());
            pane.inner.pointer.borrow_mut().panning = false;
            pane.inner.pointer.borrow_mut().prelit = false;
            assert_eq!(pane.handle_request(pane.orientation()).unwrap(), 1);
            let area = pane.handle_area(PixelRect::new(12, 12, 1, 1).unwrap()).unwrap();
            assert_eq!((area.width(), area.height()), (13, 13));
        }
    }
}

#[test]
fn drag_commits_the_latest_position_once_per_frame() {
    for pane in [Paned::horizontal(), Paned::vertical()] {
        let clock = GdkFrameClock::with_source(|| 0);
        pane.widget().show().unwrap();
        pane.widget().attach_frame_clock(&clock, None).unwrap();
        pane.set_position(30);
        pane.inner.pointer.borrow_mut().drag_offset = 3;
        for n in 34..=83 { pane.update_drag(n, n).unwrap(); }
        assert_eq!(pane.position(), 30);
        clock.drive_at(clock.next_wakeup_us().unwrap()).unwrap();
        assert_eq!(pane.position(), 80);
        assert!(pane.inner.pointer.borrow().pending_drag.is_none());
        pane.update_drag(100, 100).unwrap();
        pane.update_drag(83, 83).unwrap();
        clock.drive_at(clock.next_wakeup_us().unwrap()).unwrap();
        assert_eq!(pane.position(), 80);
    }
}

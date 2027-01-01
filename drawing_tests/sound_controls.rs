//! Regressions for the Sound gallery. Sample the point between the two old
//! rounded caps, where the empty track used to show through the accent.
use hex_toolkit::css::CssProvider;
use hex_toolkit::geometry::{PixelDimensions, PixelRect};
use hex_toolkit::{OffscreenWindow, OwnedWidget, Scale, ScaleFactor, Switch, WindowEnvironment};

#[test]
fn accent_meets_the_thumb_on_both_axes() {
    let provider = CssProvider::new();
    provider
        .load_from_data(
            "scale trough { background-color: #ffffff; border-radius: 999px; }
         scale highlight { background-color: #0066cc; border-radius: 999px; }
         scale slider { background-color: #ffffff; border: 1px solid #0066cc;
                        border-radius: 999px; min-width: 18px; min-height: 18px; }",
            600,
        )
        .unwrap();
    for vertical in [false, true] {
        let scale = if vertical {
            Scale::vertical_with_range(0., 100., 1.)
        } else {
            Scale::horizontal_with_range(0., 100., 1.)
        }
        .unwrap();
        scale.set_draw_value(false).unwrap();
        scale.set_value(67.).unwrap();
        scale
            .widget()
            .get_style_context()
            .unwrap()
            .add_provider(provider.stylesheet());
        let win = OffscreenWindow::with_environment(&WindowEnvironment::new()).unwrap();
        let child = OwnedWidget::new(scale.clone());
        child.show_all().unwrap();
        win.set_child(Some(&child)).unwrap();
        let dims = if vertical {
            PixelDimensions::new(32, 200)
        } else {
            PixelDimensions::new(200, 32)
        }
        .unwrap();
        for inverted in [false, true] {
            scale.set_inverted(inverted);
            for density in [1, 2] {
                win.render_at_scale(ScaleFactor::new(density, 1).unwrap())
                    .unwrap();
                win.render_at_size(dims).unwrap();
                let image = win.get_pixbuf().unwrap().unwrap();
                let sample = |along: u32, cross: u32| {
                    let x = if inverted {
                        200 * density - 1 - along * density
                    } else {
                        along * density
                    };
                    let y = cross * density;
                    let (x, y) = if vertical { (y, x) } else { (x, y) };
                    image.surface().pixel(x, y).unwrap()
                };
                // Centre at 134, radius 10. Check both edges of the join.
                let blue = sample(40, 16);
                let empty = sample(165, 16);
                assert!(blue.blue > blue.red && empty.red > 240);
                for cross in [6, 25] {
                    assert_eq!(
                        sample(129, cross),
                        blue,
                        "vertical={vertical} inverted={inverted} density={density} cross={cross}"
                    );
                    assert_eq!(sample(139, cross), empty);
                }
                assert_eq!(sample(134, 16), empty, "thumb centre must remain white");
            }
        }
    }
}

#[test]
fn switch_handle_stays_round_and_follows_the_padded_track() {
    let mut state = Switch::new().snapshot();
    for (width, height) in [(58, 28), (72, 24), (40, 26)] {
        let bounds = PixelRect::new(2, 2, width, height).unwrap();
        for position in [0., 0.5, 1.] {
            state.handle_position = position;
            let thumb = state.handle_bounds(bounds).unwrap();
            assert_eq!(thumb.width(), thumb.height());
            assert_eq!(thumb.height(), height.min(width / 2));
            assert_eq!(thumb.y() - bounds.y(), bounds.bottom() - thumb.bottom());
            assert_eq!(
                thumb.x() - bounds.x(),
                (position * f64::from(width - thumb.width())).round() as i64
            );
        }
    }
}

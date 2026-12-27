//! Module: hex_toolkit.tests.regression_fixes
//! Purpose: Regression tests for Window::key_table RefCell borrow panic and raster allocation damage.
//! Created: 2026-12-25
//! Architecture: Verifies first keypress activation on a fresh Window rebuilds key_table without
//! RefCell borrow conflicts, and verifies shrinking a no-window child widget inside a WidgetBox
//! on a raster toplevel repaints its vacated previous clip region cleanly with zero stale pixels.

#![deny(unsafe_code)]

use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions, PixelRect};
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::widget::{WidgetClass, WidgetDraw, WidgetDrawContext, WidgetState};
use hex_toolkit::widget_layout::WidgetAxisSize;
use hex_toolkit::widget_object::{OwnedWidget, WidgetObject};
use hex_toolkit::window_group::WindowEnvironment;
use hex_toolkit::{BoxOrientation, GdkFrameClock, OffscreenWindow, WidgetBox, Window};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

#[test]
fn window_first_keypress_rebuilds_key_table_without_refcell_panic() {
    let window = Window::new();
    let mut event = GdkEvent::new(GdkEventType::KeyPress);
    event
        .set_payload(GdkEventPayload::Key {
            time: 1,
            state: 0,
            keyval: u32::from(b'a'),
            hardware_keycode: 38,
            group: 0,
            is_modifier: false,
            text: b"a".to_vec(),
        })
        .expect("set key payload");

    // First keypress hits key_table() while cache is None and invokes rebuild_key_table().
    let activated = window
        .activate_key(&event)
        .expect("first keypress must not panic on RefCell borrow");
    assert!(!activated);

    // Second keypress hits warm cache cleanly as well.
    let activated_again = window
        .activate_key(&event)
        .expect("cached keypress must succeed");
    assert!(!activated_again);
}

struct ResizablePillClass {
    color: RgbaPixel,
    width: Rc<Cell<i32>>,
}

impl WidgetClass for ResizablePillClass {
    fn can_draw_directly(&self) -> bool {
        true
    }

    fn get_preferred_width(&self, _: &WidgetState) -> WidgetAxisSize {
        let w = self.width.get();
        WidgetAxisSize {
            minimum: w,
            natural: w,
        }
    }

    fn get_preferred_height(&self, _: &WidgetState) -> WidgetAxisSize {
        WidgetAxisSize {
            minimum: 40,
            natural: 40,
        }
    }

    fn draw(&self, draw: &WidgetDraw) -> bool {
        let alloc = draw.widget.allocation();
        if alloc.width > 0
            && alloc.height > 0
            && let Ok(rect) = PixelRect::new(
                i64::from(alloc.x),
                i64::from(alloc.y),
                alloc.width as u32,
                alloc.height as u32,
            )
        {
            let _ = draw.context.fill(rect, self.color);
        }
        true
    }
}

#[test]
fn shrinking_no_window_child_in_raster_toplevel_repaints_vacated_prev_clip() {
    let env = WindowEnvironment::new();
    let offscreen = OffscreenWindow::with_environment(&env).expect("create offscreen window");
    let bg = RgbaPixel::new(20, 30, 40, 255);
    let pill_color = RgbaPixel::new(220, 50, 60, 255);

    let pill_width = Rc::new(Cell::new(160));
    let pill = WidgetState::with_class(Rc::new(ResizablePillClass {
        color: pill_color,
        width: pill_width.clone(),
    }));
    pill.set_has_window(false).unwrap();
    pill.set_visible(true).unwrap();

    let bar = WidgetBox::new(BoxOrientation::Horizontal, 0);
    let _bg_handler = bar.widget().connect_draw(move |draw| {
        let _ = draw.context.fill(draw.context.clip, bg);
        false
    });
    bar.pack_start(OwnedWidget::new(pill.clone()), false, false, 0)
        .unwrap();
    bar.widget().show_all().unwrap();
    offscreen.add_child(&OwnedWidget::new(bar)).unwrap();
    offscreen.widget().show_all().unwrap();

    let dims = PixelDimensions::new(200, 40).unwrap();
    offscreen.render_at_size(dims).unwrap();

    let backing = Rc::new(RefCell::new(
        CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap(),
    ));
    let clock = GdkFrameClock::new();
    let draw_ctx = WidgetDrawContext::new(backing.clone(), dims.bounds()).with_direct_surface(true);
    offscreen
        .widget()
        .attach_frame_clock(&clock, Some(draw_ctx))
        .expect("attach raster frame clock");

    assert!(pill.get_realized(), "pill must be realized");
    assert!(pill.get_mapped(), "pill must be mapped");
    assert!(pill.get_window().is_none(), "pill is a no-window child");

    // Initial full paint with wide 160 px pill.
    offscreen.widget().queue_draw().unwrap();
    assert!(clock.drive_at(1_000).unwrap(), "initial paint must run");
    assert_eq!(backing.borrow().pixel(140, 20), Some(pill_color));
    assert_eq!(backing.borrow().pixel(180, 20), Some(bg));

    // Shrink ONLY the no-window pill from 160 px to 80 px without queuing full toplevel draw.
    pill_width.set(80);
    pill.size_allocate_with_baseline(
        GdkRectangle {
            x: 0,
            y: 0,
            width: 80,
            height: 40,
        },
        -1,
    )
    .unwrap();

    // Drive partial paint pass: vacated [80..160) must be repainted to background, not stale pill!
    assert!(clock.drive_at(20_000).unwrap(), "partial paint must run");
    assert_eq!(backing.borrow().pixel(40, 20), Some(pill_color));
    assert_eq!(
        backing.borrow().pixel(140, 20),
        Some(bg),
        "vacated prev_clip region [80..160) must be repainted instead of leaving stale pixels"
    );
}

#[test]
fn all_four_rounded_window_corners_resolve_css_and_produce_transparent_cuts() {
    let window = Window::new();
    let bar = hex_toolkit::HeaderBar::new().expect("create headerbar");
    bar.widget().set_visible(true).unwrap();
    window.set_titlebar(Some(&OwnedWidget::new(bar))).unwrap();

    // Default CSD titled window rounds all four corners, not just the top two.
    let csd_radii = window.corner_radii(400, 300);
    assert!(
        csd_radii.iter().all(|&r| r >= 8.0),
        "all 4 CSD corners must be rounded, got {csd_radii:?}"
    );

    // Explicit set_rounded_corners(true) resolves to the unified 20 px base window corner radius.
    window.set_rounded_corners(true);
    let rounded_radii = window.corner_radii(400, 300);
    assert_eq!(rounded_radii, [20.0, 20.0, 20.0, 20.0]);

    // Larger CSS border-radius on window must override the smaller fallback across all 4 corners.
    let css = hex_toolkit::css::CssProvider::new();
    css.load_from_data("window { border-radius: 24px; }", 1000)
        .expect("load window css");
    window
        .widget()
        .get_style_context()
        .unwrap()
        .add_provider(css.stylesheet());
    let css_radii = window.corner_radii(400, 300);
    assert_eq!(css_radii, [24.0, 24.0, 24.0, 24.0]);

    // Undecorated window with set_rounded_corners(true) keeps all four rounded corners.
    let _ = window.set_decorated(false);
    assert_eq!(window.corner_radii(400, 300), [24.0, 24.0, 24.0, 24.0]);

    // Corner cuts must cover all four outer corner pixels (TL, TR, BR, BL).
    let cuts = hex_toolkit::gdk_window::rounded_corner_cuts(100, 80, [14.0; 4]);
    let covers = |x: i64, y: i64| {
        cuts.iter()
            .any(|r| x >= r.x() && x < r.right() && y >= r.y() && y < r.bottom())
    };
    assert!(covers(0, 0), "top-left corner must be cut transparent");
    assert!(covers(99, 0), "top-right corner must be cut transparent");
    assert!(covers(99, 79), "bottom-right corner must be cut transparent");
    assert!(covers(0, 79), "bottom-left corner must be cut transparent");
    assert!(!covers(50, 40), "window interior must never be cut");
}

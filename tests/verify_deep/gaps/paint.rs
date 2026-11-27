//! Module: hex_toolkit.tests.verify_deep.gaps.paint
//! Purpose: Verify GTK 3.24 painting of a plain native toplevel under Xvfb: gtk_window_draw
//! paints the window's CSS background and chains to GtkContainer's draw for its child on the
//! map expose, queue_draw repaints through the frame clock, and the d01 key helper keeps a
//! held pointer button held.
//! Created: 2026-11-21
//! Architecture: Scenes are real Xvfb toplevels from the d01 harness. Pixels are read back
//! from the server without invalidating any GdkWindow, so only the toolkit's own expose and
//! frame-clock paths can put them there. Expectations follow a C probe of GTK 3.24.52.

use crate::deep_d01_harness::{
    PRIMARY_BUTTON, QUIET_PERIOD, SETTLE_DEADLINE, Scene, named_event_box, xdotool,
};
use crate::fixture::{NameLog, on_scenario_stack};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::css::CssStylesheet;
use hex_toolkit::gdk_event::GDK_BUTTON1_MASK;
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::style_context::STYLE_PROVIDER_PRIORITY_APPLICATION;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::widget::{WidgetEventKind, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::x11::X11WindowGeometry;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const CONTENT_WIDTH: i32 = 80;
const CONTENT_HEIGHT: i32 = 60;
/// The child's draw handler fills only this top-left part of its allocation.
const PAINTED_WIDTH: i32 = 40;
const PAINTED_HEIGHT: i32 = 30;
const INSIDE_PAINT: (i32, i32) = (10, 10);
const OUTSIDE_PAINT: (i32, i32) = (70, 50);
const WINDOW_CSS: &str = "window { background-color: #00ff00; background-image: none; }";
const RED: [u8; 3] = [0xff, 0, 0];
const GREEN: [u8; 3] = [0, 0xff, 0];
const BLUE: [u8; 3] = [0, 0, 0xff];
const PAINT_COLORS: [RgbaPixel; 2] = [
    RgbaPixel {
        red: 0xff,
        green: 0,
        blue: 0,
        alpha: 0xff,
    },
    RgbaPixel {
        red: 0,
        green: 0,
        blue: 0xff,
        alpha: 0xff,
    },
];
const BOX_NAME: &str = "held";
const BOX_SIZE: i32 = 60;
const PLAIN_KEY: &str = "a";
/// GDK_SHIFT_MASK, the core Shift bit of an event state.
const SHIFT_MASK: u32 = 1;

fn add_css(widget: &WidgetState, css: &str) {
    let sheet = CssStylesheet::parse(css, STYLE_PROVIDER_PRIORITY_APPLICATION).unwrap();
    widget
        .get_style_context()
        .unwrap()
        .add_provider(Arc::new(sheet));
}

/// The toplevel's current server image; nothing is invalidated or processed first.
fn server_image(scene: &Scene) -> CpuSurface {
    let window = scene.toplevel().get_window().unwrap();
    let allocation = scene.toplevel().allocation();
    let whole = X11WindowGeometry {
        x: 0,
        y: 0,
        width: allocation.width as u16,
        height: allocation.height as u16,
    };
    scene
        .runtime
        .context()
        .wait_future(window.read_image(whole), SETTLE_DEADLINE)
        .expect("native read finishes")
        .unwrap()
}

fn rgb_at(scene: &Scene, point: (i32, i32)) -> [u8; 3] {
    let pixel = server_image(scene)
        .pixel(point.0 as u32, point.1 as u32)
        .unwrap();
    [pixel.red, pixel.green, pixel.blue]
}

/// A windowless box, the toplevel's direct child, whose draw handler fills its top-left part
/// with the colour selected by the shared index and counts its draws.
struct PaintedChild {
    content: WidgetBox,
    color: Rc<Cell<usize>>,
    draws: Rc<Cell<usize>>,
}

impl PaintedChild {
    fn new() -> Self {
        let content = WidgetBox::new(BoxOrientation::Vertical, 0);
        let widget = content.widget();
        widget
            .set_size_request(CONTENT_WIDTH, CONTENT_HEIGHT)
            .unwrap();
        let color = Rc::new(Cell::new(0));
        let draws = Rc::new(Cell::new(0));
        let (selected, counter) = (color.clone(), draws.clone());
        widget
            .connect_draw(move |draw| {
                counter.set(counter.get() + 1);
                let allocation = draw.widget.allocation();
                let rect = PixelRect::new(
                    i64::from(allocation.x),
                    i64::from(allocation.y),
                    PAINTED_WIDTH as u32,
                    PAINTED_HEIGHT as u32,
                )
                .unwrap();
                draw.context
                    .fill(rect, PAINT_COLORS[selected.get()])
                    .unwrap();
                false
            })
            .unwrap();
        Self {
            content,
            color,
            draws,
        }
    }

    fn open(&self) -> Scene {
        let scene = Scene::open(&OwnedWidget::new(self.content.clone()));
        assert!(
            !self.content.widget().get_has_window(),
            "the child draws into the toplevel's own window"
        );
        scene
    }
}

#[test]
fn a_mapped_toplevel_paints_its_css_background_and_its_direct_child() {
    on_scenario_stack(|| {
        let child = PaintedChild::new();
        let scene = child.open();
        add_css(&scene.toplevel(), WINDOW_CSS);
        assert!(
            scene.settle_until(|| rgb_at(&scene, INSIDE_PAINT) == RED),
            "gtk_window_draw chains up to GtkContainer's draw for the child: {:?}, {} draws",
            rgb_at(&scene, INSIDE_PAINT),
            child.draws.get()
        );
        assert!(
            scene.settle_until(|| rgb_at(&scene, OUTSIDE_PAINT) == GREEN),
            "the window's CSS background shows where the child paints nothing: {:?}",
            rgb_at(&scene, OUTSIDE_PAINT)
        );
        assert!(child.draws.get() >= 1);
        assert_eq!(
            rgb_at(&scene, INSIDE_PAINT),
            RED,
            "the child paints over the background"
        );
    });
}

#[test]
fn queue_draw_on_a_natively_mapped_child_repaints_it() {
    on_scenario_stack(|| {
        let child = PaintedChild::new();
        let scene = child.open();
        assert!(scene.settle_until(|| rgb_at(&scene, INSIDE_PAINT) == RED));
        let before = child.draws.get();
        child.color.set(1);
        child.content.widget().queue_draw().unwrap();
        assert!(
            scene.settle_until(|| rgb_at(&scene, INSIDE_PAINT) == BLUE),
            "the frame clock repaints the queued widget: {:?}, draws {} -> {}",
            rgb_at(&scene, INSIDE_PAINT),
            before,
            child.draws.get()
        );
        assert!(child.draws.get() > before);
    });
}

#[test]
fn an_app_paintable_toplevel_skips_its_css_background() {
    on_scenario_stack(|| {
        let child = PaintedChild::new();
        let scene = child.open();
        add_css(&scene.toplevel(), WINDOW_CSS);
        assert!(scene.settle_until(|| rgb_at(&scene, OUTSIDE_PAINT) == GREEN));
        let toplevel = scene.toplevel();
        toplevel.set_app_paintable(true).unwrap();
        let before = child.draws.get();
        toplevel.queue_draw().unwrap();
        assert!(
            scene.settle_until(|| child.draws.get() > before),
            "queue_draw on the toplevel repaints its child"
        );
        assert!(
            scene.settle_until(|| rgb_at(&scene, OUTSIDE_PAINT) != GREEN),
            "gtk_window_draw renders no background for an app-paintable window"
        );
        assert_eq!(rgb_at(&scene, INSIDE_PAINT), RED, "the child still paints");
    });
}

#[test]
fn a_key_sent_through_the_scene_keeps_a_held_button_held_and_lifts_held_shift() {
    on_scenario_stack(|| {
        let target = named_event_box(BOX_NAME, BOX_SIZE, BOX_SIZE);
        let scene = Scene::open(&OwnedWidget::new(target.clone()));
        scene.focus_native();
        let log = NameLog::default();
        let sink = log.clone();
        target
            .widget()
            .connect_specific_event(WidgetEventKind::ButtonRelease, move |_| {
                sink.push("release");
                false
            })
            .unwrap();
        let states = Rc::new(RefCell::new(Vec::new()));
        let sink = states.clone();
        scene
            .toplevel()
            .connect_specific_event(WidgetEventKind::KeyPress, move |event| {
                sink.borrow_mut()
                    .push(event.event.get_state().unwrap_or_default());
                false
            })
            .unwrap();
        let pointer = scene.pointer();
        let toplevel = scene.toplevel().get_window().unwrap();
        let mask = || {
            scene
                .runtime
                .context()
                .wait_future(pointer.query_state(&toplevel), SETTLE_DEADLINE)
                .expect("pointer query finishes")
                .expect("pointer query succeeds")
                .modifiers
        };
        scene.press_at(scene.center_of(&target.widget()), PRIMARY_BUTTON);
        assert!(
            scene.settle_until(|| mask() & GDK_BUTTON1_MASK != 0),
            "the press holds button 1"
        );
        scene.key(PLAIN_KEY);
        assert!(scene.settle_until(|| !states.borrow().is_empty()));
        assert_ne!(
            states.borrow()[0] & GDK_BUTTON1_MASK,
            0,
            "the key event sees button 1 held"
        );
        xdotool(&["keydown", "shift"]);
        scene.key(PLAIN_KEY);
        assert!(scene.settle_until(|| states.borrow().len() >= 2));
        assert_eq!(
            states.borrow()[1] & (SHIFT_MASK | GDK_BUTTON1_MASK),
            GDK_BUTTON1_MASK,
            "held Shift is lifted around the key, the button is not"
        );
        assert_ne!(mask() & SHIFT_MASK, 0, "Shift is held again afterwards");
        xdotool(&["keyup", "shift"]);
        scene.settle_for(QUIET_PERIOD);
        assert_ne!(mask() & GDK_BUTTON1_MASK, 0, "the keys leave button 1 held");
        assert_eq!(log.len(), 0, "no release reached the widget");
        scene.release(PRIMARY_BUTTON);
        assert!(scene.settle_until(|| log.len() == 1));
    });
}

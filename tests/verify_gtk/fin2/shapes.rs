//! Module: hex_toolkit.tests.verify_gtk.fin2.shapes
//! Purpose: Check gtk_widget_input_shape_combine_region with the bounding shape through a widget
//! window's life (stored before realize, cleared, set while mapped, unrealized and realized
//! again, an empty region, destroyed) against GTK 3.24.
//! Created: 2026-12-02
//! Architecture: Rows come from the s06 copy of native3.out (V/probes/gtk3-s01/native3.c): the
//! probe prints the server's bounding flag (XShapeQueryExtents) and the count of input
//! rectangles (XShapeGetRectangles ShapeInput) of the event box's own window; HexTk reads the
//! same through GdkWindow::is_shaped and GdkWindow::shape_rectangles.

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::wait;
use crate::gtk_s06_support::Closer;
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::event_box::EventBox;
use hex_toolkit::gdk_window::GdkWindowRegion;
use hex_toolkit::geometry::PixelRect;
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::x11::X11ShapeKind;
use std::time::Duration;

const TABLE: &str = include_str!("../s06/probes/native3.out");
const KEY_FIELDS: usize = 2;
const SETTLE: Duration = Duration::from_millis(30);
const BOX_WIDTH: i32 = 60;
const BOX_HEIGHT: i32 = 50;
/// Terminal destroy: a destroyed widget refuses a new shape (GTK's disposed widget stores it
/// with criticals and has no window either).
const DESTROYED_SET: &str = "refused";

fn region() -> GdkWindowRegion {
    GdkWindowRegion::new([PixelRect::new(0, 0, 50, 40).unwrap()])
}

/// The probe's shapes(): "unrealized", or the bounding flag and the input rectangle count.
fn shapes(scene: &Scene, widget: &WidgetState) -> String {
    let Some(window) = widget.get_window().filter(|_| widget.get_realized()) else {
        return "unrealized".to_owned();
    };
    scene.settle_for(SETTLE);
    let bounding = wait(scene, window.is_shaped()).expect("the shape query answers");
    let input = wait(scene, window.shape_rectangles(X11ShapeKind::Input))
        .expect("the input rectangles answer");
    format!("bounding={} input={}", u8::from(bounding), input.len())
}

fn shape_of(row: &str) -> &str {
    row.split('|').next().unwrap_or_default()
}

#[test]
fn input_and_bounding_shapes_follow_the_widget_window_through_its_life_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("widget input and bounding shapes");
        let window = scene.window();
        let event_box = EventBox::new();
        let widget = event_box.widget();
        widget.set_size_request(BOX_WIDTH, BOX_HEIGHT).unwrap();
        window
            .set_child(Some(&OwnedWidget::new(event_box.clone())))
            .unwrap();
        widget.show().unwrap();
        let full = region();
        let mut row = |key: &str, got: String| {
            let want = shape_of(table.want(&format!("shape|{key}"))).to_owned();
            sweep.check(key, "shape", got, want);
        };
        widget.shape_combine_region(Some(&full)).unwrap();
        widget.input_shape_combine_region(Some(&full)).unwrap();
        row("before realize", shapes(&scene, &widget));
        window.widget().show().unwrap();
        assert!(scene.settle_until(|| widget.get_mapped()), "the box maps");
        row("realized from stored", shapes(&scene, &widget));
        widget.shape_combine_region(None).unwrap();
        row("bounding cleared", shapes(&scene, &widget));
        widget.input_shape_combine_region(None).unwrap();
        row("input cleared", shapes(&scene, &widget));
        widget.shape_combine_region(Some(&full)).unwrap();
        widget.input_shape_combine_region(Some(&full)).unwrap();
        row("mapped set", shapes(&scene, &widget));
        window.widget().hide().unwrap();
        let _ = wait(&scene, window.widget().unrealize());
        scene.settle_for(SETTLE);
        row("unrealized", shapes(&scene, &widget));
        window.widget().show().unwrap();
        assert!(
            scene.settle_until(|| widget.get_mapped()),
            "the box maps again"
        );
        row("realized again", shapes(&scene, &widget));
        let empty = GdkWindowRegion::new(Vec::<PixelRect>::new());
        widget.shape_combine_region(Some(&empty)).unwrap();
        widget.input_shape_combine_region(Some(&empty)).unwrap();
        row("empty region", shapes(&scene, &widget));
        widget.shape_combine_region(None).unwrap();
        widget.input_shape_combine_region(None).unwrap();
        widget.destroy();
        row("destroyed", shapes(&scene, &widget));
        let refused = widget.shape_combine_region(Some(&full)).is_err()
            && widget.input_shape_combine_region(None).is_err();
        let _ = table.want("shape|destroyed set");
        sweep.check(
            "destroyed set",
            "named",
            if refused { "refused" } else { "taken" },
            DESTROYED_SET,
        );
        window.widget().destroy();
        sweep.finish();
    });
}

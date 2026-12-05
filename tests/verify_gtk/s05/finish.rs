//! Module: hex_toolkit.tests.verify_gtk.s05.finish
//! Purpose: Prove gtk_drag_finish from a drag-drop handler of a real XTEST drag between two event
//! boxes of one scene window: success, failure, success with delete, finish twice and the
//! destination destroyed first, against GTK 3.24 (the source's drag signals).
//! Created: 2026-12-01
//! Architecture: Rows come from probes/finish5.out (V/probes/gtk3-s05/finish5.c, one child per
//! case). The scene toplevel sits at the root origin of the runner's Xvfb; xdotool drags from
//! the source to the destination. Source and destination are this test's own widgets.

use crate::fixture::on_scenario_stack;
use crate::gtk_s04_support::Closer;
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::event_box::EventBox;
use hex_toolkit::gdk_drag::{GdkDragAction, GdkDragActions, drag_finish};
use hex_toolkit::selection_data::{SelectionTargetEntry, SelectionTargetFlags};
use hex_toolkit::widget::{WidgetDragDataContext, WidgetDragDefaults, WidgetState};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/finish5.out");
/// GTK_DEST_DEFAULT_MOTION | GTK_DEST_DEFAULT_HIGHLIGHT: drops are left to the handler.
const MOTION_AND_HIGHLIGHT: u8 = 0b011;
const SIDE_W: i32 = 100;
const SIDE_H: i32 = 60;
const STEP: Duration = Duration::from_millis(60);
const AFTER_DROP: Duration = Duration::from_millis(500);
const CASES: [&str; 5] = [
    "success",
    "failure",
    "success delete",
    "twice",
    "destination destroyed",
];

fn xdotool(arguments: &[&str]) {
    let status = std::process::Command::new("xdotool")
        .args(arguments)
        .status()
        .expect("run xdotool on the runner's Xvfb");
    assert!(status.success(), "xdotool {arguments:?} failed");
}

type Log = Rc<RefCell<Vec<String>>>;

fn push(log: &Log, entry: &str) {
    log.borrow_mut().push(entry.to_owned());
}

fn center(widget: &WidgetState) -> (i32, i32) {
    let a = widget.allocation();
    (a.x.max(0) + a.width / 2, a.y.max(0) + a.height / 2)
}

fn run_case(scene: &Scene, case: usize) -> String {
    let window = scene.window();
    window.set_default_size(SIDE_W, 2 * SIDE_H).unwrap();
    let column = WidgetBox::new(BoxOrientation::Vertical, 0);
    let source = EventBox::new();
    let dest = EventBox::new();
    for b in [&source, &dest] {
        b.widget().set_size_request(SIDE_W, SIDE_H).unwrap();
        b.widget().show().unwrap();
        column
            .pack_start(OwnedWidget::new(b.clone()), false, false, 0)
            .unwrap();
    }
    column.widget().show().unwrap();
    window
        .set_child(Some(&OwnedWidget::new(column.clone())))
        .unwrap();
    let text =
        [SelectionTargetEntry::new("UTF8_STRING", SelectionTargetFlags::default(), 1).unwrap()];
    let src = source.widget();
    src.drag_source_set(
        hex_toolkit::gdk_event::GDK_BUTTON1_MASK,
        &text,
        GdkDragActions::new([GdkDragAction::Copy, GdkDragAction::Move]),
    )
    .unwrap();
    let action = if case == 2 {
        GdkDragAction::Move
    } else {
        GdkDragAction::Copy
    };
    dest.widget()
        .drag_dest_set(
            WidgetDragDefaults::new(MOTION_AND_HIGHLIGHT).unwrap(),
            Some(&text),
            GdkDragActions::new([action]),
        )
        .unwrap();
    let log: Log = Rc::default();
    let sink = log.clone();
    src.connect_drag_end(move |_| push(&sink, "drag-end"))
        .unwrap();
    let sink = log.clone();
    src.connect_drag_failed(false, move |f: &hex_toolkit::widget::WidgetDragFailure| {
        push(&sink, &format!("drag-failed({})", f.result as u32));
        false
    })
    .unwrap();
    let sink = log.clone();
    src.connect_drag_data_delete(move |_| push(&sink, "drag-data-delete"))
        .unwrap();
    let sink = log.clone();
    src.connect_drag_data_get(move |request| {
        push(&sink, "drag-data-get");
        if let Ok(mut data) = request.data() {
            let _ = data.set_text("t");
            let _ = request.set_data(data);
        }
    })
    .unwrap();
    let sink = log.clone();
    let context = scene.runtime().context();
    dest.widget()
        .connect_drag_drop(false, move |event| {
            push(&sink, "drop");
            let WidgetDragDataContext::Destination(drop) = &event.context else {
                return true;
            };
            // The drop's selection service is HexTk's handle for gtk_drag_finish; it is taken
            // before the destroy, since a destroyed widget no longer reaches its toplevel.
            let Some(service) = event.widget.drop_selection_service(drop) else {
                push(&sink, "no-service");
                return true;
            };
            if case == 4 {
                event.widget.destroy();
            }
            let (drop, time) = (drop.clone(), event.time);
            let (success, delete) = match case {
                1 => (false, false),
                2 => (true, true),
                _ => (true, false),
            };
            let twice = case == 3;
            context.spawn_local(async move {
                let _ = drag_finish(&drop, &service, success, delete, time).await;
                if twice {
                    let _ = drag_finish(&drop, &service, success, delete, time).await;
                }
            });
            true
        })
        .unwrap();
    window.widget().show().unwrap();
    assert!(scene.settle_until(|| dest.widget().get_mapped()));
    scene.settle_for(Duration::from_millis(200));
    let (sx, sy) = center(&src);
    let (dx, dy) = center(&dest.widget());
    xdotool(&["mousemove", &sx.to_string(), &sy.to_string()]);
    scene.settle_for(STEP);
    xdotool(&["mousedown", "1"]);
    scene.settle_for(STEP);
    for i in 1..=8 {
        let (x, y) = (sx + (dx - sx) * i / 8, sy + (dy - sy) * i / 8);
        xdotool(&["mousemove", &x.to_string(), &y.to_string()]);
        scene.settle_for(STEP);
    }
    scene.settle_for(Duration::from_millis(100));
    xdotool(&["mouseup", "1"]);
    scene.settle_for(AFTER_DROP);
    window.widget().destroy();
    scene.settle_for(Duration::from_millis(300));
    let rows = std::mem::take(&mut *log.borrow_mut());
    if rows.is_empty() {
        "-".to_owned()
    } else {
        rows.join(",")
    }
}

#[test]
fn drag_finish_from_a_drop_handler_ends_the_source_drag_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let table = ProbeTable::parse(TABLE, 2);
        let mut sweep = Sweep::new("drag_finish");
        for (index, case) in CASES.iter().enumerate() {
            let got = run_case(&scene, index);
            let key = format!("finish|{case}");
            sweep.check(&key, "probe", got, table.want(&key).to_owned());
        }
        sweep.finish();
    });
}

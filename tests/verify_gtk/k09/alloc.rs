//! Module: hex_toolkit.tests.verify_gtk.k09.alloc
//! Purpose: Prove the allocations the layout containers give fixed-size children (no text, no
//! theme borders) inside the 100x80 scene toplevel match GTK 3.24's.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/alloc.out (V/probes/gtk-k09/alloc.c): per case, each
//! child's x,y,w,h as GTK reports it (relative to the child's parent window: a paned pane and
//! an overlay child sit in their own child window at 0,0). Only geometry both toolkits compute
//! identically is compared; text is left out (HexTk's fixture font is 16 px high, GTK's 17).

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::Log;
use crate::gtk_k09_support::{KEY_FIELDS, kid};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::alignment::Alignment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::fixed::Fixed;
use hex_toolkit::grid::{Grid, GridAttachment};
use hex_toolkit::overlay::Overlay;
use hex_toolkit::paned::Paned;
use hex_toolkit::stack::Stack;
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_layout::{WidgetAlignment, WidgetLayoutAxis};
use hex_toolkit::widget_object::OwnedWidget;
use std::time::Duration;

const TABLE: &str = include_str!("probes/alloc.out");
const SETTLE: Duration = Duration::from_millis(150);

fn sized(name: &'static str, width: i32, height: i32, log: &Log) -> OwnedWidget {
    let k = kid(name, log);
    k.widget_state().set_size_request(width, height).unwrap();
    k
}

fn rects(kids: &[&OwnedWidget]) -> String {
    kids.iter()
        .map(|k| {
            let w = k.widget_state();
            let a = w.allocation();
            format!("{}:{},{},{},{}", w.get_name(), a.x, a.y, a.width, a.height)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn check(
    scene: &Scene,
    sweep: &mut Sweep,
    table: &ProbeTable,
    case: &str,
    owned: &OwnedWidget,
    kids: &[&OwnedWidget],
) {
    let _placed = scene.place(owned, Phase::Mapped);
    scene.settle_for(SETTLE);
    let got = rects(kids);
    sweep.check(
        case,
        "alloc",
        got.as_str(),
        table.want(&format!("alloc|{case}")),
    );
}

#[test]
fn box_grid_and_fixed_allocate_fixed_size_children_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("box, grid and fixed allocation");
        let log = Log::default();

        let b = WidgetBox::new(BoxOrientation::Horizontal, 4);
        let (a, bb) = (sized("a", 10, 10, &log), sized("b", 20, 10, &log));
        b.pack_start(a.clone(), false, false, 0).unwrap();
        b.pack_start(bb.clone(), false, false, 0).unwrap();
        check(
            &scene,
            &mut sweep,
            &table,
            "box spacing",
            &OwnedWidget::new(b),
            &[&a, &bb],
        );

        let b = WidgetBox::new(BoxOrientation::Horizontal, 0);
        b.set_homogeneous(true).unwrap();
        let (a, bb) = (sized("a", 10, 10, &log), sized("b", 20, 10, &log));
        b.pack_start(a.clone(), false, true, 0).unwrap();
        b.pack_start(bb.clone(), false, true, 0).unwrap();
        check(
            &scene,
            &mut sweep,
            &table,
            "box homogeneous",
            &OwnedWidget::new(b),
            &[&a, &bb],
        );

        let b = WidgetBox::new(BoxOrientation::Horizontal, 2);
        let (a, bb, c) = (
            sized("a", 10, 10, &log),
            sized("b", 20, 10, &log),
            sized("c", 15, 10, &log),
        );
        b.pack_start(a.clone(), true, false, 3).unwrap();
        b.pack_end(bb.clone(), false, true, 5).unwrap();
        b.pack_start(c.clone(), true, true, 0).unwrap();
        let case = "box expand fill padding pack-end";
        check(
            &scene,
            &mut sweep,
            &table,
            case,
            &OwnedWidget::new(b),
            &[&a, &bb, &c],
        );

        let b = WidgetBox::new(BoxOrientation::Vertical, 0);
        let (a, bb, c) = (
            sized("a", 10, 10, &log),
            sized("b", 20, 12, &log),
            sized("c", 15, 8, &log),
        );
        b.pack_start(a.clone(), false, false, 0).unwrap();
        b.pack_end(bb.clone(), false, false, 0).unwrap();
        b.set_center_widget(Some(&c)).unwrap();
        check(
            &scene,
            &mut sweep,
            &table,
            "vbox center widget",
            &OwnedWidget::new(b),
            &[&a, &bb, &c],
        );

        let g = Grid::new();
        g.set_row_spacing(2).unwrap();
        g.set_column_spacing(3).unwrap();
        let (a, bb, c) = (
            sized("a", 10, 10, &log),
            sized("b", 20, 15, &log),
            sized("c", 15, 5, &log),
        );
        g.attach_object(a.clone(), GridAttachment::new(0, 0, 1, 1).unwrap())
            .unwrap();
        g.attach_object(bb.clone(), GridAttachment::new(1, 0, 1, 1).unwrap())
            .unwrap();
        g.attach_object(c.clone(), GridAttachment::new(0, 1, 2, 1).unwrap())
            .unwrap();
        check(
            &scene,
            &mut sweep,
            &table,
            "grid spacing spans",
            &OwnedWidget::new(g),
            &[&a, &bb, &c],
        );

        let g = Grid::new();
        g.set_column_homogeneous(true);
        g.set_row_homogeneous(true);
        let (a, bb) = (sized("a", 10, 10, &log), sized("b", 30, 15, &log));
        g.attach_object(a.clone(), GridAttachment::new(0, 0, 1, 1).unwrap())
            .unwrap();
        g.attach_object(bb.clone(), GridAttachment::new(1, 1, 1, 1).unwrap())
            .unwrap();
        check(
            &scene,
            &mut sweep,
            &table,
            "grid homogeneous",
            &OwnedWidget::new(g),
            &[&a, &bb],
        );

        let f = Fixed::new();
        let (a, bb) = (sized("a", 10, 10, &log), sized("b", 20, 15, &log));
        f.put(&a, 5, 7).unwrap();
        f.put(&bb, 40, 30).unwrap();
        check(
            &scene,
            &mut sweep,
            &table,
            "fixed positions",
            &OwnedWidget::new(f),
            &[&a, &bb],
        );
        sweep.finish();
    });
}

#[test]
fn paned_alignment_overlay_and_stack_allocate_fixed_size_children_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("paned, alignment, overlay and stack allocation");
        let log = Log::default();

        let p = Paned::new(WidgetLayoutAxis::Horizontal);
        let (a, b) = (sized("a", 10, 10, &log), sized("b", 20, 10, &log));
        p.add_first(a.clone()).unwrap();
        p.add_second(b.clone()).unwrap();
        p.set_position(30).unwrap();
        // The second pane's width follows the theme's handle (Adwaita 1 px, fixture 0 px):
        // the first pane and the second pane's origin and height are compared.
        let owned = OwnedWidget::new(p);
        let _placed = scene.place(&owned, Phase::Mapped);
        scene.settle_for(SETTLE);
        let second = b.widget_state().allocation();
        let got = format!(
            "{} b:{},{},{}",
            rects(&[&a]),
            second.x,
            second.y,
            second.height
        );
        let gtk = table.want("alloc|paned position 30");
        let (first, rest) = gtk.split_once(" b:").unwrap();
        let fields: Vec<&str> = rest.split(',').collect();
        let want = format!("{first} b:{},{},{}", fields[0], fields[1], fields[3]);
        sweep.check("paned position 30", "alloc", got.as_str(), want.as_str());
        drop(_placed);

        let al = Alignment::new(1.0, 0.5, 0.0, 0.0).unwrap();
        al.set_padding(2, 3, 4, 5).unwrap();
        let a = sized("a", 10, 10, &log);
        al.set_child(Some(a.clone())).unwrap();
        check(
            &scene,
            &mut sweep,
            &table,
            "alignment end padding",
            &OwnedWidget::new(al),
            &[&a],
        );

        let o = Overlay::new();
        let (m, top) = (sized("m", 30, 20, &log), sized("o", 10, 10, &log));
        top.widget_state()
            .set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::End)
            .unwrap();
        top.widget_state()
            .set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Start)
            .unwrap();
        o.add(&m).unwrap();
        o.add_overlay(&top).unwrap();
        check(
            &scene,
            &mut sweep,
            &table,
            "overlay end start",
            &OwnedWidget::new(o),
            &[&m, &top],
        );

        let s = Stack::new();
        let (a, b) = (sized("a", 10, 10, &log), sized("b", 30, 20, &log));
        s.add_named(a.clone(), "a".to_owned()).unwrap();
        s.add_named(b.clone(), "b".to_owned()).unwrap();
        check(
            &scene,
            &mut sweep,
            &table,
            "stack visible",
            &OwnedWidget::new(s),
            &[&a],
        );
        sweep.finish();
    });
}

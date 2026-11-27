//! Module: hex_toolkit.tests.verify_gtk.k09.legacy
//! Purpose: Sweep the deprecated GtkHandleBox and GtkTable, GtkLayout and GtkSizeGroup members,
//! properties, guarded inputs, size-group allocation and constructors against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/legacy.out (V/probes/gtk-k09/legacy.c). Widget rows run
//! on a fresh widget placed in the phase and log notify and child-notify names; size groups are
//! not widgets and run once. Allocation rows pack two children with width requests 20 and 40
//! in a horizontal box: widths GTK and HexTk compute identically (no text involved). GTK's
//! disposed widgets keep taking writes; terminal destroy refuses them (named rows below).

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{Log, destroyed_or, refused};
use crate::gtk_k09_support::{KEY_FIELDS, b01, kid, public_kids, watch, wname};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::adjustment::Adjustment;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::fixed::{FixedChildId, LayoutCanvas};
use hex_toolkit::frame::FrameShadowType;
use hex_toolkit::grid::{GridChildId, Table, TablePacking, TableProperty, TableValue};
use hex_toolkit::handle_box::{HandleBox, HandleBoxPosition, HandleBoxProperty, HandleBoxValue};
use hex_toolkit::size_group::{SizeGroup, SizeGroupMode, SizeGroupRegistry};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_object::OwnedWidget;
use std::time::Duration;

const TABLE: &str = include_str!("probes/legacy.out");
const HANDLE_PROPS: [&str; 5] = [
    "handle-position",
    "shadow-type",
    "snap-edge",
    "snap-edge-set",
    "child-detached",
];
const TABLE_PROPS: [&str; 5] = [
    "n-rows",
    "n-columns",
    "row-spacing",
    "column-spacing",
    "homogeneous",
];
const LAYOUT_PROPS: [&str; 4] = ["width", "height", "hadjustment", "vadjustment"];
const SETTLE: Duration = Duration::from_millis(100);
/// GTK's disposed widgets keep taking writes and children; terminal destroy refuses them.
const DESTROYED_ROWS: [(&str, &str); 15] = [
    ("handle|set_handle_position", "0 2 -1 0 0 null|[]"),
    ("handle|set_shadow_type", "0 2 -1 0 0 null|[]"),
    ("handle|set_snap_edge", "0 2 -1 0 0 null|[]"),
    ("handle|set_snap_edge unset", "0 2 -1 0 0 null|[]"),
    ("handle|add", "0 2 -1 0 0 null|[]"),
    ("table|resize", "2 3 0 0 0 0 0 | -|[]"),
    ("table|set_homogeneous", "2 3 0 0 0 0 0 | -|[]"),
    ("table|set_row_spacings", "2 3 0 0 0 0 0 | -|[]"),
    ("table|set_col_spacings", "2 3 0 0 0 0 0 | -|[]"),
    ("table|set_row_spacing", "2 3 0 0 0 0 0 | -|[]"),
    ("table|set_col_spacing", "2 3 0 0 0 0 0 | -|[]"),
    ("table|attach", "2 3 0 0 0 0 0 | -|[]"),
    ("table|attach_defaults", "2 3 0 0 0 0 0 | -|[]"),
    ("layout|set_size", "100 100 null adj | - ||[]"),
    ("layout|put", "100 100 null adj | - ||[]"),
];
/// A destroyed layout refuses adjustment writes (GTK's disposed one takes them).
const DESTROYED_LAYOUT: [(&str, &str); 2] = [
    ("layout|set_hadjustment", "other 100 100 null adj | - ||[]"),
    ("layout|set_vadjustment", "other 100 100 null adj | - ||[]"),
];
/// GTK places a child that already sits in the layout a second time (after warning "Can't set a
/// parent on widget which has a parent"); HexTk refuses the double admission.
const MISUSE_ROWS: [(&str, &str); 1] = [("layout put own child", "100 100 null adj | a,b ||[]")];

enum Subject {
    Handle(HandleBox),
    Table(Table, [GridChildId; 2]),
    Layout(LayoutCanvas, [FixedChildId; 2]),
}

struct Ctx {
    subject: Subject,
    a: OwnedWidget,
    k: OwnedWidget,
    owned: OwnedWidget,
}

impl Ctx {
    fn make(class: &str, log: &Log) -> Self {
        let (a, b, k) = (kid("a", log), kid("b", log), kid("k", log));
        let subject = match class {
            "handle" => Subject::Handle(HandleBox::new().unwrap()),
            "table" => {
                let t = Table::new(2, 3, false).unwrap();
                let ids = [
                    t.attach_defaults(a.clone(), 0, 1, 0, 1).unwrap(),
                    t.attach_defaults(b, 1, 3, 1, 2).unwrap(),
                ];
                Subject::Table(t, ids)
            }
            _ => {
                let l = LayoutCanvas::new(None, None).unwrap();
                let ids = [l.put(&a, 1, 2).unwrap(), l.put(&b, 3, 4).unwrap()];
                Subject::Layout(l, ids)
            }
        };
        let owned = match &subject {
            Subject::Handle(w) => OwnedWidget::new(w.clone()),
            Subject::Table(w, _) => OwnedWidget::new(w.clone()),
            Subject::Layout(w, _) => OwnedWidget::new(w.clone()),
        };
        Self {
            subject,
            a,
            k,
            owned,
        }
    }

    fn watch(&self, log: &Log) {
        let allowed: &'static [&'static str] = match self.subject {
            Subject::Handle(_) => &HANDLE_PROPS,
            Subject::Table(..) => &TABLE_PROPS,
            Subject::Layout(..) => &LAYOUT_PROPS,
        };
        watch(&self.owned.widget_state(), allowed, log);
        log.take();
    }
}

fn position_code(p: HandleBoxPosition) -> i32 {
    match p {
        HandleBoxPosition::Left => 0,
        HandleBoxPosition::Right => 1,
        HandleBoxPosition::Top => 2,
        HandleBoxPosition::Bottom => 3,
    }
}

fn shadow_code(s: FrameShadowType) -> i32 {
    match s {
        FrameShadowType::None => 0,
        FrameShadowType::In => 1,
        FrameShadowType::Out => 2,
        FrameShadowType::EtchedIn => 3,
        FrameShadowType::EtchedOut => 4,
    }
}

fn handle_state(h: &HandleBox) -> String {
    let set = matches!(
        h.get_property(HandleBoxProperty::SnapEdgeSet),
        HandleBoxValue::Boolean(true)
    );
    format!(
        "{} {} {} {} {} {}",
        position_code(h.get_handle_position()),
        shadow_code(h.get_shadow_type()),
        h.get_snap_edge().map_or(-1, position_code),
        b01(set),
        b01(h.get_child_detached()),
        wname(h.child().map(|c| c.widget_state()).as_ref())
    )
}

/// The table state without per-child attachments (not readable through HexTk's public Table
/// API); the probe's attachment list is reduced to the child names in the same order.
fn table_state(t: &Table) -> String {
    let (rows, columns) = t.get_size();
    format!(
        "{rows} {columns} {} {} {} {} {} | {}",
        b01(t.get_homogeneous()),
        t.get_default_row_spacing(),
        t.get_default_col_spacing(),
        t.get_row_spacing(0).unwrap_or(0),
        t.get_col_spacing(0).unwrap_or(0),
        table_kids(t)
    )
}

fn table_kids(t: &Table) -> String {
    // GTK lists attachments a, b, k in a fixed order; HexTk's public order is newest first.
    let mut names: Vec<String> = public_kids(&t.widget())
        .split(',')
        .filter(|n| *n != "-")
        .map(str::to_owned)
        .collect();
    names.sort();
    if names.is_empty() {
        "-".to_owned()
    } else {
        names.join(",")
    }
}

fn table_want(raw: &str) -> String {
    let (head, tail) = raw.split_once(" |").unwrap();
    let (attachments, log) = tail.split_once('|').unwrap();
    let mut names: Vec<&str> = attachments
        .split_whitespace()
        .filter_map(|cell| cell.split(':').next())
        .collect();
    names.sort();
    let names = if names.is_empty() {
        "-".to_owned()
    } else {
        names.join(",")
    };
    format!("{head} | {names}|{log}")
}

/// The probe's layout row without per-child positions (HexTk's LayoutCanvas exposes child
/// positions only after a viewport allocation); the move rows still compare child-notify.
fn layout_want(raw: &str) -> String {
    let (head, rest) = raw.split_once(" | ").unwrap();
    let (kids, rest) = rest.split_once(" |").unwrap();
    let log = rest.rsplit_once('|').map_or("", |(_, log)| log);
    format!("{head} | {kids} ||{log}")
}

fn layout_state(l: &LayoutCanvas, _ids: &[FixedChildId], _k: &OwnedWidget) -> String {
    let (width, height) = l.get_size();
    let bin = if l.get_bin_window().is_some() {
        "bin"
    } else {
        "null"
    };
    format!(
        "{width} {height} {bin} adj | {} |",
        public_kids(&l.widget())
    )
}

type Member = fn(&Ctx) -> String;

fn members() -> Vec<(&'static str, &'static str, Member)> {
    vec![
        ("handle", "set_handle_position", |c| {
            let Subject::Handle(h) = &c.subject else {
                unreachable!()
            };
            let _ = h.set_handle_position(HandleBoxPosition::Top);
            let _ = h.set_handle_position(HandleBoxPosition::Top);
            handle_state(h)
        }),
        ("handle", "set_shadow_type", |c| {
            let Subject::Handle(h) = &c.subject else {
                unreachable!()
            };
            let _ = h.set_shadow_type(FrameShadowType::In);
            let _ = h.set_shadow_type(FrameShadowType::In);
            handle_state(h)
        }),
        ("handle", "set_snap_edge", |c| {
            let Subject::Handle(h) = &c.subject else {
                unreachable!()
            };
            h.set_snap_edge(Some(HandleBoxPosition::Bottom));
            h.set_snap_edge(Some(HandleBoxPosition::Bottom));
            handle_state(h)
        }),
        ("handle", "set_snap_edge unset", |c| {
            let Subject::Handle(h) = &c.subject else {
                unreachable!()
            };
            h.set_snap_edge(Some(HandleBoxPosition::Bottom));
            String::new()
        }),
        ("handle", "add", |c| {
            let Subject::Handle(h) = &c.subject else {
                unreachable!()
            };
            let _ = h.add(&c.k);
            handle_state(h)
        }),
        ("handle", "getters", |c| {
            let Subject::Handle(h) = &c.subject else {
                unreachable!()
            };
            handle_state(h)
        }),
        ("table", "resize", |c| {
            let Subject::Table(t, _) = &c.subject else {
                unreachable!()
            };
            let _ = t.resize(4, 5);
            let _ = t.resize(4, 5);
            table_state(t)
        }),
        ("table", "set_homogeneous", |c| {
            let Subject::Table(t, _) = &c.subject else {
                unreachable!()
            };
            let _ = t.set_homogeneous(true);
            let _ = t.set_homogeneous(true);
            table_state(t)
        }),
        ("table", "set_row_spacings", |c| {
            let Subject::Table(t, _) = &c.subject else {
                unreachable!()
            };
            let _ = t.set_row_spacings(3);
            let _ = t.set_row_spacings(3);
            table_state(t)
        }),
        ("table", "set_col_spacings", |c| {
            let Subject::Table(t, _) = &c.subject else {
                unreachable!()
            };
            let _ = t.set_col_spacings(4);
            let _ = t.set_col_spacings(4);
            table_state(t)
        }),
        ("table", "set_row_spacing", |c| {
            let Subject::Table(t, _) = &c.subject else {
                unreachable!()
            };
            let _ = t.set_row_spacing(0, 5);
            table_state(t)
        }),
        ("table", "set_col_spacing", |c| {
            let Subject::Table(t, _) = &c.subject else {
                unreachable!()
            };
            let _ = t.set_col_spacing(0, 6);
            table_state(t)
        }),
        ("table", "attach", |c| {
            let Subject::Table(t, _) = &c.subject else {
                unreachable!()
            };
            let _ = t.attach(c.k.clone(), 2, 4, 0, 3, TablePacking::default());
            table_state(t)
        }),
        ("table", "attach_defaults", |c| {
            let Subject::Table(t, _) = &c.subject else {
                unreachable!()
            };
            let _ = t.attach_defaults(c.k.clone(), 0, 1, 1, 2);
            table_state(t)
        }),
        ("table", "remove", |c| {
            let Subject::Table(t, ids) = &c.subject else {
                unreachable!()
            };
            let _ = t.remove(ids[0]);
            table_state(t)
        }),
        ("table", "getters", |c| {
            let Subject::Table(t, _) = &c.subject else {
                unreachable!()
            };
            table_state(t)
        }),
        ("layout", "set_size", |c| {
            let Subject::Layout(l, ids) = &c.subject else {
                unreachable!()
            };
            let _ = l.set_size(300, 200);
            let _ = l.set_size(300, 200);
            layout_state(l, ids, &c.k)
        }),
        ("layout", "put", |c| {
            let Subject::Layout(l, ids) = &c.subject else {
                unreachable!()
            };
            let _ = l.put(&c.k, 5, 6);
            layout_state(l, ids, &c.k)
        }),
        ("layout", "move", |c| {
            let Subject::Layout(l, ids) = &c.subject else {
                unreachable!()
            };
            let _ = l.move_child(ids[1], 7, 8);
            let _ = l.move_child(ids[1], 7, 8);
            layout_state(l, ids, &c.k)
        }),
        ("layout", "set_hadjustment", |c| {
            let Subject::Layout(l, ids) = &c.subject else {
                unreachable!()
            };
            let a = Adjustment::new(0.0, 0.0, 10.0, 1.0, 1.0, 1.0).unwrap();
            let _ = l.set_hadjustment(Some(a.clone()));
            let set = if l.get_hadjustment().same_owner(&a) {
                "set"
            } else {
                "other"
            };
            format!("{set} {}", layout_state(l, ids, &c.k))
        }),
        ("layout", "set_vadjustment", |c| {
            let Subject::Layout(l, ids) = &c.subject else {
                unreachable!()
            };
            let a = Adjustment::new(0.0, 0.0, 10.0, 1.0, 1.0, 1.0).unwrap();
            let _ = l.set_vadjustment(Some(a.clone()));
            let set = if l.get_vadjustment().same_owner(&a) {
                "set"
            } else {
                "other"
            };
            format!("{set} {}", layout_state(l, ids, &c.k))
        }),
        ("layout", "remove", |c| {
            let Subject::Layout(l, ids) = &c.subject else {
                unreachable!()
            };
            let _ = l.remove(ids[0]);
            layout_state(l, ids, &c.k)
        }),
        ("layout", "getters", |c| {
            let Subject::Layout(l, ids) = &c.subject else {
                unreachable!()
            };
            layout_state(l, ids, &c.k)
        }),
    ]
}

#[test]
fn handle_box_table_and_layout_members_act_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("handle box, table and layout members");
        for phase in Phase::ALL {
            for (class, name, run) in members() {
                let log = Log::default();
                let ctx = Ctx::make(class, &log);
                let _placed = scene.place(&ctx.owned, phase);
                ctx.watch(&log);
                let mut result = run(&ctx);
                if name == "set_snap_edge unset" {
                    log.take();
                    let Subject::Handle(h) = &ctx.subject else {
                        unreachable!()
                    };
                    h.set_snap_edge(None);
                    result = handle_state(h);
                }
                let got = format!("{result}|{}", log.take());
                let probed = table.want(&format!("{class}.{}|{name}", phase.label()));
                let key = format!("{class}|{name}");
                let gtk = match class {
                    "table" => table_want(probed),
                    "layout" => layout_want(probed),
                    _ => probed.to_owned(),
                };
                let want = if phase == Phase::Destroyed {
                    let kept = destroyed_or(&DESTROYED_LAYOUT, &key, &gtk).to_owned();
                    destroyed_or(&DESTROYED_ROWS, &key, &kept).to_owned()
                } else {
                    gtk
                };
                sweep.check(&key, phase.label(), got.as_str(), want.as_str());
            }
        }
        sweep.finish();
    });
}

fn show(ctx: &Ctx, name: &str) -> String {
    match &ctx.subject {
        Subject::Handle(h) => match name {
            "handle-position" => ["left", "right", "top", "bottom"]
                [position_code(h.get_handle_position()) as usize]
                .to_owned(),
            "shadow-type" => ["none", "in", "out", "etched-in", "etched-out"]
                [shadow_code(h.get_shadow_type()) as usize]
                .to_owned(),
            "snap-edge" => ["left", "right", "top", "bottom"]
                [position_code(h.effective_snap_edge()) as usize]
                .to_owned(),
            _ => matches!(
                h.get_property(HandleBoxProperty::SnapEdgeSet),
                HandleBoxValue::Boolean(true)
            )
            .to_string(),
        },
        Subject::Table(t, _) => match t.property(match name {
            "n-rows" => TableProperty::Rows,
            "n-columns" => TableProperty::Columns,
            "row-spacing" => TableProperty::RowSpacing,
            "column-spacing" => TableProperty::ColumnSpacing,
            _ => TableProperty::Homogeneous,
        }) {
            TableValue::Count(v) => v.to_string(),
            TableValue::Spacing(v) => v.to_string(),
            TableValue::Bool(v) => v.to_string(),
        },
        Subject::Layout(l, _) => {
            let (width, height) = l.get_size();
            if name == "width" {
                width.to_string()
            } else {
                height.to_string()
            }
        }
    }
}

fn write(ctx: &Ctx, name: &str) {
    match &ctx.subject {
        Subject::Handle(h) => {
            let (property, value) = match name {
                "handle-position" => (
                    HandleBoxProperty::HandlePosition,
                    HandleBoxValue::Position(HandleBoxPosition::Right),
                ),
                "shadow-type" => (
                    HandleBoxProperty::ShadowType,
                    HandleBoxValue::Shadow(FrameShadowType::None),
                ),
                "snap-edge" => (
                    HandleBoxProperty::SnapEdge,
                    HandleBoxValue::Position(HandleBoxPosition::Left),
                ),
                _ => (
                    HandleBoxProperty::SnapEdgeSet,
                    HandleBoxValue::Boolean(true),
                ),
            };
            let _ = h.set_property(property, value);
        }
        Subject::Table(t, _) => {
            let (property, value) = match name {
                "n-rows" => (TableProperty::Rows, TableValue::Count(6)),
                "n-columns" => (TableProperty::Columns, TableValue::Count(7)),
                "row-spacing" => (TableProperty::RowSpacing, TableValue::Spacing(2)),
                "column-spacing" => (TableProperty::ColumnSpacing, TableValue::Spacing(3)),
                _ => (TableProperty::Homogeneous, TableValue::Bool(true)),
            };
            let _ = t.set_property(property, value);
        }
        Subject::Layout(l, _) => {
            let (width, height) = l.get_size();
            let _ = if name == "width" {
                l.set_size(150, height)
            } else {
                l.set_size(width, 120)
            };
        }
    }
}

#[test]
fn handle_box_table_and_layout_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("legacy properties");
        let props = [
            ("handle", "handle-position"),
            ("handle", "shadow-type"),
            ("handle", "snap-edge"),
            ("handle", "snap-edge-set"),
            ("table", "n-rows"),
            ("table", "n-columns"),
            ("table", "row-spacing"),
            ("table", "column-spacing"),
            ("table", "homogeneous"),
            ("layout", "width"),
            ("layout", "height"),
        ];
        for phase in Phase::ALL {
            for (class, name) in props {
                let log = Log::default();
                let ctx = Ctx::make(class, &log);
                let _placed = scene.place(&ctx.owned, phase);
                ctx.watch(&log);
                let default = show(&ctx, name);
                write(&ctx, name);
                let first = log.take();
                write(&ctx, name);
                let got = format!("{default}|{}|{first}|{}", show(&ctx, name), log.take());
                let gtk = table.want(&format!("{class}.{}|prop:{name}", phase.label()));
                let refused = refused(gtk);
                let want = if phase == Phase::Destroyed {
                    refused.as_str()
                } else {
                    gtk
                };
                sweep.check(
                    &format!("{class}|{name}"),
                    phase.label(),
                    got.as_str(),
                    want,
                );
            }
        }
        sweep.finish();
    });
}

fn group_state(group: &SizeGroup) -> String {
    let mode = match group.mode().unwrap() {
        SizeGroupMode::None => 0,
        SizeGroupMode::Horizontal => 1,
        SizeGroupMode::Vertical => 2,
        SizeGroupMode::Both => 3,
    };
    let names: Vec<String> = group
        .get_widgets()
        .unwrap()
        .iter()
        .map(|w| w.get_name().to_string())
        .collect();
    let names = if names.is_empty() {
        "-".to_owned()
    } else {
        names.join(",")
    };
    format!("{mode} {} | {names}", b01(group.ignore_hidden().unwrap()))
}

#[test]
fn size_groups_track_members_notify_and_share_widths_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("size groups");
        let registry = SizeGroupRegistry::new();
        let group = registry.create_group(SizeGroupMode::Horizontal).unwrap();
        let log = Log::default();
        let sink = log.clone();
        let _ = group
            .connect_property_notified(move |n| sink.push(&format!("n:{}", n.property.name())));
        let row = |name: &str, log: &Log, sweep: &mut Sweep| {
            let got = format!("{}|{}", group_state(&group), log.take());
            sweep.check(name, "sg", got.as_str(), table.want(&format!("sg|{name}")));
        };
        row("new", &log, &mut sweep);
        let _ = group.set_mode(SizeGroupMode::Both);
        let _ = group.set_mode(SizeGroupMode::Both);
        row("set_mode", &log, &mut sweep);
        let _ = group.set_ignore_hidden(true);
        let _ = group.set_ignore_hidden(true);
        row("set_ignore_hidden", &log, &mut sweep);
        let (x, y) = (kid("x", &log), kid("y", &log));
        let x_id = group.add_widget(&x.widget_state()).unwrap();
        let _ = group.add_widget(&y.widget_state());
        let _ = group.add_widget(&x.widget_state());
        row("add_widget", &log, &mut sweep);
        let _ = group.remove_widget(x_id);
        row("remove_widget", &log, &mut sweep);
        let _ = group.remove_widget(x_id);
        row("remove_widget stranger", &log, &mut sweep);
        let _ = group.set_mode(SizeGroupMode::Vertical);
        row("prop mode", &log, &mut sweep);
        let _ = group.set_mode(SizeGroupMode::Vertical);
        row("prop mode equal", &log, &mut sweep);
        y.widget_state().destroy();
        row("member destroyed", &log, &mut sweep);

        let hbox = WidgetBox::new(BoxOrientation::Horizontal, 0);
        let (p, q) = (kid("p", &log), kid("q", &log));
        p.widget_state().set_size_request(20, 10).unwrap();
        q.widget_state().set_size_request(40, 10).unwrap();
        hbox.pack_start(p.clone(), false, false, 0).unwrap();
        hbox.pack_start(q.clone(), false, false, 0).unwrap();
        let owned = OwnedWidget::new(hbox.clone());
        let _placed = scene.place(&owned, Phase::Mapped);
        let widths = || {
            let (a, b) = (p.widget_state().allocation(), q.widget_state().allocation());
            format!("{} {} {} {}", a.x, a.width, b.x, b.width)
        };
        scene.settle_for(SETTLE);
        sweep.check(
            "ungrouped",
            "alloc",
            widths().as_str(),
            table.want("alloc|ungrouped"),
        );
        let h = registry.create_group(SizeGroupMode::Horizontal).unwrap();
        let _ = h.add_widget(&p.widget_state());
        let _ = h.add_widget(&q.widget_state());
        scene.settle_for(SETTLE);
        sweep.check(
            "horizontal group",
            "alloc",
            widths().as_str(),
            table.want("alloc|horizontal group"),
        );
        let _ = h.set_mode(SizeGroupMode::None);
        scene.settle_for(SETTLE);
        sweep.check(
            "mode none",
            "alloc",
            widths().as_str(),
            table.want("alloc|mode none"),
        );
        let _ = h.set_mode(SizeGroupMode::Horizontal);
        let _ = h.set_ignore_hidden(true);
        let _ = q.widget_state().hide();
        scene.settle_for(SETTLE);
        let a = p.widget_state().allocation();
        let got = format!("{} {}", a.x, a.width);
        sweep.check(
            "ignore hidden",
            "alloc",
            got.as_str(),
            table.want("alloc|ignore hidden"),
        );
        sweep.finish();
    });
}

#[test]
fn table_and_layout_inputs_at_their_limits_and_constructors_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("legacy limits");
        let log = Log::default();
        let ctx = Ctx::make("table", &log);
        ctx.watch(&log);
        let Subject::Table(t, _) = &ctx.subject else {
            unreachable!()
        };
        let mut row = |name: &str, got: String, gtk: String| {
            let want = destroyed_or(&MISUSE_ROWS, name, &gtk).to_owned();
            sweep.check(name, "boundary", got.as_str(), want.as_str());
        };
        let _ = t.resize(0, 0);
        row(
            "table resize 0",
            format!("{}|{}", table_state(t), log.take()),
            table_want(table.want("boundary|table resize 0")),
        );
        let spacing = t.get_row_spacing(9).unwrap_or(0);
        row(
            "table row spacing past end",
            format!("{spacing}|{}", log.take()),
            table.want("boundary|table row spacing past end").to_owned(),
        );
        let _ = t.set_col_spacing(9, 4);
        row(
            "table set col spacing past end",
            format!("{}|{}", table_state(t), log.take()),
            table_want(table.want("boundary|table set col spacing past end")),
        );
        let _ = t.attach_defaults(ctx.k.clone(), 2, 1, 0, 1);
        row(
            "table attach inverted",
            format!("{}|{}", table_state(t), log.take()),
            table_want(table.want("boundary|table attach inverted")),
        );
        let lctx = Ctx::make("layout", &log);
        lctx.watch(&log);
        let Subject::Layout(l, ids) = &lctx.subject else {
            unreachable!()
        };
        let other = LayoutCanvas::new(None, None).unwrap();
        let stranger = other.put(&kid("s", &log), 0, 0).unwrap();
        log.take();
        let _ = l.move_child(stranger, 1, 1);
        row(
            "layout move stranger",
            format!("{}|{}", layout_state(l, ids, &lctx.k), log.take()),
            layout_want(table.want("boundary|layout move stranger")),
        );
        let a = lctx.a.clone();
        assert!(l.put(&a, 9, 9).is_err(), "a child is placed once");
        row(
            "layout put own child",
            format!("{}|{}", layout_state(l, ids, &lctx.k), log.take()),
            table.want("boundary|layout put own child").to_owned(),
        );
        let h = HandleBox::new().unwrap();
        sweep.check(
            "handle new",
            "ctor",
            handle_state(&h).as_str(),
            table.want("ctor|handle new"),
        );
        // GTK's gtk_table_new(0, 0) keeps one row and column (the pspec minimum).
        let t0 = Table::new(0, 0, true);
        let got = t0.map_or("refused".to_owned(), |t| {
            let (r, c) = t.get_size();
            format!("{r} {c} {}", b01(t.get_homogeneous()))
        });
        sweep.check(
            "table new 0 0",
            "ctor",
            got.as_str(),
            table.want("ctor|table new 0 0"),
        );
        let l0 = LayoutCanvas::new(None, None).unwrap();
        let _o = OwnedWidget::new(l0.clone());
        let k = kid("k", &log);
        sweep.check(
            "layout new",
            "ctor",
            layout_state(&l0, &[], &k).as_str(),
            table.want("ctor|layout new"),
        );
        sweep.finish();
    });
}

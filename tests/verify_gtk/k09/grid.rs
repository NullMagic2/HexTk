//! Module: hex_toolkit.tests.verify_gtk.k09.grid
//! Purpose: Sweep GtkGrid members, child properties, properties, guarded inputs and its
//! constructor in every phase against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/grid.out (V/probes/gtk-k09/grid.c). Each row builds a
//! fresh grid holding a (0,0 1x1), b (1,0 1x1) and c (0,1 2x1), places it in the phase and logs
//! notify names and the children's child-notify names. GTK's disposed grid keeps taking
//! property writes and attachments; terminal destroy refuses them (named rows below).

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{Log, destroyed_or, refused};
use crate::gtk_k09_support::{KEY_FIELDS, b01, kid, public_kids, watch, wname};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::grid::{
    Grid, GridAttachment, GridBaselinePosition, GridChildId, GridProperty, GridPropertyValue,
    GridSide,
};
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/grid.out");
const PROPS: [&str; 5] = [
    "row-spacing",
    "column-spacing",
    "row-homogeneous",
    "column-homogeneous",
    "baseline-row",
];
const DEFAULT_DESTROYED: &str = "0 0 0 0 0 1 | - ||[]";
/// GTK's disposed grid takes property writes and attaches d; terminal destroy refuses them.
const DESTROYED_ROWS: [(&str, &str); 9] = [
    ("set_row_baseline_position", DEFAULT_DESTROYED),
    ("set_row_spacing", DEFAULT_DESTROYED),
    ("set_column_spacing", DEFAULT_DESTROYED),
    ("set_row_homogeneous", DEFAULT_DESTROYED),
    ("set_column_homogeneous", DEFAULT_DESTROYED),
    ("set_baseline_row", DEFAULT_DESTROYED),
    ("attach", DEFAULT_DESTROYED),
    ("attach_next_to null bottom", DEFAULT_DESTROYED),
    ("attach_next_to null right", DEFAULT_DESTROYED),
];

struct Subject {
    grid: Grid,
    ids: Vec<GridChildId>,
    d: OwnedWidget,
    owned: OwnedWidget,
}

impl Subject {
    fn make(log: &Log) -> Self {
        let grid = Grid::new();
        let ids = [("a", 0, 0, 1), ("b", 1, 0, 1), ("c", 0, 1, 2)]
            .into_iter()
            .map(|(name, left, top, width)| {
                let cell = GridAttachment::new(left, top, width, 1).unwrap();
                grid.attach_object(kid(name, log), cell).unwrap()
            })
            .collect();
        let owned = OwnedWidget::new(grid.clone());
        Self {
            grid,
            ids,
            d: kid("d", log),
            owned,
        }
    }
}

fn baseline_code(value: GridBaselinePosition) -> i32 {
    match value {
        GridBaselinePosition::Top => 0,
        GridBaselinePosition::Center => 1,
        GridBaselinePosition::Bottom => 2,
    }
}

fn state(grid: &Grid) -> String {
    let children = grid.snapshot().children;
    let cells: String = ["a", "b", "c", "d"]
        .iter()
        .filter_map(|name| {
            let child = children.iter().find(|c| &*c.widget.get_name() == *name)?;
            let cell = child.attachment;
            Some(format!(
                " {name}:{},{},{},{}",
                cell.left(),
                cell.top(),
                cell.width(),
                cell.height()
            ))
        })
        .collect();
    format!(
        "{} {} {} {} {} {} | {} |{cells}",
        grid.row_spacing(),
        grid.column_spacing(),
        b01(grid.row_homogeneous()),
        b01(grid.column_homogeneous()),
        grid.baseline_row(),
        baseline_code(grid.row_baseline_position(1)),
        public_kids(&grid.widget())
    )
}

fn child_name(grid: &Grid, left: i32, top: i32) -> String {
    wname(grid.get_child_at(left, top).map(|c| c.widget).as_ref())
}

type Member = fn(&Subject, &Log) -> String;

fn next_to(s: &Subject, sibling: Option<usize>, side: GridSide, width: u32) -> String {
    let sibling = sibling.map(|index| s.ids[index]);
    let _ = s
        .grid
        .attach_object_next_to(s.d.clone(), sibling, side, width, 1);
    state(&s.grid)
}

fn members() -> Vec<(&'static str, Member)> {
    vec![
        ("set_row_spacing", |s, _| {
            let _ = s.grid.set_row_spacing(4);
            let _ = s.grid.set_row_spacing(4);
            state(&s.grid)
        }),
        ("set_column_spacing", |s, _| {
            let _ = s.grid.set_column_spacing(5);
            let _ = s.grid.set_column_spacing(5);
            state(&s.grid)
        }),
        ("set_row_homogeneous", |s, _| {
            s.grid.set_row_homogeneous(true);
            s.grid.set_row_homogeneous(true);
            state(&s.grid)
        }),
        ("set_column_homogeneous", |s, _| {
            s.grid.set_column_homogeneous(true);
            s.grid.set_column_homogeneous(true);
            state(&s.grid)
        }),
        ("set_baseline_row", |s, _| {
            s.grid.set_baseline_row(2);
            s.grid.set_baseline_row(2);
            state(&s.grid)
        }),
        ("set_row_baseline_position", |s, _| {
            s.grid
                .set_row_baseline_position(1, GridBaselinePosition::Top);
            s.grid
                .set_row_baseline_position(1, GridBaselinePosition::Top);
            state(&s.grid)
        }),
        ("attach", |s, _| {
            let cell = GridAttachment::new(3, 3, 1, 2).unwrap();
            let _ = s.grid.attach_object(s.d.clone(), cell);
            state(&s.grid)
        }),
        ("attach_next_to right", |s, _| {
            next_to(s, Some(1), GridSide::Right, 1)
        }),
        ("attach_next_to left", |s, _| {
            next_to(s, Some(0), GridSide::Left, 2)
        }),
        ("attach_next_to top", |s, _| {
            next_to(s, Some(2), GridSide::Top, 1)
        }),
        ("attach_next_to null bottom", |s, _| {
            next_to(s, None, GridSide::Bottom, 1)
        }),
        ("attach_next_to null right", |s, _| {
            next_to(s, None, GridSide::Right, 1)
        }),
        ("get_child_at", |s, _| {
            format!(
                "{} {} {} {}",
                child_name(&s.grid, 1, 0),
                child_name(&s.grid, 1, 1),
                child_name(&s.grid, 5, 5),
                child_name(&s.grid, -1, 0)
            )
        }),
        ("insert_row", |s, _| {
            let _ = s.grid.insert_row(1);
            state(&s.grid)
        }),
        ("insert_column", |s, _| {
            let _ = s.grid.insert_column(1);
            state(&s.grid)
        }),
        ("remove_row", |s, _| {
            let _ = s.grid.remove_row(0);
            state(&s.grid)
        }),
        ("remove_column", |s, _| {
            let _ = s.grid.remove_column(1);
            state(&s.grid)
        }),
        ("insert_next_to bottom", |s, _| {
            let _ = s.grid.insert_next_to(s.ids[1], GridSide::Bottom);
            state(&s.grid)
        }),
        ("insert_next_to left", |s, _| {
            let _ = s.grid.insert_next_to(s.ids[0], GridSide::Left);
            state(&s.grid)
        }),
        ("remove", |s, _| {
            let _ = s.grid.remove(s.ids[1]);
            state(&s.grid)
        }),
        ("getters", |s, _| state(&s.grid)),
    ]
}

fn sweep_members(names: &'static [&'static str], title: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (name, run) in members().into_iter().filter(|(n, _)| names.contains(n)) {
                let log = Log::default();
                let subject = Subject::make(&log);
                let _placed = scene.place(&subject.owned, phase);
                watch(&subject.grid.widget(), &PROPS, &log);
                log.take();
                let result = run(&subject, &log);
                let got = format!("{result}|{}", log.take());
                let gtk = table.want(&format!("grid.{}|{name}", phase.label()));
                let want = if phase == Phase::Destroyed {
                    destroyed_or(&DESTROYED_ROWS, name, gtk)
                } else {
                    gtk
                };
                sweep.check(name, phase.label(), got.as_str(), want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn grid_spacing_homogeneity_and_baseline_members_act_like_gtk_in_every_phase() {
    sweep_members(
        &[
            "set_row_spacing",
            "set_column_spacing",
            "set_row_homogeneous",
            "set_column_homogeneous",
            "set_baseline_row",
            "set_row_baseline_position",
            "getters",
        ],
        "grid policy members",
    );
}

#[test]
fn grid_attach_and_lookup_members_act_like_gtk_in_every_phase() {
    sweep_members(
        &[
            "attach",
            "attach_next_to right",
            "attach_next_to left",
            "attach_next_to top",
            "attach_next_to null bottom",
            "attach_next_to null right",
            "get_child_at",
            "remove",
        ],
        "grid attach members",
    );
}

#[test]
fn grid_line_insertion_and_removal_shift_and_notify_like_gtk_in_every_phase() {
    sweep_members(
        &[
            "insert_row",
            "insert_column",
            "remove_row",
            "remove_column",
            "insert_next_to bottom",
            "insert_next_to left",
        ],
        "grid line members",
    );
}

fn show_prop(grid: &Grid, name: &str) -> String {
    match name {
        "row-spacing" => grid.row_spacing().to_string(),
        "column-spacing" => grid.column_spacing().to_string(),
        "row-homogeneous" => grid.row_homogeneous().to_string(),
        "column-homogeneous" => grid.column_homogeneous().to_string(),
        _ => grid.baseline_row().to_string(),
    }
}

fn write_prop(grid: &Grid, name: &str) {
    let (property, value) = match name {
        "row-spacing" => (GridProperty::RowSpacing, GridPropertyValue::Spacing(6)),
        "column-spacing" => (GridProperty::ColumnSpacing, GridPropertyValue::Spacing(7)),
        "row-homogeneous" => (
            GridProperty::RowHomogeneous,
            GridPropertyValue::Homogeneous(true),
        ),
        "column-homogeneous" => (
            GridProperty::ColumnHomogeneous,
            GridPropertyValue::Homogeneous(true),
        ),
        _ => (GridProperty::BaselineRow, GridPropertyValue::Row(3)),
    };
    let _ = grid.set_property(property, value);
}

#[test]
fn grid_properties_and_child_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("grid properties");
        for phase in Phase::ALL {
            for name in PROPS {
                let log = Log::default();
                let subject = Subject::make(&log);
                let _placed = scene.place(&subject.owned, phase);
                watch(&subject.grid.widget(), &PROPS, &log);
                log.take();
                let default = show_prop(&subject.grid, name);
                write_prop(&subject.grid, name);
                let first = log.take();
                write_prop(&subject.grid, name);
                let got = format!(
                    "{default}|{}|{first}|{}",
                    show_prop(&subject.grid, name),
                    log.take()
                );
                let gtk = table.want(&format!("grid.{}|prop:{name}", phase.label()));
                let refused = refused(gtk);
                let want = if phase == Phase::Destroyed {
                    refused.as_str()
                } else {
                    gtk
                };
                sweep.check(name, phase.label(), got.as_str(), want);
            }
            for (name, value) in [
                ("left-attach", 3),
                ("top-attach", 4),
                ("width", 2),
                ("height", 3),
            ] {
                let log = Log::default();
                let subject = Subject::make(&log);
                let _placed = scene.place(&subject.owned, phase);
                log.take();
                let c = subject.ids[2];
                let key = format!("grid.{}|child:{name}", phase.label());
                let Ok(default) = subject.grid.child_property(c, name) else {
                    // The destroyed grid dropped c, as GTK's did.
                    sweep.check(name, phase.label(), "unparented", table.want(&key));
                    continue;
                };
                let _ = subject.grid.set_child_property(c, name, value);
                let first = log.take();
                let _ = subject.grid.set_child_property(c, name, value);
                let after = subject.grid.child_property(c, name).unwrap();
                let got = format!("{default}|{after}|{first}|{}", log.take());
                sweep.check(name, phase.label(), got.as_str(), table.want(&key));
            }
        }
        sweep.finish();
    });
}

#[test]
fn grid_inputs_at_their_limits_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("grid limits");
        let log = Log::default();
        let s = Subject::make(&log);
        watch(&s.grid.widget(), &PROPS, &log);
        log.take();
        let mut row = |name: &str, got: String| {
            let want = table.want(&format!("boundary|{name}"));
            sweep.check(name, "boundary", got.as_str(), want);
        };
        let other = Grid::new();
        let stranger = other
            .attach_object(kid("s", &log), GridAttachment::new(0, 0, 1, 1).unwrap())
            .unwrap();
        log.take();
        // GTK's gint spans: zero and negative sizes fail the guard; HexTk's cell refuses them.
        assert!(GridAttachment::new(0, 0, 0, 1).is_err());
        row(
            "attach zero width",
            format!("{}|{}", state(&s.grid), log.take()),
        );
        assert!(GridAttachment::new(0, 0, 1, 0).is_err());
        row(
            "attach negative height",
            format!("{}|{}", state(&s.grid), log.take()),
        );
        let a = s.grid.child(s.ids[0]).unwrap().object;
        let refused = s
            .grid
            .attach_object(a, GridAttachment::new(5, 5, 1, 1).unwrap())
            .is_err();
        assert!(refused, "attaching a child twice is refused");
        row(
            "attach own child",
            format!("{}|{}", state(&s.grid), log.take()),
        );
        let _ = s
            .grid
            .attach_object_next_to(s.d.clone(), Some(stranger), GridSide::Right, 1, 1);
        row(
            "attach_next_to stranger sibling",
            format!("{}|{}", state(&s.grid), log.take()),
        );
        let _ = s
            .grid
            .attach_object_next_to(s.d.clone(), Some(s.ids[1]), GridSide::Right, 0, 1);
        row(
            "attach_next_to zero width",
            format!("{}|{}", state(&s.grid), log.take()),
        );
        let _ = s.grid.insert_next_to(stranger, GridSide::Left);
        row(
            "insert_next_to stranger",
            format!("{}|{}", state(&s.grid), log.take()),
        );
        s.grid.set_baseline_row(-4);
        row(
            "set_baseline_row negative",
            format!("{}|{}", state(&s.grid), log.take()),
        );
        let unset = baseline_code(s.grid.row_baseline_position(99));
        row(
            "get_row_baseline_position unset row",
            format!("{unset}|{}", log.take()),
        );
        let _ = s.grid.set_row_spacing(40000);
        row(
            "set_row_spacing 40000",
            format!("{}|{}", state(&s.grid), log.take()),
        );
        let _ = s.grid.set_column_spacing(32767);
        row(
            "set_column_spacing 32767",
            format!("{}|{}", state(&s.grid), log.take()),
        );
        let _ = s.grid.insert_row(-1);
        row(
            "insert_row -1",
            format!("{}|{}", state(&s.grid), log.take()),
        );
        let _ = s.grid.remove_column(50);
        row(
            "remove_column 50",
            format!("{}|{}", state(&s.grid), log.take()),
        );
        let _ = s.grid.remove_row(1);
        row(
            "remove_row covering c",
            format!("{}|{}", state(&s.grid), log.take()),
        );
        row(
            "get_child_at removed",
            format!("{}|{}", child_name(&s.grid, 0, 1), log.take()),
        );
        let fresh = Grid::new();
        let _owned = OwnedWidget::new(fresh.clone());
        let got = format!(
            "{} {}",
            state(&fresh),
            i32::from(fresh.orientation() != hex_toolkit::box_layout::BoxOrientation::Horizontal)
        );
        sweep.check("new", "ctor", got.as_str(), table.want("ctor|new"));
        sweep.finish();
    });
}

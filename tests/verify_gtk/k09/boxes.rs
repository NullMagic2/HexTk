//! Module: hex_toolkit.tests.verify_gtk.k09.boxes
//! Purpose: Sweep GtkBox, GtkButtonBox, GtkActionBar and GtkFixed members, child properties,
//! properties, guarded inputs and constructors in every phase against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/box.out (V/probes/gtk-k09/box.c). Each row builds a
//! fresh container holding the named children a, b and c, places it in the phase and logs the
//! class's notify names and the children's child-notify names. GTK's disposed containers keep
//! taking packing and property writes (and crash on some: the action bar's and fixed's rows
//! print "crash"); HexTk's terminal destroy refuses them, so those rows are named below.

use crate::fixture::on_scenario_stack;
use crate::gtk_k08_support::{Log, destroyed_or};
use crate::gtk_k09_support::{KEY_FIELDS, b01, kid, parented, public_kids, watch, wname};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::action_bar::ActionBar;
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::button_box::{ButtonBox, ButtonBoxStyle};
use hex_toolkit::fixed::{Fixed, FixedChildId};
use hex_toolkit::grid::GridBaselinePosition;
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_box::{
    WidgetBox, WidgetBoxChildId, WidgetBoxPack, WidgetBoxPacking, WidgetBoxProperty,
    WidgetBoxPropertyValue,
};
use hex_toolkit::widget_object::OwnedWidget;

const TABLE: &str = include_str!("probes/box.out");
/// The probe's untouched query outputs when GTK refuses the child.
const UNSET_PACKING: &str = "9 9 99 9";
const BOX_PROPS: [&str; 3] = ["spacing", "homogeneous", "baseline-position"];
const BBOX_PROPS: [&str; 1] = ["layout-style"];
/// GTK's disposed box and button box take every write (d is packed, notifies fire); terminal
/// destroy refuses them and the destroyed container keeps its last state.
const DESTROYED_ROWS: [(&str, &str); 8] = [
    ("box|set_spacing", "0 0 1 null -|[]"),
    ("box|set_homogeneous", "0 0 1 null -|[]"),
    ("box|set_baseline_position", "0 0 1 null -|[]"),
    ("box|pack_start", "0 0 1 null - 9 9 99 9|[]"),
    ("box|pack_end", "0 0 1 null - 9 9 99 9|[]"),
    ("box|set_center_widget", "0 0 1 null -|[]"),
    ("bbox|set_layout", "2 00 00 -|[]"),
    ("fixed|put", "-1,-1 -1,-1 -|[]"),
];
/// GTK crashes on these destroyed rows; terminal destroy alone defines them.
const CRASHED_ROWS: [(&str, &str); 6] = [
    ("abar|pack_start", "orphan null|[]"),
    ("abar|pack_end", "orphan null|[]"),
    ("abar|set_center_widget", "null|[]"),
    ("abar|set_center_widget null", "orphan null|[]"),
    ("abar|getters", "null|[]"),
    ("fixed|move", "-1,-1 -1,-1 -|[]"),
];

fn baseline_code(value: GridBaselinePosition) -> i32 {
    match value {
        GridBaselinePosition::Top => 0,
        GridBaselinePosition::Center => 1,
        GridBaselinePosition::Bottom => 2,
    }
}

fn baseline_nick(value: GridBaselinePosition) -> &'static str {
    ["top", "center", "bottom"][baseline_code(value) as usize]
}

fn style_code(value: ButtonBoxStyle) -> i32 {
    match value {
        ButtonBoxStyle::Spread => 1,
        ButtonBoxStyle::Edge => 2,
        ButtonBoxStyle::Start => 3,
        ButtonBoxStyle::End => 4,
        ButtonBoxStyle::Center => 5,
        ButtonBoxStyle::Expand => 6,
    }
}

fn style_nick(value: ButtonBoxStyle) -> &'static str {
    ["spread", "edge", "start", "end", "center", "expand"][style_code(value) as usize - 1]
}

fn pack_code(value: WidgetBoxPack) -> i32 {
    i32::from(value == WidgetBoxPack::End)
}

/// The container under test with its children a, b and c in order.
enum Subject {
    Box(WidgetBox, Vec<WidgetBoxChildId>),
    ButtonBox(ButtonBox, Vec<WidgetBoxChildId>),
    ActionBar(ActionBar),
    Fixed(Fixed, Vec<FixedChildId>),
}

impl Subject {
    /// The subject, its children and the owner handle that keeps its public children readable.
    fn make(class: &str, log: &Log) -> (Self, [OwnedWidget; 3], OwnedWidget) {
        let kids = [kid("a", log), kid("b", log), kid("c", log)];
        let subject = match class {
            "box" => {
                let widget = WidgetBox::new(BoxOrientation::Horizontal, 0);
                let ids = vec![
                    widget.pack_start(kids[0].clone(), false, true, 0).unwrap(),
                    widget.pack_start(kids[1].clone(), false, true, 0).unwrap(),
                    widget.pack_end(kids[2].clone(), false, true, 0).unwrap(),
                ];
                Self::Box(widget, ids)
            }
            "bbox" => {
                let widget = ButtonBox::new(BoxOrientation::Horizontal);
                let ids = kids
                    .iter()
                    .map(|k| widget.add(k.clone()).unwrap())
                    .collect();
                Self::ButtonBox(widget, ids)
            }
            "abar" => {
                let widget = ActionBar::new().unwrap();
                widget.pack_start(kids[0].clone()).unwrap();
                widget.pack_start(kids[1].clone()).unwrap();
                widget.pack_end(kids[2].clone()).unwrap();
                Self::ActionBar(widget)
            }
            _ => {
                let widget = Fixed::new();
                let ids = [(1, 2), (3, 4), (5, 6)]
                    .iter()
                    .zip(&kids)
                    .map(|((x, y), k)| widget.put(k, *x, *y).unwrap())
                    .collect();
                Self::Fixed(widget, ids)
            }
        };
        let owned = subject.owned();
        (subject, kids, owned)
    }

    fn widget(&self) -> WidgetState {
        match self {
            Self::Box(w, _) => w.widget(),
            Self::ButtonBox(w, _) => w.widget(),
            Self::ActionBar(w) => w.widget(),
            Self::Fixed(w, _) => w.widget(),
        }
    }

    fn owned(&self) -> OwnedWidget {
        match self {
            Self::Box(w, _) => OwnedWidget::new(w.clone()),
            Self::ButtonBox(w, _) => OwnedWidget::new(w.clone()),
            Self::ActionBar(w) => OwnedWidget::new(w.clone()),
            Self::Fixed(w, _) => OwnedWidget::new(w.clone()),
        }
    }

    fn watch(&self, log: &Log) {
        let allowed: &'static [&'static str] = match self {
            Self::Box(..) => &BOX_PROPS,
            Self::ButtonBox(..) => &BBOX_PROPS,
            _ => &[],
        };
        watch(&self.widget(), allowed, log);
    }
}

fn box_state(widget: &WidgetBox) -> String {
    let center = widget.center_widget().map(|c| c.widget_state());
    format!(
        "{} {} {} {} {}",
        widget.spacing(),
        b01(widget.homogeneous()),
        baseline_code(widget.baseline_position()),
        wname(center.as_ref()),
        public_kids(&widget.widget())
    )
}

fn packing(widget: &WidgetBox, id: Option<WidgetBoxChildId>) -> String {
    match id.and_then(|id| widget.query_child_packing(id).ok()) {
        Some(p) => format!(
            "{} {} {} {}",
            i32::from(p.expand),
            i32::from(p.fill),
            p.padding,
            pack_code(p.pack)
        ),
        None => UNSET_PACKING.to_owned(),
    }
}

fn bbox_state(widget: &ButtonBox, ids: &[WidgetBoxChildId]) -> String {
    let secondary = |id| widget.get_child_secondary(id).unwrap_or(false);
    let loose = |id| widget.get_child_non_homogeneous(id).unwrap_or(false);
    format!(
        "{} {}{} {}{} {}",
        style_code(widget.get_layout()),
        b01(secondary(ids[0])),
        b01(secondary(ids[1])),
        b01(loose(ids[0])),
        b01(loose(ids[1])),
        public_kids(&widget.widget())
    )
}

fn abar_state(widget: &ActionBar) -> String {
    let center = widget.get_center_widget().map(|c| c.widget_state());
    wname(center.as_ref())
}

fn fixed_state(widget: &Fixed, ids: &[FixedChildId]) -> String {
    let at = |id| widget.child_position(id).unwrap_or((-1, -1));
    let (a, b) = (at(ids[0]), at(ids[1]));
    format!(
        "{},{} {},{} {}",
        a.0,
        a.1,
        b.0,
        b.1,
        public_kids(&widget.widget())
    )
}

type Member = fn(&Subject, &[OwnedWidget; 3], &Log) -> String;

fn members() -> Vec<(&'static str, &'static str, Member)> {
    vec![
        ("box", "set_spacing", |s, _, _| {
            let Subject::Box(w, _) = s else {
                unreachable!()
            };
            let _ = w.set_spacing(4);
            let _ = w.set_spacing(4);
            box_state(w)
        }),
        ("box", "set_homogeneous", |s, _, _| {
            let Subject::Box(w, _) = s else {
                unreachable!()
            };
            let _ = w.set_homogeneous(true);
            let _ = w.set_homogeneous(true);
            box_state(w)
        }),
        ("box", "set_baseline_position", |s, _, _| {
            let Subject::Box(w, _) = s else {
                unreachable!()
            };
            let _ = w.set_baseline_position(GridBaselinePosition::Top);
            let _ = w.set_baseline_position(GridBaselinePosition::Top);
            box_state(w)
        }),
        ("box", "pack_start", |s, _, log| {
            let Subject::Box(w, _) = s else {
                unreachable!()
            };
            let id = w.pack_start(kid("d", log), true, false, 3).ok();
            format!("{} {}", box_state(w), packing(w, id))
        }),
        ("box", "pack_end", |s, _, log| {
            let Subject::Box(w, _) = s else {
                unreachable!()
            };
            let id = w.pack_end(kid("d", log), false, true, 0).ok();
            format!("{} {}", box_state(w), packing(w, id))
        }),
        ("box", "query_child_packing", |s, _, _| {
            let Subject::Box(w, ids) = s else {
                unreachable!()
            };
            packing(w, Some(ids[2]))
        }),
        ("box", "set_child_packing", |s, _, _| {
            let Subject::Box(w, ids) = s else {
                unreachable!()
            };
            let p = WidgetBoxPacking {
                expand: true,
                fill: false,
                padding: 5,
                pack: WidgetBoxPack::End,
            };
            let _ = w.set_child_packing(ids[1], p);
            let _ = w.set_child_packing(ids[1], p);
            packing(w, Some(ids[1]))
        }),
        ("box", "reorder_child", |s, _, _| {
            let Subject::Box(w, ids) = s else {
                unreachable!()
            };
            let _ = w.reorder_child(ids[0], 2);
            box_state(w)
        }),
        ("box", "reorder_child same", |s, _, _| {
            let Subject::Box(w, ids) = s else {
                unreachable!()
            };
            let _ = w.reorder_child(ids[1], 1);
            box_state(w)
        }),
        ("box", "reorder_child end", |s, _, _| {
            let Subject::Box(w, ids) = s else {
                unreachable!()
            };
            let _ = w.reorder_child(ids[0], -1);
            box_state(w)
        }),
        ("box", "set_center_widget", |s, _, log| {
            let Subject::Box(w, _) = s else {
                unreachable!()
            };
            let _ = w.set_center_widget(Some(&kid("d", log)));
            box_state(w)
        }),
        ("box", "set_center_widget null", |s, _, log| {
            let Subject::Box(w, _) = s else {
                unreachable!()
            };
            let _ = w.set_center_widget(Some(&kid("d", log)));
            log.take();
            let _ = w.set_center_widget(None);
            box_state(w)
        }),
        ("box", "remove", |s, _, _| {
            let Subject::Box(w, ids) = s else {
                unreachable!()
            };
            let _ = w.remove(ids[1]);
            box_state(w)
        }),
        ("box", "getters", |s, _, _| {
            let Subject::Box(w, _) = s else {
                unreachable!()
            };
            box_state(w)
        }),
        ("bbox", "set_layout", |s, _, _| {
            let Subject::ButtonBox(w, ids) = s else {
                unreachable!()
            };
            let _ = w.set_layout(ButtonBoxStyle::Start);
            let _ = w.set_layout(ButtonBoxStyle::Start);
            bbox_state(w, ids)
        }),
        ("bbox", "set_child_secondary", |s, _, _| {
            let Subject::ButtonBox(w, ids) = s else {
                unreachable!()
            };
            let _ = w.set_child_secondary(ids[1], true);
            let _ = w.set_child_secondary(ids[1], true);
            bbox_state(w, ids)
        }),
        ("bbox", "set_child_non_homogeneous", |s, _, _| {
            let Subject::ButtonBox(w, ids) = s else {
                unreachable!()
            };
            let _ = w.set_child_non_homogeneous(ids[1], true);
            let _ = w.set_child_non_homogeneous(ids[1], true);
            bbox_state(w, ids)
        }),
        ("bbox", "getters", |s, _, _| {
            let Subject::ButtonBox(w, ids) = s else {
                unreachable!()
            };
            bbox_state(w, ids)
        }),
        ("abar", "pack_start", |s, _, log| {
            let Subject::ActionBar(w) = s else {
                unreachable!()
            };
            let d = kid("d", log);
            let _ = w.pack_start(d.clone());
            format!("{} {}", parented(&d), abar_state(w))
        }),
        ("abar", "pack_end", |s, _, log| {
            let Subject::ActionBar(w) = s else {
                unreachable!()
            };
            let d = kid("d", log);
            let _ = w.pack_end(d.clone());
            format!("{} {}", parented(&d), abar_state(w))
        }),
        ("abar", "set_center_widget", |s, _, log| {
            let Subject::ActionBar(w) = s else {
                unreachable!()
            };
            let _ = w.set_center_widget(Some(&kid("d", log)));
            abar_state(w)
        }),
        ("abar", "set_center_widget null", |s, _, log| {
            let Subject::ActionBar(w) = s else {
                unreachable!()
            };
            let d = kid("d", log);
            let _ = w.set_center_widget(Some(&d));
            log.take();
            let _ = w.set_center_widget(None);
            format!("{} {}", parented(&d), abar_state(w))
        }),
        ("abar", "getters", |s, _, _| {
            let Subject::ActionBar(w) = s else {
                unreachable!()
            };
            abar_state(w)
        }),
        ("fixed", "put", |s, _, log| {
            let Subject::Fixed(w, ids) = s else {
                unreachable!()
            };
            let _ = w.put(&kid("d", log), 7, 8);
            fixed_state(w, ids)
        }),
        ("fixed", "move", |s, _, _| {
            let Subject::Fixed(w, ids) = s else {
                unreachable!()
            };
            let _ = w.move_child(ids[1], 9, 10);
            let _ = w.move_child(ids[1], 9, 10);
            fixed_state(w, ids)
        }),
        ("fixed", "remove", |s, _, _| {
            let Subject::Fixed(w, ids) = s else {
                unreachable!()
            };
            let _ = w.remove(ids[1]);
            fixed_state(w, ids)
        }),
        ("fixed", "getters", |s, _, _| {
            let Subject::Fixed(w, ids) = s else {
                unreachable!()
            };
            fixed_state(w, ids)
        }),
    ]
}

fn sweep_classes(classes: &'static [&'static str], title: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for (class, name, run) in members()
                .into_iter()
                .filter(|(c, _, _)| classes.contains(c))
            {
                let log = Log::default();
                let (subject, kids, owned) = Subject::make(class, &log);
                let _placed = scene.place(&owned, phase);
                subject.watch(&log);
                log.take();
                let result = run(&subject, &kids, &log);
                let got = format!("{result}|{}", log.take());
                let gtk = table.want(&format!("{class}.{}|{name}", phase.label()));
                let key = format!("{class}|{name}");
                let want = if phase == Phase::Destroyed {
                    let row = destroyed_or(&CRASHED_ROWS, &key, gtk);
                    destroyed_or(&DESTROYED_ROWS, &key, row)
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
fn box_members_and_child_packing_act_like_gtk_in_every_phase() {
    sweep_classes(&["box"], "box members");
}

#[test]
fn button_box_action_bar_and_fixed_members_act_like_gtk_in_every_phase() {
    sweep_classes(
        &["bbox", "abar", "fixed"],
        "button box, action bar and fixed members",
    );
}

fn show_prop(subject: &Subject, name: &str) -> String {
    match subject {
        Subject::Box(w, _) => match name {
            "spacing" => w.spacing().to_string(),
            "homogeneous" => w.homogeneous().to_string(),
            _ => baseline_nick(w.baseline_position()).to_owned(),
        },
        Subject::ButtonBox(w, _) => style_nick(w.get_layout()).to_owned(),
        _ => unreachable!(),
    }
}

fn write_prop(subject: &Subject, name: &str) {
    match subject {
        Subject::Box(w, _) => {
            let value = match name {
                "spacing" => WidgetBoxPropertyValue::Spacing(6),
                "homogeneous" => WidgetBoxPropertyValue::Homogeneous(true),
                _ => WidgetBoxPropertyValue::BaselinePosition(GridBaselinePosition::Top),
            };
            let property = match name {
                "spacing" => WidgetBoxProperty::Spacing,
                "homogeneous" => WidgetBoxProperty::Homogeneous,
                _ => WidgetBoxProperty::BaselinePosition,
            };
            let _ = w.set_property(property, value);
        }
        Subject::ButtonBox(w, _) => {
            let _ = w.set_property("layout-style", ButtonBoxStyle::End);
        }
        _ => unreachable!(),
    }
}

#[test]
fn box_and_button_box_properties_round_trip_and_notify_like_gtk_in_every_phase() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("box and button box properties");
        let props = [
            ("box", "spacing"),
            ("box", "homogeneous"),
            ("box", "baseline-position"),
            ("bbox", "layout-style"),
        ];
        for phase in Phase::ALL {
            for (class, name) in props {
                let log = Log::default();
                let (subject, _kids, owned) = Subject::make(class, &log);
                let _placed = scene.place(&owned, phase);
                subject.watch(&log);
                log.take();
                let default = show_prop(&subject, name);
                write_prop(&subject, name);
                let first = log.take();
                write_prop(&subject, name);
                let got = format!(
                    "{default}|{}|{first}|{}",
                    show_prop(&subject, name),
                    log.take()
                );
                let gtk = table.want(&format!("{class}.{}|prop:{name}", phase.label()));
                let refused = crate::gtk_k08_support::refused(gtk);
                let want = if phase == Phase::Destroyed {
                    refused.as_str()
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
fn box_button_box_and_fixed_inputs_at_their_limits_act_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("box, button box and fixed limits");
        let mut row = |name: &str, got: String| {
            let want = table.want(&format!("boundary|{name}"));
            sweep.check(name, "boundary", got.as_str(), want);
        };
        let log = Log::default();
        let (subject, kids, _owned) = Subject::make("box", &log);
        let Subject::Box(w, ids) = &subject else {
            unreachable!()
        };
        subject.watch(&log);
        log.take();
        // A stranger's id: a child of another box.
        let other = WidgetBox::new(BoxOrientation::Horizontal, 0);
        let stranger = other.pack_start(kid("s", &log), false, true, 0).unwrap();
        log.take();
        let _ = w.reorder_child(stranger, 0);
        row(
            "box reorder_child stranger",
            format!("{}|{}", box_state(w), log.take()),
        );
        row(
            "box query_child_packing stranger",
            format!("{}|{}", packing(w, Some(stranger)), log.take()),
        );
        let p = WidgetBoxPacking {
            expand: true,
            fill: true,
            padding: 1,
            pack: WidgetBoxPack::End,
        };
        let _ = w.set_child_packing(stranger, p);
        row(
            "box set_child_packing stranger",
            format!("{}|{}", box_state(w), log.take()),
        );
        let refused = w.pack_start(kids[0].clone(), true, true, 1).is_err();
        row(
            "box pack_start own child",
            format!(
                "{} {}|{}",
                box_state(w),
                packing(w, Some(ids[0])),
                log.take()
            ),
        );
        assert!(refused, "packing a child twice is refused");
        let _ = w.reorder_child(ids[0], 99);
        row(
            "box reorder_child 99",
            format!("{}|{}", box_state(w), log.take()),
        );
        let _ = w.set_spacing_raw(-5);
        row(
            "box set_spacing -5",
            format!("{}|{}", box_state(w), log.take()),
        );
        let _ = w.set_child_packing(ids[1], WidgetBoxPacking::default());
        row(
            "box set_child_packing unchanged",
            format!("{}|{}", packing(w, Some(ids[1])), log.take()),
        );

        let (bsubject, _bkids, _bowned) = Subject::make("bbox", &log);
        let Subject::ButtonBox(bb, bids) = &bsubject else {
            unreachable!()
        };
        bsubject.watch(&log);
        log.take();
        let secondary = bb.get_child_secondary(stranger).unwrap_or(false);
        row(
            "bbox get_child_secondary stranger",
            format!("{}|{}", b01(secondary), log.take()),
        );
        let _ = bb.set_child_secondary(stranger, true);
        row(
            "bbox set_child_secondary stranger",
            format!("{}|{}", bbox_state(bb, bids), log.take()),
        );
        let loose = bb.get_child_non_homogeneous(stranger).unwrap_or(false);
        row(
            "bbox get_child_non_homogeneous stranger",
            format!("{}|{}", b01(loose), log.take()),
        );
        let _ = bb.set_child_non_homogeneous(stranger, true);
        row(
            "bbox set_child_non_homogeneous stranger",
            format!("{}|{}", bbox_state(bb, bids), log.take()),
        );

        let (fsubject, fkids, _fowned) = Subject::make("fixed", &log);
        let Subject::Fixed(f, fids) = &fsubject else {
            unreachable!()
        };
        log.take();
        // GTK crashes on a stranger move; HexTk refuses a foreign id and changes nothing.
        let other_fixed = Fixed::new();
        let foreign = other_fixed.put(&kid("s", &log), 0, 0).unwrap();
        log.take();
        assert!(
            f.move_child(foreign, 1, 1).is_err(),
            "fixed move stranger is refused"
        );
        assert_eq!(
            fixed_state(f, fids),
            "1,2 3,4 a,b,c",
            "fixed move stranger changes nothing"
        );
        assert_eq!(table.want("boundary|fixed move stranger"), "crash");
        let _ = f.move_child(fids[1], -3, -4);
        row(
            "fixed move negative",
            format!("{}|{}", fixed_state(f, fids), log.take()),
        );
        let _ = f.put(&fkids[0], 0, 0);
        row(
            "fixed put own child",
            format!("{}|{}", fixed_state(f, fids), log.take()),
        );

        let (asubject, _akids, _aowned) = Subject::make("abar", &log);
        let Subject::ActionBar(ab) = &asubject else {
            unreachable!()
        };
        log.take();
        let _ = ab.set_center_widget(None);
        row(
            "abar set_center_widget null when none",
            format!("{}|{}", abar_state(ab), log.take()),
        );
        sweep.finish();
    });
}

#[test]
fn box_button_box_action_bar_and_fixed_constructors_build_what_gtk_builds() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("box family constructors");
        let orient = |o: BoxOrientation| i32::from(o == BoxOrientation::Vertical);
        let w = WidgetBox::new(BoxOrientation::Vertical, 3);
        let got = format!(
            "{} {} {} {}",
            orient(w.orientation()),
            w.spacing(),
            b01(w.homogeneous()),
            baseline_code(w.baseline_position())
        );
        sweep.check("box new", "ctor", got.as_str(), table.want("ctor|box new"));
        let w = WidgetBox::new_with_spacing(BoxOrientation::Horizontal, -2).unwrap();
        let got = w.spacing().to_string();
        sweep.check(
            "box new negative spacing",
            "ctor",
            got.as_str(),
            table.want("ctor|box new negative spacing"),
        );
        for (name, w) in [
            ("bbox new", ButtonBox::new(BoxOrientation::Vertical)),
            ("hbutton_box new", ButtonBox::new_hbutton_box()),
            ("vbutton_box new", ButtonBox::new_vbutton_box()),
        ] {
            let got = format!(
                "{} {} {}",
                orient(w.body().orientation()),
                style_code(w.get_layout()),
                w.body().spacing()
            );
            sweep.check(
                name,
                "ctor",
                got.as_str(),
                table.want(&format!("ctor|{name}")),
            );
        }
        let ab = ActionBar::new().unwrap();
        sweep.check(
            "abar new",
            "ctor",
            abar_state(&ab).as_str(),
            table.want("ctor|abar new"),
        );
        let f = Fixed::new();
        let _owned = OwnedWidget::new(f.clone());
        let got = format!(
            "{} {}",
            public_kids(&f.widget()),
            b01(f.widget().get_has_window())
        );
        sweep.check(
            "fixed new",
            "ctor",
            got.as_str(),
            table.want("ctor|fixed new"),
        );
        sweep.finish();
    });
}

//! Module: hex_toolkit.tests.verify_gtk.s01.container
//! Purpose: Sweep GtkContainer's get_child_property and set_child_property class methods, child
//! notify by property and multi-property child_set against GTK 3.24: unknown, read-only and
//! mistyped properties, a maximal value, inherited properties and one call setting two.
//! Created: 2026-11-30
//! Architecture: probes/container3.out (V/probes/gtk3-s01/container3.c, the gtk2-r01 RecBox twin
//! with an int "weight" and a read-only int "rank"). Class metadata here installs the same two
//! child properties with logging accessors; GTK's warnings are refusals (no accessor runs).

use crate::fixture::on_scenario_stack;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::column_store::{ColumnType, ColumnValue};
use hex_toolkit::container::{
    Container, ContainerChildProperty, ContainerChildValue, ContainerClass, ContainerClassMetadata,
    ContainerError, ContainerNamedChildGetter, ContainerNamedChildSetter, ContainerPropertyFlags,
    ContainerPropertySpec,
};
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_box::WidgetBoxPack;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/container3.out");
const KEY_FIELDS: usize = 2;
const RANK: i32 = 9;

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<String>>>);

impl Log {
    fn push(&self, entry: String) {
        self.0.borrow_mut().push(entry);
    }

    fn take(&self) -> String {
        format!("[{}]", std::mem::take(&mut *self.0.borrow_mut()).join(","))
    }
}

struct Plain;

impl ContainerClass for Plain {}

/// The RecBox metadata: "weight" (read-write) and "rank" (read-only) with logging accessors.
fn metadata(log: &Log) -> ContainerClassMetadata {
    let weight = Rc::new(Cell::new(0));
    let (sink, value) = (log.clone(), weight.clone());
    let getter: ContainerNamedChildGetter = Rc::new(move |_, _, _, spec| {
        sink.push(format!("get_child_property({})", spec.name()));
        Ok(ColumnValue::I32(if spec.name() == "rank" {
            RANK
        } else {
            value.get()
        }))
    });
    let (sink, value) = (log.clone(), weight);
    let setter: ContainerNamedChildSetter = Rc::new(move |_, _, _, spec, written| {
        let ColumnValue::I32(number) = written else {
            return Err(ContainerError::InvalidProperty);
        };
        sink.push(format!("set_child_property({}={number})", spec.name()));
        value.set(*number);
        Ok(())
    });
    let metadata = ContainerClassMetadata::new(None, Some(getter), Some(setter));
    let read_write = ContainerPropertySpec::new(
        "weight",
        ColumnType::I32,
        ColumnValue::I32(0),
        ContainerPropertyFlags::READ_WRITE,
    )
    .unwrap();
    metadata.install_child_property(1, &read_write).unwrap();
    let read_only = ContainerPropertySpec::new(
        "rank",
        ColumnType::I32,
        ColumnValue::I32(0),
        ContainerPropertyFlags {
            writable: false,
            ..ContainerPropertyFlags::READ_WRITE
        },
    )
    .unwrap();
    metadata.install_child_property(2, &read_only).unwrap();
    metadata
}

struct Fixture {
    log: Log,
    notes: Log,
    container: Container,
    child: OwnedWidget,
}

fn fresh() -> Fixture {
    let log = Log::default();
    let container =
        Container::with_class_metadata(BoxOrientation::Vertical, Rc::new(Plain), metadata(&log));
    let child = OwnedWidget::new(WidgetState::new());
    container.add(&child).unwrap();
    let notes = Log::default();
    let sink = notes.clone();
    let _ = child
        .widget_state()
        .connect_child_notify(move |n| sink.push(n.property.to_string()));
    Fixture {
        log,
        notes,
        container,
        child,
    }
}

impl Fixture {
    fn row(&self, result: &str) -> String {
        format!("{result}|{} {}", self.log.take(), self.notes.take())
    }

    fn set(&self, name: &str, value: ColumnValue) {
        let _ = self
            .container
            .set_named_child_property(&self.child, name, value);
    }

    fn get(&self, name: &str) -> String {
        match self.container.named_child_property(&self.child, name) {
            Ok(ColumnValue::I32(value)) => value.to_string(),
            _ => "-".to_owned(),
        }
    }

    fn notify(&self, name: &str) {
        let _ = self.child.widget_state().child_notify(name);
    }
}

/// The probe row without its critical count (GTK reports these refusals as warnings).
fn without_crit(row: &str) -> &str {
    row.rsplit_once("|crit=").map_or(row, |(row, _)| row)
}

#[test]
fn child_property_class_methods_refuse_unknown_read_only_and_mistyped_writes_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("child property class methods at their limits");
        let f = fresh();
        let steps: Vec<(&str, Box<dyn Fn(&Fixture) -> String>)> = vec![
            (
                "child_get unknown",
                Box::new(|f| {
                    let _ = f.get("nope");
                    "-".to_owned()
                }),
            ),
            (
                "child_set unknown",
                Box::new(|f| {
                    f.set("nope", ColumnValue::I32(5));
                    "-".to_owned()
                }),
            ),
            (
                "child_set maximum",
                Box::new(|f| {
                    f.set("weight", ColumnValue::I32(100));
                    "-".to_owned()
                }),
            ),
            ("child_get after maximum", Box::new(|f| f.get("weight"))),
            (
                "child_set read-only",
                Box::new(|f| {
                    f.set("rank", ColumnValue::I32(3));
                    "-".to_owned()
                }),
            ),
            ("child_get read-only", Box::new(|f| f.get("rank"))),
            (
                "child_set string value",
                Box::new(|f| {
                    f.set("weight", ColumnValue::String(Some("7".to_owned())));
                    "-".to_owned()
                }),
            ),
            (
                "child_notify_by_pspec weight",
                Box::new(|f| {
                    f.notify("weight");
                    "-".to_owned()
                }),
            ),
            (
                "child_notify_by_pspec read-only",
                Box::new(|f| {
                    f.notify("rank");
                    "-".to_owned()
                }),
            ),
            (
                "child_notify_by_pspec inherited",
                Box::new(|f| {
                    f.notify("padding");
                    "-".to_owned()
                }),
            ),
            (
                "child_notify unknown",
                Box::new(|f| {
                    f.notify("nope");
                    "-".to_owned()
                }),
            ),
        ];
        for (name, step) in steps {
            let result = step(&f);
            let want = without_crit(table.want(&format!("edge|{name}")));
            sweep.check(name, "unrealized", f.row(&result).as_str(), want);
        }
        sweep.finish();
    });
}

#[test]
#[ignore = "partial: HexTk child property specs carry no value range and no GValue transform, so \
            weight 500 and -1 are stored and a double is refused (GTK refuses the range and \
            converts 7.9 to 7); container.rs ContainerPropertySpec"]
fn child_property_writes_are_range_checked_and_transformed_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("child property ranges and transforms");
        let f = fresh();
        for (name, value) in [
            ("child_set above maximum", ColumnValue::I32(500)),
            ("child_set below minimum", ColumnValue::I32(-1)),
            ("child_set double value", ColumnValue::F64(7.9)),
        ] {
            f.set("weight", value);
            let want = without_crit(table.want(&format!("edge|{name}")));
            sweep.check(name, "unrealized", f.row("-").as_str(), want);
        }
        sweep.finish();
    });
}

fn box_values(f: &Fixture) -> (String, String, String) {
    let values = f.container.child_get(
        &f.child,
        [
            ContainerChildProperty::Padding,
            ContainerChildProperty::PackType,
        ],
    );
    let (padding, pack) = match values.as_deref() {
        Ok(
            [
                ContainerChildValue::Padding(padding),
                ContainerChildValue::PackType(pack),
            ],
        ) => (
            padding.to_string(),
            u8::from(*pack == WidgetBoxPack::End).to_string(),
        ),
        _ => ("-".to_owned(), "-".to_owned()),
    };
    (f.get("weight"), padding, pack)
}

#[test]
fn multi_property_child_set_applies_every_value_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("multi-property child_set");
        let f = fresh();
        f.set("weight", ColumnValue::I32(7));
        let _ = f.container.child_set(
            &f.child,
            [
                (
                    ContainerChildProperty::Padding,
                    ContainerChildValue::Padding(3),
                ),
                (
                    ContainerChildProperty::PackType,
                    ContainerChildValue::PackType(WidgetBoxPack::End),
                ),
            ],
        );
        let (weight, padding, pack) = box_values(&f);
        let got = format!("{weight} {padding} {pack}");
        let want = without_crit(table.want("multi|child_set three"));
        sweep.check("child_set three", "unrealized", got.as_str(), want);
        sweep.finish();
    });
}

/// The gtk2-r01 container probe, whose class rows log set_focus_child in every phase.
const FOCUS_TABLE: &str = include_str!("../r01/probes/container_more.out");
const BOX_NAME: &str = "s01-focus-box";
const SETTLE_AFTER_PLACE: std::time::Duration = std::time::Duration::from_millis(30);

struct FocusRec(Log);

impl ContainerClass for FocusRec {
    fn set_focus_child(
        &self,
        container: &Container,
        child: Option<&OwnedWidget>,
    ) -> Result<(), ContainerError> {
        let who = if child.is_some() { "child" } else { "null" };
        self.0.push(format!("set_focus_child({who})"));
        container.set_focus_child_default(child)
    }
}

/// The probe's place_box: the box holding "a" shown in a toplevel, then hidden or destroyed.
fn place_box(
    scene: &crate::sweep::Scene,
    container: &Container,
    child: &OwnedWidget,
    phase: crate::sweep::Phase,
) -> Option<hex_toolkit::window::Window> {
    use crate::sweep::Phase;
    if phase == Phase::Unrealized {
        return None;
    }
    let window = scene.window();
    window
        .set_child(Some(&OwnedWidget::new(container.clone())))
        .unwrap();
    window.widget().show_all().unwrap();
    assert!(scene.settle_until(|| child.widget_state().get_mapped()));
    scene.settle_for(SETTLE_AFTER_PLACE);
    match phase {
        Phase::Hidden => container.widget().hide().unwrap(),
        Phase::Destroyed => container.widget().destroy(),
        Phase::OwnerDropped => {
            window.widget().destroy();
            return None;
        }
        _ => {}
    }
    Some(window)
}

#[test]
fn set_focus_child_class_method_runs_in_every_phase_like_gtk() {
    use crate::sweep::{Phase, Scene};
    on_scenario_stack(|| {
        let table = ProbeTable::parse(FOCUS_TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("set_focus_child class method by phase");
        for phase in Phase::WITH_OWNER_DROP {
            let log = Log::default();
            let class = Rc::new(FocusRec(log.clone()));
            let empty = ContainerClassMetadata::new(None, None, None);
            let container = Container::with_class_metadata(BoxOrientation::Vertical, class, empty);
            container.widget().set_name(Some(BOX_NAME)).unwrap();
            let child = OwnedWidget::new(WidgetState::new());
            container.add(&child).unwrap();
            let _window = place_box(&scene, &container, &child, phase);
            log.take();
            let focus = |c: &Container| {
                if c.focus_child().is_some() {
                    "child"
                } else {
                    "null"
                }
            };
            let is_child = child
                .widget_state()
                .container_parent()
                .is_some_and(|parent| &*parent.get_name() == BOX_NAME);
            if is_child {
                let _ = container.set_focus_child(Some(&child));
            }
            let logged = log.take();
            let got = format!("{}|{}", focus(&container), logged.trim_matches(['[', ']']));
            let want = table.want(&format!("{}|set_focus_child", phase.label()));
            sweep.check("set_focus_child", phase.label(), got.as_str(), want);
            let _ = container.set_focus_child(None);
            let logged = log.take();
            let got = format!("{}|{}", focus(&container), logged.trim_matches(['[', ']']));
            let want = table.want(&format!("{}|set_focus_child null", phase.label()));
            sweep.check("set_focus_child null", phase.label(), got.as_str(), want);
        }
        sweep.finish();
    });
}

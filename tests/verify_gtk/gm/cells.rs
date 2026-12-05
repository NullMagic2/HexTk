//! Module: hex_toolkit.tests.verify_gtk.gm.cells
//! Purpose: Check CellAreaClass install_cell_property, find_cell_property and list_cell_properties
//! and the cell property dispatch they enable against GTK 3.24.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/cellprop.out (V/probes/gtk-missing/cellprop.c). The C class
//! tree (GtkCellArea, GtkCellAreaBox, a logging box subclass, its subclass, a handler-less and a
//! get-only GtkCellArea subclass) is built from explicit CellAreaClass objects with the same
//! handlers; values print as g_strdup_value_contents does. A refused get prints the zeroed GValue
//! GTK's warning path leaves.

use crate::fixture::on_scenario_stack;
use crate::gtk_gm_support::Log;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::cell_area::{
    CellArea, CellAreaBox, CellAreaClass, CellPropertyFlags, CellPropertyGetter,
    CellPropertySetter, CellPropertySpec,
};
use hex_toolkit::cell_renderer::{CellRenderer, CellRendererId, CellRendererText};
use hex_toolkit::column_store::{ColumnType, ColumnValue};
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/cellprop.out");
const KEY_FIELDS: usize = 3;
const CELL_KEY_FIELDS: usize = 2;
const SPEC_DEFAULT: i32 = 5;

struct Classes {
    base: CellAreaClass,
    box_class: CellAreaClass,
    probe: CellAreaClass,
    child: CellAreaClass,
    bare: CellAreaClass,
    readonly: CellAreaClass,
}

impl Classes {
    fn named(&self, class: &CellAreaClass) -> &'static str {
        [
            (&self.base, "base"),
            (&self.box_class, "box"),
            (&self.probe, "probe"),
            (&self.child, "child"),
            (&self.bare, "bare"),
        ]
        .into_iter()
        .find(|(candidate, _)| *candidate == class)
        .map_or("readonly", |(_, name)| name)
    }
}

/// g_strdup_value_contents of the values the probe prints.
fn shown(value: &ColumnValue) -> String {
    match value {
        ColumnValue::Bool(true) => "TRUE".to_owned(),
        ColumnValue::Bool(false) => "FALSE".to_owned(),
        ColumnValue::I32(value) => value.to_string(),
        ColumnValue::String(Some(text)) => format!("\"{text}\""),
        ColumnValue::String(None) => "NULL".to_owned(),
        other => format!("{other:?}"),
    }
}

type Store = Rc<RefCell<Vec<(CellRendererId, u32, ColumnValue)>>>;

/// The probe's p_set / p_get: log, then store per renderer and ID or answer the default.
fn handlers(
    log: &Log,
    store: &Store,
    child: Rc<RefCell<Option<CellAreaClass>>>,
) -> (CellPropertyGetter, CellPropertySetter) {
    let type_name = move |area: &CellArea| {
        let is_child = child.borrow().as_ref() == Some(&area.get_class());
        if is_child { "ChildArea" } else { "ProbeArea" }
    };
    let type_name = Rc::new(type_name);
    let (sink, stored, named) = (log.clone(), store.clone(), type_name.clone());
    let getter: CellPropertyGetter = Rc::new(move |area, renderer, id, spec| {
        sink.push(format!("get:{}:{id}:{}", named(area), spec.name()));
        let found = stored
            .borrow()
            .iter()
            .find(|(cell, key, _)| *cell == renderer.id() && *key == id)
            .map(|(_, _, value)| value.clone());
        Ok(found.unwrap_or_else(|| spec.default_value()))
    });
    let (sink, stored) = (log.clone(), store.clone());
    let setter: CellPropertySetter = Rc::new(move |area, renderer, id, spec, value| {
        sink.push(format!(
            "set:{}:{id}:{}:{}",
            type_name(area),
            spec.name(),
            shown(value)
        ));
        let mut stored = stored.borrow_mut();
        stored.retain(|(cell, key, _)| !(*cell == renderer.id() && *key == id));
        stored.push((renderer.id(), id, value.clone()));
        Ok(())
    });
    (getter, setter)
}

fn int_spec(name: &str, flags: CellPropertyFlags) -> CellPropertySpec {
    CellPropertySpec::new(name, ColumnType::I32, ColumnValue::I32(SPEC_DEFAULT), flags).unwrap()
}

fn bool_spec(name: &str) -> CellPropertySpec {
    let flags = CellPropertyFlags::READ_WRITE;
    CellPropertySpec::new(name, ColumnType::Bool, ColumnValue::Bool(false), flags).unwrap()
}

fn found(class: &CellAreaClass, name: &str) -> String {
    class
        .find_cell_property(name)
        .map_or("null".to_owned(), |spec| spec.name().to_owned())
}

fn names_of(class: &CellAreaClass) -> String {
    let all = class.list_cell_properties();
    let names: Vec<&str> = all.iter().map(CellPropertySpec::name).collect();
    format!("{} {}", all.len(), names.join(","))
}

/// The value GTK's cell_get_property leaves in an unset GValue of the type after a refusal.
fn zeroed(value_type: &ColumnType) -> String {
    match value_type {
        ColumnType::Bool => "FALSE".to_owned(),
        ColumnType::I32 => "0".to_owned(),
        _ => "NULL".to_owned(),
    }
}

struct Rows<'a> {
    table: ProbeTable,
    cells: ProbeTable,
    sweep: Sweep,
    classes: &'a Classes,
    log: Log,
}

impl Rows<'_> {
    fn cls(&mut self, class: &CellAreaClass, step: &str, name: &str) {
        let label = self.classes.named(class);
        let got = format!("{}|{}", found(class, name), names_of(class));
        let want = self.table.want(&format!("cls|{label}|{step}")).to_owned();
        self.sweep.check(step, label, got, want);
    }

    fn install(&mut self, class: &CellAreaClass, step: &str, id: u32, spec: &CellPropertySpec) {
        let _ = class.install_cell_property(id, spec);
        self.cls(class, step, spec.name());
    }

    fn cell(&mut self, step: &str, value: String) {
        let got = format!("{value}|{}", self.log.take());
        let want = self.cells.want(&format!("cell|{step}")).to_owned();
        self.sweep.check(step, "cell", got, want);
    }

    fn set(
        &mut self,
        area: &CellArea,
        renderer: &CellRenderer,
        step: &str,
        name: &str,
        value: ColumnValue,
    ) {
        let _ = area.cell_set_property_value(renderer, name, &value);
        self.cell(step, "-".to_owned());
    }

    fn get(
        &mut self,
        area: &CellArea,
        renderer: &CellRenderer,
        step: &str,
        name: &str,
        value_type: ColumnType,
    ) {
        let value = area
            .cell_get_property_value(renderer, name)
            .map_or_else(|_| zeroed(&value_type), |value| shown(&value));
        self.cell(step, value);
    }
}

#[test]
fn cell_area_class_installs_lists_and_dispatches_cell_properties_like_gtk() {
    on_scenario_stack(|| {
        let log = Log::default();
        let store: Store = Rc::default();
        let child_slot = Rc::new(RefCell::new(None));
        let (getter, setter) = handlers(&log, &store, child_slot.clone());
        let box_class = CellAreaClass::new_box();
        let base = box_class.parent().unwrap();
        let probe = CellAreaClass::new_subclass(&box_class, Some(getter.clone()), Some(setter));
        let child = CellAreaClass::new_subclass(&probe, None, None);
        child_slot.replace(Some(child.clone()));
        let classes = Classes {
            bare: CellAreaClass::new_subclass(&base, None, None),
            readonly: CellAreaClass::new_subclass(&base, Some(getter), None),
            base,
            box_class,
            probe,
            child,
        };
        let c = &classes;
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut rows = Rows {
            table,
            cells: ProbeTable::parse(TABLE, CELL_KEY_FIELDS),
            sweep: Sweep::new("cell area class properties"),
            classes: c,
            log: log.clone(),
        };
        for class in [
            &c.base,
            &c.box_class,
            &c.probe,
            &c.child,
            &c.bare,
            &c.readonly,
        ] {
            rows.cls(class, "fresh", "expand");
        }
        for name in ["9bad", "", "a b", "-lead"] {
            let made = CellPropertySpec::new(
                name,
                ColumnType::I32,
                ColumnValue::I32(0),
                CellPropertyFlags::READ_WRITE,
            );
            let got = if made.is_ok() { "made|-" } else { "null|-" };
            let step = format!("spec name '{name}'");
            let want = rows.table.want(&format!("cls|base|{step}")).to_owned();
            rows.sweep.check(&step, "spec", got.to_owned(), want);
        }
        // An area of the probe class exists before the installs.
        let area = CellAreaBox::new_with_class(&c.probe).unwrap().area();
        let cell = CellRendererText::new().renderer();
        let loose = CellRendererText::new().renderer();
        area.add(&cell).unwrap();
        let rw = CellPropertyFlags::READ_WRITE;
        rows.install(&c.probe, "install weight 1", 1, &int_spec("weight", rw));
        let zeta = CellPropertySpec::new(
            "zeta",
            ColumnType::String,
            ColumnValue::String(Some("z".to_owned())),
            rw,
        )
        .unwrap();
        rows.install(&c.probe, "install zeta 2", 2, &zeta);
        rows.install(&c.probe, "install alpha 3", 3, &bool_spec("alpha"));
        rows.cls(&c.child, "after parent installs", "weight");
        rows.install(&c.probe, "install id 0", 0, &int_spec("zero", rw));
        rows.install(
            &c.probe,
            "install weight again 4",
            4,
            &int_spec("weight", rw),
        );
        rows.install(&c.probe, "install expand 5", 5, &bool_spec("expand"));
        let construct = CellPropertyFlags {
            construct: true,
            ..rw
        };
        rows.install(
            &c.probe,
            "install construct 6",
            6,
            &int_spec("built", construct),
        );
        let construct_only = CellPropertyFlags {
            construct_only: true,
            ..rw
        };
        rows.install(
            &c.probe,
            "install construct-only 7",
            7,
            &int_spec("fixed", construct_only),
        );
        let solo = int_spec("solo", rw);
        rows.install(&c.probe, "install solo 9", 9, &solo);
        rows.install(&c.child, "install installed solo 8", 8, &solo);
        assert_eq!(
            solo.property_id(),
            Some(9),
            "a claimed spec keeps its first ID"
        );
        rows.install(
            &c.probe,
            "install under_score 10",
            10,
            &int_spec("under_score", rw),
        );
        rows.cls(&c.probe, "find under_score", "under_score");
        rows.cls(&c.probe, "find bogus", "bogus");
        rows.install(
            &c.probe,
            "install readonly ro 11",
            11,
            &int_spec("ro", CellPropertyFlags::READ_ONLY),
        );
        rows.install(
            &c.probe,
            "install writeonly wo 12",
            12,
            &int_spec("wo", CellPropertyFlags::WRITE_ONLY),
        );
        rows.install(&c.child, "install own 1", 1, &int_spec("own", rw));
        rows.install(&c.bare, "install rw 1", 1, &int_spec("rw", rw));
        rows.install(
            &c.bare,
            "install readable 2",
            2,
            &int_spec("readable", CellPropertyFlags::READ_ONLY),
        );
        rows.install(
            &c.bare,
            "install writable 3",
            3,
            &int_spec("writable", CellPropertyFlags::WRITE_ONLY),
        );
        rows.install(
            &c.readonly,
            "install readable 1",
            1,
            &int_spec("readable", CellPropertyFlags::READ_ONLY),
        );
        rows.install(&c.readonly, "install rw 2", 2, &int_spec("rw", rw));
        rows.install(
            &c.readonly,
            "install writable 3",
            3,
            &int_spec("writable", CellPropertyFlags::WRITE_ONLY),
        );
        rows.install(
            &c.base,
            "install readable 1",
            1,
            &int_spec("readable", CellPropertyFlags::READ_ONLY),
        );
        rows.install(&c.box_class, "install extra 20", 20, &bool_spec("extra"));
        rows.cls(&c.probe, "after box install", "extra");
        rows.cls(&c.child, "after box install", "extra");
        rows.cls(&c.base, "after box install", "extra");
        // Dispatch through the area made before the installs.
        log.take();
        let (int, boolean) = (ColumnType::I32, ColumnType::Bool);
        rows.set(&area, &cell, "set weight 7", "weight", ColumnValue::I32(7));
        rows.get(&area, &cell, "get weight", "weight", int.clone());
        rows.get(&area, &cell, "get alpha default", "alpha", boolean.clone());
        rows.get(&area, &cell, "get zeta default", "zeta", ColumnType::String);
        rows.set(
            &area,
            &cell,
            "set under_score 3",
            "under_score",
            ColumnValue::I32(3),
        );
        rows.get(&area, &cell, "get under-score", "under-score", int.clone());
        rows.set(
            &area,
            &cell,
            "set expand true",
            "expand",
            ColumnValue::Bool(true),
        );
        rows.get(&area, &cell, "get expand", "expand", boolean.clone());
        rows.set(
            &area,
            &cell,
            "set extra true",
            "extra",
            ColumnValue::Bool(true),
        );
        rows.get(&area, &cell, "get extra", "extra", boolean.clone());
        let heavy = ColumnValue::String(Some("heavy".to_owned()));
        rows.set(&area, &cell, "set weight wrong type", "weight", heavy);
        rows.get(
            &area,
            &cell,
            "get weight after wrong type",
            "weight",
            int.clone(),
        );
        rows.set(&area, &cell, "set bogus", "bogus", ColumnValue::I32(1));
        rows.set(&area, &cell, "set ro", "ro", ColumnValue::I32(1));
        rows.get(&area, &cell, "get ro", "ro", int.clone());
        rows.set(&area, &cell, "set wo 4", "wo", ColumnValue::I32(4));
        rows.get(&area, &cell, "get wo", "wo", int.clone());
        rows.set(
            &area,
            &loose,
            "set weight on loose",
            "weight",
            ColumnValue::I32(9),
        );
        rows.get(&area, &loose, "get weight on loose", "weight", int.clone());
        rows.set(
            &area,
            &cell,
            "set own on probe area",
            "own",
            ColumnValue::I32(1),
        );
        // Lifecycle: an install after the area was dropped, then an area of the subclass.
        drop(area);
        rows.install(
            &c.probe,
            "install late 13 after area dropped",
            13,
            &int_spec("late", rw),
        );
        let area = CellAreaBox::new_with_class(&c.child).unwrap().area();
        area.add(&cell).unwrap();
        log.take();
        rows.set(
            &area,
            &cell,
            "child set late 2",
            "late",
            ColumnValue::I32(2),
        );
        rows.get(&area, &cell, "child get late", "late", int.clone());
        rows.set(&area, &cell, "child set own 6", "own", ColumnValue::I32(6));
        rows.get(&area, &cell, "child get own", "own", int);
        drop(area);
        rows.cls(&c.probe, "after every area dropped", "late");
        rows.sweep.finish();
    });
}

#[test]
fn box_areas_of_one_class_share_its_registry_and_default_areas_have_their_own() {
    on_scenario_stack(|| {
        let shared = CellAreaClass::new_box();
        let first = CellAreaBox::new_with_class(&shared).unwrap().area();
        let second = CellAreaBox::new_with_class(&shared).unwrap().area();
        let own = CellAreaBox::new().unwrap().area();
        assert!(first.get_class() == shared && second.get_class() == shared);
        assert!(own.get_class() != shared && own.get_class().is_box());
        let base = shared.parent().unwrap();
        assert!(!base.is_box());
        assert!(
            CellAreaBox::new_with_class(&base).is_err(),
            "a box area needs a box class"
        );
        // Box packing through the generic API: the same storage as the typed packing setters.
        let cell = CellRendererText::new().renderer();
        first.add(&cell).unwrap();
        let pack_type = shared.find_cell_property("pack_type").unwrap();
        let ColumnType::Enumeration(pack) = pack_type.value_type().clone() else {
            panic!("pack-type is an enumeration");
        };
        let end = ColumnValue::Enumeration {
            type_: pack,
            value: 1,
        };
        first
            .cell_set_property_value(&cell, "pack-type", &end)
            .unwrap();
        let got = first.cell_get_property_value(&cell, "pack-type").unwrap();
        assert!(matches!(got, ColumnValue::Enumeration { value: 1, .. }));
        let fixed = first.cell_get_property_value(&cell, "fixed-size").unwrap();
        assert!(matches!(fixed, ColumnValue::Bool(true)), "the box default");
        let ids: Vec<Option<u32>> = shared
            .list_cell_properties()
            .iter()
            .map(CellPropertySpec::property_id)
            .collect();
        assert_eq!(
            ids,
            [Some(1), Some(2), Some(3), Some(4)],
            "GtkCellAreaBox's IDs"
        );
    });
}

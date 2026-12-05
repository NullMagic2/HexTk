//! Module: hex_toolkit.tests.verify_gtk.r06.path
//! Purpose: Check GtkWidgetPath lifecycles against GTK 3.24: every accessor of a two-element
//! path (GtkWindow > GtkLabel with classes, a region, a state, names and siblings) fresh, as the
//! copy a standalone style context keeps after the caller edits its path, through a second
//! reference after the first is released, and as a copy after the original is freed; every
//! mutator in those states; empty-path copy, ref, unref, prepend and append.
//! Created: 2026-11-28
//! Architecture: probes/path.out (V/probes/gtk2-r06/path.c). A context without a path answers
//! None where GTK returns a NULL path; its rows are GTK's NULL-path defaults.

use crate::gtk_k07_support::{list, text};
use crate::gtk_r06_support::KEY_FIELDS;
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::style_context::StyleContext;
use hex_toolkit::widget_path::{
    WidgetPath, WidgetPathNames, WidgetPathRegionFlags, WidgetPathState, WidgetPathType,
    WidgetPathTypes,
};

const TABLE: &str = include_str!("probes/path.out");
const LEAF: i32 = -1;
const BEFORE_LEAF: i32 = -2;

struct Types {
    widget: WidgetPathType,
    window: WidgetPathType,
    boxed: WidgetPathType,
    label: WidgetPathType,
    button: WidgetPathType,
}

impl Types {
    fn new() -> Self {
        let types = WidgetPathTypes::new();
        let widget = types.register("GtkWidget", None).unwrap();
        let container = types.register("GtkContainer", Some(&widget)).unwrap();
        let bin = types.register("GtkBin", Some(&container)).unwrap();
        let misc = types.register("GtkMisc", Some(&widget)).unwrap();
        Self {
            window: types.register("GtkWindow", Some(&bin)).unwrap(),
            boxed: types.register("GtkBox", Some(&container)).unwrap(),
            label: types.register("GtkLabel", Some(&misc)).unwrap(),
            button: types.register("GtkButton", Some(&bin)).unwrap(),
            widget,
        }
    }

    /// The probe's two(): GtkWindow.w > GtkLabel from a button/label sibling list.
    fn two(&self) -> WidgetPath {
        let path = WidgetPath::new();
        path.append_type(&self.window).unwrap();
        path.iter_add_class(0, "w").unwrap();
        let siblings = WidgetPath::new();
        siblings.append_type(&self.button).unwrap();
        siblings.append_type(&self.label).unwrap();
        path.append_with_siblings(&siblings, 1).unwrap();
        siblings.unref();
        path.iter_add_class(LEAF, "a").unwrap();
        path.iter_add_class(LEAF, "b").unwrap();
        path.iter_add_region(LEAF, "row", WidgetPathRegionFlags::EVEN)
            .unwrap();
        path.iter_set_state(LEAF, WidgetPathState::PRELIGHT)
            .unwrap();
        path.iter_set_object_name(LEAF, Some("label")).unwrap();
        path.iter_set_name(LEAF, "lbl").unwrap();
        path
    }
}

struct Rows<'a> {
    sweep: &'a mut Sweep,
    table: &'a ProbeTable,
}

impl Rows<'_> {
    fn check(&mut self, member: &str, step: &str, got: impl Into<String>) {
        let key = format!("{member}|{step}");
        let want = self.table.want(&key).to_owned();
        self.sweep.check(&key, "probe", got.into(), want);
    }
}

fn flag(value: bool) -> String {
    value.to_string()
}

fn region(found: Option<WidgetPathRegionFlags>) -> String {
    match found {
        Some(flags) => format!("true 0x{:x}", flags.bits()),
        None => "false 0x0".to_owned(),
    }
}

/// The probe's dump(); a missing path answers GTK's NULL-path defaults.
fn dump(rows: &mut Rows, types: &Types, step: &str, path: Option<&WidgetPath>) {
    let names = WidgetPathNames::new();
    let qname = names.intern("lbl");
    let qclass = names.intern("a");
    let qregion = names.intern("row");
    let Some(path) = path else {
        for (member, value) in [
            ("length", "0"),
            ("get_object_type", "(null)"),
            ("has_parent", "false"),
            ("is_type", "false"),
            ("iter_get_object_type", "(null)"),
            ("iter_get_object_name", "null"),
            ("iter_get_name", "null"),
            ("iter_has_name", "false"),
            ("iter_has_qname", "false"),
            ("iter_get_state", "0x0"),
            ("iter_get_sibling_index", "0"),
            ("iter_get_siblings", "null"),
            ("iter_has_class", "false"),
            ("iter_has_qclass", "false"),
            ("iter_list_classes", "[]"),
            ("iter_has_region", "false 0x0"),
            ("iter_has_qregion", "false 0x0"),
            ("iter_list_regions", "[]"),
            ("to_string", "(null)"),
        ] {
            rows.check(member, step, value);
        }
        return;
    };
    let type_name = |value: Option<WidgetPathType>| {
        value.map_or("(null)".to_owned(), |type_| type_.name().to_owned())
    };
    rows.check("length", step, path.length().to_string());
    rows.check("get_object_type", step, type_name(path.get_object_type()));
    rows.check("has_parent", step, flag(path.has_parent(&types.window)));
    rows.check("is_type", step, flag(path.is_type(&types.widget)));
    rows.check(
        "iter_get_object_type",
        step,
        type_name(path.iter_get_object_type(LEAF).ok()),
    );
    let quark = |value: Option<hex_toolkit::widget_path::WidgetPathQuark>| {
        text(value.as_ref().map(|quark| quark.as_str()))
    };
    rows.check(
        "iter_get_object_name",
        step,
        quark(path.iter_get_object_name(LEAF).unwrap()),
    );
    rows.check(
        "iter_get_name",
        step,
        quark(path.iter_get_name(LEAF).unwrap()),
    );
    rows.check(
        "iter_has_name",
        step,
        flag(path.iter_has_name(LEAF, "lbl").unwrap()),
    );
    rows.check(
        "iter_has_qname",
        step,
        flag(path.iter_has_qname(LEAF, &qname).unwrap()),
    );
    rows.check(
        "iter_get_state",
        step,
        format!("0x{:x}", path.iter_get_state(LEAF).unwrap().bits()),
    );
    rows.check(
        "iter_get_sibling_index",
        step,
        path.iter_get_sibling_index(LEAF).unwrap().to_string(),
    );
    rows.check(
        "iter_get_siblings",
        step,
        path.iter_get_siblings(LEAF)
            .unwrap()
            .map_or("null".to_owned(), |siblings| siblings.length().to_string()),
    );
    rows.check(
        "iter_has_class",
        step,
        flag(path.iter_has_class(LEAF, "a").unwrap()),
    );
    rows.check(
        "iter_has_qclass",
        step,
        flag(path.iter_has_qclass(LEAF, &qclass).unwrap()),
    );
    let quarks = |values: Vec<hex_toolkit::widget_path::WidgetPathQuark>| {
        let names: Vec<&str> = values.iter().map(|quark| quark.as_str()).collect();
        list(&names)
    };
    rows.check(
        "iter_list_classes",
        step,
        quarks(path.iter_list_classes(LEAF).unwrap()),
    );
    rows.check(
        "iter_has_region",
        step,
        region(path.iter_has_region(LEAF, "row").unwrap()),
    );
    rows.check(
        "iter_has_qregion",
        step,
        region(path.iter_has_qregion(LEAF, &qregion).unwrap()),
    );
    rows.check(
        "iter_list_regions",
        step,
        quarks(path.iter_list_regions(LEAF).unwrap()),
    );
    rows.check("to_string", step, path.to_string());
}

/// The probe's mutate(): every mutator once, the accessors, then the clears before the leaf.
fn mutate(rows: &mut Rows, types: &Types, step: &str, path: &WidgetPath) {
    path.iter_add_class(LEAF, "c").unwrap();
    path.iter_remove_class(LEAF, "b").unwrap();
    path.iter_add_region(LEAF, "column", WidgetPathRegionFlags::ODD)
        .unwrap();
    path.iter_remove_region(LEAF, "row").unwrap();
    path.iter_set_object_name(LEAF, Some("renamed")).unwrap();
    path.iter_set_name(LEAF, "nm").unwrap();
    path.iter_set_state(LEAF, WidgetPathState::SELECTED)
        .unwrap();
    path.iter_set_object_type(0, &types.boxed).unwrap();
    path.prepend_type(&types.window).unwrap();
    path.append_type(&types.button).unwrap();
    dump(rows, types, step, Some(path));
    path.iter_clear_classes(BEFORE_LEAF).unwrap();
    path.iter_clear_regions(BEFORE_LEAF).unwrap();
    let quarks = |values: Vec<hex_toolkit::widget_path::WidgetPathQuark>| {
        let names: Vec<&str> = values.iter().map(|quark| quark.as_str()).collect();
        list(&names)
    };
    rows.check(
        "iter_clear_classes",
        step,
        quarks(path.iter_list_classes(BEFORE_LEAF).unwrap()),
    );
    rows.check(
        "iter_clear_regions",
        step,
        quarks(path.iter_list_regions(BEFORE_LEAF).unwrap()),
    );
}

#[test]
fn context_copies_references_and_copies_keep_their_paths_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let types = Types::new();
    let mut sweep = Sweep::new("widget path lifecycles");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let path = types.two();
    dump(&mut rows, &types, "fresh", Some(&path));
    let context = StyleContext::new_standalone().unwrap();
    context.set_path(&path).unwrap();
    mutate(&mut rows, &types, "set path then edited", &path);
    dump(
        &mut rows,
        &types,
        "context copy",
        context.get_path().as_ref(),
    );
    drop(context);
    let fresh = StyleContext::new_standalone().unwrap();
    dump(
        &mut rows,
        &types,
        "fresh context",
        fresh.get_path().as_ref(),
    );
    path.unref();

    let path = types.two();
    let second = path.r#ref();
    path.iter_add_class(LEAF, "shared").unwrap();
    let shared = second.iter_has_class(LEAF, "shared").unwrap();
    path.iter_remove_class(LEAF, "shared").unwrap();
    rows.check("ref", "same", if shared { "same" } else { "other" });
    path.unref();
    dump(&mut rows, &types, "ref after unref", Some(&second));
    mutate(&mut rows, &types, "ref edited", &second);
    second.unref();

    let path = types.two();
    let copy = path.copy();
    path.iter_add_class(LEAF, "late").unwrap();
    rows.check(
        "copy",
        "independent",
        flag(copy.iter_has_class(LEAF, "late").unwrap()),
    );
    path.free();
    dump(&mut rows, &types, "copy after free", Some(&copy));
    mutate(&mut rows, &types, "copy edited", &copy);
    copy.free();
    sweep.finish();
}

#[test]
fn empty_paths_copy_reference_and_grow_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let types = Types::new();
    let mut sweep = Sweep::new("empty widget paths");
    let mut rows = Rows {
        sweep: &mut sweep,
        table: &table,
    };
    let empty = WidgetPath::new();
    let copy = empty.copy();
    rows.check("copy", "empty", copy.length().to_string());
    let second = empty.r#ref();
    second.unref();
    rows.check("unref", "empty", empty.length().to_string());
    empty.prepend_type(&types.label).unwrap();
    rows.check(
        "prepend_type",
        "empty",
        format!(
            "{} {}",
            empty.length(),
            empty
                .get_object_type()
                .map_or("(null)".to_owned(), |type_| type_.name().to_owned())
        ),
    );
    rows.check(
        "append_type",
        "index",
        empty.append_type(&types.button).unwrap().to_string(),
    );
    copy.free();
    empty.free();
    sweep.finish();
}

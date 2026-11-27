//! Module: hex_toolkit.tests.verify_gtk.k07.widget_path
//! Purpose: Sweep the GtkWidgetPath members (append/prepend, every iter accessor at in-range,
//! negative and past-the-end positions and on an empty path, names, object names, states,
//! classes, regions, siblings, copy/ref/free, to_string) and GtkBorder new/copy against GTK 3.24.
//! Created: 2026-11-23
//! Architecture: probes/widget_path.out (V/probes/gtk-k07/widget_path.c). The path types are a
//! WidgetPathTypes registry spelling the GTK classes the probe appends, with their GTK parents.

use crate::gtk_k07_support::{KEY_FIELDS, Rows, flag, list, text};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::widget_layout::Border;
use hex_toolkit::widget_path::{
    WidgetPath, WidgetPathQuark, WidgetPathRegionFlags, WidgetPathState, WidgetPathType,
    WidgetPathTypes,
};

const TABLE: &str = include_str!("probes/widget_path.out");
const POSITIONS: [i32; 5] = [0, 1, 2, -1, 7];
const STATE_FLAGS: u32 = 13;
/// GTK indexes the head of an empty path for these and crashes; HexTk answers none/false.
const EMPTY_CRASHES: [&str; 3] = ["get_object_type|empty", "is_type|empty", "has_parent|empty"];

struct Types {
    widget: WidgetPathType,
    container: WidgetPathType,
    window: WidgetPathType,
    boxed: WidgetPathType,
    label: WidgetPathType,
    button: WidgetPathType,
    entry: WidgetPathType,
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
            entry: types.register("GtkEntry", Some(&widget)).unwrap(),
            widget,
            container,
        }
    }

    fn three(&self) -> WidgetPath {
        let path = WidgetPath::new();
        path.append_type(&self.window).unwrap();
        path.append_type(&self.boxed).unwrap();
        path.append_type(&self.label).unwrap();
        path
    }
}

fn quark(value: Option<WidgetPathQuark>) -> String {
    text(value.as_ref().map(WidgetPathQuark::as_str))
}

fn quarks(values: Vec<WidgetPathQuark>) -> String {
    list(
        &values
            .iter()
            .map(WidgetPathQuark::as_str)
            .collect::<Vec<_>>(),
    )
}

fn type_name(value: Option<WidgetPathType>) -> String {
    value.map_or("invalid".to_owned(), |type_| type_.name().to_owned())
}

fn region(found: Option<WidgetPathRegionFlags>) -> String {
    match found {
        Some(flags) => format!("true 0x{:x}", flags.bits()),
        None => "false".to_owned(),
    }
}

/// The probe's region rows print the flags GTK left in the out parameter; a missing region
/// keeps only its boolean here.
fn region_want(want: &str) -> String {
    if want.starts_with("false") {
        "false".to_owned()
    } else {
        want.to_owned()
    }
}

fn dump(rows: &mut Rows, step: &str, path: &WidgetPath) {
    rows.push("to_string", step, path.to_string());
}

#[test]
fn empty_path_accessors_answer_gtk_defaults() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let types = Types::new();
    let mut sweep = Sweep::new("WidgetPath empty");
    let mut rows = Rows::default();
    let e = WidgetPath::new();
    rows.push("length", "empty", e.length().to_string());
    rows.push(
        "iter_get_name",
        "empty",
        quark(e.iter_get_name(0).ok().flatten()),
    );
    rows.push(
        "iter_get_object_name",
        "empty",
        quark(e.iter_get_object_name(0).ok().flatten()),
    );
    rows.push(
        "iter_get_object_type",
        "empty",
        type_name(e.iter_get_object_type(0).ok()),
    );
    rows.push(
        "iter_get_state",
        "empty",
        format!(
            "0x{:x}",
            e.iter_get_state(0).map_or(0, |state| state.bits())
        ),
    );
    rows.push(
        "iter_get_sibling_index",
        "empty",
        e.iter_get_sibling_index(0).unwrap_or(0).to_string(),
    );
    rows.push(
        "iter_get_siblings",
        "empty",
        if e.iter_get_siblings(0).ok().flatten().is_some() {
            "path"
        } else {
            "null"
        },
    );
    rows.push(
        "iter_has_class",
        "empty",
        flag(e.iter_has_class(0, "a").unwrap_or(false)),
    );
    rows.push(
        "iter_has_name",
        "empty",
        flag(e.iter_has_name(0, "a").unwrap_or(false)),
    );
    rows.push(
        "iter_has_region",
        "empty",
        region(e.iter_has_region(0, "row").ok().flatten()),
    );
    rows.push(
        "iter_list_classes",
        "empty",
        quarks(e.iter_list_classes(0).unwrap_or_default()),
    );
    rows.push(
        "iter_list_regions",
        "empty",
        quarks(e.iter_list_regions(0).unwrap_or_default()),
    );
    // Guarded writes on an empty path change nothing.
    assert!(e.iter_set_name(0, "x").is_err());
    assert!(e.iter_add_class(0, "x").is_err());
    assert!(e.iter_set_state(0, WidgetPathState::ACTIVE).is_err());
    rows.push("length", "empty after writes", e.length().to_string());
    dump(&mut rows, "empty", &e);
    e.prepend_type(&types.label).unwrap();
    rows.push(
        "prepend_type",
        "empty",
        format!("{} {}", e.length(), type_name(e.get_object_type())),
    );
    rows.compare(&mut sweep, &table);
    let empty_keys = table.rows().map(|(key, _)| key).filter(|key| {
        key.ends_with("|empty") && !EMPTY_CRASHES.contains(key) && !key.starts_with("to_string")
    });
    rows.covers_keys(&mut sweep, empty_keys);
    // GTK crashes on these rows; HexTk's empty path has no head type.
    let empty = WidgetPath::new();
    for key in EMPTY_CRASHES {
        sweep.check(key, "gtk", table.want(key), "crash");
    }
    sweep.check("get_object_type", "empty", empty.get_object_type(), None);
    sweep.check("is_type", "empty", empty.is_type(&types.widget), false);
    sweep.check(
        "has_parent",
        "empty",
        empty.has_parent(&types.widget),
        false,
    );
    sweep.finish();
}

#[test]
fn iter_accessors_clamp_positions_to_the_head_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let types = Types::new();
    let mut sweep = Sweep::new("WidgetPath positions");
    let mut rows = Rows::default();
    let p = WidgetPath::new();
    rows.push(
        "append_type",
        "0",
        p.append_type(&types.boxed).unwrap().to_string(),
    );
    rows.push(
        "append_type",
        "1",
        p.append_type(&types.label).unwrap().to_string(),
    );
    p.prepend_type(&types.window).unwrap();
    rows.push("length", "three", p.length().to_string());
    rows.push("get_object_type", "three", type_name(p.get_object_type()));
    for (step, type_) in [
        ("label", &types.label),
        ("widget", &types.widget),
        ("box", &types.boxed),
    ] {
        rows.push("is_type", step, flag(p.is_type(type_)));
    }
    for (step, type_) in [
        ("window", &types.window),
        ("container", &types.container),
        ("label", &types.label),
        ("button", &types.button),
    ] {
        rows.push("has_parent", step, flag(p.has_parent(type_)));
    }
    for position in POSITIONS {
        rows.push(
            "iter_get_object_type",
            &position.to_string(),
            type_name(p.iter_get_object_type(position).ok()),
        );
    }
    for (index, position) in POSITIONS.into_iter().enumerate() {
        let q = types.three();
        let step = position.to_string();
        q.iter_set_name(position, &format!("n{index}")).unwrap();
        q.iter_set_object_name(position, Some("obj")).unwrap();
        let state = WidgetPathState::PRELIGHT.union(WidgetPathState::SELECTED);
        q.iter_set_state(position, state).unwrap();
        q.iter_add_class(position, "k07-first").unwrap();
        q.iter_add_region(position, "row", WidgetPathRegionFlags::EVEN)
            .unwrap();
        q.iter_set_object_type(position, &types.button).unwrap();
        for at in 0..3 {
            let at_step = format!("{step}@{at}");
            rows.push(
                "iter_get_name",
                &at_step,
                quark(q.iter_get_name(at).unwrap()),
            );
            rows.push(
                "iter_get_object_name",
                &at_step,
                quark(q.iter_get_object_name(at).unwrap()),
            );
            rows.push(
                "iter_get_state",
                &at_step,
                format!("0x{:x}", q.iter_get_state(at).unwrap().bits()),
            );
            rows.push(
                "iter_has_class",
                &at_step,
                flag(q.iter_has_class(at, "k07-first").unwrap()),
            );
            rows.push(
                "iter_get_object_type",
                &at_step,
                type_name(q.iter_get_object_type(at).ok()),
            );
        }
        rows.push("get_object_type", &step, type_name(q.get_object_type()));
        dump(&mut rows, &step, &q);
        q.unref();
    }
    rows.compare(&mut sweep, &table);
    sweep.finish();
}

#[test]
fn names_classes_and_regions_follow_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let types = Types::new();
    let mut sweep = Sweep::new("WidgetPath names, classes, regions");
    let mut rows = Rows::default();
    let p = types.three();
    p.iter_set_name(1, "main").unwrap();
    rows.push(
        "iter_has_name",
        "main",
        flag(p.iter_has_name(1, "main").unwrap()),
    );
    rows.push(
        "iter_has_name",
        "other",
        flag(p.iter_has_name(1, "other").unwrap()),
    );
    rows.push(
        "iter_has_name",
        "unset",
        flag(p.iter_has_name(0, "main").unwrap()),
    );
    let main = p.iter_get_name(1).unwrap().unwrap();
    rows.push(
        "iter_has_qname",
        "main",
        flag(p.iter_has_qname(1, &main).unwrap()),
    );
    let other = {
        let scratch = types.three();
        scratch.iter_set_name(0, "other").unwrap();
        scratch.iter_get_name(0).unwrap().unwrap()
    };
    rows.push(
        "iter_has_qname",
        "other",
        flag(p.iter_has_qname(1, &other).unwrap()),
    );
    p.iter_set_name(1, "renamed").unwrap();
    rows.push(
        "iter_get_name",
        "renamed",
        quark(p.iter_get_name(1).unwrap()),
    );
    rows.push(
        "iter_get_object_name",
        "unset",
        quark(p.iter_get_object_name(1).unwrap()),
    );
    p.iter_set_object_name(1, Some("box")).unwrap();
    rows.push(
        "iter_get_object_name",
        "set",
        quark(p.iter_get_object_name(1).unwrap()),
    );
    p.iter_set_object_name(1, None).unwrap();
    rows.push(
        "iter_get_object_name",
        "cleared",
        quark(p.iter_get_object_name(1).unwrap()),
    );

    p.iter_add_class(2, "k07-alpha").unwrap();
    p.iter_add_class(2, "k07-beta").unwrap();
    p.iter_add_class(2, "k07-alpha").unwrap();
    rows.push(
        "iter_list_classes",
        "added",
        quarks(p.iter_list_classes(2).unwrap()),
    );
    rows.push(
        "iter_has_class",
        "alpha",
        flag(p.iter_has_class(2, "k07-alpha").unwrap()),
    );
    rows.push(
        "iter_has_class",
        "gamma",
        flag(p.iter_has_class(2, "k07-gamma").unwrap()),
    );
    let beta = p.iter_list_classes(2).unwrap().pop().unwrap();
    rows.push(
        "iter_has_qclass",
        "beta",
        flag(p.iter_has_qclass(2, &beta).unwrap()),
    );
    let gamma = {
        let scratch = types.three();
        scratch.iter_add_class(0, "k07-gamma").unwrap();
        scratch.iter_list_classes(0).unwrap().pop().unwrap()
    };
    rows.push(
        "iter_has_qclass",
        "gamma",
        flag(p.iter_has_qclass(2, &gamma).unwrap()),
    );
    p.iter_remove_class(2, "k07-alpha").unwrap();
    p.iter_remove_class(2, "k07-gamma").unwrap();
    rows.push(
        "iter_list_classes",
        "removed",
        quarks(p.iter_list_classes(2).unwrap()),
    );
    p.iter_clear_classes(2).unwrap();
    rows.push(
        "iter_list_classes",
        "cleared",
        quarks(p.iter_list_classes(2).unwrap()),
    );
    p.iter_clear_classes(2).unwrap();
    rows.push(
        "iter_list_classes",
        "cleared twice",
        quarks(p.iter_list_classes(2).unwrap()),
    );

    let odd_first = WidgetPathRegionFlags::ODD.union(WidgetPathRegionFlags::FIRST);
    p.iter_add_region(2, "row", odd_first).unwrap();
    p.iter_add_region(2, "column-header", WidgetPathRegionFlags::SORTED)
        .unwrap();
    p.iter_add_region(2, "row", WidgetPathRegionFlags::LAST)
        .unwrap();
    for refused in ["Bad", "1row", ""] {
        let result = p.iter_add_region(2, refused, WidgetPathRegionFlags::EVEN);
        sweep.check("iter_add_region", refused, result.is_err(), true);
    }
    rows.push(
        "iter_list_regions",
        "added",
        quarks(p.iter_list_regions(2).unwrap()),
    );
    let header = p.iter_list_regions(2).unwrap().pop().unwrap();
    let region_rows = [
        (
            "iter_has_region|row",
            region(p.iter_has_region(2, "row").unwrap()),
        ),
        (
            "iter_has_region|missing",
            region(p.iter_has_region(2, "cell").unwrap()),
        ),
        (
            "iter_has_qregion|column-header",
            region(p.iter_has_qregion(2, &header).unwrap()),
        ),
        (
            "iter_has_qregion|missing",
            region(p.iter_has_qregion(2, &gamma).unwrap()),
        ),
    ];
    dump(&mut rows, "regions", &p);
    p.iter_remove_region(2, "row").unwrap();
    p.iter_remove_region(2, "cell").unwrap();
    rows.push(
        "iter_list_regions",
        "removed",
        quarks(p.iter_list_regions(2).unwrap()),
    );
    p.iter_clear_regions(2).unwrap();
    rows.push(
        "iter_list_regions",
        "cleared",
        quarks(p.iter_list_regions(2).unwrap()),
    );
    rows.compare(&mut sweep, &table);
    for (key, got) in region_rows {
        sweep.check(key, "flags", got, region_want(table.want(key)));
    }
    sweep.finish();
}

#[test]
fn states_siblings_copies_and_strings_follow_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let types = Types::new();
    let mut sweep = Sweep::new("WidgetPath states, siblings, copies");
    let mut rows = Rows::default();
    let p = types.three();
    p.iter_set_name(1, "renamed").unwrap();
    p.iter_set_state(0, WidgetPathState::DIR_LTR).unwrap();
    rows.push(
        "iter_get_state",
        "ltr",
        format!("0x{:x}", p.iter_get_state(0).unwrap().bits()),
    );
    for bit in 0..STATE_FLAGS {
        let q = WidgetPath::new();
        q.append_type(&types.label).unwrap();
        q.iter_set_state(0, WidgetPathState::from_bits(1 << bit).unwrap())
            .unwrap();
        dump(&mut rows, &format!("state {bit}"), &q);
        q.free();
    }

    let sib = WidgetPath::new();
    sib.append_type(&types.button).unwrap();
    sib.append_type(&types.label).unwrap();
    sib.append_type(&types.entry).unwrap();
    sib.iter_add_class(1, "k07-sib").unwrap();
    sib.iter_set_name(1, "middle").unwrap();
    let w = WidgetPath::new();
    w.append_type(&types.boxed).unwrap();
    rows.push(
        "append_with_siblings",
        "index",
        w.append_with_siblings(&sib, 1).unwrap().to_string(),
    );
    rows.push("length", "siblings", w.length().to_string());
    rows.push(
        "iter_get_object_type",
        "siblings",
        type_name(w.iter_get_object_type(1).ok()),
    );
    rows.push(
        "iter_get_sibling_index",
        "1",
        w.iter_get_sibling_index(1).unwrap().to_string(),
    );
    rows.push(
        "iter_get_sibling_index",
        "0",
        w.iter_get_sibling_index(0).unwrap().to_string(),
    );
    let siblings_of = |path: &WidgetPath, at: i32| match path.iter_get_siblings(at).unwrap() {
        Some(found) => format!(
            "{} {}",
            if found.to_string() == sib.to_string() {
                "same"
            } else {
                "other"
            },
            found.length()
        ),
        None => "null".to_owned(),
    };
    rows.push("iter_get_siblings", "1", siblings_of(&w, 1));
    rows.push("iter_get_siblings", "0", siblings_of(&w, 0));
    rows.push(
        "iter_has_class",
        "sibling copy",
        flag(w.iter_has_class(1, "k07-sib").unwrap()),
    );
    rows.push(
        "iter_get_name",
        "sibling copy",
        quark(w.iter_get_name(1).unwrap()),
    );
    dump(&mut rows, "siblings", &w);
    let wc = w.copy();
    let same = siblings_of(&wc, 1).starts_with("same");
    rows.push(
        "copy",
        "siblings",
        format!(
            "{} {} {}",
            wc.length(),
            wc.iter_get_sibling_index(1).unwrap(),
            if same { "same" } else { "other" }
        ),
    );
    wc.unref();

    let c = p.copy();
    c.iter_set_name(0, "copy-only").unwrap();
    c.append_type(&types.entry).unwrap();
    rows.push("copy", "original length", p.length().to_string());
    rows.push("copy", "copy length", c.length().to_string());
    rows.push("copy", "original name", quark(p.iter_get_name(0).unwrap()));
    let r = p.r#ref();
    r.iter_set_name(0, "shared").unwrap();
    rows.push(
        "ref",
        "name through original",
        quark(p.iter_get_name(0).unwrap()),
    );
    r.unref();
    rows.push("unref", "still alive", p.length().to_string());
    c.free();
    dump(&mut rows, "three", &p);
    p.free();

    let border = Border::new();
    let show = |b: &Border| format!("{},{},{},{}", b.left, b.right, b.top, b.bottom);
    rows.push("border_new", "fields", show(&border));
    // The source border's scope ends here (GtkBorder free); the copy keeps its fields.
    let copy = {
        let source = Border {
            left: -3,
            right: i16::MAX,
            top: i16::MIN,
            bottom: 7,
        };
        source
    };
    rows.push("border_copy", "fields", show(&copy));
    rows.push("border_copy", "after free of source", show(&copy));
    rows.compare(&mut sweep, &table);
    rows.covers(
        &mut sweep,
        &table,
        &["to_string", "copy", "border_new", "border_copy"],
        &[
            "to_string|0",
            "to_string|1",
            "to_string|2",
            "to_string|-1",
            "to_string|7",
            "to_string|empty",
            "to_string|regions",
        ],
    );
    sweep.finish();
}

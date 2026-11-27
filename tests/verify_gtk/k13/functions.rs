//! Module: hex_toolkit.tests.verify_gtk.k13.functions
//! Purpose: Sweep Gtk functions: icon sizes (from_name, lookup, register, register_alias,
//! get_name), the gtk_test_* helpers (create_simple_window, create_widget, find_label,
//! find_sibling, find_widget, text_set/get, slider_set_perc/get_value, list_all_types,
//! register_all_types) and the debug flags.
//! Created: 2026-11-24
//! Architecture: Rows come from probes/functions.out (V/probes/gtk-k13/functions.c). The finder
//! scene is the probe's window (label, entry, button, scale, spin, text view and a row with a
//! label and a button) shown on the runner's Xvfb, so the sibling distances use real allocations.

use crate::gtk_k12_support::d;
use crate::gtk_k13_support::{KEY_FIELDS, flag, s};
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::context::MainLoop;
use hex_toolkit::entry::Entry;
use hex_toolkit::icon_set::{IconSize, IconSizes};
use hex_toolkit::scale::Scale;
use hex_toolkit::spin_button::SpinButton;
use hex_toolkit::text_view::TextView;
use hex_toolkit::toolkit_init::{test_create_simple_window, test_create_widget};
use hex_toolkit::widget::{Button, Label};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_inspection::{
    find_label, find_sibling, find_widget, slider_get_value, slider_set_perc, text_get, text_set,
};
use hex_toolkit::{OwnedWidget, Window};

const TABLE: &str = include_str!("probes/functions.out");
const BUILTIN_SIZES: [&str; 8] = [
    "gtk-menu",
    "gtk-small-toolbar",
    "gtk-large-toolbar",
    "gtk-button",
    "gtk-dnd",
    "gtk-dialog",
    "bogus",
    "",
];
/// GTK warns that the size does not exist and leaves an undefined alias (999 or 0 between probe
/// runs); HexTk refuses it (misuse GTK only warns about, k04), so the row is not compared.
const ALIAS_UNKNOWN_ROW: &str = "icon|alias_unknown_size";

fn table() -> ProbeTable {
    ProbeTable::parse(TABLE, KEY_FIELDS)
}

fn lookup(sizes: &IconSizes, size: IconSize) -> String {
    match sizes.lookup(size) {
        Some((width, height)) => format!("1|{width}x{height}"),
        None => "0|-1x-1".to_owned(),
    }
}

#[test]
fn icon_sizes_register_alias_and_lookup_like_gtk() {
    let table = table();
    let mut sweep = Sweep::new("icon sizes");
    let sizes = IconSizes::new();
    for name in BUILTIN_SIZES {
        let size = sizes.from_name(name);
        sweep.check(
            "from_name/lookup/get_name",
            name,
            format!(
                "id={}|lookup={}|name={}",
                size.0,
                lookup(&sizes, size),
                s(sizes.get_name(size).as_deref())
            ),
            table.want(&format!("icon|from_name_{name}")).into(),
        );
    }
    let registered = sizes.register("k13-size", 20, 22).unwrap();
    sweep.check(
        "register",
        "new name",
        format!(
            "id={}|lookup={}|name={}|from_name={}",
            registered.0,
            lookup(&sizes, registered),
            s(sizes.get_name(registered).as_deref()),
            sizes.from_name("k13-size").0
        ),
        table.want("icon|register").into(),
    );
    let again = sizes.register("k13-size", 30, 30).map_or(0, |size| size.0);
    sweep.check(
        "register",
        "existing name",
        format!(
            "id={again}|from_name={}|{}",
            sizes.from_name("k13-size").0,
            lookup(&sizes, sizes.from_name("k13-size")).trim_start_matches("1|")
        ),
        table.want("icon|register_again").into(),
    );
    let zero = sizes.register("k13-zero", 0, 5).map_or(0, |size| size.0);
    sweep.check(
        "register",
        "zero width",
        format!("id={zero}"),
        table.want("icon|register_zero").into(),
    );
    let menu = sizes.register("gtk-menu", 40, 40).map_or(0, |size| size.0);
    sweep.check(
        "register",
        "builtin name",
        format!("id={menu}|from_name={}", sizes.from_name("gtk-menu").0),
        table.want("icon|register_menu_name").into(),
    );
    let _ = sizes.register_alias("k13-alias", registered);
    sweep.check(
        "register_alias",
        "new",
        format!("from_name={}", sizes.from_name("k13-alias").0),
        table.want("icon|alias").into(),
    );
    let _ = sizes.register_alias("k13-alias", registered);
    sweep.check(
        "register_alias",
        "same size",
        format!("from_name={}", sizes.from_name("k13-alias").0),
        table.want("icon|alias_same").into(),
    );
    assert!(sizes.register_alias("k13-alias", IconSize::MENU).is_err());
    sweep.check(
        "register_alias",
        "other size keeps the first",
        format!("from_name={}", sizes.from_name("k13-alias").0),
        table.want("icon|alias_other_size").into(),
    );
    assert!(sizes.register_alias("gtk-dialog", registered).is_err());
    sweep.check(
        "register_alias",
        "over a builtin name",
        format!("from_name={}", sizes.from_name("gtk-dialog").0),
        table.want("icon|alias_over_builtin").into(),
    );
    assert!(sizes.register_alias("k13-unknown", IconSize(999)).is_err());
    assert!(table.want(ALIAS_UNKNOWN_ROW).starts_with("from_name="));
    sweep.check(
        "register_alias",
        "unknown size refused",
        sizes.from_name("k13-unknown").0,
        0,
    );
    sweep.check(
        "lookup",
        "invalid",
        format!(
            "{}|name={}",
            lookup(&sizes, IconSize::INVALID),
            s(sizes.get_name(IconSize::INVALID).as_deref())
        ),
        table.want("icon|lookup_invalid").into(),
    );
    sweep.check(
        "lookup",
        "out of range",
        lookup(&sizes, IconSize(999)),
        table.want("icon|lookup_out_of_range").into(),
    );
    sweep.finish();
}

#[test]
fn test_create_helpers_build_gtks_widgets() {
    let table = table();
    let mut sweep = Sweep::new("gtk_test_create_*");
    let main_loop = MainLoop::new(hex_toolkit::context::MainContext::new());
    let window = test_create_simple_window(&main_loop, "K13 title", "K13 label text").unwrap();
    let child = window.child().expect("content box");
    let content = child.downcast_ref::<WidgetBox>().expect("GtkBox");
    let snapshot = content.snapshot();
    let first = snapshot.children.first().map(|child| child.object.clone());
    let first_text = first
        .as_ref()
        .and_then(|first| first.downcast_ref::<Label>().map(Label::text))
        .unwrap_or_else(|| "null".to_owned());
    sweep.check(
        "test_create_simple_window",
        "window",
        format!(
            "title={}|visible={}|child=GtkBox|n_children={}|first={}|first_text={first_text}",
            window.title().as_deref().unwrap_or("null"),
            flag(window.widget().is_visible()),
            snapshot.children.len(),
            if first
                .as_ref()
                .is_some_and(|f| f.downcast_ref::<Label>().is_some())
            {
                "GtkLabel"
            } else {
                "other"
            }
        ),
        table.want("helper|simple_window").into(),
    );
    window.widget().destroy();
    let label = Label::new("made");
    label.set_xalign(0.25).unwrap();
    let created = test_create_widget(&main_loop, label).unwrap();
    sweep.check(
        "test_create_widget",
        "label",
        format!(
            "type=GtkLabel|label={}|xalign={}|visible={}|floating=0",
            created.text(),
            d(f64::from(created.xalign())),
            flag(created.widget().is_visible())
        ),
        table.want("helper|create_widget").into(),
    );
    let made = Window::new();
    made.set_title(Some("made window")).unwrap();
    let made = test_create_widget(&main_loop, made).unwrap();
    sweep.check(
        "test_create_widget",
        "window stays hidden",
        format!(
            "title={}|visible={}",
            made.title().as_deref().unwrap_or("null"),
            flag(made.widget().is_visible())
        ),
        table.want("helper|create_window").into(),
    );
    made.widget().destroy();
    sweep.finish();
}

/// The probe's finder scene, shown on the runner's display.
struct Finder {
    scene: Scene,
    window: Window,
    label: OwnedWidget,
    entry: OwnedWidget,
    button: OwnedWidget,
    scale: OwnedWidget,
    spin: OwnedWidget,
    view: OwnedWidget,
    other: OwnedWidget,
    second: OwnedWidget,
}

impl Finder {
    fn open() -> Self {
        let scene = Scene::open();
        let window = scene.window();
        window.set_default_size(300, 400).unwrap();
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        let label = OwnedWidget::new(Label::new("Name:"));
        let entry = OwnedWidget::new(Entry::new("").unwrap());
        let button = OwnedWidget::new(Button::new_with_label("Press"));
        let scale = OwnedWidget::new(
            Scale::with_range(BoxOrientation::Horizontal, 0.0, 100.0, 1.0).unwrap(),
        );
        let spin = OwnedWidget::new(SpinButton::with_range(0.0, 10.0, 1.0).unwrap());
        let view = OwnedWidget::new(TextView::new().unwrap());
        let row = WidgetBox::new(BoxOrientation::Horizontal, 0);
        let other = OwnedWidget::new(Label::new("Other"));
        let second = OwnedWidget::new(Button::new_with_label("Second"));
        row.add(other.clone()).unwrap();
        row.add(second.clone()).unwrap();
        for child in [&label, &entry, &button, &scale, &spin, &view] {
            column.add(child.clone()).unwrap();
        }
        column.add(OwnedWidget::new(row)).unwrap();
        let column = OwnedWidget::new(column);
        window.set_child(Some(&column)).unwrap();
        OwnedWidget::new(window.clone()).show_all().unwrap();
        assert!(
            scene.settle_until(|| view.widget_state().get_mapped()),
            "the scene maps"
        );
        Self {
            scene,
            window,
            label,
            entry,
            button,
            scale,
            spin,
            view,
            other,
            second,
        }
    }

    fn name(&self, found: Option<&OwnedWidget>) -> String {
        let Some(found) = found else {
            return "null".to_owned();
        };
        let known = [
            ("label", &self.label),
            ("entry", &self.entry),
            ("button", &self.button),
            ("spin", &self.spin),
            ("other", &self.other),
            ("second", &self.second),
        ];
        known
            .iter()
            .find(|(_, widget)| widget.shares_object_with(found))
            .map_or("found".to_owned(), |(name, _)| (*name).to_owned())
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        self.window.widget().destroy();
        let _ = &self.scene;
    }
}

#[test]
fn test_finders_locate_widgets_like_gtk() {
    crate::fixture::on_scenario_stack(|| {
        let table = table();
        let mut sweep = Sweep::new("gtk_test_find_*");
        let finder = Finder::open();
        let root = OwnedWidget::new(finder.window.clone());
        let entry_class = finder.entry.widget_state().style_class();
        let button_class = finder.button.widget_state().style_class();
        let spin_class = finder.spin.widget_state().style_class();
        let calendar_class = hex_toolkit::calendar::Calendar::new()
            .unwrap()
            .widget()
            .style_class();
        let rows = [
            ("find_label_glob", find_label(&root, "Nam*").unwrap()),
            ("find_label_nested", find_label(&root, "Oth?r").unwrap()),
            ("find_label_missing", find_label(&root, "nothing*").unwrap()),
            (
                "find_sibling_entry",
                find_sibling(&finder.label, Some(&entry_class)).unwrap(),
            ),
            (
                "find_sibling_button",
                find_sibling(&finder.label, Some(&button_class)).unwrap(),
            ),
            (
                "find_sibling_nested_button",
                find_sibling(&finder.other, Some(&button_class)).unwrap(),
            ),
            (
                "find_sibling_missing",
                find_sibling(&finder.label, Some(&calendar_class)).unwrap(),
            ),
            (
                "find_widget",
                find_widget(&root, "Other", Some(&button_class)).unwrap(),
            ),
            (
                "find_widget_from_child",
                find_widget(&finder.entry, "Name:", Some(&spin_class)).unwrap(),
            ),
            (
                "find_widget_missing",
                find_widget(&root, "missing", Some(&button_class)).unwrap(),
            ),
        ];
        for (case, found) in rows {
            let got = finder.name(found.as_ref());
            let want = table.want(&format!("helper|{case}"));
            // The probe names its matches by role; HexTk's are named the same way.
            sweep.check("finder", case, got, want.to_owned());
        }
        // A button's label child is a GtkLabel to the finder too.
        let in_button = find_label(&root, "Press").unwrap();
        sweep.check(
            "find_label",
            "button text",
            if in_button
                .as_ref()
                .is_some_and(|w| w.downcast_ref::<Label>().is_some())
            {
                "GtkLabel"
            } else {
                "null"
            },
            table.want("helper|find_label_button_text"),
        );
        sweep.finish();
    });
}

#[test]
fn test_text_and_slider_helpers_match_gtk() {
    crate::fixture::on_scenario_stack(|| {
        let table = table();
        let mut sweep = Sweep::new("gtk_test_text_* and slider");
        let finder = Finder::open();
        text_set(&finder.label, "New label").unwrap();
        sweep.check(
            "text",
            "label",
            s(text_get(&finder.label).unwrap().as_deref()),
            table.want("helper|text_label").into(),
        );
        text_set(&finder.entry, "typed").unwrap();
        sweep.check(
            "text",
            "entry",
            s(text_get(&finder.entry).unwrap().as_deref()),
            table.want("helper|text_entry").into(),
        );
        text_set(&finder.view, "multi\nline").unwrap();
        let view = text_get(&finder.view)
            .unwrap()
            .map_or("null".to_owned(), |text| {
                format!(
                    "{}:{}",
                    text.len(),
                    if text.contains('\n') { "nl" } else { "flat" }
                )
            });
        sweep.check(
            "text",
            "text view",
            view,
            table.want("helper|text_view").into(),
        );
        text_set(&finder.button, "ignored").unwrap();
        let button = finder.button.downcast_ref::<Button>().unwrap();
        sweep.check(
            "text",
            "button unsupported",
            format!(
                "{}|label={}",
                s(text_get(&finder.button).unwrap().as_deref()),
                button.label()
            ),
            table.want("helper|text_button").into(),
        );
        slider_set_perc(&finder.scale, 25.0).unwrap();
        sweep.check(
            "slider",
            "scale",
            d(slider_get_value(&finder.scale)),
            table.want("helper|slider_scale").into(),
        );
        slider_set_perc(&finder.spin, 50.0).unwrap();
        sweep.check(
            "slider",
            "spin",
            d(slider_get_value(&finder.spin)),
            table.want("helper|slider_spin").into(),
        );
        slider_set_perc(&finder.scale, 150.0).unwrap();
        sweep.check(
            "slider",
            "clamped",
            d(slider_get_value(&finder.scale)),
            table.want("helper|slider_over").into(),
        );
        sweep.check(
            "slider",
            "not a slider",
            d(slider_get_value(&finder.label)),
            table.want("helper|slider_label").into(),
        );
        sweep.finish();
    });
}

#[test]
fn test_type_registry_and_debug_flags_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("type registry and debug flags");
    let scene = Scene::open();
    let runtime = scene.runtime();
    let init = hex_toolkit::toolkit_init::GtkInitialization::new(runtime);
    assert!(
        init.test_list_all_types().is_empty(),
        "nothing before register_all_types"
    );
    init.test_register_all_types();
    let types = init.test_list_all_types();
    let has = |name: &str| types.iter().any(|ty| ty.name == name);
    sweep.check(
        "test_list_all_types",
        "after register",
        format!(
            "many={}|label={}|window={}|gobject={}",
            flag(types.len() > 100),
            flag(has("GtkLabel")),
            flag(has("GtkWindow")),
            flag(has("GObject"))
        ),
        table.want("helper|list_all_types").into(),
    );
    init.test_register_all_types();
    sweep.check(
        "test_register_all_types",
        "idempotent",
        init.test_list_all_types().len(),
        types.len(),
    );
    sweep.check(
        "debug flags",
        "default",
        runtime.get_debug_flags().to_string(),
        table.want("debug|flags_default").into(),
    );
    runtime.set_debug_flags(0x4);
    sweep.check(
        "debug flags",
        "set",
        runtime.get_debug_flags().to_string(),
        table.want("debug|flags_set").into(),
    );
    runtime.set_debug_flags(0);
    sweep.check(
        "debug flags",
        "cleared",
        runtime.get_debug_flags().to_string(),
        table.want("debug|flags_cleared").into(),
    );
    sweep.finish();
}

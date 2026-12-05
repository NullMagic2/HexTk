//! Module: hex_toolkit.tests.verify_gtk.r09.fnlife
//! Purpose: Sweep Gtk functions through their life: gtk_test_* finders, text and slider helpers
//! live and destroyed, test_create_* and test_display_button_window, the type registry,
//! gtk_test_init and gtk_parse_args after init, icon sizes, debug flags and the builder error
//! quark, against GTK 3.24.
//! Created: 2026-11-29
//! Architecture: probes/fnlife.out (V/probes/gtk2-r09/fnlife.c; g_test_init's TAP header lines
//! are dropped from the copied table). The scene is shown on the runner's Xvfb. gtk_test_init and
//! gtk_parse_args run on an already initialized GtkInitialization, so the user's environment
//! (GTK_DEBUG, GTK_MODULES) is never read again here.

use crate::fixture::{on_scenario_stack, open_runtime_display};
use crate::gtk_k12_support::d;
use crate::gtk_r09_support::flag;
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::builder_error_quark;
use hex_toolkit::context::{MainContext, MainLoop};
use hex_toolkit::entry::Entry;
use hex_toolkit::icon_set::IconSizes;
use hex_toolkit::scale::Scale;
use hex_toolkit::toolkit_init::{
    test_create_simple_window, test_create_widget, test_display_button_window,
};
use hex_toolkit::widget::{Button, Label};
use hex_toolkit::widget_box::WidgetBox;
use hex_toolkit::widget_inspection::{
    find_label, find_sibling, find_widget, slider_get_value, slider_set_perc, text_get, text_set,
};
use hex_toolkit::{OwnedWidget, Window};
use std::cell::Cell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/fnlife.out");
const KEY_FIELDS: usize = 2;
/// Bounds a main loop the probe expects to quit by itself (its guard fires at 2 s).
const MAIN_GUARD_MS: u64 = 2000;
const DESTROY_AFTER_MS: u64 = 50;

fn table() -> ProbeTable {
    ProbeTable::parse(TABLE, KEY_FIELDS)
}

fn s(value: Option<String>) -> String {
    value.unwrap_or_else(|| "null".to_owned())
}

struct Scenery {
    scene: Scene,
    window: Window,
    label: OwnedWidget,
    entry: OwnedWidget,
    scale: OwnedWidget,
    button: OwnedWidget,
}

impl Scenery {
    fn open() -> Self {
        let scene = Scene::open();
        let window = scene.window();
        let column = WidgetBox::new(BoxOrientation::Vertical, 0);
        let label = OwnedWidget::new(Label::new("r09 label"));
        let entry = OwnedWidget::new(Entry::new("").unwrap());
        let scale = OwnedWidget::new(
            Scale::with_range(BoxOrientation::Horizontal, 0.0, 100.0, 1.0).unwrap(),
        );
        let button = OwnedWidget::new(Button::new_with_label("press"));
        for child in [&label, &entry, &scale, &button] {
            column.add(child.clone()).unwrap();
        }
        window.set_child(Some(&OwnedWidget::new(column))).unwrap();
        OwnedWidget::new(window.clone()).show_all().unwrap();
        assert!(scene.settle_until(|| button.widget_state().get_mapped()));
        Self {
            scene,
            window,
            label,
            entry,
            scale,
            button,
        }
    }

    fn name(&self, found: Option<OwnedWidget>) -> String {
        let Some(found) = found else {
            return "null".to_owned();
        };
        [
            ("label", &self.label),
            ("entry", &self.entry),
            ("scale", &self.scale),
            ("button", &self.button),
        ]
        .iter()
        .find(|(_, widget)| widget.shares_object_with(&found))
        .map_or("found".to_owned(), |(name, _)| (*name).to_owned())
    }
}

/// Terminal destroy: GTK's gtk_test_text_set writes a disposed label (probe "late"); HexTk
/// refuses the write and the label keeps "set live".
const DESTROYED_TEXT_SET: &str = "set live";

#[test]
fn test_finders_text_and_slider_helpers_live_and_destroyed_match_gtk() {
    on_scenario_stack(|| {
        let table = table();
        let mut sweep = Sweep::new("gtk_test_* helpers life");
        let sc = Scenery::open();
        let root = OwnedWidget::new(sc.window.clone());
        let entry_class = sc.entry.widget_state().style_class();
        let button_class = sc.button.widget_state().style_class();
        let mut check = |key: &str, got: String| {
            sweep.check(key, "", got, table.want(key).to_owned());
        };
        check(
            "find|label.live",
            sc.name(find_label(&root, "r09*").unwrap()),
        );
        check(
            "find|sibling.live",
            sc.name(find_sibling(&sc.label, Some(&entry_class)).unwrap()),
        );
        check(
            "find|widget.live",
            sc.name(find_widget(&root, "r09*", Some(&entry_class)).unwrap()),
        );
        text_set(&sc.label, "set live").unwrap();
        check("text|label.live", s(text_get(&sc.label).unwrap()));
        text_set(&sc.entry, "typed").unwrap();
        check("text|entry.live", s(text_get(&sc.entry).unwrap()));
        slider_set_perc(&sc.scale, 30.0).unwrap();
        check("slider|scale.live", d(slider_get_value(&sc.scale)));
        sc.label.widget_state().destroy();
        sc.entry.widget_state().destroy();
        sc.scale.widget_state().destroy();
        check(
            "find|label.child_destroyed",
            sc.name(find_label(&root, "set*").unwrap()),
        );
        check(
            "find|label.from_destroyed",
            sc.name(find_label(&sc.label, "set*").ok().flatten()),
        );
        check(
            "find|sibling.from_destroyed",
            sc.name(find_sibling(&sc.label, Some(&button_class)).ok().flatten()),
        );
        check(
            "find|widget.from_destroyed",
            sc.name(
                find_widget(&sc.label, "set*", Some(&button_class))
                    .ok()
                    .flatten(),
            ),
        );
        check(
            "text|label.destroyed_get",
            s(text_get(&sc.label).ok().flatten()),
        );
        let refused = text_set(&sc.label, "late");
        sweep.check(
            "text_set",
            "destroyed label",
            s(text_get(&sc.label).ok().flatten()),
            DESTROYED_TEXT_SET.to_owned(),
        );
        sweep.check("text_set", "destroyed refused", refused.is_err(), true);
        assert_eq!(table.want("text|label.destroyed_set"), "late");
        let mut check = |key: &str, got: String| {
            sweep.check(key, "", got, table.want(key).to_owned());
        };
        check(
            "text|entry.destroyed_get",
            s(text_get(&sc.entry).ok().flatten()),
        );
        check("slider|scale.destroyed_get", d(slider_get_value(&sc.scale)));
        let _ = slider_set_perc(&sc.scale, 80.0);
        check("slider|scale.destroyed_set", d(slider_get_value(&sc.scale)));
        sc.window.widget().destroy();
        let _ = &sc.scene;
        sweep.finish();
    });
}

/// Runs the main loop until it quits by itself or the probe's guard would fire.
fn run_bounded(main_loop: &MainLoop) -> &'static str {
    let guarded = Rc::new(Cell::new(false));
    let flag = guarded.clone();
    let quitter = main_loop.clone();
    let guard = main_loop
        .timeout_add(MAIN_GUARD_MS, move || {
            flag.set(true);
            quitter.main_quit();
            false
        })
        .unwrap();
    main_loop.main().unwrap();
    if guarded.get() {
        "main_quit_missing"
    } else {
        let _ = main_loop.source_remove(guard);
        "main_returned"
    }
}

fn destroy_later(main_loop: &MainLoop, widget: hex_toolkit::widget::WidgetState) {
    main_loop
        .timeout_add(DESTROY_AFTER_MS, move || {
            widget.destroy();
            false
        })
        .unwrap();
}

fn children(window: &Window) -> Vec<OwnedWidget> {
    window
        .child()
        .and_then(|child| child.downcast_ref::<WidgetBox>().cloned())
        .map(|content| {
            content
                .snapshot()
                .children
                .iter()
                .map(|child| child.object.clone())
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn test_create_and_button_window_helpers_live_and_destroyed_match_gtk() {
    on_scenario_stack(|| {
        let table = table();
        let mut sweep = Sweep::new("gtk_test_create_* life");
        let _scene = Scene::open();
        let main_loop = MainLoop::new(MainContext::new());
        let window = test_create_simple_window(&main_loop, "", "").unwrap();
        let text = children(&window)
            .first()
            .and_then(|c| c.downcast_ref::<Label>().map(Label::text))
            .unwrap_or_else(|| "null".to_owned());
        let check = |sweep: &mut Sweep, key: &str, got: String| {
            sweep.check(key, "", got, table.want(key).to_owned());
        };
        check(
            &mut sweep,
            "helper|simple_window_empty",
            format!(
                "title={}|text={text}",
                window.title().as_deref().unwrap_or("null")
            ),
        );
        destroy_later(&main_loop, window.widget());
        let quit = run_bounded(&main_loop);
        check(&mut sweep, "helper|simple_window_destroy", quit.to_owned());
        let label = Label::new("");
        let made = test_create_widget(&main_loop, label).unwrap();
        check(
            &mut sweep,
            "helper|create_widget_empty",
            format!(
                "label={}|visible={}",
                made.label(),
                flag(made.widget().is_visible())
            ),
        );
        destroy_later(&main_loop, made.widget().clone());
        let quit = run_bounded(&main_loop);
        // The probe prints its guard row, then the return after it.
        let want = table.values("helper|create_widget_destroy");
        check(&mut sweep, "helper|create_widget_destroy", quit.to_owned());
        assert_eq!(want, ["main_quit_missing", "main_returned"]);
        let one = Rc::new(Cell::new(0));
        let two = Rc::new(Cell::new(0));
        let buttons = test_display_button_window(
            &main_loop,
            "r09 buttons",
            "pick",
            &[("one", Some(one.clone())), ("two", Some(two.clone()))],
        )
        .unwrap();
        let kids = children(&buttons);
        check(
            &mut sweep,
            "helper|button_window",
            format!(
                "title={}|visible={}|children={}",
                buttons.title().as_deref().unwrap_or("null"),
                flag(buttons.widget().is_visible()),
                kids.len()
            ),
        );
        for index in [1, 2, 2] {
            kids[index]
                .downcast_ref::<Button>()
                .unwrap()
                .clicked()
                .unwrap();
        }
        check(
            &mut sweep,
            "helper|button_window_clicks",
            format!("one={}|two={}", one.get(), two.get()),
        );
        destroy_later(&main_loop, buttons.widget());
        let quit = run_bounded(&main_loop);
        check(
            &mut sweep,
            "helper|button_window_destroy",
            format!("{quit}|one={}", one.get()),
        );
        let bare = test_display_button_window(&main_loop, "bare", "none", &[]).unwrap();
        check(
            &mut sweep,
            "helper|button_window_none",
            format!(
                "children={}|visible={}",
                children(&bare).len(),
                flag(bare.widget().is_visible())
            ),
        );
        bare.widget().destroy();
        sweep.finish();
    });
}

fn block<F: std::future::Future>(context: &MainContext, future: F) -> F::Output {
    context
        .wait_future(future, std::time::Duration::from_secs(10))
        .expect("bounded")
}

#[test]
fn test_init_parse_args_types_icon_sizes_debug_flags_and_quark_match_gtk() {
    let table = table();
    let mut sweep = Sweep::new("toolkit functions life");
    let (runtime, init) = open_runtime_display("r09");
    let context = runtime.context();
    // Type registry: empty before registration, stable after a second registration.
    let check = |sweep: &mut Sweep, key: &str, got: String| {
        sweep.check(key, "", got, table.want(key).to_owned());
    };
    check(
        &mut sweep,
        "types|before_register",
        format!("n={}", init.test_list_all_types().len()),
    );
    init.test_register_all_types();
    let types = init.test_list_all_types();
    check(
        &mut sweep,
        "types|after_register",
        format!(
            "many={}|label={}",
            flag(types.len() > 100),
            flag(types.iter().any(|t| t.name == "GtkLabel"))
        ),
    );
    init.test_register_all_types();
    check(
        &mut sweep,
        "types|register_again",
        format!(
            "same={}",
            flag(init.test_list_all_types().len() == types.len())
        ),
    );
    // gtk_parse_args on an initialized toolkit returns TRUE and leaves the arguments alone.
    let mut arguments: Vec<String> = ["prog", "--gtk-debug=misc", "--other"]
        .iter()
        .map(|a| (*a).to_owned())
        .collect();
    let first = block(&context, init.parse_args(&mut arguments));
    let second = block(&context, init.parse_args(&mut arguments));
    check(
        &mut sweep,
        "parse_args|after_init",
        format!(
            "ret={},{}|debug={}|argc={}|{}",
            flag(first),
            flag(second),
            runtime.get_debug_flags(),
            arguments.len(),
            arguments.join("|")
        ),
    );
    // gtk_test_init consumes the g_test options it knows and keeps the rest.
    let mut arguments: Vec<String> = ["prog", "-m", "quick", "-q", "rest"]
        .iter()
        .map(|a| (*a).to_owned())
        .collect();
    block(&context, init.test_init(&mut arguments));
    let config = init
        .test_config()
        .expect("test_init records its configuration");
    check(
        &mut sweep,
        "test_init|normal",
        format!(
            "initialized=1|quick={}|quiet={}|argc={}|{}",
            flag(config.quick),
            flag(config.quiet),
            arguments.len(),
            arguments.join("|")
        ),
    );
    // GTK aborts on a second gtk_test_init (g_test_init asserts it ran once, probe "crash");
    // HexTk records the new configuration.
    assert_eq!(table.want("init|2"), "crash");
    let mut bare = vec!["prog".to_owned()];
    block(&context, init.test_init(&mut bare));
    sweep.check(
        "test_init",
        "second call survives",
        bare,
        vec!["prog".to_owned()],
    );
    // Icon sizes: registrations and aliases live as long as the registry.
    let sizes = IconSizes::new();
    let a = sizes.register("r09-a", 10, 12).unwrap();
    check(
        &mut sweep,
        "icon|register",
        format!(
            "from_name={}|same={}",
            flag(sizes.from_name("r09-a").0 != 0),
            flag(sizes.from_name("r09-a") == a)
        ),
    );
    sizes.register_alias("r09-alias", a).unwrap();
    let dims = |size| {
        sizes
            .lookup(size)
            .map_or("-1x-1".to_owned(), |(w, h)| format!("{w}x{h}"))
    };
    check(
        &mut sweep,
        "icon|alias",
        format!(
            "same={}|{}",
            flag(sizes.from_name("r09-alias") == a),
            dims(sizes.from_name("r09-alias"))
        ),
    );
    let b = sizes.register("r09-b", 30, 32).unwrap();
    let _ = sizes.register_alias("r09-alias", b);
    check(
        &mut sweep,
        "icon|alias_moved",
        format!(
            "to_b={}|{}",
            flag(sizes.from_name("r09-alias") == b),
            dims(sizes.from_name("r09-alias"))
        ),
    );
    let again = sizes.register("r09-a", 40, 42).map_or(0, |size| size.0);
    check(
        &mut sweep,
        "icon|register_existing",
        format!(
            "ret={again}|{}|from_name_same={}",
            dims(a),
            flag(sizes.from_name("r09-a") == a)
        ),
    );
    // Debug flags outlive a default display close.
    runtime.set_debug_flags(4);
    check(
        &mut sweep,
        "debug|set",
        runtime.get_debug_flags().to_string(),
    );
    if let Some(display) = runtime.display_manager().get_default_display() {
        display.close();
    }
    // The read right after the close is the ignored question below.
    runtime.set_debug_flags(8);
    check(
        &mut sweep,
        "debug|set_after_close",
        runtime.get_debug_flags().to_string(),
    );
    // The builder error domain is one stable quark across builders. HexTk names its domains
    // hex-toolkit-*-error (its own identity rule), so only the stability is compared.
    let quark = builder_error_quark();
    drop(hex_toolkit::Builder::new());
    let want = table.want("quark|builder_error");
    sweep.check(
        "builder_error_quark",
        "stable",
        format!("same={}", flag(quark == builder_error_quark())),
        want.split('|').next().unwrap().to_owned(),
    );
    assert_eq!(quark.name(), "hex-toolkit-builder-error");
    sweep.finish();
}

#[test]
#[ignore = "question: GTK still reads the flags set for the default display after closing it \
            (probe debug|after_close 4); HexTk's manager has no default display then and reads \
            the pre-display slot (0)"]
fn debug_flags_read_after_default_display_close_match_gtk() {
    let table = table();
    let (runtime, _init) = open_runtime_display("r09");
    runtime.set_debug_flags(4);
    if let Some(display) = runtime.display_manager().get_default_display() {
        display.close();
    }
    assert_eq!(
        runtime.get_debug_flags().to_string(),
        table.want("debug|after_close")
    );
}

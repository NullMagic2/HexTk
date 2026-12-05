//! Module: hex_toolkit.tests.verify_gtk.s02.functions
//! Purpose: Sweep the Gtk function leftovers against GTK 3.24: init_with_args with an
//! application option, init twice and the option group after init, the error domains, icon
//! size names, gtk_true/gtk_false as handlers and idle callbacks, key snoopers through
//! main_do_event, show_about_dialog reuse and the locale rows (disable_setlocale, the locale
//! direction from a fixture gtk30 catalog, the default language) in child processes.
//! Created: 2026-11-30
//! Architecture: probes/func3.out (V/probes/gtk3-s02/func3.c). Locale rows rerun this binary on
//! locale_child_entry with LC_ALL set, as the probe reruns itself; both bind gtk30 to one pt_BR
//! catalog translating "default:LTR" as "default:RTL" (tests/verify_gtk/s02/data/locale).

use crate::fixture::on_scenario_stack;
use crate::gtk_r02_support::{tag, tagged};
use crate::sweep::{ProbeTable, Scene, Sweep};
use hex_toolkit::about_dialog::AboutDialog;
use hex_toolkit::application::ApplicationRuntime;
use hex_toolkit::context::{always_false, always_true};
use hex_toolkit::dialog::{AboutDialogRegistry, show_about_dialog};
use hex_toolkit::gdk_device::{GdkDevice, GdkDeviceWindow};
use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType, GdkEventWindow};
use hex_toolkit::icon_set::{IconSize, IconSizes};
use hex_toolkit::localization::{GTK_COMPAT_TRANSLATION_DOMAIN, get_locale_direction};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::text_attributes::TextDirection;
use hex_toolkit::text_boundaries::{TextWordDefaults, get_default_language};
use hex_toolkit::toolkit_init::{GtkInitialization, GtkOptionArg, GtkOptionEntry, GtkOptionValue};
use hex_toolkit::widget::{WidgetError, WidgetEventKind, WidgetState};
use hex_toolkit::window::Window;
use hex_toolkit::{
    ToolkitDomainError, ToolkitErrorDomain, builder_error_quark, css_provider_error_quark,
    file_chooser_error_quark, icon_theme_error_quark, print_error_quark, quark,
    recent_chooser_error_quark, recent_manager_error_quark,
};
use std::cell::{Cell, RefCell};
use std::io::Read;
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

const TABLE: &str = include_str!("probes/func3.out");
const KEY_FIELDS: usize = 2;
const WAIT: Duration = Duration::from_secs(20);
const SETTLE: Duration = Duration::from_millis(50);
const KEY_B: u32 = 0x62;
const KEYCODE_B: u16 = 56;
const CHILD_FLAG: &str = "HEXTK_GTK_S02_LOCALE_CHILD";
const CHILD_TEST: &str = "gtk_s02_functions::locale_child_entry";
const CHILD_LIMIT: Duration = Duration::from_secs(30);
const CHILD_POLL: Duration = Duration::from_millis(20);
const LOCALE_ROOT: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/verify_gtk/s02/data/locale"
);

fn words(list: &[&str]) -> Vec<String> {
    list.iter().map(|word| (*word).to_owned()).collect()
}

#[test]
fn init_with_args_parses_application_options_and_later_inits_keep_the_display_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let runtime = ApplicationRuntime::default();
        let _closer = crate::gtk_s02_support::Closer::runtime(&runtime);
        let init = GtkInitialization::new(&runtime);
        let context = runtime.context();
        let value: Rc<RefCell<Option<String>>> = Rc::default();
        let sink = value.clone();
        let entry = GtkOptionEntry {
            long_name: "s02".to_owned(),
            short_name: None,
            arg: GtkOptionArg::String,
            description: "s02 option".to_owned(),
            arg_description: Some("V".to_owned()),
            callback: Rc::new(move |option: &GtkOptionValue| {
                if let GtkOptionValue::Text(text) = option {
                    sink.replace(Some(text.clone()));
                }
                Ok(())
            }),
        };
        let mut args = words(&["func3", "--class=K", "--s02=val", "word"]);
        let result = context
            .wait_future(
                init.init_with_args(&mut args, Some("params"), &[entry]),
                WAIT,
            )
            .expect("init_with_args finishes");
        let mut sweep = Sweep::new("init functions");
        let got = format!(
            "{} {} {} [{}] {}",
            i32::from(result.is_ok()),
            if result.is_ok() { "null" } else { "error" },
            args.len(),
            args[1..].join(" "),
            value.borrow().clone().unwrap_or_else(|| "null".to_owned())
        );
        sweep.check(
            "init_with_args",
            "first",
            got,
            table.want("init|init_with_args").to_owned(),
        );
        let mut again = words(&["func3", "--bogus"]);
        let ok = context
            .wait_future(init.init_check(&mut again), WAIT)
            .expect("init_check finishes");
        sweep.check(
            "init_check again",
            "initialized",
            format!("{} {}", i32::from(ok), again.len()),
            table.want("init|init_check again").to_owned(),
        );
        let mut plain = words(&["func3"]);
        let display = context
            .wait_future(init.init(&mut plain), WAIT)
            .expect("init finishes");
        let same = runtime
            .display_manager()
            .get_default_display()
            .is_some_and(|default| default.get_name() == display.get_name());
        sweep.check(
            "init again",
            "initialized",
            i32::from(same).to_string(),
            table.want("init|init again").to_owned(),
        );
        let group = init.get_option_group(true);
        sweep.check(
            "option group after init",
            "initialized",
            if group.name() == "gtk" {
                "group"
            } else {
                "other"
            },
            table.want("init|option group after init"),
        );
        sweep.finish();
    });
}

#[test]
fn error_domains_are_stable_distinct_and_named_like_gtk_quarks() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("error domains");
    let all = [
        builder_error_quark(),
        css_provider_error_quark(),
        file_chooser_error_quark(),
        icon_theme_error_quark(),
        print_error_quark(),
        recent_chooser_error_quark(),
        recent_manager_error_quark(),
        quark(),
    ];
    let stable = quark() == quark() && builder_error_quark() == builder_error_quark();
    sweep.check(
        "stable",
        "quark",
        i32::from(stable).to_string(),
        table.want("quark|stable").to_owned(),
    );
    let distinct = all
        .iter()
        .enumerate()
        .all(|(i, a)| all.iter().skip(i + 1).all(|b| a != b));
    sweep.check(
        "distinct",
        "quark",
        i32::from(distinct).to_string(),
        table.want("quark|distinct").to_owned(),
    );
    let named = all.iter().all(|domain| !domain.name().is_empty());
    sweep.check(
        "named",
        "quark",
        i32::from(named).to_string(),
        table.want("quark|named").to_owned(),
    );
    // The toolkit domain classifies widget errors before any runtime exists and after one ends.
    let before = WidgetError::Destroyed.domain();
    drop(ApplicationRuntime::default());
    let after = WidgetError::Destroyed.domain();
    sweep.check(
        "widget error domain",
        "lifecycle",
        (before, after),
        (quark(), ToolkitErrorDomain::Toolkit),
    );
    sweep.finish();
}

/// GTK's get_name does not initialize its lazy registry (every size reads NULL before another
/// icon size call); HexTk's is built with six sizes, so only rows after GTK's init are compared.
#[test]
fn icon_size_names_follow_registration_and_aliases_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("icon size names");
    let sizes = IconSizes::default();
    let name = |size: IconSize| sizes.get_name(size).unwrap_or_else(|| "null".to_owned());
    let mine = sizes
        .register("s02-size", 20, 30)
        .expect("a new size registers");
    sweep.check(
        "registered",
        "names",
        name(mine),
        table.want("iconsize|registered").to_owned(),
    );
    sizes.register_alias("s02-alias", mine).unwrap();
    let alias = sizes.from_name("s02-alias");
    sweep.check(
        "alias",
        "names",
        format!("{} {}", i32::from(alias == mine), name(alias)),
        table.want("iconsize|alias").to_owned(),
    );
    sweep.check(
        "next unregistered",
        "names",
        if sizes.get_name(IconSize(mine.0 + 1)).is_some() {
            "name"
        } else {
            "null"
        },
        table.want("iconsize|next unregistered"),
    );
    for size in [-1, 0, 1, 2, 3, 4, 5, 6, 7, 99] {
        let key = format!("iconsize|after init {size}");
        sweep.check(
            &key,
            "names",
            name(IconSize(size)),
            table.want(&key).to_owned(),
        );
    }
    sweep.finish();
}

fn event_on(scene: &Scene, widget: &WidgetState, kind: GdkEventType) -> GdkEvent {
    let native = widget.get_window().expect("a realized widget");
    let window = GdkDeviceWindow::new(
        &native.get_display(),
        u64::from(native.native_window().id()),
    )
    .unwrap();
    let seat = scene
        .runtime()
        .window_environment()
        .native_services()
        .unwrap()
        .displays
        .get_default_display()
        .and_then(|display| display.get_default_seat())
        .expect("the default seat");
    let (pointer, keyboard): (Option<GdkDevice>, Option<GdkDevice>) =
        (seat.get_pointer(), seat.get_keyboard());
    let (screen, _, _) = pointer.as_ref().unwrap().get_position().unwrap();
    let mut event = GdkEvent::new(kind);
    if kind == GdkEventType::KeyPress {
        event
            .set_payload(GdkEventPayload::Key {
                time: 0,
                state: 0,
                keyval: KEY_B,
                hardware_keycode: KEYCODE_B,
                group: 0,
                is_modifier: false,
                text: Vec::new(),
            })
            .unwrap();
    }
    let source = GdkEventWindow::new(window, screen, pointer, keyboard, 0).unwrap();
    event.set_window(Some(source)).unwrap();
    event
}

#[test]
fn gtk_true_and_false_answer_as_values_delete_handlers_and_idle_callbacks_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let runtime = scene.runtime().event_runtime().expect("scene services");
        let mut sweep = Sweep::new("gtk_true and gtk_false");
        let values = format!("{} {}", i32::from(always_true()), i32::from(always_false()));
        sweep.check(
            "values",
            "call",
            values,
            table.want("truefalse|values").to_owned(),
        );
        for (case, handler) in [
            ("false", always_false as fn() -> bool),
            ("true", always_true),
        ] {
            let window = scene.window();
            window
                .widget()
                .connect_specific_event(WidgetEventKind::Delete, move |_| handler())
                .unwrap();
            window.widget().show().unwrap();
            assert!(scene.settle_until(|| window.widget().get_mapped()));
            let event = event_on(&scene, &window.widget(), GdkEventType::Delete);
            let _ = runtime.main_do_event(&event);
            scene.settle_for(Duration::from_millis(20));
            let gone = window.widget().is_destroyed() || !window.widget().is_visible();
            let key = format!("truefalse|delete-event {case}");
            sweep.check(
                &key,
                "handler",
                if gone { "destroyed" } else { "kept" },
                table.want(&key),
            );
            window.widget().destroy();
        }
        let main_loop = scene
            .runtime()
            .context()
            .default_main_loop()
            .expect("a main loop");
        for (case, callback) in [
            ("true", always_true as fn() -> bool),
            ("false", always_false),
        ] {
            let calls = Arc::new(AtomicU32::new(0));
            let sink = calls.clone();
            let source = main_loop
                .idle_add(move || {
                    sink.fetch_add(1, Ordering::SeqCst);
                    callback()
                })
                .expect("an idle source");
            for _ in 0..5 {
                let _ = scene.runtime().context().iteration();
            }
            let count = calls.load(Ordering::SeqCst);
            let got = if case == "true" {
                u32::from(count >= 2)
            } else {
                count
            };
            let key = format!("truefalse|idle {case}");
            sweep.check(&key, "idle", got.to_string(), table.want(&key).to_owned());
            main_loop.source_remove(source);
        }
        sweep.finish();
    });
}

#[test]
fn key_snoopers_see_keys_first_stop_them_and_can_be_removed_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let runtime = scene.runtime().event_runtime().expect("scene services");
        let window = scene.window();
        let log: Rc<RefCell<Vec<&'static str>>> = Rc::default();
        let sink = log.clone();
        window
            .widget()
            .connect_specific_event(WidgetEventKind::KeyPress, move |_| {
                sink.borrow_mut().push("window");
                true
            })
            .unwrap();
        window.widget().show().unwrap();
        assert!(scene.settle_until(|| window.widget().get_mapped()));
        let mut sweep = Sweep::new("key snoopers");
        let send = |sweep: &mut Sweep, case: &str| {
            log.borrow_mut().clear();
            let event = event_on(&scene, &window.widget(), GdkEventType::KeyPress);
            let _ = runtime.main_do_event(&event);
            let got = format!("[{}]", log.borrow().join(","));
            let key = format!("snooper|{case}");
            sweep.check(case, "main_do_event", got.as_str(), table.want(&key));
        };
        let self_id: Rc<Cell<Option<HandlerId>>> = Rc::default();
        let install = |name: &'static str| {
            let (sink, runtime_ref, own) = (log.clone(), runtime.clone(), self_id.clone());
            runtime.key_snooper_install(move |_| {
                sink.borrow_mut().push(name);
                if name == "self" {
                    if let Some(id) = own.get() {
                        runtime_ref.key_snooper_remove(id);
                    }
                }
                name == "stop"
            })
        };
        send(&mut sweep, "none installed");
        let a = install("a");
        let b = install("b");
        sweep.check(
            "ids",
            "install",
            format!("1 {}", i32::from(a != b)),
            table.want("snooper|ids").to_owned(),
        );
        send(&mut sweep, "two pass");
        let stop = install("stop");
        send(&mut sweep, "stop newest");
        runtime.key_snooper_remove(stop);
        send(&mut sweep, "stop removed");
        self_id.set(Some(install("self")));
        send(&mut sweep, "self remove first");
        send(&mut sweep, "self remove second");
        runtime.key_snooper_remove(a);
        runtime.key_snooper_remove(a);
        send(&mut sweep, "a removed twice");
        // An id this runtime never issued: another runtime's snooper.
        let stranger = ApplicationRuntime::default();
        let foreign = stranger
            .event_runtime()
            .map(|other| other.key_snooper_install(|_| false));
        if let Some(foreign) = foreign {
            runtime.key_snooper_remove(foreign);
        }
        send(&mut sweep, "unknown id removed");
        runtime.key_snooper_remove(b);
        send(&mut sweep, "all removed");
        window.widget().destroy();
        sweep.finish();
    });
}

/// The tag name a shown dialog carries (a read only).
fn tag_of(dialog: &AboutDialog) -> String {
    dialog.window().widget().get_name().to_string()
}

fn about_state(dialog: Option<&AboutDialog>) -> String {
    let Some(dialog) = dialog else {
        return "null".to_owned();
    };
    let window = dialog.window();
    format!(
        "{} {} {} {}",
        dialog.get_program_name().as_deref().unwrap_or("null"),
        i32::from(window.widget().is_visible()),
        i32::from(window.get_modal()),
        if window.transient_for().is_some() {
            "parent"
        } else {
            "none"
        }
    )
}

/// GTK keeps a dangling pointer to its destroyed parentless dialog (the probe's next show
/// criticals and shows nothing); HexTk's registry forgets destroyed dialogs and makes a new one.
const AFTER_DESTROY_ROW: &str = "1 Fresh 1 0 none new";

#[test]
fn show_about_dialog_reuses_one_dialog_per_parent_until_destroyed_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = crate::gtk_s02_support::Closer::new(&scene);
        let context = scene.runtime().context();
        let registry = AboutDialogRegistry::new();
        let parent = scene.window();
        parent.widget().show().unwrap();
        assert!(scene.settle_until(|| parent.widget().get_mapped()));
        // Dialogs are tagged by name when first seen; later identity checks only read names.
        let shown: Rc<RefCell<Vec<(AboutDialog, String)>>> = Rc::default();
        let show = |parent: Option<&Window>, name: &'static str| {
            let dialog = show_about_dialog(&registry, &context, parent, move |dialog| {
                dialog.set_program_name(Some(name))
            })
            .expect("the about dialog shows");
            scene.settle_for(SETTLE);
            let widget = dialog.window().widget();
            let known = shown.borrow().iter().any(|(_, name)| tagged(&widget, name));
            if !known {
                dialog.connect_activate_link(|_| true);
                let name = tag(&widget);
                shown.borrow_mut().push((dialog.clone(), name));
            }
            dialog
        };
        let count = || {
            shown
                .borrow()
                .iter()
                .filter(|(dialog, _)| !dialog.window().widget().is_destroyed())
                .count()
        };
        let same_as = |dialog: &AboutDialog, other: &AboutDialog| tag_of(dialog) == tag_of(other);
        let mut sweep = Sweep::new("show_about_dialog");
        let row = |sweep: &mut Sweep, case: &str, got: String| {
            sweep.check(
                case,
                "about",
                got.as_str(),
                table.want(&format!("about|{case}")),
            );
        };
        let global = show(None, "S02");
        row(
            &mut sweep,
            "null parent",
            format!("{} {}", count(), about_state(Some(&global))),
        );
        let again = show(None, "Again");
        let same = if same_as(&again, &global) {
            "same"
        } else {
            "new"
        };
        row(
            &mut sweep,
            "null parent again",
            format!("{} {} {same}", count(), about_state(Some(&global))),
        );
        global.window().widget().hide().unwrap();
        show(None, "Hidden");
        row(
            &mut sweep,
            "null parent after hide",
            format!("{} {}", count(), about_state(Some(&global))),
        );
        let child = show(Some(&parent), "Child");
        row(
            &mut sweep,
            "parent",
            format!("{} {}", count(), about_state(Some(&child))),
        );
        show(Some(&parent), "Child2");
        row(
            &mut sweep,
            "parent again",
            format!("{} {}", count(), about_state(Some(&child))),
        );
        parent.widget().destroy();
        scene.settle_for(SETTLE);
        let gone = child.window().widget().is_destroyed() || !child.window().widget().is_visible();
        row(
            &mut sweep,
            "parent destroyed",
            format!("{} {}", count(), i32::from(gone)),
        );
        global.window().widget().destroy();
        scene.settle_for(SETTLE);
        row(&mut sweep, "global destroyed", count().to_string());
        let fresh = show(None, "Fresh");
        let state = if same_as(&fresh, &global) {
            "same"
        } else {
            "new"
        };
        let got = format!("{} {} {state}", count(), about_state(Some(&fresh)));
        sweep.check("after destroy", "about", got.as_str(), AFTER_DESTROY_ROW);
        fresh.window().widget().destroy();
        sweep.finish();
    });
}

/// The child side: one locale case per process, a row on stdout.
#[test]
fn locale_child_entry() {
    let Ok(case) = std::env::var(CHILD_FLAG) else {
        return;
    };
    let runtime = ApplicationRuntime::default();
    let init = GtkInitialization::new(&runtime);
    let (disable, late) = (case.contains("disabled"), case.contains("late"));
    if disable && !late {
        init.disable_setlocale();
    }
    if case.contains("twice") {
        init.disable_setlocale();
    }
    let mut args = words(&["func3"]);
    let _ = runtime
        .context()
        .wait_future(init.init_check(&mut args), WAIT);
    if disable && late {
        init.disable_setlocale();
    }
    let translations = init.translations();
    let _ = translations.bind_domain(GTK_COMPAT_TRANSLATION_DOMAIN, LOCALE_ROOT);
    let direction = match get_locale_direction(&translations) {
        Ok(TextDirection::RightToLeft) => "rtl",
        Ok(_) => "ltr",
        Err(_) => "error",
    };
    let defaults = TextWordDefaults::from_translations(&translations);
    let language = get_default_language(&defaults)
        .unwrap_or("error")
        .to_owned();
    println!("locale|{case}|{direction} {language}");
}

fn run_child(case: &str, locale: &str) -> String {
    let mut child = Command::new(std::env::current_exe().expect("the test binary path"))
        .args(["--exact", CHILD_TEST, "--nocapture", "--test-threads=1"])
        .env(CHILD_FLAG, case)
        .env("LC_ALL", locale)
        .env_remove("LANGUAGE")
        .env_remove("LANG")
        .env_remove("LC_MESSAGES")
        .env_remove("LC_CTYPE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the test binary starts");
    let start = Instant::now();
    while child.try_wait().expect("the child is waitable").is_none() {
        if start.elapsed() > CHILD_LIMIT {
            let _ = child.kill();
            let _ = child.wait();
            return "timeout".to_owned();
        }
        std::thread::sleep(CHILD_POLL);
    }
    let mut output = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_string(&mut output);
    }
    output
        .lines()
        .find_map(|line| line.find("locale|").map(|start| line[start..].to_owned()))
        .map(|row| row.splitn(3, '|').nth(2).unwrap_or_default().to_owned())
        .unwrap_or_else(|| "<missing>".to_owned())
}

const LOCALE_CASES: [(&str, &str); 6] = [
    ("pt_BR enabled", "pt_BR.UTF-8"),
    ("pt_BR disabled", "pt_BR.UTF-8"),
    ("pt_BR disabled twice", "pt_BR.UTF-8"),
    ("pt_BR late disabled", "pt_BR.UTF-8"),
    ("C enabled", "C"),
    ("xx_YY enabled", "xx_YY.UTF-8"),
];

/// Compares one column of the probe's "messages direction language" rows for the cases (the C
/// message locale has no HexTk reading and follows the direction here).
fn locale_sweep(title: &str, column: usize, cases: &[&str]) {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new(title);
    for (case, locale) in LOCALE_CASES
        .into_iter()
        .filter(|(case, _)| cases.contains(case))
    {
        let got = run_child(case, locale);
        let got = got
            .split(' ')
            .nth(column - 1)
            .unwrap_or("<missing>")
            .to_owned();
        let row = table.want(&format!("locale|{case}"));
        let want = row.split(' ').nth(column).unwrap_or_default().to_owned();
        sweep.check(case, locale, got, want);
    }
    sweep.finish();
}

const ALL_LOCALE_CASES: [&str; 6] = [
    "pt_BR enabled",
    "pt_BR disabled",
    "pt_BR disabled twice",
    "pt_BR late disabled",
    "C enabled",
    "xx_YY enabled",
];
/// Default-language rows where the C locale gtk_init selected differs from the environment
/// (gtk_disable_setlocale, or a locale the C library cannot load).
const OPEN_LANGUAGE_CASES: [&str; 3] = ["pt_BR disabled", "pt_BR disabled twice", "xx_YY enabled"];

#[test]
fn disable_setlocale_keeps_the_c_locale_only_before_init_like_gtk() {
    locale_sweep(
        "locale direction after disable_setlocale",
        1,
        &ALL_LOCALE_CASES,
    );
}

#[test]
fn default_language_follows_a_supported_environment_locale_like_gtk() {
    let cases: Vec<&str> = ALL_LOCALE_CASES
        .into_iter()
        .filter(|case| !OPEN_LANGUAGE_CASES.contains(case))
        .collect();
    locale_sweep("default language", 2, &cases);
}

#[test]
fn default_language_follows_the_locale_gtk_init_selected() {
    locale_sweep("default language after init", 2, &OPEN_LANGUAGE_CASES);
}

//! Module: hex_toolkit.tests.verify_gtk.r02.window_setters
//! Purpose: Sweep the GtkWindow setters with boundary inputs (every gravity and position, hint
//! values, null/empty icon names, foreign/self/loose attach widgets, titlebars, startup ids) on
//! unrealized, mapped and destroyed toplevels.
//! Created: 2026-11-26
//! Architecture: Each row is a fresh window in its state; the setter runs once and the row
//! prints the value and notify names as V/probes/gtk2-r02/window_setters.c prints GTK's
//! (probes/window_setters.out, one process per row: GTK crashes on set_startup_id(NULL) of a
//! realized window). Native-only setters have no unrealized rows.

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::wait;
use crate::gtk_r02_support::{
    WindowState, flag, native_read, new_window, nick, place, tag, tagged, text,
};
use crate::sweep::{Notes, ProbeTable, Scene, Sweep};
use hex_toolkit::gdk_window::{GdkGravity, GdkWindowTypeHint};
use hex_toolkit::widget::{Label, WidgetState};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::{Window, WindowNative, WindowPosition, WindowType};

const TABLE: &str = include_str!("probes/window_setters.out");
const KEY_FIELDS: usize = 2;
/// GTK crashes on set_startup_id(NULL) of a realized window (probe row "crash").
const GTK_CRASH_ROWS: [&str; 1] = ["set_startup_id null"];

struct Ctx<'a> {
    scene: &'a Scene,
    window: Window,
    window_tag: String,
    foreign: &'a str,
    foreign_widget: &'a WidgetState,
    notes: &'a Notes,
}

impl Ctx<'_> {
    fn native(&self) -> Option<WindowNative> {
        self.window.native_adapter()
    }

    /// "null", "mine", "foreign" or "other", as the probe's who(); identities are tags given
    /// before the notify recording, so the check writes nothing.
    fn who(&self, got: Option<WidgetState>, mine: Option<&str>) -> String {
        match got {
            None => "null",
            Some(got) if mine.is_some_and(|mine| tagged(&got, mine)) => "mine",
            Some(got) if tagged(&got, self.foreign) => "foreign",
            Some(_) => "other",
        }
        .to_owned()
    }

    fn parent_is_window(&self, widget: &WidgetState) -> String {
        flag(
            widget
                .container_parent()
                .is_some_and(|parent| tagged(&parent, &self.window_tag)),
        )
    }

    fn has_parent(&self, widget: &WidgetState) -> String {
        flag(widget.container_parent().is_some())
    }
}

/// Runs a native setter on the window's adapter; nothing without an adapter.
macro_rules! native_set {
    ($ctx:expr, $method:ident ( $($arg:expr),* )) => {
        if let Some(native) = $ctx.native() {
            let _ = wait($ctx.scene, native.$method($($arg),*));
        }
    };
}

type Run = fn(&Ctx) -> String;

/// (case, native-only, run)
fn flag_cases() -> Vec<(&'static str, bool, Run)> {
    vec![
        ("set_accept_focus false", false, |c| {
            c.window.set_accept_focus(false);
            flag(c.window.accept_focus())
        }),
        ("set_decorated false", false, |c| {
            let _ = wait(c.scene, c.window.set_decorated(false));
            flag(c.window.get_decorated())
        }),
        ("set_deletable false", false, |c| {
            c.window.set_deletable(false);
            flag(c.window.deletable())
        }),
        ("set_resizable false", false, |c| {
            c.window.set_resizable(false);
            flag(c.window.resizable())
        }),
        ("set_modal true", false, |c| {
            let _ = c.window.set_modal(true);
            flag(c.window.get_modal())
        }),
        ("set_destroy_with_parent true", false, |c| {
            c.window.set_destroy_with_parent(true);
            flag(c.window.destroy_with_parent())
        }),
        ("set_focus_on_map false", true, |c| {
            native_set!(c, set_focus_on_map(false));
            flag(c.window.get_focus_on_map())
        }),
        ("set_focus_visible false", false, |c| {
            let _ = c.window.set_focus_visible(false);
            flag(c.window.get_focus_visible())
        }),
        ("set_focus_visible true", false, |c| {
            let _ = c.window.set_focus_visible(true);
            flag(c.window.get_focus_visible())
        }),
        ("set_mnemonics_visible false", false, |c| {
            let _ = c.window.set_mnemonics_visible(false);
            flag(c.window.get_mnemonics_visible())
        }),
        ("set_mnemonics_visible true", false, |c| {
            let _ = c.window.set_mnemonics_visible(true);
            flag(c.window.get_mnemonics_visible())
        }),
        ("set_hide_titlebar_when_maximized true", true, |c| {
            native_set!(c, set_hide_titlebar_when_maximized(true));
            flag(c.window.get_hide_titlebar_when_maximized())
        }),
        ("set_has_resize_grip true", false, |c| {
            c.window.set_has_resize_grip(true);
            flag(c.window.get_has_resize_grip())
        }),
        ("set_skip_taskbar_hint true", true, |c| {
            native_set!(c, set_skip_taskbar_hint(true));
            native_read(
                c.scene,
                &c.window,
                |n| async move { n.get_skip_taskbar_hint().await },
                flag,
            )
        }),
        ("set_skip_pager_hint true", true, |c| {
            native_set!(c, set_skip_pager_hint(true));
            native_read(
                c.scene,
                &c.window,
                |n| async move { n.get_skip_pager_hint().await },
                flag,
            )
        }),
        ("set_urgency_hint true", true, |c| {
            native_set!(c, set_urgency_hint(true));
            native_read(
                c.scene,
                &c.window,
                |n| async move { n.get_urgency_hint().await },
                flag,
            )
        }),
    ]
}

const GRAVITIES: [GdkGravity; 10] = [
    GdkGravity::NorthWest,
    GdkGravity::North,
    GdkGravity::NorthEast,
    GdkGravity::West,
    GdkGravity::Center,
    GdkGravity::East,
    GdkGravity::SouthWest,
    GdkGravity::South,
    GdkGravity::SouthEast,
    GdkGravity::Static,
];
const POSITIONS: [WindowPosition; 5] = [
    WindowPosition::None,
    WindowPosition::Center,
    WindowPosition::Mouse,
    WindowPosition::CenterAlways,
    WindowPosition::CenterOnParent,
];
const HINTS: [GdkWindowTypeHint; 4] = [
    GdkWindowTypeHint::Normal,
    GdkWindowTypeHint::Dialog,
    GdkWindowTypeHint::Utility,
    GdkWindowTypeHint::Dnd,
];

/// (case, native-only, run with the case's value index)
type IndexedRun = fn(&Ctx, usize) -> String;

fn enum_cases() -> Vec<(String, bool, IndexedRun, usize)> {
    let mut cases: Vec<(String, bool, IndexedRun, usize)> = Vec::new();
    for (index, gravity) in GRAVITIES.iter().enumerate() {
        cases.push((
            format!("set_gravity {}", nick(gravity)),
            true,
            |c, i| {
                native_set!(c, set_gravity(GRAVITIES[i]));
                nick(c.window.get_gravity())
            },
            index,
        ));
    }
    for (index, position) in POSITIONS.iter().enumerate() {
        cases.push((
            format!("set_position {}", nick(position)),
            false,
            |c, i| {
                let _ = c.window.set_position(POSITIONS[i]);
                nick(c.window.get_position_policy())
            },
            index,
        ));
    }
    for (index, hint) in HINTS.iter().enumerate() {
        cases.push((
            format!("set_type_hint {}", nick(hint)),
            true,
            |c, i| {
                native_set!(c, set_type_hint(HINTS[i]));
                native_read(
                    c.scene,
                    &c.window,
                    |n| async move { n.get_type_hint().await },
                    nick,
                )
            },
            index,
        ));
    }
    cases
}

fn object_cases() -> Vec<(&'static str, bool, Run)> {
    vec![
        ("set_icon_name null", false, |c| {
            let _ = wait(c.scene, c.window.set_icon_name(None));
            text(c.window.get_icon_name())
        }),
        ("set_icon_name empty", false, |c| {
            let _ = wait(c.scene, c.window.set_icon_name(Some("")));
            text(c.window.get_icon_name())
        }),
        ("set_icon_name missing", false, |c| {
            let _ = wait(c.scene, c.window.set_icon_name(Some("hextk-missing-icon")));
            text(c.window.get_icon_name())
        }),
        ("set_role", true, |c| {
            native_set!(c, set_role(Some("r2")));
            native_read(
                c.scene,
                &c.window,
                |n| async move { n.get_role().await },
                text,
            )
        }),
        ("set_titlebar null", false, |c| {
            let _ = c.window.set_titlebar(None);
            let titlebar = c.window.titlebar().map(|t| t.widget_state());
            c.who(titlebar, None)
        }),
        ("set_titlebar label", false, |c| {
            let label = Label::new("t");
            let mine = tag(label.widget());
            let _ = c
                .window
                .set_titlebar(Some(&OwnedWidget::new(label.clone())));
            let titlebar = c.window.titlebar().map(|t| t.widget_state());
            format!(
                "{} {}",
                c.who(titlebar, Some(&mine)),
                c.parent_is_window(label.widget())
            )
        }),
        ("set_titlebar then null", false, |c| {
            let label = Label::new("t");
            let mine = tag(label.widget());
            let _ = c
                .window
                .set_titlebar(Some(&OwnedWidget::new(label.clone())));
            c.notes.take();
            let _ = c.window.set_titlebar(None);
            let titlebar = c.window.titlebar().map(|t| t.widget_state());
            format!(
                "{} {}",
                c.who(titlebar, Some(&mine)),
                c.has_parent(label.widget())
            )
        }),
        ("set_attached_to null", false, |c| {
            let _ = c.window.set_attached_to(None);
            c.who(c.window.get_attached_to(), None)
        }),
        ("set_attached_to loose", false, |c| {
            let label = Label::new("a");
            let mine = tag(label.widget());
            let _ = c.window.set_attached_to(Some(label.widget()));
            let got = c.who(c.window.get_attached_to(), Some(&mine));
            let _ = c.window.set_attached_to(None);
            got
        }),
        ("set_attached_to self", false, |c| {
            let own = c.window.widget();
            let _ = c.window.set_attached_to(Some(&own));
            c.who(c.window.get_attached_to(), Some(&c.window_tag))
        }),
        ("set_startup_id empty", false, |c| {
            let _ = wait(c.scene, c.window.set_startup_id(Some("")));
            "-".to_owned()
        }),
        ("set_startup_id id", false, |c| {
            let _ = wait(c.scene, c.window.set_startup_id(Some("r02-startup")));
            "-".to_owned()
        }),
        ("set_startup_id null", false, |c| {
            let _ = wait(c.scene, c.window.set_startup_id(None));
            "-".to_owned()
        }),
        ("set_wmclass", false, |c| {
            let _ = c.window.set_wmclass(Some("n"), Some("c"));
            "-".to_owned()
        }),
        ("set_wmclass null", false, |c| {
            let _ = c.window.set_wmclass(None, None);
            "-".to_owned()
        }),
        ("set_focus null", false, |c| {
            let _ = c.window.set_focus(None);
            let focus = c.window.get_focus().map(|f| f.widget_state());
            c.who(focus, None)
        }),
        ("set_default null", false, |c| {
            let _ = c.window.set_default_widget(None);
            let default = c.window.get_default_widget().map(|d| d.widget_state());
            c.who(default, None)
        }),
    ]
}

/// The foreign attach cases need the mapped label of another toplevel.
fn foreign_cases() -> Vec<(&'static str, bool, Run)> {
    vec![
        ("set_attached_to foreign", false, |c| {
            let _ = c.window.set_attached_to(Some(c.foreign_widget));
            let got = c.who(c.window.get_attached_to(), None);
            let _ = c.window.set_attached_to(None);
            c.notes.take();
            got
        }),
        ("set_attached_to same", false, |c| {
            let _ = c.window.set_attached_to(Some(c.foreign_widget));
            c.notes.take();
            let _ = c.window.set_attached_to(Some(c.foreign_widget));
            c.who(c.window.get_attached_to(), None)
        }),
    ]
}

/// The probe's popup rows need a shown popup to map by itself, which HexTk popups do not
/// (window_reads::shown_popup_maps_by_itself_like_gtk), so they are not compared.
const STATES: [(&str, WindowType, WindowState); 3] = [
    ("unrealized", WindowType::Toplevel, WindowState::Unrealized),
    ("mapped", WindowType::Toplevel, WindowState::Mapped),
    ("destroyed", WindowType::Toplevel, WindowState::Destroyed),
];

/// One row: a fresh window in the state, the case's run, then its value and notify names.
struct Row<'a> {
    name: &'a str,
    native_only: bool,
    run: Box<dyn Fn(&Ctx) -> String + 'a>,
}

/// Open rows (ignored test), by state label and case: deviations in window.rs, which the
/// other job is editing (see the report).
const OPEN_ROWS: [(&str, &str); 9] = [
    // These window.rs writers lack terminal destroy: a destroyed window takes the value.
    ("destroyed", "set_decorated false"),
    ("destroyed", "set_destroy_with_parent true"),
    ("destroyed", "set_focus_visible true"),
    ("destroyed", "set_mnemonics_visible true"),
    ("destroyed", "set_position center"),
    ("destroyed", "set_position mouse"),
    ("destroyed", "set_position center-always"),
    // GTK stores an empty icon name and notifies icon-name twice; HexTk refuses "".
    ("unrealized", "set_icon_name empty"),
    ("mapped", "set_icon_name empty"),
];
/// GTK moves a center-always window under the Xvfb pointer, whose PointerRoot focus activates
/// it; that depends on where earlier tests left the pointer, so the row is left out.
const POINTER_ROWS: [(&str, &str); 1] = [("mapped", "set_position center-always")];
/// Warned misuse (k04 rule): GTK warns about a titlebar set on a realized window and realizes
/// it again (window, has-tooltip notifies); HexTk swaps the titlebar in place.
const MISUSE_ROWS: [(&str, &str, &str); 2] = [
    ("mapped", "set_titlebar label", "mine true|[]"),
    ("mapped", "set_titlebar then null", "null false|[]"),
];

/// Sweeps the rows over the states; destroyed rows may be replaced by named rows.
fn sweep_rows(title: &'static str, rows: fn() -> Vec<Row<'static>>, destroyed: &[(&str, &str)]) {
    sweep_rows_open(title, rows, destroyed, false);
}

fn sweep_rows_open(
    title: &'static str,
    rows: fn() -> Vec<Row<'static>>,
    destroyed: &[(&str, &str)],
    open: bool,
) {
    let destroyed: Vec<(String, String)> = destroyed
        .iter()
        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
        .collect();
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let other = scene.window();
        let foreign = Label::new("o");
        other
            .set_child(Some(&OwnedWidget::new(foreign.clone())))
            .unwrap();
        foreign.widget().show().unwrap();
        other.widget().show().unwrap();
        assert!(scene.settle_until(|| foreign.widget().get_mapped()));
        let foreign_tag = tag(foreign.widget());
        let mut sweep = Sweep::new(title);
        for (label, window_type, state) in STATES {
            for row in rows() {
                if GTK_CRASH_ROWS.contains(&row.name) && state != WindowState::Destroyed {
                    continue;
                }
                if row.native_only && state == WindowState::Unrealized {
                    continue;
                }
                if OPEN_ROWS.contains(&(label, row.name)) != open
                    || POINTER_ROWS.contains(&(label, row.name))
                {
                    continue;
                }
                let window = new_window(&scene, window_type);
                let window_tag = tag(&window.widget());
                place(&scene, &window, state);
                let notes = Notes::watch(&window.widget());
                let ctx = Ctx {
                    scene: &scene,
                    window,
                    window_tag,
                    foreign: &foreign_tag,
                    foreign_widget: foreign.widget(),
                    notes: &notes,
                };
                let value = (row.run)(&ctx);
                scene.settle_for(std::time::Duration::from_millis(5));
                let got = format!("{value}|{}", notes.take());
                let mut want = table.want(&format!("{label}|{}", row.name)).to_owned();
                if let Some((_, _, named)) = MISUSE_ROWS
                    .iter()
                    .find(|(state, name, _)| *state == label && *name == row.name)
                {
                    want = (*named).to_owned();
                }
                if state == WindowState::Destroyed {
                    if let Some((_, named)) = destroyed.iter().find(|(n, _)| n == row.name) {
                        want = named.clone();
                    }
                }
                sweep.check(row.name, label, got.as_str(), want.as_str());
                ctx.window.widget().destroy();
            }
        }
        other.widget().destroy();
        sweep.finish();
    });
}

fn boxed(cases: Vec<(&'static str, bool, Run)>) -> Vec<Row<'static>> {
    cases
        .into_iter()
        .map(|(name, native_only, run)| Row {
            name,
            native_only,
            run: Box::new(run),
        })
        .collect()
}

fn flag_rows() -> Vec<Row<'static>> {
    boxed(flag_cases())
}

fn enum_rows() -> Vec<Row<'static>> {
    enum_cases()
        .into_iter()
        .map(|(name, native_only, run, index)| Row {
            name: Box::leak(name.into_boxed_str()),
            native_only,
            run: Box::new(move |c| run(c, index)),
        })
        .collect()
}

fn object_rows() -> Vec<Row<'static>> {
    let mut cases = object_cases();
    cases.extend(foreign_cases());
    boxed(cases)
}

/// The rows of a row set whose case starts with one of the prefixes.
fn starting(rows: Vec<Row<'static>>, prefixes: &[&str]) -> Vec<Row<'static>> {
    rows.into_iter()
        .filter(|row| prefixes.iter().any(|prefix| row.name.starts_with(prefix)))
        .collect()
}

const HINT_FLAGS: [&str; 4] = [
    "set_skip_taskbar_hint",
    "set_skip_pager_hint",
    "set_urgency_hint",
    "set_hide_titlebar_when_maximized",
];

fn chrome_flag_rows() -> Vec<Row<'static>> {
    flag_rows()
        .into_iter()
        .filter(|row| !HINT_FLAGS.iter().any(|hint| row.name.starts_with(hint)))
        .collect()
}

fn hint_flag_rows() -> Vec<Row<'static>> {
    starting(flag_rows(), &HINT_FLAGS)
}

fn gravity_rows() -> Vec<Row<'static>> {
    starting(enum_rows(), &["set_gravity"])
}

fn position_and_hint_rows() -> Vec<Row<'static>> {
    starting(enum_rows(), &["set_position", "set_type_hint"])
}

fn icon_name_and_role_rows() -> Vec<Row<'static>> {
    starting(object_rows(), &["set_icon_name", "set_role"])
}

fn titlebar_and_attach_rows() -> Vec<Row<'static>> {
    starting(object_rows(), &["set_titlebar", "set_attached_to"])
}

fn startup_wmclass_focus_and_default_rows() -> Vec<Row<'static>> {
    starting(
        object_rows(),
        &["set_startup_id", "set_wmclass", "set_focus", "set_default"],
    )
}

/// Terminal destroy: a destroyed window refuses every write and notifies nothing (GTK writes
/// into the disposed window and notifies); its native setters have no adapter.
const DESTROYED_FLAGS: [(&str, &str); 14] = [
    ("set_accept_focus false", "true|[]"),
    ("set_decorated false", "true|[]"),
    ("set_deletable false", "true|[]"),
    ("set_resizable false", "true|[]"),
    ("set_modal true", "false|[]"),
    ("set_destroy_with_parent true", "false|[]"),
    ("set_focus_on_map false", "true|[]"),
    ("set_focus_visible true", "false|[]"),
    ("set_mnemonics_visible true", "false|[]"),
    ("set_hide_titlebar_when_maximized true", "false|[]"),
    ("set_skip_taskbar_hint true", "error|[]"),
    ("set_skip_pager_hint true", "error|[]"),
    ("set_urgency_hint true", "error|[]"),
    ("set_has_resize_grip true", "false|[]"),
];

#[test]
fn window_chrome_flag_setters_store_notify_and_end_with_destroy_like_gtk() {
    sweep_rows(
        "window chrome flag setters",
        chrome_flag_rows,
        &DESTROYED_FLAGS,
    );
}

#[test]
fn window_manager_hint_setters_store_notify_and_need_the_native_window_like_gtk() {
    sweep_rows("window hint setters", hint_flag_rows, &DESTROYED_FLAGS);
}

/// Terminal destroy: a destroyed window has no adapter for gravity or type hint (GTK stores
/// and notifies them); its position rows are open rows.
const DESTROYED_ENUMS: [(&str, &str); 16] = [
    ("set_type_hint normal", "error|[]"),
    ("set_type_hint dialog", "error|[]"),
    ("set_type_hint utility", "error|[]"),
    ("set_type_hint dnd", "error|[]"),
    ("set_gravity north", "north-west|[]"),
    ("set_gravity north-east", "north-west|[]"),
    ("set_gravity west", "north-west|[]"),
    ("set_gravity center", "north-west|[]"),
    ("set_gravity east", "north-west|[]"),
    ("set_gravity south-west", "north-west|[]"),
    ("set_gravity south", "north-west|[]"),
    ("set_gravity south-east", "north-west|[]"),
    ("set_gravity static", "north-west|[]"),
    ("set_position center", "none|[]"),
    ("set_position mouse", "none|[]"),
    ("set_position center-always", "none|[]"),
];

#[test]
fn window_gravity_setter_takes_every_gravity_and_notifies_changes_like_gtk() {
    sweep_rows("window gravity setter", gravity_rows, &DESTROYED_ENUMS);
}

#[test]
fn window_position_and_type_hint_setters_take_every_value_like_gtk() {
    sweep_rows(
        "window position and type hint setters",
        position_and_hint_rows,
        &DESTROYED_ENUMS,
    );
}

/// Terminal destroy for icon, role, titlebar, attach and startup writes: refused, nothing
/// notified, a new titlebar never parented.
const DESTROYED_OBJECTS: [(&str, &str); 7] = [
    ("set_attached_to foreign", "null|[]"),
    ("set_attached_to same", "null|[]"),
    ("set_icon_name empty", "null|[]"),
    ("set_icon_name missing", "null|[]"),
    ("set_role", "error|[]"),
    ("set_titlebar label", "null false|[]"),
    ("set_attached_to loose", "null|[]"),
];

#[test]
fn window_icon_name_and_role_setters_guard_null_and_missing_names_like_gtk() {
    sweep_rows(
        "window icon name and role setters",
        icon_name_and_role_rows,
        &DESTROYED_OBJECTS,
    );
}

#[test]
fn window_titlebar_and_attach_setters_guard_self_foreign_and_loose_widgets_like_gtk() {
    sweep_rows(
        "window titlebar and attach setters",
        titlebar_and_attach_rows,
        &DESTROYED_OBJECTS,
    );
}

#[test]
fn window_startup_wmclass_focus_and_default_setters_take_null_and_empty_values_like_gtk() {
    sweep_rows(
        "window startup, wmclass, focus and default setters",
        startup_wmclass_focus_and_default_rows,
        &DESTROYED_OBJECTS,
    );
}

fn all_rows() -> Vec<Row<'static>> {
    let mut rows = flag_rows();
    rows.extend(enum_rows());
    rows.extend(object_rows());
    rows
}

#[test]
#[ignore = "open: window.rs writers without terminal destroy (decorated, destroy-with-parent, focus-visible, mnemonics-visible, window-position accept writes on a destroyed window) and set_icon_name refuses the empty name GTK stores (the other job's file, edited during this batch)"]
fn window_setters_refuse_destroyed_windows_and_take_an_empty_icon_name() {
    let mut destroyed = DESTROYED_FLAGS.to_vec();
    destroyed.extend(DESTROYED_ENUMS);
    destroyed.extend(DESTROYED_OBJECTS);
    sweep_rows_open("window open setter rows", all_rows, &destroyed, true);
}

//! Module: hex_toolkit.tests.verify_gtk.s04.recent
//! Purpose: Check recent files against GTK 3.24 with fixture xbel files only: RecentInfo getters
//! of edge items, lookups of missing URIs, info references past the manager, the default
//! manager, the changed class handler and handlers over edge operations, reentrant changed
//! handlers and the recent chooser constructors in every phase.
//! Created: 2026-12-01
//! Architecture: Rows come from probes/recent4.out (V/probes/gtk3-s04/recent4.c). Both read
//! data/edge.xbel, the tests from a copy under CARGO_TARGET_TMPDIR (the project file is never
//! written); every operation settles past the change timeout. GTK's write-only recent-manager
//! prints "null", so that field is left out.

use crate::fixture::{NATIVE_TIMEOUT, on_scenario_stack};
use crate::gtk_s04_support::{Closer, KEY_FIELDS, Log, Rows};
use crate::sweep::{Notes, Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::context::MainLoop;
use hex_toolkit::file_filter::{FilterMimeDatabase, FilterMimeSearchPath};
use hex_toolkit::icon_theme::IconTheme;
use hex_toolkit::menu::MenuEnvironment;
use hex_toolkit::recent::{
    RecentChooser, RecentChooserDialog, RecentChooserMenu, RecentChooserWidget, RecentControlError,
    RecentData, RecentEnvironment, RecentInfo, RecentManager, RecentManagerClass,
    RecentManagerClassFuture,
};
use hex_toolkit::widget_object::OwnedWidget;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const TABLE: &str = include_str!("probes/recent4.out");
/// Longer than GTK's and HexTk's change timeout, as the probe's settle().
const CHANGE_SETTLE: Duration = Duration::from_millis(700);
const ITEMS: [(&str, &str); 5] = [
    ("full", "file:///nonexistent/full.txt"),
    ("bare", "file:///nonexistent/bare.bin"),
    ("empty", "file:///nonexistent/empty.txt"),
    ("remote", "http://example.invalid/page"),
    ("escaped", "file:///nonexistent/odd%20name%C3%A9.txt"),
];
const SECONDS_PER_DAY: i64 = 86_400;
const NOW_WINDOW: i64 = 3_600;
const ICON_SIZES: [i32; 4] = [0, -1, 16, 100_000];
/// The probe's default-manager path, which the copied fixture file stands for.
const PROBE_DEFAULT_FILE: &str = "FIX/home/.local/share/recently-used.xbel";
/// GTK's dispose drops a destroyed chooser's manager (no items, limit 0); HexTk's destroyed
/// chooser keeps its last items and limit and refuses the later set_limit (terminal destroy).
const DESTROYED_CHOOSERS: [(&str, &str); 3] = [
    (
        "widget|destroyed|new_for_manager",
        "items:5 limit:50 notified:0",
    ),
    ("widget|destroyed|new default", "items:5 limit:50"),
    ("dialog|destroyed|after destroy", "items:5 limit:20"),
];
/// Question (ignored test): GTK's get_mime_type stores the default type into an info without
/// one, so a later get_gicon answers an icon; HexTk's getters have no side effects.
const GICON_AFTER_MIME: &str = "info|bare|gicon after mime";

fn now() -> i64 {
    let elapsed = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
    i64::try_from(elapsed.as_secs()).unwrap()
}

fn data_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/verify_gtk/s04/data")
}

fn fixture_mime() -> FilterMimeDatabase {
    let search = FilterMimeSearchPath::from_mime_directories(&[data_dir().join("mime")]).unwrap();
    search.load().unwrap().database
}

/// A writable copy of a fixture file (or an empty file) under the cargo target's tmp dir.
fn scratch(name: &str, from: Option<&Path>) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("gtk3-s04");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    match from {
        Some(source) => {
            std::fs::copy(source, &path).unwrap();
        }
        None => std::fs::write(&path, "").unwrap(),
    }
    path
}

struct Recent {
    scene: Scene,
    main_loop: MainLoop,
}

impl Recent {
    fn new() -> Self {
        let scene = Scene::open();
        let main_loop = MainLoop::new(scene.runtime().context());
        Self { scene, main_loop }
    }

    fn open(&self, file: PathBuf, class: Option<Rc<dyn RecentManagerClass>>) -> RecentManager {
        self.scene
            .runtime()
            .context()
            .wait_future(
                RecentManager::open(file, &self.main_loop, None, class),
                NATIVE_TIMEOUT,
            )
            .unwrap()
            .unwrap()
    }

    fn settle(&self) {
        let start = Instant::now();
        while start.elapsed() < CHANGE_SETTLE {
            let _ = self.main_loop.main_iteration_do(false);
            let _ = self.scene.runtime().context().iteration();
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

fn quoted(value: Option<&str>) -> String {
    value.map_or("null".to_owned(), |value| format!("'{value}'"))
}

fn sorted(mut list: Vec<String>) -> String {
    let count = list.len();
    list.sort();
    format!("{count} {}", list.join(","))
}

/// GTK lists applications newest registration first; the order is not documented, so both
/// sides are compared sorted.
fn sorted_want(want: &str) -> String {
    let (count, names) = want.split_once(' ').unwrap_or((want, ""));
    let mut names: Vec<String> = names
        .split(',')
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect();
    names.sort();
    format!("{count} {}", names.join(","))
}

fn time_field(value: i64) -> String {
    if (value - now()).abs() < NOW_WINDOW {
        "now".to_owned()
    } else {
        value.to_string()
    }
}

fn info_rows(
    rows: &mut Rows,
    info: &RecentInfo,
    tag: &str,
    db: &FilterMimeDatabase,
    theme: &IconTheme,
) {
    let gicon = || {
        if info.get_gicon(db).is_some() {
            "icon"
        } else {
            "null"
        }
    };
    rows.check("info", tag, "gicon first", gicon());
    rows.check("info", tag, "uri", info.get_uri());
    rows.check(
        "info",
        tag,
        "display_name",
        format!("'{}'", info.get_display_name()),
    );
    rows.check("info", tag, "description", quoted(info.get_description()));
    rows.check(
        "info",
        tag,
        "mime_type",
        format!("'{}'", info.get_mime_type()),
    );
    let key = format!("info|{tag}|gicon after mime");
    if key != GICON_AFTER_MIME {
        rows.check("info", tag, "gicon after mime", gicon());
    }
    let times = format!(
        "{} {} {}",
        time_field(info.get_added()),
        time_field(info.get_modified()),
        time_field(info.get_visited())
    );
    rows.check("info", tag, "times", times);
    let days = (now() - info.get_modified()) / SECONDS_PER_DAY;
    let age = if i64::from(info.get_age()) == days {
        "now-modified".to_owned()
    } else {
        info.get_age().to_string()
    };
    rows.check("info", tag, "age", age);
    let private = u8::from(info.get_private_hint()).to_string();
    rows.check("info", tag, "private_hint", private);
    let key = format!("info|{tag}|applications");
    let want = sorted_want(rows.table.want(&key));
    rows.sweep
        .check(&key, "sorted", sorted(info.get_applications()), want);
    rows.check(
        "info",
        tag,
        "last_application",
        quoted(info.last_application()),
    );
    let groups = info.get_groups();
    let got = format!("{} {}", groups.len(), groups.join(","));
    rows.check("info", tag, "groups", got);
    if questions_only_icons(rows, info, tag, db, theme) {
        return;
    }
}

/// Deviation rows (ignored test): GTK answers its builtin 16x16 text-x-generic for any size,
/// zero and negative included; HexTk has no GTK resource icons and refuses sizes below one.
fn questions_only_icons(
    rows: &mut Rows,
    info: &RecentInfo,
    tag: &str,
    db: &FilterMimeDatabase,
    theme: &IconTheme,
) -> bool {
    if !ICONS_ROWS.with(std::cell::Cell::get) {
        return false;
    }
    let icons: Vec<String> = ICON_SIZES
        .iter()
        .map(|&size| {
            let shown = info
                .get_icon(size, db, theme)
                .map_or("null".to_owned(), |p| {
                    let d = p.dimensions();
                    format!("{}x{}", d.width(), d.height())
                });
            format!("{size}:{shown}")
        })
        .collect();
    rows.check("info", tag, "icon sizes", icons.join(" "));
    true
}

thread_local! {
    static ICONS_ROWS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// An icon theme over an empty fixture directory: only builtin icons can answer.
fn empty_theme() -> IconTheme {
    let theme = IconTheme::new();
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("gtk3-s04/no-icons");
    std::fs::create_dir_all(&dir).unwrap();
    theme.set_search_path(&[dir]).unwrap();
    theme
}

fn recent_info_rows(questions: bool) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let recent = Recent::new();
        let _closer = Closer::new(&recent.scene);
        let mut sweep = Sweep::new("recent info getters");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let file = scratch("edge.xbel", Some(&data_dir().join("edge.xbel")));
        let m = recent.open(file, None);
        let db = fixture_mime();
        let theme = empty_theme();
        if questions {
            let info = m.lookup_item(ITEMS[1].1).unwrap();
            let _ = info.get_mime_type();
            let got = if info.get_gicon(&db).is_some() {
                "icon"
            } else {
                "null"
            };
            rows.sweep
                .check(GICON_AFTER_MIME, "probe", got, table.want(GICON_AFTER_MIME));
            ICONS_ROWS.with(|flag| flag.set(true));
            for (tag, uri) in ITEMS {
                let info = m.lookup_item(uri).unwrap();
                questions_only_icons(&mut rows, &info, tag, &db, &theme);
            }
            sweep.finish();
            return;
        }
        rows.check("manager", "edge", "size", m.size().to_string());
        for (tag, uri) in ITEMS {
            let info = m.lookup_item(uri).unwrap();
            info_rows(&mut rows, &info, tag, &db, &theme);
        }
        for uri in [
            "file:///nonexistent/missing.txt",
            "",
            "FILE:///nonexistent/full.txt",
        ] {
            let found = m.lookup_item(uri);
            let code = match &found {
                Err(RecentControlError::NotFound(_)) => "0".to_owned(),
                Err(other) => format!("{other:?}"),
                Ok(_) => "-1".to_owned(),
            };
            let got = format!(
                "{} has:{} code:{code}",
                if found.is_ok() { "info" } else { "null" },
                u8::from(m.has_item(uri))
            );
            rows.check("lookup", "edge", &format!("'{uri}'"), got);
        }
        let info = m.lookup_item(ITEMS[0].1).unwrap();
        let again = info.clone();
        let same = std::ptr::eq(info.metadata(), again.metadata());
        rows.check(
            "ref",
            "edge",
            "ref returns",
            if same { "same" } else { "other" },
        );
        drop(info);
        rows.check("ref", "edge", "after one unref", again.get_display_name());
        let second = m.lookup_item(ITEMS[0].1).unwrap();
        // GTK builds a new info per lookup; HexTk hands out the stored snapshot. Identity is not
        // API (no equality on infos), so the row compares the match only.
        let want = table.want("ref|edge|second lookup");
        let want = want.split(' ').last().unwrap_or(want).to_owned();
        let got = format!("match:{}", u8::from(second.matches(&again)));
        rows.sweep
            .check("ref|edge|second lookup", "match", got, want);
        drop(second);
        drop(m);
        let got = format!("{} {}", again.get_display_name(), again.get_uri());
        rows.check("ref", "edge", "after manager unref", got);
        sweep.finish();
    });
}

#[test]
fn recent_info_getters_of_edge_items_lookups_and_references_match_gtk() {
    recent_info_rows(false);
}

#[test]
#[ignore = "question: GTK's get_mime_type writes the default type into an info without one, so a \
            later get_gicon answers an icon (HexTk's snapshot getters have no side effects); \
            deviation: GTK's get_icon answers its builtin 16x16 text-x-generic for every size \
            (0, -1 and 100000 too), HexTk has no GTK resource icons and refuses sizes below one"]
fn recent_info_gicon_after_mime_and_builtin_icons_of_any_size_like_gtk() {
    recent_info_rows(true);
}

#[test]
fn recent_default_manager_is_shared_and_reads_its_file_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let recent = Recent::new();
        let _closer = Closer::new(&recent.scene);
        let mut sweep = Sweep::new("recent default manager");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let file = scratch("default.xbel", Some(&data_dir().join("edge.xbel")));
        let environment =
            RecentEnvironment::new(recent.main_loop.clone(), None, Some(file.clone())).unwrap();
        let context = recent.scene.runtime().context();
        let a = context
            .wait_future(environment.get_default(), NATIVE_TIMEOUT)
            .unwrap()
            .unwrap();
        let b = context
            .wait_future(environment.get_default(), NATIVE_TIMEOUT)
            .unwrap()
            .unwrap();
        let shown = a.filename().map_or("null".to_owned(), |path| {
            if path == file {
                PROBE_DEFAULT_FILE.to_owned()
            } else {
                path.display().to_string()
            }
        });
        let got = format!(
            "{} size:{} file:{shown}",
            if a.same_manager(&b) { "same" } else { "other" },
            a.size()
        );
        rows.check("default", "fresh", "get_default twice", got);
        // The environment (GTK: the default-manager owner) can go; the manager keeps serving.
        drop(environment);
        drop(b);
        let got = format!(
            "same size:{} file:{shown}",
            if a.lookup_item(ITEMS[0].1).is_ok() {
                a.size()
            } else {
                0
            }
        );
        rows.sweep.check(
            "default|after the environment",
            "kept",
            got,
            table.want("default|fresh|get_default twice").to_owned(),
        );
        sweep.finish();
    });
}

/// recent4.c LogManager: the changed class handler logs and never saves.
struct LogManager(Log);

impl RecentManagerClass for LogManager {
    fn changed<'a>(&'a self, _manager: &'a RecentManager) -> RecentManagerClassFuture<'a> {
        self.0.push("class-changed");
        Box::pin(async { Ok(()) })
    }
}

fn probe_data() -> RecentData {
    RecentData {
        display_name: None,
        description: None,
        mime_type: "text/plain".to_owned(),
        app_name: "probe".to_owned(),
        app_exec: "probe %u".to_owned(),
        groups: Vec::new(),
        is_private: false,
    }
}

fn outcome(result: Result<(), RecentControlError>) -> String {
    match result {
        Ok(()) => "1 code:-1".to_owned(),
        Err(RecentControlError::NotFound(_)) => "0 code:0".to_owned(),
        Err(other) => format!("0 {other:?}"),
    }
}

#[test]
fn recent_changed_class_handler_follows_edge_operations_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let recent = Recent::new();
        let _closer = Closer::new(&recent.scene);
        let mut sweep = Sweep::new("recent changed class handler");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let log = Log::default();
        let file = scratch("changed.xbel", Some(&data_dir().join("edge.xbel")));
        let m = recent.open(file, Some(Rc::new(LogManager(log.clone()))));
        let sink = log.clone();
        m.connect_changed(move |_| sink.push("plain-changed"));
        recent.settle();
        log.clear();
        let data = probe_data();
        let _ = m.add_full("file:///nonexistent/new.txt", &data, now());
        rows.check("changed", "edge", "add new before settle", log.take());
        recent.settle();
        rows.check("changed", "edge", "add new", log.take());
        let _ = m.add_full("file:///nonexistent/new.txt", &data, now());
        recent.settle();
        rows.check("changed", "edge", "add again", log.take());
        let result = m.remove_item("file:///nonexistent/missing.txt");
        recent.settle();
        let got = format!("{} {}", outcome(result), log.take());
        rows.check("changed", "edge", "remove missing", got);
        let result = m.move_item(
            "file:///nonexistent/new.txt",
            Some("file:///nonexistent/new.txt"),
        );
        recent.settle();
        let got = format!("{} {}", outcome(result), log.take());
        rows.check("changed", "edge", "move to itself", got);
        let result = m.move_item(
            "file:///nonexistent/new.txt",
            Some("file:///nonexistent/moved.txt"),
        );
        recent.settle();
        rows.check(
            "changed",
            "edge",
            "move",
            format!("{} {}", outcome(result), log.take()),
        );
        let result = m.remove_item("file:///nonexistent/moved.txt");
        recent.settle();
        let got = format!("{} {}", outcome(result), log.take());
        rows.check("changed", "edge", "remove", got);
        for step in ["purge", "purge empty"] {
            let purged = m.purge_items().map_or(-1, |count| count);
            recent.settle();
            rows.check("changed", "edge", step, format!("{purged} {}", log.take()));
        }
        sweep.finish();
    });
}

#[test]
fn recent_changed_handlers_add_and_remove_items_during_the_emission_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let recent = Recent::new();
        let _closer = Closer::new(&recent.scene);
        let mut sweep = Sweep::new("recent reentrant changed handlers");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let log = Log::default();
        let data = probe_data();
        let late = |log: &Log| {
            let sink = log.clone();
            move |_: &hex_toolkit::recent::RecentManagerChange| sink.push("late-changed")
        };
        let m = recent.open(scratch("re.xbel", None), None);
        recent.settle();
        let calls = Rc::new(std::cell::Cell::new(0));
        let (sink, target) = (log.clone(), m.downgrade());
        m.connect_changed(move |_| {
            sink.push("adder");
            calls.set(calls.get() + 1);
            if calls.get() == 1 {
                if let Some(m) = target.upgrade() {
                    let _ = m.add_full("file:///nonexistent/second.txt", &probe_data(), now());
                }
            }
        });
        m.connect_changed(late(&log));
        log.clear();
        let _ = m.add_full("file:///nonexistent/first.txt", &data, now());
        recent.settle();
        rows.check("changedre", "edge", "handler adds an item", log.take());
        drop(m);

        let m = recent.open(scratch("re3.xbel", None), None);
        recent.settle();
        let _ = m.add_full("file:///nonexistent/third.txt", &data, now());
        recent.settle();
        let (sink, target) = (log.clone(), m.downgrade());
        m.connect_changed(move |_| {
            sink.push("remover");
            if let Some(m) = target.upgrade() {
                let _ = m.remove_item("file:///nonexistent/third.txt");
            }
        });
        m.connect_changed(late(&log));
        log.clear();
        let _ = m.add_full("file:///nonexistent/fourth.txt", &data, now());
        recent.settle();
        rows.check("changedre", "edge", "handler removes an item", log.take());
        sweep.finish();
    });
}

#[test]
#[ignore = "deviation: GTK's file monitor sees the manager's own write and emits changed a second \
            time after each add (so a later handler runs twice); HexTk compares the file with its \
            own last write and stays silent (recent.rs begin_external_observation)"]
fn recent_changed_handler_disconnecting_itself_sees_the_monitor_reemission_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let recent = Recent::new();
        let _closer = Closer::new(&recent.scene);
        let mut sweep = Sweep::new("recent self-disconnecting changed handler");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let log = Log::default();
        let data = probe_data();
        let late = |log: &Log| {
            let sink = log.clone();
            move |_: &hex_toolkit::recent::RecentManagerChange| sink.push("late-changed")
        };
        let m = recent.open(scratch("re2.xbel", None), None);
        recent.settle();
        let slot = Rc::new(std::cell::Cell::new(None));
        let (sink, id, target) = (log.clone(), slot.clone(), m.downgrade());
        let handler = m.connect_changed(move |_| {
            sink.push("once");
            if let (Some(handler), Some(m)) = (id.take(), target.upgrade()) {
                m.disconnect_changed(handler);
            }
        });
        slot.set(Some(handler));
        m.connect_changed(late(&log));
        log.clear();
        let _ = m.add_full("file:///nonexistent/first.txt", &data, now());
        recent.settle();
        rows.check(
            "changedre",
            "edge",
            "handler disconnects itself",
            log.take(),
        );
        let _ = m.add_full("file:///nonexistent/second.txt", &data, now());
        recent.settle();
        rows.check("changedre", "edge", "after self disconnect", log.take());
        sweep.finish();
    });
}

/// "items:N limit:N" of a chooser, as the probe's chooser_state without the write-only manager.
fn chooser_state(chooser: &RecentChooser) -> String {
    let items = chooser.get_items().map_or(0, |items| items.len());
    format!("items:{items} limit:{}", chooser.get_limit())
}

/// The probe value without its manager field (and the menu's container row count).
fn without_manager(want: &str) -> String {
    want.split(' ')
        .filter(|field| !field.starts_with("manager:") && !field.starts_with("rows:"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn recent_chooser_constructors_build_choosers_over_their_manager_in_every_phase_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let recent = Recent::new();
        let _closer = Closer::new(&recent.scene);
        let mut sweep = Sweep::new("recent chooser constructors");
        let scene = &recent.scene;
        let mut check = |key: &str, got: String| {
            let want = without_manager(table.want(key));
            match DESTROYED_CHOOSERS.iter().find(|(named, _)| *named == key) {
                Some((_, kept)) => sweep.check(key, "named", got, (*kept).to_owned()),
                None => sweep.check(key, "probe", got, want),
            }
        };
        let m = recent.open(
            scratch("choosers.xbel", Some(&data_dir().join("edge.xbel"))),
            None,
        );
        let file = scratch("choosers-default.xbel", Some(&data_dir().join("edge.xbel")));
        let environment =
            RecentEnvironment::new(recent.main_loop.clone(), None, Some(file)).unwrap();
        let context = scene.runtime().context();
        let menus = MenuEnvironment::default();
        for phase in Phase::ALL {
            let state = phase.label();
            let w = RecentChooserWidget::new_for_manager(&m, fixture_mime()).unwrap();
            let notes = Notes::watch(&w.widget());
            let placed = scene.place(&OwnedWidget::new(w.clone()), phase);
            let _ = w.chooser().set_limit(2);
            let _ = w.chooser().set_show_private(true);
            let notified = u8::from(notes.take().contains("recent-manager"));
            let got = format!("{} notified:{notified}", chooser_state(&w.chooser()));
            check(&format!("widget|{state}|new_for_manager"), got);
            drop(placed);
            let w = context
                .wait_future(
                    RecentChooserWidget::new(&environment, fixture_mime()),
                    NATIVE_TIMEOUT,
                )
                .unwrap()
                .unwrap();
            let placed = scene.place(&OwnedWidget::new(w.clone()), phase);
            check(
                &format!("widget|{state}|new default"),
                chooser_state(&w.chooser()),
            );
            drop(placed);
            let menu = RecentChooserMenu::new_for_manager(&menus, &m, fixture_mime())
                .unwrap_or_else(|error| panic!("menu for manager: {error:?}"));
            if phase == Phase::Destroyed {
                menu.menu().widget().destroy();
            }
            let got = format!(
                "{} numbers:{}",
                chooser_state(&menu.chooser()),
                u8::from(menu.get_show_numbers())
            );
            check(&format!("menu|{state}|new_for_manager"), got);
            menu.menu().widget().destroy();
        }
        let d = RecentChooserDialog::new_for_manager(None, None, &m, fixture_mime(), &[]).unwrap();
        let buttons = OwnedWidget::new(d.dialog().get_action_area())
            .children()
            .map_or(0, |c: Vec<OwnedWidget>| c.len());
        let got = format!(
            "title:{} buttons:{buttons} {}",
            quoted(d.window().title().as_deref()),
            chooser_state(&d.chooser_widget().chooser())
        );
        check("dialog|fresh|null title parent buttons", got);
        d.window().widget().destroy();
        let parent = scene.window();
        let d = RecentChooserDialog::new_for_manager(
            Some("Pick"),
            Some(&parent),
            &m,
            fixture_mime(),
            &[
                ("_Cancel", hex_toolkit::dialog::ResponseId::CANCEL),
                ("_Open", hex_toolkit::dialog::ResponseId::ACCEPT),
            ],
        )
        .unwrap();
        let buttons = OwnedWidget::new(d.dialog().get_action_area())
            .children()
            .map_or(0, |c: Vec<OwnedWidget>| c.len());
        let got = format!(
            "title:{} buttons:{buttons} transient:{} {}",
            quoted(d.window().title().as_deref()),
            u8::from(d.window().transient_for().is_some()),
            chooser_state(&d.chooser_widget().chooser())
        );
        check("dialog|fresh|title parent two buttons", got);
        d.window().widget().destroy();
        check(
            "dialog|destroyed|after destroy",
            chooser_state(&d.chooser_widget().chooser()),
        );
        parent.widget().destroy();
        let d = context
            .wait_future(
                RecentChooserDialog::new(None, None, &environment, fixture_mime(), &[]),
                NATIVE_TIMEOUT,
            )
            .unwrap()
            .unwrap();
        check(
            "dialog|fresh|new default",
            chooser_state(&d.chooser_widget().chooser()),
        );
        d.window().widget().destroy();
        sweep.finish();
    });
}

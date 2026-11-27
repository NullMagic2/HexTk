//! Module: hex_toolkit.tests.verify_gtk.k11.recent
//! Purpose: Sweep GtkRecentManager on a fixture xbel (add, lookup, has, move, remove, purge,
//! coalesced changed, reopened size) and every GtkRecentInfo getter of local, missing and remote
//! items, a re-registration and the snapshot and owner-drop lifecycle of an info.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/recent.out (V/probes/gtk-k11/recent.c). The manager is
//! opened from HOME/fixtures/k11/recent/home/recent-k11.xbel; paths print relative to that HOME.
//! GTK's error domain strings are reduced to their codes ("code:N"), as HexTk names its domains.

use crate::fixture::{NATIVE_TIMEOUT, on_scenario_stack};
use crate::gtk_k11_support::{Fixture, KEY_FIELDS, file_uri, flag, system_mime};
use crate::sweep::{ProbeTable, Sweep};
use hex_toolkit::MainContext;
use hex_toolkit::context::MainLoop;
use hex_toolkit::icon_theme::IconTheme;
use hex_toolkit::image::ImageGicon;
use hex_toolkit::recent::{RecentControlError, RecentData, RecentError, RecentInfo, RecentManager};
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

const TABLE: &str = include_str!("probes/recent.out");
const GTK_DOMAIN: &str = "gtk-recent-manager-error-quark:";
/// Longer than GTK's 250 ms change coalescing, as the probe's spin.
const CHANGE_SETTLE: Duration = Duration::from_millis(600);
const WEB_URI: &str = "http://example.com/page.html";
/// The re-registration comes later than the first, as the probe's 1.1 s sleep.
const LATER_SECONDS: i64 = 2;
const ICON_SIZE: i32 = 16;
const ICON_THEME: &str = "Adwaita";
const ICON_DIRECTORY: &str = "/usr/share/icons";
const INFO_GETTERS: [&str; 22] = [
    "uri",
    "display_name",
    "description",
    "mime_type",
    "private_hint",
    "applications",
    "application_info absent",
    "has_application probe",
    "has_application empty",
    "last_application",
    "groups",
    "has_group Work",
    "has_group work",
    "is_local",
    "exists",
    "short_name",
    "uri_display",
    "age",
    "times",
    "gicon",
    "icon 16",
    "create_app_info default",
];

/// The current time: writes drop items older than gtk-recent-files-max-age, as GTK's do.
fn now() -> i64 {
    let elapsed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    i64::try_from(elapsed.unwrap().as_secs()).unwrap()
}

fn code(error: &RecentControlError) -> String {
    match error {
        RecentControlError::NotFound(_) => format!("code:{}", 0),
        RecentControlError::Metadata(RecentError::UnknownApplication(_)) => format!("code:{}", 3),
        other => format!("{other:?}"),
    }
}

/// GTK's row with the error domain reduced to its code.
fn gtk_row(table: &ProbeTable, key: &str) -> String {
    table.want(key).replace(GTK_DOMAIN, "code:")
}

fn data(
    display: Option<&str>,
    description: Option<&str>,
    mime: &str,
    app: &str,
    exec: &str,
) -> RecentData {
    RecentData {
        display_name: display.map(str::to_owned),
        description: description.map(str::to_owned),
        mime_type: mime.to_owned(),
        app_name: app.to_owned(),
        app_exec: exec.to_owned(),
        groups: Vec::new(),
        is_private: false,
    }
}

struct Scene {
    fixture: Fixture,
    context: MainContext,
    main_loop: MainLoop,
    manager: RecentManager,
    file: PathBuf,
    changes: Rc<Cell<usize>>,
}

impl Scene {
    fn open() -> Self {
        let fixture = Fixture::build("recent");
        let context = MainContext::new();
        let file = fixture.path("recent-k11.xbel");
        let main_loop = MainLoop::new(context.clone());
        let manager = context
            .wait_future(
                RecentManager::open(file.clone(), &main_loop, None, None),
                NATIVE_TIMEOUT,
            )
            .unwrap()
            .unwrap();
        let changes = Rc::new(Cell::new(0));
        let sink = changes.clone();
        manager.connect_changed(move |_| sink.set(sink.get() + 1));
        Self {
            fixture,
            context,
            main_loop,
            manager,
            file,
            changes,
        }
    }

    fn uri(&self, relative: &str) -> String {
        file_uri(&self.fixture.path(relative))
    }

    /// Every fixture HOME occurrence becomes "~", as the probe's uri_rel.
    fn rel(&self, text: &str) -> String {
        text.replace(&self.fixture.home.display().to_string(), "~")
    }

    fn settle(&self) {
        let start = Instant::now();
        while start.elapsed() < CHANGE_SETTLE {
            let _ = self.main_loop.main_iteration_do(false);
            let _ = self.context.iteration();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn take_changes(&self) -> usize {
        self.changes.replace(0)
    }

    /// The three registrations of the probe: a (groups Work, Home), missing (private, %f) and web.
    fn add_three(&self) -> [String; 3] {
        let mut first = data(
            Some("Alpha"),
            Some("First"),
            "text/plain",
            "probe",
            "probe %u",
        );
        first.groups = vec!["Work".to_owned(), "Home".to_owned()];
        let mut missing = data(None, None, "text/plain", "probe", "probe %f");
        missing.is_private = true;
        let web = data(None, None, "text/html", "web", "web %u");
        let ok = |result: Result<(), RecentControlError>| flag(result.is_ok());
        [
            ok(self
                .manager
                .add_full(&self.uri("Documents/a.txt"), &first, now())),
            ok(self
                .manager
                .add_full(&self.uri("Documents/missing.txt"), &missing, now())),
            ok(self.manager.add_full(WEB_URI, &web, now())),
        ]
    }
}

fn icon_theme() -> IconTheme {
    let theme = IconTheme::new();
    theme
        .set_search_path(&[PathBuf::from(ICON_DIRECTORY)])
        .unwrap();
    theme.set_custom_theme(Some(ICON_THEME)).unwrap();
    theme
}

/// One getter of one info, printed as the probe's info_rows prints it.
fn getter(scene: &Scene, info: &RecentInfo, member: &str, theme: &IconTheme) -> String {
    let db = system_mime();
    let names = |mut list: Vec<String>| {
        let count = list.len();
        list.sort();
        format!("{count} {}", list.join(","))
    };
    match member {
        "uri" => scene.rel(info.get_uri()),
        "display_name" => info.get_display_name(),
        "description" => info.get_description().unwrap_or("null").to_owned(),
        "mime_type" => info.get_mime_type().to_owned(),
        "private_hint" => flag(info.get_private_hint()),
        "applications" => names(info.get_applications()),
        "application_info absent" => match info.get_application_info("zzz") {
            Some(app) => format!("1 {}", app.command),
            None => "0 unset 7".to_owned(),
        },
        "has_application probe" => flag(info.has_application("probe")),
        "has_application empty" => flag(info.has_application("")),
        "last_application" => info.last_application().unwrap_or("null").to_owned(),
        "groups" => {
            let groups = info.get_groups();
            format!("{} {}", groups.len(), groups.join(","))
        }
        "has_group Work" => flag(info.has_group("Work")),
        "has_group work" => flag(info.has_group("work")),
        "is_local" => flag(info.is_local()),
        "exists" => flag(info.exists()),
        "short_name" => info.get_short_name(),
        "uri_display" => scene.rel(&info.get_uri_display().unwrap_or_else(|| "null".to_owned())),
        "age" => info.get_age_at(info.get_modified()).to_string(),
        "times" => {
            let added = info.get_added();
            let same = |value: i64, name: &str| {
                let relation = if value == added { "=" } else { "<>" };
                format!("{name}{relation}added")
            };
            let positive = if added > 0 { "added>0" } else { "added<=0" };
            let modified = same(info.get_modified(), "modified");
            format!(
                "{positive} {modified} {}",
                same(info.get_visited(), "visited")
            )
        }
        "gicon" => match info.get_gicon(&db) {
            Some(ImageGicon::Themed(names)) => names
                .iter()
                .map(|name| name.as_ref())
                .collect::<Vec<_>>()
                .join(","),
            _ => "null".to_owned(),
        },
        "icon 16" => match info.get_icon(ICON_SIZE, &db, theme) {
            Ok(pixels) => {
                let size = pixels.dimensions();
                format!("{}x{}", size.width(), size.height())
            }
            Err(_) => "null".to_owned(),
        },
        "create_app_info default" => match info.create_app_info(None, None) {
            Ok(app) => format!("{} {}", app.command, app.name),
            Err(_) => "null none".to_owned(),
        },
        _ => unreachable!("unknown getter {member}"),
    }
}

/// The getters whose GTK row names an application: info and create_app_info of each one.
fn application_rows(
    scene: &Scene,
    info: &RecentInfo,
    tag: &str,
    table: &ProbeTable,
    sweep: &mut Sweep,
) {
    for name in info.get_applications() {
        let app = info.get_application_info(&name).unwrap();
        let stamp = if app.stamp == info.get_modified() {
            "stamp=modified"
        } else {
            "stamp<>modified"
        };
        let got = format!("1 {} {} {stamp}", scene.rel(&app.command), app.count);
        let want = gtk_row(table, &format!("info|{tag} application_info {name}"));
        sweep.check(
            "RecentInfo::get_application_info",
            &format!("{tag} {name}"),
            got,
            want,
        );
    }
    let last = info.last_application().unwrap_or("null").to_owned();
    let got = match info.create_app_info(Some(&last), None) {
        Ok(app) => format!("{} {}", scene.rel(&app.command), app.name),
        Err(error) => format!("null {}", code(&error.into())),
    };
    let want = gtk_row(table, &format!("info|{tag} create_app_info {last}"));
    sweep.check(
        "RecentInfo::create_app_info",
        &format!("{tag} last"),
        got,
        want,
    );
    let got = match info.create_app_info(Some("zzz"), None) {
        Ok(_) => "app".to_owned(),
        Err(error) => format!("null {}", code(&error.into())),
    };
    let want = gtk_row(table, &format!("info|{tag} create_app_info absent"));
    sweep.check(
        "RecentInfo::create_app_info",
        &format!("{tag} absent"),
        got,
        want,
    );
}

fn info_rows(scene: &Scene, info: &RecentInfo, tag: &str, table: &ProbeTable, sweep: &mut Sweep) {
    let theme = icon_theme();
    for member in INFO_GETTERS {
        let got = getter(scene, info, member, &theme);
        let mut want = gtk_row(table, &format!("info|{tag} {member}"));
        if member == "applications" {
            let (count, list) = want.split_once(' ').unwrap();
            let mut names: Vec<&str> = list.split(',').collect();
            names.sort_unstable();
            want = format!("{count} {}", names.join(","));
        }
        sweep.check(&format!("RecentInfo::{member}"), tag, got, want);
    }
    application_rows(scene, info, tag, table, sweep);
}

#[test]
fn recent_info_getters_of_local_missing_and_remote_items_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("RecentInfo getters");
        scene.add_three();
        let lookup = |uri: &str| scene.manager.lookup_item(uri).unwrap();
        let a = lookup(&scene.uri("Documents/a.txt"));
        info_rows(&scene, &a, "a", &table, &mut sweep);
        let missing = lookup(&scene.uri("Documents/missing.txt"));
        info_rows(&scene, &missing, "missing", &table, &mut sweep);
        info_rows(&scene, &lookup(WEB_URI), "web", &table, &mut sweep);
        let again = lookup(&scene.uri("Documents/a.txt"));
        sweep.check(
            "RecentInfo::match",
            "a a",
            flag(a.matches(&again)),
            gtk_row(&table, "info|match a a"),
        );
        let got = flag(a.matches(&missing));
        sweep.check(
            "RecentInfo::match",
            "a missing",
            got,
            gtk_row(&table, "info|match a missing"),
        );
        let copy = a.clone();
        sweep.check(
            "RecentInfo::ref",
            "same",
            flag(copy.matches(&a)),
            gtk_row(&table, "info|ref same"),
        );
        drop(copy);
        sweep.finish();
    });
}

#[test]
fn recent_info_re_registration_keeps_old_snapshots_and_survives_purge_and_owner_drop() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let mut sweep = Sweep::new("RecentInfo re-registration");
        scene.add_three();
        let uri = scene.uri("Documents/a.txt");
        let first = scene.manager.lookup_item(&uri).unwrap();
        let second = data(
            Some("Alpha2"),
            None,
            "text/plain",
            "other",
            "other --open %u",
        );
        let got = flag(
            scene
                .manager
                .add_full(&uri, &second, now() + LATER_SECONDS)
                .is_ok(),
        );
        sweep.check(
            "RecentManager::add_full",
            "a again",
            got,
            gtk_row(&table, "manager|add_full a again"),
        );
        let renewed = scene.manager.lookup_item(&uri).unwrap();
        info_rows(&scene, &renewed, "a2", &table, &mut sweep);
        let old = format!(
            "{} {}",
            first.get_display_name(),
            first.last_application().unwrap_or("null")
        );
        let want = gtk_row(&table, "info|old a after re-register");
        sweep.check("RecentInfo", "old snapshot", old, want);
        scene.manager.purge_items().unwrap();
        let got = format!(
            "{} {}",
            scene.rel(renewed.get_uri()),
            renewed.get_display_name()
        );
        sweep.check(
            "RecentInfo",
            "after purge",
            got,
            gtk_row(&table, "info|a after purge"),
        );
        let Scene { manager, .. } = scene;
        drop(manager);
        let got = format!(
            "{} {}",
            renewed.get_display_name(),
            flag(renewed.has_application("other"))
        );
        sweep.check(
            "RecentInfo",
            "owner dropped",
            got,
            gtk_row(&table, "info|a after manager unref"),
        );
        sweep.finish();
    });
}

#[test]
fn recent_manager_item_operations_errors_and_coalesced_changed_match_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let manager = &scene.manager;
        let mut sweep = Sweep::new("RecentManager items");
        let mut row = |case: &str, got: String| {
            let want = gtk_row(&table, &format!("manager|{case}"));
            sweep.check("RecentManager", case, got, want);
        };
        let filename = manager.filename().unwrap();
        row(
            "new",
            format!(
                "{} size={}",
                scene.rel(&filename.display().to_string()),
                manager.size()
            ),
        );
        let [a, missing, web] = scene.add_three();
        row("add_full a", a);
        row("add_full missing", missing);
        row("add_full web", web);
        scene.settle();
        row("changed after adds", scene.take_changes().to_string());
        let empty = data(None, None, "", "probe", "probe %u");
        let inner = scene.uri("Documents/sub/inner.txt");
        let got = manager.add_full(&inner, &empty, now()).is_ok();
        row("add_full empty mime", flag(got));
        let stored = manager
            .lookup_item(&inner)
            .map(|info| format!("[{}]", info.get_mime_type()));
        let stored = stored.unwrap_or_else(|_| "null".to_owned());
        manager.remove_item(&inner).unwrap();
        let noapp = data(None, None, "text/plain", "", "");
        let got = manager
            .add_full(&scene.uri("Documents/notes.c"), &noapp, now())
            .is_ok();
        row("add_full no app", flag(got));
        let a_uri = scene.uri("Documents/a.txt");
        row("has_item a", flag(manager.has_item(&a_uri)));
        row("has_item never", flag(manager.has_item("file:///never")));
        row("has_item empty", flag(manager.has_item("")));
        let got = match manager.lookup_item("file:///never") {
            Ok(_) => "info none".to_owned(),
            Err(error) => format!("null {}", code(&error)),
        };
        row("lookup never", got);
        let result = |outcome: Result<(), RecentControlError>| match outcome {
            Ok(()) => "1 none".to_owned(),
            Err(error) => format!("0 {}", code(&error)),
        };
        row("remove never", result(manager.remove_item("file:///never")));
        let moved = scene.uri("Documents/moved.txt");
        row(
            "move never",
            result(manager.move_item("file:///never", Some(&moved))),
        );
        row(
            "move web to moved",
            result(manager.move_item(WEB_URI, Some(&moved))),
        );
        let after = format!(
            "web={} moved={}",
            flag(manager.has_item(WEB_URI)),
            flag(manager.has_item(&moved))
        );
        row("after move", after);
        let got = match manager.lookup_item(&moved) {
            Ok(item) => format!(
                "{} {} {}",
                scene.rel(item.get_uri()),
                item.get_display_name(),
                item.get_mime_type()
            ),
            Err(error) => format!("null {}", code(&error)),
        };
        let moved_item = got;
        let outcome = result(manager.move_item(&moved, Some(&moved)));
        row(
            "move to self",
            format!("{outcome} has={}", flag(manager.has_item(&moved))),
        );
        let outcome = result(manager.move_item(&moved, None));
        row(
            "move to null",
            format!("{outcome} has={}", flag(manager.has_item(&moved))),
        );
        let missing_uri = scene.uri("Documents/missing.txt");
        let outcome = result(manager.remove_item(&missing_uri));
        row(
            "remove missing",
            format!("{outcome} has={}", flag(manager.has_item(&missing_uri))),
        );
        let mut uris: Vec<String> = manager
            .get_items()
            .iter()
            .map(|info| scene.rel(info.get_uri()))
            .collect();
        uris.sort();
        let want = gtk_row(&table, "manager|get_items sorted");
        let want = want.split(" size=").next().unwrap().to_owned();
        sweep.check(
            "RecentManager",
            "get_items sorted",
            format!("{} {}", uris.len(), uris.join(",")),
            want,
        );
        scene.settle();
        let emitted = flag(scene.take_changes() > 0);
        let want = flag(gtk_row(&table, "manager|changed after edits") != "0");
        sweep.check(
            "RecentManager",
            "changed after edits emitted",
            emitted,
            want,
        );
        let want = gtk_row(&table, "info|moved item");
        sweep.check("RecentManager::move_item", "moved item", moved_item, want);
        let want = gtk_row(&table, "info|empty mime");
        sweep.check("RecentInfo::get_mime_type", "empty mime", stored, want);
        let reopened = scene
            .context
            .wait_future(
                RecentManager::open(
                    scene.file.clone(),
                    &MainLoop::new(scene.context.clone()),
                    None,
                    None,
                ),
                NATIVE_TIMEOUT,
            )
            .unwrap()
            .unwrap();
        let got = format!("{} items={}", reopened.size(), reopened.get_items().len());
        sweep.check(
            "RecentManager",
            "reopened size",
            got,
            gtk_row(&table, "manager|reopened size"),
        );
        let purge = |count: Result<i32, RecentControlError>| match count {
            Ok(count) => format!("{count} none"),
            Err(error) => format!("0 {}", code(&error)),
        };
        sweep.check(
            "RecentManager",
            "purge",
            purge(manager.purge_items()),
            gtk_row(&table, "manager|purge"),
        );
        let got = format!(
            "size={} items={}",
            manager.size(),
            manager.get_items().len()
        );
        sweep.check(
            "RecentManager",
            "after purge",
            got,
            gtk_row(&table, "manager|after purge"),
        );
        let got = purge(manager.purge_items());
        sweep.check(
            "RecentManager",
            "purge empty",
            got,
            gtk_row(&table, "manager|purge empty"),
        );
        scene.settle();
        let got = scene.take_changes().to_string();
        sweep.check(
            "RecentManager",
            "changed after purge",
            got,
            gtk_row(&table, "manager|changed after purge"),
        );
        sweep.finish();
    });
}

#[test]
fn recent_error_domains_are_stable_and_distinct_per_kind() {
    use hex_toolkit::{
        ToolkitDomainError, file_chooser_error_quark, recent_chooser_error_quark,
        recent_manager_error_quark,
    };
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let domains = [
        file_chooser_error_quark(),
        recent_chooser_error_quark(),
        recent_manager_error_quark(),
    ];
    assert_eq!(
        domains,
        [
            file_chooser_error_quark(),
            recent_chooser_error_quark(),
            recent_manager_error_quark()
        ]
    );
    for (index, domain) in domains.iter().enumerate() {
        assert!(
            domains[index + 1..].iter().all(|other| other != domain),
            "{domain:?} is distinct"
        );
    }
    // GTK names its quarks gtk-<kind>-error-quark; HexTk's are hex-toolkit-<kind>-error.
    for (key, domain) in [
        ("file chooser", domains[0]),
        ("recent chooser", domains[1]),
        ("recent manager", domains[2]),
    ] {
        let gtk = table.want(&format!("quark|{key}"));
        let kind = gtk.trim_start_matches("gtk-").trim_end_matches("-quark");
        assert_eq!(domain.name(), format!("hex-toolkit-{kind}"), "{key} domain");
    }
    let error = RecentError::UnknownApplication("zzz".to_owned());
    assert_eq!(error.domain(), recent_manager_error_quark());
    let chooser = hex_toolkit::file_chooser::FileChooserError::InvalidValue;
    assert_eq!(chooser.domain(), file_chooser_error_quark());
}

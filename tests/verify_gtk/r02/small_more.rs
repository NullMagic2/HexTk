//! Module: hex_toolkit.tests.verify_gtk.r02.small_more
//! Purpose: Verify the boundary inputs of small constructors and members: GtkStatusIcon made
//! from an empty icon name, an unknown stock id, a theme icon without names and a 1x1 image; an
//! unanchored GtkSocket; GtkInvisible after destroy, against GTK 3.24.
//! Created: 2026-11-26
//! Architecture: One scenario per probe case (probes/small_more.out from
//! V/probes/gtk2-r02/small_more.c, one probe process per case).

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::wait;
use crate::gtk_r02_support::pixels;
use crate::sweep::{Notes, ProbeTable, Scene, Sweep};
use hex_toolkit::gdk_desktop::GdkLaunchIcon;
use hex_toolkit::invisible::Invisible;
use hex_toolkit::status_icon::{StatusIcon, StatusIconStorage, StatusIconValue};
use hex_toolkit::xembed::Socket;
use std::rc::Rc;
use std::sync::Arc;

const TABLE: &str = include_str!("probes/small_more.out");
const KEY_FIELDS: usize = 2;
const ICON_ID: &str = "verify-gtk-r02-small";
/// A window id no client of the fresh Xvfb owns (as the v03 tests use).
const UNUSED_WINDOW_ID: u32 = 0x7fff_fff0;

fn storage(icon: &StatusIcon) -> &'static str {
    match icon.get_storage_type() {
        StatusIconStorage::Empty => "empty",
        StatusIconStorage::IconName => "icon-name",
        StatusIconStorage::Pixbuf => "pixbuf",
        StatusIconStorage::Gicon => "gicon",
        StatusIconStorage::Stock => "stock",
    }
}

fn compare(sweep: &mut Sweep, table: &ProbeTable, case: &str, rows: Vec<(&str, String)>) {
    for (step, got) in rows {
        sweep.check(
            step,
            case,
            got.as_str(),
            table.want(&format!("{case}|{step}")),
        );
    }
}

#[test]
fn status_icon_constructors_take_empty_unknown_and_tiny_sources_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("status icon constructor inputs");
    let mut rows = Vec::new();
    let icon = StatusIcon::new_from_icon_name(ICON_ID, "").unwrap();
    let name = icon.get_icon_name().unwrap_or_else(|| "null".to_owned());
    rows.push((
        "new_from_icon_name empty",
        format!("{} [{name}]", storage(&icon)),
    ));
    let icon = StatusIcon::new_from_stock(ICON_ID, "hextk-no-such-stock").unwrap();
    let stock = icon.get_stock().unwrap_or_else(|| "null".to_owned());
    rows.push((
        "new_from_stock unknown",
        format!("{} {stock}", storage(&icon)),
    ));
    let icon =
        StatusIcon::new_from_gicon(ICON_ID, Rc::new(GdkLaunchIcon::Themed(Vec::new()))).unwrap();
    let gicon = if icon.get_gicon().is_some() {
        "gicon"
    } else {
        "null"
    };
    rows.push((
        "new_from_gicon no names",
        format!("{} {gicon}", storage(&icon)),
    ));
    let tiny = pixels(1);
    let icon = StatusIcon::new_from_pixbuf(ICON_ID, tiny.clone()).unwrap();
    let same = match icon.get_pixbuf() {
        Some(p) if Arc::ptr_eq(&p, &tiny) => "pixbuf",
        _ => "other",
    };
    rows.push(("new_from_pixbuf 1x1", format!("{} {same}", storage(&icon))));
    compare(&mut sweep, &table, "icons", rows);
    sweep.finish();
}

#[test]
fn an_unanchored_socket_has_no_id_and_refuses_add_id_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("unanchored socket");
    let socket = Socket::new();
    let state = |s: &Socket| {
        format!(
            "{} {}",
            if s.get_plug_window().is_some() {
                "window"
            } else {
                "null"
            },
            if s.widget().get_realized() {
                "realized"
            } else {
                "unrealized"
            }
        )
    };
    let mut rows = vec![("new", state(&socket))];
    rows.push((
        "get_id unanchored",
        socket.get_id().unwrap_or(0).to_string(),
    ));
    let _ = socket.add_id(UNUSED_WINDOW_ID);
    rows.push(("add_id unanchored", state(&socket)));
    compare(&mut sweep, &table, "socket", rows);
    sweep.finish();
}

#[test]
fn a_destroyed_invisible_keeps_its_screen_and_ignores_set_screen_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let services = scene
            .runtime()
            .window_environment()
            .native_services()
            .unwrap();
        let display = services.displays.get_default_display().unwrap();
        let default = display.get_default_screen();
        let invisible = wait(&scene, Invisible::new_for_screen(&display, &default)).unwrap();
        let screen = |i: &Invisible| {
            if i.get_screen().identity() == default.identity() {
                "default"
            } else {
                "other"
            }
        };
        let realized = |i: &Invisible| i32::from(i.widget().get_realized());
        let mut rows = vec![(
            "new_for_screen",
            format!("{} {}", screen(&invisible), realized(&invisible)),
        )];
        let _ = wait(&scene, invisible.destroy());
        rows.push((
            "destroyed",
            format!("{} {}", screen(&invisible), realized(&invisible)),
        ));
        let notes = Notes::watch(&invisible.widget());
        let _ = wait(&scene, invisible.set_screen(&default));
        rows.push((
            "set_screen after destroy",
            format!(
                "{} {} {}",
                screen(&invisible),
                realized(&invisible),
                notes.take()
            ),
        ));
        let mut sweep = Sweep::new("destroyed invisible");
        compare(&mut sweep, &table, "invisible", rows);
        sweep.finish();
    });
}

#[test]
fn status_icon_file_property_loads_refuses_missing_files_and_null_like_gtk() {
    let table = ProbeTable::parse(TABLE, KEY_FIELDS);
    let mut sweep = Sweep::new("status icon file property");
    let icon = StatusIcon::new(ICON_ID).unwrap();
    let notes: Rc<std::cell::RefCell<Vec<&'static str>>> = Rc::default();
    let sink = notes.clone();
    icon.connect_notify(move |change| sink.borrow_mut().push(change.name));
    let state = |icon: &StatusIcon| {
        let pixbuf = if icon.get_pixbuf().is_some() {
            "pixbuf"
        } else {
            "null"
        };
        format!("{} {pixbuf} [{}]", storage(icon), notes.take().join(","))
    };
    let file = |path: Option<&str>| StatusIconValue::Text(path.map(str::to_owned));
    let mut rows = Vec::new();
    let _ = icon.set_property("file", file(Some(crate::gtk_r02_support::ICON_FILE)));
    rows.push(("file png", state(&icon)));
    let _ = icon.set_property("file", file(Some(crate::gtk_r02_support::ICON_FILE)));
    rows.push(("file png again", state(&icon)));
    let _ = icon.set_property("file", file(Some("/nonexistent/r02.png")));
    rows.push(("file missing", state(&icon)));
    let _ = icon.set_property("file", file(None));
    rows.push(("file null", state(&icon)));
    compare(&mut sweep, &table, "file", rows);
    sweep.finish();
}

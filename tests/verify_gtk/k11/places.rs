//! Module: hex_toolkit.tests.verify_gtk.k11.places
//! Purpose: Sweep GtkPlacesSidebar in every phase: boolean properties (equal writes included),
//! open-flags, location, shortcuts, the nth bookmark and the visible rows of the fixture places.
//! Created: 2026-11-23
//! Architecture: Rows come from probes/places.out (V/probes/gtk-k11/places.c, sidebar added to an
//! already shown toplevel, so no initial focus selects a row). HexTk's sidebar shows the catalog
//! the fixture's DesktopPlaces describe; GTK's reads the same HOME through GIO (no mounts).

use crate::fixture::on_scenario_stack;
use crate::gtk_k11_support::{Fixture, KEY_FIELDS, Stage, file_uri};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::places_sidebar::{
    PlaceLocation, PlacesBoolean, PlacesOpenFlags, PlacesPropertyValue, PlacesSidebar,
};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::RefCell;
use std::rc::Rc;

const TABLE: &str = include_str!("probes/places.out");
const BOOLEANS: [(&str, PlacesBoolean); 9] = [
    ("local-only", PlacesBoolean::LocalOnly),
    ("populate-all", PlacesBoolean::PopulateAll),
    ("show-connect-to-server", PlacesBoolean::ShowConnectToServer),
    ("show-desktop", PlacesBoolean::ShowDesktop),
    ("show-enter-location", PlacesBoolean::ShowEnterLocation),
    ("show-other-locations", PlacesBoolean::ShowOtherLocations),
    ("show-recent", PlacesBoolean::ShowRecent),
    ("show-starred-location", PlacesBoolean::ShowStarredLocation),
    ("show-trash", PlacesBoolean::ShowTrash),
];
const MEMBERS: [&str; 16] = [
    "defaults",
    "rows",
    "visible",
    "local-only",
    "populate-all",
    "show-connect-to-server",
    "show-desktop",
    "show-enter-location",
    "show-other-locations",
    "show-recent",
    "show-starred-location",
    "show-trash",
    "open-flags",
    "location",
    "shortcuts",
    "nth bookmark",
];

#[derive(Clone, Default)]
struct Log(Rc<RefCell<Vec<&'static str>>>);

impl Log {
    fn watch(sidebar: &PlacesSidebar) -> Self {
        let log = Self::default();
        let sink = log.clone();
        sidebar.connect_property_notify(move |event| {
            let name = match &event.value {
                PlacesPropertyValue::Boolean(property, _) => BOOLEANS
                    .iter()
                    .find(|(_, candidate)| candidate == property)
                    .map_or("?", |(name, _)| name),
                PlacesPropertyValue::Location(_) => "location",
                PlacesPropertyValue::OpenFlags(_) => "open-flags",
            };
            sink.0.borrow_mut().push(name);
        });
        log
    }

    fn take(&self) -> String {
        let names: Vec<&str> = self.0.borrow_mut().drain(..).collect();
        format!("[{}]", names.join(","))
    }
}

struct Row<'a> {
    sidebar: &'a PlacesSidebar,
    fixture: &'a Fixture,
    log: Log,
}

impl Row<'_> {
    fn location(&self, relative: &str) -> PlaceLocation {
        PlaceLocation::from_uri(&file_uri(&self.fixture.path(relative))).unwrap()
    }

    fn rel(&self, location: Option<PlaceLocation>) -> String {
        let home = self.fixture.home.display().to_string();
        location.map_or("null".to_owned(), |location| {
            location.uri().replace(&home, "~")
        })
    }

    fn bools(&self) -> String {
        let pairs: Vec<String> = BOOLEANS
            .iter()
            .map(|(name, property)| {
                format!("{name}={}", u8::from(self.sidebar.get_boolean(*property)))
            })
            .collect();
        pairs.join(" ")
    }

    /// Visible row titles in order, as the probe's label walk prints them.
    fn rows(&self) -> String {
        self.sidebar
            .rows()
            .iter()
            .filter(|row| self.sidebar.widget().is_visible() && row.button.widget().is_visible())
            .map(|row| format!("{};", row.place.title))
            .collect()
    }
}

fn member(row: &Row<'_>, name: &str) -> String {
    let s = row.sidebar;
    if let Some((_, property)) = BOOLEANS.iter().find(|(candidate, _)| *candidate == name) {
        let value = !s.get_boolean(*property);
        let _ = s.set_boolean(*property, value);
        let first = row.log.take();
        let _ = s.set_boolean(*property, value);
        return format!(
            "{} {first} {}",
            u8::from(s.get_boolean(*property)),
            row.log.take()
        );
    }
    match name {
        "defaults" => format!(
            "{} flags={} location={}",
            row.bools(),
            s.get_open_flags().bits(),
            row.rel(s.get_location())
        ),
        "rows" => row.rows(),
        "visible" => s.widget().is_visible().to_string(),
        "open-flags" => {
            let _ = s.set_open_flags(PlacesOpenFlags::NEW_TAB);
            let first = row.log.take();
            let _ = s.set_open_flags(PlacesOpenFlags::NEW_TAB);
            let second = row.log.take();
            let tab = s.get_open_flags().bits();
            let _ =
                s.set_open_flags(PlacesOpenFlags::from_bits(PlacesOpenFlags::ALL_BITS).unwrap());
            format!(
                "{tab} {first} {second} all={} {}",
                s.get_open_flags().bits(),
                row.log.take()
            )
        }
        "location" => {
            let documents = row.location("Documents");
            let _ = s.set_location(Some(&documents));
            let first = format!("{} {}", row.rel(s.get_location()), row.log.take());
            let _ = s.set_location(Some(&documents));
            let second = row.log.take();
            let _ = s.set_location(Some(&row.location("Nowhere")));
            let nowhere = format!("nowhere={} {}", row.rel(s.get_location()), row.log.take());
            let _ = s.set_location(None);
            format!(
                "{first} {second} {nowhere} null={} {}",
                row.rel(s.get_location()),
                row.log.take()
            )
        }
        "shortcuts" => {
            let (music, desktop) = (row.location("Music"), row.location("Desktop"));
            let mut out = String::new();
            let mut step = |tag: &str| {
                let list = s.list_shortcuts();
                let entries: String = list
                    .iter()
                    .map(|location| format!(",{}", row.rel(Some(location.clone()))))
                    .collect();
                out.push_str(&format!("{tag}:{}{entries} ", list.len()));
            };
            let _ = s.add_shortcut(&music);
            step("add");
            let _ = s.add_shortcut(&music);
            step("again");
            let _ = s.add_shortcut(&desktop);
            step("desktop");
            let _ = s.remove_shortcut(&music);
            step("remove");
            let _ = s.remove_shortcut(&music);
            step("removeagain");
            out.push_str(&row.log.take());
            out
        }
        "nth bookmark" => format!(
            "0={} 1={}",
            row.rel(s.get_nth_bookmark(0)),
            row.rel(s.get_nth_bookmark(1))
        ),
        _ => unreachable!("unknown member {name}"),
    }
}

/// Host row: unset show-recent follows recent:/// support (the sandbox's local VFS: false, no
/// Recent row); HexTk's catalog always offers Recent, so GTK's value maps onto HexTk's default.
fn host_recent(row: &str, name: &str) -> String {
    match name {
        "defaults" => row.replace("show-recent=0", "show-recent=1"),
        "show-recent" => row.replacen('1', "0", 1),
        "rows" if !row.is_empty() => format!("Recent;{row}"),
        _ => row.to_owned(),
    }
}

/// Terminal destroy: the destroyed sidebar keeps its defaults, lists and rows and refuses every
/// write silently; GTK's disposed sidebar drops its rows and keeps acting on the others.
fn destroyed_row(name: &str, gtk_mapped: &str) -> String {
    if BOOLEANS.iter().any(|(candidate, _)| *candidate == name) {
        let default = gtk_mapped.split(' ').next().unwrap_or_default();
        let unchanged = if default == "1" { "0" } else { "1" };
        return format!("{unchanged} [] []");
    }
    match name {
        "rows" => String::new(),
        "visible" => "false".to_owned(),
        "open-flags" => "1 [] [] all=1 []".to_owned(),
        "location" => "null [] [] nowhere=null [] null=null []".to_owned(),
        "shortcuts" => "add:0 again:0 desktop:0 remove:0 removeagain:0 []".to_owned(),
        _ => gtk_mapped.to_owned(),
    }
}

fn places_rows(filter: fn(&str) -> bool, title: &'static str) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let stage = Stage::new(&scene);
        let fixture = Fixture::build("places");
        let mut sweep = Sweep::new(title);
        for phase in Phase::ALL {
            for name in MEMBERS.iter().copied().filter(|name| filter(name)) {
                let sidebar = PlacesSidebar::new(fixture.places().catalog()).unwrap();
                let placed = stage.place(&OwnedWidget::new(sidebar.clone()), phase);
                let row = Row {
                    sidebar: &sidebar,
                    fixture: &fixture,
                    log: Log::watch(&sidebar),
                };
                let got = member(&row, name);
                drop(placed);
                let mapped = host_recent(table.want(&format!("ps-mapped|{name}")), name);
                let want = match phase {
                    Phase::Destroyed => destroyed_row(name, &mapped),
                    _ => host_recent(table.want(&format!("ps-{}|{name}", phase.label())), name),
                };
                sweep.check(&format!("PlacesSidebar::{name}"), phase.label(), got, want);
            }
        }
        sweep.finish();
    });
}

#[test]
fn places_sidebar_boolean_properties_notify_like_gtk_in_every_phase() {
    places_rows(
        |name| name == "defaults" || BOOLEANS.iter().any(|(candidate, _)| *candidate == name),
        "PlacesSidebar booleans",
    );
}

#[test]
fn places_sidebar_rows_flags_location_shortcuts_and_bookmarks_match_gtk_in_every_phase() {
    places_rows(
        |name| !(name == "defaults" || BOOLEANS.iter().any(|(candidate, _)| *candidate == name)),
        "PlacesSidebar rows, flags, location and shortcuts",
    );
}

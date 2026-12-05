//! Module: hex_toolkit.tests.verify_gtk.r07.places2
//! Purpose: Check GtkPlacesSidebar's signals against GTK 3.24 through the k01 signal steps (live,
//! self-off, destroy in handler, after destroy), their handler order, arguments and return
//! values, and set_drop_targets_visible without a drag context at its limits.
//! Created: 2026-11-28
//! Architecture: probes/places2.out (V/probes/gtk2-r07/places2.c). Rows are activated as GTK's
//! row-activated does (activate with no requested flags); populate-popup, show-error-message,
//! drag-action-ask and drag-perform-drop go through their public emitters. Fixture places only
//! (k11 Fixture with explicit catalog); no location is opened or program launched.

use crate::fixture::on_scenario_stack;
use crate::gtk_k11_support::{Fixture, Stage};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::menu::{Menu, MenuEnvironment};
use hex_toolkit::places_sidebar::{
    PlaceLocation, PlacesAction, PlacesBoolean, PlacesOpenFlags, PlacesSidebar,
};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const TABLE: &str = include_str!("probes/places2.out");
const KEY_FIELDS: usize = 2;
/// GDK_ACTION_COPY | GDK_ACTION_MOVE, and GDK_ACTION_COPY, MOVE and LINK.
const ASKED_ACTIONS: i32 = 6;
const COPY: i32 = 2;
const MOVE: i32 = 4;
const LINK: i32 = 8;

type Counter = Rc<dyn Fn()>;

/// One sidebar signal: the boolean that shows its row, how to connect a counting hook and how
/// to trigger it as the probe does.
struct SidebarSignal {
    name: &'static str,
    shows: Option<PlacesBoolean>,
    row: Option<&'static str>,
}

const SIGNALS: [SidebarSignal; 10] = [
    SidebarSignal {
        name: "open-location",
        shows: None,
        row: Some("Home"),
    },
    SidebarSignal {
        name: "show-other-locations",
        shows: Some(PlacesBoolean::ShowOtherLocations),
        row: Some("Other Locations"),
    },
    SidebarSignal {
        name: "show-other-locations-with-flags",
        shows: Some(PlacesBoolean::ShowOtherLocations),
        row: Some("Other Locations"),
    },
    SidebarSignal {
        name: "show-enter-location",
        shows: Some(PlacesBoolean::ShowEnterLocation),
        row: Some("Enter Location"),
    },
    SidebarSignal {
        name: "show-connect-to-server",
        shows: Some(PlacesBoolean::ShowConnectToServer),
        row: Some("Connect to Server"),
    },
    SidebarSignal {
        name: "show-starred-location",
        shows: Some(PlacesBoolean::ShowStarredLocation),
        row: Some("Starred"),
    },
    SidebarSignal {
        name: "populate-popup",
        shows: None,
        row: None,
    },
    SidebarSignal {
        name: "show-error-message",
        shows: None,
        row: None,
    },
    SidebarSignal {
        name: "drag-action-ask",
        shows: None,
        row: None,
    },
    SidebarSignal {
        name: "drag-perform-drop",
        shows: None,
        row: None,
    },
];

fn matches(name: &str, action: &PlacesAction) -> bool {
    matches!(
        (name, action),
        ("open-location", PlacesAction::OpenLocation { .. })
            | ("show-other-locations", PlacesAction::ShowOtherLocations)
            | (
                "show-other-locations-with-flags",
                PlacesAction::ShowOtherLocationsWithFlags(_)
            )
            | ("show-enter-location", PlacesAction::ShowEnterLocation)
            | ("show-connect-to-server", PlacesAction::ShowConnectToServer)
            | ("show-starred-location", PlacesAction::ShowStarredLocation)
            | ("populate-popup", PlacesAction::PopulatePopup { .. })
            | ("show-error-message", PlacesAction::ShowErrorMessage { .. })
    )
}

fn connect(sidebar: &PlacesSidebar, name: &'static str, hook: Counter) -> HandlerId {
    match name {
        "drag-action-ask" => sidebar.connect_drag_action_ask(false, move |_| {
            hook();
            0
        }),
        "drag-perform-drop" => sidebar.connect_drag_perform_drop(false, move |_| hook()),
        _ => sidebar.connect_action(move |action| {
            if matches(name, action) {
                hook();
            }
        }),
    }
}

fn row_index(sidebar: &PlacesSidebar, title: &str) -> Option<usize> {
    sidebar
        .rows()
        .iter()
        .position(|row| row.place.title == title)
}

fn location(fixture: &Fixture, relative: &str) -> PlaceLocation {
    let uri = format!("file://{}", fixture.path(relative).display());
    PlaceLocation::from_uri(&uri).unwrap()
}

fn trigger(sidebar: &PlacesSidebar, fixture: &Fixture, signal: &SidebarSignal) {
    let no_flags = PlacesOpenFlags::from_bits(0).unwrap();
    let _ = match signal.name {
        "populate-popup" => row_index(sidebar, "Documents").map_or(Ok(()), |index| {
            sidebar.populate_popup(index, &Menu::new(&MenuEnvironment::default()).unwrap())
        }),
        "show-error-message" => sidebar.show_error_message("primary", "secondary"),
        "drag-action-ask" => sidebar.ask_drag_action(ASKED_ACTIONS).map(drop),
        "drag-perform-drop" => sidebar.perform_drag_drop(
            &location(fixture, "Documents"),
            &[location(fixture, "Desktop/d.txt")],
            COPY,
        ),
        _ => signal
            .row
            .and_then(|title| row_index(sidebar, title))
            .map_or(Ok(()), |index| sidebar.activate(index, no_flags)),
    };
}

/// The k01 signal steps for one sidebar signal, as the probe prints them.
fn steps(
    stage: &Stage<'_>,
    fixture: &Fixture,
    signal: &SidebarSignal,
) -> Vec<(&'static str, String)> {
    let sidebar = PlacesSidebar::new(fixture.places().catalog()).unwrap();
    if let Some(shows) = signal.shows {
        sidebar.set_boolean(shows, true).unwrap();
    }
    let _placed = stage.place(&OwnedWidget::new(sidebar.clone()), Phase::Mapped);
    let runs = Rc::new(Cell::new(0));
    let sink = runs.clone();
    let id = connect(
        &sidebar,
        signal.name,
        Rc::new(move || sink.set(sink.get() + 1)),
    );
    trigger(&sidebar, fixture, signal);
    let mut rows = vec![("live", runs.get().to_string())];
    sidebar.disconnect(id);
    runs.set(0);
    let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
    let (sink, slot, handle) = (runs.clone(), own.clone(), sidebar.clone());
    let id = connect(
        &sidebar,
        signal.name,
        Rc::new(move || {
            sink.set(sink.get() + 1);
            if let Some(id) = slot.get() {
                handle.disconnect(id);
            }
        }),
    );
    own.set(Some(id));
    trigger(&sidebar, fixture, signal);
    trigger(&sidebar, fixture, signal);
    rows.push(("self-off", runs.get().to_string()));
    runs.set(0);
    let second = Rc::new(Cell::new(0));
    let (sink, weak) = (runs.clone(), sidebar.widget().downgrade());
    connect(
        &sidebar,
        signal.name,
        Rc::new(move || {
            sink.set(sink.get() + 1);
            if let Some(widget) = weak.upgrade() {
                widget.destroy();
            }
        }),
    );
    let sink = second.clone();
    connect(
        &sidebar,
        signal.name,
        Rc::new(move || sink.set(sink.get() + 1)),
    );
    trigger(&sidebar, fixture, signal);
    rows.push(("destroy", format!("{},{}", runs.get(), second.get())));
    runs.set(0);
    second.set(0);
    trigger(&sidebar, fixture, signal);
    rows.push(("after", format!("{},{}", runs.get(), second.get())));
    rows
}

#[test]
fn places_sidebar_signals_run_disconnect_and_die_with_the_sidebar_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let stage = Stage::new(&scene);
        let fixture = Fixture::build("gtk2-r07-places");
        let mut sweep = Sweep::new("places sidebar signal steps");
        for signal in &SIGNALS {
            for (step, got) in steps(&stage, &fixture, signal) {
                let want = table.want(&format!("signal|{} {step}", signal.name));
                sweep.check(signal.name, step, format!("{got}|").as_str(), want);
            }
        }
        sweep.finish();
    });
}

fn relative(fixture: &Fixture, location: &PlaceLocation) -> String {
    let home = format!("file://{}", fixture.path("").display());
    let home = home.trim_end_matches('/');
    location.uri().replacen(home, "file://~", 1)
}

#[test]
fn places_sidebar_handlers_run_in_order_with_gtk_arguments_and_returns() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let stage = Stage::new(&scene);
        let fixture = Rc::new(Fixture::build("gtk2-r07-places-order"));
        let mut sweep = Sweep::new("places sidebar dispatch");
        let sidebar = PlacesSidebar::new(fixture.places().catalog()).unwrap();
        let _placed = stage.place(&OwnedWidget::new(sidebar.clone()), Phase::Mapped);
        let order: Rc<RefCell<String>> = Rc::default();
        let take = || std::mem::take(&mut *order.borrow_mut());
        let sink = order.clone();
        sidebar.connect_drag_action_ask(false, move |_| {
            sink.borrow_mut().push_str("a,");
            COPY
        });
        let sink = order.clone();
        sidebar.connect_drag_action_ask(false, move |_| {
            sink.borrow_mut().push_str("b,");
            MOVE
        });
        let sink = order.clone();
        sidebar.connect_drag_action_ask(true, move |event| {
            sink.borrow_mut()
                .push_str(&format!("after:{},", event.actions));
            LINK
        });
        let result = sidebar.ask_drag_action(ASKED_ACTIONS).unwrap();
        let got = format!("{}|{result}", take());
        sweep.check(
            "drag-action-ask",
            "order",
            got.as_str(),
            table.want("dispatch|drag-action-ask"),
        );
        let (sink, home) = (order.clone(), fixture.clone());
        sidebar.connect_action(move |action| {
            let entry = match action {
                PlacesAction::OpenLocation { location, flags } => {
                    format!("a:{}:{},", relative(&home, location), flags.bits())
                }
                PlacesAction::ShowOtherLocations => "other,".to_owned(),
                PlacesAction::ShowOtherLocationsWithFlags(flags) => {
                    format!("with-flags:{},", flags.bits())
                }
                PlacesAction::ShowErrorMessage { primary, secondary } => {
                    format!("error:{primary}/{secondary},")
                }
                PlacesAction::PopulatePopup { location, .. } => format!(
                    "popup:GtkMenu:{}:null,",
                    location
                        .as_ref()
                        .map_or("null".to_owned(), |l| relative(&home, l))
                ),
                _ => return,
            };
            sink.borrow_mut().push_str(&entry);
        });
        let sink = order.clone();
        sidebar.connect_action(move |action| {
            if let PlacesAction::OpenLocation { flags, .. } = action {
                sink.borrow_mut()
                    .push_str(&format!("after:{},", flags.bits()));
            }
        });
        let no_flags = PlacesOpenFlags::from_bits(0).unwrap();
        let documents = row_index(&sidebar, "Documents").unwrap();
        sidebar.activate(documents, no_flags).unwrap();
        sweep.check(
            "open-location",
            "order",
            take().as_str(),
            table.want("dispatch|open-location"),
        );
        let both = PlacesOpenFlags::from_bits(
            PlacesOpenFlags::NORMAL.bits() | PlacesOpenFlags::NEW_TAB.bits(),
        )
        .unwrap();
        sidebar.set_open_flags(both).unwrap();
        let music = row_index(&sidebar, "Music").unwrap();
        sidebar.activate(music, no_flags).unwrap();
        let want = table.want("dispatch|open-location flags");
        sweep.check("open-location", "flags", take().as_str(), want);
        sidebar
            .set_boolean(PlacesBoolean::ShowOtherLocations, true)
            .unwrap();
        let other = row_index(&sidebar, "Other Locations").unwrap();
        sidebar.activate(other, no_flags).unwrap();
        let want = table.want("dispatch|show-other-locations");
        sweep.check("show-other-locations", "order", take().as_str(), want);
        sidebar.show_error_message("p", "s").unwrap();
        let documents = row_index(&sidebar, "Documents").unwrap();
        sidebar
            .populate_popup(documents, &Menu::new(&MenuEnvironment::default()).unwrap())
            .unwrap();
        let (sink, home) = (order.clone(), fixture.clone());
        sidebar.connect_drag_perform_drop(false, move |event| {
            let entry = format!(
                "drop:{}:{}:{},",
                relative(&home, &event.destination),
                event.source_files.len(),
                event.action
            );
            sink.borrow_mut().push_str(&entry);
        });
        sidebar
            .perform_drag_drop(
                &location(&fixture, "Documents"),
                &[location(&fixture, "Desktop/d.txt")],
                COPY,
            )
            .unwrap();
        let want = table.want("dispatch|error popup drop");
        sweep.check("error popup drop", "order", take().as_str(), want);
        sweep.finish();
    });
}

/// Host row (k11): HexTk's catalog always offers Recent (GTK's sandbox has no recent:/// VFS), so
/// the Recent row is left out of the comparison.
const HOST_ROW: &str = "Recent";
/// GTK loads bookmarks asynchronously, so an unrealized sidebar read at once has no Sub row yet;
/// HexTk's explicit catalog has it from the start.
const ASYNC_BOOKMARK: &str = "Sub:1;";

fn rows_state(sidebar: &PlacesSidebar) -> String {
    sidebar
        .rows()
        .iter()
        .filter(|row| row.place.title != HOST_ROW)
        .map(|row| {
            format!(
                "{}:{};",
                row.place.title,
                u8::from(row.button.widget().is_sensitive())
            )
        })
        .collect()
}

#[test]
fn places_sidebar_drop_targets_show_and_hide_like_gtk_at_their_limits() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let stage = Stage::new(&scene);
        let fixture = Fixture::build("gtk2-r07-places-drop");
        let mut sweep = Sweep::new("places sidebar drop targets");
        let sidebar = PlacesSidebar::new(fixture.places().catalog()).unwrap();
        let placed = stage.place(&OwnedWidget::new(sidebar.clone()), Phase::Mapped);
        let mut row = |case: &str, got: String| {
            sweep.check(
                case,
                "drop",
                got.as_str(),
                table.want(&format!("drop|{case}")),
            );
        };
        row("initial", rows_state(&sidebar));
        sidebar.set_drop_targets_visible(false, None).unwrap();
        row("hide when hidden", rows_state(&sidebar));
        sidebar.set_drop_targets_visible(true, None).unwrap();
        row("show", rows_state(&sidebar));
        sidebar.set_drop_targets_visible(true, None).unwrap();
        row("show again", rows_state(&sidebar));
        sidebar
            .set_boolean(PlacesBoolean::ShowOtherLocations, true)
            .unwrap();
        row("rows rebuilt while shown", rows_state(&sidebar));
        sidebar.set_drop_targets_visible(false, None).unwrap();
        row("hide", rows_state(&sidebar));
        drop(placed);
        let unrealized = PlacesSidebar::new(fixture.places().catalog()).unwrap();
        unrealized.set_drop_targets_visible(true, None).unwrap();
        let got = rows_state(&unrealized);
        let want = format!("{}{ASYNC_BOOKMARK}", table.want("drop|show unrealized"));
        sweep.check("show unrealized", "drop", got.as_str(), want.as_str());
        let destroyed = PlacesSidebar::new(fixture.places().catalog()).unwrap();
        destroyed.widget().destroy();
        assert!(
            destroyed.set_drop_targets_visible(true, None).is_err(),
            "terminal destroy: a destroyed sidebar refuses drop targets"
        );
        sweep.finish();
    });
}

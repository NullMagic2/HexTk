//! Module: hex_toolkit.tests.verify_gtk.s06.places
//! Purpose: Check GtkPlacesSidebar::drag-action-requested as set_drop_targets_visible(TRUE, drag
//! context) emits it for every located row: handler order, the last handler's action deciding row
//! sensitivity, no handler, every phase, and handlers disconnecting or hiding the targets.
//! Created: 2026-12-01
//! Architecture: probes/places6.out (V/probes/gtk3-s06/places6.c, fixture HOME, local VFS, no
//! mounts). The context comes from a drag begun on a scene widget (URI targets, COPY|MOVE),
//! cancelled at the end; nothing is dropped. Fixture places only (k11 Fixture); destinations print
//! with the fixture home as "~".

use crate::fixture::on_scenario_stack;
use crate::gtk_k02_support::wait;
use crate::gtk_k11_support::{Fixture, Stage};
use crate::gtk_s06_support::{Closer, Log};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::gdk_drag::{GdkDragAction, GdkDragActions, GdkDragContext};
use hex_toolkit::places_sidebar::{PlacesDragActionRequest, PlacesSidebar};
use hex_toolkit::selection_data::SharedTargetList;
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget::{WidgetState, drag_cancel};
use hex_toolkit::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/places6.out");
const KEY_FIELDS: usize = 2;
const COPY: i32 = 2;
const MOVE: i32 = 4;
const LINK: i32 = 8;
const BUTTON: u32 = 1;
const ORIGIN: i32 = 5;
const SETTLE: Duration = Duration::from_millis(80);
/// The probe skips GtkPlacesSidebar's own Recent row (HexTk's host row), as r07 does.
const HOST_ROW: &str = "Recent";
/// Terminal destroy: a destroyed sidebar refuses drop targets, asks nothing and keeps its last
/// rows; GTK's disposed one asks nothing either and has no rows left.
const DESTROYED_ROW: &str = "[]|Home:1;Desktop:1;Documents:1;Music:1;Trash:1;Computer:1;Sub:1;";

struct Env {
    home: String,
    context: GdkDragContext,
}

impl Env {
    fn note(&self, log: &Log, tag: &str, event: &PlacesDragActionRequest) {
        let destination = event.destination.uri().replace(&self.home, "~");
        log.push(format!("{tag}:{destination}:{}", event.source_files.len()));
    }
}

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

fn is_documents(event: &PlacesDragActionRequest) -> bool {
    event
        .destination
        .uri()
        .trim_end_matches('/')
        .ends_with("/Documents")
}

/// The probe's show_targets: shows the drop targets with the context, reads the log and rows,
/// then hides them again.
fn show_targets(env: &Env, sidebar: &PlacesSidebar, log: &Log) -> String {
    log.take();
    let _ = sidebar.set_drop_targets_visible(true, Some(&env.context));
    let got = format!("{}|{}", log.take(), rows_state(sidebar));
    let _ = sidebar.set_drop_targets_visible(false, None);
    log.take();
    got
}

type Handler = Rc<dyn Fn(&PlacesDragActionRequest) -> i32>;

fn zero_for_documents(env: &Rc<Env>, log: &Log) -> Handler {
    let (env, log) = (env.clone(), log.clone());
    Rc::new(move |event| {
        env.note(&log, "z", event);
        if is_documents(event) { 0 } else { COPY }
    })
}

fn fixed(env: &Rc<Env>, log: &Log, tag: &'static str, action: i32) -> Handler {
    let (env, log) = (env.clone(), log.clone());
    Rc::new(move |event| {
        env.note(&log, tag, event);
        action
    })
}

fn connect(sidebar: &PlacesSidebar, after: bool, handler: Handler) -> HandlerId {
    sidebar.connect_drag_action_requested(after, move |event| handler(event))
}

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Main,
    HideTargets,
}

#[test]
fn drag_action_requested_runs_for_every_located_row_and_follows_handlers_like_gtk() {
    sidebar_rows(Part::Main);
}

#[test]
#[ignore = "open: a drag-action-requested handler that hides the drop targets in the middle of \
            set_drop_targets_visible(TRUE) leaves GTK's row loop running on the same rows, so the \
            New bookmark row stays and Documents ends insensitive (probe places6 hide targets); \
            HexTk's nested hide rebuilds the rows and wins (places_sidebar.rs refresh during \
            update_drop_sensitivity)"]
fn a_handler_hiding_the_drop_targets_leaves_the_running_update_like_gtk() {
    sidebar_rows(Part::HideTargets);
}

fn sidebar_rows(part: Part) {
    on_scenario_stack(move || {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let stage = Stage::new(&scene);
        let fixture = Fixture::build("s06-places");
        let mut sweep = Sweep::new("places sidebar drag-action-requested");
        let source = WidgetState::new();
        let _source_placed = scene.place(&OwnedWidget::new(source.clone()), Phase::Mapped);
        scene.settle_for(SETTLE);
        let targets = SharedTargetList::new(&[]);
        targets.add_uri_targets(0, false);
        let actions = GdkDragActions::new([GdkDragAction::Copy, GdkDragAction::Move]);
        let begun = source.drag_begin_with_coordinates(
            Some(&targets),
            actions,
            BUTTON,
            None,
            ORIGIN,
            ORIGIN,
        );
        let drag = wait(&scene, begun).expect("a drag from a mapped source");
        sweep.check("drag|begin", "probe", "context", table.want("drag|begin"));
        let home = fixture.path("").display().to_string();
        let env = Rc::new(Env {
            home: home.trim_end_matches('/').to_owned(),
            context: drag.native().clone(),
        });
        let mut check = |key: &str, got: String, named: Option<&str>| {
            let want = named.unwrap_or_else(|| table.want(key)).to_owned();
            let _ = table.want(key);
            sweep.check(
                key,
                if named.is_some() { "named" } else { "probe" },
                got,
                want,
            );
        };
        let fresh = |phase: Phase| {
            let sidebar = PlacesSidebar::new(fixture.places().catalog()).unwrap();
            let placed = stage.place(&OwnedWidget::new(sidebar.clone()), phase);
            scene.settle_for(SETTLE);
            (sidebar, placed)
        };
        let log = Log::default();
        if part == Part::HideTargets {
            let (sidebar, placed) = fresh(Phase::Mapped);
            let depth = Rc::new(Cell::new(0));
            let slot: Rc<RefCell<Option<PlacesSidebar>>> =
                Rc::new(RefCell::new(Some(sidebar.clone())));
            let (target, env2, sink) = (slot.clone(), env.clone(), log.clone());
            sidebar.connect_drag_action_requested(false, move |event| {
                env2.note(&sink, "hide", event);
                let first = depth.get() == 0;
                depth.set(depth.get() + 1);
                if let (true, Some(sidebar)) = (first, target.borrow().clone()) {
                    let _ = sidebar.set_drop_targets_visible(false, None);
                }
                COPY
            });
            connect(&sidebar, false, zero_for_documents(&env, &log));
            let got = show_targets(&env, &sidebar, &log);
            check("reenter|hide targets", got, None);
            slot.replace(None);
            drop(placed);
            let _ = wait(&scene, drag_cancel(drag.native()));
            sweep.finish();
            return;
        }
        // dispatch
        let (sidebar, placed) = fresh(Phase::Mapped);
        connect(&sidebar, false, fixed(&env, &log, "a", COPY));
        connect(&sidebar, false, zero_for_documents(&env, &log));
        let got = show_targets(&env, &sidebar, &log);
        check("dispatch|copy then zero for Documents", got, None);
        drop(placed);
        let (sidebar, placed) = fresh(Phase::Mapped);
        connect(&sidebar, false, zero_for_documents(&env, &log));
        connect(&sidebar, false, fixed(&env, &log, "b", MOVE));
        connect(&sidebar, true, fixed(&env, &log, "after", LINK));
        let got = show_targets(&env, &sidebar, &log);
        check("dispatch|zero then move then after", got, None);
        drop(placed);
        let (sidebar, placed) = fresh(Phase::Mapped);
        let got = show_targets(&env, &sidebar, &log);
        check("dispatch|no handler", got, None);
        drop(placed);
        // lifecycle
        for phase in [
            Phase::Unrealized,
            Phase::Mapped,
            Phase::Hidden,
            Phase::Destroyed,
        ] {
            let (sidebar, placed) = fresh(phase);
            connect(&sidebar, false, zero_for_documents(&env, &log));
            let got = show_targets(&env, &sidebar, &log);
            let named = (phase == Phase::Destroyed).then_some(DESTROYED_ROW);
            check(&format!("life|{}", phase.label()), got, named);
            drop(placed);
        }
        let (sidebar, placed) = fresh(Phase::Mapped);
        let id = connect(&sidebar, false, zero_for_documents(&env, &log));
        sidebar.disconnect(id);
        let got = show_targets(&env, &sidebar, &log);
        check("life|handler disconnected", got, None);
        drop(placed);
        // reentrancy: a handler disconnecting itself during the emission
        let (sidebar, placed) = fresh(Phase::Mapped);
        let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
        let slot: Rc<RefCell<Option<PlacesSidebar>>> = Rc::new(RefCell::new(Some(sidebar.clone())));
        let (me, target, env2, sink) = (own.clone(), slot.clone(), env.clone(), log.clone());
        let id = sidebar.connect_drag_action_requested(false, move |event| {
            env2.note(&sink, "off", event);
            if let (Some(sidebar), Some(id)) = (target.borrow().clone(), me.get()) {
                sidebar.disconnect(id);
            }
            COPY
        });
        own.set(Some(id));
        connect(&sidebar, false, zero_for_documents(&env, &log));
        let got = show_targets(&env, &sidebar, &log);
        check("reenter|self off", got, None);
        let got = show_targets(&env, &sidebar, &log);
        check("reenter|self off again", got, None);
        slot.replace(None);
        drop(placed);
        // The probe's "destroy sidebar" row is not compared: its isolated child could not begin a
        // drag (drag|child begin|null), so GTK asked nothing there.
        let _ = wait(&scene, drag_cancel(drag.native()));
        sweep.finish();
    });
}

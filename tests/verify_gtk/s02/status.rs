//! Module: hex_toolkit.tests.verify_gtk.s02.status
//! Purpose: Sweep GtkStatusIcon through its tray states against GTK 3.24: every class handler
//! (activate, popup_menu, button press and release, scroll, query_tooltip, size_changed) in the
//! untrayed, docked and hidden states, the visible and screen reads and the file writes there,
//! and the release of the class when the icon drops.
//! Created: 2026-11-30
//! Architecture: probes/status3.out (V/probes/gtk3-s02/status3.c, the gtk2-r02 tray manager in
//! its own process). The scripted tray manager, the logging class and the event builders are
//! gtk2-r02's (status_tray.rs, status_class.rs), on the runner's Xvfb only. A status icon has
//! no destroy: its lifecycle states are untrayed, docked, hidden and dropped.

#[allow(dead_code)]
#[path = "../../verify_v03_xembed/harness.rs"]
mod harness;

use crate::fixture::on_scenario_stack;
use crate::gtk_r02_support::pixels;
use crate::sweep::{ProbeTable, Sweep};
use harness::{XSession, pump_until};
use hex_toolkit::context::MainContext;
use hex_toolkit::gdk_event::{
    GdkEvent, GdkEventPayload, GdkEventType, GdkPointerEvent, GdkScrollDirection,
};
use hex_toolkit::status_icon::{
    StatusIcon, StatusIconClass, StatusIconError, StatusIconEvent, StatusIconStorage,
    StatusIconValue,
};
use hex_toolkit::tooltip::Tooltip;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use hex_toolkit::x11::{
    X11Atom, X11AtomName, X11EventKind, X11NativeDesktopOperation, X11PropertyData, X11PropertyMode,
};
use hex_toolkit::x11_worker::{X11Operation, X11OperationResult};
use hex_toolkit::xembed::{Socket, SocketClass};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/status3.out");
const KEY_FIELDS: usize = 2;
const ICON_ID: &str = "verify-gtk-s02";
const SOCKET_SIDE: i32 = 24;
const ICON_SIDE: u32 = 16;
const TRAY_WAIT: Duration = Duration::from_secs(5);
const TRAY_SETTLE: Duration = Duration::from_millis(100);
const REQUEST_DOCK: u32 = 0;
const HORIZONTAL: u32 = 0;
const CURRENT_TIME: u32 = 0;
const ICON_FILE: &str = crate::gtk_r02_support::ICON_FILE;

type Log = Rc<RefCell<Vec<String>>>;

struct LogClass(Log);

fn event_code(event: &GdkEvent) -> i32 {
    event.get_event_type() as i32
}

fn direction_code(direction: GdkScrollDirection) -> i32 {
    match direction {
        GdkScrollDirection::Up => 0,
        GdkScrollDirection::Down => 1,
        GdkScrollDirection::Left => 2,
        GdkScrollDirection::Right => 3,
        GdkScrollDirection::Smooth => 4,
    }
}

impl StatusIconClass for LogClass {
    fn activate(&self, _icon: &StatusIcon) -> Result<(), StatusIconError> {
        self.0.borrow_mut().push("class:activate".to_owned());
        Ok(())
    }

    fn popup_menu(
        &self,
        _icon: &StatusIcon,
        event: &StatusIconEvent,
    ) -> Result<(), StatusIconError> {
        if let StatusIconEvent::PopupMenu {
            button, timestamp, ..
        } = event
        {
            let (button, time) = (button.unwrap_or(0), timestamp.unwrap_or(0));
            self.0
                .borrow_mut()
                .push(format!("class:popup-menu {button} {time}"));
        }
        Ok(())
    }

    fn button_press_event(
        &self,
        _icon: &StatusIcon,
        event: &GdkEvent,
    ) -> Result<bool, StatusIconError> {
        let button = event.get_button().unwrap_or(0);
        self.0
            .borrow_mut()
            .push(format!("class:button-press {} {button}", event_code(event)));
        Ok(false)
    }

    fn button_release_event(
        &self,
        _icon: &StatusIcon,
        event: &GdkEvent,
    ) -> Result<bool, StatusIconError> {
        let button = event.get_button().unwrap_or(0);
        self.0.borrow_mut().push(format!(
            "class:button-release {} {button}",
            event_code(event)
        ));
        Ok(false)
    }

    fn query_tooltip(
        &self,
        _icon: &StatusIcon,
        x: i32,
        y: i32,
        keyboard: bool,
        _tooltip: &Tooltip,
    ) -> Result<bool, StatusIconError> {
        let keyboard = i32::from(keyboard);
        self.0
            .borrow_mut()
            .push(format!("class:query-tooltip {x} {y} {keyboard}"));
        Ok(false)
    }

    fn scroll_event(&self, _icon: &StatusIcon, event: &GdkEvent) -> Result<bool, StatusIconError> {
        // The class reads the event's direction field, as GTK's handler reads e->direction
        // (gdk_event_get_scroll_direction refuses smooth scrolls).
        let direction = match event.payload() {
            GdkEventPayload::Scroll { direction, .. } => direction_code(*direction),
            _ => -1,
        };
        self.0
            .borrow_mut()
            .push(format!("class:scroll {direction}"));
        Ok(false)
    }

    fn size_changed(&self, _icon: &StatusIcon, size: i32) -> Result<bool, StatusIconError> {
        self.0
            .borrow_mut()
            .push(format!("class:size-changed {size}"));
        Ok(false)
    }
}

fn button(kind: GdkEventType, number: u32) -> GdkEvent {
    let mut event = GdkEvent::new(kind);
    event
        .set_payload(GdkEventPayload::Button {
            pointer: GdkPointerEvent::default(),
            button: number,
        })
        .unwrap();
    event
}

fn scroll(direction: GdkScrollDirection) -> GdkEvent {
    let mut event = GdkEvent::new(GdkEventType::Scroll);
    event
        .set_payload(GdkEventPayload::Scroll {
            pointer: GdkPointerEvent::default(),
            direction,
            delta: Default::default(),
            is_stop: false,
        })
        .unwrap();
    event
}

fn popup(button: u32, time: u32) -> StatusIconEvent {
    StatusIconEvent::PopupMenu {
        button: Some(button),
        timestamp: Some(time),
        x: 0,
        y: 0,
    }
}

fn tooltip_event(x: i32, y: i32, keyboard: bool) -> StatusIconEvent {
    StatusIconEvent::QueryTooltip {
        x,
        y,
        keyboard,
        tooltip: Tooltip::new(),
    }
}

fn atom(session: &XSession, name: &str) -> X11Atom {
    let name = X11AtomName::new(name.as_bytes().to_vec()).unwrap();
    let pending = session
        .display
        .worker()
        .submit(X11Operation::InternAtom {
            name,
            only_if_exists: false,
        })
        .unwrap();
    match session.run(pending) {
        Ok(X11OperationResult::AtomInterned(Some(atom))) => atom,
        other => panic!("atom interns: {other:?}"),
    }
}

struct KeepSocket;

impl SocketClass for KeepSocket {
    fn plug_removed(&self, _socket: &Socket) -> bool {
        true
    }
}

/// The scripted manager: its toplevel and socket, and the dock requests it has seen.
struct TrayManager {
    window: Window,
    socket: Socket,
    queued: Rc<RefCell<Vec<u32>>>,
}

impl TrayManager {
    fn start(session: &XSession, others: &[&XSession]) -> Self {
        let window = Window::with_environment(&session.environment).unwrap();
        let socket = Socket::new();
        // The probe's manager keeps its socket when a plug leaves (plug-removed returns TRUE).
        socket.set_class(Some(Rc::new(KeepSocket)));
        socket
            .widget()
            .set_size_request(SOCKET_SIDE, SOCKET_SIDE)
            .unwrap();
        window
            .set_child(Some(&OwnedWidget::new(socket.clone())))
            .unwrap();
        socket.widget().show().unwrap();
        window.widget().show().unwrap();
        let mut all = vec![session];
        all.extend_from_slice(others);
        assert!(pump_until(&all, TRAY_WAIT, || window.widget().get_mapped()));
        let native = window
            .native_adapter()
            .expect("a mapped manager has an adapter");
        let gdk = native.native_window();
        let x11 = gdk.native_window();
        let (selection, opcode) = (
            atom(session, "_NET_SYSTEM_TRAY_S0"),
            atom(session, "_NET_SYSTEM_TRAY_OPCODE"),
        );
        let orientation = atom(session, "_NET_SYSTEM_TRAY_ORIENTATION");
        let cardinal = atom(session, "CARDINAL");
        session
            .run(
                session
                    .display
                    .native_operation(X11NativeDesktopOperation::PropertyChange {
                        window: x11.clone(),
                        property: orientation,
                        property_type: cardinal,
                        mode: X11PropertyMode::Replace,
                        data: X11PropertyData::from_words(vec![HORIZONTAL]).unwrap(),
                    }),
            )
            .unwrap();
        let queued: Rc<RefCell<Vec<u32>>> = Rc::default();
        let sink = queued.clone();
        gdk.connect_event(move |event| {
            if let X11EventKind::ClientMessage {
                message_type, data, ..
            } = &event.kind
            {
                let word = |index: usize| {
                    u32::from_le_bytes(data[index * 4..index * 4 + 4].try_into().unwrap())
                };
                if *message_type == opcode.id() && word(1) == REQUEST_DOCK {
                    sink.borrow_mut().push(word(2));
                }
            }
        });
        session
            .run(
                session
                    .display
                    .native_operation(X11NativeDesktopOperation::SelectionOwnerSet {
                        selection,
                        window: Some(x11),
                        time: CURRENT_TIME,
                    }),
            )
            .unwrap();
        session.sync();
        Self {
            window,
            socket,
            queued,
        }
    }

    /// Embeds the queued dock windows (outside the event callback).
    fn serve(&self) {
        let queued: Vec<u32> = self.queued.borrow_mut().drain(..).collect();
        for window in queued {
            let _ = self.socket.add_id(window);
        }
    }
}

struct Tray {
    context: MainContext,
    icon_session: XSession,
    manager_session: XSession,
    manager: Option<TrayManager>,
    icon: StatusIcon,
    notes: Rc<RefCell<Vec<&'static str>>>,
}

impl Tray {
    /// Starts the manager first when asked, then builds the icon and its tray window.
    fn open(with_manager: bool, class: Rc<dyn StatusIconClass>) -> Self {
        let context = MainContext::new();
        let icon_session = XSession::open(&context);
        let manager_session = XSession::open(&context);
        let manager = with_manager.then(|| TrayManager::start(&manager_session, &[&icon_session]));
        // The logging class needs with_class; the tray window then takes the icon session's
        // environment and its default screen.
        let icon = StatusIcon::with_class(ICON_ID, class).unwrap();
        icon.set_from_pixbuf(Some(pixels(ICON_SIDE))).unwrap();
        icon.set_title("t").unwrap();
        let notes: Rc<RefCell<Vec<&'static str>>> = Rc::default();
        let sink = notes.clone();
        icon.connect_notify(move |change| sink.borrow_mut().push(change.name));
        let tray = Self {
            context,
            icon_session,
            manager_session,
            manager,
            icon,
            notes,
        };
        let created = tray.icon_session.run(
            tray.icon
                .create_tray_window(&tray.icon_session.environment, CURRENT_TIME),
        );
        // The caller keeps no binding handle, as GTK callers hold none.
        drop(created.expect("the tray window binds"));
        tray
    }

    fn pump_until(&self, condition: impl Fn() -> bool) -> bool {
        let sessions = [&self.icon_session, &self.manager_session];
        pump_until(&sessions, TRAY_WAIT, || {
            if let Some(manager) = &self.manager {
                manager.serve();
            }
            condition()
        })
    }

    fn settle(&self) {
        let start = std::time::Instant::now();
        self.pump_until(|| start.elapsed() >= TRAY_SETTLE);
    }

    fn take_notes(&self) -> String {
        format!("[{}]", self.notes.take().join(","))
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        if let Some(manager) = &self.manager {
            manager.window.widget().destroy();
        }
        let _ = &self.context;
        // Both X clients end with the test (see s02 support: the shared server's client limit).
        self.icon_session.display.close();
        self.manager_session.display.close();
    }
}

fn handler_name(event: &StatusIconEvent) -> &'static str {
    match event {
        StatusIconEvent::Activate => "activate",
        StatusIconEvent::PopupMenu { .. } => "popup-menu",
        StatusIconEvent::ButtonPress(_) => "button-press",
        StatusIconEvent::ButtonRelease(_) => "button-release",
        StatusIconEvent::Scroll(_) | StatusIconEvent::HostScroll { .. } => "scroll",
        StatusIconEvent::QueryTooltip { .. } => "query-tooltip",
        StatusIconEvent::SizeChanged(_) => "size-changed",
    }
}

/// (signal, event, prints the return value): the probe's emissions().
fn emissions() -> Vec<(&'static str, StatusIconEvent, bool)> {
    vec![
        ("activate", StatusIconEvent::Activate, false),
        ("popup-menu", popup(3, 1234), false),
        (
            "button-press-event",
            StatusIconEvent::ButtonPress(button(GdkEventType::ButtonPress, 1)),
            true,
        ),
        (
            "button-release-event",
            StatusIconEvent::ButtonRelease(button(GdkEventType::ButtonRelease, 3)),
            true,
        ),
        (
            "scroll-event",
            StatusIconEvent::Scroll(scroll(GdkScrollDirection::Up)),
            true,
        ),
        ("query-tooltip", tooltip_event(3, 4, false), true),
        ("size-changed", StatusIconEvent::SizeChanged(24), true),
    ]
}

fn storage(icon: &StatusIcon) -> &'static str {
    match icon.get_storage_type() {
        StatusIconStorage::Empty => "empty",
        StatusIconStorage::IconName => "icon-name",
        StatusIconStorage::Pixbuf => "pixbuf",
        _ => "other",
    }
}

/// Opens the state: untrayed (no manager), docked (embedded) or hidden (docked, then made
/// invisible); returns the tray and the class log.
fn open_state(state: &str) -> (Tray, Log) {
    let log: Log = Rc::default();
    let tray = Tray::open(state != "untrayed", Rc::new(LogClass(log.clone())));
    if state != "untrayed" {
        assert!(
            tray.pump_until(|| tray.icon.is_embedded()),
            "the icon docks"
        );
    }
    tray.settle();
    if state == "hidden" {
        tray.icon.set_visible(false).unwrap();
        tray.settle();
    }
    let sink = log.clone();
    tray.icon.connect_event(move |event| {
        sink.borrow_mut()
            .push(format!("handler:{}", handler_name(event)));
        false
    });
    log.take();
    tray.take_notes();
    (tray, log)
}

const STATES: [&str; 3] = ["untrayed", "docked", "hidden"];

#[test]
fn status_icon_class_handlers_run_in_every_tray_state_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("status icon class handlers by state");
        for state in STATES {
            let (tray, log) = open_state(state);
            for (signal, event, returns) in emissions() {
                let result = tray.icon.emit(event);
                let mut got = format!("[{}]", log.take().join(","));
                if returns {
                    got = format!("{got} {}", i32::from(result.unwrap_or(false)));
                }
                sweep.check(
                    signal,
                    state,
                    got.as_str(),
                    table.want(&format!("{state}|{signal}")),
                );
            }
            drop(tray);
        }
        sweep.finish();
    });
}

#[test]
fn status_icon_visible_screen_and_file_writes_follow_gtk_in_every_tray_state() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("status icon reads and file writes by state");
        for state in STATES {
            let (tray, _log) = open_state(state);
            let icon = &tray.icon;
            let mut rows = vec![
                ("get_visible", icon.get_visible().to_string()),
                (
                    "get_screen",
                    if icon.get_screen().is_some() {
                        "default"
                    } else {
                        "null"
                    }
                    .to_owned(),
                ),
            ];
            icon.set_from_icon_name("edit-copy").unwrap();
            tray.take_notes();
            let _ = icon.set_from_file(std::path::Path::new(ICON_FILE));
            rows.push((
                "set_from_file",
                format!("{} {}", storage(icon), tray.take_notes()),
            ));
            icon.set_from_icon_name("edit-copy").unwrap();
            tray.take_notes();
            let file = StatusIconValue::Text(Some(ICON_FILE.to_owned()));
            let _ = icon.set_property("file", file.clone());
            rows.push((
                "file property",
                format!("{} {}", storage(icon), tray.take_notes()),
            ));
            let _ = icon.set_property("file", file);
            rows.push((
                "file property same",
                format!("{} {}", storage(icon), tray.take_notes()),
            ));
            tray.settle();
            // A hidden icon stays embedded in HexTk (gtk2-r02's ignored hidden_status_icon_
            // unembeds_and_redocks_when_shown_like_gtk), so that row is compared docked only.
            if state != "hidden" {
                rows.push(("after file embedded", icon.is_embedded().to_string()));
            }
            for (step, got) in rows {
                sweep.check(
                    step,
                    state,
                    got.as_str(),
                    table.want(&format!("{state}|{step}")),
                );
            }
            drop(tray);
        }
        sweep.finish();
    });
}

/// Dropping the icon releases its class (GTK's class handlers die with the finalized icon);
/// the class log is shared, so its count falls back to the test's own reference.
#[test]
fn a_dropped_status_icon_releases_its_class_in_every_tray_state() {
    on_scenario_stack(|| {
        for state in STATES {
            let (tray, log) = open_state(state);
            assert!(
                Rc::strong_count(&log) > 2,
                "the class and handler hold the log [{state}]"
            );
            drop(tray);
            assert_eq!(
                Rc::strong_count(&log),
                1,
                "dropping the icon releases its class [{state}]"
            );
        }
    });
}

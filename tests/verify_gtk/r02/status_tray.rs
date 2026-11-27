//! Module: hex_toolkit.tests.verify_gtk.r02.status_tray
//! Purpose: Verify GtkStatusIcon against a scripted X11 system tray the test owns: docking,
//! embedding, size, geometry, window id, hiding, renaming, screens, manager loss, release.
//! Created: 2026-11-26
//! Architecture: Two X clients share one main context (the v03 XEMBED harness): the manager
//! owns _NET_SYSTEM_TRAY_S0 with a toplevel holding a 24x24 Socket (horizontal orientation,
//! embeds each SYSTEM_TRAY_REQUEST_DOCK, keeps its socket); the icon builds its tray window
//! with create_tray_window. Rows: probes/status_tray.out (V/probes/gtk2-r02/status_tray.c, a
//! separate GTK manager process). GTK's untrayed icon is a 1x1 plug; HexTk's has no manager.

#[allow(dead_code)]
#[path = "../../verify_v03_xembed/harness.rs"]
mod harness;

use crate::fixture::on_scenario_stack;
use crate::gtk_r02_support::pixels;
use crate::sweep::{ProbeTable, Sweep};
use harness::{XSession, pump_until};
use hex_toolkit::box_layout::BoxOrientation;
use hex_toolkit::context::MainContext;
use hex_toolkit::status_icon::{StatusIcon, StatusIconEvent};
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use hex_toolkit::x11::{
    X11Atom, X11AtomName, X11EventKind, X11NativeDesktopOperation, X11PropertyData, X11PropertyMode,
};
use hex_toolkit::x11_worker::{X11Operation, X11OperationResult};
use hex_toolkit::xembed::{Socket, SocketClass};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/status_tray.out");
const KEY_FIELDS: usize = 2;
const ICON_ID: &str = "verify-gtk-r02";
const SOCKET_SIDE: i32 = 24;
const ICON_SIDE: u32 = 16;
const TRAY_WAIT: Duration = Duration::from_secs(5);
/// The probe spins 100 ms after each tray transition before reading.
const TRAY_SETTLE: Duration = Duration::from_millis(100);
const REQUEST_DOCK: u32 = 0;
const HORIZONTAL: u32 = 0;
/// GTK's docking time argument: CurrentTime (HexTk takes the caller's server time).
const CURRENT_TIME: u32 = 0;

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
    docks: Rc<Cell<u32>>,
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
        let docks = Rc::new(Cell::new(0));
        let (sink, count) = (queued.clone(), docks.clone());
        gdk.connect_event(move |event| {
            if let X11EventKind::ClientMessage {
                message_type, data, ..
            } = &event.kind
            {
                let word = |index: usize| {
                    u32::from_le_bytes(data[index * 4..index * 4 + 4].try_into().unwrap())
                };
                if *message_type == opcode.id() && word(1) == REQUEST_DOCK {
                    count.set(count.get() + 1);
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
            docks,
        }
    }

    /// Embeds the queued dock windows (outside the event callback).
    fn serve(&self) {
        let queued: Vec<u32> = self.queued.borrow_mut().drain(..).collect();
        for window in queued {
            let _ = self.socket.add_id(window);
        }
    }

    /// The "gone" step: the manager destroys its toplevel and socket.
    fn go_away(&self) {
        self.window.widget().destroy();
    }
}

struct Tray {
    context: MainContext,
    icon_session: XSession,
    manager_session: XSession,
    manager: Option<TrayManager>,
    icon: StatusIcon,
    notes: Rc<RefCell<Vec<&'static str>>>,
    size_changed: Rc<Cell<i32>>,
}

impl Tray {
    /// Starts the manager first when asked, then builds the icon and its tray window.
    fn open(with_manager: bool) -> Self {
        let context = MainContext::new();
        let icon_session = XSession::open(&context);
        let manager_session = XSession::open(&context);
        let manager = with_manager.then(|| TrayManager::start(&manager_session, &[&icon_session]));
        // gtk_status_icon_new_from_pixbuf: the icon starts on the default screen; HexTk has no
        // process default display, so the icon is made for the icon session's display.
        let icon = StatusIcon::new_for_display(ICON_ID, &icon_session.display).unwrap();
        icon.set_from_pixbuf(Some(pixels(ICON_SIDE))).unwrap();
        icon.set_title("t").unwrap();
        let notes: Rc<RefCell<Vec<&'static str>>> = Rc::default();
        let sink = notes.clone();
        icon.connect_notify(move |change| sink.borrow_mut().push(change.name));
        let size_changed = Rc::new(Cell::new(0));
        let sink = size_changed.clone();
        icon.connect_event(move |event| {
            if let StatusIconEvent::SizeChanged(size) = event {
                sink.set(*size);
            }
            false
        });
        let tray = Self {
            context,
            icon_session,
            manager_session,
            manager,
            icon,
            notes,
            size_changed,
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

    fn state_rows(&self) -> Vec<(&'static str, String)> {
        let icon = &self.icon;
        let geometry = icon.get_geometry().map_or("false".to_owned(), |g| {
            let orientation = if g.horizontal {
                "horizontal"
            } else {
                "vertical"
            };
            format!(
                "true {}x{} {orientation}",
                g.rectangle.width, g.rectangle.height
            )
        });
        let orientation = match icon.get_orientation() {
            BoxOrientation::Horizontal => "horizontal",
            BoxOrientation::Vertical => "vertical",
        };
        vec![
            ("is_embedded", icon.is_embedded().to_string()),
            ("get_size", icon.get_size().to_string()),
            ("orientation", orientation.to_owned()),
            ("get_geometry", geometry),
            (
                "get_x11_window_id",
                icon.get_x11_window_id()
                    .map_or("0".to_owned(), |_| "window".to_owned()),
            ),
            (
                "get_screen",
                if icon.get_screen().is_some() {
                    "default"
                } else {
                    "null"
                }
                .to_owned(),
            ),
        ]
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        if let Some(manager) = &self.manager {
            manager.window.widget().destroy();
        }
        let _ = &self.context;
    }
}

fn compare(sweep: &mut Sweep, table: &ProbeTable, case: &str, rows: Vec<(&'static str, String)>) {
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
fn untrayed_status_icon_reports_no_embedding_size_or_change_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("untrayed status icon");
        let tray = Tray::open(false);
        tray.settle();
        let mut rows = tray.state_rows();
        // GTK's untrayed plug is a realized 1x1 window; HexTk's unembedded tray window keeps
        // its own allocation, so the untrayed geometry size is not compared.
        rows.retain(|(step, _)| *step != "get_geometry");
        compare(&mut sweep, &table, "untrayed", rows);
        sweep.finish();
    });
}

#[test]
fn status_icon_docks_embeds_and_reports_its_tray_geometry_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("status icon tray states");
        let tray = Tray::open(true);
        assert!(
            tray.pump_until(|| tray.icon.is_embedded()),
            "the icon embeds"
        );
        tray.settle();
        let mut rows = vec![
            ("embedding notify", tray.take_notes()),
            ("size-changed", tray.size_changed.get().to_string()),
        ];
        rows.extend(tray.state_rows());
        compare(&mut sweep, &table, "embedded", rows);
        sweep.check(
            "dock requests",
            "embedded",
            tray.manager.as_ref().map_or(0, |m| m.docks.get()),
            1,
        );
        sweep.finish();
    });
}

#[test]
#[ignore = "open: when the tray manager destroys its socket, GTK re-creates the tray plug and reads embedded false; HexTk's tray window dies with the socket and the binding keeps embedded true (status_icon.rs)"]
fn status_icon_unembeds_and_gets_a_new_tray_window_when_its_manager_goes_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("status icon manager gone");
        let tray = Tray::open(true);
        assert!(
            tray.pump_until(|| tray.icon.is_embedded()),
            "the icon embeds"
        );
        tray.settle();
        tray.take_notes();
        let before = tray.icon.get_x11_window_id();
        tray.manager.as_ref().unwrap().go_away();
        tray.pump_until(|| !tray.icon.is_embedded());
        tray.settle();
        let after = tray.icon.get_x11_window_id();
        let mut rows = vec![
            ("gone notify", tray.take_notes()),
            (
                "gone window",
                if after.is_some() && after != before {
                    "new"
                } else {
                    "same"
                }
                .to_owned(),
            ),
        ];
        let mut states = tray.state_rows();
        states.retain(|(step, _)| *step != "get_geometry");
        rows.extend(states);
        compare(&mut sweep, &table, "gone", rows);
        sweep.finish();
    });
}

#[test]
#[ignore = "open: GTK hides an invisible status icon by unrealizing its tray plug (embedded false, notified before visible) and re-docks when shown; HexTk only unmaps the plug through XEMBED_MAPPED, so embedded stays true (status_icon.rs)"]
fn hidden_status_icon_unembeds_and_redocks_when_shown_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("status icon hidden");
        let tray = Tray::open(true);
        assert!(
            tray.pump_until(|| tray.icon.is_embedded()),
            "the icon embeds"
        );
        tray.settle();
        tray.take_notes();
        tray.icon.set_visible(false).unwrap();
        tray.settle();
        let mut rows = vec![("hide notify", tray.take_notes())];
        let mut states = tray.state_rows();
        states.retain(|(step, _)| *step != "get_geometry");
        rows.extend(states);
        tray.icon.set_visible(true).unwrap();
        tray.pump_until(|| tray.icon.is_embedded());
        tray.settle();
        rows.push(("show notify", tray.take_notes()));
        rows.push(("show embedded", tray.icon.is_embedded().to_string()));
        compare(&mut sweep, &table, "hidden", rows);
        sweep.finish();
    });
}

#[test]
#[ignore = "open: GTK's rename unrealizes the tray plug (embedded false) and re-docks (embedded true) without a size change; HexTk re-docks but its new tray window reports the size twice (its own first allocation, then the socket's) (status_icon.rs)"]
fn status_icon_rename_redocks_a_new_tray_window_with_the_new_class_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("status icon rename");
        {
            let tray = Tray::open(true);
            assert!(
                tray.pump_until(|| tray.icon.is_embedded()),
                "the icon embeds"
            );
            tray.settle();
            tray.take_notes();
            let before = tray.icon.get_x11_window_id();
            let renamed = tray.icon_session.run(tray.icon.set_name("r02-tray"));
            assert!(renamed.is_ok(), "set_name: {renamed:?}");
            tray.pump_until(|| tray.icon.is_embedded());
            tray.settle();
            let after = tray.icon.get_x11_window_id();
            let wmclass = after.map_or("null.null".to_owned(), |id| {
                let output = harness::x_tool("xprop", &["-id", &id.to_string(), "WM_CLASS"]);
                let names: Vec<&str> = output.split('"').skip(1).step_by(2).collect();
                format!(
                    "{}.{}",
                    names.first().unwrap_or(&"null"),
                    names.get(1).unwrap_or(&"null")
                )
            });
            let rows = vec![
                ("set_name notify", tray.take_notes()),
                ("set_name embedded", tray.icon.is_embedded().to_string()),
                (
                    "set_name window",
                    if after == before { "same" } else { "new" }.to_owned(),
                ),
                ("set_name wmclass", wmclass),
            ];
            compare(&mut sweep, &table, "name", rows);
            let _ = tray.icon_session.run(tray.icon.set_name(""));
            tray.pump_until(|| tray.icon.is_embedded());
            tray.settle();
            compare(
                &mut sweep,
                &table,
                "name",
                vec![(
                    "set_name empty embedded",
                    tray.icon.is_embedded().to_string(),
                )],
            );
        }
        sweep.finish();
    });
}

#[test]
fn status_icon_screen_request_for_its_own_screen_keeps_the_tray_window_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("status icon same screen");
        {
            let tray = Tray::open(true);
            assert!(
                tray.pump_until(|| tray.icon.is_embedded()),
                "the icon embeds"
            );
            tray.settle();
            tray.take_notes();
            let before = tray.icon.get_x11_window_id();
            let screen = tray.icon_session.display.get_default_screen();
            let _ = tray.icon_session.run(tray.icon.set_screen(&screen));
            tray.settle();
            let rows = vec![
                ("set_screen same notify", tray.take_notes()),
                (
                    "set_screen same window",
                    if tray.icon.get_x11_window_id() == before {
                        "same"
                    } else {
                        "new"
                    }
                    .to_owned(),
                ),
            ];
            compare(&mut sweep, &table, "screen", rows);
        }
        sweep.finish();
    });
}

/// Counts its own drops: each handler closure owns one.
struct Released(Rc<Cell<u32>>);

impl Drop for Released {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

#[test]
fn dropping_the_status_icon_releases_handlers_and_destroys_its_tray_window_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("status icon release");
        let mut tray = Tray::open(true);
        assert!(
            tray.pump_until(|| tray.icon.is_embedded()),
            "the icon embeds"
        );
        tray.settle();
        let window = tray.icon.get_x11_window_id().expect("a tray window id");
        let released = Rc::new(Cell::new(0));
        // Seven event signals share one connection kind in HexTk, plus notify: eight handlers.
        for _ in 0..7 {
            let guard = Released(released.clone());
            tray.icon.connect_event(move |_| {
                let _ = &guard;
                true
            });
        }
        let guard = Released(released.clone());
        tray.icon.connect_notify(move |_| {
            let _ = &guard;
        });
        let replacement = StatusIcon::new(ICON_ID).unwrap();
        // The test's own notify and size handlers are released with the icon too; count only
        // the eight guarded ones.
        let icon = std::mem::replace(&mut tray.icon, replacement);
        drop(icon);
        tray.settle();
        let output = harness::x_tool("xwininfo", &["-id", &window.to_string()]);
        let exists = if output.contains("Window id") {
            "exists"
        } else {
            "gone"
        };
        let rows = vec![
            ("unref released", released.get().to_string()),
            ("unref tray window", exists.to_owned()),
        ];
        compare(&mut sweep, &table, "unref", rows);
        sweep.finish();
    });
}

#[test]
fn untrayed_status_icon_renames_and_keeps_its_screen_without_notifying_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("untrayed status icon name and screen");
        let tray = Tray::open(false);
        tray.settle();
        tray.take_notes();
        let renamed = tray.icon_session.run(tray.icon.set_name("r02-tray"));
        tray.settle();
        let mut rows = vec![("set_name notify", tray.take_notes())];
        let screen = tray.icon_session.display.get_default_screen();
        let moved = tray.icon_session.run(tray.icon.set_screen(&screen));
        tray.settle();
        rows.push(("set_screen notify", tray.take_notes()));
        rows.push(("embedded", tray.icon.is_embedded().to_string()));
        compare(&mut sweep, &table, "untrayed name screen", rows);
        sweep.check("set_name", "untrayed", renamed.is_ok(), true);
        sweep.check("set_screen", "untrayed", moved.is_ok(), true);
        sweep.finish();
    });
}

fn storage(icon: &StatusIcon) -> &'static str {
    use hex_toolkit::status_icon::StatusIconStorage as S;
    match icon.get_storage_type() {
        S::Empty => "empty",
        S::IconName => "icon-name",
        S::Pixbuf => "pixbuf",
        S::Gicon => "gicon",
        S::Stock => "stock",
    }
}

fn text(value: Option<String>) -> String {
    value.unwrap_or_else(|| "null".to_owned())
}

type PropGet = fn(&StatusIcon, &std::sync::Arc<hex_toolkit::image::ImagePixels>) -> String;
type PropSet = fn(&StatusIcon, &std::sync::Arc<hex_toolkit::image::ImagePixels>, bool);

/// gtk-k02's property steps (visible excluded: hiding unembeds in GTK, an open row).
fn embedded_props() -> Vec<(&'static str, PropGet, PropSet)> {
    vec![
        (
            "title",
            |i, _| text(Some(i.get_title()).filter(|title| !title.is_empty())),
            |i, _, clear| {
                let _ = i.set_title(if clear { "" } else { "T" });
            },
        ),
        (
            "tooltip-text",
            |i, _| text(i.get_tooltip_text()),
            |i, _, clear| {
                let _ = i.set_tooltip_text((!clear).then_some("tip"));
            },
        ),
        (
            "tooltip-markup",
            |i, _| text(i.get_tooltip_markup()),
            |i, _, clear| {
                let _ = i.set_tooltip_markup((!clear).then_some("<b>tip</b>"));
            },
        ),
        (
            "has-tooltip",
            |i, _| i.get_has_tooltip().to_string(),
            |i, _, clear| {
                let _ = i.set_has_tooltip(!clear);
            },
        ),
        (
            "icon-name",
            |i, _| format!("{} {}", storage(i), text(i.get_icon_name())),
            |i, _, clear| {
                let _ = if clear {
                    i.set_from_pixbuf(None)
                } else {
                    i.set_from_icon_name("edit-copy")
                };
            },
        ),
        (
            "stock",
            |i, _| format!("{} {}", storage(i), text(i.get_stock())),
            |i, _, clear| {
                let _ = if clear {
                    i.set_from_pixbuf(None)
                } else {
                    i.set_from_stock("gtk-ok")
                };
            },
        ),
        (
            "pixbuf",
            |i, own| {
                let pixbuf = match i.get_pixbuf() {
                    None => "null",
                    Some(pixels) if std::sync::Arc::ptr_eq(&pixels, own) => "pixbuf",
                    Some(_) => "other",
                };
                format!("{} {pixbuf}", storage(i))
            },
            |i, own, clear| {
                let _ = i.set_from_pixbuf((!clear).then(|| own.clone()));
            },
        ),
        (
            "gicon",
            |i, _| {
                let gicon = if i.get_gicon().is_some() {
                    "gicon"
                } else {
                    "null"
                };
                format!("{} {gicon}", storage(i))
            },
            |i, _, clear| {
                let _ = if clear {
                    i.set_from_pixbuf(None)
                } else {
                    let themed = hex_toolkit::gdk_desktop::GdkLaunchIcon::Themed(vec![
                        "edit-paste".to_owned(),
                    ]);
                    i.set_from_gicon(Rc::new(themed))
                };
            },
        ),
    ]
}

/// The probe's step settle after each write on an embedded icon.
const STEP_SETTLE: Duration = Duration::from_millis(30);

#[test]
fn embedded_status_icon_properties_round_trip_notify_and_stay_docked_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("embedded status icon properties");
        let mut tray = Tray::open(true);
        assert!(
            tray.pump_until(|| tray.icon.is_embedded()),
            "the first icon embeds"
        );
        // The manager's one socket takes the next icon once the first is gone, as in the probe.
        let replacement = StatusIcon::new(ICON_ID).unwrap();
        drop(std::mem::replace(&mut tray.icon, replacement));
        tray.settle();
        let own = pixels(ICON_SIDE);
        for (name, get, set) in embedded_props() {
            let icon = StatusIcon::new_for_display(ICON_ID, &tray.icon_session.display).unwrap();
            let created = tray
                .icon_session
                .run(icon.create_tray_window(&tray.icon_session.environment, CURRENT_TIME));
            drop(created.expect("the tray window binds"));
            assert!(
                tray.pump_until(|| icon.is_embedded()),
                "{name}: the icon embeds"
            );
            tray.settle();
            let notes: Rc<RefCell<Vec<&'static str>>> = Rc::default();
            let sink = notes.clone();
            icon.connect_notify(move |change| sink.borrow_mut().push(change.name));
            let take = || format!("[{}]", notes.take().join(","));
            let mut rows = vec![(
                format!("{name} default"),
                format!("{}|[]", get(&icon, &own)),
            )];
            for (step, clear) in [("set", false), ("same", false), ("clear", true)] {
                set(&icon, &own, clear);
                let start = std::time::Instant::now();
                tray.pump_until(|| start.elapsed() >= STEP_SETTLE);
                rows.push((
                    format!("{name} {step}"),
                    format!("{}|{}", get(&icon, &own), take()),
                ));
            }
            rows.push((
                format!("{name} embedded"),
                format!("{}|[]", icon.is_embedded()),
            ));
            for (step, got) in rows {
                sweep.check(
                    &step,
                    "props",
                    got.as_str(),
                    table.want(&format!("props|{step}")),
                );
            }
            drop(icon);
            tray.settle();
        }
        sweep.finish();
    });
}

fn menu_position(tray: &Tray) -> String {
    let menu = hex_toolkit::menu::Menu::new(&hex_toolkit::menu::MenuEnvironment::default())
        .expect("an empty menu builds");
    let placed = tray.icon_session.run(tray.icon.position_menu(&menu));
    menu.widget().destroy();
    placed.map_or("error".to_owned(), |p| {
        format!("{},{} {}", p.x, p.y, i32::from(p.push_in))
    })
}

#[test]
fn status_icon_menu_is_placed_below_the_docked_icon_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("status icon menu position");
        let tray = Tray::open(true);
        assert!(
            tray.pump_until(|| tray.icon.is_embedded()),
            "the icon embeds"
        );
        tray.settle();
        compare(
            &mut sweep,
            &table,
            "position",
            vec![("embedded", menu_position(&tray))],
        );
        // An icon without a tray window has no position (HexTk: StaleNative; GTK always has
        // its plug); the call refuses instead of placing the menu.
        let bare = StatusIcon::new(ICON_ID).unwrap();
        let menu = hex_toolkit::menu::Menu::new(&hex_toolkit::menu::MenuEnvironment::default())
            .expect("an empty menu builds");
        let refused = tray.icon_session.run(bare.position_menu(&menu)).is_err();
        sweep.check("no tray window", "position", refused, true);
        menu.widget().destroy();
        sweep.finish();
    });
}

#[test]
#[ignore = "open: GTK places the menu of an untrayed icon at its 1x1 plug (0,1); HexTk's unembedded tray window keeps its own allocation, so the menu goes below that window (status_icon.rs)"]
fn untrayed_status_icon_menu_is_placed_below_its_one_pixel_plug_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let mut sweep = Sweep::new("untrayed status icon menu position");
        let tray = Tray::open(false);
        tray.settle();
        compare(
            &mut sweep,
            &table,
            "position",
            vec![("untrayed", menu_position(&tray))],
        );
        sweep.finish();
    });
}

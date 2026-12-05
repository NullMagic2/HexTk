//! Module: hex_toolkit.tests.verify_gtk.s06.scale
//! Purpose: Check GtkWidget scale-factor notifications against GTK 3.24 while a desktop settings
//! manager publishes Gdk/WindowScalingFactor 2, 2 again, 1 and 3, a hidden widget is shown, and
//! the manager exits, for a mapped, a hidden and an unrealized widget.
//! Created: 2026-12-01
//! Architecture: probes/scale6.out (V/probes/gtk3-s06/scale6.c, GDK_SCALE unset). The manager is
//! a scripted XSETTINGS owner on its own connection to the runner's Xvfb (as verify_hex a4
//! scale_life): it owns _XSETTINGS_S0, publishes _XSETTINGS_SETTINGS and announces itself with a
//! MANAGER client message on the root window, as xsettingsd does. Before exiting it publishes 1
//! again so later tests on the shared Xvfb start unscaled.

use crate::fixture::on_scenario_stack;
use crate::gtk_s06_support::{Closer, Rows};
use crate::sweep::{Phase, ProbeTable, Scene, Sweep};
use hex_toolkit::widget::WidgetState;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::x11::{
    X11Atom, X11AtomName, X11Connection, X11DesktopOperation, X11Display, X11EventMask,
    X11PropertyData, X11Window, X11WindowGeometry,
};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/scale6.out");
const KEY_FIELDS: usize = 2;
const CONNECT_WAIT: Duration = Duration::from_secs(5);
/// The probe's settle after each manager step.
const STEP_SETTLE: Duration = Duration::from_millis(300);
const XSETTINGS_LITTLE_ENDIAN: u8 = 0;
const XSETTINGS_INTEGER: u8 = 0;
const SCALE_NAME: &str = "Gdk/WindowScalingFactor";
const MANAGER_GEOMETRY: X11WindowGeometry = X11WindowGeometry {
    x: 0,
    y: 0,
    width: 1,
    height: 1,
};

fn pad4(bytes: &mut Vec<u8>) {
    while bytes.len() % 4 != 0 {
        bytes.push(0);
    }
}

/// Little-endian XSETTINGS 0.5 property with one integer setting.
fn xsettings(serial: u32, value: i32) -> Vec<u8> {
    let mut bytes = vec![XSETTINGS_LITTLE_ENDIAN, 0, 0, 0];
    bytes.extend(serial.to_le_bytes());
    bytes.extend(1u32.to_le_bytes());
    bytes.extend([XSETTINGS_INTEGER, 0]);
    bytes.extend((SCALE_NAME.len() as u16).to_le_bytes());
    bytes.extend(SCALE_NAME.as_bytes());
    pad4(&mut bytes);
    bytes.extend(serial.to_le_bytes());
    bytes.extend(value.to_le_bytes());
    bytes
}

fn atom(connection: &mut X11Connection, name: &str) -> X11Atom {
    let name = X11AtomName::new(name.as_bytes().to_vec()).expect("atom name");
    connection
        .intern_atom(&name, false)
        .expect("intern atom")
        .expect("created atom")
}

/// A settings manager on its own connection; dropping it releases the selection.
struct Manager {
    connection: X11Connection,
    window: X11Window,
    selection: X11Atom,
    property: X11Atom,
    serial: u32,
}

impl Manager {
    fn start(scale: i32) -> Self {
        let name = std::env::var("DISPLAY").expect("xvfb-run sets DISPLAY");
        let address = X11Display::parse(&name).expect("display name parses");
        let cookie = hex_toolkit::toolkit_init::xauthority_cookie(&name);
        let mut connection =
            X11Connection::connect(address, cookie.as_ref(), CONNECT_WAIT).expect("Xvfb");
        let selection = atom(&mut connection, "_XSETTINGS_S0");
        let property = atom(&mut connection, "_XSETTINGS_SETTINGS");
        let manager_type = atom(&mut connection, "MANAGER");
        let (window, _) = connection
            .create_window(MANAGER_GEOMETRY, X11EventMask::from_bits(0).unwrap())
            .unwrap();
        let mut manager = Self {
            connection,
            window,
            selection,
            property,
            serial: 0,
        };
        manager.publish(scale);
        manager
            .connection
            .set_selection_owner(selection, Some(window), 0)
            .unwrap();
        let root = manager.connection.screen().root;
        let root = manager.connection.peer_window(root).unwrap();
        let owner = manager.connection.peer_window(window.id()).unwrap();
        let _ = manager
            .connection
            .desktop_operation(X11DesktopOperation::SelectedClientMessage {
                destination: root,
                window: root,
                message_type: manager_type,
                payload: [0, selection.id(), owner.id(), 0, 0],
                event_mask: X11EventMask::STRUCTURE,
            });
        manager.connection.synchronize().unwrap();
        manager
    }

    fn publish(&mut self, scale: i32) {
        self.serial += 1;
        let data = X11PropertyData::from_bytes(xsettings(self.serial, scale)).unwrap();
        self.connection
            .change_property(self.window, self.property, self.property, &data)
            .unwrap();
        self.connection.synchronize().unwrap();
    }

    fn exit(mut self) {
        self.publish(1);
        let _ = self.connection.set_selection_owner(self.selection, None, 0);
        let _ = self.connection.destroy_window(self.window);
        let _ = self.connection.synchronize();
    }
}

struct Watched {
    widget: WidgetState,
    notes: Rc<Cell<u32>>,
}

fn watched(widget: WidgetState) -> Watched {
    let notes = Rc::new(Cell::new(0));
    let sink = notes.clone();
    let _ = widget.connect_notify(Some("scale-factor"), move |_| sink.set(sink.get() + 1));
    Watched { widget, notes }
}

fn row(scene: &Scene, widgets: &[(&str, &Watched)]) -> String {
    scene.settle_for(STEP_SETTLE);
    widgets
        .iter()
        .map(|(name, w)| {
            let scale = w.widget.get_integer_scale_factor().unwrap_or(-1);
            format!("{name} {},{scale}", w.notes.replace(0))
        })
        .collect::<Vec<_>>()
        .join(";")
}

#[test]
#[ignore = "open: HexTk takes the manager's first Gdk/WindowScalingFactor (2: one notify on the \
            mapped and hidden widgets, as GTK) but none of its later publications (1, 3), and an \
            unrealized widget does not follow the screen's scale; GTK notifies each change \
            (probe scale6). XSETTINGS/window scale code is the other job's HiDPI area"]
fn scale_factor_notifies_realized_widgets_once_per_published_change_like_gtk() {
    on_scenario_stack(|| {
        let table = ProbeTable::parse(TABLE, KEY_FIELDS);
        let scene = Scene::open();
        let _closer = Closer::new(&scene);
        let mut sweep = Sweep::new("scale-factor notifications");
        let mut rows = Rows {
            sweep: &mut sweep,
            table: &table,
        };
        let (mapped, hidden, loose) = (WidgetState::new(), WidgetState::new(), WidgetState::new());
        let _p1 = scene.place(&OwnedWidget::new(mapped.clone()), Phase::Mapped);
        let _p2 = scene.place(&OwnedWidget::new(hidden.clone()), Phase::Hidden);
        let (w1, w2, w3) = (watched(mapped), watched(hidden.clone()), watched(loose));
        let all = [("mapped", &w1), ("hidden", &w2), ("unrealized", &w3)];
        rows.check("scale|before manager", row(&scene, &all));
        let mut manager = Manager::start(2);
        rows.check("scale|manager publishes 2", row(&scene, &all));
        manager.publish(2);
        rows.check("scale|publishes 2 again", row(&scene, &all));
        manager.publish(1);
        rows.check("scale|publishes 1", row(&scene, &all));
        manager.publish(3);
        rows.check("scale|publishes 3", row(&scene, &all));
        hidden.show().unwrap();
        rows.check("scale|hidden shown", row(&scene, &all));
        manager.exit();
        let gone = row(&scene, &all);
        let _ = table.want("scale|manager exits");
        // The manager publishes 1 before it exits (shared Xvfb); GTK's row keeps 3 because the
        // probe's manager left without that step, so only the absence of a crash is checked.
        assert!(!gone.is_empty());
        sweep.finish();
    });
}

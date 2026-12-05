//! Module: hex_toolkit.tests.verify_hex.a4.scale_life
//! Purpose: Prove the output scale policy across a desktop settings manager's lifetime: the
//! XSETTINGS integer window scale applies only while a stable manager publishes it, toolkit
//! overrides keep precedence while set, and the toolkit default returns when the manager exits.
//! Created: 2026-11-29
//! Architecture: A scripted manager on its own Xvfb connection owns _XSETTINGS_S0 and publishes
//! _XSETTINGS_SETTINGS on its window, as xsettingsd does; guards drop the manager and clear the
//! toolkit scale override so later scenarios see a clean screen.

use crate::hex_h03b_support::{atom, connect};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::x11::outputs::{X11OutputOptions, X11OutputScaleSource, X11OutputSnapshot};
use hex_toolkit::x11::{
    X11Atom, X11Connection, X11EventMask, X11PropertyData, X11Window, X11WindowGeometry,
};
use hex_toolkit::x11_worker::{X11Operation, X11OperationResult, X11Worker};

const XSETTINGS_LITTLE_ENDIAN: u8 = 0;
const XSETTINGS_INTEGER: u8 = 0;
const SCALE_NAME: &str = "Gdk/WindowScalingFactor";
const MANAGER_GEOMETRY: X11WindowGeometry = X11WindowGeometry {
    x: 0,
    y: 0,
    width: 1,
    height: 1,
};

fn scale(numerator: u32, denominator: u32) -> ScaleFactor {
    ScaleFactor::new(numerator, denominator).unwrap()
}

fn pad4(bytes: &mut Vec<u8>) {
    while bytes.len() % 4 != 0 {
        bytes.push(0);
    }
}

/// Little-endian XSETTINGS 0.5 property with integer settings only.
fn xsettings(serial: u32, settings: &[(&str, i32)]) -> Vec<u8> {
    let mut bytes = vec![XSETTINGS_LITTLE_ENDIAN, 0, 0, 0];
    bytes.extend(serial.to_le_bytes());
    bytes.extend((settings.len() as u32).to_le_bytes());
    for (name, value) in settings {
        bytes.extend([XSETTINGS_INTEGER, 0]);
        bytes.extend((name.len() as u16).to_le_bytes());
        bytes.extend(name.as_bytes());
        pad4(&mut bytes);
        bytes.extend(serial.to_le_bytes());
        bytes.extend(value.to_le_bytes());
    }
    bytes
}

/// A desktop settings manager on its own connection; dropping it exits the manager.
struct Manager {
    connection: X11Connection,
    window: X11Window,
    selection: X11Atom,
    property: X11Atom,
}

impl Manager {
    fn start(serial: u32, settings: &[(&str, i32)]) -> Self {
        let mut connection = connect();
        let selection = atom(&mut connection, "_XSETTINGS_S0");
        let property = atom(&mut connection, "_XSETTINGS_SETTINGS");
        let (window, _) = connection
            .create_window(MANAGER_GEOMETRY, X11EventMask::from_bits(0).unwrap())
            .unwrap();
        let mut manager = Self {
            connection,
            window,
            selection,
            property,
        };
        manager.publish(serial, settings);
        manager
            .connection
            .set_selection_owner(selection, Some(window), 0)
            .unwrap();
        manager.connection.synchronize().unwrap();
        manager
    }

    fn publish(&mut self, serial: u32, settings: &[(&str, i32)]) {
        let data = X11PropertyData::from_bytes(xsettings(serial, settings)).unwrap();
        self.connection
            .change_property(self.window, self.property, self.property, &data)
            .unwrap();
        self.connection.synchronize().unwrap();
    }
}

impl Drop for Manager {
    fn drop(&mut self) {
        let _ = self.connection.set_selection_owner(self.selection, None, 0);
        let _ = self.connection.destroy_window(self.window);
        let _ = self.connection.synchronize();
    }
}

/// Clears the toolkit scale override of every output on drop.
struct ScaleGuard;

impl Drop for ScaleGuard {
    fn drop(&mut self) {
        let mut cleaner = connect();
        if let Ok(snapshot) = cleaner.discover_outputs(&X11OutputOptions::default()) {
            for output in snapshot.outputs {
                let _ = cleaner.clear_output_scale(output.id);
            }
        }
    }
}

fn discover() -> X11OutputSnapshot {
    connect()
        .discover_outputs(&X11OutputOptions::default())
        .unwrap()
}

fn policy(snapshot: &X11OutputSnapshot) -> (ScaleFactor, X11OutputScaleSource) {
    (snapshot.outputs[0].scale, snapshot.outputs[0].scale_source)
}

#[test]
fn the_desktop_window_scale_follows_its_manager_beneath_toolkit_overrides() {
    let _scale_guard = ScaleGuard;
    let before = discover();
    assert_eq!(
        policy(&before),
        (ScaleFactor::default(), X11OutputScaleSource::DefaultPolicy)
    );
    let desktop = before.desktop.as_ref().unwrap();
    assert!(desktop.manager.is_none() && desktop.stable_owner);
    assert_eq!(desktop.effective_scale(), None);

    let mut manager = Manager::start(1, &[(SCALE_NAME, 2)]);
    let managed = discover();
    assert_eq!(
        policy(&managed),
        (scale(2, 1), X11OutputScaleSource::XSettings)
    );
    let desktop = managed.desktop.as_ref().unwrap();
    assert_eq!(
        desktop.manager.map(|manager| manager.id()),
        Some(manager.window.id())
    );
    assert_eq!(desktop.serial, Some(1));
    assert!(desktop.error.is_none());

    let mut connection = connect();
    let id = connection
        .discover_outputs(&X11OutputOptions::default())
        .unwrap()
        .outputs[0]
        .id;
    connection.set_output_scale(id, scale(3, 2)).unwrap();
    assert_eq!(
        policy(&discover()),
        (scale(3, 2), X11OutputScaleSource::NativeProperty),
        "the toolkit ratio wins over the desktop default"
    );
    connection.clear_output_scale(id).unwrap();
    assert_eq!(
        policy(&discover()),
        (scale(2, 1), X11OutputScaleSource::XSettings)
    );

    manager.publish(2, &[(SCALE_NAME, 0)]);
    let invalid = discover();
    assert_eq!(
        policy(&invalid),
        (ScaleFactor::default(), X11OutputScaleSource::DefaultPolicy),
        "a nonpositive factor is no window scale"
    );
    assert_eq!(invalid.desktop.as_ref().unwrap().serial, Some(2));
    manager.publish(3, &[(SCALE_NAME, 3)]);
    let worker = X11Worker::from_connection(connect()).unwrap();
    match crate::hex_a4_support::wait(
        &mut worker
            .submit(X11Operation::ObserveDesktopSettings { screen: 0 })
            .unwrap(),
    ) {
        Ok(X11OperationResult::DesktopSettings(settings)) => {
            assert_eq!(settings.effective_scale(), Some(scale(3, 1)));
            assert_eq!(settings.serial, Some(3));
        }
        other => panic!("unexpected {other:?}"),
    }
    assert_eq!(
        policy(&discover()),
        (scale(3, 1), X11OutputScaleSource::XSettings)
    );

    drop(manager);
    let after = discover();
    assert_eq!(
        policy(&after),
        (ScaleFactor::default(), X11OutputScaleSource::DefaultPolicy),
        "the toolkit default returns once the manager exits"
    );
    assert!(after.desktop.as_ref().unwrap().manager.is_none());
    match crate::hex_a4_support::wait(
        &mut worker
            .submit(X11Operation::ObserveDesktopSettings { screen: 0 })
            .unwrap(),
    ) {
        Ok(X11OperationResult::DesktopSettings(settings)) => {
            assert_eq!(settings.effective_scale(), None);
        }
        other => panic!("unexpected {other:?}"),
    }
}

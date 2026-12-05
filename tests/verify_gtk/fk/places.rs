//! Module: hex_toolkit.tests.verify_gtk.fk.places
//! Purpose: GtkPlacesSidebar "mount" and "unmount": dispatch, reentrancy and lifecycle when a
//! volume row is activated and a mounted row's eject button is used, against GTK 3.24.
//! Created: 2026-12-04
//! Architecture: probes/places.out from V/probes/fake-gtk/places.c (in-process fake GIO volume
//! monitor, one "Fake Disk" that mounts and unmounts touching nothing). Here the catalog plays
//! that monitor: MountVolume/UnmountVolume actions record the fake's work and swap the catalog
//! between the volume and its mounted root (DesktopVolume::mount is never called). GTK's
//! open-location after mounting is the action handler's step in HexTk and is not compared.

use crate::fixture::on_scenario_stack;
use crate::sweep::Scene;
use hex_toolkit::places_sidebar::{
    DesktopVolume, DesktopVolumeMount, Place, PlaceKind, PlaceLocation, PlacesAction,
    PlacesCatalog, PlacesMountNotification, PlacesOpenFlags, PlacesSidebar,
};
use hex_toolkit::signal::HandlerId;
use hex_toolkit::widget_object::OwnedWidget;
use hex_toolkit::window::Window;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

const TABLE: &str = include_str!("probes/places.out");
const DISK: &str = "Fake Disk";
/// Never mounted: the test's action handler only records the request.
const UNUSED_MOUNT_POINT: &str = "/nonexistent/hextk-fake-disk";
const MOUNT_ROOT: &str = "file:///nonexistent/hextk-fake-disk-root";
const SETTLE: Duration = Duration::from_millis(100);
/// Destroy drops HexTk's action handler that mounts; GTK mounts through GIO itself even after a
/// handler destroyed the sidebar. Signal-wise both stop: no after handler, no open-location.
const DELEGATED_AFTER_DESTROY: [(&str, &str); 2] = [
    ("destroy-in-mount", "fake mount"),
    ("destroy-in-unmount", "fake unmount"),
];

fn catalog(mounted: bool) -> PlacesCatalog {
    let place = if mounted {
        Place {
            title: DISK.to_owned(),
            location: Some(PlaceLocation::from_uri(MOUNT_ROOT).unwrap()),
            kind: PlaceKind::Volume,
            icon_name: Some("drive-harddisk-symbolic".to_owned()),
            volume: None,
        }
    } else {
        Place {
            title: DISK.to_owned(),
            location: None,
            kind: PlaceKind::Volume,
            icon_name: Some("drive-harddisk-symbolic".to_owned()),
            volume: Some(DesktopVolume {
                name: DISK.to_owned(),
                icon_name: "drive-harddisk-symbolic".to_owned(),
                mount: DesktopVolumeMount::Fstab(UNUSED_MOUNT_POINT.into()),
            }),
        }
    };
    PlacesCatalog {
        places: vec![place],
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Reenter {
    None,
    SelfDisconnect,
    DestroyInMount,
    DestroyInUnmount,
}

struct Run<'a> {
    scene: &'a Scene,
    log: Rc<RefCell<Vec<String>>>,
    phase: Rc<RefCell<&'static str>>,
    mounted: Rc<Cell<bool>>,
}

impl Run<'_> {
    fn line(&self, text: String) {
        self.log.borrow_mut().push(text);
    }

    fn setup(&self, reenter: Reenter) -> (PlacesSidebar, Window) {
        let sidebar = PlacesSidebar::new(catalog(self.mounted.get())).unwrap();
        let window = self.scene.window();
        window
            .set_child(Some(&OwnedWidget::new(sidebar.clone())))
            .unwrap();
        window.widget().show().unwrap();
        assert!(self.scene.settle_until(|| sidebar.widget().get_mapped()));
        for (unmount, after) in [(false, false), (true, false), (false, true), (true, true)] {
            let (log, phase) = (self.log.clone(), self.phase.clone());
            let own: Rc<Cell<Option<HandlerId>>> = Rc::default();
            let (slot, weak, toplevel) = (own.clone(), sidebar.clone(), window.widget());
            let callback = move |event: &PlacesMountNotification| {
                let what = if unmount { "unmount" } else { "mount" };
                let order = if after { "after" } else { "first" };
                let phase = *phase.borrow();
                // Every notification carries a fresh GtkMountOperation.
                let _ = &event.operation;
                log.borrow_mut()
                    .push(format!("{phase} {what} {order} op=GtkMountOperation"));
                if after {
                    return;
                }
                match reenter {
                    Reenter::SelfDisconnect => {
                        if let Some(id) = slot.take() {
                            weak.disconnect(id);
                        }
                    }
                    Reenter::DestroyInMount if !unmount => {
                        toplevel.destroy();
                        log.borrow_mut().push(format!("{phase} destroyed in mount"));
                    }
                    Reenter::DestroyInUnmount if unmount => {
                        toplevel.destroy();
                        log.borrow_mut()
                            .push(format!("{phase} destroyed in unmount"));
                    }
                    _ => {}
                }
            };
            let id = if unmount {
                sidebar.connect_unmount(after, callback)
            } else {
                sidebar.connect_mount(after, callback)
            };
            own.set(Some(id));
        }
        let (log, mounted, weak) = (self.log.clone(), self.mounted.clone(), sidebar.clone());
        sidebar.connect_action(move |action| match action {
            PlacesAction::MountVolume { volume, flags } => {
                assert_eq!(volume.name, DISK);
                assert_eq!(*flags, PlacesOpenFlags::NORMAL);
                log.borrow_mut().push("fake mount".to_owned());
                mounted.set(true);
                let _ = weak.set_catalog(catalog(true));
            }
            PlacesAction::UnmountVolume { location } => {
                assert_eq!(location.uri(), MOUNT_ROOT);
                log.borrow_mut().push("fake unmount".to_owned());
                mounted.set(false);
                let _ = weak.set_catalog(catalog(false));
            }
            _ => {}
        });
        (sidebar, window)
    }

    fn disk(&self, sidebar: &PlacesSidebar) -> Option<usize> {
        sidebar
            .rows()
            .iter()
            .position(|row| row.place.title == DISK)
    }

    fn activate(&self, sidebar: &PlacesSidebar) {
        let row = self.disk(sidebar);
        self.line(format!(
            "{} activate|row={}",
            self.phase.borrow(),
            u8::from(row.is_some())
        ));
        if let Some(row) = row {
            let _ = sidebar.activate(row, PlacesOpenFlags::NORMAL);
        }
        self.scene.settle_for(SETTLE);
    }

    fn eject(&self, sidebar: &PlacesSidebar) {
        let row = self.disk(sidebar).filter(|_| self.mounted.get());
        self.line(format!(
            "{} eject|button={}",
            self.phase.borrow(),
            u8::from(row.is_some())
        ));
        if let Some(row) = row {
            let _ = sidebar.eject(row);
        }
        self.scene.settle_for(SETTLE);
    }

    fn phase(&self, phase: &'static str) {
        *self.phase.borrow_mut() = phase;
    }
}

fn teardown(window: &Window) {
    if !window.widget().is_destroyed() {
        window.widget().destroy();
    }
}

/// The compared probe lines: activations, ejects, signals, destroys and the fake's work.
fn traced(line: &str) -> bool {
    [
        " activate|",
        " eject|",
        " mount ",
        " unmount ",
        " destroyed in ",
    ]
    .iter()
    .any(|marker| line.contains(marker))
        || line.starts_with("fake ")
}

#[test]
fn places_sidebar_mount_and_unmount_dispatch_reenter_and_end_like_gtk() {
    on_scenario_stack(|| {
        let scene = Scene::open();
        let run = Run {
            scene: &scene,
            log: Rc::default(),
            phase: Rc::new(RefCell::new("")),
            mounted: Rc::new(Cell::new(false)),
        };
        run.phase("live");
        let (sidebar, window) = run.setup(Reenter::None);
        run.activate(&sidebar);
        run.eject(&sidebar);
        run.activate(&sidebar);
        run.eject(&sidebar);
        teardown(&window);

        run.phase("selfdisconnect");
        let (sidebar, window) = run.setup(Reenter::SelfDisconnect);
        run.activate(&sidebar);
        run.eject(&sidebar);
        run.phase("selfdisconnect-again");
        run.activate(&sidebar);
        run.eject(&sidebar);
        teardown(&window);

        run.phase("destroy-in-mount");
        let (sidebar, window) = run.setup(Reenter::DestroyInMount);
        run.activate(&sidebar);
        assert!(sidebar.widget().is_destroyed(), "the handler destroyed it");
        teardown(&window);

        // GTK's fake stayed mounted through the destroy; start this phase mounted too.
        run.mounted.set(true);
        run.phase("destroy-in-unmount");
        let (sidebar, window) = run.setup(Reenter::DestroyInUnmount);
        run.eject(&sidebar);
        teardown(&window);

        // A destroyed sidebar starts no mount (GTK: places-destroyed.out, mounted=0).
        run.mounted.set(false);
        run.phase("destroyed");
        let (sidebar, window) = run.setup(Reenter::None);
        let row = run.disk(&sidebar).expect("the volume row");
        window.widget().destroy();
        assert!(sidebar.activate(row, PlacesOpenFlags::NORMAL).is_err());
        assert!(sidebar.eject(row).is_err());
        scene.settle_for(SETTLE);
        assert!(!run.mounted.get(), "no mount from a destroyed sidebar");

        let got: Vec<String> = run
            .log
            .take()
            .into_iter()
            .filter(|line| !line.starts_with("destroyed "))
            .collect();
        // The fake's "op=" argument is dropped: the action carries no operation.
        let mut want: Vec<String> = Vec::new();
        let mut phase = "";
        for line in TABLE.lines().filter(|line| traced(line)) {
            if let Some(first) = line.split(' ').next().filter(|word| *word != "fake") {
                phase = first;
            }
            let line = match line.split_once(" op=") {
                Some((base, _)) if !base.starts_with("fake ") => {
                    format!("{base} op=GtkMountOperation")
                }
                Some((base, _)) => base.to_owned(),
                None => line.to_owned(),
            };
            if DELEGATED_AFTER_DESTROY.contains(&(phase, line.as_str())) {
                continue;
            }
            want.push(line);
        }
        assert_eq!(got, want, "HexTk {got:#?}\nGTK {want:#?}");
    });
}

//! Module: hex_toolkit.tests.verify_gdk.g02.backend
//! Purpose: Prove the device queries, grabs and warps of devices with a supplied backend:
//! rounding and validation of positions, windows, states and histories, the display grab
//! ledger, and GTK's preconditions (pointer source, same display) before the backend is asked.
//! Created: 2026-11-21
//! Architecture: A scripted GdkDeviceBackend answers with fixed observations and counts its
//! calls; devices live in a private manager of a display identity without a native server.

use hex_toolkit::gdk_desktop::{GDK_CURRENT_TIME, GdkDesktopError, GdkDisplay, GdkScreen};
use hex_toolkit::gdk_device::{
    GdkAxisUse, GdkDevice, GdkDeviceAxis, GdkDeviceBackend, GdkDeviceError, GdkDeviceGrabInfo,
    GdkDeviceGrabRequest, GdkDeviceManager, GdkDevicePosition, GdkDeviceState, GdkDeviceTimeCoord,
    GdkDeviceWindow, GdkDeviceWindowPosition, GdkGrabOwnership, GdkGrabStatus, GdkInputSource,
};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const WINDOW_ID: u64 = 0x40_0001;

/// Fixed backend observations; every call is counted.
struct Scripted {
    position: RefCell<Result<GdkDevicePosition, GdkDeviceError>>,
    window: RefCell<Result<Option<GdkDeviceWindowPosition>, GdkDeviceError>>,
    state: RefCell<Result<GdkDeviceState, GdkDeviceError>>,
    history: RefCell<Result<Vec<GdkDeviceTimeCoord>, GdkDeviceError>>,
    grab: Cell<GdkGrabStatus>,
    warps: RefCell<Vec<(i32, i32)>>,
    calls: Cell<usize>,
}

impl Scripted {
    fn new(screen: &GdkScreen, window: &GdkDeviceWindow) -> Rc<Self> {
        Rc::new(Self {
            position: RefCell::new(Ok(GdkDevicePosition {
                screen: screen.clone(),
                x: 2.4,
                y: 3.6,
            })),
            window: RefCell::new(Ok(Some(GdkDeviceWindowPosition {
                window: window.clone(),
                x: 1.4,
                y: 2.6,
            }))),
            state: RefCell::new(Ok(GdkDeviceState {
                axes: vec![5.0, 6.0],
                modifiers: 4,
            })),
            history: RefCell::new(Ok(Vec::new())),
            grab: Cell::new(GdkGrabStatus::Success),
            warps: RefCell::default(),
            calls: Cell::new(0),
        })
    }

    fn call(&self) {
        self.calls.set(self.calls.get() + 1);
    }
}

impl GdkDeviceBackend for Scripted {
    fn position(&self, _: &GdkDevice) -> Result<GdkDevicePosition, GdkDeviceError> {
        self.call();
        self.position.borrow().clone()
    }

    fn state(&self, _: &GdkDevice, _: &GdkDeviceWindow) -> Result<GdkDeviceState, GdkDeviceError> {
        self.call();
        self.state.borrow().clone()
    }

    fn window_at_position(
        &self,
        _: &GdkDevice,
    ) -> Result<Option<GdkDeviceWindowPosition>, GdkDeviceError> {
        self.call();
        self.window.borrow().clone()
    }

    fn history(
        &self,
        _: &GdkDevice,
        _: &GdkDeviceWindow,
        _: u32,
        _: u32,
    ) -> Result<Vec<GdkDeviceTimeCoord>, GdkDeviceError> {
        self.call();
        self.history.borrow().clone()
    }

    fn grab(
        &self,
        _: &GdkDevice,
        _: &GdkDeviceGrabRequest,
    ) -> Result<GdkGrabStatus, GdkDeviceError> {
        self.call();
        Ok(self.grab.get())
    }

    fn grab_info(&self, _: &GdkDevice) -> Result<Option<GdkDeviceGrabInfo>, GdkDeviceError> {
        Ok(None)
    }

    fn ungrab(&self, _: &GdkDevice, _: u32) -> Result<(), GdkDeviceError> {
        self.call();
        Ok(())
    }

    fn warp(&self, _: &GdkDevice, _: &GdkScreen, x: i32, y: i32) -> Result<(), GdkDeviceError> {
        self.call();
        self.warps.borrow_mut().push((x, y));
        Ok(())
    }
}

struct Rig {
    display: GdkDisplay,
    screen: GdkScreen,
    window: GdkDeviceWindow,
    backend: Rc<Scripted>,
    pointer: GdkDevice,
    keyboard: GdkDevice,
    _manager: GdkDeviceManager,
}

fn rig(name: &str) -> Rig {
    let display = GdkDisplay::new(name).unwrap();
    let screen = GdkScreen::new(&display, 0, name).unwrap();
    let window = GdkDeviceWindow::new(&display, WINDOW_ID).unwrap();
    let backend = Scripted::new(&screen, &window);
    let manager = GdkDeviceManager::new(&display).unwrap();
    let mut description =
        crate::gdk_g02_support::descriptor("Scripted pointer", GdkInputSource::Mouse);
    for use_ in [GdkAxisUse::X, GdkAxisUse::Y] {
        description.axes.push(GdkDeviceAxis {
            label: None,
            use_,
            minimum: 0.0,
            maximum: 0.0,
            resolution: 0.0,
        });
    }
    let pointer = manager
        .add_device(description, Some(backend.clone()))
        .unwrap();
    let keyboard = manager
        .add_device(
            crate::gdk_g02_support::descriptor("Scripted keyboard", GdkInputSource::Keyboard),
            Some(backend.clone()),
        )
        .unwrap();
    Rig {
        display,
        screen,
        window,
        backend,
        pointer,
        keyboard,
        _manager: manager,
    }
}

#[test]
fn supplied_positions_are_rounded_and_refused_when_not_finite_or_foreign() {
    let rig = rig(":g02-backend-position");
    let position = rig.pointer.get_position_double().unwrap();
    assert_eq!((position.x, position.y), (2.4, 3.6));
    let (screen, x, y) = rig.pointer.get_position().unwrap();
    assert!(screen == rig.screen);
    assert_eq!(
        (x, y),
        (2, 4),
        "integer positions round to the nearest pixel"
    );
    *rig.backend.position.borrow_mut() = Ok(GdkDevicePosition {
        screen: rig.screen.clone(),
        x: 1e12,
        y: 0.0,
    });
    assert!(rig.pointer.get_position_double().is_ok());
    assert_eq!(
        rig.pointer.get_position().unwrap_err(),
        GdkDeviceError::InvalidBackendObservation
    );
    *rig.backend.position.borrow_mut() = Ok(GdkDevicePosition {
        screen: rig.screen.clone(),
        x: f64::NAN,
        y: 0.0,
    });
    assert_eq!(
        rig.pointer.get_position_double().unwrap_err(),
        GdkDeviceError::InvalidBackendObservation
    );
    let other = GdkDisplay::new(":g02-backend-other").unwrap();
    let foreign = GdkScreen::new(&other, 0, ":g02-backend-other").unwrap();
    *rig.backend.position.borrow_mut() = Ok(GdkDevicePosition {
        screen: foreign.clone(),
        x: 1.0,
        y: 1.0,
    });
    assert_eq!(
        rig.pointer.get_position_double().unwrap_err(),
        GdkDeviceError::InvalidBackendObservation
    );
    *rig.backend.position.borrow_mut() = Err(GdkDeviceError::Unsupported);
    assert_eq!(
        rig.pointer.get_position().unwrap_err(),
        GdkDeviceError::Unsupported,
        "backend errors pass through"
    );
    let calls = rig.backend.calls.get();
    assert_eq!(
        rig.keyboard.get_position_double().unwrap_err(),
        GdkDeviceError::KeyboardDevice
    );
    assert_eq!(
        rig.backend.calls.get(),
        calls,
        "a keyboard is refused before the backend is asked"
    );
}

#[test]
fn supplied_windows_and_states_are_validated_before_they_are_returned() {
    let rig = rig(":g02-backend-window");
    let found = rig
        .pointer
        .get_window_at_position_double()
        .unwrap()
        .unwrap();
    assert_eq!(found.window, rig.window);
    assert_eq!((found.x, found.y), (1.4, 2.6));
    let found = rig.pointer.get_window_at_position().unwrap().unwrap();
    assert_eq!((found.x, found.y), (1, 3));
    *rig.backend.window.borrow_mut() = Ok(None);
    assert!(rig.pointer.get_window_at_position().unwrap().is_none());
    let other = GdkDisplay::new(":g02-backend-window-other").unwrap();
    let foreign = GdkDeviceWindow::new(&other, WINDOW_ID).unwrap();
    *rig.backend.window.borrow_mut() = Ok(Some(GdkDeviceWindowPosition {
        window: foreign.clone(),
        x: 0.0,
        y: 0.0,
    }));
    assert!(matches!(
        rig.pointer.get_window_at_position_double(),
        Err(GdkDeviceError::Desktop(GdkDesktopError::DisplayMismatch))
    ));
    *rig.backend.window.borrow_mut() = Ok(Some(GdkDeviceWindowPosition {
        window: rig.window.clone(),
        x: f64::INFINITY,
        y: 0.0,
    }));
    assert!(matches!(
        rig.pointer.get_window_at_position_double(),
        Err(GdkDeviceError::InvalidBackendObservation)
    ));

    let state = rig.pointer.get_state(&rig.window).unwrap();
    assert_eq!(
        state,
        GdkDeviceState {
            axes: vec![5.0, 6.0],
            modifiers: 4
        }
    );
    assert_eq!(
        rig.pointer.get_state(&foreign).unwrap_err(),
        GdkDeviceError::Desktop(GdkDesktopError::DisplayMismatch)
    );
    *rig.backend.state.borrow_mut() = Ok(GdkDeviceState {
        axes: vec![5.0],
        modifiers: 0,
    });
    assert_eq!(
        rig.pointer.get_state(&rig.window).unwrap_err(),
        GdkDeviceError::InvalidBackendObservation,
        "one value per axis"
    );
    *rig.backend.state.borrow_mut() = Ok(GdkDeviceState {
        axes: vec![5.0, f64::NAN],
        modifiers: 0,
    });
    assert_eq!(
        rig.pointer.get_state(&rig.window).unwrap_err(),
        GdkDeviceError::InvalidBackendObservation
    );
    assert_eq!(
        rig.keyboard.get_state(&rig.window).unwrap_err(),
        GdkDeviceError::KeyboardDevice
    );
}

#[test]
fn supplied_histories_are_validated_and_freed() {
    let rig = rig(":g02-backend-history");
    let events = vec![
        GdkDeviceTimeCoord {
            time: 10,
            axes: vec![1.0, 2.0],
        },
        GdkDeviceTimeCoord {
            time: 20,
            axes: vec![3.0, 4.0],
        },
    ];
    *rig.backend.history.borrow_mut() = Ok(events.clone());
    let history = rig.pointer.get_history(&rig.window, 0, u32::MAX).unwrap();
    assert_eq!(history, events);
    GdkDevice::free_history(history);
    *rig.backend.history.borrow_mut() = Ok(vec![GdkDeviceTimeCoord {
        time: 1,
        axes: vec![1.0],
    }]);
    assert_eq!(
        rig.pointer.get_history(&rig.window, 0, 1).unwrap_err(),
        GdkDeviceError::InvalidBackendObservation,
        "a coordinate with the wrong axis count is refused"
    );
    *rig.backend.history.borrow_mut() = Ok(Vec::new());
    let empty = rig.pointer.get_history(&rig.window, 5, 1).unwrap();
    assert!(empty.is_empty());
    GdkDevice::free_history(empty);
    let other = GdkDisplay::new(":g02-backend-history-other").unwrap();
    let foreign = GdkDeviceWindow::new(&other, WINDOW_ID).unwrap();
    assert!(rig.pointer.get_history(&foreign, 0, 1).is_err());
    rig.display.close();
    assert!(
        rig.pointer.get_history(&rig.window, 0, 1).is_err(),
        "a closed display has no history"
    );
    GdkDevice::free_history(events);
}

#[test]
fn supplied_grabs_go_through_the_display_ledger() {
    let rig = rig(":g02-backend-grab");
    let request = GdkDeviceGrabRequest {
        window: rig.window.clone(),
        ownership: GdkGrabOwnership::Application,
        owner_events: true,
        event_mask: 0,
        cursor: None,
        time: GDK_CURRENT_TIME,
    };
    rig.backend.grab.set(GdkGrabStatus::AlreadyGrabbed);
    assert_eq!(
        rig.pointer.grab(&request).unwrap(),
        GdkGrabStatus::AlreadyGrabbed
    );
    assert!(
        !rig.display.device_is_grabbed(&rig.pointer).unwrap(),
        "a refusal leaves the ledger"
    );
    assert_eq!(rig.pointer.grab_info_libgtk_only().unwrap(), None);
    rig.backend.grab.set(GdkGrabStatus::Success);
    assert_eq!(rig.pointer.grab(&request).unwrap(), GdkGrabStatus::Success);
    assert!(rig.display.device_is_grabbed(&rig.pointer).unwrap());
    assert_eq!(
        rig.pointer.grab_info_libgtk_only().unwrap(),
        Some(GdkDeviceGrabInfo {
            window: rig.window.clone(),
            owner_events: true
        })
    );
    assert_eq!(
        rig.keyboard.grab_info_libgtk_only().unwrap(),
        None,
        "grabs are per device"
    );
    rig.pointer.ungrab(GDK_CURRENT_TIME).unwrap();
    assert!(!rig.display.device_is_grabbed(&rig.pointer).unwrap());
    assert_eq!(rig.pointer.grab_info_libgtk_only().unwrap(), None);
    let other = GdkDisplay::new(":g02-backend-grab-other").unwrap();
    let foreign = GdkDeviceGrabRequest {
        window: GdkDeviceWindow::new(&other, WINDOW_ID).unwrap(),
        ..request.clone()
    };
    let calls = rig.backend.calls.get();
    assert!(rig.pointer.grab(&foreign).is_err());
    assert_eq!(
        rig.backend.calls.get(),
        calls,
        "a foreign window never reaches the backend"
    );
    assert_eq!(
        rig.keyboard.grab(&request).unwrap(),
        GdkGrabStatus::Success,
        "keyboards grab too"
    );
    assert!(rig.display.device_is_grabbed(&rig.keyboard).unwrap());
}

#[test]
fn supplied_warps_check_the_screen_and_the_source() {
    let rig = rig(":g02-backend-warp");
    rig.pointer.warp(&rig.screen, 7, -8).unwrap();
    rig.pointer.warp(&rig.screen, i32::MAX, i32::MIN).unwrap();
    assert_eq!(
        *rig.backend.warps.borrow(),
        [(7, -8), (i32::MAX, i32::MIN)],
        "coordinates reach the backend unchanged"
    );
    let other = GdkDisplay::new(":g02-backend-warp-other").unwrap();
    let foreign = GdkScreen::new(&other, 0, ":g02-backend-warp-other").unwrap();
    assert_eq!(
        rig.pointer.warp(&foreign, 1, 1).unwrap_err(),
        GdkDeviceError::Desktop(GdkDesktopError::DisplayMismatch)
    );
    assert_eq!(
        rig.keyboard.warp(&rig.screen, 1, 1).unwrap_err(),
        GdkDeviceError::KeyboardDevice
    );
    assert_eq!(rig.backend.warps.borrow().len(), 2);
    rig.display.close();
    assert!(rig.pointer.warp(&rig.screen, 1, 1).is_err());
}

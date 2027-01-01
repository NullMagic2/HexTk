use super::ffi::{
    Rect, WS_CHILD, WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    WS_EX_TOPMOST, WS_OVERLAPPEDWINDOW, WS_POPUP, Win32Event, decode_wide, encode_wide,
};
use super::{
    Win32Connection, Win32SurfaceHandles, Win32SurfaceRegistry, Win32WindowRole,
    compute_win32_styles,
};
use crate::geometry::PixelDimensions;
use crate::x11::{
    X11CoreWindowOperation, X11CoreWindowResult, X11DesktopOperation, X11DesktopResult,
    X11EventKind, X11EventMask, X11NormalSizeHints, X11ServerMessage, X11StackMode,
    X11WindowControl, X11WindowGeometry, X11WindowMapState, X11WindowTitle, X11WmStateHint,
};
use crate::x11_worker::{X11Operation, X11OperationResult};

#[test]
fn wide_string_round_trip_handles_unicode_surrogates_and_embedded_nul() {
    let sample = "HexTk · Excluir permanentemente · 日本語 · 🚀";
    let wide = encode_wide(sample);
    assert_eq!(*wide.last().unwrap(), 0);
    assert_eq!(decode_wide(&wide), sample);

    let with_nul = encode_wide("alpha\0beta");
    assert_eq!(decode_wide(&with_nul), "alphabeta");
}

#[test]
fn win32_surface_registry_tracks_handles_and_gpu_binding() {
    let reg = Win32SurfaceRegistry::default();
    let handles = Win32SurfaceHandles { hinstance: 0x1000, hwnd: 0x2000 };
    reg.register(7, handles);
    assert_eq!(reg.get(7), Some(handles));
    assert!(!reg.is_gpu_bound(7));

    reg.mark_gpu_bound(7);
    assert!(reg.is_gpu_bound(7));
    reg.clear_gpu_bound(7);
    assert!(!reg.is_gpu_bound(7));

    assert_eq!(reg.remove(7), Some(handles));
    assert_eq!(reg.get(7), None);
}

#[test]
fn win32_setup_builds_valid_rgb24_and_argb32_screen_metadata() {
    let setup = Win32Connection::build_setup(1920, 1080, 96);
    assert_eq!(setup.vendor, b"HexTk Win32");
    assert_eq!(setup.screens.len(), 1);
    assert_eq!(setup.screens[0].width, 1920);
    assert_eq!(setup.screens[0].height, 1080);
    assert_eq!(setup.screen_metadata[0].visuals.len(), 2);
    assert!(setup.screen_metadata[0].visuals[1].is_rgba_8888());
    assert_eq!(setup.screen_metadata[0].width_mm, 508);
    assert_eq!(setup.screen_metadata[0].height_mm, 286);

    let r = Rect { left: 10, top: 20, right: 310, bottom: 220 };
    assert_eq!((r.width(), r.height()), (300, 200));
}

#[test]
fn compute_win32_styles_maps_roles_decorations_and_alpha() {
    let (style, ex) = compute_win32_styles(Win32WindowRole::Toplevel, true, false, false);
    assert_eq!(style & WS_OVERLAPPEDWINDOW, WS_OVERLAPPEDWINDOW);
    assert_ne!(ex & WS_EX_APPWINDOW, 0);
    assert_eq!(ex & WS_EX_TOPMOST, 0);

    let (csd, csd_ex) = compute_win32_styles(Win32WindowRole::Toplevel, false, true, true);
    // CSD toplevels retain WS_OVERLAPPEDWINDOW so Aero Snap, Win+Arrow, DWM shadows,
    // and Win11 rounded corners work while WM_NCCALCSIZE removes the OS frame.
    assert_eq!(csd & WS_OVERLAPPEDWINDOW, WS_OVERLAPPEDWINDOW);
    assert_ne!(csd_ex & WS_EX_TOPMOST, 0);

    let (pop, pop_ex) = compute_win32_styles(Win32WindowRole::Popup, false, true, false);
    assert_ne!(pop & WS_POPUP, 0);
    assert_ne!(pop_ex & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST | WS_EX_LAYERED), 0);

    let (child, child_ex) = compute_win32_styles(Win32WindowRole::Child, false, false, false);
    assert_ne!(child & WS_CHILD, 0);
    assert_eq!(child_ex, 0);
}

#[test]
fn win32_window_lifecycle_tree_stacking_and_controls() {
    let mut conn = Win32Connection::new_headless(1920, 1080, 144, Win32SurfaceRegistry::default());
    let geom = X11WindowGeometry { x: 100, y: 80, width: 800, height: 600 };
    let (res, closed) = conn.execute(X11Operation::Create { geometry: geom, events: X11EventMask::DEFAULT });
    assert!(!closed);
    let X11OperationResult::Created { window: win, .. } = res.unwrap() else { panic!("expected Created") };

    // Map, set title, and configure size hints
    assert!(conn.execute(X11Operation::SetTitle {
        window: win,
        title: X11WindowTitle::new("HexTk Win32".to_owned()).unwrap(),
    }).0.is_ok());
    assert!(conn.execute(X11Operation::SetNormalSizeHints {
        window: win,
        hints: X11NormalSizeHints::new(
            Some(PixelDimensions::new(320, 240).unwrap()),
            Some(PixelDimensions::new(1600, 900).unwrap()),
        ).unwrap(),
    }).0.is_ok());
    assert!(conn.execute(X11Operation::Map(win)).0.is_ok());

    // Attributes reflect Viewable state
    let Ok(X11OperationResult::WindowCore(X11CoreWindowResult::Attributes(attrs))) =
        conn.execute(X11Operation::WindowCore { window: win, operation: X11CoreWindowOperation::Attributes }).0
    else { panic!("expected Attributes") };
    assert_eq!(attrs.map_state, X11WindowMapState::Viewable);

    // Child windows + stacking order
    let child_geom = X11WindowGeometry { x: 10, y: 10, width: 100, height: 100 };
    let Ok(X11OperationResult::ChildWindowCreated { window: c1, .. }) =
        conn.execute(X11Operation::CreateChildOutput { parent: win, geometry: child_geom, events: X11EventMask::DEFAULT }).0
    else { panic!("expected ChildWindowCreated") };
    let Ok(X11OperationResult::ChildWindowCreated { window: c2, .. }) =
        conn.execute(X11Operation::CreateChildOutput { parent: win, geometry: child_geom, events: X11EventMask::DEFAULT }).0
    else { panic!("expected ChildWindowCreated") };
    assert!(conn.execute(X11Operation::WindowCore {
        window: c1,
        operation: X11CoreWindowOperation::Stack { sibling: None, mode: X11StackMode::Above },
    }).0.is_ok());
    let Ok(X11OperationResult::WindowCore(X11CoreWindowResult::Tree(tree))) =
        conn.execute(X11Operation::WindowCore { window: win, operation: X11CoreWindowOperation::Tree }).0
    else { panic!("expected Tree") };
    let child_ids: Vec<u32> = tree.children.iter().map(|c| c.id()).collect();
    assert_eq!(child_ids, vec![c2.id(), c1.id()]);

    // Fullscreen & restore round-trip preserves pre-fullscreen geometry
    assert!(conn.execute(X11Operation::RequestWindowControl {
        window: win,
        action: X11WindowControl::State { state: X11WmStateHint::Fullscreen, enabled: true },
    }).0.is_ok());
    let Ok(X11OperationResult::WindowCore(X11CoreWindowResult::Geometry(fs_geom))) =
        conn.execute(X11Operation::WindowCore { window: win, operation: X11CoreWindowOperation::Geometry }).0
    else { panic!("expected Geometry") };
    assert_eq!((fs_geom.geometry.width, fs_geom.geometry.height), (1920, 1080));

    assert!(conn.execute(X11Operation::RequestWindowControl {
        window: win,
        action: X11WindowControl::State { state: X11WmStateHint::Fullscreen, enabled: false },
    }).0.is_ok());
    let Ok(X11OperationResult::WindowCore(X11CoreWindowResult::Geometry(restored))) =
        conn.execute(X11Operation::WindowCore { window: win, operation: X11CoreWindowOperation::Geometry }).0
    else { panic!("expected Geometry") };
    assert_eq!(restored.geometry, geom);

    // Outputs & DesktopSettings report 144 DPI -> exact 3/2 (150%) fractional scale factor
    let Ok(X11OperationResult::OutputsDiscovered(snap)) =
        conn.execute(X11Operation::DiscoverOutputs(Default::default())).0
    else { panic!("expected OutputsDiscovered") };
    assert_eq!(snap.outputs.len(), 1);
    assert_eq!(snap.outputs[0].name, "win32-0");
    assert_eq!((snap.outputs[0].scale.numerator(), snap.outputs[0].scale.denominator()), (3, 2));

    // Destroy cleans up
    assert!(conn.execute(X11Operation::Destroy(win)).0.is_ok());
    let Ok(X11OperationResult::Desktop(X11DesktopResult::Tree(root_tree))) =
        conn.execute(X11Operation::Desktop(X11DesktopOperation::RootTree { screen: 0 })).0
    else { panic!("expected RootTree") };
    assert!(root_tree.children.is_empty());
}

#[test]
fn win32_multi_monitor_dpi_transition_and_output_watch_emit_screen_change() {
    use super::monitors::Win32MonitorInfo;
    let mut conn = Win32Connection::new_headless(1920, 1080, 96, Win32SurfaceRegistry::default());
    conn.set_monitors(vec![
        Win32MonitorInfo {
            id: 1,
            device_name: r"\\.\DISPLAY1".to_owned(),
            primary: true,
            bounds: [0, 0, 1920, 1080],
            work_area: [0, 0, 1920, 1040],
            dpi_x: 96,
            dpi_y: 96,
            refresh_mhz: 60_000,
            width_mm: 508,
            height_mm: 286,
            icc_path: None,
        },
        Win32MonitorInfo {
            id: 2,
            device_name: r"\\.\DISPLAY2".to_owned(),
            primary: false,
            bounds: [1920, 0, 3840, 2160],
            work_area: [1920, 0, 3840, 2100],
            dpi_x: 144,
            dpi_y: 144,
            refresh_mhz: 120_000,
            width_mm: 677,
            height_mm: 381,
            icc_path: None,
        },
    ]);
    let Ok(X11OperationResult::OutputWatchInstalled(watch)) =
        conn.execute(X11Operation::WatchOutputs).0
    else { panic!("expected OutputWatchInstalled") };
    let Ok(X11OperationResult::Created { window: win, .. }) = conn.execute(X11Operation::Create {
        geometry: X11WindowGeometry { x: 100, y: 100, width: 800, height: 600 },
        events: X11EventMask::DEFAULT,
    }).0 else { panic!("expected Created") };

    // Simulate dragging the window onto the 150% 4K monitor (WM_DPICHANGED = 144 DPI)
    conn.translate_win32_event(Win32Event::DpiChanged {
        win_id: win.id(),
        dpi: 144,
        x: 2000,
        y: 120,
        width: 1200,
        height: 900,
    });

    let Ok(X11OperationResult::MessagesPolled(report)) =
        conn.execute(X11Operation::PollMessages { maximum: 8 }).0
    else { panic!("expected MessagesPolled") };
    let events: Vec<_> = report
        .messages
        .into_iter()
        .filter_map(|m| match m {
            X11ServerMessage::Event(e) => Some(e),
            _ => None,
        })
        .collect();
    assert!(events.iter().any(|e| watch.matches(e)));
    assert!(events.iter().any(|e| matches!(
        e.kind,
        X11EventKind::Configure { geometry, .. } if geometry.width == 1200 && geometry.height == 900
    )));

    let Ok(X11OperationResult::OutputsDiscovered(snap)) =
        conn.execute(X11Operation::DiscoverOutputs(Default::default())).0
    else { panic!("expected OutputsDiscovered") };
    assert_eq!(snap.outputs.len(), 2);
    assert_eq!((snap.outputs[1].scale.numerator(), snap.outputs[1].scale.denominator()), (3, 2));
    assert_eq!(snap.outputs[1].refresh_rate_millihz, 120_000);
}

#[test]
fn win32_input_routing_crossings_wheel_keyboard_and_cursors() {
    use super::input::{MOD_CONTROL, VK_LEFT};
    use crate::surface::RgbaPixel;
    use crate::x11::{X11CursorImage, X11InputKind, X11MappingKind};

    let mut conn = Win32Connection::new_headless(1920, 1080, 96, Win32SurfaceRegistry::default());
    let Ok(X11OperationResult::Created { window: top, .. }) = conn.execute(X11Operation::Create {
        geometry: X11WindowGeometry { x: 0, y: 0, width: 800, height: 600 },
        events: X11EventMask::DEFAULT,
    }).0 else { panic!("expected Created") };
    let Ok(X11OperationResult::ChildWindowCreated { window: child, .. }) = conn.execute(
        X11Operation::CreateChildOutput {
            parent: top,
            geometry: X11WindowGeometry { x: 100, y: 50, width: 200, height: 100 },
            events: X11EventMask::DEFAULT,
        },
    ).0 else { panic!("expected ChildWindowCreated") };
    assert!(conn.execute(X11Operation::Map(top)).0.is_ok());
    assert!(conn.execute(X11Operation::Map(child)).0.is_ok());

    // Install glyph cursor on child and custom RGBA cursor on top
    let Ok(X11OperationResult::CursorCreated(ibeam)) =
        conn.execute(X11Operation::CreateGlyphCursor(152)).0
    else { panic!("expected CursorCreated") };
    let rgba_img = X11CursorImage::new(2, 2, [0, 0], &[RgbaPixel::WHITE; 4]).unwrap();
    let Ok(X11OperationResult::CursorCreated(custom)) =
        conn.execute(X11Operation::CreateCursor(rgba_img)).0
    else { panic!("expected CursorCreated") };
    assert!(conn.execute(X11Operation::InstallOwnedCursor { window: child, cursor: Some(ibeam) }).0.is_ok());
    assert!(conn.execute(X11Operation::InstallOwnedCursor { window: top, cursor: Some(custom) }).0.is_ok());
    let _ = conn.execute(X11Operation::PollMessages { maximum: 16 });

    // Move pointer into child at (120, 70) -> child-local (20, 20), plus Enter crossings
    conn.translate_win32_event(Win32Event::PointerMove {
        win_id: top.id(),
        x: 120,
        y: 70,
        root_x: 120,
        root_y: 70,
        state: 0,
        time_ms: 10,
    });
    assert_eq!(conn.active_cursor_id, Some(ibeam.id()));

    // High-res vertical scroll down (-120) -> Button 5 Press+Release on child
    conn.translate_win32_event(Win32Event::Wheel {
        win_id: top.id(),
        horizontal: false,
        delta: -120,
        x: 120,
        y: 70,
        root_x: 120,
        root_y: 70,
        state: 0,
        time_ms: 20,
    });

    // Keyboard focus + Ctrl+Left + InputLangChanged
    conn.translate_win32_event(Win32Event::Focus { win_id: top.id(), focused: true });
    conn.translate_win32_event(Win32Event::Key {
        win_id: top.id(),
        pressed: true,
        vk: VK_LEFT,
        scancode: 0x4B,
        extended: true,
        state: MOD_CONTROL,
        time_ms: 30,
    });
    conn.translate_win32_event(Win32Event::InputLangChanged);
    conn.translate_win32_event(Win32Event::PointerLeave { win_id: top.id(), time_ms: 40 });

    let Ok(X11OperationResult::MessagesPolled(report)) =
        conn.execute(X11Operation::PollMessages { maximum: 16 }).0
    else { panic!("expected MessagesPolled") };
    let kinds: Vec<_> = report
        .messages
        .into_iter()
        .filter_map(|m| match m {
            X11ServerMessage::Event(e) => Some(e.kind),
            _ => None,
        })
        .collect();

    assert!(kinds.iter().any(|k| matches!(k, X11EventKind::Crossing(c) if c.entered && c.window == child.id())));
    assert!(kinds.iter().any(|k| matches!(k, X11EventKind::Input(i) if i.kind == X11InputKind::Motion && i.window == child.id() && i.x == 20 && i.y == 20)));
    assert!(kinds.iter().any(|k| matches!(k, X11EventKind::Input(i) if i.kind == X11InputKind::ButtonPress && i.detail == 5 && i.window == child.id())));
    assert!(kinds.iter().any(|k| matches!(k, X11EventKind::Input(i) if i.kind == X11InputKind::KeyPress && i.detail == 113 && i.state == MOD_CONTROL)));
    assert!(kinds.iter().any(|k| matches!(k, X11EventKind::MappingChanged(m) if m.kind == X11MappingKind::Keyboard)));
    assert!(kinds.iter().any(|k| matches!(k, X11EventKind::Crossing(c) if !c.entered && c.window == child.id())));

    assert!(conn.execute(X11Operation::RetireCursor(custom)).0.is_ok());
    assert!(conn.execute(X11Operation::RetireCursor(ibeam)).0.is_ok());
}

#[test]
fn win32_csd_chrome_decoration_controls_and_dark_mode_sync() {
    use crate::x11::{X11ClientDecoration, X11FocusTime, X11PeerWindow, X11ResizeEdge};

    let mut conn = Win32Connection::new_headless(1920, 1080, 144, Win32SurfaceRegistry::default());
    let Ok(X11OperationResult::Created { window: win, .. }) = conn.execute(X11Operation::Create {
        geometry: X11WindowGeometry { x: 80, y: 60, width: 960, height: 640 },
        events: X11EventMask::DEFAULT,
    }).0 else { panic!("expected Created") };
    assert!(!conn.windows.get(&win.id()).unwrap().is_csd());

    // Switching to client decorations enables CSD chrome while preserving WS_OVERLAPPEDWINDOW
    assert!(conn.execute(X11Operation::ConfigureClientDecoration {
        window: win,
        policy: X11ClientDecoration::Client,
    }).0.is_ok());
    assert!(conn.windows.get(&win.id()).unwrap().is_csd());
    assert_eq!(
        conn.windows.get(&win.id()).unwrap().styles().0 & WS_OVERLAPPEDWINDOW,
        WS_OVERLAPPEDWINDOW
    );

    // Native move, resize, and window-menu controls all report supported / dispatched
    let root = X11PeerWindow::from_parts(conn.owner, super::ROOT_WINDOW_ID);
    for action in [
        X11WindowControl::Move { root_x: 200, root_y: 80, button: 1, time: X11FocusTime::timestamp(10).unwrap() },
        X11WindowControl::Resize {
            root_x: 1038,
            root_y: 698,
            direction: X11ResizeEdge::SouthEast,
            button: 1,
            time: X11FocusTime::timestamp(11).unwrap(),
        },
        X11WindowControl::WindowMenuSupport { root },
        X11WindowControl::WindowMenu { root, root_x: 220, root_y: 90 },
    ] {
        assert!(matches!(
            conn.execute(X11Operation::RequestWindowControl { window: win, action }).0,
            Ok(X11OperationResult::WindowControlSent(true))
        ));
    }

    // Fullscreen drops overlapped frame to bare WS_POPUP and restores on exit
    assert!(conn.execute(X11Operation::RequestWindowControl {
        window: win,
        action: X11WindowControl::State { state: X11WmStateHint::Fullscreen, enabled: true },
    }).0.is_ok());
    assert_ne!(conn.windows.get(&win.id()).unwrap().styles().0 & WS_POPUP, 0);

    // Dark mode sync updates all tracked windows
    conn.sync_all_windows_dark_mode(true);
    assert!(conn.windows.get(&win.id()).unwrap().chrome.dark_mode);
    conn.sync_all_windows_dark_mode(false);
    assert!(!conn.windows.get(&win.id()).unwrap().chrome.dark_mode);
}

use super::{Win32Connection, Win32SurfaceHandles, Win32SurfaceRegistry, ffi::Win32Event};
use crate::geometry::PixelDimensions;
use crate::x11::{X11DesktopOperation, X11DesktopResult, X11EventKind, X11EventMask, X11ServerMessage, X11WindowGeometry};
use crate::x11_worker::{X11Operation, X11OperationResult};

#[test]
fn win32_modal_size_move_and_event_translation_emit_live_repaints() {
    let mut conn = Win32Connection::new_headless(1920, 1080, 96, Win32SurfaceRegistry::default());
    let geom = X11WindowGeometry { x: 0, y: 0, width: 640, height: 480 };
    let Ok(X11OperationResult::Created { window: win, .. }) =
        conn.execute(X11Operation::Create { geometry: geom, events: X11EventMask::DEFAULT }).0
    else { panic!("expected Created") };
    assert!(conn.execute(X11Operation::Map(win)).0.is_ok());
    // Drain initial Map + Expose
    let _ = conn.execute(X11Operation::PollMessages { maximum: 8 });

    // Simulate Win32 modal drag/resize loop: WM_ENTERSIZEMOVE -> WM_SIZE -> WM_TIMER -> WM_EXITSIZEMOVE
    conn.translate_win32_event(Win32Event::EnterSizeMove { win_id: win.id() });
    conn.translate_win32_event(Win32Event::Resized {
        win_id: win.id(),
        width: 900,
        height: 700,
        maximized: false,
        minimized: false,
    });
    conn.translate_win32_event(Win32Event::ModalTick { win_id: win.id() });
    conn.translate_win32_event(Win32Event::ExitSizeMove { win_id: win.id() });
    conn.translate_win32_event(Win32Event::CloseRequested { win_id: win.id(), time_ms: 42 });

    let Ok(X11OperationResult::MessagesPolled(report)) =
        conn.execute(X11Operation::PollMessages { maximum: 16 }).0
    else { panic!("expected MessagesPolled") };

    let kinds: Vec<X11EventKind> = report
        .messages
        .into_iter()
        .filter_map(|m| match m {
            X11ServerMessage::Event(e) => Some(e.kind),
            _ => None,
        })
        .collect();

    // Resized -> Configure + Expose; ModalTick -> live Expose; ExitSizeMove -> Configure + Expose; CloseRequested
    assert!(kinds.iter().any(|k| matches!(k, X11EventKind::Configure { geometry, .. } if geometry.width == 900 && geometry.height == 700)));
    let expose_count = kinds.iter().filter(|k| matches!(k, X11EventKind::Expose { width: 900, height: 700, .. })).count();
    assert_eq!(expose_count, 3);
    assert!(matches!(kinds.last(), Some(X11EventKind::CloseRequested { window, time_ms: 42 }) if *window == win));
}

#[test]
fn win32_gdi_upload_surface_partial_damage_readback_and_gpu_skip() {
    use crate::surface::{CpuSurface, RgbaPixel};
    use crate::x11::{X11ImagePosition, X11PeerWindow};

    let surfaces = Win32SurfaceRegistry::default();
    let mut conn = Win32Connection::new_headless(800, 600, 96, surfaces.clone());
    let Ok(X11OperationResult::Created { window: win, .. }) = conn.execute(X11Operation::Create {
        geometry: X11WindowGeometry { x: 0, y: 0, width: 16, height: 16 },
        events: X11EventMask::DEFAULT,
    }).0 else { panic!("expected Created") };
    assert!(conn.execute(X11Operation::Map(win)).0.is_ok());
    let Ok(X11OperationResult::GraphicsContextCreated { context: gc, .. }) =
        conn.execute(X11Operation::CreateGraphicsContext(win)).0
    else { panic!("expected GraphicsContextCreated") };

    // Full green background upload
    let bg = CpuSurface::new(PixelDimensions::new(16, 16).unwrap(), RgbaPixel::new(10, 180, 40, 255)).unwrap();
    let Ok(X11OperationResult::SurfaceUploaded(Some(_))) = conn.execute(X11Operation::UploadSurface {
        window: win,
        context: gc,
        surface: bg,
        position: X11ImagePosition { x: 0, y: 0 },
    }).0 else { panic!("expected SurfaceUploaded(Some)") };

    // Partial 4x4 red damage upload at (4, 6)
    let patch = CpuSurface::new(PixelDimensions::new(4, 4).unwrap(), RgbaPixel::new(220, 30, 50, 255)).unwrap();
    let Ok(X11OperationResult::SurfaceUploaded(Some(_))) = conn.execute(X11Operation::UploadSurface {
        window: win,
        context: gc,
        surface: patch.clone(),
        position: X11ImagePosition { x: 4, y: 6 },
    }).0 else { panic!("expected partial SurfaceUploaded(Some)") };

    // ReadImage returns exact composited pixels from GDI DIB backing
    let Ok(X11OperationResult::Desktop(X11DesktopResult::PeerWindow(peer))) =
        conn.execute(X11Operation::Desktop(X11DesktopOperation::PeerWindow { id: win.id() })).0
    else { panic!("expected PeerWindow") };
    let _ = peer as X11PeerWindow;
    let Ok(X11OperationResult::ImageReadback(rb)) = conn.execute(X11Operation::ReadImage {
        window: peer,
        rectangle: X11WindowGeometry { x: 0, y: 0, width: 16, height: 16 },
    }).0 else { panic!("expected ImageReadback") };
    let img = rb.unwrap();
    assert_eq!(img.pixel(0, 0), Some(RgbaPixel::new(10, 180, 40, 255)));
    assert_eq!(img.pixel(5, 7), Some(RgbaPixel::new(220, 30, 50, 255)));

    // When marked GPU-bound (Vulkan swapchain active), GDI CPU upload skips cleanly
    surfaces.register(win.id(), Win32SurfaceHandles { hinstance: 1, hwnd: 2 });
    surfaces.mark_gpu_bound(win.id());
    let Ok(X11OperationResult::SurfaceUploaded(None)) = conn.execute(X11Operation::UploadSurface {
        window: win,
        context: gc,
        surface: patch,
        position: X11ImagePosition { x: 0, y: 0 },
    }).0 else { panic!("expected SurfaceUploaded(None) when GPU-bound") };
}

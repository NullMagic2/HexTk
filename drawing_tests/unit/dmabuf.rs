use super::*;
#[cfg(unix)]
use crate::geometry::PixelDimensions;
#[cfg(unix)]
use crate::gpu::{GpuDrawList, GpuDrawOp};
#[cfg(unix)]
use crate::widget::WidgetDrawContext;
#[cfg(unix)]
use crate::window::OffscreenWindow;
#[cfg(unix)]
use crate::window_group::WindowEnvironment;
#[cfg(unix)]
use std::io::{Seek, SeekFrom, Write};
#[cfg(unix)]
use std::os::fd::AsFd;
#[cfg(unix)]
use std::sync::atomic::AtomicU32;

#[cfg(unix)]
fn make_linear_file(w: u32, h: u32, stride: u32, bytes: &[u8]) -> std::fs::File {
    static SEQ: AtomicU32 = AtomicU32::new(1);
    let path = std::env::temp_dir().join(format!("hextk-dmabuf-{}-{}.raw", std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    let mut f = std::fs::OpenOptions::new().create(true).truncate(true).read(true).write(true).open(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    assert!(bytes.len() >= (h as usize - 1) * stride as usize + w as usize * 4);
    f.write_all(bytes).unwrap();
    f.seek(SeekFrom::Start(0)).unwrap();
    f
}

#[test]
fn fourcc_alpha_and_pixel_decoding_cover_all_rgb32_formats() {
    for f in [DRM_FORMAT_ARGB8888, DRM_FORMAT_ABGR8888, DRM_FORMAT_RGBA8888, DRM_FORMAT_BGRA8888] { assert!(has_alpha(f)); }
    for f in [DRM_FORMAT_XRGB8888, DRM_FORMAT_XBGR8888, DRM_FORMAT_RGBX8888, DRM_FORMAT_BGRX8888] { assert!(!has_alpha(f)); }
    assert_eq!(fourcc_without_alpha(DRM_FORMAT_ARGB8888), DRM_FORMAT_XRGB8888);
    assert_eq!(decode_drm_pixel(DRM_FORMAT_ARGB8888, 0x8011_2233u32.to_le_bytes()), Some(RgbaPixel::new(0x11, 0x22, 0x33, 0x80)));
    assert_eq!(decode_drm_pixel(DRM_FORMAT_XRGB8888, 0x0011_2233u32.to_le_bytes()), Some(RgbaPixel::new(0x11, 0x22, 0x33, 0xFF)));
    assert_eq!(decode_drm_pixel(DRM_FORMAT_ABGR8888, 0x4033_2211u32.to_le_bytes()), Some(RgbaPixel::new(0x11, 0x22, 0x33, 0x40)));
    assert_eq!(decode_drm_pixel(DRM_FORMAT_XBGR8888, 0x0033_2211u32.to_le_bytes()), Some(RgbaPixel::new(0x11, 0x22, 0x33, 0xFF)));
}

#[cfg(unix)]
#[test]
fn dmabuf_frame_validates_dimensions_planes_and_preserves_stable_buffer_id() {
    let f = make_linear_file(4, 4, 16, &[0u8; 64]);
    let p = DmabufPlane::from_borrowed_fd(f.as_fd(), 0, 16).unwrap();
    assert!(DmabufFrame::new_single_plane(0, 4, DRM_FORMAT_XRGB8888, 0, p.clone()).is_err());
    assert!(DmabufFrame::new_single_plane(4, 0, DRM_FORMAT_XRGB8888, 0, p.clone()).is_err());
    assert!(DmabufFrame::new(4, 4, DRM_FORMAT_XRGB8888, 0, Vec::<DmabufPlane>::new()).is_err());
    assert!(DmabufFrame::new(4, 4, DRM_FORMAT_XRGB8888, 0, vec![p.clone(); 5]).is_err());
    assert!(DmabufFrame::new_single_plane(4, 4, DRM_FORMAT_XRGB8888, 0, DmabufPlane::from_borrowed_fd(f.as_fd(), 0, 0).unwrap()).is_err());
    let f1 = DmabufFrame::new_single_plane(4, 4, DRM_FORMAT_XRGB8888, 0, p.clone()).unwrap().with_buffer_id(777).with_generation(1);
    let f2 = DmabufFrame::new_single_plane(4, 4, DRM_FORMAT_XRGB8888, 0, p).unwrap().with_buffer_id(f1.buffer_id()).with_generation(2);
    assert_eq!((f1.buffer_id(), f2.buffer_id()), (777, 777));
    assert_ne!(f1.generation(), f2.generation());
}

#[test]
fn content_fit_computes_contain_cover_fill_and_one_to_one() {
    let (src, dst) = (PixelRect::new(0, 0, 1920, 1080).unwrap(), PixelRect::new(10, 20, 1920, 1200).unwrap());
    assert_eq!(compute_content_fit(DmabufContentFit::Contain, src, dst), Some((PixelRect::new(10, 80, 1920, 1080).unwrap(), src)));
    assert_eq!(compute_content_fit(DmabufContentFit::Fill, src, dst), Some((dst, src)));
    assert_eq!(compute_content_fit(DmabufContentFit::Cover, src, dst), Some((dst, PixelRect::new(96, 0, 1728, 1080).unwrap())));
    let small = PixelRect::new(0, 0, 800, 600).unwrap();
    assert_eq!(compute_content_fit(DmabufContentFit::OneToOne, small, dst), Some((PixelRect::new(570, 320, 800, 600).unwrap(), small)));
}

#[cfg(unix)]
#[test]
fn dmabuf_surface_maps_partial_damage_and_records_gpu_dmabuf_quad() {
    let (win, surface, dims) = (OffscreenWindow::with_environment(&WindowEnvironment::new()).unwrap(), DmabufSurface::new(), PixelDimensions::new(400, 300).unwrap());
    surface.set_linear_filter(false);
    let child = crate::widget_object::OwnedWidget::new(surface.clone());
    child.show_all().unwrap();
    win.add_child(&child).unwrap();
    win.render_at_size(dims).unwrap();
    let file = make_linear_file(200, 100, 800, &[0u8; 80_000]);
    let frame = DmabufFrame::new_single_plane(200, 100, DRM_FORMAT_XRGB8888, 0, DmabufPlane::from_borrowed_fd(file.as_fd(), 0, 800).unwrap()).unwrap().with_buffer_id(42);
    surface.set_frame(Some(frame.clone()));
    assert_eq!(surface.map_damage_to_widget(&frame, &[PixelRect::new(10, 20, 15, 10).unwrap()]), vec![PixelRect::new(20, 90, 30, 20).unwrap()]);
    let (target, list) = (Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap())), Rc::new(RefCell::new(GpuDrawList::new(400, 300, dims.bounds()))));
    win.widget().draw_checked(&WidgetDrawContext::new(target, dims.bounds()).with_direct_surface(true).with_gpu_list(list.clone())).unwrap();
    assert!(!list.borrow().ops.iter().any(|op| matches!(op, GpuDrawOp::ImageQuad { .. })));
    let dmabufs: Vec<_> = list.borrow().ops.iter().filter_map(|op| match op { GpuDrawOp::DmabufQuad { rect, frame, .. } => Some((*rect, frame.buffer_id())), _ => None }).collect();
    assert_eq!(dmabufs, vec![(PixelRect::new(0, 50, 400, 200).unwrap(), 42)]);
}

#[cfg(unix)]
#[test]
fn dmabuf_surface_linear_cpu_fallback_renders_xrgb_and_y_inverted_frames() {
    let mut raw = vec![0u8; 32];
    for (off, px) in [(0, 0x00FF_0000u32), (4, 0x0000_FF00), (16, 0x0000_00FF), (20, 0x00FF_FFFF)] { raw[off..off + 4].copy_from_slice(&px.to_le_bytes()); }
    let file = make_linear_file(2, 2, 16, &raw);
    let plane = DmabufPlane::from_borrowed_fd(file.as_fd(), 0, 16).unwrap();
    let (win, surface, dims) = (OffscreenWindow::with_environment(&WindowEnvironment::new()).unwrap(), DmabufSurface::new(), PixelDimensions::new(2, 2).unwrap());
    surface.set_content_fit(DmabufContentFit::Fill);
    surface.set_linear_filter(false);
    surface.set_frame(Some(DmabufFrame::new_single_plane(2, 2, DRM_FORMAT_XRGB8888, 0, plane.clone()).unwrap()));
    let child = crate::widget_object::OwnedWidget::new(surface.clone());
    child.show_all().unwrap();
    win.add_child(&child).unwrap();
    win.render_at_size(dims).unwrap();
    let out = win.get_pixbuf().unwrap().unwrap();
    for ((x, y), exp) in [((0, 0), (255, 0, 0)), ((1, 0), (0, 255, 0)), ((0, 1), (0, 0, 255)), ((1, 1), (255, 255, 255))] {
        assert_eq!(out.surface().pixel(x, y), Some(RgbaPixel::new(exp.0, exp.1, exp.2, 255)));
    }
    surface.set_frame(Some(DmabufFrame::new_single_plane(2, 2, DRM_FORMAT_XRGB8888, 0, plane.clone()).unwrap().with_y_inverted(true)));
    win.render_at_size(dims).unwrap();
    let inv = win.get_pixbuf().unwrap().unwrap();
    assert_eq!((inv.surface().pixel(0, 0), inv.surface().pixel(0, 1)), (Some(RgbaPixel::new(0, 0, 255, 255)), Some(RgbaPixel::new(255, 0, 0, 255))));

    let (img, win2) = (crate::Image::new(), OffscreenWindow::with_environment(&WindowEnvironment::new()).unwrap());
    img.set_from_dmabuf(Some(DmabufFrame::new_single_plane(2, 2, DRM_FORMAT_XRGB8888, 0, plane).unwrap().with_buffer_id(99))).unwrap();
    let ic = crate::widget_object::OwnedWidget::new(img);
    ic.show_all().unwrap();
    win2.add_child(&ic).unwrap();
    win2.render_at_size(dims).unwrap();
    let (target, list) = (Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap())), Rc::new(RefCell::new(GpuDrawList::new(2, 2, dims.bounds()))));
    win2.widget().draw_checked(&WidgetDrawContext::new(target, dims.bounds()).with_direct_surface(true).with_gpu_list(list.clone())).unwrap();
    assert!(list.borrow().ops.iter().any(|op| matches!(op, GpuDrawOp::DmabufQuad { frame, .. } if frame.buffer_id() == 99)));
}

#[cfg(unix)]
#[test]
fn dmabuf_rounded_corners_clip_cpu_pixels_scale_gpu_radii_and_inherit_css_border_radius() {
    let raw = vec![0xFFu8; 32 * 32 * 4];
    let file = make_linear_file(32, 32, 128, &raw);
    let plane = DmabufPlane::from_borrowed_fd(file.as_fd(), 0, 128).unwrap();
    let frame = DmabufFrame::new_single_plane(32, 32, DRM_FORMAT_XRGB8888, 0, plane).unwrap().with_buffer_id(101);
    let (win, surface, dims) = (OffscreenWindow::with_environment(&WindowEnvironment::new()).unwrap(), DmabufSurface::new(), PixelDimensions::new(32, 32).unwrap());
    surface.set_content_fit(DmabufContentFit::Fill);
    surface.set_corner_radius(10.0);
    surface.set_frame(Some(frame.clone()));
    let child = crate::widget_object::OwnedWidget::new(surface.clone());
    child.show_all().unwrap();
    win.add_child(&child).unwrap();
    win.render_at_size(dims).unwrap();
    let out = win.get_pixbuf().unwrap().unwrap();
    // Extreme corners outside radius 10 must remain untouched (transparent), while center is opaque white.
    assert_eq!(out.surface().pixel(0, 0), Some(RgbaPixel::TRANSPARENT));
    assert_eq!(out.surface().pixel(31, 0), Some(RgbaPixel::TRANSPARENT));
    assert_eq!(out.surface().pixel(0, 31), Some(RgbaPixel::TRANSPARENT));
    assert_eq!(out.surface().pixel(31, 31), Some(RgbaPixel::TRANSPARENT));
    assert_eq!(out.surface().pixel(16, 16), Some(RgbaPixel::new(255, 255, 255, 255)));

    // GPU draw list at 2x scale records physically scaled corner radii [20, 20, 20, 20].
    let phys = PixelDimensions::new(64, 64).unwrap();
    let (target, list) = (Rc::new(RefCell::new(CpuSurface::new(phys, RgbaPixel::TRANSPARENT).unwrap())), Rc::new(RefCell::new(GpuDrawList::new(64, 64, phys.bounds()))));
    let scale = crate::scaling::ScaleFactor::new(2, 1).unwrap();
    win.widget().draw_checked(&WidgetDrawContext::new(target, dims.bounds()).with_scale(scale).unwrap().with_direct_surface(true).with_gpu_list(list.clone())).unwrap();
    let radii: Vec<_> = list.borrow().ops.iter().filter_map(|op| match op { GpuDrawOp::DmabufQuad { radii, .. } => Some(*radii), _ => None }).collect();
    assert_eq!(radii, vec![[20.0, 20.0, 20.0, 20.0]]);

    // Clearing explicit corner radii falls back to CSS `border-radius`.
    surface.clear_corner_radii();
    let provider = crate::css::CssProvider::new();
    provider.load_from_data("dmabufsurface { border-radius: 6px; }", 600).unwrap();
    surface.widget().get_style_context().unwrap().add_provider(provider.stylesheet());
    list.borrow_mut().ops.clear();
    let target1x = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::TRANSPARENT).unwrap()));
    win.widget().draw_checked(&WidgetDrawContext::new(target1x, dims.bounds()).with_direct_surface(true).with_gpu_list(list.clone())).unwrap();
    let css_radii: Vec<_> = list.borrow().ops.iter().filter_map(|op| match op { GpuDrawOp::DmabufQuad { radii, .. } => Some(*radii), _ => None }).collect();
    assert_eq!(css_radii, vec![[6.0, 6.0, 6.0, 6.0]]);
}

#[cfg(unix)]
#[test]
fn dmabuf_import_failure_reports_errors_via_try_import_frame_status_and_signal() {
    let file = make_linear_file(4, 4, 16, &[0u8; 64]);
    let plane = DmabufPlane::from_borrowed_fd(file.as_fd(), 0, 16).unwrap();
    let tiled_frame = DmabufFrame::new_single_plane(4, 4, DRM_FORMAT_XRGB8888, 0x0100_0000_0000_0001, plane.clone()).unwrap();
    assert!(tiled_frame.can_mmap_cpu().is_err());

    let (win, surface, dims) = (OffscreenWindow::with_environment(&WindowEnvironment::new()).unwrap(), DmabufSurface::new(), PixelDimensions::new(16, 16).unwrap());
    let seen = Rc::new(RefCell::new(Vec::<String>::new()));
    let seen_cb = seen.clone();
    let handler = surface.connect_import_error(move |err| seen_cb.borrow_mut().push(err.to_string()));
    // Unrealized surface fails synchronous try_import cleanly with an actionable error.
    assert!(surface.try_import(&tiled_frame).is_err());
    assert_eq!(tiled_frame.import_succeeded(), Some(false));
    assert!(surface.last_import_error().is_some());
    assert!(surface.take_import_error().is_some());

    // Presenting a tiled buffer (or a linear buffer with require_zero_copy) on CPU reports the error once via signal & frame status.
    let linear_zc = DmabufFrame::new_single_plane(4, 4, DRM_FORMAT_XRGB8888, 0, plane).unwrap().with_require_zero_copy(true);
    assert!(linear_zc.can_mmap_cpu().is_ok());
    surface.set_frame(Some(linear_zc.clone()));
    let child = crate::widget_object::OwnedWidget::new(surface.clone());
    child.show_all().unwrap();
    win.add_child(&child).unwrap();
    win.render_at_size(dims).unwrap();
    assert_eq!(linear_zc.import_succeeded(), Some(false));
    assert!(linear_zc.last_import_error().is_some());
    assert_eq!(seen.borrow().len(), 1);
    // Re-rendering the same failing frame must not spam duplicate callbacks.
    win.render_at_size(dims).unwrap();
    assert_eq!(seen.borrow().len(), 1);
    assert!(surface.disconnect_import_error(handler));
}

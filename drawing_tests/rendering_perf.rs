//! Rendering performance tests and 60 Hz 4K @ 2x redraw benchmark:
//! 1. Default decorated Window chrome (body gradient, titlebar gradient, outer rim, inner highlight)
//!    renders on GPU SDF ops with zero full-window CPU vector rasterization and skips clipped edges.
//! 2. Fractional HiDPI scales (125% = 5/4, 150% = 3/2) keep rounded boxes and chrome on GPU SDF ops.
//! 3. CpuSurface::from_pixels, pixels_mut, and into_pixels are publicly accessible.
//! 4. 4K @ 2x (3840x2160) decorated Window redraws sustain >= 60 fps at single-digit CPU%.

#![deny(unsafe_code)]

use hex_toolkit::effects::{EffectSettings, set_effect_settings};
use hex_toolkit::geometry::{GdkRectangle, PixelDimensions, PixelRect};
use hex_toolkit::gpu::{GpuDrawList, GpuDrawOp, QuadPixels};
use hex_toolkit::header_bar::{HeaderBar, HeaderBarDecorationContext};
use hex_toolkit::scaling::ScaleFactor;
use hex_toolkit::surface::{CpuSurface, RgbaPixel};
use hex_toolkit::theme::{Theme, set_theme};
use hex_toolkit::widget::WidgetDrawContext;
use hex_toolkit::window::Window;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Instant;

fn make_decorated_window(width: i32, height: i32) -> (Window, HeaderBar) {
    set_theme(Theme::light());
    set_effect_settings(EffectSettings::full());
    let win = Window::new();
    win.set_title(Some("HexTk 4K Perf Benchmark")).unwrap();
    let bar = win
        .install_base_header_bar(Some("HexTk 4K Perf Benchmark"), true)
        .unwrap();
    bar.synchronize_window_controls(
        HeaderBarDecorationContext {
            is_toplevel: true,
            sovereign: true,
            resizable: true,
            deletable: true,
            maximized: false,
            window_icon_available: false,
            application_menu_available: false,
            shell_shows_application_menu: false,
        },
        None,
    )
    .unwrap();
    win.widget().show_all().unwrap();
    win.widget()
        .size_allocate(GdkRectangle {
            x: 0,
            y: 0,
            width,
            height,
        })
        .unwrap();
    (win, bar)
}

fn alloc_backbuffer(
    logical_w: u32,
    logical_h: u32,
    scale: ScaleFactor,
) -> (u32, u32, Rc<RefCell<CpuSurface>>) {
    let phys_w = (scale.snap_edge(i64::from(logical_w)).unwrap().max(1)) as u32;
    let phys_h = (scale.snap_edge(i64::from(logical_h)).unwrap().max(1)) as u32;
    let target = Rc::new(RefCell::new(
        CpuSurface::new(PixelDimensions::new(phys_w, phys_h).unwrap(), RgbaPixel::TRANSPARENT)
            .unwrap(),
    ));
    (phys_w, phys_h, target)
}

fn draw_decorated_gpu_frame(
    win: &Window,
    bar: &HeaderBar,
    phys_w: u32,
    phys_h: u32,
    target: &Rc<RefCell<CpuSurface>>,
    scale: ScaleFactor,
    clip_logical: PixelRect,
) -> GpuDrawList {
    let gpu_list = Rc::new(RefCell::new(GpuDrawList::new(
        phys_w,
        phys_h,
        PixelRect::new(0, 0, phys_w, phys_h).unwrap(),
    )));
    let ctx = WidgetDrawContext::new(target.clone(), clip_logical)
        .with_scale(scale)
        .unwrap()
        .with_direct_surface(true)
        .with_gpu_list(gpu_list.clone());
    win.widget().draw_checked(&ctx).unwrap();
    bar.widget().draw_checked(&ctx).unwrap();
    let list = gpu_list.borrow().clone();
    list
}

#[derive(Default, Debug)]
struct OpStats {
    fill_rects: usize,
    rounded_boxes: usize,
    rounded_gradients: usize,
    image_quads: usize,
    shared_image_quads: usize,
    max_image_side: u32,
}

fn summarize_ops(list: &GpuDrawList) -> OpStats {
    let mut s = OpStats::default();
    for op in &list.ops {
        match op {
            GpuDrawOp::FillRect { .. } => s.fill_rects += 1,
            GpuDrawOp::RoundedBox { .. } => s.rounded_boxes += 1,
            GpuDrawOp::RoundedVerticalGradient { .. } => s.rounded_gradients += 1,
            GpuDrawOp::ImageQuad {
                src_w,
                src_h,
                pixels,
                ..
            } => {
                s.image_quads += 1;
                if matches!(pixels, QuadPixels::Shared { .. }) {
                    s.shared_image_quads += 1;
                }
                s.max_image_side = s.max_image_side.max(*src_w).max(*src_h);
            }
            GpuDrawOp::GlyphQuad { .. } | GpuDrawOp::DmabufQuad { .. } => {}
        }
    }
    s
}

fn process_cpu_time_ms() -> Option<f64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let rparen = stat.rfind(')')?;
    let fields: Vec<&str> = stat[rparen + 2..].split_whitespace().collect();
    let utime: u64 = fields.get(11)?.parse().ok()?;
    let stime: u64 = fields.get(12)?.parse().ok()?;
    Some((utime + stime) as f64 * 10.0)
}

#[test]
fn decorated_4k_2x_window_uses_gpu_sdf_ops_and_skips_clipped_chrome() {
    let (win, bar) = make_decorated_window(1920, 1080);
    let scale_2x = ScaleFactor::new(2, 1).unwrap();
    let (phys_w, phys_h, target) = alloc_backbuffer(1920, 1080, scale_2x);
    let full_clip = PixelRect::new(0, 0, 1920, 1080).unwrap();

    // 1. Full 4K @ 2x decorated window redraw without set_app_paintable(true).
    let full = draw_decorated_gpu_frame(&win, &bar, phys_w, phys_h, &target, scale_2x, full_clip);
    let stats = summarize_ops(&full);
    eprintln!("[4K@2x full]    {stats:?}");
    assert_eq!(stats.rounded_gradients, 2, "body + titlebar gradients must use GPU SDF op");
    assert!(stats.rounded_boxes >= 1, "outer rim must use GPU RoundedBox");
    assert!(stats.fill_rects >= 2, "divider + divider highlight must use GPU FillRect");
    assert_eq!(stats.image_quads, 0, "window chrome must emit zero CPU vector ImageQuads");

    // 2. Client-area partial damage skips titlebar, divider, outer rim, and inner highlight.
    let client_clip = PixelRect::new(100, 120, 1720, 860).unwrap();
    let partial =
        draw_decorated_gpu_frame(&win, &bar, phys_w, phys_h, &target, scale_2x, client_clip);
    let pstats = summarize_ops(&partial);
    eprintln!("[4K@2x partial] {pstats:?}");
    assert_eq!(pstats.rounded_gradients, 1, "only body gradient intersects interior client clip");
    assert_eq!(pstats.rounded_boxes, 0, "rim and inner highlight must be skipped for interior clip");
    assert_eq!(pstats.fill_rects, 0, "divider must be skipped for interior clip");
    assert_eq!(pstats.image_quads, 0);

    // 3. Solid-color chrome with rounded corners (gradients off) emits RoundedBox directly.
    let mut solid_rounded = EffectSettings::full();
    solid_rounded.gradients.enabled = false;
    set_effect_settings(solid_rounded);
    let solid = draw_decorated_gpu_frame(&win, &bar, phys_w, phys_h, &target, scale_2x, full_clip);
    let sstats = summarize_ops(&solid);
    eprintln!("[4K@2x solid]   {sstats:?}");
    assert_eq!(sstats.rounded_gradients, 0);
    assert!(sstats.rounded_boxes >= 3, "solid body + titlebar + outer rim must use GPU RoundedBox");
    assert_eq!(sstats.image_quads, 0);
    set_effect_settings(EffectSettings::full());
}

#[test]
fn fractional_hidpi_keeps_rounded_boxes_and_chrome_on_gpu_sdf_shader() {
    let (win, bar) = make_decorated_window(800, 500);
    let full_clip = PixelRect::new(0, 0, 800, 500).unwrap();

    for (label, scale) in [
        ("125%", ScaleFactor::new(5, 4).unwrap()),
        ("150%", ScaleFactor::new(3, 2).unwrap()),
    ] {
        let (phys_w, phys_h, target) = alloc_backbuffer(800, 500, scale);
        let gpu_list = Rc::new(RefCell::new(GpuDrawList::new(
            phys_w,
            phys_h,
            PixelRect::new(0, 0, phys_w, phys_h).unwrap(),
        )));
        let ctx = WidgetDrawContext::new(target, full_clip)
            .with_scale(scale)
            .unwrap()
            .with_direct_surface(true)
            .with_gpu_list(gpu_list.clone());
        win.widget().draw_checked(&ctx).unwrap();
        bar.widget().draw_checked(&ctx).unwrap();
        // Also verify fill_rounded_box directly at fractional scale.
        assert!(
            ctx.fill_rounded_box(
                PixelRect::new(40, 80, 220, 44).unwrap(),
                8.0,
                RgbaPixel::new(255, 255, 255, 255),
                1,
                RgbaPixel::new(168, 177, 190, 255),
            )
            .unwrap(),
            "{label} fill_rounded_box must stay on GPU SDF shader"
        );
        let stats = summarize_ops(&gpu_list.borrow());
        eprintln!("[{label} fractional] {stats:?}");
        assert_eq!(stats.rounded_gradients, 2);
        assert!(stats.rounded_boxes >= 2);
        assert_eq!(stats.image_quads, 0);
    }
}

#[test]
fn cpu_surface_exposes_public_bulk_pixel_construction_and_mutation() {
    let dims = PixelDimensions::new(64, 32).unwrap();
    let count = (dims.width() * dims.height()) as usize;
    let initial = vec![RgbaPixel::new(10, 20, 30, 255); count];

    let mut surface = CpuSurface::from_pixels(dims, initial).unwrap();
    assert_eq!(surface.pixel(0, 0), Some(RgbaPixel::new(10, 20, 30, 255)));

    for (i, px) in surface.pixels_mut().iter_mut().enumerate() {
        px.red = (i & 0xFF) as u8;
        px.green = ((i >> 4) & 0xFF) as u8;
    }
    assert_eq!(surface.pixel(5, 0), Some(RgbaPixel::new(5, 0, 30, 255)));

    let recovered = surface.into_pixels();
    assert_eq!(recovered.len(), count);
    assert_eq!(recovered[5], RgbaPixel::new(5, 0, 30, 255));
}

#[test]
fn live_60hz_4k_2x_decorated_window_redraw_benchmark() {
    let (win, bar) = make_decorated_window(1920, 1080);
    let scale_2x = ScaleFactor::new(2, 1).unwrap();
    let (phys_w, phys_h, target) = alloc_backbuffer(1920, 1080, scale_2x);
    let full_clip = PixelRect::new(0, 0, 1920, 1080).unwrap();
    let client_clip = PixelRect::new(100, 120, 1720, 860).unwrap();

    // Warm up once.
    let _ = draw_decorated_gpu_frame(&win, &bar, phys_w, phys_h, &target, scale_2x, full_clip);

    let frames = 240u32;

    let cpu_before = process_cpu_time_ms();
    let t0 = Instant::now();
    let mut full_ops = 0;
    for _ in 0..frames {
        full_ops =
            draw_decorated_gpu_frame(&win, &bar, phys_w, phys_h, &target, scale_2x, full_clip)
                .ops
                .len();
    }
    let full_ms = t0.elapsed().as_secs_f64() * 1000.0 / f64::from(frames);
    let cpu_after = process_cpu_time_ms();

    let cpu_p_before = process_cpu_time_ms();
    let t1 = Instant::now();
    let mut partial_ops = 0;
    for _ in 0..frames {
        partial_ops =
            draw_decorated_gpu_frame(&win, &bar, phys_w, phys_h, &target, scale_2x, client_clip)
                .ops
                .len();
    }
    let partial_ms = t1.elapsed().as_secs_f64() * 1000.0 / f64::from(frames);
    let cpu_p_after = process_cpu_time_ms();

    let full_cpu_pct = cpu_before
        .zip(cpu_after)
        .map(|(a, b)| ((b - a) / f64::from(frames)) / (1000.0 / 60.0) * 100.0);
    let partial_cpu_pct = cpu_p_before
        .zip(cpu_p_after)
        .map(|(a, b)| ((b - a) / f64::from(frames)) / (1000.0 / 60.0) * 100.0);

    eprintln!(
        "[4K@2x 3840x2160 full]    {frames} frames: {full_ms:.3} ms/frame ({:.0} fps), ops={full_ops}, 60Hz CPU={:?}%",
        1000.0 / full_ms.max(1e-6),
        full_cpu_pct.map(|v| format!("{v:.2}"))
    );
    eprintln!(
        "[4K@2x 3840x2160 partial] {frames} frames: {partial_ms:.3} ms/frame ({:.0} fps), ops={partial_ops}, 60Hz CPU={:?}%",
        1000.0 / partial_ms.max(1e-6),
        partial_cpu_pct.map(|v| format!("{v:.2}"))
    );

    assert!(full_ms < 16.6, "4K @ 2x full redraw exceeded 60 Hz budget: {full_ms:.3} ms");
    assert!(partial_ms < 8.0, "4K @ 2x partial redraw exceeded budget: {partial_ms:.3} ms");
    if let Some(cpu_pct) = full_cpu_pct {
        assert!(cpu_pct < 10.0, "60 Hz CPU usage too high: {cpu_pct:.2}%");
    }
}

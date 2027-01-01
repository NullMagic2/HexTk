//! The chrome theme is process-wide. Exercise both variants in this isolated target.
use hex_toolkit::{
    *, box_layout::BoxOrientation::Horizontal, css::CssProvider,
    geometry::{GdkRectangle, PixelDimensions, PixelRect},
    surface::{CpuSurface, RgbaPixel}, theme::{StyleEngine, Theme},
    widget::WidgetDrawContext,
};
use std::{cell::RefCell, rc::Rc};

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

fn style(w: &WidgetState, engine: &StyleEngine, declarations: &str) -> Result {
    let context = w.get_style_context()?;
    engine.bind_context(&context);
    let css = CssProvider::new();
    css.load_from_data(&format!("* {{ {declarations} }}"), 800)?;
    context.add_css_provider(&css, 800);
    Ok(())
}

fn check(case: &str, engine: &StyleEngine) -> Result {
    let win = Window::new();
    let root = win.widget();
    style(&root, engine, "background-color: #537394;")?;
    if case != "css" { root.get_style_context()?.add_class("default-decoration")?; }
    let row = WidgetBox::new(Horizontal, 0);
    if matches!(case, "move" | "clear") {
        row.widget().set_margin_start(10);
        row.widget().set_margin_top(8);
    }
    let child = Paned::horizontal();
    let w = child.widget();
    let color = match case {
        "transparent" => "background-color: transparent;",
        "rounded" => "background-color: #db8744; border-radius: 15px;",
        "css-alpha" => "background-color: #db8744; opacity: 0.5;",
        "margin" => "background-color: #db8744; margin: 6px;",
        _ => "background-color: #db8744;",
    };
    style(&w, engine, color)?;
    if case == "opacity" { w.set_opacity(0.5); }
    if case == "custom" { w.connect_draw(|_| true)?; }
    let id = row.pack_start(OwnedWidget::new(child), true, true, 0)?;
    let overlay = Paned::horizontal();
    if matches!(case, "overlap" | "partial-overlap") {
        style(&overlay.widget(), engine, "background-color: #127891;")?;
        overlay.widget().set_opacity(0.5);
        row.pack_start(OwnedWidget::new(overlay.clone()), true, true, 0)?;
    }
    let outer = Paned::horizontal();
    if case == "nested" {
        style(&outer.widget(), engine, "background-color: #149373;")?;
        outer.add_first(OwnedWidget::new(row.clone()))?;
        win.set_child(Some(&OwnedWidget::new(outer.clone())))?;
    } else {
        win.set_child(Some(&OwnedWidget::new(row.clone())))?;
    }
    let dims = PixelDimensions::new(240, 128)?;
    let bounds = GdkRectangle { x: 0, y: 0, width: 240, height: 128 };
    root.show_all()?;
    root.size_allocate(bounds)?;
    for widget in [&root, &row.widget(), &w, &outer.widget(), &overlay.widget()] {
        if widget.is_visible() { widget.set_mapped(true)?; }
    }
    // Deliberately place the row edge-to-edge, including the chrome inset.
    if case != "move" && case != "clear" {
        row.widget().size_allocate(bounds)?;
        w.size_allocate(bounds)?;
    }
    if matches!(case, "overlap" | "partial-overlap") {
        overlay.widget().size_allocate(GdkRectangle { x: 112, width: 90, ..bounds })?;
    }
    if case == "partial-overlap" { w.size_allocate(GdkRectangle { width: 120, ..bounds })?; }
    if case == "inset" { row.widget().set_clip(GdkRectangle { x: 2, width: 236, ..bounds })?; }
    if case == "clipped" { w.set_clip(GdkRectangle { width: 110, ..bounds })?; }
    let clip = match case {
        "full" | "css" => dims.bounds(),
        "width" | "inset" => PixelRect::new(0, 48, 240, 10)?,
        "height" => PixelRect::new(62, 0, 10, 128)?,
        "rounded" | "margin" => PixelRect::new(0, 0, 22, 20)?,
        _ => PixelRect::new(100, 50, 30, 20)?,
    };
    let render = |area| -> std::result::Result<_, Box<dyn std::error::Error>> {
        let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::BLACK)?));
        root.draw_checked(&WidgetDrawContext::new(pixels.clone(), area).with_direct_surface(true))?;
        Ok(pixels)
    };
    if case == "move" || case == "clear" {
        let pixels = render(dims.bounds())?;
        let clock = GdkFrameClock::new();
        root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels.clone(), dims.bounds())))?;
        let mut time = 0;
        let mut settle = || -> Result {
            for _ in 0..30 {
                time = time.max(clock.get_frame_time()?) + 20_000;
                if !clock.drive_at(time)? { return Ok(()); }
                if let Some(e) = root.take_frame_class_error() { return Err(e.into()); }
                if let Some(e) = root.take_frame_error() { return Err(e.into()); }
            }
            panic!("frame clock did not settle");
        };
        settle()?;
        let tile = GdkRectangle { x: 20, y: 40, width: 36, height: 20 };
        w.size_allocate(tile)?;
        settle()?;
        let before = pixels.borrow().pixel(30, 50);
        #[cfg(feature = "render-diagnostics")]
        widget::RenderCounts::take();
        if case == "move" {
            w.size_allocate(GdkRectangle { x: 130, ..tile })?;
        } else {
            row.remove(id)?;
        }
        settle()?;
        #[cfg(feature = "render-diagnostics")]
        {
            let c = widget::RenderCounts::take();
            println!("RD05 {case} {c:?}");
            let area = if case == "move" { 1440 } else { 720 };
            assert_eq!((c.offscreen_paints, c.damaged_pixels), (1, area));
        }
        assert_ne!(before, pixels.borrow().pixel(30, 50), "{case} left old pixels");
        let full = render(dims.bounds())?;
        assert!(pixels.borrow().pixels() == full.borrow().pixels(), "{case} differs from full");
        root.destroy();
        return Ok(());
    }
    #[cfg(feature = "render-diagnostics")]
    widget::RenderCounts::take();
    let partial = render(clip)?;
    #[cfg(feature = "render-diagnostics")]
    {
        let c = widget::RenderCounts::take();
        println!("RD05 {case} window={} paned={}", c.window_backgrounds, c.paned_backgrounds);
        let covered = matches!(case, "opaque" | "full" | "width" | "height" | "css" | "nested" | "overlap");
        assert_eq!(c.window_backgrounds, u64::from(!covered), "{case}");
        let panes = match case {
            "custom" | "transparent" => 0,
            "overlap" | "partial-overlap" => 2,
            _ => 1,
        };
        assert_eq!(c.paned_backgrounds, panes, "{case}");
    }
    // Unhandled draw hooks disable opaque coverage without changing the pixels.
    row.widget().connect_draw(|_| false)?;
    outer.widget().connect_draw(|_| false)?;
    let full = render(dims.bounds())?;
    for y in clip.y()..clip.bottom() {
        for x in clip.x()..clip.right() {
            assert_eq!(partial.borrow().pixel(x as u32, y as u32), full.borrow().pixel(x as u32, y as u32), "{case} at {x},{y}");
        }
    }
    root.destroy();
    Ok(())
}

#[test]
fn covered_and_exposed_backgrounds() -> Result {
    for theme in [Theme::light(), Theme::dark()] {
        theme::set_theme(theme.clone());
        let engine = StyleEngine::new(theme);
        for case in ["opaque", "full", "width", "height", "css", "nested", "transparent",
                     "opacity", "css-alpha", "rounded", "margin", "custom", "clipped",
                     "inset", "overlap", "partial-overlap", "move", "clear"] {
            check(case, &engine)?;
        }
    }
    Ok(())
}

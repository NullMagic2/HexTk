//! Both classic themes, the shared combo layout and model-driven repaints.
use hex_toolkit::{
    box_layout::BoxOrientation,
    color::RgbProfile,
    gdk_desktop::{GdkDisplay, GdkScreen},
    image::ImagePixels,
    png::encode_png_rgba,
    scaling::ScaleFactor,
    theme::{StyleEngine, Theme, set_theme},
    widget_layout::WidgetMargins,
    *,
};
use std::{any::TypeId, cell::RefCell, rc::Rc, sync::Arc, time::Instant};

type Result = std::result::Result<(), Box<dyn std::error::Error>>;

fn text(value: &str) -> ColumnValue {
    ColumnValue::String(Some(value.into()))
}

#[test]
fn row_presentations() -> Result {
    let photo = Arc::new(ImagePixels::from_png(
        include_bytes!("../examples/assets/lake-trail.png"),
        png::PngDecodeOptions::pixbuf(),
    )?);
    let screen = GdkScreen::new(&GdkDisplay::new(":99")?, 0, ":99.0")?;
    for (slug, theme) in [("light", Theme::light()), ("dark", Theme::dark())] {
        set_theme(theme.clone());
        let folders = ColumnListStore::new(&[ColumnType::String, ColumnType::String])?;
        folders.insert_with_values(-1, &[(0, text("Pictures")), (1, text("folder-pictures"))])?;
        folders.insert_with_values(-1, &[(0, text("Documents")), (1, text("folder-documents"))])?;
        let compact = CellView::compact(folders.model(), 0, 1)?;
        let combo = ComboBox::new_with_area(compact.area())?;
        combo.set_model(Some(folders.model().clone()))?;
        combo.set_active(Some(0))?;
        let files = ColumnListStore::new(&[
            ColumnType::String,
            ColumnType::String,
            ColumnType::Object(Some(TypeId::of::<Arc<ImagePixels>>())),
            ColumnType::String,
        ])?;
        files.insert_with_values(
            -1,
            &[
                (0, text("Lake trail.png")),
                (1, text("Pictures / Landscapes")),
                (2, ColumnValue::object(photo.clone())),
                (3, text("2.4 MB")),
            ],
        )?;
        let detail = CellView::detailed(files.model(), 0, 1, 2, Some(3))?;
        detail.set_selected(true)?;
        let win = Window::new();
        win.install_base_header_bar(Some("CellView"), true)?;
        let body = WidgetBox::new(BoxOrientation::Vertical, 12);
        body.widget().set_margins(WidgetMargins { left: 18, right: 18, top: 14, bottom: 18 });
        for (title, child) in [
            ("Compact", OwnedWidget::new(compact.clone())),
            ("With details", OwnedWidget::new(detail.clone())),
            ("In a combo box", OwnedWidget::new(combo.clone())),
        ] {
            body.pack_start(OwnedWidget::new(SectionHeading::new(title)), false, true, 0)?;
            body.pack_start(child, false, true, 0)?;
        }
        win.set_child(Some(&OwnedWidget::new(body)))?;
        let styles = win.environment().style_environment();
        let engine = StyleEngine::new(theme);
        engine.bind_screen(&styles, &screen);
        let mut stack = vec![OwnedWidget::new(win.clone())];
        let mut widgets = Vec::new();
        while let Some(obj) = stack.pop() {
            obj.widget_state().get_style_context()?.set_screen(Some(&screen), Some(&styles));
            widgets.push(obj.widget_state());
            stack.extend(obj.all_children()?);
        }
        win.widget().show_all()?;
        let render = || win.render_offscreen_surface(416, 310, ScaleFactor::default());
        let frame = render()?;
        let surface =
            Rc::new(RefCell::new(surface::CpuSurface::new(frame.dimensions(), surface::RgbaPixel::WHITE)?));
        if let Ok(out) = std::env::var("HEXTK_CAPTURE_CELL_DIR") {
            let png = encode_png_rgba(frame.dimensions(), frame.pixels(), RgbProfile::Srgb, Default::default())?;
            std::fs::write(format!("{out}/cell-{slug}.png"), png.bytes())?;
            for w in [compact.widget(), detail.widget(), combo.widget()] {
                let a = w.allocation();
                let bounds = geometry::PixelRect::new(a.x.into(), a.y.into(), a.width as u32, a.height as u32)?;
                let ctx = widget::WidgetDrawContext::new(surface.clone(), bounds);
                let start = Instant::now();
                for _ in 0..5 {
                    w.draw_checked(&ctx)?;
                }
                eprintln!("{slug} {a:?} {:?}", start.elapsed() / 5);
                assert!(w.allocation().height >= 24);
            }
            let start = Instant::now();
            for _ in 0..3 {
                render()?;
            }
            eprintln!("{slug} full render {:?}", start.elapsed() / 3);
        }
        let root = win.widget();
        let clock = GdkFrameClock::new();
        let clips = Rc::new(RefCell::new(Vec::new()));
        let seen = clips.clone();
        root.connect_draw(move |d| {
            seen.borrow_mut().push(d.context.clip);
            false
        })?;
        let dims = frame.dimensions();
        root.attach_frame_clock(&clock, Some(widget::WidgetDrawContext::new(surface.clone(), dims.bounds())))?;
        for w in widgets {
            if w.is_visible() && w.is_child_visible() {
                w.set_mapped(true)?;
            }
        }
        root.queue_draw()?;
        let epoch = clock.get_frame_time()? + 1_000_000;
        clock.drive_at(epoch)?;
        clips.take();
        #[cfg(feature = "render-diagnostics")]
        widget::RenderCounts::take();
        let start = Instant::now();
        for step in 1..=5 {
            clock.drive_at(epoch + step * 1_000_000)?;
        }
        let updates = clips.take();
        eprintln!("Tide in {:?} {updates:?}", start.elapsed());
        let a = detail.widget().allocation();
        assert!(!updates.is_empty());
        #[cfg(feature = "render-diagnostics")]
        {
            let counts = widget::RenderCounts::take();
            assert_eq!((counts.measures, counts.allocations), (0, 0), "{counts:?}");
            assert_eq!(counts.damaged_pixels, updates.len() as u64 * (a.width * a.height) as u64);
        }
        assert!(updates.iter().all(|c| c.x() == i64::from(a.x)
            && c.y() == i64::from(a.y)
            && c.width() == a.width as u32
            && c.height() == a.height as u32));
        detail.set_selected(false)?;
        clock.drive_at(epoch + 6_000_000)?;
        clock.drive_at(epoch + 7_000_000)?;
        clips.take();
        detail.set_selected(false)?;
        clock.drive_at(epoch + 8_000_000)?;
        assert!(clips.take().is_empty());
        let before = surface.borrow().pixels().to_vec();
        combo.set_active(Some(1))?;
        clock.drive_at(epoch + 9_000_000)?;
        let partial = surface.borrow().pixels().to_vec();
        assert!(before != partial, "the closed combo should reflect its active row");
        root.queue_draw()?;
        clock.drive_at(epoch + 10_000_000)?;
        // Compare the whole content region, excluding translucent window edges.
        let stride = dims.width() as usize;
        let content = a.x as usize..(a.x + a.width) as usize;
        let full = surface.borrow();
        for (updated, reference) in partial.chunks_exact(stride).zip(full.pixels().chunks_exact(stride)) {
            assert!(
                updated[content.clone()] == reference[content.clone()],
                "partial updates must match full rendering"
            );
        }
        drop(full);
        root.detach_frame_clock();
        assert_eq!(combo.popup_menu()?.shell().items().len(), 2);
    }
    Ok(())
}

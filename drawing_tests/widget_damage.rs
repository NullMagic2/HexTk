//! Exercise the frame scheduler for real widget trees. The sibling and frame
//! probes observe draws without consuming them or supplying the damage region.
use hex_toolkit::{
    *, about_dialog::AboutDialog, accelerator::{AcceleratorPolicy, ShortcutsGroup, ShortcutsSection, ShortcutsShortcut}, box_layout::BoxOrientation::Horizontal,
    geometry::{GdkRectangle, PixelDimensions}, grid::Grid, surface::{CpuSurface, RgbaPixel},
    theme::{Theme, StyleEngine}, widget::{WidgetDrawContext, WidgetStateFlags},
    file_chooser::FileChooserAction, file_filter::FilterMimeDatabase,
    scrolled_window::ScrolledWindow, system_fonts::default_font_map,
};
use std::{cell::RefCell, rc::Rc};

type Result = std::result::Result<(), Box<dyn std::error::Error>>;
const STYLE_PROVIDER_PRIORITY_USER: u32 = 800;

fn map_visible(obj: &OwnedWidget) -> Result {
    let w = obj.widget_state();
    if w.is_visible() && w.is_child_visible() {
        w.set_mapped(true)?;
        for child in obj.all_children()? { map_visible(&child)?; }
    }
    Ok(())
}

fn frame_driver<'a>(clock: &'a GdkFrameClock, root: &'a WidgetState) -> impl FnMut() -> Result + 'a {
    let mut time = 0;
    move || {
        for _ in 0..30 {
            time = time.max(clock.get_frame_time()?) + 20_000;
            if !clock.drive_at(time)? { return Ok(()); }
            if let Some(e) = root.take_frame_class_error() { return Err(e.into()); }
            if let Some(e) = root.take_frame_error() { return Err(e.into()); }
        }
        panic!("frame clock did not settle");
    }
}

// Keep setup and the forced reference render out of the sample.
fn reset_counts() {
    #[cfg(feature = "render-diagnostics")]
    widget::RenderCounts::take();
}

fn check_local_paint(max_frames: u64) {
    #[cfg(not(feature = "render-diagnostics"))]
    let _ = max_frames;
    #[cfg(feature = "render-diagnostics")]
    {
        let counts = widget::RenderCounts::take();
        assert!((1..=max_frames).contains(&counts.offscreen_paints), "{counts:?}");
        // Style validation can request the layout phase without running layout.
        assert_eq!((counts.measures, counts.allocations), (0, 0), "{counts:?}");
    }
}

fn check_idle() {
    #[cfg(feature = "render-diagnostics")]
    assert_eq!(widget::RenderCounts::take(), widget::RenderCounts::default());
}

fn compare_full(root: &WidgetState, pixels: &RefCell<CpuSurface>, settle: &mut impl FnMut() -> Result) -> Result {
    let partial = pixels.borrow().pixels().to_vec();
    root.queue_draw()?;
    settle()?;
    let image = pixels.borrow();
    if let Some(i) = partial.iter().zip(image.pixels()).position(|(a, b)| a != b) {
        panic!("partial paint differs from full paint at pixel {i}");
    }
    Ok(())
}

fn exercise(name: &str, subject: OwnedWidget) -> Result {
    // Leave room for controls with a focus outline beyond their allocation.
    let host = WidgetBox::new(Horizontal, 24);
    host.set_homogeneous(true)?;
    let root = host.widget();
    let control = subject.widget_state();
    // Restore the same backdrop on partial and reference paints.
    root.connect_draw(|e| {
        e.context.fill(e.context.clip, RgbaPixel::WHITE).unwrap();
        false
    })?;
    let unrelated = Label::new("Unrelated");
    host.add(subject.clone())?;
    host.add(OwnedWidget::new(unrelated.clone()))?;
    let style = StyleEngine::new(Theme::light());
    style.bind_context(&control.get_style_context()?);
    root.show()?;
    unrelated.widget().show()?;
    let (width, height) = if subject.downcast_ref::<ColorFan>().is_some()
        || subject.downcast_ref::<ColorEditor>().is_some()
    {
        control.show_all()?;
        (1200, 560)
    } else {
        control.show()?;
        (800, 240)
    };
    map_visible(&OwnedWidget::new(host.clone()))?;
    let dims = PixelDimensions::new(width, height)?;
    root.size_allocate(GdkRectangle { x: 0, y: 0, width: width as i32, height: height as i32 })?;
    let rect = control.allocation();
    assert!(rect.width > 1 && rect.height > 1, "{name} empty fixture {rect:?}");
    let log = Rc::new(RefCell::new(Vec::new()));
    for (kind, widget) in [("root", &root), ("target", &control), ("sibling", unrelated.widget())] {
        let log = log.clone();
        widget.connect_draw(move |e| {
            log.borrow_mut().push((kind, e.context.clip));
            false
        })?;
    }
    let clock = GdkFrameClock::new();
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels.clone(), dims.bounds())))?;
    let mut settle = frame_driver(&clock, &root);
    root.queue_draw()?;
    settle()?;
    let initial = log.take();
    assert!(initial.iter().any(|(k, _)| *k == "sibling"), "{name} missing sibling {initial:?} {:?} {:?}", root.allocation(), unrelated.widget().allocation());
    if let Some(view) = subject.downcast_ref::<CellView>() {
        let model = view.get_model().unwrap();
        let mut active = ColumnIter::invalid();
        assert!(model.get_iter_first(&mut active)?);
        let mut other = active;
        assert!(model.iter_next(&mut other)?);
        reset_counts();
        model.set_value(&other, 0, ColumnValue::String(Some("Downloads".into())))?;
        view.set_displayed_row(Some(&model.get_path(&active)?))?;
        view.set_model(Some(&model))?;
        view.set_background_rgba(None)?;
        view.set_render_context(None)?;
        settle()?;
        check_idle();
        assert!(log.take().is_empty(), "unrelated or unchanged row redrew");
        let before = pixels.borrow().pixels().to_vec();
        model.set_value(&active, 0, ColumnValue::String(Some("New".into())))?;
        settle()?;
        let changed = log.take();
        assert_eq!(changed.iter().filter(|(kind, _)| *kind == "target").count(), 1, "{changed:?}");
        assert!(changed.iter().all(|(kind, _)| *kind != "sibling"), "{changed:?}");
        assert!(before != pixels.borrow().pixels());
        compare_full(&root, &pixels, &mut settle)?;
        log.take();
    }
    if let Some(bar) = subject.downcast_ref::<LevelBar>() {
        use box_layout::BoxOrientation::Vertical;
        bar.set_value(0.5)?;
        settle()?;
        let sample = |x: usize| pixels.borrow().pixels()[120 * 800 + x];
        let light = sample(300);
        style.set_variant(theme::ThemeVariant::Dark);
        settle()?;
        assert!(sample(300).red < light.red);
        style.set_accent(theme::AccentColor::TEAL);
        settle()?;
        assert!(sample(75).green.abs_diff(sample(75).blue) < 20, "{:?}", sample(75));
        bar.set_min_value(2.)?;
        bar.set_max_value(12.)?;
        bar.add_offset_value(Some("peak"), 11.)?;
        bar.set_offset_color("peak", Some(theme::AccentColor::TEAL))?;
        for orientation in [Horizontal, Vertical] {
            bar.set_orientation(orientation)?;
            for mode in [LevelBarMode::Continuous, LevelBarMode::Discrete] {
                bar.set_mode(mode)?;
                for inverted in [false, true] {
                    bar.set_inverted(inverted)?;
                    bar.set_value(2.)?;
                    settle()?;
                    log.take();
                    for value in [2.3, 2.4, 7., 8., 11., 11.5, 12., 11.6, 6., 2.] {
                        let before = pixels.borrow().pixels().to_vec();
                        bar.set_value(value)?;
                        settle()?;
                        let updates = log.take();
                        let clips: Vec<_> = updates.iter().filter(|(k, _)| *k == "root").collect();
                        assert!(updates.iter().all(|(k, _)| *k != "sibling"), "{updates:?}");
                        assert!(clips.len() <= 1, "{updates:?}");
                        if value == 8. {
                            assert_eq!(clips.len(), 1);
                            let clip = clips[0].1;
                            let (length, thickness) = if orientation == Horizontal {
                                (clip.width(), clip.height())
                            } else { (clip.height(), clip.width()) };
                            assert!(length <= 48 && thickness <= 15, "{clip:?}");
                            assert!(pixels.borrow().pixels() != before);
                        }
                        let partial = pixels.borrow().pixels().to_vec();
                        root.queue_draw()?;
                        settle()?;
                        log.take();
                        assert!(partial == pixels.borrow().pixels(), "stale pixels at {orientation:?} {mode:?} inverted={inverted} level {value}");
                        bar.set_value(value)?;
                        if value == 8. { bar.set_value(value + 0.00001)?; }
                        settle()?;
                        assert!(log.take().is_empty(), "unchanged meter repainted at {value}");
                    }
                }
            }
        }
    }
    if let Some(label) = subject.downcast_ref::<ShortcutLabel>() {
        for style in [AcceleratorLabelStyle::Segmented, AcceleratorLabelStyle::AccentKey] {
            label.set_style(style)?;
            settle()?;
            log.take();
            let before = pixels.borrow().pixels().to_vec();
            let accent = (style == AcceleratorLabelStyle::Segmented).then_some(theme::AccentColor::TEAL);
            label.set_key_accent(accent)?;
            settle()?;
            let paints = log.take();
            let clips: Vec<_> = paints.iter().filter(|(k, _)| *k == "root").collect();
            assert_eq!(clips.len(), 1, "{paints:?}");
            assert!(clips[0].1.height() <= 21 && clips[0].1.width() <= 140, "{paints:?}");
            assert!(paints.iter().all(|(k, _)| *k != "sibling"));
            assert!(pixels.borrow().pixels() != before);
            label.set_accelerator(Some("<Control><Shift>s"))?;
            label.set_style(style)?;
            label.set_key_accent(accent)?;
            settle()?;
            assert!(log.take().is_empty());
        }
    }
    if let Some(label) = subject.downcast_ref::<AcceleratorLabel>() {
        let shortcut = AcceleratorPolicy::default().parse("<Control><Shift>s")?;
        let handler = label.connect_changed(|name| assert_ne!(*name, "accel", "unchanged shortcut"));
        for style in [AcceleratorLabelStyle::Segmented, AcceleratorLabelStyle::AccentKey] {
            label.set_style(style)?;
            settle()?;
            log.take();
            for color in [Some(theme::AccentColor::TEAL), None] {
                label.set_key_accent(color)?;
                settle()?;
                let changes = log.take();
                let clips: Vec<_> = changes.iter().filter(|(kind, _)| *kind == "root").collect();
                assert_eq!(clips.len(), 1, "{changes:?}");
                assert!(clips[0].1.width() < 140 && clips[0].1.height() <= 21, "{changes:?}");
                assert!(changes.iter().all(|(kind, _)| *kind != "sibling"));
                label.set_key_accent(color)?;
                label.set_style(style)?;
                label.set_accel(shortcut)?;
                label.refetch()?;
                settle()?;
                assert!(log.take().is_empty());
            }
        }
        label.disconnect_changed(handler);
    }
    if let Some(b) = subject.downcast_ref::<FontButton>() {
        for _ in 0..10 {
            b.set_font_name("Noto Serif Bold 16")?;
            b.set_font_name("Noto Serif Italic 8")?;
        }
        settle()?;
        let changed = log.take();
        // Separate clips for preview, family and size are cheaper than repainting the whole button.
        let clips: Vec<_> = changed.iter().filter(|(k, _)| *k == "root").map(|(_, r)| *r).collect();
        assert!((1..=3).contains(&clips.len()), "{changed:?}");
        for (i, r) in clips.iter().enumerate() {
            assert!(r.right() <= i64::from(unrelated.widget().allocation().x));
            assert!(clips[..i].iter().all(|other| r.intersection(*other).is_none()), "{changed:?}");
        }
        assert!(!changed.iter().any(|(k, _)| *k == "sibling"));
        b.set_font_name("Noto Serif Italic 8")?;
        settle()?;
        assert!(log.take().is_empty(), "unchanged font redrew the button");
        let preview = b.preview_label();
        let attrs = preview.attributes();
        b.set_font_name("Noto Serif Italic 9")?;
        settle()?;
        assert_eq!(preview.attributes(), attrs);
        let changed = log.take();
        assert!(!changed.is_empty());
        assert!(!changed.iter().any(|(k, _)| *k == "sibling"));
    }
    if let Some(sw) = subject.downcast_ref::<ColorSwatch>() {
        let blue = GdkRgba::parse("#0879f7")?;
        sw.set_use_alpha(false)?;
        sw.set_shape(SwatchShape::Square)?;
        sw.set_rgba(blue)?;
        sw.set_selected(true)?;
        settle()?;
        let changed = log.take();
        let clips: Vec<_> = changed.iter().filter(|(k, _)| *k == "root").collect();
        assert_eq!(clips.len(), 1, "{changed:?}");
        assert!(clips[0].1.width() <= 52 && clips[0].1.height() <= 52);
        assert!(!changed.iter().any(|(k, _)| *k == "sibling"));
        let partial = pixels.borrow().pixels().to_vec();
        root.queue_draw()?;
        settle()?;
        assert!(partial == pixels.borrow().pixels(), "stale swatch pixels");
        log.take();
        sw.set_rgba(GdkRgba { alpha: 0.5, ..blue })?;
        sw.set_selected(true)?;
        sw.set_shape(SwatchShape::Square)?;
        settle()?;
        assert!(log.take().is_empty());
        sw.set_selected(false)?;
        settle()?;
        log.take();
    }
    if let Some(square) = subject.downcast_ref::<ColorButton>() && square.variant() == ColorButtonVariant::Square {
        let red = GdkRgba::new(1., 0., 0., 1.);
        square.set_rgba(red)?;
        settle()?;
        log.take();
        let before = pixels.borrow().pixels().to_vec();
        let darker = GdkRgba::new(0.94, 0., 0., 1.);
        square.set_rgba(darker)?;
        settle()?;
        let changed = log.take();
        assert_eq!(changed.iter().filter(|(k, _)| *k == "target").count(), 1);
        assert!(changed.iter().all(|(k, r)| *k != "sibling" && r.width() <= 12 && r.height() <= 14), "{changed:?}");
        let partial = pixels.borrow().pixels().to_vec();
        assert_ne!(before.as_slice(), partial.as_slice(), "marker did not move");
        control.queue_draw()?;
        settle()?;
        assert!(partial == pixels.borrow().pixels(), "partial repaint left a stale marker");
        log.take();
        square.set_rgba(darker)?;
        square.set_rgba(GdkRgba { alpha: 0.5, ..darker })?;
        settle()?;
        assert!(log.take().is_empty(), "invisible color change repainted square");
        for hex in ["#ff8000", "#33ffaa", "#0088ff"] {
            square.set_rgba(GdkRgba::parse(hex)?)?;
        }
        settle()?;
        let hue = log.take();
        assert_eq!(hue.iter().filter(|(k, _)| *k == "target").count(), 1);
        assert!(hue.iter().all(|(k, r)| *k != "sibling" && r.width() <= 72 && r.height() <= 54), "{hue:?}");
    } else if let Some(dial) = subject.downcast_ref::<ColorButton>() {
        let alloc = control.allocation();
        let color = GdkRgba::parse("#3465a4")?;
        dial.set_rgba(GdkRgba::parse("#ff0000")?)?;
        dial.set_rgba(color)?;
        settle()?;
        let changed = log.take();
        assert_eq!(changed.iter().filter(|(k, _)| *k == "target").count(), 1);
        assert!(changed.iter().all(|(k, r)| *k != "sibling" && r.width() <= 54 && r.height() <= 54), "{changed:?}");
        assert_eq!(alloc, control.allocation());
        let center = || pixels.borrow().pixel((alloc.x + alloc.width/2) as u32, (alloc.y + alloc.height/2) as u32).unwrap();
        assert_eq!(center(), ThemeColor::from_hex(0x3465a4).pixel());
        dial.set_rgba(color)?;
        dial.set_rgba(GdkRgba { alpha: 0.25, ..color })?;
        settle()?;
        assert!(log.take().is_empty(), "same color or hidden alpha repainted the button");
        dial.set_use_alpha(true)?;
        settle()?;
        assert_ne!(center(), ThemeColor::from_hex(0x3465a4).pixel());
        assert!(!log.take().iter().any(|(k, _)| *k == "sibling"));
    }
    if let Some(volume) = subject.downcast_ref::<VolumeButton>() {
        volume.set_value(0.4)?;
        settle()?;
        let draws = log.take();
        assert!(draws.iter().any(|(k, _)| *k == "target"), "speaker icon did not refresh");
        assert!(draws.iter().all(|(k, r)| *k != "sibling" && r.right() <= i64::from(unrelated.widget().allocation().x)), "{draws:?}");
        for n in 41..60 { volume.set_value(f64::from(n) / 100.)?; }
        settle()?;
        assert!(log.take().is_empty(), "unchanged speaker icon repainted");
    }
    if let Some(scale) = subject.downcast_ref::<Scale>() {
        let allocations = Rc::new(std::cell::Cell::new(0));
        let count = allocations.clone();
        control.connect_size_allocate(move |_| count.set(count.get() + 1))?;
        for n in 1..=50 { scale.set_value(f64::from(n))?; }
        settle()?;
        let draws = log.take();
        assert_eq!(allocations.get(), 0, "value change reallocated the scale");
        assert_eq!(draws.iter().filter(|(k, _)| *k == "target").count(), 1, "{draws:?}");
        assert!(!draws.iter().any(|(k, _)| *k == "sibling"));
    }
    if let Some(button) = subject.downcast_ref::<ScaleButton>() {
        for value in [10., 40., 40., 100.] {
            button.set_value(value)?;
            settle()?;
            assert!(log.take().is_empty(), "closed scale with a fixed icon repainted");
        }
    }
    if let Some(spin) = subject.downcast_ref::<SpinButton>() {
        spin.set_value(12.)?;
        settle()?;
        let changed = log.take();
        assert!(changed.iter().any(|(k, _)| *k == "target"), "{changed:?}");
        assert!(changed.iter().all(|(k, r)| *k != "sibling" && (*k != "root" || r.right() <= i64::from(unrelated.widget().allocation().x))), "{changed:?}");
    }
    if let Some(bar) = subject.downcast_ref::<ProgressBar>() {
        let sample = || pixels.borrow().pixels()[236 * 800 + 225];
        let before = sample();
        bar.set_fraction(0.75);
        let start = clock.get_frame_time()?;
        assert!(clock.drive_at(start + 40_000)?);
        let changed = log.take();
        assert!(changed.iter().any(|(k, _)| *k == "target"), "{changed:?}");
        assert!(!changed.iter().any(|(k, _)| *k == "sibling"));
        assert_ne!(before, sample());
        // After the value change, only the filled strip should animate.
        let frame = pixels.borrow().pixels().to_vec();
        assert!(clock.drive_at(start + 240_000)?);
        let wave = log.take();
        let a = control.allocation();
        assert!(wave.iter().any(|(k, _)| *k == "target"), "{wave:?}");
        assert!(wave.iter().all(|(k, r)| *k != "sibling" &&
            r.width() <= (a.width * 3 / 4) as u32 && r.height() <= 25), "{wave:?}");
        assert_ne!(frame.as_slice(), pixels.borrow().pixels(), "stationary reflection");
        // One final ripple is allowed to finish. A static meter must go idle.
        clock.drive_at(start + 5_500_000)?;
        assert!(!clock.drive_at(start + 5_600_000)?);
        assert!(log.take().is_empty());
        bar.set_fraction(0.75);
        settle()?;
        assert!(log.take().is_empty());
    }
    for hover in [true, false] {
        // The swatch handles draw before observers run. Check the actual pixels instead.
        let before = subject.downcast_ref::<ColorSwatch>().map(|_| pixels.borrow().pixels().to_vec());
        let update = || if hover {
            control.set_state_flags(WidgetStateFlags::PRELIGHT, false)
        } else {
            control.unset_state_flags(WidgetStateFlags::PRELIGHT)
        };
        reset_counts();
        update()?;
        settle()?;
        // ToggleButton animates brightness for 110 ms at 20 ms per test tick.
        check_local_paint(if subject.downcast_ref::<ToggleButton>().is_some() { 7 } else { 1 });
        let events = log.take();
        if let Some(before) = before {
            assert!(before != pixels.borrow().pixels(), "swatch hover did not change");
            assert!(events.iter().any(|(k, r)| *k == "root" && r.width() <= 52 && r.height() <= 52));
        } else {
            assert!(events.iter().any(|(k, _)| *k == "target"), "{name} missing draw {events:?}");
        }
        assert!(events.iter().all(|(k, r)| *k != "sibling" && (*k != "root" || r.right() <= i64::from(unrelated.widget().allocation().x))), "{name} excess damage {events:?}");
        update()?;
        settle()?;
        check_idle();
        assert!(log.take().is_empty(), "{name} repeated hover");
        compare_full(&root, &pixels, &mut settle)?;
        log.take();
    }
    reset_counts();
    settle()?;
    check_idle();
    assert!(log.take().is_empty(), "{name} idle draw");
    root.destroy();
    Ok(())
}

macro_rules! check {
    ($kind:ident, $expr:expr) => {
        #[test]
        #[allow(non_snake_case)]
        fn $kind() -> Result {
            exercise(stringify!($kind), OwnedWidget::new($expr))
        }
    };
}

check!(ComboBoxModel, ComboBoxModel::new(ListModel::<String>::new())?);
check!(Expander, Expander::new(Some("Details"))?);
check!(Toolbar, Toolbar::new(&ToolEnvironment::new()));
check!(ToolItem, ToolItem::new(&ToolEnvironment::new())?);
check!(ToolButton, ToolButton::new(&ToolEnvironment::new(), None, Some("Open"))?);
check!(MenuToolButton, MenuToolButton::new(&ToolEnvironment::new(), None, Some("Open"))?);
check!(ToggleToolButton, ToggleToolButton::new(&ToolEnvironment::new())?);
check!(SeparatorToolItem, SeparatorToolItem::new(&ToolEnvironment::new())?);
check!(ButtonBox, ButtonBox::new(Horizontal));
check!(Separator, Separator::new(Horizontal));
check!(Container, Container::new(Horizontal));
check!(WidgetBox, WidgetBox::new(Horizontal, 4));
check!(Alignment, Alignment::new(0.5, 0.5, 1., 1.)?);
check!(AspectFrame, AspectFrame::new(Some("View"), Default::default())?);
check!(LayoutCanvas, LayoutCanvas::new(None, None)?);
check!(Viewport, Viewport::new(None, None));
check!(Arrow, Arrow::new(ArrowType::Down, Default::default()));
check!(SquareColorButton, ColorButton::with_variant(ColorButtonVariant::Square)?);
check!(CellView, {
    let store = ColumnListStore::new(&[ColumnType::String, ColumnType::String])?;
    for name in ["Pictures", "Music"] {
        store.insert_with_values(-1, &[(0, ColumnValue::String(Some(name.into()))), (1, ColumnValue::String(Some("folder".into())))])?;
    }
    CellView::compact(store.model(), 0, 1)?
});
check!(StackSwitcher, StackSwitcher::new()?);
check!(StackSidebar, StackSidebar::new()?);
check!(CheckMenuItem, CheckMenuItem::new()?);
check!(SeparatorMenuItem, SeparatorMenuItem::new()?);
check!(ImageMenuItem, ImageMenuItem::new()?);
check!(ActionBar, ActionBar::new()?);
check!(SearchBar, SearchBar::new()?);
check!(InfoBar, InfoBar::new()?);
check!(ScrolledWindow, ScrolledWindow::new()?);

#[test]
fn progress_follows_bound_theme_and_custom_accent() -> Result {
    use hex_toolkit::theme::{AccentColor, ThemeVariant};
    let bar = ProgressBar::new();
    bar.set_fraction(0.5);
    let root = bar.widget();
    let style = StyleEngine::new(Theme::light());
    style.bind_context(&root.get_style_context()?);
    root.show()?;
    root.set_mapped(true)?;
    let dims = PixelDimensions::new(240, 25)?;
    root.size_allocate(GdkRectangle { x: 0, y: 0, width: 240, height: 25 })?;
    let clock = GdkFrameClock::new();
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels.clone(), dims.bounds())))?;
    let mut settle = frame_driver(&clock, &root);
    let fill = || pixels.borrow().pixels()[14 * 240 + 60];
    root.queue_draw()?;
    settle()?;
    let light = fill();
    assert!(light.blue > light.green && light.green > light.red);
    // Switching the bound theme must recolor the existing bar without app intervention.
    style.set_variant(ThemeVariant::Dark);
    settle()?;
    let dark = fill();
    assert!(dark.blue > dark.green && dark.green < light.green, "{light:?} -> {dark:?}");
    style.set_variant(ThemeVariant::Light);
    settle()?;
    assert_eq!(fill(), light);
    style.set_accent(AccentColor::TEAL);
    for variant in [ThemeVariant::Light, ThemeVariant::Dark] {
        style.set_variant(variant);
        settle()?;
        assert_eq!(fill(), AccentColor::TEAL.base().pixel());
    }
    if let Some(e) = bar.take_class_error() { return Err(e.into()); }
    root.destroy();
    Ok(())
}

#[test]
fn progress_vertical_endpoints_and_custom_fill() -> Result {
    use hex_toolkit::css::CssProvider;
    let bar = ProgressBar::new();
    let root = bar.widget();
    let style = StyleEngine::new(Theme::light());
    let context = root.get_style_context()?;
    style.bind_context(&context);
    bar.set_orientation(box_layout::BoxOrientation::Vertical)?;
    bar.set_inverted(true)?;
    root.show()?;
    root.set_mapped(true)?;
    let dims = PixelDimensions::new(25, 200)?;
    root.size_allocate(GdkRectangle { x: 0, y: 0, width: 25, height: 200 })?;
    let clock = GdkFrameClock::new();
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels.clone(), dims.bounds())))?;
    let mut settle = frame_driver(&clock, &root);
    root.queue_draw()?;
    settle()?;
    let sample = |y: usize| pixels.borrow().pixels()[y * 25 + 12];
    let empty = sample(199);
    for end in [0., 1.] {
        bar.set_fraction(0.01);
        assert!(clock.drive_at(clock.get_frame_time()? + 40_000)?);
        assert_ne!(sample(199), empty);
        bar.set_fraction(end);
        settle()?;
        assert_eq!(sample(199) == empty, end == 0.);
    }
    let css = CssProvider::new();
    css.load_from_data("progressbar progress { background-color: #ca3366; }", STYLE_PROVIDER_PRIORITY_USER)?;
    context.add_css_provider(&css, STYLE_PROVIDER_PRIORITY_USER);
    bar.set_fraction(0.5);
    settle()?;
    let custom = RgbaPixel::new(202, 51, 102, 255);
    assert_eq!(sample(150), custom);
    assert_ne!(sample(50), custom);
    let bounds = root.allocation();
    bar.set_inverted(false)?;
    settle()?;
    assert_eq!(root.allocation(), bounds);
    assert_eq!(sample(50), custom);
    assert_ne!(sample(150), custom);
    if let Some(e) = bar.take_class_error() { return Err(e.into()); }
    root.destroy();
    Ok(())
}
check!(Stack, Stack::new());
check!(Revealer, Revealer::new());
check!(HSeparator, HSeparator::new());
check!(VSeparator, VSeparator::new());
check!(Grid, Grid::new());
check!(Fixed, Fixed::new());
check!(FlowBox, FlowBox::new());
check!(FlowBoxChild, FlowBoxChild::new());
check!(Overlay, Overlay::new());
check!(EventBox, EventBox::new());
check!(Image, Image::new());
check!(DrawingArea, DrawingArea::new());
check!(GpuCanvas, GpuCanvas::new());
check!(DmabufSurface, DmabufSurface::new());
check!(Socket, Socket::new());
check!(Misc, Misc::new());
check!(WidgetState, WidgetState::new());
check!(Tooltip, Tooltip::new());
check!(ShortcutsGroup, ShortcutsGroup::new("Files")?);
check!(ShortcutsSection, ShortcutsSection::new(None, "Files")?);
check!(ShortcutsShortcut, ShortcutsShortcut::new(None, "Open", AcceleratorPolicy::default())?);

// Top levels own their surface, so test a small explicit invalidation after
// the initial layout. There is no sibling to attach beside these windows.
fn disable_tide(root: &widget::WidgetState) -> Result {
    // Isolate selection damage from the continuously moving Tide highlight.
    let screen = gdk_desktop::GdkScreen::new(&gdk_desktop::GdkDisplay::new(":99")?, 0, ":99.0")?;
    let settings = hex_toolkit::settings::SettingsRegistry::new().get_for_screen(&screen)?;
    settings.set_property("gtk-enable-animations", hex_toolkit::settings::SettingValue::Boolean(false))?;
    root.set_settings(Some(settings))?;
    Ok(())
}

fn exercise_window(subject: OwnedWidget) -> Result {
    let root = subject.widget_state();
    if subject.downcast_ref::<AppChooserDialog>().is_some() { disable_tide(&root)?; }
    let dims = PixelDimensions::new(800, 560)?;
    root.show_all()?;
    root.size_allocate(GdkRectangle { x: 0, y: 0, width: 800, height: 560 })?;
    map_visible(&subject)?;
    let log = Rc::new(RefCell::new(Vec::new()));
    let seen = log.clone();
    root.connect_draw(move |e| {
        e.context.fill(e.context.clip, RgbaPixel::WHITE).unwrap();
        seen.borrow_mut().push(e.context.clip);
        false
    })?;
    let clock = GdkFrameClock::new();
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels.clone(), dims.bounds())))?;
    let mut settle = frame_driver(&clock, &root);
    root.queue_draw()?;
    settle()?;
    assert!(log.take().contains(&dims.bounds()));
    // A small exposure must repair the damaged backing store exactly once,
    // even when the same region is requested twice before the frame.
    let rect = geometry::PixelRect::new(30, 40, 20, 20)?;
    let original = pixels.borrow().pixels().to_vec();
    pixels.borrow_mut().fill_rect(rect, RgbaPixel::new(255, 0, 255, 255));
    reset_counts();
    for _ in 0..2 { root.queue_draw_area(30, 40, 20, 20)?; }
    settle()?;
    check_local_paint(1);
    assert_eq!(log.take(), [rect]);
    assert!(pixels.borrow().pixels() == original, "exposed pixels were not restored");
    root.set_opacity(root.get_opacity());
    settle()?;
    check_idle();
    assert!(log.take().is_empty());
    root.destroy();
    Ok(())
}

macro_rules! window {
    ($kind:ident, $expr:expr) => {
        #[test]
        #[allow(non_snake_case)]
        fn $kind() -> Result {
            exercise_window(OwnedWidget::new($expr))
        }
    };
}

#[path = "bases.rs"]
mod bases;

window!(OffscreenWindow, OffscreenWindow::new()?);
window!(Plug, Plug::new(&WindowEnvironment::new(), 0)?);

fn recent(context: &MainContext) -> std::result::Result<RecentEnvironment, ToolkitError> {
    let file = std::env::temp_dir().join(format!("hextk-damage-{}.xbel", std::process::id()));
    RecentEnvironment::new(MainLoop::new(context.clone()), None, Some(file))
}

#[test]
fn recent_menu_surface() -> Result {
    let ctx = MainContext::new();
    let env = recent(&ctx)?;
    let menu = ctx.wait_future(RecentChooserMenu::new(&MenuEnvironment::default(), &env, Default::default()), std::time::Duration::from_secs(5))??;
    exercise_window(OwnedWidget::new(menu.menu().toplevel().unwrap()))
}

#[test]
fn progress_pulses_stop_and_restart() -> Result {
    let bar = ProgressBar::new();
    let root = bar.widget();
    root.show()?;
    let clock = GdkFrameClock::new();
    root.attach_frame_clock(&clock, None)?;
    let start = clock.get_frame_time()? + 100_000;
    for t in [start, start + 4_000_000] {
        bar.pulse(t as u64 * 1000)?;
        clock.drive_at(t + 20_000)?;
        let position = bar.snapshot().activity.unwrap().position;
        bar.pulse((t as u64 + 40_000) * 1000)?;
        assert!(clock.drive_at(t + 60_000)?);
        assert_ne!(bar.snapshot().activity.unwrap().position, position);
        clock.drive_at(t + 300_000)?;
        assert!(!clock.drive_at(t + 500_000)?, "inactive pulse kept requesting frames");
    }
    root.destroy();
    Ok(())
}

#[test]
fn chooser_selection_repaints_only_the_changed_swatches() -> Result {
    let chooser = ColorChooser::new()?;
    let root = chooser.widget();
    let dims = PixelDimensions::new(486, 396)?;
    root.show_all()?;
    root.size_allocate(GdkRectangle { x: 0, y: 0, width: 486, height: 396 })?;
    map_visible(&OwnedWidget::new(chooser.clone()))?;
    let log = Rc::new(RefCell::new(Vec::new()));
    let seen = log.clone();
    root.connect_draw(move |e| {
        seen.borrow_mut().push(e.context.clip);
        e.context.fill(e.context.clip, RgbaPixel::WHITE).unwrap();
        false
    })?;
    let clock = GdkFrameClock::new();
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels.clone(), dims.bounds())))?;
    let mut settle = frame_driver(&clock, &root);
    for shape in [SwatchShape::Round, SwatchShape::Square] {
        chooser.set_shape(shape)?;
        chooser.set_rgba(GdkRgba::parse("#0879ed")?)?;
        settle()?;
        log.take();
        let before = pixels.borrow().pixels().to_vec();
        let red = GdkRgba::parse("#ff343e")?;
        chooser.set_rgba(red)?;
        settle()?;
        let clips = log.take();
        assert_eq!(clips.len(), 2, "{clips:?}");
        assert!(clips.iter().all(|r| r.width() <= 52 && r.height() <= 52), "{clips:?}");
        let partial = pixels.borrow().pixels().to_vec();
        assert!(before != partial, "selection did not move");
        root.queue_draw()?;
        settle()?;
        assert!(partial == pixels.borrow().pixels(), "stale swatch after partial draw");
        log.take();
        #[cfg(feature = "render-diagnostics")]
        widget::RenderCounts::take();
        chooser.set_rgba(red)?;
        chooser.set_shape(shape)?;
        settle()?;
        assert!(log.take().is_empty());
        #[cfg(feature = "render-diagnostics")]
        assert_eq!(widget::RenderCounts::take(), widget::RenderCounts::default());
    }
    root.destroy();
    Ok(())
}

#[test]
fn level_bar_geometry_and_css() -> Result {
    use box_layout::BoxOrientation::Vertical;
    let bar = LevelBar::new_for_interval(4., 8.)?;
    let widget = bar.widget();
    widget.show()?;
    widget.set_mapped(true)?;
    let render = |width, height| -> std::result::Result<_, Box<dyn std::error::Error>> {
        let dims = PixelDimensions::new(width, height)?;
        widget.size_allocate(GdkRectangle { x:0, y:0, width:width as i32, height:height as i32 })?;
        let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
        widget.draw_checked(&WidgetDrawContext::new(pixels.clone(), dims.bounds()))?;
        Ok(pixels.borrow().pixels().to_vec())
    };
    let blue = |p:RgbaPixel| p.blue.saturating_sub(p.red) > 100;
    bar.set_value(6.)?;
    let h = render(100, 15)?;
    assert!(blue(h[700 + 25]) && !blue(h[700 + 75]));
    bar.set_direction(widget_layout::WidgetLayoutDirection::RightToLeft)?;
    let rtl = render(100, 15)?;
    assert!(!blue(rtl[700 + 25]) && blue(rtl[700 + 75]));
    bar.set_orientation(Vertical)?;
    bar.set_inverted(true)?;
    let v = render(15, 100)?;
    assert!(!blue(v[25*15 + 7]) && blue(v[75*15 + 7]));
    bar.set_mode(LevelBarMode::Discrete)?;
    bar.set_max_value(1_000_004.)?;
    bar.set_value(500_004.)?;
    let dense = render(15, 50)?;
    assert!(!blue(dense[12*15 + 7]) && blue(dense[38*15 + 7]));
    bar.set_max_value(8.)?;
    bar.set_value(6.)?;
    let provider = css::CssProvider::new();
    provider.load_from_data("levelbar trough block.filled { background-color: #ff0000; }", 800)?;
    widget.get_style_context()?.add_css_provider(&provider, 800);
    let styled = render(15, 100)?;
    assert_eq!(styled[87*15+7], theme::ThemeColor::from_hex(0xff0000).pixel());
    widget.destroy();
    Ok(())
}

#[test]
fn spinner_animates_only_its_square_and_releases_clock() -> Result {
    let host = Fixed::new();
    let root = host.widget();
    let spinner = Spinner::new();
    spinner.widget().set_size_request(100, 28);
    spinner.start()?;
    host.put(&OwnedWidget::new(spinner.clone()), 12, 10)?;
    let sibling = Label::new("Loading files…");
    host.put(&OwnedWidget::new(sibling.clone()), 120, 10)?;
    let dims = PixelDimensions::new(360, 80)?;
    root.show_all()?;
    map_visible(&OwnedWidget::new(host.clone()))?;
    root.size_allocate(GdkRectangle { x: 0, y: 0, width: 360, height: 80 })?;
    let clips = Rc::new(RefCell::new(Vec::new()));
    let seen = clips.clone();
    root.connect_draw(move |e| {
        seen.borrow_mut().push(e.context.clip);
        e.context.fill(e.context.clip, RgbaPixel::WHITE).unwrap();
        false
    })?;
    let siblings = Rc::new(std::cell::Cell::new(0));
    let count = siblings.clone();
    sibling.widget().connect_draw(move |_| { count.set(count.get() + 1); false })?;
    let clock = GdkFrameClock::new();
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels.clone(), dims.bounds())))?;
    root.queue_draw()?;
    let mut time = clock.get_frame_time()?;
    let mut step = || {
        time += 16_667;
        clock.drive_at(time)
    };
    for _ in 0..4 { assert!(step()?); }
    assert!(siblings.replace(0) > 0);
    clips.take();
    let before = pixels.borrow().pixels().to_vec();
    for _ in 0..60 { assert!(step()?); }
    let damage = clips.take();
    assert_eq!(damage.len(), 60);
    assert!(damage.iter().all(|r| (r.x(), r.y(), r.width(), r.height()) == (48,10,28,28)), "{damage:?}");
    assert_eq!(siblings.get(), 0);
    assert!(pixels.borrow().pixels() != before);
    spinner.set_animations_enabled(false)?;
    for _ in 0..3 { step()?; }
    clips.take();
    assert!(!step()?);
    assert!(clips.take().is_empty());
    spinner.set_animations_enabled(true)?;
    for _ in 0..3 { assert!(step()?); }
    spinner.widget().set_mapped(false)?;
    for _ in 0..3 { step()?; }
    assert!(!step()?);
    spinner.widget().set_mapped(true)?;
    for _ in 0..3 { assert!(step()?); }
    spinner.stop()?;
    for _ in 0..3 { step()?; }
    assert!(!step()?);
    assert_eq!(pixels.borrow().pixels()[24 * 360 + 62], RgbaPixel::WHITE);
    root.destroy();
    Ok(())
}

#[test]
fn spinner_shares_one_device_image_until_time_or_theme_changes() -> Result {
    use hex_toolkit::gpu::{GpuDrawList, GpuDrawOp, QuadPixels};
    use std::sync::Arc;
    let spinner = Spinner::new();
    let w = spinner.widget();
    let engine = StyleEngine::new(Theme::light());
    engine.bind_context(&w.get_style_context()?);
    w.show()?;
    w.size_allocate(GdkRectangle { x: 0, y: 0, width: 216, height: 216 })?;
    let dims = PixelDimensions::new(432, 432)?;
    let target = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::TRANSPARENT)?));
    let render = || -> std::result::Result<_, Box<dyn std::error::Error>> {
        let gpu = Rc::new(RefCell::new(GpuDrawList::new(432, 432, dims.bounds())));
        let ctx = WidgetDrawContext::new(target.clone(), PixelDimensions::new(216, 216)?.bounds())
            .with_scale(scaling::ScaleFactor::new(2, 1)?)?.with_direct_surface(true).with_gpu_list(gpu.clone());
        w.draw_checked(&ctx)?;
        let list = gpu.borrow();
        let [GpuDrawOp::ImageQuad { pixels: QuadPixels::Shared { image, .. }, .. }] = list.ops.as_slice()
            else { panic!("expected one shared spinner texture") };
        Ok(image.clone())
    };
    spinner.start()?;
    let id = spinner.animation_id().unwrap();
    spinner.advance_frame(id, 0)?;
    let light = render()?;
    assert_eq!(light.dimensions(), dims);
    assert_eq!(light.surface().pixels()[0].alpha, 0);
    assert!(Arc::ptr_eq(&light, &render()?));
    spinner.advance_frame(id, DEFAULT_SPINNER_PERIOD_NS)?;
    let later = render()?;
    assert!(later.surface().pixels() != light.surface().pixels(), "water reset at the clock boundary");
    engine.set_variant(theme::ThemeVariant::Dark);
    let dark = render()?;
    assert!(dark.surface().pixels() != later.surface().pixels());
    assert!(Arc::ptr_eq(&dark, &render()?));
    w.destroy();
    Ok(())
}

#[test]
fn headerbar_hover_is_local_and_repeating_variant_is_idle() -> Result {
    let bar = HeaderBar::new()?;
    bar.set_title(Some("Field notes"))?;
    let action = Button::new("New");
    let other = Button::new("Find");
    bar.pack_start(&OwnedWidget::new(action.clone()))?;
    bar.pack_end(&OwnedWidget::new(other.clone()))?;
    let root = bar.widget();
    let engine = StyleEngine::new(Theme::light());
    for w in [&root, &action.widget(), &other.widget()] {
        engine.bind_context(&w.get_style_context()?);
    }
    let dims = PixelDimensions::new(560, 48)?;
    root.show_all()?;
    root.size_allocate(GdkRectangle { x: 0, y: 0, width: 560, height: 48 })?;
    map_visible(&OwnedWidget::new(bar.clone()))?;
    let log = Rc::new(RefCell::new(Vec::new()));
    let seen = log.clone();
    root.connect_draw(move |e| {
        seen.borrow_mut().push(e.context.clip);
        false
    })?;
    let clock = GdkFrameClock::new();
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels.clone(), dims.bounds())))?;
    let mut settle = frame_driver(&clock, &root);
    root.queue_draw()?;
    settle()?;
    log.take();
    let before = pixels.borrow().pixels().to_vec();
    let rect = action.widget().allocation();
    for _ in 0..10 {
        action.widget().set_state_flags(WidgetStateFlags::PRELIGHT, false)?;
        settle()?;
        assert!(pixels.borrow().pixels() != before);
        action.widget().unset_state_flags(WidgetStateFlags::PRELIGHT)?;
        settle()?;
        assert!(pixels.borrow().pixels() == before, "hover left stale pixels");
    }
    let clips = log.take();
    eprintln!("headerbar hover: {} draws for 20 changes, action {rect:?}, first clip {:?}", clips.len(), clips.first());
    assert_eq!(clips.len(), 20);
    assert!(clips.iter().all(|r| r.width() <= rect.width as u32 + 8 && r.height() <= 48));
    assert_eq!(action.widget().allocation(), rect);
    for mode in [HeaderBarVariant::TitleOnly, HeaderBarVariant::FlatActions] {
        bar.set_variant(mode)?;
        settle()?;
        log.take();
        bar.set_variant(mode)?;
        bar.set_title(Some("Field notes"))?;
        if mode == HeaderBarVariant::TitleOnly {
            bar.set_subtitle(Some("New subtitle"))?;
        }
        settle()?;
        assert!(log.take().is_empty());
    }
    root.destroy();
    Ok(())
}

#[test]
fn application_menu_hover_skips_document_and_noop_updates_are_idle() -> Result {
    use application::ApplicationMenuItem;
    let app = Application::new(None, &ApplicationRuntime::default())?;
    app.register()?;
    let model = ApplicationMenu::new(None, vec![ApplicationMenuItem { label: "File".into(), submenu: None }])?;
    app.set_menubar(Some(model.clone()))?;
    let view = ApplicationWindow::new(&app)?;
    let root = view.window().widget();
    let child = OwnedWidget::new(Label::new("Lake trail"));
    view.set_child(Some(&child))?;
    let menu = view.menubar().unwrap();
    let file = menu.shell().items()[0].widget();
    let dims = PixelDimensions::new(560, 340)?;
    root.show_all()?;
    root.size_allocate(GdkRectangle { x: 0, y: 0, width: 560, height: 340 })?;
    map_visible(&OwnedWidget::new(view.clone()))?;
    let log = Rc::new(RefCell::new(Vec::new()));
    let observed = log.clone();
    root.connect_draw(move |e| {
        observed.borrow_mut().push(e.context.clip);
        false
    })?;
    let document_draws = Rc::new(std::cell::Cell::new(0));
    let seen = document_draws.clone();
    child.widget_state().connect_draw(move |_| { seen.set(seen.get() + 1); false })?;
    let clock = GdkFrameClock::new();
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels, dims.bounds())))?;
    let mut settle = frame_driver(&clock, &root);
    root.queue_draw()?;
    settle()?;
    assert!(document_draws.replace(0) > 0);
    log.take();
    app.set_menubar(Some(model))?;
    view.set_child(Some(&child))?;
    view.set_show_menubar(true)?;
    settle()?;
    assert!(log.take().is_empty());
    for _ in 0..10 {
        file.set_state_flags(WidgetStateFlags::PRELIGHT, false)?;
        settle()?;
        file.unset_state_flags(WidgetStateFlags::PRELIGHT)?;
        settle()?;
    }
    let clips = log.take();
    eprintln!("ApplicationWindow hover: {} redraws, first {:?}, document draws {}", clips.len(), clips.first(), document_draws.get());
    assert_eq!(document_draws.get(), 0);
    assert_eq!(clips.len(), 20);
    assert!(clips.iter().all(|r| r.width() <= file.allocation().width as u32 && r.height() <= menu.widget().allocation().height as u32));
    root.destroy();
    Ok(())
}

#[test]
fn about_navigation_redraws_only_changed_controls_and_page() -> Result {
    for style in [AboutDialogStyle::Tabs, AboutDialogStyle::Buttons] {
        let about = AboutDialog::new()?;
        about.set_style(style)?;
        about.set_authors(Some(&["Alice"]))?;
        about.set_license(Some("Example license"))?;
        let c = about.content().unwrap();
        let root = about.widget();
        let tab = c.switcher.button(c.stack.child_by_name("credits").unwrap().id).unwrap().widget();
        root.show_all()?;
        root.size_allocate(GdkRectangle { x: 0, y: 0, width: 500, height: 430 })?;
        map_visible(&OwnedWidget::new(about.clone()))?;
        let draws = Rc::new(std::cell::Cell::new(0));
        let observed = draws.clone();
        c.stack.widget().connect_draw(move |_| { observed.set(observed.get()+1); false })?;
        let clips = Rc::new(RefCell::new(Vec::new()));
        let log = clips.clone();
        root.connect_draw(move |e| { log.borrow_mut().push(e.context.clip); false })?;
        let dims = PixelDimensions::new(500,430)?;
        let clock = GdkFrameClock::new();
        let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
        root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels.clone(), dims.bounds())))?;
        let mut settle = frame_driver(&clock, &root);
        root.queue_draw()?;
        settle()?;
        assert!(draws.replace(0)>0);
        clips.take();
        about.set_style(style)?;
        about.set_authors(Some(&["Alice"]))?;
        settle()?;
        assert!(clips.borrow().is_empty());
        let idle = pixels.borrow().pixels().to_vec();
        for _ in 0..10 {
            tab.set_state_flags(WidgetStateFlags::PRELIGHT,false)?;
            settle()?;
            tab.unset_state_flags(WidgetStateFlags::PRELIGHT)?;
            settle()?;
        }
        let hover = clips.take();
        eprintln!("About {style:?} hover: {} clips, first {:?}, {} page draws",hover.len(),hover.first(),draws.get());
        assert_eq!(draws.get(),0);
        assert_eq!(hover.len(),20);
        assert!(hover.iter().all(|r| r.width() <= tab.allocation().width as u32 && r.height() <= tab.allocation().height as u32));
        assert!(idle == pixels.borrow().pixels(), "hover left pixels behind");
        tab.set_state_flags(WidgetStateFlags::PRELIGHT, false)?;
        settle()?;
        let partial = pixels.borrow().pixels().to_vec();
        assert!(partial != idle, "hover should be visible");
        // Start from the same backdrop under the antialiased window corners.
        *pixels.borrow_mut() = CpuSurface::new(dims, RgbaPixel::WHITE)?;
        root.queue_draw()?;
        settle()?;
        assert!(partial == pixels.borrow().pixels(), "partial hover diverged from a fresh render");
        tab.unset_state_flags(WidgetStateFlags::PRELIGHT)?;
        settle()?;
        let license = c.switcher.button(c.stack.child_by_name("license").unwrap().id).unwrap();
        clips.take();
        draws.take();
        license.button().clicked()?;
        settle()?;
        assert_eq!(c.stack.visible_child_name().as_deref(), Some("license"));
        assert!(!license.is_animating());
        let areas = clips.take();
        eprintln!("About {style:?} switch: {areas:?}");
        assert_eq!(draws.get(), 1);
        assert!(areas.len() <= 3);
        let nav = c.switcher.widget().allocation();
        let page = c.stack.widget().allocation();
        if style == AboutDialogStyle::Tabs {
            assert_eq!(nav.x - page.x, 16, "leading tab inset");
        }
        assert!(areas.iter().all(|r| [nav, page].iter().any(|a| {
            r.x() >= i64::from(a.x) && r.right() <= i64::from(a.x + a.width)
                && r.y() >= i64::from(a.y) && r.bottom() <= i64::from(a.y + a.height)
        })), "redraw outside navigation and page: {areas:?}");
        license.button().clicked()?;
        settle()?;
        assert!(clips.take().is_empty(), "selecting the same page did work");
        let partial = pixels.borrow().pixels().to_vec();
        *pixels.borrow_mut() = CpuSurface::new(dims, RgbaPixel::WHITE)?;
        root.queue_draw()?;
        settle()?;
        assert!(partial == pixels.borrow().pixels(), "stale tab edge after selecting a page");
        root.destroy();
    }
    Ok(())
}

#[test]
fn notebook_hover_repaints_only_changed_tabs() -> Result {
    use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventPoint, GdkEventType, GdkPointerEvent};
    let win = Window::new();
    win.install_base_header_bar(Some("Notebook"), true)?;
    let nb = Notebook::new();
    let style = StyleEngine::new(Theme::light());
    style.bind_context(&nb.widget().get_style_context()?);
    let labels = ["About", "Credits", "License", "System"].map(Label::new);
    let draws = Rc::new(std::cell::Cell::new(0));
    let allocated = Rc::new(RefCell::new(Vec::new()));
    for label in &labels {
        let page = Label::new(label.label());
        let pages = allocated.clone();
        let name = label.label();
        page.widget().connect_size_allocate(move |_| pages.borrow_mut().push(name.clone()))?;
        let count = draws.clone();
        page.widget().connect_draw(move |_| { count.set(count.get()+1); false })?;
        nb.append_page(&OwnedWidget::new(page), &OwnedWidget::new(label.clone()))?;
    }
    win.set_child(Some(&OwnedWidget::new(nb.clone())))?;
    let root = win.widget();
    root.show_all()?;
    root.size_allocate(GdkRectangle { x: 0, y: 0, width: 900, height: 340 })?;
    map_visible(&OwnedWidget::new(win.clone()))?;
    let clips = Rc::new(RefCell::new(Vec::new()));
    let log = clips.clone();
    root.connect_draw(move |e| {
        // Match native frame preparation under the translucent window corners.
        e.context.fill(e.context.clip, RgbaPixel::WHITE).unwrap();
        log.borrow_mut().push(e.context.clip);
        false
    })?;
    let dims = PixelDimensions::new(900, 340)?;
    let clock = GdkFrameClock::new();
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels.clone(), dims.bounds())))?;
    let mut settle = frame_driver(&clock, &root);
    root.queue_draw()?;
    settle()?;
    assert!(draws.take() > 0);
    clips.take();
    allocated.take();
    #[cfg(feature = "render-diagnostics")]
    widget::RenderCounts::take();
    for i in [0, 1, 2, 2] {
        let a = labels[i].widget().allocation();
        let origin = nb.widget().allocation();
        let position = GdkEventPoint {
            x: f64::from(a.x - origin.x + a.width / 2),
            y: f64::from(a.y - origin.y + a.height / 2),
        };
        let mut e = GdkEvent::new(GdkEventType::MotionNotify);
        e.set_payload(GdkEventPayload::Motion { pointer: GdkPointerEvent { position, ..Default::default() }, is_hint: false })?;
        nb.widget().emit_event(&e, true);
        settle()?;
    }
    let areas = clips.take();
    #[cfg(feature = "render-diagnostics")]
    {
        let c = widget::RenderCounts::take();
        println!("RD04 hover {c:?}");
        assert_eq!((c.layout_requests, c.measures, c.allocations), (0, 0, 0));
    }
    assert!(allocated.take().is_empty());
    assert_eq!(draws.get(), 0);
    assert_eq!(areas.len(), 2, "adjacent hover changes should paint in a single pass: {areas:?}");
    assert!(areas.iter().all(|r| r.width() < 260 && r.height() < 60));
    let partial = pixels.borrow().pixels().to_vec();
    *pixels.borrow_mut() = CpuSurface::new(dims, RgbaPixel::WHITE)?;
    root.queue_draw()?;
    settle()?;
    assert!(partial == pixels.borrow().pixels(), "stale edge after pointer motion");
    for index in [1, 3, 0] {
        clips.take();
        draws.take();
        allocated.take();
        #[cfg(feature = "render-diagnostics")]
        widget::RenderCounts::take();
        nb.set_current_page(index)?;
        map_visible(&OwnedWidget::new(win.clone()))?;
        settle()?;
        #[cfg(feature = "render-diagnostics")]
        {
            let c = widget::RenderCounts::take();
            println!("RD04 select {index} {c:?}");
            assert_eq!(c.layout_requests, 1);
            assert!(c.measures <= 4, "at most two axes for the notebook and the new page");
        }
        assert!(allocated.take().iter().all(|name| name == &labels[index as usize].label()));
        let areas = clips.take();
        assert_eq!(draws.get(), 1, "page must draw once on switch: {areas:?}");
        assert!(areas.iter().all(|r| r.y() >= i64::from(nb.widget().allocation().y)
            && (r.height() < 60 || r.y() > i64::from(nb.widget().allocation().y))),
            "switch repainted the whole notebook: {areas:?}");
        let partial = pixels.borrow().pixels().to_vec();
        *pixels.borrow_mut() = CpuSurface::new(dims, RgbaPixel::WHITE)?;
        root.queue_draw()?;
        settle()?;
        assert!(partial == pixels.borrow().pixels(), "stale edge switching to tab {index}");
        clips.take();
        #[cfg(feature = "render-diagnostics")]
        widget::RenderCounts::take();
        nb.set_current_page(index)?;
        settle()?;
        assert!(clips.take().is_empty());
        #[cfg(feature = "render-diagnostics")]
        assert_eq!(widget::RenderCounts::take(), widget::RenderCounts::default());
    }
    root.destroy();
    Ok(())
}

#[test]
fn assistant_layouts_preserve_navigation_and_limit_button_damage() -> Result {
    use AssistantAction::{Apply, Back, Cancel, Forward};
    let wizard = Assistant::new()?;
    let root = wizard.widget();
    let win = wizard.window();
    win.set_title(Some("Import notes"))?;
    assert_eq!(wizard.layout(), AssistantLayout::Horizontal);
    assert_eq!(wizard.sidebar_style(), AssistantSidebarStyle::Fade);
    let mut ids = Vec::new();
    let draws = Rc::new(RefCell::new(Vec::new()));
    for name in ["Source", "Destination", "Options", "Review"] {
        let page = Label::new(name);
        let log = draws.clone();
        page.widget().connect_draw(move |_| { log.borrow_mut().push(name); false })?;
        let id = wizard.append_page(&OwnedWidget::new(page))?;
        wizard.set_page_title(id, Some(name))?;
        wizard.set_page_complete(id, true)?;
        ids.push(id);
    }
    // A hidden page that needs the full height must not stretch every step.
    let vertical = widget_layout::WidgetLayoutAxis::Vertical;
    wizard.nth_page(3).unwrap().widget_state().set_expand(vertical, true)?;
    wizard.set_page_heading(ids[1], Some("Choose a destination"))?;
    root.show_all()?;
    wizard.set_current_page(0)?;
    assert!(!wizard.button(Back).widget().is_sensitive());
    wizard.button(Forward).clicked()?;
    let dims = PixelDimensions::new(610,400)?;
    let mut frames = Vec::new();
    for style in [AssistantSidebarStyle::Fade, AssistantSidebarStyle::Divider, AssistantSidebarStyle::Fade] {
        wizard.set_sidebar_style(style)?;
        let surface = win.render_offscreen_surface(610,400,scaling::ScaleFactor::new(1,1)?)?;
        assert_eq!(wizard.current_page(),1);
        frames.push(surface);
    }
    assert_ne!(frames[0].pixel(184,80), frames[1].pixel(184,80));
    assert!(frames[0].pixels() == frames[2].pixels());
    let events = Rc::new(RefCell::new(Vec::new()));
    let obs = events.clone();
    wizard.connect_event(move |e| obs.borrow_mut().push(e.kind));
    for layout in [AssistantLayout::Banner, AssistantLayout::Horizontal] {
        wizard.set_layout(layout)?;
        let frame = win.render_offscreen_surface(610,400,scaling::ScaleFactor::new(1,1)?)?;
        assert_eq!(wizard.current_page(),1);
        assert_eq!(wizard.content().current_page(),1);
        assert_eq!(win.title().as_deref(),Some("Import notes"));
        if layout == AssistantLayout::Banner {
            let y = wizard.content().widget().allocated_size().0.y as u32 - 3;
            assert_ne!(frame.pixel(250,y),frame.pixel(350,y));
        }
        let [b,n,c] = [Back,Forward,Cancel].map(|a| wizard.button(a).widget().allocation());
        assert_eq!(b.y,n.y);
        assert_eq!(c.y,n.y);
        assert_eq!(b.width,n.width);
        assert_eq!(c.width,n.width);
        assert_eq!(n.x - b.x - b.width,8);
        assert_eq!(c.x - n.x - n.width,20);
        assert!(c.x+c.width >= 590 && c.x+c.width < 610);
        wizard.button(Back).clicked()?;
        assert_eq!(wizard.current_page(),0);
        wizard.button(Forward).clicked()?;
    }
    root.size_allocate(GdkRectangle{x:0,y:0,width:610,height:400})?;
    map_visible(&OwnedWidget::new(wizard.clone()))?;
    let clips = Rc::new(RefCell::new(Vec::new()));
    let log = clips.clone();
    root.connect_draw(move |e| {
        e.context.fill(e.context.clip, RgbaPixel::WHITE).unwrap();
        log.borrow_mut().push(e.context.clip);
        false
    })?;
    let clock = GdkFrameClock::new();
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims,RgbaPixel::WHITE)?));
    root.attach_frame_clock(&clock,Some(WidgetDrawContext::new(pixels.clone(),dims.bounds())))?;
    let mut settle = frame_driver(&clock,&root);
    root.queue_draw()?;
    settle()?;
    clips.take();
    draws.take();
    wizard.set_layout(AssistantLayout::Horizontal)?;
    wizard.set_sidebar_style(AssistantSidebarStyle::Fade)?;
    wizard.set_page_complete(ids[1],true)?;
    wizard.set_current_page(1)?;
    wizard.set_page_heading(ids[2], Some("More options"))?;
    wizard.set_page_has_padding(ids[2], false)?;
    wizard.set_page_has_padding(ids[2], true)?;
    settle()?;
    assert!(clips.borrow().is_empty());
    let next = wizard.button(Forward);
    next.widget().set_state_flags(WidgetStateFlags::PRELIGHT,false)?;
    settle()?;
    next.widget().unset_state_flags(WidgetStateFlags::PRELIGHT)?;
    settle()?;
    let damage = clips.take();
    eprintln!("Assistant hover and leave {damage:?}");
    assert_eq!(damage.len(),2);
    assert!(damage.iter().all(|r| r.y()>300 && r.width()<=100 && r.height()<=44));
    assert!(draws.borrow().is_empty());

    // The partial render must be pixel-identical to a fresh full frame.
    let mut check_frame = |op: &str, max_area: u32| -> Result {
        settle()?;
        let damage = clips.take();
        let area: u32 = damage.iter().map(|r| r.width()*r.height()).sum();
        eprintln!("Assistant {op} {area} px {damage:?}");
        assert!(area > 0 && area <= max_area, "{op}: {damage:?}");
        let partial = pixels.borrow().pixels().to_vec();
        root.queue_draw()?;
        settle()?;
        assert!(partial == pixels.borrow().pixels(), "{op} left stale pixels");
        assert!(wizard.take_error().is_none());
        clips.take();
        Ok(())
    };
    let image = std::sync::Arc::new(image::ImagePixels::new(
        CpuSurface::new(PixelDimensions::new(64,64)?, RgbaPixel::WHITE)?, Default::default(),
    ));
    wizard.set_page_side_image(ids[1], Some(image))?;
    check_frame("sidebar artwork", 288*84)?;
    wizard.set_sidebar_style(AssistantSidebarStyle::Divider)?;
    check_frame("divider", 288*84 + 400)?;
    wizard.set_page_side_image(ids[1], None)?;
    check_frame("divider artwork", 183*84)?;
    for layout in [AssistantLayout::Horizontal, AssistantLayout::Banner] {
        if layout == AssistantLayout::Banner {
            wizard.set_layout(layout)?;
            check_frame("layout", 610*320)?;
        }
        draws.take();
        next.clicked()?;
        map_visible(&OwnedWidget::new(wizard.clone()))?;
        let banner = layout == AssistantLayout::Banner;
        check_frame("next", if banner { 28_000 } else { 25_000 })?;
        assert_eq!(draws.take(), ["Options", "Options"]); // partial and full
        wizard.button(Back).clicked()?;
        map_visible(&OwnedWidget::new(wizard.clone()))?;
        check_frame("back", if banner { 21_000 } else { 25_000 })?;
        assert_eq!(draws.take(), ["Destination", "Destination"]);
        let page = wizard.nth_page(1).unwrap().widget_state();
        let compact = wizard.content().widget().allocation().height;
        assert!(compact < 40);
        page.set_expand(vertical, true)?;
        check_frame("expand", 610*210)?;
        assert!(wizard.content().widget().allocation().height > 100);
        page.set_expand(vertical, false)?;
        check_frame("shrink", 610*210)?;
        assert_eq!(wizard.content().widget().allocation().height, compact);
    }
    wizard.set_page_complete(ids[1],false)?;
    assert!(!next.widget().is_sensitive());
    wizard.set_page_complete(ids[1],true)?;
    assert!(wizard.escape()?);
    assert_eq!(events.borrow().last(),Some(&AssistantEventKind::Cancel));
    wizard.nth_page(2).unwrap().widget_state().set_visible(false)?;
    next.clicked()?;
    assert_eq!(wizard.current_page(),3);
    assert!(!next.widget().is_visible());
    assert!(wizard.button(Apply).widget().is_visible());
    events.borrow_mut().clear();
    wizard.button(Apply).clicked()?;
    assert_eq!(*events.borrow(), [AssistantEventKind::Apply, AssistantEventKind::Close]);
    root.destroy();
    Ok(())
}

#[test]
fn shortcuts_window_styles_search_and_damage() -> Result {
    use AcceleratorLabelStyle::{AccentKey, Hidden, Segmented};
    let now = Rc::new(std::cell::Cell::new(0));
    let time = now.clone();
    let policy = AcceleratorPolicy::default();
    let window = ShortcutsWindow::new_attached(policy.clone(), move || time.get())?;
    let root = window.widget();
    let section = ShortcutsSection::new(Some("editor"), "Editor")?;
    for (name, bindings) in [
        ("File", [("<Control>n", "New"), ("<Control>o", "Open"), ("<Control>s", "Save")]),
        ("Navigation", [("<Control>f", "Find"), ("F3", "Find next"), ("<Control>g", "Go to line")]),
        ("Editing", [("<Control>x", "Cut"), ("<Control>c", "Copy"), ("<Control>v", "Paste")]),
        ("View", [("<Control>0", "Reset zoom"), ("F11", "Full screen"), ("<Control>b", "Sidebar")]),
    ] {
        let group = ShortcutsGroup::new(name)?;
        for (key, title) in bindings {
            group.add(&ShortcutsShortcut::new(Some(key), title, policy.clone())?)?;
        }
        section.add(&group)?;
    }
    window.add_section(&section)?;
    assert!(window.search_bar().search_mode());
    assert_eq!(window.style(), Segmented);
    let results = window.stack().child_by_name("internal-search").unwrap().object;
    assert!(!results.all_children()?.iter().any(|c| c.downcast_ref::<ShortcutsShortcut>().is_some()));
    root.show_all()?;
    let dims = PixelDimensions::new(540, 410)?;
    root.size_allocate(GdkRectangle { x: 0, y: 0, width: 540, height: 410 })?;
    let owner = OwnedWidget::new(window.clone());
    map_visible(&owner)?;
    let groups = section.groups();
    let rects: Vec<_> = groups.iter().map(|g| g.widget().allocation()).collect();
    assert_eq!(rects[0].y, rects[2].y);
    assert_eq!(rects[1].y, rects[3].y);
    assert!(rects[0].x < rects[2].x && rects[1].y > rects[0].y);
    let edge = |row: &ShortcutsShortcut| -> std::result::Result<i32, WidgetError> {
        let key = OwnedWidget::new(row.shortcut_label()).all_children()?[0].widget_state().allocation();
        Ok(key.x + key.width)
    };
    for group in &groups {
        let rows = group.rows();
        assert_eq!(edge(&rows[0])?, edge(&rows[1])?);
    }
    let clock = GdkFrameClock::new();
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    let clips = Rc::new(RefCell::new(Vec::new()));
    let log = clips.clone();
    root.connect_draw(move |e| {
        e.context.fill(e.context.clip, RgbaPixel::WHITE).unwrap();
        log.borrow_mut().push(e.context.clip);
        false
    })?;
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels.clone(), dims.bounds())))?;
    let mut settle = frame_driver(&clock, &root);
    root.queue_draw()?;
    settle()?;
    clips.take();
    let mut check = |op: &str, limit: u32| -> Result {
        map_visible(&owner)?;
        settle()?;
        let damage = clips.take();
        let area: u32 = damage.iter().map(|r| r.width() * r.height()).sum();
        eprintln!("ShortcutsWindow {op} {area} px");
        assert!(area <= limit && (area == 0) == (limit == 0), "{op} {damage:?}");
        let partial = pixels.borrow().pixels().to_vec();
        root.queue_draw()?;
        settle()?;
        clips.take();
        assert!(partial == pixels.borrow().pixels(), "stale pixels after {op}");
        assert!(window.take_error().is_none());
        Ok(())
    };
    check("idle", 0)?;
    let teal = Some(AccentColor::TEAL);
    window.set_key_accent(teal)?;
    check("segmented tint", 18_000)?;
    window.set_style(AccentKey)?;
    check("accent keys", 22_000)?;
    window.set_style(AccentKey)?;
    window.set_key_accent(teal)?;
    check("repeat", 0)?;
    window.set_key_accent(None)?;
    check("restore accent", 9_000)?;
    window.set_style(Hidden)?;
    check("hide keys", 65_000)?;
    assert_eq!(groups[0].rows()[2].shortcut_label().get_accelerator().as_deref(), Some("<Control>s"));
    window.set_style(Segmented)?;
    check("show keys", 65_000)?;
    for (query, page, limit) in [
        ("f", "internal-search", 180_000), ("fi", "internal-search", 65_000),
        ("find", "internal-search", 11_000), ("find next", "internal-search", 45_000),
        ("zz", "no-search-results", 180_000), ("zzz", "no-search-results", 11_000),
        ("Ctrl+S", "internal-search", 180_000),
        // Equal-sized hits can replace one another without moving any widgets.
        ("cut", "internal-search", 22_000), ("copy", "internal-search", 22_000),
        ("cut", "internal-search", 22_000), ("", "editor", 180_000),
    ] {
        window.search_entry().entry().set_text(query)?;
        now.set(now.get() + 500_000_000);
        window.advance_search(now.get())?;
        assert_eq!(window.section_name().as_deref(), Some(page));
        check(query, limit)?;
        if query == "zz" {
            window.set_key_accent(teal)?;
            check("no results tint", 0)?;
            window.set_key_accent(None)?;
            check("no results reset", 0)?;
        }
    }
    window.set_style(AccentKey)?;
    window.set_key_accent(teal)?;
    let extra = ShortcutsShortcut::new(Some("<Control><Shift>s"), "Save as", policy)?;
    groups[0].add(&extra)?;
    assert_eq!(extra.shortcut_label().style(), AccentKey);
    assert_eq!(extra.shortcut_label().key_accent(), teal);
    assert!(window.take_error().is_none());
    Ok(())
}

#[test]
fn shortcuts_search_preserves_gestures_and_custom_subtitles() -> Result {
    use hex_toolkit::accelerator::{ShortcutType, ShortcutsShortcutValue as Value};
    let policy = AcceleratorPolicy::default();
    let window = ShortcutsWindow::new_attached(policy.clone(), || 0)?;
    let section = ShortcutsSection::new(Some("view"), "View")?;
    let group = ShortcutsGroup::new("Navigation")?;
    let row = ShortcutsShortcut::new(None, "Zoom", policy)?;
    group.add(&row)?;
    section.add(&group)?;
    window.add_section(&section)?;

    // Add the gesture after the row has joined its column size group.
    row.set_property("shortcut-type", Value::Kind(ShortcutType::GesturePinch))?;
    assert!(matches!(row.property("subtitle")?, Value::Subtitle(Some(s)) if s == "Two finger pinch"));
    row.set_property("subtitle", Value::Subtitle(Some("Pinch to zoom".into())))?;
    window.search_entry().entry().set_text("zoom")?;
    window.advance_search(500_000_000)?;
    let results = window.stack().child_by_name("internal-search").unwrap().object;
    let hit = results.all_children()?.into_iter()
        .find_map(|child| child.downcast_ref::<ShortcutsShortcut>().cloned()).unwrap();
    assert!(matches!(hit.property("icon")?, Value::Icon(Some(_))));
    assert!(matches!(hit.property("subtitle")?, Value::Subtitle(Some(s)) if s == "Pinch to zoom"));
    assert!(!hit.shortcut_label().widget().is_visible());
    assert!(window.take_error().is_none());
    Ok(())
}

#[test]
fn shortcuts_search_only_builds_rows_near_the_viewport() -> Result {
    use hex_toolkit::accelerator::ShortcutsShortcutValue::Title;
    let policy = AcceleratorPolicy::default();
    let window = ShortcutsWindow::new_attached(policy.clone(), || 0)?;
    let section = ShortcutsSection::new(Some("commands"), "Commands")?;
    for i in 0..18 {
        let group = ShortcutsGroup::new("Group")?;
        for j in 0..4 {
            let title = format!("Action {}", i * 4 + j);
            group.add(&ShortcutsShortcut::new(Some("<Control>a"), &title, policy.clone())?)?;
        }
        section.add(&group)?;
    }
    window.add_section(&section)?;
    let root = window.widget();
    let owner = OwnedWidget::new(window.clone());
    let scroll = window.window().child().unwrap().all_children()?.into_iter()
        .find_map(|c| c.downcast_ref::<ScrolledWindow>().cloned()).unwrap();
    let adj = scroll.vadjustment();
    let results = window.stack().child_by_name("internal-search").unwrap().object;
    root.show_all()?;
    root.size_allocate(GdkRectangle { x: 0, y: 0, width: 540, height: 410 })?;
    map_visible(&owner)?;
    let dims = PixelDimensions::new(540, 410)?;
    let clock = GdkFrameClock::new();
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    let clips = Rc::new(RefCell::new(Vec::new()));
    let log = clips.clone();
    root.connect_draw(move |e| {
        e.context.fill(e.context.clip, RgbaPixel::WHITE).unwrap();
        log.borrow_mut().push(e.context.clip);
        false
    })?;
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels.clone(), dims.bounds())))?;
    let mut settle = frame_driver(&clock, &root);
    root.queue_draw()?;
    settle()?;
    window.search_entry().entry().set_text("act")?;
    window.advance_search(500_000_000)?;
    map_visible(&owner)?;
    settle()?;
    let built = || results.all_children().unwrap().into_iter()
        .filter_map(|c| c.downcast_ref::<ShortcutsShortcut>().cloned()).collect::<Vec<_>>();
    assert!((1..=12).contains(&built().len()));
    let extent = adj.get_upper();
    assert!(extent > 5.0 * adj.get_page_size());
    for (position, expected) in [(extent, "Action 71"), (0.0, "Action 0")] {
        clips.take();
        adj.set_value(position)?;
        map_visible(&owner)?;
        settle()?;
        assert_eq!(adj.get_upper(), extent);
        assert!(built().len() <= 24, "jump constructed intermediate matches");
        assert!(built().iter().any(|r| r.widget().is_visible()
            && matches!(r.property("title"), Ok(Title(t)) if t == expected)));
        let damage = clips.take();
        assert!(!damage.is_empty());
        assert!(damage.iter().all(|r| r.y() >= i64::from(scroll.widget().allocation().y)), "{damage:?}");
        let partial = pixels.borrow().pixels().to_vec();
        root.queue_draw()?;
        settle()?;
        assert!(partial == pixels.borrow().pixels(), "stale pixels at {position}");
    }
    assert!(window.take_error().is_none());
    Ok(())
}

#[test]
fn icon_grid_repaints_only_changed_tiles_and_selection_band() -> Result {
    use hex_toolkit::column_store::{ColumnListStore, ColumnType, ColumnValue};
    use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventPoint, GdkEventType, GdkPointerEvent};
    use GdkEventType::{ButtonPress, ButtonRelease, MotionNotify};

    let store = ColumnListStore::new(&[ColumnType::String, ColumnType::String])?;
    for name in ["Notes", "Pictures", "Downloads", "Books", "Work", "Music"] {
        store.insert_with_values(-1, &[
            (0, ColumnValue::String(Some(name.into()))),
            (1, ColumnValue::String(Some("folder".into()))),
        ])?;
    }
    let grid = IconView::new_with_icons(store.model(), 0, 1)?;
    grid.set_selection_mode(list_selection::ListSelectionMode::Multiple)?;
    let win = Window::new();
    win.install_base_header_bar(Some("Files"), true)?;
    win.set_child(Some(&OwnedWidget::new(grid.clone())))?;
    let root = win.widget();
    disable_tide(&root)?;
    root.show_all()?;
    root.size_allocate(GdkRectangle { x: 0, y: 0, width: 474, height: 324 })?;
    map_visible(&OwnedWidget::new(win.clone()))?;
    let clips = Rc::new(RefCell::new(Vec::new()));
    let log = clips.clone();
    root.connect_draw(move |e| {
        e.context.fill(e.context.clip, RgbaPixel::WHITE).unwrap();
        log.borrow_mut().push(e.context.clip);
        false
    })?;
    let dims = PixelDimensions::new(474, 324)?;
    let clock = GdkFrameClock::new();
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels.clone(), dims.bounds())))?;
    let mut settle = frame_driver(&clock, &root);
    let event = |kind, x, y| {
        let mut ev = GdkEvent::new(kind);
        let pointer = GdkPointerEvent { position: GdkEventPoint { x, y }, ..Default::default() };
        ev.set_payload(if kind == MotionNotify {
            GdkEventPayload::Motion { pointer, is_hint: false }
        } else {
            GdkEventPayload::Button { pointer, button: 1 }
        }).unwrap();
        grid.widget().emit_event(&ev, true);
    };
    let click = |x| { event(ButtonPress, x, 55.); event(ButtonRelease, x, 55.); };
    root.queue_draw()?;
    settle()?;
    click(84.);
    settle()?;
    clips.take();
    click(84.);
    event(MotionNotify, 236., 55.);
    settle()?;
    assert!(clips.take().is_empty());
    click(236.);
    settle()?;
    let tiles = clips.take();
    assert_eq!(tiles.len(), 2, "{tiles:?}");
    assert!(tiles.iter().all(|r| r.width() <= 140 && r.height() <= 118));
    event(ButtonPress, 1., 1.);
    event(MotionNotify, 90., 80.);
    settle()?;
    let changes = clips.take();
    assert_eq!(changes.len(), 2, "{changes:?}");
    assert!(changes.iter().all(|r| r.width() <= 140 && r.height() <= 118));
    let first = TreePath::from_indices(&[0])?;
    assert_eq!(grid.get_selected_items()?, vec![first.clone()]);
    event(MotionNotify, 92., 83.);
    settle()?;
    assert!(clips.take().is_empty(), "unchanged selection repainted");
    event(ButtonRelease, 92., 83.);
    settle()?;
    assert!(clips.take().is_empty(), "transparent band repainted on release");
    assert!(grid.path_is_selected(&first)?);

    // A custom overlay does leave pixels to clear. Verify both its appearance
    // and exact removal, including the selected tile beneath it.
    let provider = css::CssProvider::new();
    provider.load_from_data("iconview rubberband { background-color: #ca3366; }", 800)?;
    grid.widget().get_style_context()?.add_css_provider(&provider, 800);
    settle()?;
    clips.take();
    event(ButtonPress, 1., 1.);
    event(MotionNotify, 90., 80.);
    settle()?;
    let a = grid.widget().allocation();
    let sample = || pixels.borrow().pixel(a.x as u32 + 5, a.y as u32 + 5);
    let ink = Some(RgbaPixel::new(202, 51, 102, 255));
    assert_eq!(sample(), ink);
    clips.take();
    event(ButtonRelease, 90., 80.);
    settle()?;
    assert_ne!(sample(), ink);
    let band = clips.take();
    assert_eq!(band.len(), 1, "{band:?}");
    assert_eq!((band[0].width(), band[0].height()), (90, 80));
    let partial = pixels.borrow().pixels().to_vec();
    root.queue_draw()?;
    settle()?;
    assert!(partial == pixels.borrow().pixels(), "partial paint left stale pixels");

    // Two separated selected tiles share a clock, without damaging the middle tile.
    root.set_settings(None)?;
    grid.select_path(&TreePath::from_indices(&[2])?)?;
    root.queue_draw()?;
    let start = clock.get_frame_time()? + 1_000_000;
    clock.drive_at(start)?;
    clips.take();
    let warm = pixels.borrow().pixels().to_vec();
    clock.drive_at(start + 3_000_000)?;
    let tide = clips.take();
    assert_eq!(tide.len(), 2, "{tide:?}");
    assert!(tide.iter().all(|r| r.width() <= 140 && r.height() <= 118));
    assert_ne!(tide[0].x(), tide[1].x());
    assert!(warm != pixels.borrow().pixels(), "stationary selection");
    eprintln!("Tide clips {tide:?}");
    root.detach_frame_clock();
    Ok(())
}

#[test]
fn rd04_notebook_uses_active_page_request_mode() -> Result {
    use widget_layout::WidgetRequestMode::{ConstantSize, HeightForWidth};
    let nb = Notebook::new();
    for wrapped in [false, true] {
        let body = Label::new("Sample text");
        body.set_line_wrap(wrapped)?;
        nb.append_page(&OwnedWidget::new(body), &OwnedWidget::new(Label::new("Tab")))?;
    }
    nb.widget().show_all()?;
    nb.widget().size_allocate(GdkRectangle { x: 0, y: 0, width: 300, height: 180 })?;
    assert_eq!(nb.widget().request_mode()?, ConstantSize);
    nb.set_current_page(1)?;
    assert_eq!(nb.widget().request_mode()?, HeightForWidth);
    nb.set_current_page(0)?;
    assert_eq!(nb.widget().request_mode()?, ConstantSize);
    nb.widget().destroy();
    Ok(())
}

#[test]
fn rd04_growing_label_and_local_style() -> Result {
    let win = OffscreenWindow::with_environment(&window_group::WindowEnvironment::new())?;
    let row = WidgetBox::new(Horizontal, 8);
    let first = Label::new("A");
    let sibling = Label::new("Next");
    let engine = StyleEngine::new(Theme::light());
    let ctx = first.widget().get_style_context()?;
    engine.bind_context(&ctx);
    for label in [&first, &sibling] {
        row.pack_start(OwnedWidget::new(label.clone()), false, true, 0)?;
    }
    row.widget().connect_draw(|e| {
        e.context.fill(e.context.clip, RgbaPixel::WHITE).unwrap();
        false
    })?;
    win.add_child(&OwnedWidget::new(row))?;
    let root = win.widget();
    root.show_all()?;
    let dims = PixelDimensions::new(440, 50)?;
    win.render_at_size(dims)?;
    // Cached text contexts must not turn color-only CSS into a size change.
    first.widget().get_pango_context().unwrap();
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    let clock = GdkFrameClock::new();
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels.clone(), dims.bounds())))?;
    let mut settle = frame_driver(&clock, &root);
    root.queue_draw()?;
    settle()?;
    for op in ["grow", "color", "font"] {
        let before = pixels.borrow().pixels().to_vec();
        let x = sibling.widget().allocation().x;
        #[cfg(feature = "render-diagnostics")]
        widget::RenderCounts::take();
        if op == "grow" {
            first.set_text("A longer phrase")?;
        } else {
            let css = css::CssProvider::new();
            let rule = if op == "color" { "label { color: #b81525; }" } else { "label { font-size: 24px; }" };
            css.load_from_data(rule, STYLE_PROVIDER_PRIORITY_USER)?;
            ctx.add_css_provider(&css, STYLE_PROVIDER_PRIORITY_USER);
        }
        settle()?;
        #[cfg(feature = "render-diagnostics")]
        {
            let c = widget::RenderCounts::take();
            println!("RD04 {op} {c:?}");
            if op == "color" {
                assert_eq!((c.layout_tree_walks, c.measures, c.allocations), (1, 0, 0));
            } else {
                assert!(c.measures > 0 && c.allocations > 0);
            }
        }
        let partial = pixels.borrow().pixels().to_vec();
        assert!(before != partial, "{op} did not update");
        if op == "color" {
            assert_eq!(sibling.widget().allocation().x, x);
        } else {
            assert!(sibling.widget().allocation().x > x, "{op} did not move the next label");
        }
        root.queue_draw()?;
        settle()?;
        assert!(partial == pixels.borrow().pixels(), "{op} left stale pixels");
    }
    root.detach_frame_clock();
    root.destroy();
    Ok(())
}

#[test]
fn rd04_scale_change_refreshes_existing_child() -> Result {
    let win = OffscreenWindow::with_environment(&window_group::WindowEnvironment::new())?;
    let label = Label::new("Scale");
    let ctx = label.widget().get_style_context()?;
    win.add_child(&OwnedWidget::new(label.clone()))?;
    win.widget().show_all()?;
    for factor in [1, 2, 1] {
        let scale = scaling::ScaleFactor::new(factor, 1)?;
        win.render_at_scale(scale)?;
        assert_eq!(label.widget().get_scale_factor()?, scale);
        assert_eq!(ctx.get_scale(), factor as i32);
        assert_eq!(win.get_pixbuf()?.unwrap().dimensions().width(), win.widget().allocated_width() as u32 * factor);
    }
    win.widget().destroy();
    Ok(())
}

#[test]
fn layout_and_paint_are_independent_on_realized_widgets() -> Result {
    use geometry::PixelRect;
    use widget_layout::{WidgetAxisAllocation, WidgetLayoutAxis};

    struct Tile(std::cell::Cell<i32>);
    impl widget::WidgetClass for Tile {
        fn adjust_size_allocation(&self, _: &WidgetState, axis: WidgetLayoutAxis, mut a: WidgetAxisAllocation)
            -> std::result::Result<WidgetAxisAllocation, ToolkitError>
        {
            if axis == WidgetLayoutAxis::Horizontal {
                a.position += self.0.get();
                a.size = 12;
            }
            Ok(a)
        }
    }

    let tile = Rc::new(Tile(std::cell::Cell::new(4)));
    let child = WidgetState::with_class(tile.clone());
    child.set_has_window(false)?;
    let win = OffscreenWindow::with_environment(&window_group::WindowEnvironment::new())?;
    let host = WidgetBox::new(Horizontal, 0);
    host.pack_start(OwnedWidget::new(child.clone()), true, true, 0)?;
    win.add_child(&OwnedWidget::new(host.clone()))?;
    let root = win.widget();
    root.show_all()?;
    let dims = PixelDimensions::new(96, 20)?;
    win.render_at_size(dims)?;
    assert!(child.get_realized() && child.get_mapped());
    let clips = Rc::new(RefCell::new(Vec::new()));
    let log = clips.clone();
    root.connect_draw(move |e| {
        log.borrow_mut().push(e.context.clip);
        false
    })?;
    host.widget().connect_draw(|e| {
        e.context.fill(e.context.clip, RgbaPixel::WHITE).unwrap();
        false
    })?;
    child.connect_draw(|e| {
        e.context.fill(e.context.clip, RgbaPixel::BLACK).unwrap();
        true
    })?;
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    let clock = GdkFrameClock::new();
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels.clone(), dims.bounds())))?;
    let mut settle = frame_driver(&clock, &root);
    root.queue_draw()?;
    settle()?;
    clips.take();
    assert_eq!(pixels.borrow().pixel(5, 4), Some(RgbaPixel::BLACK));
    #[cfg(feature = "render-diagnostics")]
    widget::RenderCounts::take();
    for step in ["area", "whole", "allocate", "resize", "mixed", "move"] {
        match step {
            "area" => child.queue_draw_area(1, 2, 3, 4)?,
            "whole" => child.queue_draw()?,
            "allocate" => child.queue_allocate()?,
            "resize" => child.queue_resize()?,
            "mixed" => {
                child.queue_draw_area(1, 2, 3, 4)?;
                child.queue_resize()?;
            }
            _ => { tile.0.set(70); child.queue_allocate()?; }
        }
        settle()?;
        let damage = clips.take();
        #[cfg(feature = "render-diagnostics")]
        {
            let c = widget::RenderCounts::take();
            println!("RD03 {step} {c:?}");
            if matches!(step, "area" | "whole") {
                assert_eq!((c.layout_requests, c.measures, c.allocations), (0, 0, 0));
            } else if matches!(step, "resize" | "mixed") {
                assert!(c.measures > 0);
            } else {
                assert_eq!(c.measures, 0, "{step}");
            }
            if matches!(step, "allocate" | "resize") {
                assert_eq!((c.paint_requests, c.draw_callbacks, c.offscreen_paints), (0, 0, 0));
            }
        }
        let old = PixelRect::new(4, 0, 12, 20)?;
        match step {
            "area" | "mixed" => assert_eq!(damage, [PixelRect::new(5, 2, 3, 4)?]),
            "whole" => assert_eq!(damage, [old]),
            "move" => {
                assert_eq!(damage.len(), 2);
                assert!(damage.contains(&old) && damage.contains(&PixelRect::new(70, 0, 12, 20)?));
                assert_eq!(pixels.borrow().pixel(5, 4), Some(RgbaPixel::WHITE));
                assert_eq!(pixels.borrow().pixel(71, 4), Some(RgbaPixel::BLACK));
            }
            _ => assert!(damage.is_empty(), "{step} repainted {damage:?}"),
        }
    }
    let partial = pixels.borrow().pixels().to_vec();
    root.queue_draw()?;
    settle()?;
    assert!(partial == pixels.borrow().pixels(), "stale pixels after moving the tile");
    root.detach_frame_clock();
    root.destroy();
    Ok(())
}

#[test]
fn layout_and_paint_refresh_text_at_unchanged_geometry() -> Result {
    let win = OffscreenWindow::with_environment(&window_group::WindowEnvironment::new())?;
    let label = Label::new("1111");
    let host = WidgetBox::new(Horizontal, 0);
    host.pack_start(OwnedWidget::new(label.clone()), true, true, 0)?;
    host.widget().connect_draw(|e| {
        e.context.fill(e.context.clip, RgbaPixel::WHITE).unwrap();
        false
    })?;
    win.add_child(&OwnedWidget::new(host))?;
    let root = win.widget();
    root.show_all()?;
    let dims = PixelDimensions::new(120, 40)?;
    win.render_at_size(dims)?;
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    let clock = GdkFrameClock::new();
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels.clone(), dims.bounds())))?;
    let mut settle = frame_driver(&clock, &root);
    root.queue_draw()?;
    settle()?;
    let bounds = label.widget().allocation();
    let before = pixels.borrow().pixels().to_vec();
    label.set_text("8888")?;
    settle()?;
    let partial = pixels.borrow().pixels().to_vec();
    assert_eq!(bounds, label.widget().allocation());
    assert!(before != partial, "text change did not paint");
    root.queue_draw()?;
    settle()?;
    assert!(partial == pixels.borrow().pixels(), "stale text");
    root.detach_frame_clock();
    root.destroy();
    Ok(())
}

#[test]
fn clipped_requests_preserve_retained_pixels() -> Result {
    let root = WidgetState::new();
    root.show()?;
    root.size_allocate(GdkRectangle { x: 0, y: 0, width: 32, height: 32 })?;
    root.set_retain_drawing(true)?;
    let draws = Rc::new(std::cell::Cell::new(0));
    let seen = draws.clone();
    root.connect_draw(move |_| { seen.set(seen.get() + 1); true })?;
    let dims = PixelDimensions::new(32, 32)?;
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    let target = WidgetDrawContext::new(pixels, dims.bounds());
    root.draw(&target)?;
    root.queue_draw_region(&[])?;
    root.queue_draw_area(32, 0, 3, 3)?;
    root.draw(&target)?;
    assert_eq!(draws.get(), 1);
    // A direct draw may refresh the cache between identical invalidations.
    for expected in [2, 3] {
        root.queue_draw_area(31, 0, 3, 3)?;
        root.draw(&target)?;
        assert_eq!(draws.get(), expected);
    }
    root.destroy();
    Ok(())
}

#[test]
fn paint_burst_preserves_gaps_and_defers_draw_callback_requests() -> Result {
    use geometry::PixelRect;
    use std::cell::Cell;

    let root = WidgetState::new();
    root.show()?;
    root.set_mapped(true)?;
    root.size_allocate(GdkRectangle { x: 0, y: 0, width: 100, height: 60 })?;
    let dims = PixelDimensions::new(100, 60)?;
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    let clock = GdkFrameClock::new();
    let clips = Rc::new(RefCell::new(Vec::new()));
    let again = Rc::new(Cell::new(false));
    let (log, requeue) = (clips.clone(), again.clone());
    root.connect_draw(move |draw| {
        log.borrow_mut().push(draw.context.clip);
        if requeue.replace(false) {
            draw.widget.queue_draw_area(42, 30, 3, 2).unwrap();
        }
        true
    })?;
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels, dims.bounds())))?;
    let mut time = 0;
    let mut drive = || -> std::result::Result<bool, Box<dyn std::error::Error>> {
        time = time.max(clock.get_frame_time()?) + 20_000;
        let ran = clock.drive_at(time)?;
        if let Some(e) = root.take_frame_error() { return Err(e.into()); }
        Ok(ran)
    };
    root.queue_draw()?;
    assert!(drive()?);
    assert!(!drive()?);
    clips.take();

    #[cfg(feature = "render-diagnostics")]
    widget::RenderCounts::take();
    root.queue_draw_region(&[])?;
    root.queue_draw_area(100, 2, 1, 10)?;
    root.queue_draw_area(-20, -20, 5, 5)?;
    let empty_woke_clock = drive()?;
    assert!(clips.borrow().is_empty());
    #[cfg(feature = "render-diagnostics")]
    let empty = widget::RenderCounts::take();

    for _ in 0..64 { root.queue_draw_area(-2, 0, 12, 10)?; }
    root.queue_draw_area(5, 0, 10, 10)?;
    root.queue_draw_area(80, 50, 4, 4)?;
    root.queue_draw_area(98, 58, 8, 8)?;
    again.set(true);
    assert!(drive()?);
    let first = clips.take();
    assert_eq!(first.len(), 3);
    assert!(first.contains(&PixelRect::new(0, 0, 15, 10)?));
    assert!(first.contains(&PixelRect::new(80, 50, 4, 4)?));
    assert!(first.contains(&PixelRect::new(98, 58, 2, 2)?));
    assert!(drive()?);
    assert_eq!(clips.take(), [PixelRect::new(42, 30, 3, 2)?]);
    assert!(!drive()?);
    #[cfg(feature = "render-diagnostics")]
    {
        let burst = widget::RenderCounts::take();
        println!("RD02 empty={empty:?} burst_and_followup={burst:?}");
        assert_eq!(empty, widget::RenderCounts::default());
        assert_eq!(burst.paint_requests, 2);
        assert_eq!(burst.paint_tree_walks, 2);
        assert_eq!(burst.offscreen_paints, 2);
        assert_eq!(burst.damaged_pixels, 170 + 6);
    }
    assert!(!empty_woke_clock, "fully clipped damage woke the clock");
    root.detach_frame_clock();
    root.destroy();
    Ok(())
}

#[cfg(feature = "render-diagnostics")]
#[test]
fn render_counts_keep_surfaces_and_frames_separate() -> Result {
    use widget::RenderCounts;

    let dims = PixelDimensions::new(80, 40)?;
    let clock = GdkFrameClock::new();
    let labels = [Label::new("A"), Label::new("B")];
    RenderCounts::take();
    for label in &labels {
        let root = label.widget();
        root.show()?;
        root.set_mapped(true)?;
        root.size_allocate(GdkRectangle { x: 0, y: 0, width: 80, height: 40 })?;
        let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
        root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels, dims.bounds())))?;
        root.queue_draw()?;
    }
    let a = labels[0].widget();
    let b = labels[1].widget();
    let mut settle = frame_driver(&clock, &a);
    settle()?;
    let initial = RenderCounts::take();
    assert!(initial.measures > 0 && initial.allocations >= 2 && initial.draw_callbacks >= 2);

    // Overlap counts once on A. The same coordinates on B and on the next
    // frame of A each count again, even if their final pixels are unchanged.
    a.queue_draw_area(0, 0, 10, 10)?;
    a.queue_draw_area(5, 0, 10, 10)?;
    b.queue_draw_area(0, 0, 10, 10)?;
    settle()?;
    a.queue_draw_area(0, 0, 10, 10)?;
    settle()?;
    assert_eq!(RenderCounts::take(), RenderCounts {
        paint_requests: 3, paint_tree_walks: 3, offscreen_paints: 3, draw_callbacks: 3,
        damaged_pixels: 150 + 100 + 100, ..Default::default()
    });
    for _ in 0..3 { a.queue_resize()?; }
    settle()?;
    let c = RenderCounts::take();
    assert_eq!((c.layout_requests, c.layout_tree_walks), (1, 1));
    settle()?;
    assert_eq!(RenderCounts::take(), RenderCounts::default());
    for label in &labels {
        label.widget().detach_frame_clock();
        label.widget().destroy();
    }
    Ok(())
}

#[test]
fn file_preview_repaints_only_changed_content() -> Result {
    for variant in theme::ThemeVariant::ALL {
        preview_baseline(variant)?;
    }
    Ok(())
}

fn preview_baseline(variant: theme::ThemeVariant) -> Result {
    use hex_toolkit::{color::RgbProfile, image::ImagePixels};
    use std::sync::Arc;

    // A local style provider on the pane alone misses the thumbnail and caption.
    fn bind(obj: &OwnedWidget, style: &StyleEngine) -> Result {
        style.bind_context(&obj.widget_state().get_style_context()?);
        for child in obj.all_children()? { bind(&child, style)?; }
        Ok(())
    }

    let win = Window::new();
    win.install_base_header_bar(Some("Files"), true)?;
    let tree = TreeView::new()?;
    let preview = FilePreview::new()?;
    let pane = preview.split(&tree, OwnedWidget::new(tree.clone()), 200)?;
    let style = StyleEngine::new(Theme::for_variant(variant));
    win.set_child(Some(&OwnedWidget::new(pane.clone())))?;
    bind(&OwnedWidget::new(win.clone()), &style)?;
    let root = win.widget();
    root.show_all()?;
    root.size_allocate(GdkRectangle { x: 0, y: 0, width: 660, height: 420 })?;
    map_visible(&OwnedWidget::new(win.clone()))?;
    let clips = Rc::new(RefCell::new(Vec::new()));
    let log = clips.clone();
    root.connect_draw(move |e| {
        e.context.fill(e.context.clip, RgbaPixel::WHITE).unwrap();
        log.borrow_mut().push(e.context.clip);
        false
    })?;
    let dims = PixelDimensions::new(660, 420)?;
    let clock = GdkFrameClock::new();
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    let context = WidgetDrawContext::new(pixels.clone(), dims.bounds());
    assert_eq!(context.device_scale(), scaling::ScaleFactor::new(1, 1)?);
    root.attach_frame_clock(&clock, Some(context))?;
    let mut settle = frame_driver(&clock, &root);
    root.queue_draw()?;
    settle()?;
    clips.take();

    let allocations = Rc::new(std::cell::Cell::new(0));
    let count = allocations.clone();
    root.connect_size_allocate(move |_| count.set(count.get() + 1))?;
    let image = |surface| Arc::new(ImagePixels::new(surface, RgbProfile::Srgb));
    let first = image(CpuSurface::new(PixelDimensions::new(160, 100)?, RgbaPixel::BLACK)?);
    let other = image(CpuSurface::new(first.dimensions(), RgbaPixel::WHITE)?);
    let duplicate = image(other.surface().clone());
    let mut edited = duplicate.surface().clone();
    edited.fill_rect(geometry::PixelRect::new(16, 19, 8, 6)?, RgbaPixel::BLACK);
    let tall = image(CpuSurface::new(PixelDimensions::new(90, 300)?, RgbaPixel::BLACK)?);
    for (step, next) in [
        ("load", Some(first.clone())), ("repeat", Some(first)),
        ("replace", Some(other)), ("duplicate", Some(duplicate.clone())),
        ("edit", Some(image(edited))), ("resize", Some(tall)), ("clear", None), ("empty", None)
    ] {
        #[cfg(feature = "render-diagnostics")]
        let before = {
            widget::RenderCounts::take();
            pixels.borrow().pixels().to_vec()
        };
        if let Some(next) = next { preview.set_pixels(Some(next))?; } else { preview.clear()?; }
        settle()?;
        assert_eq!(allocations.get(), 0, "{step} reallocated the window");
        let damage = clips.take();
        let unchanged = matches!(step, "repeat" | "duplicate" | "empty");
        if unchanged {
            assert!(damage.is_empty(), "{step} repainted {damage:?}");
            if step == "duplicate" { assert!(Arc::ptr_eq(&preview.pixels().unwrap(), &duplicate)); }
        } else {
            assert!(!damage.is_empty());
        }
        let pane = preview.widget().allocation();
        assert!(damage.iter().all(|r| r.x() >= i64::from(pane.x) && r.width() < pane.width as u32),
            "{step} repainted beyond the content {damage:?}");
        if matches!(step, "replace" | "edit") {
            assert_eq!(damage.len(), 1);
            let expected = if step == "edit" { (8, 6) } else { (160, 100) };
            assert_eq!((damage[0].width(), damage[0].height()), expected);
        }
        let partial = pixels.borrow().pixels().to_vec();
        #[cfg(feature = "render-diagnostics")]
        {
            let counts = widget::RenderCounts::take();
            let changed = before.iter().zip(&partial).filter(|(a, b)| a != b).count() as u64;
            let area: u64 = damage.iter().map(|r| u64::from(r.width()) * u64::from(r.height())).sum();
            assert_eq!(counts.damaged_pixels, area, "{step} inconsistent root clips");
            assert!(changed <= area, "{step} changed more pixels than damaged");
            if unchanged {
                assert_eq!(counts, widget::RenderCounts::default(), "{step}");
            } else {
                assert!(changed > 0, "{step} left the previous image on screen");
                assert_eq!(counts.offscreen_paints, 1, "{step}");
            }
            if step == "edit" { assert_eq!(changed, 48); }
            if matches!(step, "load" | "resize" | "clear") {
                assert_eq!((counts.layout_requests, counts.layout_tree_walks), (1, 1), "{step}");
            }
            if matches!(step, "replace" | "edit") {
                assert_eq!((counts.layout_requests, counts.measures, counts.allocations), (0, 0, 0));
            }
            println!("RD01 {}", serde_json::json!({
                "widget": "FilePreview", "step": step, "theme": variant.label(),
                "build": if cfg!(debug_assertions) { "debug" } else { "release" },
                "backend": "offscreen-cpu", "scale": 1, "native_presentations": null,
                "paint_requests": counts.paint_requests, "layout_requests": counts.layout_requests,
                "paint_tree_walks": counts.paint_tree_walks,
                "draw_callbacks": counts.draw_callbacks, "measures": counts.measures,
                "allocations": counts.allocations, "window_allocations": allocations.get(),
                "offscreen_paints": counts.offscreen_paints, "clips": damage.len(),
                "damaged_pixels": area, "changed_pixels": changed,
            }));
        }
        // Compare every step, including no-ops. Exclude reference work from both samples.
        root.queue_draw()?;
        settle()?;
        assert!(clips.take().contains(&dims.bounds()), "missing full reference for {step}");
        assert!(partial == pixels.borrow().pixels(), "stale pixels after {variant:?} {step}");
        allocations.set(0);
    }
    // Translucent panes still need the window gradient under the image.
    pane.widget().set_opacity(0.5);
    // Establish a full translucent baseline on this offscreen window.
    root.queue_draw()?;
    settle()?;
    preview.set_pixels(Some(duplicate))?;
    settle()?;
    let partial = pixels.borrow().pixels().to_vec();
    root.queue_draw()?;
    settle()?;
    assert!(partial == pixels.borrow().pixels(), "missing backdrop under translucent preview");
    root.detach_frame_clock();
    root.destroy();
    Ok(())
}

#[cfg(feature = "render-diagnostics")]
#[test]
fn rd06_repeated_values() -> Result {
    use std::sync::Arc;
    let data = Arc::new(image::ImagePixels::new(
        CpuSurface::new(PixelDimensions::new(48, 32)?, RgbaPixel::BLACK)?, color::RgbProfile::Srgb));
    let image = image::Image::new_from_pixels(data.clone());
    let label = Label::new("Sample");
    let host = WidgetBox::new(Horizontal, 8);
    host.add(OwnedWidget::new(image.clone()))?;
    host.add(OwnedWidget::new(label.clone()))?;
    let root = host.widget();
    root.show_all()?;
    root.size_allocate(GdkRectangle { x: 0, y: 0, width: 200, height: 48 })?;
    map_visible(&OwnedWidget::new(host.clone()))?;
    let dims = PixelDimensions::new(200, 48)?;
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    let clock = GdkFrameClock::new();
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels, dims.bounds())))?;
    let mut settle = frame_driver(&clock, &root);
    settle()?;
    let properties = Rc::new(RefCell::new(Vec::new()));
    let log = properties.clone();
    image.connect_property_notify(move |p| log.borrow_mut().push(*p));
    let names = Rc::new(RefCell::new(Vec::new()));
    let log = names.clone();
    label.connect_property_notify(move |name| log.borrow_mut().push(name));
    widget::RenderCounts::take();
    image.set_from_pixels(Some(data.clone()))?;
    settle()?;
    assert_eq!(widget::RenderCounts::take(), widget::RenderCounts::default(), "image");
    assert!(properties.take().contains(&image::ImageProperty::Pixels));
    label.set_text("Sample")?;
    label.set_attributes(None)?;
    settle()?;
    assert_eq!(widget::RenderCounts::take(), widget::RenderCounts::default(), "label");
    assert_eq!(names.take(), ["label", "attributes"]);
    label.set_markup("<b>Sample</b>")?;
    settle()?;
    assert!(widget::RenderCounts::take().offscreen_paints > 0);
    label.set_markup("<b>Sample</b>")?;
    settle()?;
    assert_eq!(widget::RenderCounts::take(), widget::RenderCounts::default());
    assert!(label.set_markup("<b>").is_err());
    assert!(label.set_markup("<b>").is_err());
    image.clear()?;
    settle()?;
    widget::RenderCounts::take();
    image.clear()?;
    settle()?;
    assert_eq!(widget::RenderCounts::take(), widget::RenderCounts::default(), "clear");
    root.destroy();
    Ok(())
}

#[test]
fn rd06_list_row_damage() -> Result {
    use gdk_event::{GdkEvent, GdkEventPayload, GdkEventPoint, GdkEventType, GdkPointerEvent};
    let list = ListBox::new();
    let win = Window::new();
    win.set_child(Some(&OwnedWidget::new(list.clone())))?;
    let root = win.widget();
    let style = StyleEngine::new(Theme::light());
    style.bind_context(&list.widget().get_style_context()?);
    let mut rows = Vec::new();
    for title in ["First", "Second", "Third", "Fourth", "Fifth"] {
        let row = list.insert(OwnedWidget::new(Label::new(title)), -1)?;
        style.bind_context(&row.widget().get_style_context()?);
        rows.push(row);
    }
    root.show_all()?;
    root.size_allocate(GdkRectangle { x: 0, y: 0, width: 240, height: 240 })?;
    map_visible(&OwnedWidget::new(win.clone()))?;
    let dims = PixelDimensions::new(240, 240)?;
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    let clock = GdkFrameClock::new();
    let clips = Rc::new(RefCell::new(Vec::new()));
    let log = clips.clone();
    root.connect_draw(move |e| {
        log.borrow_mut().push(e.context.clip);
        e.context.fill(e.context.clip, RgbaPixel::WHITE).unwrap();
        false
    })?;
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels.clone(), dims.bounds())))?;
    let mut settle = frame_driver(&clock, &root);
    root.queue_draw()?;
    settle()?;
    let activations = Rc::new(std::cell::Cell::new(0));
    let count = activations.clone();
    list.connect_row_activated(move |_| count.set(count.get() + 1));
    for (op, affected) in [
        ("enter", &[0usize][..]), ("motion", &[0, 3]), ("repeat", &[]),
        ("select", &[0]), ("switch", &[0, 3]), ("same", &[]),
        ("click", &[3]), ("activate", &[]), ("clear", &[3]), ("empty", &[]),
    ] {
        clips.take();
        #[cfg(feature = "render-diagnostics")]
        widget::RenderCounts::take();
        match op {
            "select" => list.select_row(Some(&rows[0]))?,
            "switch" | "same" => list.select_row(Some(&rows[3]))?,
            "click" => list.click_row(&rows[3], 1)?,
            "activate" => list.select_and_activate(&rows[3])?,
            "clear" | "empty" => list.select_row(None)?,
            _ => {
                let enter = op == "enter";
                let row = &rows[if enter { 0 } else { 3 }];
                let a = row.widget().allocation();
                let position = GdkEventPoint { x: 10., y: f64::from(a.y + a.height / 2) };
                let pointer = GdkPointerEvent { position, ..Default::default() };
                let mut e = GdkEvent::new(if enter { GdkEventType::EnterNotify } else { GdkEventType::MotionNotify });
                e.set_payload(if enter {
                    GdkEventPayload::Crossing { pointer, subwindow: None, mode: 0, detail: 0, focus: false }
                } else { GdkEventPayload::Motion { pointer, is_hint: false } })?;
                list.widget().emit_event(&e, true);
                assert!(row.widget().get_state_flags().contains(WidgetStateFlags::PRELIGHT));
            }
        }
        settle()?;
        let areas = clips.take();
        #[cfg(feature = "render-diagnostics")]
        {
            let counts = widget::RenderCounts::take();
            println!("RD06 {op} {counts:?}");
            if affected.is_empty() { assert_eq!(counts, widget::RenderCounts::default(), "{op}"); }
            assert_eq!((counts.measures, counts.allocations), (0, 0), "{op}");
        }
        assert_eq!(areas.len(), affected.len(), "{op}: {areas:?}");
        for &i in affected {
            let a = rows[i].widget().allocation();
            assert!(areas.iter().any(|r| r.x() == i64::from(a.x) && r.y() == i64::from(a.y)
                && r.width() == a.width as u32 && r.height() == a.height as u32), "{op}: {areas:?}");
        }
        let partial = pixels.borrow().pixels().to_vec();
        root.queue_draw()?;
        settle()?;
        assert!(partial == pixels.borrow().pixels(), "stale pixels after {op}: {areas:?}");
    }
    assert_eq!(activations.get(), 2);
    assert!(list.selected_rows().is_empty());
    root.destroy();
    Ok(())
}

#[test]
fn rd06_list_selection_preserves_signals_and_row_ownership() -> Result {
    let list = ListBox::new();
    let a = list.insert(OwnedWidget::new(Label::new("A")), -1)?;
    let b = list.insert(OwnedWidget::new(Label::new("B")), -1)?;
    let changes = Rc::new(std::cell::Cell::new(0));
    let count = changes.clone();
    list.connect_selected_rows_changed(move |list| {
        for row in list.rows() {
            assert_eq!(row.is_selected(), row.widget().get_state_flags().contains(WidgetStateFlags::SELECTED));
        }
        count.set(count.get() + 1);
    });
    for mode in [ListSelectionMode::Single, ListSelectionMode::Browse, ListSelectionMode::Multiple] {
        list.set_selection_mode(mode)?;
        list.select_row(Some(&a))?;
        list.select_row(Some(&b))?;
        list.select_row(Some(&b))?;
        assert_eq!(a.is_selected(), mode == ListSelectionMode::Multiple);
        assert!(b.is_selected());
        assert_eq!(changes.take(), 2);
        list.unselect_row(&b)?;
        list.select_row(None)?;
        assert_eq!(changes.take(), if mode == ListSelectionMode::Multiple { 2 } else { 1 });
    }
    list.select_row(Some(&a))?;
    list.remove(&a)?;
    let other = ListBox::new();
    other.insert(OwnedWidget::new(a.clone()), -1)?;
    assert!(!a.is_selected());
    assert!(list.select_row(Some(&a)).is_err());
    Ok(())
}

#[cfg(feature = "render-diagnostics")]
#[test]
fn text_view_damage() -> Result {
    use hex_toolkit::gdk_event::{GdkEvent, GdkEventPayload, GdkEventType};
    let view = TextView::new()?;
    let buffer = view.get_buffer();
    buffer.set_text("First row of words\nA second line of text\nThird line\nAnother longer row of text for reference\nAnd a fifth line")?;
    buffer.place_cursor(buffer.iter_at_offset(1)?)?;
    let host = WidgetBox::new(Horizontal, 0);
    host.set_homogeneous(true)?;
    let root = host.widget();
    root.connect_draw(|e| { e.context.fill(e.context.clip, RgbaPixel::WHITE).unwrap(); false })?;
    let scroll = ScrolledWindow::new()?;
    scroll.add(OwnedWidget::new(view.clone()))?;
    host.add(OwnedWidget::new(scroll.clone()))?;
    let style = StyleEngine::new(Theme::light());
    style.bind_context(&view.widget().get_style_context()?);
    root.show_all()?;
    map_visible(&OwnedWidget::new(host.clone()))?;
    let dims = PixelDimensions::new(640, 320)?;
    root.size_allocate(GdkRectangle { x: 0, y: 0, width: 640, height: 320 })?;
    let clock = GdkFrameClock::new();
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels.clone(), dims.bounds())))?;
    let mut settle = frame_driver(&clock, &root);
    let mut focus = GdkEvent::new(GdkEventType::FocusChange);
    focus.set_payload(GdkEventPayload::Focus { in_: true })?;
    view.widget().send_focus_change(&focus, true);
    root.queue_draw()?;
    settle()?;
    let mut check = |max_pixels: u64, layout_allowed: bool| -> Result {
        settle()?;
        let counts = widget::RenderCounts::take();
        assert!(counts.offscreen_paints <= 1, "{counts:?}");
        assert!(counts.damaged_pixels <= max_pixels, "{counts:?}");
        if !layout_allowed { assert_eq!(counts.allocations, 0, "{counts:?}"); }
        compare_full(&root, &pixels, &mut settle)?;
        reset_counts();
        Ok(())
    };
    reset_counts();
    buffer.set_modified(false);
    view.scroll_to_iter(buffer.iter_at_line(1), 0., false, 0., 0.)?;
    check(0, false)?;
    buffer.place_cursor(buffer.iter_at_line_offset(2, 1))?;
    check(256, false)?;
    buffer.select_range(buffer.iter_at_line_offset(2, 4), buffer.iter_at_line_offset(2, 1))?;
    check(700, false)?;
    view.commit_text("test")?;
    check(2_000, true)?;
    // An insertion shifts the suffix. Appending leaves the entire prefix untouched.
    view.commit_text("a")?;
    check(1_600, true)?;
    buffer.place_cursor(buffer.snapshot().forward_to_line_end(buffer.iter_at_line(2))?)?;
    check(256, false)?;
    view.commit_text("a")?;
    check(512, true)?;
    buffer.select_range(buffer.iter_at_line_offset(0, 3), buffer.iter_at_line(0))?;
    check(850, false)?;
    buffer.place_cursor(buffer.snapshot().forward_to_line_end(buffer.iter_at_line(2))?)?;
    check(850, false)?;
    view.set_cursor_visible(false)?;
    check(256, false)?;
    view.set_cursor_visible(true)?;
    view.commit_text(&"words ".repeat(28))?;
    check(640 * 200, true)?;
    view.commit_text("a")?;
    check(512, true)?;
    buffer.set_text("**Test** العربي abc\nSecond row\n*Third*")?;
    view.set_markdown(true)?;
    check(640 * 320 * 3, true)?;
    buffer.place_cursor(buffer.iter_at_offset(2)?)?;
    check(640 * 80, true)?;
    for i in 3..16 {
        buffer.place_cursor(buffer.iter_at_offset(i)?)?;
        check(256, false)?;
    }
    root.destroy();
    Ok(())
}

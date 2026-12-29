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

fn exercise(name: &str, subject: OwnedWidget) -> Result {
    // Leave room for controls with a focus outline beyond their allocation.
    let host = WidgetBox::new(Horizontal, 24);
    host.set_homogeneous(true)?;
    let root = host.widget();
    let control = subject.widget_state();
    let unrelated = Label::new("Unrelated");
    host.add(subject.clone())?;
    host.add(OwnedWidget::new(unrelated.clone()))?;
    let style = StyleEngine::new(Theme::light());
    style.bind_context(&control.get_style_context()?);
    root.show()?;
    unrelated.widget().show()?;
    control.show()?;
    map_visible(&OwnedWidget::new(host.clone()))?;
    let dims = PixelDimensions::new(800, 240)?;
    root.size_allocate(GdkRectangle { x: 0, y: 0, width: 800, height: 240 })?;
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
        if hover {
            control.set_state_flags(WidgetStateFlags::PRELIGHT, false)?;
        } else {
            control.unset_state_flags(WidgetStateFlags::PRELIGHT)?;
        }
        settle()?;
        let events = log.take();
        assert!(events.iter().any(|(k, _)| *k == "target"), "{name} missing draw {events:?}");
        assert!(events.iter().all(|(k, r)| *k != "sibling" && (*k != "root" || r.right() <= i64::from(unrelated.widget().allocation().x))), "{name} excess damage {events:?}");
    }
    settle()?;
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

check!(Label, Label::new("Name"));
check!(Button, Button::new("Save"));
check!(ToggleButton, ToggleButton::new("Pinned"));
check!(CheckButton, CheckButton::new("Remember"));
check!(RadioButton, RadioButton::new("Home"));
check!(RadioBox, RadioBox::new(Some("Location"))?);
check!(Frame, Frame::new(Some("Example"))?);
check!(SectionHeading, SectionHeading::new("Details"));
check!(ComboBoxModel, ComboBoxModel::new(ListModel::<String>::new())?);
check!(LinkButton, LinkButton::new("https://example.org")?);
check!(SearchEntry, SearchEntry::new(|| 0)?);
check!(Entry, Entry::new("Test")?);
check!(SpinButton, SpinButton::with_range(1., 100., 1.)?);
check!(AcceleratorLabel, AcceleratorLabel::new("Open", AcceleratorPolicy::default())?);
check!(Scale, Scale::new(Horizontal, None)?);
check!(Scrollbar, Scrollbar::new(Horizontal, None)?);
check!(ScaleButton, ScaleButton::new(icon_set::IconSize::SMALL_TOOLBAR.0, 0., 100., 1., &[], None)?);
check!(VolumeButton, VolumeButton::new(None)?);
check!(HeaderBar, HeaderBar::new()?);
check!(Paned, Paned::new(WidgetLayoutAxis::Horizontal));
check!(Expander, Expander::new(Some("Details"))?);
check!(FontButton, FontButton::new(default_font_map())?);
check!(FontChooser, FontChooser::new(default_font_map())?);
check!(FontChooserWidget, FontChooserWidget::new(default_font_map())?);
check!(FileChooserButton, FileChooserButton::new(None, FileChooserAction::Open, MainContext::new(), FilterMimeDatabase::default())?);
check!(FileChooserWidget, FileChooserWidget::new(FileChooserAction::Open, MainContext::new(), FilterMimeDatabase::default())?);
check!(PlacesSidebar, PlacesSidebar::new(Default::default())?);
check!(AppChooserWidget, AppChooserWidget::new(None, &Default::default())?);
check!(AppChooserButton, AppChooserButton::new(None, &Default::default())?);
check!(MenuShell, MenuShell::new(&MenuEnvironment::default()));
check!(MenuBar, MenuBar::new(&MenuEnvironment::default()));
check!(RadioMenuItem, RadioMenuItem::new(None)?);
check!(SlidingController, SlidingController::new(&MenuEnvironment::default()));
check!(Toolbar, Toolbar::new(&ToolEnvironment::new()));
check!(ToolItem, ToolItem::new(&ToolEnvironment::new())?);
check!(ToolButton, ToolButton::new(&ToolEnvironment::new(), None, Some("Open"))?);
check!(MenuToolButton, MenuToolButton::new(&ToolEnvironment::new(), None, Some("Open"))?);
check!(RadioToolButton, RadioToolButton::new(&ToolEnvironment::new(), None)?);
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
check!(ComboBox, ComboBox::new()?);
check!(ComboBoxText, ComboBoxText::new()?);
check!(Calendar, Calendar::new()?);
check!(ModelButton, ModelButton::new()?);
check!(ColorButton, ColorButton::new()?);
check!(ColorChooser, ColorChooser::new()?);
check!(TextView, TextView::new()?);
check!(FilePreview, FilePreview::new()?);
check!(TreeView, TreeView::new()?);
check!(CellView, CellView::new()?);
check!(IconView, IconView::new()?);
check!(StackSwitcher, StackSwitcher::new()?);
check!(StackSidebar, StackSidebar::new()?);
check!(MenuItem, MenuItem::new()?);
check!(CheckMenuItem, CheckMenuItem::new()?);
check!(SeparatorMenuItem, SeparatorMenuItem::new()?);
check!(ImageMenuItem, ImageMenuItem::new()?);
check!(ActionBar, ActionBar::new()?);
check!(SearchBar, SearchBar::new()?);
check!(Statusbar, Statusbar::new()?);
check!(InfoBar, InfoBar::new()?);
check!(ScrolledWindow, ScrolledWindow::new()?);
check!(Switch, Switch::new());
check!(MenuButton, MenuButton::new());
check!(LevelBar, LevelBar::new());
#[test]
fn progress_bar() -> Result {
    let bar = ProgressBar::new();
    bar.set_fraction(0.5);
    let result = exercise("ProgressBar", OwnedWidget::new(bar.clone()));
    if let Some(err) = bar.take_class_error() { return Err(err.into()); }
    result
}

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
    const STYLE_PROVIDER_PRIORITY_USER: u32 = 800;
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
    if let Some(e) = bar.take_class_error() { return Err(e.into()); }
    root.destroy();
    Ok(())
}
check!(Spinner, Spinner::new());
check!(ListBox, ListBox::new());
check!(ListBoxRow, ListBoxRow::new());
check!(Notebook, Notebook::new());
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
check!(LockButton, LockButton::new(&MainContext::new(), None)?);

// Top levels own their surface, so test a small explicit invalidation after
// the initial layout. There is no sibling to attach beside these windows.
fn exercise_window(subject: OwnedWidget) -> Result {
    let root = subject.widget_state();
    let dims = PixelDimensions::new(800, 560)?;
    root.show_all()?;
    root.size_allocate(GdkRectangle { x: 0, y: 0, width: 800, height: 560 })?;
    map_visible(&subject)?;
    let log = Rc::new(RefCell::new(Vec::new()));
    let seen = log.clone();
    root.connect_draw(move |e| {
        seen.borrow_mut().push(e.context.clip);
        false
    })?;
    let clock = GdkFrameClock::new();
    let pixels = Rc::new(RefCell::new(CpuSurface::new(dims, RgbaPixel::WHITE)?));
    root.attach_frame_clock(&clock, Some(WidgetDrawContext::new(pixels, dims.bounds())))?;
    let mut settle = frame_driver(&clock, &root);
    root.queue_draw()?;
    settle()?;
    assert!(log.take().contains(&dims.bounds()));
    root.queue_draw_area(30, 40, 20, 20)?;
    settle()?;
    assert_eq!(log.take(), [geometry::PixelRect::new(30, 40, 20, 20)?]);
    settle()?;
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

window!(Window, Window::new());
window!(OffscreenWindow, OffscreenWindow::new()?);
window!(DialogWindow, DialogWindow::new(Some("Settings"), false)?);
window!(Assistant, Assistant::new()?);
window!(AboutDialog, AboutDialog::new()?);
window!(MessageDialog, MessageDialog::new(None, MessageType::Info, MessageButtons::Ok, "Hello")?);
window!(ColorChooserDialog, ColorChooserDialog::new(None, None)?);
window!(FontChooserDialog, FontChooserDialog::new(None, None, default_font_map())?);
window!(FileChooserDialog, FileChooserDialog::new(None, None, FileChooserAction::Open, MainContext::new(), FilterMimeDatabase::default(), &[])?);
window!(ShortcutsWindow, ShortcutsWindow::new(&EventRuntime::new(MainContext::new()), AcceleratorPolicy::default(), || 0)?);
window!(ApplicationWindow, {
    let runtime = application::ApplicationRuntime::with_display_manager(&GdkNativeDisplayManager::new());
    let app = Application::new(None, &runtime)?;
    app.register()?;
    ApplicationWindow::new(&app)?
});
window!(AppChooserDialog, AppChooserButton::new(Some("text/plain"), &Default::default())?.open_dialog()?);
window!(Plug, Plug::new(&WindowEnvironment::new(), 0)?);

fn recent(context: &MainContext) -> std::result::Result<RecentEnvironment, ToolkitError> {
    let file = std::env::temp_dir().join(format!("hextk-damage-{}.xbel", std::process::id()));
    RecentEnvironment::new(MainLoop::new(context.clone()), None, Some(file))
}

check!(RecentChooserWidget, {
    let ctx = MainContext::new();
    let env = recent(&ctx)?;
    ctx.wait_future(RecentChooserWidget::new(&env, Default::default()), std::time::Duration::from_secs(5))??
});
window!(RecentChooserDialog, {
    let ctx = MainContext::new();
    let env = recent(&ctx)?;
    ctx.wait_future(RecentChooserDialog::new(None, None, &env, Default::default(), &[]), std::time::Duration::from_secs(5))??
});

#[test]
fn menu_surface() -> Result {
    let menu = Menu::new(&MenuEnvironment::default())?;
    menu.shell().insert(&MenuItem::new_with_label("Save")?, 0)?;
    exercise_window(OwnedWidget::new(menu.toplevel().unwrap()))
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

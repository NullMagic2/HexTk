//! One named regression per standardized base, grouped as in the widget report.
use super::*;

window!(Window, Window::new());
check!(Label, Label::new("Name"));
check!(SectionHeading, SectionHeading::new("Details"));
check!(Button, Button::new("Save"));
check!(ToggleButton, ToggleButton::new("Pinned"));
check!(CheckButton, CheckButton::new("Remember"));
check!(RadioButton, RadioButton::new("Home"));
check!(RadioBox, RadioBox::new(Some("Location"))?);
check!(Frame, Frame::new(Some("Example"))?);
check!(ComboBox, ComboBox::new()?);
check!(ComboBoxText, ComboBoxText::new()?);
check!(Paned, Paned::new(WidgetLayoutAxis::Horizontal));
check!(Calendar, Calendar::new()?);
check!(ColorPalette, ColorPalette::new(&[("Red", GdkRgba::parse("#ff0000")?)])?);
check!(LinkButton, LinkButton::new("https://example.org")?);
check!(Switch, Switch::new());
check!(MenuButton, MenuButton::new());
check!(ModelButton, ModelButton::new()?);
check!(LockButton, LockButton::new(&MainContext::new(), None)?);
check!(ScaleButton, ScaleButton::new(icon_set::IconSize::SMALL_TOOLBAR.0, 0., 100., 1., &[], None)?);
check!(VolumeButton, VolumeButton::new(None)?);
check!(ColorButton, ColorButton::new()?);
check!(FontButton, FontButton::new(default_font_map())?);
check!(AppChooserButton, AppChooserButton::new(None, &Default::default())?);
check!(Entry, Entry::new("Test")?);
check!(SearchEntry, SearchEntry::new(|| 0)?);
check!(TextView, TextView::new()?);
check!(SpinButton, SpinButton::with_range(1., 100., 1.)?);
check!(AcceleratorLabel, {
    let policy = AcceleratorPolicy::default();
    let label = AcceleratorLabel::new("Save As…", policy.clone())?;
    label.set_accel(policy.parse("<Control><Shift>s")?)?;
    label
});
check!(ShortcutLabel, ShortcutLabel::new(Some("<Control><Shift>s"), AcceleratorPolicy::default())?);
check!(Scale, Scale::with_range(Horizontal, 0., 100., 1.)?);
check!(LevelBar, LevelBar::new());
#[test]
#[allow(non_snake_case)]
fn ProgressBar() -> Result {
    let bar = ProgressBar::new();
    bar.set_fraction(0.5);
    let result = exercise("ProgressBar", OwnedWidget::new(bar.clone()));
    if let Some(err) = bar.take_class_error() { return Err(err.into()); }
    result
}
check!(Scrollbar, Scrollbar::new(Horizontal, None)?);
check!(Spinner, Spinner::new());
check!(HeaderBar, HeaderBar::new()?);
window!(ApplicationWindow, {
    let runtime = application::ApplicationRuntime::with_display_manager(&GdkNativeDisplayManager::new());
    let app = Application::new(None, &runtime)?;
    app.register()?;
    ApplicationWindow::new(&app)?
});
window!(DialogWindow, DialogWindow::new(Some("Settings"), false)?);
window!(MessageDialog, MessageDialog::new(None, MessageType::Info, MessageButtons::Ok, "Hello")?);
window!(AboutDialog, AboutDialog::new()?);
window!(Assistant, Assistant::new()?);
window!(ShortcutsWindow, ShortcutsWindow::new(&EventRuntime::new(MainContext::new()), AcceleratorPolicy::default(), || 0)?);
check!(FileChooserWidget, FileChooserWidget::new(FileChooserAction::Open, MainContext::new(), FilterMimeDatabase::default())?);
check!(PlacesSidebar, PlacesSidebar::new(PlacesCatalog { places: vec![
    Place::entry("Home", Some(PlaceLocation::from_uri("file:///home")?), PlaceKind::Home, "user-home-symbolic"),
] })?);
check!(FilePreview, FilePreview::new()?);
window!(FileChooserDialog, FileChooserDialog::new(None, None, FileChooserAction::Open, MainContext::new(), FilterMimeDatabase::default(), &[])?);
check!(AppChooserWidget, AppChooserWidget::new(None, &Default::default())?);
window!(AppChooserDialog, AppChooserButton::new(Some("text/plain"), &Default::default())?.open_dialog()?);
check!(ColorChooser, ColorChooser::new()?);
window!(ColorChooserDialog, ColorChooserDialog::new(None, None)?);
check!(ColorEditor, ColorEditor::new()?);
check!(ColorFan, ColorFan::new()?);
check!(ColorSwatch, ColorSwatch::new(GdkRgba::parse("#ff343e")?)?);
check!(FontChooser, FontChooser::new(default_font_map())?);
check!(FontChooserWidget, FontChooserWidget::new(default_font_map())?);
window!(FontChooserDialog, FontChooserDialog::new(None, None, default_font_map())?);
check!(ListBox, ListBox::new());
check!(ListBoxRow, ListBoxRow::new());
check!(TreeView, TreeView::new()?);
check!(IconView, IconView::new()?);
check!(Notebook, Notebook::new());
check!(MenuBar, MenuBar::new(&MenuEnvironment::default()));
check!(SlidingController, SlidingController::new(&MenuEnvironment::default()));
#[test]
#[allow(non_snake_case)]
fn Menu() -> Result {
    let menu = Menu::new(&MenuEnvironment::default())?;
    menu.shell().insert(&MenuItem::new_with_label("Save")?, 0)?;
    exercise_window(OwnedWidget::new(menu.toplevel().unwrap()))
}
check!(MenuShell, MenuShell::new(&MenuEnvironment::default()));
check!(MenuItem, MenuItem::new()?);
check!(RadioMenuItem, RadioMenuItem::new(None)?);
check!(Statusbar, Statusbar::new()?);
check!(RadioToolButton, RadioToolButton::new(&ToolEnvironment::new(), None)?);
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

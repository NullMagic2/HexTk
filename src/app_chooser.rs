//! Application chooser records, categorized chooser widget, dialog, and combo button.

use crate::alignment::Alignment;
use crate::box_layout::BoxOrientation;
use crate::dialog::{DialogWindow, ResponseId};
use crate::entry::Entry;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::file_chooser::FileLocation;
use crate::file_filter::{FilterMimeSearchPath, FilterMimeSnapshot};
use crate::icon_set::IconSize;
use crate::icon_theme::IconTheme;
use crate::image::{Image, ImageGicon, ImageIconProvider, ImagePixels};
use crate::menu::Menu;
use crate::separator::Separator;
use crate::signal::{HandlerId, Signal};
use crate::uri_launcher::{DesktopAppRegistry, DesktopDirectories};
use crate::widget::{Button, Label, WidgetChange, WidgetError, WidgetState};
use crate::widget_box::WidgetBox;
use crate::widget_object::{OwnedWidget, WidgetObject};
use crate::window::Window;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::Arc;

const SPACING: i16 = 6;
const DIALOG_TITLE: &str = "Select Application";
const UNKNOWN_MIME: &str = "application/octet-stream";
const DEFAULT_APP_ICON: &str = "application-x-executable";
const ICON_SUFFIXES: [&str; 3] = [".png", ".xpm", ".svg"];

fn chooser_err(kind: ErrorKind, detail: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Chooser, kind, detail)
}
fn dialog_err(e: impl std::fmt::Debug) -> ToolkitError {
    ToolkitError::from_debug(ErrorDomain::Dialog, ErrorKind::InvalidArgument, e)
}
fn required(v: &str) -> Result<(), ToolkitError> {
    if v.is_empty() { Err(chooser_err(ErrorKind::InvalidText, "invalid app chooser text")) } else { Ok(()) }
}
fn writable(w: &WidgetState) -> Result<(), ToolkitError> {
    if w.is_destroyed() { Err(chooser_err(ErrorKind::Destroyed, "app chooser destroyed")) } else { Ok(()) }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppInfo {
    pub id: String,
    pub display_name: String,
    pub executable: Option<String>,
    pub icon: Option<String>,
    pub should_show: bool,
}

impl AppInfo {
    pub fn new(id: &str, display_name: &str, executable: Option<&str>) -> Result<Self, ToolkitError> {
        let app = Self {
            id: id.into(), display_name: display_name.into(),
            executable: executable.map(str::to_owned), icon: None, should_show: true,
        };
        validate_app(&app)?;
        Ok(app)
    }

    pub fn with_icon(mut self, icon: Option<&str>) -> Self { self.icon = icon.map(str::to_owned); self }

    pub fn gicon(&self) -> Arc<ImageGicon> {
        let themed = |n: &str| ImageGicon::Themed(Arc::from(vec![Arc::<str>::from(n)]));
        Arc::new(match self.icon.as_deref().filter(|i| !i.is_empty()) {
            Some(p) if std::path::Path::new(p).is_absolute() => ImageGicon::File(std::path::PathBuf::from(p)),
            Some(n) => themed(ICON_SUFFIXES.iter().find_map(|s| n.strip_suffix(s)).unwrap_or(n)),
            None => themed(DEFAULT_APP_ICON),
        })
    }
}

fn validate_app(app: &AppInfo) -> Result<(), ToolkitError> {
    required(&app.id)?;
    required(&app.display_name)?;
    app.executable.as_deref().map_or(Ok(()), required)
}

fn application_button(app: &AppInfo, size: IconSize, provider: Option<Rc<dyn ImageIconProvider>>) -> Result<Button, ToolkitError> {
    let btn = Button::new(&app.display_name);
    let fallback = AppInfo { icon: None, ..app.clone() };
    let img = Image::new_from_gicon(Some(app.gicon()), size, provider.clone())
        .or_else(|_| Image::new_from_gicon(Some(fallback.gicon()), size, provider)).ok();
    if let Some(img) = img {
        img.widget().set_visible(true)?;
        btn.set_always_show_image(true)?;
        btn.set_image(Some(&img))?;
    }
    Ok(btn)
}

#[derive(Clone, Debug, Default)]
pub struct AppAssociations {
    pub description: Option<String>,
    pub default: Option<String>,
    pub recommended: Vec<String>,
    pub fallback: Vec<String>,
}

#[derive(Clone)]
pub struct AppCatalog(Rc<RefCell<CatalogState>>);

struct CatalogState {
    apps: BTreeMap<String, AppInfo>,
    associations: BTreeMap<String, AppAssociations>,
    opens_nothing: BTreeSet<String>,
    directories: DesktopDirectories,
    registry: Option<Rc<DesktopAppRegistry>>,
    mime: Option<Option<FilterMimeSnapshot>>,
}

impl Default for AppCatalog {
    fn default() -> Self { Self::from_desktop_files(DesktopDirectories::from_environment()) }
}

impl AppCatalog {
    pub fn from_desktop_files(directories: DesktopDirectories) -> Self {
        Self(Rc::new(RefCell::new(CatalogState {
            apps: BTreeMap::new(), associations: BTreeMap::new(), opens_nothing: BTreeSet::new(),
            directories, registry: None, mime: None,
        })))
    }

    pub fn associations(&self, content_type: &str) -> Option<AppAssociations> {
        self.load(Some(content_type));
        self.0.borrow().associations.get(content_type).cloned()
    }

    fn load(&self, content_type: Option<&str>) {
        let mut s = self.0.borrow_mut();
        let s = &mut *s;
        let registry = match &s.registry {
            Some(r) => r.clone(),
            None => {
                let built = Rc::new(DesktopAppRegistry::new(&s.directories));
                let apps = built.applications();
                s.opens_nothing = apps.iter().filter(|a| !a.opens_files).map(|a| a.id.clone()).collect();
                s.apps = apps.into_iter().filter_map(|a| {
                    let info = AppInfo {
                        id: a.id, display_name: a.name,
                        executable: a.executable.filter(|b| !b.is_empty()),
                        icon: a.icon, should_show: a.should_show,
                    };
                    validate_app(&info).ok()?;
                    Some((info.id.clone(), info))
                }).collect();
                s.associations.clear();
                s.registry = Some(built.clone());
                built
            }
        };
        let Some(ct) = content_type.filter(|m| !m.is_empty()) else { return; };
        if s.associations.contains_key(ct) { return; }
        let dirs = &s.directories;
        let snap = s.mime.get_or_insert_with(|| {
            let mdirs: Vec<_> = dirs.data.iter().map(|b| b.join("mime")).collect();
            FilterMimeSearchPath::from_mime_directories(&mdirs).and_then(|sp| sp.load()).ok()
        });
        let description = snap.as_ref().map(|sn| sn.search_path.content_type_description(&sn.database, ct));
        let known = |ids: Vec<String>| ids.into_iter().filter(|id| s.apps.contains_key(id)).collect();
        s.associations.insert(ct.to_owned(), AppAssociations {
            description,
            default: registry.default_for_type(ct).filter(|id| s.apps.contains_key(id)),
            recommended: known(registry.recommended_for_type(ct)),
            fallback: known(registry.fallback_for_type(ct)),
        });
    }

    pub fn set_as_last_used_for_type(&self, id: &str, content_type: &str) {
        self.load(Some(content_type));
        let mut s = self.0.borrow_mut();
        if !s.apps.contains_key(id) || content_type.is_empty() { return; }
        if let Some(cur) = s.registry.take() {
            if cur.set_as_last_used_for_type(id, content_type).is_err() { s.registry = Some(cur); }
        }
        let links = s.associations.entry(content_type.to_owned()).or_default();
        links.recommended.retain(|e| e != id);
        links.recommended.insert(0, id.to_owned());
    }
}

pub trait AppChooser {
    fn get_app_info(&self) -> Option<AppInfo>;
    fn get_content_type(&self) -> Option<String>;
    fn refresh(&self) -> Result<(), ToolkitError>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AppSection { Default, Recommended, Fallback, Other }

#[derive(Clone)]
pub struct AppChooserRow { pub app: AppInfo, pub section: AppSection, pub button: Button }

struct ChooserState {
    default_text: Option<String>,
    show_all: bool,
    show_default: bool,
    show_fallback: bool,
    show_other: bool,
    show_recommended: bool,
    selected: Option<AppInfo>,
    rows: Vec<AppChooserRow>,
}

struct ChooserInner {
    root: WidgetBox,
    holder: Alignment,
    catalog: AppCatalog,
    content_type: Option<String>,
    state: RefCell<ChooserState>,
    selected: Signal<AppInfo>,
    activated: Signal<AppInfo>,
    popup: Signal<(AppInfo, Menu)>,
    changed: Signal<&'static str>,
}

#[derive(Clone)]
pub struct AppChooserWidget(Rc<ChooserInner>);

impl WidgetObject for AppChooserWidget {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.root.forall_children() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.root.show_all_children() }
}

macro_rules! chooser_bool_props {
    ($($get:ident, $set:ident => $field:ident, $name:literal;)*) => {$(
        pub fn $get(&self) -> bool { self.0.state.borrow().$field }
        pub fn $set(&self, value: bool) -> Result<(), ToolkitError> {
            writable(&self.widget())?;
            {
                let mut s = self.0.state.borrow_mut();
                if s.$field == value { return Ok(()); }
                s.$field = value;
            }
            self.widget().notify_property($name);
            self.0.changed.emit(&$name);
            self.refresh()
        }
    )*};
}

impl AppChooserWidget {
    pub fn new(content_type: Option<&str>, catalog: &AppCatalog) -> Result<Self, ToolkitError> {
        if let Some(m) = content_type { required(m)?; }
        let root = WidgetBox::new(BoxOrientation::Vertical, SPACING);
        root.widget().set_constructed_type("GtkAppChooserWidget", "appchooser");
        let holder = Alignment::new(0.0, 0.0, 1.0, 1.0)?;
        root.add(OwnedWidget::new(holder.clone()))?;
        let chooser = Self(Rc::new(ChooserInner {
            root, holder, catalog: catalog.clone(), content_type: content_type.map(str::to_owned),
            state: RefCell::new(ChooserState {
                default_text: None, show_all: false, show_default: false, show_fallback: false,
                show_other: false, show_recommended: true, selected: None, rows: Vec::new(),
            }),
            selected: Signal::new(), activated: Signal::new(), popup: Signal::new(), changed: Signal::new(),
        }));
        let weak = Rc::downgrade(&chooser.0);
        let _ = chooser.widget().connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(inner)) = (c, weak.upgrade()) {
                inner.selected.disconnect_all();
                inner.activated.disconnect_all();
                inner.popup.disconnect_all();
                inner.changed.disconnect_all();
            }
        });
        chooser.refresh()?;
        Ok(chooser)
    }

    pub fn widget(&self) -> WidgetState { self.0.root.widget() }
    pub fn rows(&self) -> Vec<AppChooserRow> { self.0.state.borrow().rows.clone() }

    pub fn select_application(&self, id: &str) -> Result<(), ToolkitError> {
        writable(&self.widget())?;
        let sel = self.0.state.borrow().rows.iter().find(|r| r.app.id == id).map(|r| r.app.clone())
            .ok_or_else(|| chooser_err(ErrorKind::NotFound, "unknown app chooser application"))?;
        if self.get_app_info().is_some_and(|a| a.id == sel.id) { return Ok(()); }
        self.0.state.borrow_mut().selected = Some(sel.clone());
        self.0.selected.emit(&sel);
        Ok(())
    }

    pub fn activate_application(&self, id: &str) -> Result<(), ToolkitError> {
        self.widget().ensure_interactive()?;
        self.select_application(id)?;
        let sel = self.get_app_info().filter(|a| a.id == id)
            .ok_or_else(|| chooser_err(ErrorKind::NotFound, "unknown app chooser application"))?;
        self.0.activated.emit(&sel);
        Ok(())
    }

    pub fn populate_popup(&self, id: &str, menu: &Menu) -> Result<(), ToolkitError> {
        writable(&self.widget())?;
        let app = self.rows().into_iter().find(|r| r.app.id == id).map(|r| r.app)
            .ok_or_else(|| chooser_err(ErrorKind::NotFound, "unknown app chooser application"))?;
        self.0.popup.emit(&(app, menu.clone()));
        Ok(())
    }

    pub fn get_default_text(&self) -> Option<String> { self.0.state.borrow().default_text.clone() }
    pub fn set_default_text(&self, value: Option<&str>) -> Result<(), ToolkitError> {
        writable(&self.widget())?;
        let value = value.map(str::to_owned);
        {
            let mut s = self.0.state.borrow_mut();
            if s.default_text == value { return Ok(()); }
            s.default_text = value;
        }
        self.widget().notify_property("default-text");
        self.0.changed.emit(&"default-text");
        self.refresh()
    }

    chooser_bool_props! {
        get_show_all, set_show_all => show_all, "show-all";
        get_show_fallback, set_show_fallback => show_fallback, "show-fallback";
        get_show_other, set_show_other => show_other, "show-other";
        get_show_recommended, set_show_recommended => show_recommended, "show-recommended";
    }

    crate::signal_methods! {
        pub connect connect_application_selected(&AppInfo) => [0.selected];
        pub connect connect_application_activated(&AppInfo) => [0.activated];
    }

    pub fn connect_populate_popup(&self, cb: impl Fn(&(AppInfo, Menu)) + 'static) -> HandlerId { self.0.popup.connect(cb) }
    pub fn connect_changed(&self, cb: impl Fn(&&'static str) + 'static) -> HandlerId { self.0.changed.connect(cb) }
    pub fn disconnect(&self, id: HandlerId) -> bool {
        self.0.selected.disconnect(id) || self.0.activated.disconnect(id)
            || self.0.popup.disconnect(id) || self.0.changed.disconnect(id)
    }
}

impl AppChooser for AppChooserWidget {
    fn get_app_info(&self) -> Option<AppInfo> { self.0.state.borrow().selected.clone() }
    fn get_content_type(&self) -> Option<String> { self.0.content_type.clone() }

    fn refresh(&self) -> Result<(), ToolkitError> {
        if self.widget().is_destroyed() { return Ok(()); }
        let (all, default, rec, fallback, other, mut empty_text) = {
            let s = self.0.state.borrow();
            (s.show_all, s.show_default, s.show_recommended, s.show_fallback, s.show_other, s.default_text.clone())
        };
        let (mut apps, mut excluded) = (Vec::new(), BTreeSet::new());
        self.0.catalog.load(self.0.content_type.as_deref());
        {
            let cat = self.0.catalog.0.borrow();
            let links = self.0.content_type.as_ref().and_then(|m| cat.associations.get(m));
            if empty_text.is_none() {
                let desc = links.and_then(|l| l.description.clone()).or_else(|| self.0.content_type.clone());
                empty_text = Some(format!("No applications found for “{}”.", desc.as_deref().unwrap_or("(null)")));
            }
            let typeless = self.0.content_type.is_none();
            let mut section = |ids: Vec<String>, cat_kind| {
                let mut rows: Vec<_> = ids.into_iter()
                    .filter(|id| !excluded.contains(id) && (typeless || !cat.opens_nothing.contains(id)))
                    .filter_map(|id| cat.apps.get(&id).filter(|a| a.should_show).cloned()).collect();
                rows.sort_by(|a, b| a.display_name.to_lowercase().cmp(&b.display_name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
                for app in rows { if excluded.insert(app.id.clone()) { apps.push((app, cat_kind)); } }
            };
            if default { section(links.and_then(|l| l.default.clone()).into_iter().collect(), AppSection::Default); }
            if rec || all { section(links.map(|l| l.recommended.clone()).unwrap_or_default(), AppSection::Recommended); }
            if fallback || all { section(links.map(|l| l.fallback.clone()).unwrap_or_default(), AppSection::Fallback); }
            if other || all { section(cat.apps.keys().cloned().collect(), AppSection::Other); }
        }
        let body = WidgetBox::new(BoxOrientation::Vertical, SPACING);
        let (mut rows, mut last_section) = (Vec::new(), None);
        for (app, section) in apps {
            if !all && last_section != Some(section) {
                let title = match section {
                    AppSection::Default => "Default Application",
                    AppSection::Recommended => "Recommended Applications",
                    AppSection::Fallback => "Related Applications",
                    AppSection::Other => "Other Applications",
                };
                body.add(OwnedWidget::new(Label::new(title)))?;
                last_section = Some(section);
            }
            let button = application_button(&app, IconSize::DIALOG, None)?;
            let (weak, id) = (Rc::downgrade(&self.0), app.id.clone());
            button.connect_clicked(move |_| { if let Some(i) = weak.upgrade() { let _ = AppChooserWidget(i).select_application(&id); } })?;
            body.add(OwnedWidget::new(button.clone()))?;
            rows.push(AppChooserRow { app, section, button });
        }
        if rows.is_empty() { body.add(OwnedWidget::new(Label::new(empty_text.unwrap_or_default())))?; }
        let selected = rows.first().map(|r| r.app.clone());
        let (prev, old) = {
            let mut s = self.0.state.borrow_mut();
            (std::mem::replace(&mut s.selected, selected.clone()), std::mem::replace(&mut s.rows, rows))
        };
        self.0.holder.set_child(Some(OwnedWidget::new(body)))?;
        drop(old);
        if let Some(sel) = selected.filter(|s| prev.as_ref().is_none_or(|o| o.id != s.id)) {
            self.0.selected.emit(&sel);
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct AppChooserDialogResponse { pub response: ResponseId, pub accepted: bool, pub application: Option<AppInfo> }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct AppChooserDialogFlags(u8);
impl AppChooserDialogFlags {
    pub const MODAL: Self = Self(1);
    pub(crate) const DESTROY_WITH_PARENT: Self = Self(2);
    pub(crate) const USE_HEADER_BAR: Self = Self(4);
    pub fn contains(self, flags: Self) -> bool { self.0 & flags.0 == flags.0 }
}
impl std::ops::BitOr for AppChooserDialogFlags {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self { Self(self.0 | rhs.0) }
}

struct ChooserDialogInner {
    dialog: DialogWindow,
    inner_box: WidgetBox,
    chooser: RefCell<Option<AppChooserWidget>>,
    heading: Label,
    heading_text: RefCell<Option<String>>,
    file: Option<FileLocation>,
    content_type: RefCell<Option<String>>,
    description: RefCell<Option<String>>,
    catalog: AppCatalog,
    search_entry: Entry,
    show_more: Button,
    show_more_clicked: Cell<bool>,
    response: Signal<AppChooserDialogResponse>,
    error: RefCell<Option<ToolkitError>>,
}

#[derive(Clone)]
pub struct AppChooserDialog(Rc<ChooserDialogInner>);

impl WidgetObject for AppChooserDialog {
    fn widget_state(&self) -> WidgetState { self.window().widget() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.window().forall_children() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.window().show_all_children() }
}

impl AppChooserDialog {
    pub(crate) fn new_for_content_type(
        parent: Option<&Window>,
        flags: AppChooserDialogFlags,
        content_type: &str,
        catalog: &AppCatalog,
        mime: Option<&FilterMimeSnapshot>,
    ) -> Result<Self, ToolkitError> {
        required(content_type)?;
        let dialog = Self::create(parent, flags, None, catalog)?;
        let desc = match mime {
            Some(sn) => sn.search_path.content_type_description(&sn.database, content_type),
            None => catalog.associations(content_type).and_then(|l| l.description).unwrap_or_else(|| content_type.to_owned()),
        };
        dialog.0.content_type.replace(Some(content_type.to_owned()));
        dialog.0.description.replace(Some(desc));
        dialog.construct_chooser()?;
        Ok(dialog)
    }

    fn create(parent: Option<&Window>, flags: AppChooserDialogFlags, file: Option<FileLocation>, catalog: &AppCatalog) -> Result<Self, ToolkitError> {
        let use_header = flags.contains(AppChooserDialogFlags::USE_HEADER_BAR);
        let dialog = match parent {
            Some(p) => DialogWindow::with_environment(Some(DIALOG_TITLE), use_header, &p.environment()),
            None => DialogWindow::new(Some(DIALOG_TITLE), use_header),
        }.map_err(dialog_err)?;
        let win = dialog.window();
        win.widget().set_constructed_type("GtkAppChooserDialog", "window");
        win.set_transient_for(parent).map_err(|_| chooser_err(ErrorKind::InvalidText, "invalid app chooser text"))?;
        win.set_destroy_with_parent(flags.contains(AppChooserDialogFlags::DESTROY_WITH_PARENT));
        if flags.contains(AppChooserDialogFlags::MODAL) { win.request_owned_modal(parent, true).map_err(dialog_err)?; }
        let heading = Label::new("");
        heading.set_line_wrap(true)?;
        heading.widget().set_visible(false)?;
        let search_entry = Entry::new("").map_err(dialog_err)?;
        search_entry.widget().set_no_show_all(true)?;
        let inner_box = WidgetBox::new(BoxOrientation::Vertical, SPACING);
        inner_box.widget().set_visible(true)?;
        let show_more = Button::new("View All Applications");
        show_more.widget().set_visible(true)?;
        let content = dialog.get_content_area();
        for (obj, expand) in [(OwnedWidget::new(heading.clone()), false), (OwnedWidget::new(search_entry.clone()), false), (OwnedWidget::new(inner_box.clone()), true)] {
            content.pack_start(obj, expand, true, 0)?;
        }
        dialog.add_button("_Cancel", ResponseId::CANCEL).map_err(dialog_err)?;
        dialog.add_button("_Select", ResponseId::OK).map_err(dialog_err)?;
        dialog.set_default_response(ResponseId::OK).map_err(dialog_err)?;
        dialog.set_response_sensitive(ResponseId::OK, false).map_err(dialog_err)?;
        let owner = Self(Rc::new(ChooserDialogInner {
            dialog, inner_box, chooser: RefCell::new(None), heading, heading_text: RefCell::new(None),
            file, content_type: RefCell::new(None), description: RefCell::new(None),
            catalog: catalog.clone(), search_entry, show_more, show_more_clicked: Cell::new(false),
            response: Signal::new(), error: RefCell::new(None),
        }));
        let w = Rc::downgrade(&owner.0);
        owner.0.dialog.connect_response(move |(_, r)| { if let Some(i) = w.upgrade() { AppChooserDialog(i).handle_response(*r); } });
        let w = Rc::downgrade(&owner.0);
        owner.0.show_more.connect_clicked(move |_| {
            if let Some(i) = w.upgrade() {
                let d = AppChooserDialog(i);
                if let Err(e) = d.show_more() { d.0.error.replace(Some(e)); }
            }
        })?;
        let w = Rc::downgrade(&owner.0);
        owner.0.search_entry.editable().connect_change(move |ev| {
            if ev.before.text != ev.after.text {
                if let Some(i) = w.upgrade() {
                    let d = AppChooserDialog(i);
                    if let Err(e) = d.search(&ev.after.text) { d.0.error.replace(Some(e)); }
                }
            }
        });
        owner.set_dialog_properties()?;
        Ok(owner)
    }

    fn construct_chooser(&self) -> Result<(), ToolkitError> {
        let ct = self.0.content_type.borrow().clone();
        let chooser = AppChooserWidget::new(ct.as_deref(), &self.0.catalog)?;
        chooser.set_show_fallback(true)?;
        chooser.widget().set_expand(crate::widget_layout::WidgetLayoutAxis::Vertical, true).map_err(dialog_err)?;
        chooser.widget().set_visible(true)?;
        self.0.inner_box.pack_start(OwnedWidget::new(chooser.clone()), true, true, 0)?;
        self.0.inner_box.pack_start(OwnedWidget::new(self.0.show_more.clone()), false, false, 0)?;
        let w = Rc::downgrade(&self.0);
        chooser.connect_application_selected(move |_| {
            if let Some(i) = w.upgrade() {
                let d = AppChooserDialog(i);
                if let Err(e) = d.sync_select_sensitivity() { d.0.error.replace(Some(e)); }
            }
        });
        let w = Rc::downgrade(&self.0);
        chooser.connect_application_activated(move |_| {
            if let Some(i) = w.upgrade() {
                if let Err(e) = i.dialog.response(ResponseId::OK) { i.error.replace(Some(dialog_err(e))); }
            }
        });
        let w = Rc::downgrade(&self.0);
        chooser.connect_changed(move |&prop| {
            if prop != "show-other" { return; }
            if let Some(i) = w.upgrade() {
                let show_other = i.chooser.borrow().as_ref().is_some_and(|c| c.get_show_other());
                if show_other || i.show_more_clicked.get() {
                    if let Err(e) = i.show_more.widget().set_visible(false) { i.error.replace(Some(e.into())); }
                }
            }
        });
        self.0.chooser.replace(Some(chooser));
        self.sync_select_sensitivity()?;
        self.set_dialog_properties()
    }

    fn sync_select_sensitivity(&self) -> Result<(), ToolkitError> {
        self.0.dialog.set_response_sensitive(ResponseId::OK, self.get_app_info().is_some()).map_err(dialog_err)
    }

    fn set_dialog_properties(&self) -> Result<(), ToolkitError> {
        let name = self.0.file.as_ref().and_then(|f| f.path().file_name().map(|n| n.to_string_lossy().into_owned()));
        let ct = self.0.content_type.borrow().clone();
        let (subtitle, empty) = match (name, ct) {
            (Some(n), _) => (Some(format!("Opening “{n}”.")), Some(format!("No applications found for “{n}”"))),
            (None, Some(ct)) => {
                let l = if ct == UNKNOWN_MIME { ct } else { self.0.description.borrow().clone().unwrap_or(ct) };
                (Some(format!("Opening “{l}” files.")), Some(format!("No applications found for “{l}” files")))
            }
            (None, None) => (None, None),
        };
        match self.0.dialog.get_header_bar() {
            Some(h) => { h.set_title(Some(DIALOG_TITLE)).map_err(dialog_err)?; h.set_subtitle(subtitle.as_deref()).map_err(dialog_err)?; }
            None => self.window().set_title(Some(DIALOG_TITLE))?,
        }
        if let Some(c) = self.get_widget() { c.set_default_text(empty.as_deref())?; }
        Ok(())
    }

    fn show_more(&self) -> Result<(), ToolkitError> {
        self.0.show_more_clicked.set(true);
        if let Some(c) = self.get_widget() {
            c.set_show_recommended(true)?; c.set_show_fallback(true)?; c.set_show_other(true)?;
        }
        self.0.show_more.widget().set_visible(false)?;
        Ok(())
    }

    fn search(&self, key: &str) -> Result<(), ToolkitError> {
        self.0.search_entry.widget().set_visible(!key.is_empty())?;
        let Some(c) = self.get_widget().filter(|_| !key.is_empty()) else { return Ok(()); };
        let folded = key.to_lowercase();
        let found = c.rows().into_iter().find(|r| {
            r.app.display_name.to_lowercase().contains(&folded) || r.app.executable.as_deref().is_some_and(|e| e.starts_with(key))
        });
        match found { Some(r) => c.select_application(&r.app.id), None => Ok(()) }
    }

    fn handle_response(&self, response: ResponseId) {
        let application = self.get_app_info();
        if response == ResponseId::OK {
            if let (Some(app), Some(ct)) = (&application, self.0.content_type.borrow().as_deref()) {
                self.0.catalog.set_as_last_used_for_type(&app.id, ct);
            }
        }
        self.0.response.emit(&AppChooserDialogResponse { response, accepted: response == ResponseId::OK, application });
    }

    pub fn dialog(&self) -> DialogWindow { self.0.dialog.clone() }
    pub fn window(&self) -> Window { self.0.dialog.window() }
    pub fn get_widget(&self) -> Option<AppChooserWidget> { self.0.chooser.borrow().clone() }
    pub fn get_gfile(&self) -> Option<FileLocation> { self.0.file.clone() }
    pub fn search_entry(&self) -> Entry { self.0.search_entry.clone() }
    pub fn show_more_button(&self) -> Button { self.0.show_more.clone() }
    pub fn take_error(&self) -> Option<ToolkitError> { self.0.error.borrow_mut().take() }
    pub fn get_heading(&self) -> Option<String> { self.0.heading_text.borrow().clone() }
    pub fn heading_label(&self) -> Label { self.0.heading.clone() }

    pub fn set_heading(&self, heading: Option<&str>) -> Result<(), ToolkitError> {
        writable(&self.window().widget())?;
        self.0.heading_text.replace(heading.map(str::to_owned));
        let markup = match heading.map(|h| self.0.heading.set_markup(h)) {
            Some(Err(e)) if e.has_tag("widget: invalid markup") || e.is(ErrorKind::InvalidText) => Err(e),
            Some(Err(e)) => return Err(e),
            _ => Ok(()),
        };
        self.0.heading.widget().set_visible(heading.is_some())?;
        self.window().widget().notify_property("heading");
        Ok(markup?)
    }

    pub fn respond(&self, accepted: bool) -> Result<(), ToolkitError> {
        if accepted && self.get_app_info().is_none() {
            return Err(chooser_err(ErrorKind::NotFound, "unknown app chooser application"));
        }
        self.0.dialog.response(if accepted { ResponseId::OK } else { ResponseId::CANCEL }).map_err(dialog_err)
    }

    crate::signal_methods! {
        pub connect connect_response(&AppChooserDialogResponse) => [0.response];
        pub disconnect disconnect_response => [0.response];
    }
}

impl AppChooser for AppChooserDialog {
    fn get_app_info(&self) -> Option<AppInfo> { self.get_widget().and_then(|c| c.get_app_info()) }
    fn get_content_type(&self) -> Option<String> { self.0.content_type.borrow().clone() }
    fn refresh(&self) -> Result<(), ToolkitError> {
        if let Some(c) = self.get_widget() { c.refresh()?; }
        self.sync_select_sensitivity()
    }
}

#[derive(Clone)]
#[allow(dead_code)]
enum CustomIcon { Pixels(Arc<ImagePixels>), Gicon(Arc<ImageGicon>) }

#[derive(Clone)]
struct CustomEntry { name: String, label: Option<String>, icon: Option<CustomIcon> }

#[derive(Clone)]
enum CustomRow { #[allow(dead_code)] Item(CustomEntry), Separator }

struct IconThemeBinding { theme: IconTheme, handler: HandlerId }
impl Drop for IconThemeBinding { fn drop(&mut self) { self.theme.disconnect_changed(self.handler); } }

struct ChooserButtonInner {
    root: WidgetBox,
    button: Button,
    holder: Alignment,
    catalog: AppCatalog,
    content_type: Option<String>,
    heading: RefCell<Option<String>>,
    show_default: Cell<bool>,
    show_dialog: Cell<bool>,
    custom: RefCell<Vec<CustomRow>>,
    selected: RefCell<Option<AppInfo>>,
    active_custom: RefCell<Option<String>>,
    dialog: RefCell<Option<AppChooserDialog>>,
    icon_provider: RefCell<Option<Rc<dyn ImageIconProvider>>>,
    icon_theme: RefCell<Option<IconThemeBinding>>,
    icon_error: RefCell<Option<ToolkitError>>,
    activated: Signal<String>,
    changed: Signal<&'static str>,
}

#[derive(Clone)]
pub struct AppChooserButton(Rc<ChooserButtonInner>);

impl WidgetObject for AppChooserButton {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.root.forall_children() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.root.show_all_children() }
}

impl AppChooserButton {
    pub fn new(content_type: Option<&str>, catalog: &AppCatalog) -> Result<Self, ToolkitError> {
        if let Some(ct) = content_type { required(ct)?; }
        let root = WidgetBox::new(BoxOrientation::Vertical, SPACING);
        root.widget().set_constructed_type("GtkAppChooserButton", "combobox");
        let button = Button::new("Choose Application");
        let holder = Alignment::new(0.0, 0.0, 1.0, 1.0)?;
        holder.widget().set_visible(false)?;
        root.add(OwnedWidget::new(button.clone()))?;
        root.add(OwnedWidget::new(holder.clone()))?;
        let chooser = Self(Rc::new(ChooserButtonInner {
            root, button, holder, catalog: catalog.clone(), content_type: content_type.map(str::to_owned),
            heading: RefCell::new(None), show_default: Cell::new(false), show_dialog: Cell::new(false),
            custom: RefCell::new(Vec::new()), selected: RefCell::new(None), active_custom: RefCell::new(None),
            dialog: RefCell::new(None), icon_provider: RefCell::new(None), icon_theme: RefCell::new(None),
            icon_error: RefCell::new(None), activated: Signal::new(), changed: Signal::new(),
        }));
        let retired = Rc::downgrade(&chooser.0);
        let _ = chooser.widget().connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(i)) = (c, retired.upgrade()) {
                i.activated.disconnect_all();
                i.changed.disconnect_all();
            }
        });
        let w = Rc::downgrade(&chooser.0);
        chooser.0.button.connect_clicked(move |_| {
            if let Some(i) = w.upgrade() { let _ = i.holder.widget().set_visible(!i.holder.widget().is_visible()); }
        })?;
        chooser.refresh()?;
        Ok(chooser)
    }

    pub fn widget(&self) -> WidgetState { self.0.root.widget() }
    pub fn button(&self) -> Button { self.0.button.clone() }
    pub fn get_heading(&self) -> Option<String> { self.0.heading.borrow().clone() }
    pub fn get_show_default_item(&self) -> bool { self.0.show_default.get() }
    pub fn get_show_dialog_item(&self) -> bool { self.0.show_dialog.get() }

    pub fn set_heading(&self, value: Option<&str>) -> Result<(), ToolkitError> {
        writable(&self.widget())?;
        let value = value.map(str::to_owned);
        self.widget().notify_property("heading");
        if *self.0.heading.borrow() == value { return Ok(()); }
        self.0.heading.replace(value.clone());
        let dialog = self.0.dialog.borrow().clone();
        if let Some(d) = dialog { d.set_heading(value.as_deref())?; }
        self.0.changed.emit(&"heading");
        Ok(())
    }

    pub fn set_show_default_item(&self, value: bool) -> Result<(), ToolkitError> { self.set_flag(&self.0.show_default, value, "show-default-item") }
    pub fn set_show_dialog_item(&self, value: bool) -> Result<(), ToolkitError> { self.set_flag(&self.0.show_dialog, value, "show-dialog-item") }

    fn set_flag(&self, flag: &Cell<bool>, value: bool, name: &'static str) -> Result<(), ToolkitError> {
        writable(&self.widget())?;
        if flag.replace(value) == value { return Ok(()); }
        self.widget().notify_property(name);
        self.0.changed.emit(&name);
        self.refresh()
    }

    fn install_icon_source(&self, provider: Option<Rc<dyn ImageIconProvider>>, theme: Option<IconThemeBinding>) -> Result<(), ToolkitError> {
        drop((self.0.icon_provider.replace(provider), self.0.icon_theme.replace(theme), self.0.icon_error.take()));
        self.rebuild(false)
    }

    pub fn set_icon_provider(&self, provider: Option<Rc<dyn ImageIconProvider>>) -> Result<(), ToolkitError> {
        self.install_icon_source(provider, None)
    }

    pub fn set_icon_theme(&self, theme: Option<&IconTheme>) -> Result<(), ToolkitError> {
        let Some(theme) = theme else { return self.set_icon_provider(None); };
        let w = Rc::downgrade(&self.0);
        let handler = theme.connect_changed(move |_| {
            if let Some(i) = w.upgrade() {
                let c = AppChooserButton(i);
                if let Err(e) = c.rebuild(false) { c.0.icon_error.replace(Some(e)); }
            }
        });
        self.install_icon_source(Some(Rc::new(theme.clone())), Some(IconThemeBinding { theme: theme.clone(), handler }))
    }

    pub fn append_separator(&self) -> Result<(), ToolkitError> {
        writable(&self.widget())?;
        self.0.custom.borrow_mut().push(CustomRow::Separator);
        self.rebuild(false)
    }

    pub fn set_active_custom_item(&self, name: &str) -> Result<(), ToolkitError> {
        writable(&self.widget())?;
        let item = self.0.custom.borrow().iter().find_map(|r| match r { CustomRow::Item(i) if i.name == name => Some(i.clone()), _ => None })
            .ok_or_else(|| chooser_err(ErrorKind::NotFound, "unknown app chooser custom item"))?;
        if self.0.active_custom.borrow().as_deref() == Some(name) { return Ok(()); }
        self.0.selected.replace(None);
        self.0.active_custom.replace(Some(name.to_owned()));
        self.0.button.set_label(item.label.as_deref().unwrap_or_default())?;
        self.0.holder.widget().set_visible(false)?;
        self.0.activated.emit(&name.to_owned());
        Ok(())
    }

    pub fn open_dialog(&self) -> Result<AppChooserDialog, ToolkitError> {
        let parent = self.widget().containing_window()?;
        let ct = self.0.content_type.as_deref().ok_or_else(|| chooser_err(ErrorKind::InvalidText, "invalid app chooser text"))?;
        let dialog = AppChooserDialog::new_for_content_type(parent.as_ref(), AppChooserDialogFlags::DESTROY_WITH_PARENT, ct, &self.0.catalog, None)?;
        if let Some(p) = &parent { dialog.window().inherit_modality(p).map_err(dialog_err)?; }
        dialog.set_heading(self.get_heading().as_deref())?;
        let (w, did, wd) = (Rc::downgrade(&self.0), dialog.window().owner_id(), dialog.dialog().downgrade());
        dialog.connect_response(move |resp| {
            if let Some(d) = wd.upgrade() { d.window().widget().destroy(); }
            if resp.accepted {
                if let (Some(i), Some(app)) = (w.upgrade(), resp.application.as_ref()) {
                    if i.dialog.borrow().as_ref().is_some_and(|d| d.window().owner_id() == did) {
                        let _ = AppChooserButton(i).select_app(app.clone());
                    }
                }
            }
        });
        self.0.dialog.replace(Some(dialog.clone()));
        dialog.window().widget().set_visible(true)?;
        Ok(dialog)
    }

    fn select_app(&self, app: AppInfo) -> Result<(), ToolkitError> {
        self.0.selected.replace(Some(app.clone()));
        self.0.active_custom.replace(None);
        self.0.button.set_label(&app.display_name)?;
        self.0.holder.widget().set_visible(false)?;
        Ok(())
    }

    fn rebuild(&self, select_first: bool) -> Result<(), ToolkitError> {
        self.0.catalog.load(self.0.content_type.as_deref());
        let apps = {
            let cat = self.0.catalog.0.borrow();
            let links = self.0.content_type.as_ref().and_then(|m| cat.associations.get(m));
            let mut ids = Vec::new();
            if self.get_show_default_item() { ids.extend(links.and_then(|l| l.default.clone())); }
            ids.extend(links.map(|l| l.recommended.clone()).unwrap_or_default());
            let mut seen = BTreeSet::new();
            ids.into_iter().filter(|id| seen.insert(id.clone()))
                .filter_map(|id| cat.apps.get(&id).filter(|a| a.should_show).cloned()).collect::<Vec<_>>()
        };
        let body = WidgetBox::new(BoxOrientation::Vertical, SPACING);
        body.widget().set_visible(true)?;
        let (mut icon_err, provider) = (None, self.0.icon_provider.borrow().clone());
        for app in &apps {
            let btn = application_button(app, IconSize::MENU, provider.clone())?;
            let (w, app) = (Rc::downgrade(&self.0), app.clone());
            btn.connect_clicked(move |_| { if let Some(i) = w.upgrade() { let _ = AppChooserButton(i).select_app(app.clone()); } })?;
            body.add(OwnedWidget::new(btn))?;
        }
        if self.get_show_dialog_item() && self.0.content_type.is_some() {
            body.add(OwnedWidget::new(Separator::new(BoxOrientation::Horizontal)))?;
            let btn = Button::new("Other application…");
            let w = Rc::downgrade(&self.0);
            btn.connect_clicked(move |_| { if let Some(i) = w.upgrade() { let _ = AppChooserButton(i).open_dialog(); } })?;
            body.add(OwnedWidget::new(btn))?;
        }
        for row in self.0.custom.borrow().clone() {
            match row {
                CustomRow::Separator => {
                    let sep = Label::new("────────");
                    sep.widget().set_sensitive(false)?;
                    body.add(OwnedWidget::new(sep))?;
                }
                CustomRow::Item(item) => {
                    let btn = Button::new(item.label.as_deref().unwrap_or_default());
                    btn.widget().set_visible(true)?;
                    let img = match item.icon.as_ref() {
                        Some(CustomIcon::Pixels(p)) => Some(Image::new_from_pixels(p.clone())),
                        Some(CustomIcon::Gicon(g)) => match Image::new_from_gicon(Some(g.clone()), IconSize::MENU, provider.clone()) {
                            Ok(i) => Some(i),
                            Err(e) => { icon_err.get_or_insert(e); None }
                        },
                        None => None,
                    };
                    if let Some(img) = img {
                        img.widget().set_visible(true)?;
                        btn.set_always_show_image(true)?;
                        btn.set_image(Some(&img))?;
                    }
                    let (w, name) = (Rc::downgrade(&self.0), item.name);
                    btn.connect_clicked(move |_| { if let Some(i) = w.upgrade() { let _ = AppChooserButton(i).set_active_custom_item(&name); } })?;
                    body.add(OwnedWidget::new(btn))?;
                }
            }
        }
        self.0.icon_error.replace(icon_err);
        self.0.holder.set_child(Some(OwnedWidget::new(body)))?;
        if select_first {
            if let Some(app) = apps.first() { self.select_app(app.clone())?; }
            else {
                self.0.selected.replace(None);
                self.0.active_custom.replace(None);
                self.0.button.set_label("Choose Application")?;
            }
        }
        Ok(())
    }

    pub fn connect_custom_item_activated(&self, name: Option<&str>, cb: impl Fn(&String) + 'static) -> HandlerId {
        let name = name.map(str::to_owned);
        self.0.activated.connect(move |d| { if name.as_ref().is_none_or(|n| n == d) { cb(d); } })
    }
    pub fn connect_changed(&self, cb: impl Fn(&&'static str) + 'static) -> HandlerId { self.0.changed.connect(cb) }
    pub fn disconnect(&self, id: HandlerId) -> bool { self.0.activated.disconnect(id) || self.0.changed.disconnect(id) }
}

impl AppChooser for AppChooserButton {
    fn get_app_info(&self) -> Option<AppInfo> { self.0.selected.borrow().clone() }
    fn get_content_type(&self) -> Option<String> { self.0.content_type.clone() }
    fn refresh(&self) -> Result<(), ToolkitError> { if self.widget().is_destroyed() { Ok(()) } else { self.rebuild(true) } }
}

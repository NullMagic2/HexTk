//! Application chooser records, categorized chooser widget, dialog, and combo button.

use crate::{CheckButton, Expander, ExpanderSlot, ScrolledWindow, ScrolledWindowPolicies, ScrolledWindowPolicy, TextEllipsizeMode};
use crate::widget::WidgetStateFlags;
use crate::alignment::Alignment;
use crate::box_layout::BoxOrientation;
use crate::dialog::{DialogWindow, ResponseId};
use crate::{Entry, SearchEntry};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::file_chooser::FileLocation;
use crate::file_filter::{FilterMimeSearchPath, FilterMimeSnapshot};
use crate::icon_set::IconSize;
use crate::icon_theme::IconTheme;
use crate::image::{Image, ImageGicon, ImageIconProvider};
use crate::menu::{ImageMenuItem, Menu, MenuEnvironment, MenuItem, SeparatorMenuItem};
use crate::menu_button::MenuButton;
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
const ROW_HEIGHT: i32 = 44;
const LIST_GAP: i16 = 3;
fn list_height(count: usize) -> i32 { ROW_HEIGHT * count.clamp(1, 4) as i32 }
const DIALOG_TITLE: &str = "Open with";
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
        Arc::new(match self.icon.as_deref().filter(|i| !i.is_empty()) {
            Some(p) if std::path::Path::new(p).is_absolute() && std::path::Path::new(p).is_file() => ImageGicon::File(p.into()),
            _ => {
                let mut names = Vec::new();
                if let Some(n) = self.icon.as_deref().filter(|n| !n.is_empty() && !n.contains('/')) {
                    names.push(Arc::from(ICON_SUFFIXES.iter().find_map(|s| n.strip_suffix(s)).unwrap_or(n)));
                }
                if let Some(id) = self.id.strip_suffix(".desktop").filter(|id| !id.is_empty() && !id.contains('/')) {
                    names.push(Arc::from(id));
                }
                names.push(Arc::from(DEFAULT_APP_ICON));
                names.dedup();
                ImageGicon::Themed(names.into())
            }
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
    if let Ok(img) = Image::new_from_gicon(Some(app.gicon()), size, provider) {
        img.set_use_fallback(true).map_err(dialog_err)?;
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

    pub fn set_default_for_type(&self, id: &str, content_type: &str) -> Result<(), ToolkitError> {
        self.load(Some(content_type));
        let mut state = self.0.borrow_mut();
        let registry = state.registry.as_ref().ok_or_else(|| chooser_err(ErrorKind::Unavailable, "no app registry"))?;
        registry.set_association(id, content_type, true)
            .map_err(|e| ToolkitError::from_debug(ErrorDomain::Chooser, ErrorKind::Io, e))?;
        state.registry = None;
        Ok(())
    }

    pub fn set_as_last_used_for_type(&self, id: &str, content_type: &str) {
        self.load(Some(content_type));
        let mut s = self.0.borrow_mut();
        if !s.apps.contains_key(id) || content_type.is_empty() { return; }
        if let Some(cur) = s.registry.take() {
            if cur.set_association(id, content_type, false).is_err() { s.registry = Some(cur); }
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
    show_fallback: bool,
    pending: Vec<(AppInfo, AppSection)>,
    primary_count: usize,
    query: String,
    previous: Option<String>,
    show_recommended: bool,
    selected: Option<AppInfo>,
    rows: Vec<AppChooserRow>,
}

struct ChooserInner {
    root: WidgetBox,
    holder: ScrolledWindow,
    primary: Alignment,
    more: Expander,
    show_more: Button,
    extra: ScrolledWindow,
    results: Alignment,
    empty: Label,
    heading: Label,
    divider: Separator,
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

fn chooser_label(text: &str, class: &str) -> Result<Label, ToolkitError> {
    let label = Label::new(text);
    label.set_xalign(0.0);
    label.widget().get_style_context()?.add_class(class)?;
    Ok(label)
}

fn row_button(button: &Button) -> Result<(), ToolkitError> {
    button.set_alignment(0.0, 0.5);
    button.set_image_spacing(12);
    let style = button.widget().get_style_context()?;
    style.add_class("flat")?;
    style.add_class("app-row")?;
    Ok(())
}

impl AppChooserWidget {
    pub fn new(content_type: Option<&str>, catalog: &AppCatalog) -> Result<Self, ToolkitError> {
        if let Some(m) = content_type { required(m)?; }
        let root = WidgetBox::new(BoxOrientation::Vertical, SPACING);
        root.widget().set_constructed_type("GtkAppChooserWidget", "appchooser");
        let heading = chooser_label("Recommended applications", "app-heading")?;
        let card = WidgetBox::new(BoxOrientation::Vertical, 0);
        let inset = WidgetBox::new(BoxOrientation::Vertical, LIST_GAP);
        inset.set_border_width(5);
        card.add(OwnedWidget::new(inset.clone()))?;
        card.widget().get_style_context()?.add_class("card")?;
        card.widget().connect_draw(|e| {
            let _ = crate::container::draw_css_box(&e.widget, &e.context, e.widget.allocation());
            false
        })?;
        let holder = Self::list_scroll()?;
        let extra = Self::list_scroll()?;
        let primary = Alignment::new(0.0, 0.0, 1.0, 1.0)?;
        let results = Alignment::new(0.0, 0.0, 1.0, 1.0)?;
        let empty = Label::new("No matching applications");
        empty.widget().set_no_show_all(true)?;
        empty.widget().set_size_request(-1, ROW_HEIGHT);
        let body = WidgetBox::new(BoxOrientation::Vertical, 0);
        body.pack_start(OwnedWidget::new(primary.clone()), false, true, 0)?;
        body.pack_start(OwnedWidget::new(results.clone()), false, true, 0)?;
        body.pack_start(OwnedWidget::new(empty.clone()), false, true, 0)?;
        body.widget().show_all()?;
        Self::attach_list(&holder, body)?;
        let more = Expander::new(None)?;
        let show_more = Button::new("All applications");
        row_button(&show_more)?;
        more.set_label_fill(true)?;

        more.set_label_widget(Some(OwnedWidget::new(show_more.clone())))?;
        more.set_child(ExpanderSlot::Content, Some(OwnedWidget::new(extra.clone())))?;
        let divider = Separator::new(BoxOrientation::Horizontal);
        divider.widget().set_size_request(-1, 1);
        for w in [heading.widget().clone(), holder.widget(), divider.widget(), more.widget()] {
            w.set_no_show_all(true)?;
        }
        show_more.widget().show_all()?;
        extra.widget().set_visible(true)?;
        inset.pack_start(OwnedWidget::new(holder.clone()), false, true, 0)?;
        inset.pack_start(OwnedWidget::new(divider.clone()), false, true, 0)?;
        inset.pack_start(OwnedWidget::new(more.clone()), false, true, 0)?;
        root.pack_start(OwnedWidget::new(heading.clone()), false, true, 0)?;
        root.pack_start(OwnedWidget::new(card), false, true, 0)?;
        let chooser = Self(Rc::new(ChooserInner {
            root, holder, primary, extra, results, empty, heading, more, show_more, divider,
            catalog: catalog.clone(), content_type: content_type.map(str::to_owned),
            state: RefCell::new(ChooserState {
                default_text: None, show_all: false, show_fallback: false,
                pending: Vec::new(), primary_count: 0, query: String::new(), previous: None, show_recommended: true, selected: None, rows: Vec::new(),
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
        let weak = Rc::downgrade(&chooser.0);
        chooser.0.show_more.connect_clicked(move |_| {
            if let Some(i) = weak.upgrade() { let _ = i.more.emit_activate(); }
        })?;
        let weak = Rc::downgrade(&chooser.0);
        chooser.0.more.connect_activate(move |_| {
            if let Some(i) = weak.upgrade() && !i.more.expanded() { let _ = AppChooserWidget(i).load_extra(); }
        });
        let weak = Rc::downgrade(&chooser.0);
        chooser.0.more.widget().connect_notify(Some("expanded"), move |_| {
            if let Some(i) = weak.upgrade() {
                let chooser = AppChooserWidget(i);
                let first = {
                    let s = chooser.0.state.borrow();
                    if !chooser.get_show_other() && s.selected.as_ref().is_some_and(|a| s.rows[s.primary_count..].iter().any(|r| r.app.id == a.id)) {
                        s.rows.first().map(|r| r.app.id.clone())
                    } else { None }
                };
                if let Some(id) = first { let _ = chooser.select_application(&id); }
                chooser.widget().notify_property("show-other");
                chooser.0.changed.emit(&"show-other");
            }
        });
        chooser.refresh()?;
        Ok(chooser)
    }

    pub fn widget(&self) -> WidgetState { self.0.root.widget() }
    fn visible_rows<'a>(&self, state: &'a ChooserState) -> &'a [AppChooserRow] {
        if self.get_show_other() || !state.query.is_empty() { &state.rows } else { &state.rows[..state.primary_count] }
    }
    pub fn rows(&self) -> Vec<AppChooserRow> { self.visible_rows(&self.0.state.borrow()).iter().filter(|r| r.button.widget().is_visible()).cloned().collect() }

    pub fn get_show_other(&self) -> bool { self.0.more.expanded() }

    pub fn set_show_other(&self, value: bool) -> Result<(), ToolkitError> {
        writable(&self.widget())?;
        if value { self.load_extra()?; }
        self.0.more.set_expanded(value)
    }

    pub fn select_application(&self, id: &str) -> Result<(), ToolkitError> {
        writable(&self.widget())?;
        self.update_selection(Some(id))
    }

    fn update_selection(&self, id: Option<&str>) -> Result<(), ToolkitError> {
        let (next, old) = {
            let state = self.0.state.borrow();
            if state.selected.as_ref().map(|a| a.id.as_str()) == id { return Ok(()); }
            let next = id.map(|id| self.visible_rows(&state).iter()
                .find(|r| r.app.id == id && r.button.widget().is_visible()).cloned()
                .ok_or_else(|| chooser_err(ErrorKind::NotFound, "unknown app chooser application"))).transpose()?;
            let old = state.selected.as_ref().and_then(|a| state.rows.iter().find(|r| r.app.id == a.id)).map(|r| r.button.clone());
            (next, old)
        };
        if let Some(old) = old { old.widget().unset_state_flags(WidgetStateFlags::SELECTED)?; }
        self.0.state.borrow_mut().selected = next.as_ref().map(|row| row.app.clone());
        if let Some(row) = next {
            row.button.widget().set_state_flags(WidgetStateFlags::SELECTED, false)?;
            self.0.selected.emit(&row.app);
        }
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

impl AppChooserWidget {
    // Search combines both groups in the first viewport. Only the group moves,
    // once on entry and once on exit. Typing reuses the rows and their icons.
    fn filter(&self, text: &str) -> Result<(), ToolkitError> {
        let key = text.trim().to_lowercase();
        let entering = self.0.state.borrow().query.is_empty();
        if self.0.state.borrow().query == key { return Ok(()); }
        let clear = key.is_empty();
        if entering {
            self.load_extra()?;
            let previous = self.get_app_info().map(|a| a.id);
            self.0.state.borrow_mut().previous = previous;
            self.0.heading.set_text("Search results")?;
            self.0.heading.widget().show()?;
            if let Some(viewport) = self.0.extra.viewport() {
                let height = self.0.holder.min_content_height() + self.0.more.widget().get_preferred_size()?.0.height
                    + self.0.divider.widget().get_preferred_size()?.0.height + 2 * i32::from(LIST_GAP);
                self.0.divider.widget().hide()?;
                self.0.more.widget().hide()?;
                let child = viewport.child();
                viewport.set_child(None)?;
                self.0.results.set_child(child)?;
                self.0.holder.set_min_content_height(height);
            }
        } else if clear {
            let state = self.0.state.borrow();
            let count = state.primary_count;
            let grouped = !state.show_all && self.0.content_type.is_some() && state.rows.first().is_some_and(|r| r.section != AppSection::Other);
            drop(state);
            let child = self.0.results.child();
            let more = child.is_some();
            if more && let Some(viewport) = self.0.extra.viewport() {
                self.0.results.set_child(None)?;
                viewport.set_child(child)?;
            }
            self.0.holder.set_min_content_height(list_height(count));
            self.0.heading.set_text("Recommended applications")?;
            self.0.heading.widget().set_visible(grouped)?;
            self.0.divider.widget().set_visible(more)?;
            self.0.more.widget().set_visible(more)?;
        }
        let (buttons, preferred) = {
            let mut s = self.0.state.borrow_mut();
            let buttons = s.rows.iter().filter_map(|row| {
                let visible = clear || row.app.display_name.to_lowercase().contains(&key)
                    || row.app.executable.as_ref().is_some_and(|e| e.to_lowercase().contains(&key));
                (visible != row.button.widget().is_visible()).then(|| (row.button.clone(), visible))
            }).collect::<Vec<_>>();
            s.query = key;
            (buttons, if clear { s.previous.take() } else { s.selected.as_ref().map(|a| a.id.clone()) })
        };
        for (button, visible) in buttons { button.widget().set_visible(visible)?; }
        self.0.holder.vadjustment().set_value(0.)?;
        let selected = {
            let state = self.0.state.borrow();
            let mut visible = self.visible_rows(&state).iter().filter(|r| r.button.widget().is_visible());
            visible.clone().find(|r| Some(&r.app.id) == preferred.as_ref()).or_else(|| visible.next()).map(|r| r.app.id.clone())
        };
        self.0.empty.widget().set_visible(selected.is_none())?;
        self.update_selection(selected.as_deref())?;
        Ok(())
    }

    fn load_extra(&self) -> Result<(), ToolkitError> {
        let apps = std::mem::take(&mut self.0.state.borrow_mut().pending);
        if apps.is_empty() { return Ok(()); }
        let rows = self.fill_list(&self.0.extra, apps)?;
        self.0.state.borrow_mut().rows.extend(rows);
        Ok(())
    }

    fn list_scroll() -> Result<ScrolledWindow, ToolkitError> {
        let scroll = ScrolledWindow::new()?;
        scroll.set_overlay_scrolling(false)?;
        scroll.set_policies(ScrolledWindowPolicies {
            horizontal: ScrolledWindowPolicy::Never, vertical: ScrolledWindowPolicy::Automatic,
        })?;
        Ok(scroll)
    }

    fn attach_list(scroll: &ScrolledWindow, body: WidgetBox) -> Result<(), ToolkitError> {
        scroll.set_child(Some(OwnedWidget::new(body)))?;
        if let Some(viewport) = scroll.viewport() {
            viewport.widget().get_style_context()?.add_class("app-list")?;
        }
        Ok(())
    }

    fn fill_list(&self, holder: &ScrolledWindow, mut apps: Vec<(AppInfo, AppSection)>) -> Result<Vec<AppChooserRow>, ToolkitError> {
        apps.sort_by_cached_key(|(a, _)| a.display_name.to_lowercase());
        let mut rows = Vec::with_capacity(apps.len());
        let body = WidgetBox::new(BoxOrientation::Vertical, 0);
        for (app, section) in apps {
            let button = application_button(&app, IconSize::DIALOG, None)?;
            if let Some(image) = button.image() { image.set_pixel_size(32).map_err(dialog_err)?; }
            row_button(&button)?;
            if let Some(label) = button.caption_label() { label.set_ellipsize(TextEllipsizeMode::End)?; }
            button.widget().set_size_request(-1, ROW_HEIGHT);
            let (weak, id) = (Rc::downgrade(&self.0), app.id.clone());
            button.connect_clicked(move |_| {
                if let Some(i) = weak.upgrade() { let _ = AppChooserWidget(i).select_application(&id); }
            })?;
            body.pack_start(OwnedWidget::new(button.clone()), false, true, 0)?;
            rows.push(AppChooserRow { app, section, button });
        }
        if rows.is_empty() {
            let text = self.0.state.borrow().default_text.clone().unwrap_or_else(|| "No applications found".into());
            self.0.empty.set_text(text)?;
        }
        body.widget().show_all()?;
        holder.set_min_content_height(list_height(rows.len()));
        if holder.widget().shares_state_with(&self.0.holder.widget()) {
            self.0.primary.set_child(Some(OwnedWidget::new(body)))?;
        } else {
            Self::attach_list(holder, body)?;
        }
        Ok(rows)
    }
}

impl AppChooser for AppChooserWidget {
    fn get_app_info(&self) -> Option<AppInfo> { self.0.state.borrow().selected.clone() }
    fn get_content_type(&self) -> Option<String> { self.0.content_type.clone() }

    fn refresh(&self) -> Result<(), ToolkitError> {
        if self.widget().is_destroyed() { return Ok(()); }
        let query = self.0.state.borrow().query.clone();
        if !query.is_empty() { self.filter("")?; }
        let (all, rec, fallback) = {
            let s = self.0.state.borrow();
            (s.show_all, s.show_recommended, s.show_fallback)
        };
        let mut apps = Vec::new();
        self.0.catalog.load(self.0.content_type.as_deref());
        let mut pending = Vec::new();
        let mut preferred = None;
        {
            let cat = self.0.catalog.0.borrow();
            let links = self.0.content_type.as_ref().and_then(|m| cat.associations.get(m));
            if let Some(l) = links { preferred = l.default.clone(); }
            for (id, app) in &cat.apps {
                if !app.should_show || (self.0.content_type.is_some() && cat.opens_nothing.contains(id)) { continue; }
                let section = if rec && links.is_some_and(|l| l.recommended.contains(id) || l.default.as_ref() == Some(id)) {
                    AppSection::Recommended
                } else if fallback && links.is_some_and(|l| l.fallback.contains(id)) {
                    AppSection::Fallback
                } else if all || self.0.content_type.is_none() {
                    AppSection::Other
                } else { pending.push((app.clone(), AppSection::Other)); continue; };
                apps.push((app.clone(), section));
            }
        }
        let grouped = !all && self.0.content_type.is_some() && !apps.is_empty();
        if !grouped { apps.append(&mut pending); }
        let more = !pending.is_empty();
        self.0.heading.widget().set_visible(grouped)?;
        self.0.divider.widget().set_visible(more)?;
        self.0.more.widget().set_visible(more)?;
        self.0.holder.widget().set_visible(true)?;
        self.0.extra.set_child(None)?;
        let rows = self.fill_list(&self.0.holder, apps)?;
        self.0.empty.widget().set_visible(rows.is_empty())?;
        let previous = self.get_app_info();
        {
            let mut state = self.0.state.borrow_mut();
            state.rows = rows;
            state.selected = None;
            state.primary_count = state.rows.len();
            state.pending = pending;
        }
        if self.get_show_other() { self.load_extra()?; }
        let state = self.0.state.borrow();
        let rows = self.visible_rows(&state);
        let selected = previous.as_ref().and_then(|a| rows.iter().find(|r| r.app.id == a.id))
            .or_else(|| rows.iter().find(|r| Some(&r.app.id) == preferred.as_ref())).or_else(|| rows.first()).cloned();
        drop(state);
        if let Some(row) = selected {
            row.button.widget().set_state_flags(WidgetStateFlags::SELECTED, false)?;
            self.0.state.borrow_mut().selected = Some(row.app.clone());
            if previous.as_ref() != Some(&row.app) { self.0.selected.emit(&row.app); }
        }
        self.filter(&query)
    }
}

#[derive(Clone, Debug)]
pub struct AppChooserDialogResponse { pub response: ResponseId, pub accepted: bool, pub application: Option<AppInfo> }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct AppChooserDialogFlags(u8);
impl AppChooserDialogFlags {
    pub const MODAL: Self = Self(1);
    pub const DESTROY_WITH_PARENT: Self = Self(2);
    pub const USE_HEADER_BAR: Self = Self(4);
    pub fn contains(self, flags: Self) -> bool { self.0 & flags.0 == flags.0 }
}
impl std::ops::BitOr for AppChooserDialogFlags {
    type Output = Self;
    fn bitor(self, rhs: Self) -> Self { Self(self.0 | rhs.0) }
}

struct ChooserDialogInner {
    dialog: DialogWindow,
    chooser: AppChooserWidget,
    heading: Label,
    heading_text: RefCell<Option<String>>,
    file: Option<FileLocation>,
    search_entry: SearchEntry,
    make_default: CheckButton,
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
    pub fn new_for_content_type(
        parent: Option<&Window>, flags: AppChooserDialogFlags, content_type: &str,
        catalog: &AppCatalog, mime: Option<&FilterMimeSnapshot>,
    ) -> Result<Self, ToolkitError> {
        Self::create(parent, flags, None, content_type, catalog, mime)
    }

    pub fn new_for_file(parent: Option<&Window>, flags: AppChooserDialogFlags, file: &FileLocation, catalog: &AppCatalog) -> Result<Self, ToolkitError> {
        let ct = crate::uri_launcher::query_file_content_type(&catalog.0.borrow().directories, file.path()).map_err(dialog_err)?;
        Self::create(parent, flags, Some(file.clone()), &ct, catalog, None)
    }

    fn create(parent: Option<&Window>, flags: AppChooserDialogFlags, file: Option<FileLocation>, ct: &str, catalog: &AppCatalog, mime: Option<&FilterMimeSnapshot>) -> Result<Self, ToolkitError> {
        required(ct)?;
        let use_header = flags.contains(AppChooserDialogFlags::USE_HEADER_BAR);
        let dialog = match parent {
            Some(p) => DialogWindow::with_environment(Some(DIALOG_TITLE), use_header, &p.environment()),
            None => DialogWindow::new(Some(DIALOG_TITLE), use_header),
        }.map_err(dialog_err)?;
        let win = dialog.window();
        win.widget().set_constructed_type("GtkAppChooserDialog", "window");
        win.set_transient_for(parent).map_err(|_| chooser_err(ErrorKind::InvalidText, "invalid app chooser text"))?;
        win.set_resizable(false);
        win.request_initial_hints(Some(crate::GdkWindowTypeHint::Dialog), Some(true));
        if let Some(bar) = win.titlebar().as_ref().and_then(|t| t.downcast_ref::<crate::HeaderBar>()) {
            bar.update_window_buttons()?;
        }
        win.set_destroy_with_parent(flags.contains(AppChooserDialogFlags::DESTROY_WITH_PARENT));
        if flags.contains(AppChooserDialogFlags::MODAL) { win.request_owned_modal(parent, true).map_err(dialog_err)?; }
        dialog.set_button_alignment(crate::dialog::DialogButtonAlignment::Right)?;
        let content = dialog.get_content_area();
        content.set_spacing(12);
        content.widget().set_size_request(400, -1);
        let description = mime.map(|sn| sn.search_path.content_type_description(&sn.database, ct))
            .or_else(|| catalog.associations(ct).and_then(|l| l.description))
            .filter(|s| s != ct && s != &format!("{ct} type")).unwrap_or_else(|| if ct == "text/plain" { "Plain text document".into() } else { ct.into() });
        let name = file.as_ref().and_then(|f| f.path().file_name()).map(|n| n.to_string_lossy());
        let header = WidgetBox::new(BoxOrientation::Horizontal, 12);
        let names = crate::file_filter::FilterMimeDatabase::default().icon_names(ct);
        let icon = Image::new_from_gicon(Some(Arc::new(ImageGicon::Themed(
            names.into_iter().map(Arc::from).collect()
        ))), IconSize::DIALOG, None).map_err(dialog_err)?;
        icon.set_use_fallback(true).map_err(dialog_err)?;
        icon.set_pixel_size(42).map_err(dialog_err)?;
        header.pack_start(OwnedWidget::new(icon), false, true, 0)?;
        let info = WidgetBox::new(BoxOrientation::Vertical, 3);
        let title = chooser_label(name.as_deref().unwrap_or(&description), "app-title")?;
        title.set_ellipsize(TextEllipsizeMode::Middle)?;
        info.pack_start(OwnedWidget::new(title), false, true, 0)?;
        if name.is_some() {
            info.pack_start(OwnedWidget::new(chooser_label(&description, "app-description")?), false, true, 0)?;
        }
        header.pack_start(OwnedWidget::new(info), true, true, 0)?;
        let heading = Label::new("");
        heading.set_line_wrap(true)?;
        heading.widget().set_no_show_all(true)?;
        let origin = std::time::Instant::now();
        let search_entry = SearchEntry::new(move || origin.elapsed().as_nanos() as u64)?;
        search_entry.entry().set_placeholder_text(Some("Search applications"))?;
        search_entry.entry().set_activates_default(true);
        search_entry.widget().set_size_request(-1, 42);
        let chooser = AppChooserWidget::new(Some(ct), catalog)?;
        chooser.0.more.set_resize_toplevel(true)?;
        let label = file.as_ref().and_then(|f| f.path().extension()).and_then(|e| e.to_str())
            .filter(|ext| !ext.is_empty() && ext.len() <= 16)
            .map(|ext| format!("Always use this app for .{ext} files"))
            .unwrap_or_else(|| "Always use this app for this file type".into());
        let make_default = CheckButton::new(label);
        make_default.widget().set_sensitive(ct != UNKNOWN_MIME)?;
        for obj in [OwnedWidget::new(header), OwnedWidget::new(heading.clone()), OwnedWidget::new(search_entry.clone()),
            OwnedWidget::new(chooser.clone()), OwnedWidget::new(make_default.clone())] {
            content.pack_start(obj, false, true, 0)?;
        }
        let footer = Separator::new(BoxOrientation::Horizontal);
        footer.widget().set_size_request(-1, 1);
        content.pack_start(OwnedWidget::new(footer), false, true, 0)?;
        content.widget().show_all()?;
        dialog.add_button("_Cancel", ResponseId::CANCEL)?;
        dialog.add_button("_Open", ResponseId::OK)?;
        dialog.set_default_response(ResponseId::OK)?;
        let owner = Self(Rc::new(ChooserDialogInner {
            dialog, chooser, heading, heading_text: RefCell::new(None), file, search_entry, make_default,
            response: Signal::new(), error: RefCell::new(None),
        }));
        let w = Rc::downgrade(&owner.0);
        owner.0.dialog.connect_response_guard(move |(_, r)| {
            let Some(i) = w.upgrade() else { return false; };
            if *r != ResponseId::OK { return false; }
            let Some(app) = i.chooser.get_app_info() else { return true; };
            if i.make_default.is_active() && let Some(ct) = i.chooser.get_content_type() && ct != UNKNOWN_MIME
                && let Err(e) = i.chooser.0.catalog.set_default_for_type(&app.id, &ct) {
                i.error.replace(Some(e));
                let _ = AppChooserDialog(i).set_heading(Some("Could not save the default application. Try again or uncheck the box."));
                return true;
            }
            false
        });
        let w = Rc::downgrade(&owner.0);
        owner.0.dialog.connect_response(move |(_, r)| {
            if let Some(i) = w.upgrade() {
                i.response.emit(&AppChooserDialogResponse { response: *r, accepted: *r == ResponseId::OK, application: i.chooser.get_app_info() });
            }
        });
        let w = Rc::downgrade(&owner.0);
        owner.0.search_entry.entry().editable().connect_change(move |ev| {
            if ev.before.text != ev.after.text {
                if let Some(i) = w.upgrade() {
                    let d = AppChooserDialog(i);
                    if let Err(e) = d.search(&ev.after.text) { d.0.error.replace(Some(e)); }
                }
            }
        });
        let chooser = &owner.0.chooser;
        let w = Rc::downgrade(&owner.0);
        chooser.connect_application_activated(move |_| {
            if let Some(i) = w.upgrade() {
                if let Err(e) = i.dialog.response(ResponseId::OK) { i.error.replace(Some(dialog_err(e))); }
            }
        });
        owner.sync_select_sensitivity()?;
        Ok(owner)
    }

    fn sync_select_sensitivity(&self) -> Result<(), ToolkitError> {
        self.0.dialog.set_response_sensitive(ResponseId::OK, self.get_app_info().is_some())
    }

    fn search(&self, key: &str) -> Result<(), ToolkitError> {
        self.0.chooser.filter(key)?;
        self.sync_select_sensitivity()
    }

    pub fn default_button(&self) -> CheckButton { self.0.make_default.clone() }
    pub fn dialog(&self) -> DialogWindow { self.0.dialog.clone() }
    pub fn window(&self) -> Window { self.0.dialog.window() }
    pub fn get_widget(&self) -> Option<AppChooserWidget> { Some(self.0.chooser.clone()) }
    pub fn get_gfile(&self) -> Option<FileLocation> { self.0.file.clone() }
    pub fn search_entry(&self) -> Entry { self.0.search_entry.entry().clone() }
    pub fn show_more_button(&self) -> Button { self.0.chooser.0.show_more.clone() }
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
    fn get_app_info(&self) -> Option<AppInfo> { self.0.chooser.get_app_info() }
    fn get_content_type(&self) -> Option<String> { self.0.chooser.get_content_type() }
    fn refresh(&self) -> Result<(), ToolkitError> {
        self.0.chooser.refresh()?;
        self.sync_select_sensitivity()
    }
}

#[derive(Clone, PartialEq)]
struct CustomEntry { name: String, label: String, icon: Option<Arc<ImageGicon>> }

#[derive(Clone, PartialEq)]
enum Choice { App(AppInfo), Custom(CustomEntry) }

enum CustomRow { Item(CustomEntry), Separator }

struct IconThemeBinding { theme: IconTheme, handler: HandlerId }
impl Drop for IconThemeBinding { fn drop(&mut self) { self.theme.disconnect_changed(self.handler); } }

struct ChooserButtonInner {
    root: WidgetBox,
    face: MenuButton,
    icon: Image,
    caption: Label,
    catalog: AppCatalog,
    content_type: Option<String>,
    heading: RefCell<Option<String>>,
    show_default: Cell<bool>,
    show_dialog: Cell<bool>,
    custom: RefCell<Vec<CustomRow>>,
    rows: RefCell<Vec<(Choice, MenuItem)>>,
    selected: RefCell<Option<Choice>>,
    dialog: RefCell<Option<AppChooserDialog>>,
    icon_provider: RefCell<Option<Rc<dyn ImageIconProvider>>>,
    icon_theme: RefCell<Option<IconThemeBinding>>,
    error: RefCell<Option<ToolkitError>>,
    activated: Signal<String>,
    changed: Signal<&'static str>,
}

/// Compact application selector. Choosing an entry does not launch it or
/// change the desktop default. Use the optional chooser dialog for more apps.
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
        let root = WidgetBox::new(BoxOrientation::Horizontal, 0);
        root.widget().set_constructed_type("GtkAppChooserButton", "combobox");
        let face = MenuButton::new();
        root.pack_start(OwnedWidget::new(face.clone()), true, true, 0)?;
        face.widget().show()?;
        let row = WidgetBox::new(BoxOrientation::Horizontal, 10);
        row.widget().set_expand(crate::widget_layout::WidgetLayoutAxis::Horizontal, true)?;
        face.widget().set_size_request(-1, 40);
        let icon = Image::new();
        icon.widget().set_no_show_all(true)?;
        icon.set_pixel_size(24)?;
        icon.set_use_fallback(true)?;
        let caption = Label::new("Choose application");
        caption.set_xalign(0.0);
        caption.set_ellipsize(TextEllipsizeMode::End)?;
        caption.set_max_width_chars(32);
        row.pack_start(OwnedWidget::new(icon.clone()), false, true, 0)?;
        row.pack_start(OwnedWidget::new(caption.clone()), true, true, 0)?;
        face.set_content_row(&row)?;
        row.widget().show_all()?;
        let chooser = Self(Rc::new(ChooserButtonInner {
            root, face, icon, caption, catalog: catalog.clone(), content_type: content_type.map(str::to_owned),
            heading: RefCell::new(None), show_default: Cell::new(false), show_dialog: Cell::new(content_type.is_some()),
            custom: RefCell::new(Vec::new()), rows: RefCell::default(), selected: RefCell::new(None),
            dialog: RefCell::new(None), icon_provider: RefCell::new(None), icon_theme: RefCell::new(None),
            error: RefCell::new(None), activated: Signal::new(), changed: Signal::new(),
        }));
        let retired = Rc::downgrade(&chooser.0);
        chooser.widget().connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(i)) = (c, retired.upgrade()) {
                if let Some(d) = i.dialog.take() { d.window().widget().destroy(); }
                i.icon_theme.take();
                i.activated.disconnect_all();
                i.changed.disconnect_all();
            }
        })?;
        let weak = Rc::downgrade(&chooser.0);
        chooser.0.face.body().connect_toggled(move |event| {
            if event.current && let Some(inner) = weak.upgrade()
                && let Some(menu) = inner.face.get_popup() {
                // Keep later content measurements consistent with native popup placement.
                menu.widget().set_size_request(inner.face.widget().allocation().width, -1);
                let button = Self(inner);
                if let Some(item) = button.selected_item()
                    && let Err(e) = menu.shell().select_item(&item) {
                    button.0.error.replace(Some(e));
                }
            }
        })?;
        chooser.refresh()?;
        Ok(chooser)
    }

    pub fn widget(&self) -> WidgetState { self.0.root.widget() }
    pub fn button(&self) -> Button { self.0.face.body().button() }
    pub fn popup(&self) -> Option<Menu> { self.0.face.get_popup() }
    pub fn take_error(&self) -> Option<ToolkitError> { self.0.error.take().or_else(|| self.0.face.take_error()) }
    pub fn get_heading(&self) -> Option<String> { self.0.heading.borrow().clone() }
    pub fn get_show_default_item(&self) -> bool { self.0.show_default.get() }
    pub fn get_show_dialog_item(&self) -> bool { self.0.show_dialog.get() }

    pub fn set_heading(&self, value: Option<&str>) -> Result<(), ToolkitError> {
        writable(&self.widget())?;
        let value = value.map(str::to_owned);
        if *self.0.heading.borrow() == value { return Ok(()); }
        self.0.heading.replace(value.clone());
        let dialog = self.0.dialog.borrow().clone();
        if let Some(d) = dialog { d.set_heading(value.as_deref())?; }
        self.widget().notify_property("heading");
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
        writable(&self.widget())?;
        self.0.icon.set_icon_provider(provider.clone())?;
        self.0.icon_provider.replace(provider);
        self.0.icon_theme.replace(theme);
        self.rebuild()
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
                if let Err(e) = c.rebuild() { c.0.error.replace(Some(e)); }
            }
        });
        self.install_icon_source(Some(Rc::new(theme.clone())), Some(IconThemeBinding { theme: theme.clone(), handler }))
    }

    pub fn append_custom_item(&self, name: &str, label: &str, icon: Option<Arc<ImageGicon>>) -> Result<(), ToolkitError> {
        writable(&self.widget())?;
        required(name)?;
        required(label)?;
        if self.0.custom.borrow().iter().any(|r| matches!(r, CustomRow::Item(i) if i.name == name)) {
            return Err(chooser_err(ErrorKind::InvalidArgument, "duplicate app chooser item"));
        }
        self.0.custom.borrow_mut().push(CustomRow::Item(CustomEntry { name: name.into(), label: label.into(), icon }));
        self.rebuild()
    }

    pub fn append_separator(&self) -> Result<(), ToolkitError> {
        writable(&self.widget())?;
        self.0.custom.borrow_mut().push(CustomRow::Separator);
        Ok(())
    }

    fn set_face(&self, label: &str, icon: Option<Arc<ImageGicon>>) -> Result<(), ToolkitError> {
        self.0.caption.set_text(label)?;
        self.widget().get_accessible()?.set_name(Some(label));
        self.0.face.widget().get_accessible()?.set_name(Some(label));
        self.0.icon.widget().set_visible(icon.is_some())?;
        self.0.icon.set_from_gicon(icon, IconSize::BUTTON)?;
        Ok(())
    }

    pub fn set_active_custom_item(&self, name: &str) -> Result<(), ToolkitError> {
        writable(&self.widget())?;
        let item = self.0.custom.borrow().iter().find_map(|r| match r { CustomRow::Item(i) if i.name == name => Some(i.clone()), _ => None })
            .ok_or_else(|| chooser_err(ErrorKind::NotFound, "unknown app chooser custom item"))?;
        self.select(Choice::Custom(item))
    }

    pub fn open_dialog(&self) -> Result<AppChooserDialog, ToolkitError> {
        writable(&self.widget())?;
        if let Some(d) = self.0.dialog.borrow().as_ref().filter(|d| !d.window().widget().is_destroyed()) {
            return Ok(d.clone());
        }
        let parent = self.widget().containing_window()?;
        let ct = self.0.content_type.as_deref().ok_or_else(|| chooser_err(ErrorKind::InvalidText, "invalid app chooser text"))?;
        let dialog = AppChooserDialog::new_for_content_type(parent.as_ref(), AppChooserDialogFlags::DESTROY_WITH_PARENT, ct, &self.0.catalog, None)?;
        if let Some(p) = &parent { dialog.window().inherit_modality(p).map_err(dialog_err)?; }
        dialog.set_heading(self.get_heading().as_deref())?;
        if let (Some(app), Some(list)) = (self.get_app_info(), dialog.get_widget())
            && list.select_application(&app.id).is_err() {
            list.set_show_other(true)?;
            let _ = list.select_application(&app.id);
        }
        let weak = Rc::downgrade(&self.0);
        let id = dialog.window().owner_id();
        dialog.connect_response(move |resp| {
            let Some(inner) = weak.upgrade() else { return };
            let current = inner.dialog.borrow_mut().take_if(|d| d.window().owner_id() == id);
            let Some(current) = current else { return };
            current.window().widget().destroy();
            let chooser = AppChooserButton(inner);
            if resp.accepted && let Some(app) = &resp.application
                && let Err(e) = chooser.select(Choice::App(app.clone())) {
                chooser.0.error.replace(Some(e));
            }
        });
        self.0.dialog.replace(Some(dialog.clone()));
        dialog.window().widget().set_visible(true)?;
        Ok(dialog)
    }

    fn selected_item(&self) -> Option<MenuItem> {
        let selected = self.0.selected.borrow();
        let choice = selected.as_ref()?;
        self.0.rows.borrow().iter().find(|(c, _)| c == choice).map(|(_, row)| row.clone())
    }

    fn select(&self, choice: Choice) -> Result<(), ToolkitError> {
        if self.0.selected.borrow().as_ref() == Some(&choice) { return Ok(()); }
        match &choice {
            Choice::App(app) => self.set_face(&app.display_name, Some(app.gicon()))?,
            Choice::Custom(item) => self.set_face(&item.label, item.icon.clone())?,
        }
        self.0.selected.replace(Some(choice.clone()));
        // Only a choice from the full dialog can be absent from the quick list.
        if self.selected_item().is_none() { self.rebuild()?; }
        if let Choice::Custom(item) = choice { self.0.activated.emit(&item.name); }
        self.0.changed.emit(&"application");
        Ok(())
    }

    fn add_item(&self, menu: &Menu, label: &str, icon: Option<Arc<ImageGicon>>,
        activate: impl Fn(&Self) -> Result<(), ToolkitError> + 'static) -> Result<MenuItem, ToolkitError> {
        let item = if let Some(icon) = icon {
            let row = ImageMenuItem::new_with_label(label)?;
            let image = Image::new_from_gicon(Some(icon), IconSize::MENU, self.0.icon_provider.borrow().clone())?;
            image.set_use_fallback(true)?;
            row.set_always_show_image(true)?;
            row.set_image(Some(&image))?;
            image.set_pixel_size(22)?;
            row.item()
        } else { MenuItem::new_with_label(label)? };
        let weak = Rc::downgrade(&self.0);
        item.connect_activate(move |_| {
            if let Some(inner) = weak.upgrade() {
                let chooser = Self(inner);
                if let Err(e) = activate(&chooser) { chooser.0.error.replace(Some(e)); }
            }
        });
        menu.shell().append(&item)?;
        item.widget().show_all()?;
        Ok(item)
    }

    fn rebuild(&self) -> Result<(), ToolkitError> {
        let menu = Menu::new(&MenuEnvironment::default())?;
        menu.set_reserve_toggle_size(false)?;
        let mut rows = Vec::new();
        let current = self.get_app_info();
        let mut apps = Vec::new();
        let mut preferred = None;
        if let Some(ct) = &self.0.content_type {
            self.0.catalog.load(Some(ct));
            let cat = self.0.catalog.0.borrow();
            if let Some(links) = cat.associations.get(ct) {
                let mut seen = BTreeSet::new();
                preferred = links.default.clone();
                let default = links.default.iter().filter(|_| self.get_show_default_item());
                for id in default.chain(&links.recommended).chain(current.iter().map(|a| &a.id)) {
                    if seen.insert(id) && let Some(app) = cat.apps.get(id).filter(|a| a.should_show) {
                        apps.push(app.clone());
                    }
                }
            }
        }
        let separate = || -> Result<(), ToolkitError> {
            if !menu.shell().items().is_empty() {
                let line = SeparatorMenuItem::new()?.menu_item();
                menu.shell().append(&line)?;
                line.widget().show()?;
            }
            Ok(())
        };
        for app in &apps {
            let choice = Choice::App(app.clone());
            let entry = choice.clone();
            let row = self.add_item(&menu, &app.display_name, Some(app.gicon()), move |c| c.select(entry.clone()))?;
            rows.push((choice, row));
        }
        if self.get_show_dialog_item() && self.0.content_type.is_some() {
            separate()?;
            let search = ImageGicon::Themed(vec![Arc::from("system-search-symbolic")].into());
            self.add_item(&menu, "Other application…", Some(Arc::new(search)), |c| c.open_dialog().map(drop))?;
        }
        let mut separator = false;
        for row in self.0.custom.borrow().iter() {
            match row {
                CustomRow::Separator => separator = true,
                CustomRow::Item(item) => {
                    if separator { separate()?; separator = false; }
                    let choice = Choice::Custom(item.clone());
                    let entry = choice.clone();
                    let row = self.add_item(&menu, &item.label, item.icon.clone(), move |c| c.select(entry.clone()))?;
                    rows.push((choice, row));
                }
            }
        }
        self.0.rows.replace(rows);
        self.0.face.set_popup((!menu.shell().items().is_empty()).then_some(&menu))?;
        if self.selected_item().is_none() {
            if let Some(app) = apps.iter().find(|a| Some(&a.id) == preferred.as_ref()).or(apps.first()) {
                self.select(Choice::App(app.clone()))?;
            } else {
                self.0.selected.take();
                self.set_face("Choose application", None)?;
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
    fn get_app_info(&self) -> Option<AppInfo> {
        match self.0.selected.borrow().as_ref() {
            Some(Choice::App(app)) => Some(app.clone()),
            _ => None,
        }
    }
    fn get_content_type(&self) -> Option<String> { self.0.content_type.clone() }
    fn refresh(&self) -> Result<(), ToolkitError> { if self.widget().is_destroyed() { Ok(()) } else { self.rebuild() } }
}

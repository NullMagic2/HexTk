//! Places sidebar owning selectable desktop places, bookmarks, mounts, UDisks2 volumes, and action routing.

use crate::box_layout::BoxOrientation;
use crate::desktop_bus::{BusValue, DesktopBusConnection};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::signal::{HandlerId, Signal};
use crate::widget::{Button, ButtonRelief, Label, WidgetError, WidgetState, WidgetStateFlags};
use crate::image::{ButtonSymbol, Image, ImageIconProvider};
use crate::text_layout::TextEllipsizeMode;
use crate::widget_box::WidgetBox;
use crate::widget_object::{OwnedWidget, WidgetObject};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Mutex, PoisonError};
use std::task::{Context, Poll, Waker};

const RECENT_URI: &str = "recent:///";
const TRASH_URI: &str = "trash:///";
const BOOKMARK_ICON: &str = "folder-symbolic";
const HARDDISK_ICON: &str = "drive-harddisk-symbolic";
const NETWORK_MOUNT_ICON: &str = "folder-remote-symbolic";
const UDISKS_NAME: &str = "org.freedesktop.UDisks2";
const UDISKS_PATH: &str = "/org/freedesktop/UDisks2";
const UDISKS_BLOCK: &str = "org.freedesktop.UDisks2.Block";
const UDISKS_FS: &str = "org.freedesktop.UDisks2.Filesystem";
const UDISKS_DRIVE: &str = "org.freedesktop.UDisks2.Drive";
const MOUNTS_FILE: &str = "/proc/self/mounts";
const FSTAB_FILE: &str = "/etc/fstab";
const BLOCK_DEV_DIR: &str = "/dev/disk/by-uuid";
const POLL_INTERVAL: std::time::Duration = std::time::Duration::from_secs(5);
const SYSTEM_FS: [&str; 34] = [
    "auto", "autofs", "bpf", "binfmt_misc", "cgroup", "cgroup2", "configfs", "cpuset", "debugfs",
    "devfs", "devpts", "devtmpfs", "ecryptfs", "efivarfs", "fdescfs", "fusectl", "fuse.portal",
    "hugetlbfs", "kernfs", "linprocfs", "linsysfs", "mqueue", "nfsd", "proc", "procfs", "pstore",
    "ptyfs", "rootfs", "rpc_pipefs", "securityfs", "selinuxfs", "sysfs", "tmpfs", "usbfs",
];

fn err(kind: ErrorKind, msg: &'static str) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Chooser, kind, msg)
}
fn hierarchy_err<E>(_: E) -> ToolkitError {
    ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable")
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlaceLocation(String);

impl PlaceLocation {
    pub fn from_uri(uri: &str) -> Result<Self, ToolkitError> {
        let bad = || err(ErrorKind::Io, "places: invalid location");
        let (scheme, _) = uri.split_once(':').ok_or_else(bad)?;
        if uri.chars().any(char::is_control) || scheme.is_empty() || !scheme.as_bytes()[0].is_ascii_alphabetic()
            || !scheme.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.'))
        { return Err(bad()); }
        if scheme.eq_ignore_ascii_case("file") {
            crate::file_chooser::FileLocation::from_uri(uri).map_err(|_| bad())?;
        }
        Ok(Self(uri.to_owned()))
    }
    pub fn uri(&self) -> &str { &self.0 }
    pub fn is_local(&self) -> bool { self.0.get(..5).is_some_and(|v| v.eq_ignore_ascii_case("file:")) }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum PlaceKind {
    Recent, Starred, Home, Desktop, UserDirectory, EnterLocation, Trash, Shortcut,
    Volume, Root, NewBookmark, Bookmark, ConnectToServer, OtherLocations,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Place {
    pub title: String,
    pub location: Option<PlaceLocation>,
    pub kind: PlaceKind,
    pub icon_name: Option<String>,
    pub volume: Option<DesktopVolume>,
    /// Used space for a mounted device, if known.
    pub used_percent: Option<u8>,
}

impl Place {
    pub fn entry(title: impl Into<String>, location: Option<PlaceLocation>, kind: PlaceKind, icon: impl Into<String>) -> Self {
        Self { title: title.into(), location, kind, icon_name: Some(icon.into()), volume: None, used_percent: None }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct PlacesCatalog { pub places: Vec<Place> }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PlacesOpenFlags(u8);
impl PlacesOpenFlags {
    pub const NORMAL: Self = Self(1);
    pub const NEW_TAB: Self = Self(2);
    pub const NEW_WINDOW: Self = Self(4);
    pub(crate) const ALL_BITS: u8 = Self::NORMAL.0 | Self::NEW_TAB.0 | Self::NEW_WINDOW.0;

    pub fn from_bits(bits: u8) -> Result<Self, ToolkitError> {
        if bits & !Self::ALL_BITS != 0 { return Err(err(ErrorKind::InvalidArgument, "places: invalid flags")); }
        Ok(Self(bits))
    }
    pub const fn bits(self) -> u8 { self.0 }
    fn choose(self, req: Self) -> Self {
        if req == Self::NEW_TAB && self.0 & Self::NEW_TAB.0 != 0 { Self::NEW_TAB }
        else if req == Self::NEW_WINDOW && self.0 & Self::NEW_WINDOW.0 != 0 { Self::NEW_WINDOW }
        else { Self::NORMAL }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlacesBoolean {
    LocalOnly, PopulateAll, ShowConnectToServer, ShowDesktop, ShowEnterLocation,
    ShowOtherLocations, ShowRecent, ShowStarredLocation, ShowTrash,
}
impl PlacesBoolean {
    fn index(self) -> usize { self as usize }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum PlacesPropertyValue {
    Boolean(PlacesBoolean, bool),
    Location(Option<PlaceLocation>),
    OpenFlags(PlacesOpenFlags),
}

#[derive(Clone, Debug)]
pub struct PlacesNotification { pub value: PlacesPropertyValue }

#[derive(Clone)]
pub enum PlacesAction {
    OpenLocation { location: PlaceLocation, flags: PlacesOpenFlags },
    ShowConnectToServer,
    ShowEnterLocation,
    ShowOtherLocations,
    ShowOtherLocationsWithFlags(PlacesOpenFlags),
    ShowStarredLocation,
    PopulatePopup { menu: crate::menu::Menu, location: Option<PlaceLocation> },
    ShowErrorMessage { primary: String, secondary: String },
    MountVolume { volume: DesktopVolume, flags: PlacesOpenFlags },
    UnmountVolume { location: PlaceLocation },
}

#[derive(Clone)]
pub(crate) struct PlacesDragActionRequest {
    #[allow(dead_code)] pub sidebar: PlacesSidebar,
    #[allow(dead_code)] pub context: crate::gdk_drag::GdkDragContext,
    #[allow(dead_code)] pub destination: PlaceLocation,
    #[allow(dead_code)] pub source_files: Rc<[PlaceLocation]>,
}

#[derive(Clone)]
pub struct PlacesDragAsk { pub sidebar: PlacesSidebar, pub actions: i32 }

#[derive(Clone)]
pub struct PlacesDragDrop {
    pub sidebar: PlacesSidebar,
    pub destination: PlaceLocation,
    pub source_files: Rc<[PlaceLocation]>,
    pub action: i32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PlacesMountKind { Mount, Unmount }

#[derive(Clone)]
pub(crate) struct PlacesMountNotification {
    #[allow(dead_code)] pub sidebar: PlacesSidebar,
    #[allow(dead_code)] pub kind: PlacesMountKind,
    #[allow(dead_code)] pub operation: crate::mount_operation::MountOperation,
}

#[derive(Clone)]
pub struct PlaceRow { pub place: Place, pub button: Button, pub selected: bool }

struct OrderedSignal<T, R = ()> { normal: Signal<T, R>, after: Signal<T, R> }
impl<T, R> OrderedSignal<T, R> {
    fn new() -> Self { Self { normal: Signal::new(), after: Signal::new() } }
    fn connect(&self, after: bool, cb: impl Fn(&T) -> R + 'static) -> HandlerId {
        if after { self.after.connect(cb) } else { self.normal.connect(cb) }
    }
    fn disconnect(&self, id: HandlerId) -> bool { self.normal.disconnect(id) || self.after.disconnect(id) }
    fn disconnect_all(&self) { self.normal.disconnect_all(); self.after.disconnect_all(); }
    fn emit_each(&self, value: &T, mut each: impl FnMut(R)) {
        let (n, a) = (self.normal.snapshot_ids(), self.after.snapshot_ids());
        let mut rec = |_: HandlerId, r: R| { each(r); false };
        self.normal.emit_in(value, &n, &mut rec, || false);
        self.after.emit_in(value, &a, &mut rec, || false);
    }
}

struct PlacesState {
    catalog: PlacesCatalog,
    shortcuts: Vec<PlaceLocation>,
    location: Option<PlaceLocation>,
    flags: PlacesOpenFlags,
    booleans: [bool; 9],
    drop_targets: Option<Option<crate::gdk_drag::GdkDragContext>>,
    new_bookmark_pending: bool,
}

struct PlacesInner {
    icons: Rc<crate::icon_theme::IconTheme>,
    root: WidgetBox,
    scroller: crate::scrolled_window::ScrolledWindow,
    state: RefCell<PlacesState>,
    rows: RefCell<Vec<PlaceRow>>,
    notifications: Signal<PlacesNotification>,
    actions: Signal<PlacesAction>,
    error: RefCell<Option<ToolkitError>>,
    drag_action: OrderedSignal<PlacesDragActionRequest, i32>,
    drag_ask: OrderedSignal<PlacesDragAsk, i32>,
    drag_drop: OrderedSignal<PlacesDragDrop>,
    mount: OrderedSignal<PlacesMountNotification>,
    unmount: OrderedSignal<PlacesMountNotification>,
}

#[derive(Clone)]
pub struct PlacesSidebar(Rc<PlacesInner>);

impl WidgetObject for PlacesSidebar {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.root.show_all_children() }
}

impl PlacesSidebar {
    pub(crate) fn icons(&self) -> Rc<crate::icon_theme::IconTheme> { self.0.icons.clone() }

    /// Populate the sidebar from the user's directories, bookmarks and devices.
    pub fn from_desktop() -> Result<Self, ToolkitError> { Self::new(DesktopPlaces::discover().catalog()) }

    pub fn new(catalog: PlacesCatalog) -> Result<Self, ToolkitError> {
        use crate::scrolled_window::{ScrolledWindow, ScrolledWindowPolicies, ScrolledWindowPolicy};
        validate_catalog(&catalog)?;
        let root = WidgetBox::new(BoxOrientation::Vertical, 0);
        let scroller = ScrolledWindow::new().map_err(hierarchy_err)?;
        scroller.set_policies(ScrolledWindowPolicies { horizontal: ScrolledWindowPolicy::Never, vertical: ScrolledWindowPolicy::Automatic }).map_err(hierarchy_err)?;
        scroller.widget().get_style_context()?.add_class("places")?;
        scroller.set_overlay_scrolling(false)?;
        scroller.set_propagate_natural_width(true).map_err(hierarchy_err)?;
        scroller.set_min_content_height(180);
        scroller.widget().set_visible(true)?;
        root.pack_start(OwnedWidget::new(scroller.clone()), true, true, 0)?;
        let sidebar = Self(Rc::new(PlacesInner {
            icons: Rc::default(), root, scroller,
            state: RefCell::new(PlacesState {
                catalog, shortcuts: Vec::new(), location: None, flags: PlacesOpenFlags::NORMAL,
                booleans: [false, false, false, true, false, true, true, false, true],
                drop_targets: None, new_bookmark_pending: false,
            }),
            rows: RefCell::new(Vec::new()), notifications: Signal::new(), actions: Signal::new(),
            error: RefCell::new(None), drag_action: OrderedSignal::new(), drag_ask: OrderedSignal::new(),
            drag_drop: OrderedSignal::new(), mount: OrderedSignal::new(), unmount: OrderedSignal::new(),
        }));
        sidebar.widget().set_constructed_type("GtkPlacesSidebar", "placessidebar");
        sidebar.widget().set_visible(true)?;
        sidebar.refresh()?;
        let w = Rc::downgrade(&sidebar.0);
        sidebar.widget().connect_changed(move |c| {
            if let (crate::widget::WidgetChange::Destroyed, Some(i)) = (c, w.upgrade()) {
                i.notifications.disconnect_all(); i.actions.disconnect_all();
                i.mount.disconnect_all(); i.unmount.disconnect_all();
                i.drag_action.disconnect_all(); i.drag_ask.disconnect_all(); i.drag_drop.disconnect_all();
            }
        })?;
        Ok(sidebar)
    }

    pub fn widget(&self) -> WidgetState { self.0.root.widget() }
    pub fn body(&self) -> WidgetBox { self.0.root.clone() }
    pub fn rows(&self) -> Vec<PlaceRow> { self.0.rows.borrow().clone() }
    pub fn take_error(&self) -> Option<ToolkitError> { self.0.error.borrow_mut().take() }
    fn live(&self) -> Result<(), ToolkitError> { Ok(self.widget().ensure_live()?) }
    fn notify(&self, value: PlacesPropertyValue) { self.0.notifications.emit(&PlacesNotification { value }); }

    pub fn set_catalog(&self, catalog: PlacesCatalog) -> Result<(), ToolkitError> {
        validate_catalog(&catalog)?;
        self.live()?;
        if self.0.state.borrow().catalog == catalog { return Ok(()); }
        self.0.state.borrow_mut().catalog = catalog;
        self.refresh()
    }

    pub fn get_boolean(&self, prop: PlacesBoolean) -> bool { self.0.state.borrow().booleans[prop.index()] }

    pub fn set_boolean(&self, prop: PlacesBoolean, value: bool) -> Result<(), ToolkitError> {
        self.live()?;
        if self.get_boolean(prop) != value {
            self.0.state.borrow_mut().booleans[prop.index()] = value;
            self.refresh()?;
        }
        self.notify(PlacesPropertyValue::Boolean(prop, value));
        Ok(())
    }

    pub fn get_location(&self) -> Option<PlaceLocation> {
        let loc = self.0.state.borrow().location.clone()?;
        self.0.rows.borrow().iter().any(|r| r.place.location.as_ref() == Some(&loc)).then_some(loc)
    }

    pub fn set_location(&self, location: Option<&PlaceLocation>) -> Result<(), ToolkitError> {
        self.live()?;
        if self.0.state.borrow().location.as_ref() == location { return Ok(()); }
        self.0.state.borrow_mut().location = location.cloned();
        let mut changed = Vec::new();
        for row in self.0.rows.borrow_mut().iter_mut() {
            let selected = location.is_some() && row.place.location.as_ref() == location;
            if row.selected != selected {
                row.selected = selected;
                changed.push((row.button.widget().clone(), selected));
            }
        }
        for (w, selected) in changed {
            if selected { w.set_state_flags(WidgetStateFlags::SELECTED, false)?; }
            else { w.unset_state_flags(WidgetStateFlags::SELECTED)?; }
        }
        self.notify(PlacesPropertyValue::Location(self.get_location()));
        Ok(())
    }

    pub(crate) fn get_open_flags(&self) -> PlacesOpenFlags { self.0.state.borrow().flags }

    pub fn get_nth_bookmark(&self, index: usize) -> Option<PlaceLocation> {
        self.0.state.borrow().catalog.places.iter()
            .filter(|p| p.kind == PlaceKind::Bookmark).filter_map(|p| p.location.clone()).nth(index)
    }

    pub fn list_shortcuts(&self) -> Vec<PlaceLocation> { self.0.state.borrow().shortcuts.clone() }

    pub fn add_shortcut(&self, loc: &PlaceLocation) -> Result<(), ToolkitError> {
        self.live()?;
        self.0.state.borrow_mut().shortcuts.push(loc.clone());
        self.refresh()
    }

    pub fn remove_shortcut(&self, loc: &PlaceLocation) -> Result<(), ToolkitError> {
        self.live()?;
        let pos = self.0.state.borrow().shortcuts.iter().position(|v| v == loc);
        if let Some(pos) = pos { self.0.state.borrow_mut().shortcuts.remove(pos); self.refresh()?; }
        Ok(())
    }

    pub fn set_drop_targets_visible(&self, visible: bool, ctx: Option<&crate::gdk_drag::GdkDragContext>) -> Result<(), ToolkitError> {
        self.live()?;
        let unchanged = !visible && self.0.state.borrow().drop_targets.is_none();
        {
            let mut s = self.0.state.borrow_mut();
            s.drop_targets = visible.then(|| ctx.cloned());
            s.new_bookmark_pending = visible;
        }
        if unchanged { return Ok(()); }
        self.refresh()?;
        self.update_drop_sensitivity()
    }

    fn update_drop_sensitivity(&self) -> Result<(), ToolkitError> {
        let targets = self.0.state.borrow().drop_targets.clone();
        for row in self.rows() {
            let sens = match &targets {
                None => true,
                Some(_) if row.place.kind == PlaceKind::NewBookmark => true,
                Some(_) if row.place.kind == PlaceKind::ConnectToServer || row.place.location.as_ref().map(PlaceLocation::uri) == Some(RECENT_URI) => false,
                Some(Some(ctx)) => match &row.place.location {
                    Some(l) => self.request_drag_action(ctx, l, &[])? > 0,
                    None => false,
                },
                Some(None) => true,
            };
            row.button.widget().set_sensitive(sens)?;
        }
        Ok(())
    }

    pub fn activate(&self, index: usize, requested: PlacesOpenFlags) -> Result<(), ToolkitError> {
        self.live()?;
        let unknown = || err(ErrorKind::NotFound, "places: unknown place");
        let row = self.0.rows.borrow().get(index).cloned().ok_or_else(unknown)?;
        row.button.widget().ensure_interactive()?;
        let flags = self.get_open_flags().choose(requested);
        let action = match row.place.kind {
            PlaceKind::ConnectToServer => PlacesAction::ShowConnectToServer,
            PlaceKind::EnterLocation => PlacesAction::ShowEnterLocation,
            PlaceKind::OtherLocations => {
                self.0.actions.emit(&PlacesAction::ShowOtherLocations);
                PlacesAction::ShowOtherLocationsWithFlags(requested)
            }
            PlaceKind::Starred => PlacesAction::ShowStarredLocation,
            PlaceKind::NewBookmark => return Ok(()),
            PlaceKind::Volume if row.place.location.is_none() => {
                let volume = row.place.volume.ok_or_else(unknown)?;
                if let Some(op) = self.new_mount_operation() { self.notify_mount_operation(PlacesMountKind::Mount, &op)?; }
                PlacesAction::MountVolume { volume, flags }
            }
            _ => PlacesAction::OpenLocation { location: row.place.location.ok_or_else(unknown)?, flags },
        };
        if let PlacesAction::OpenLocation { location, flags: PlacesOpenFlags::NORMAL } = &action {
            self.set_location(Some(location))?;
        }
        self.0.actions.emit(&action);
        Ok(())
    }

    pub fn eject(&self, index: usize) -> Result<(), ToolkitError> {
        self.live()?;
        let unknown = || err(ErrorKind::NotFound, "places: unknown place");
        let row = self.0.rows.borrow().get(index).cloned().ok_or_else(unknown)?;
        row.button.widget().ensure_interactive()?;
        let location = match (row.place.kind, row.place.location) { (PlaceKind::Volume, Some(l)) => l, _ => return Err(unknown()) };
        if let Some(op) = self.new_mount_operation() { self.notify_mount_operation(PlacesMountKind::Unmount, &op)?; }
        self.0.actions.emit(&PlacesAction::UnmountVolume { location });
        Ok(())
    }

    fn new_mount_operation(&self) -> Option<crate::mount_operation::MountOperation> {
        let win = self.widget().containing_window().ok().flatten()?;
        crate::mount_operation::MountOperation::new(Some(&win), &win.get_screen()?).ok()
    }

    pub fn populate_popup(&self, index: usize, menu: &crate::menu::Menu) -> Result<(), ToolkitError> {
        self.live()?;
        let place = self.0.rows.borrow().get(index).map(|r| r.place.clone())
            .ok_or_else(|| err(ErrorKind::NotFound, "places: unknown place"))?;
        if place.location.is_some() || self.get_boolean(PlacesBoolean::PopulateAll) {
            self.0.actions.emit(&PlacesAction::PopulatePopup { menu: menu.clone(), location: place.location });
        }
        Ok(())
    }

    pub fn show_error_message(&self, primary: &str, secondary: &str) -> Result<(), ToolkitError> {
        self.live()?;
        if primary.contains('\0') || secondary.contains('\0') { return Err(err(ErrorKind::InvalidText, "places: invalid text")); }
        self.0.actions.emit(&PlacesAction::ShowErrorMessage { primary: primary.to_owned(), secondary: secondary.to_owned() });
        Ok(())
    }

    crate::signal_methods! {
        pub connect connect_action(&PlacesAction) => [0.actions];
        pub connect connect_property_notify(&PlacesNotification) => [0.notifications];
    }

    pub fn disconnect(&self, id: HandlerId) -> bool {
        self.0.actions.disconnect(id) || self.0.notifications.disconnect(id)
            || self.0.drag_action.disconnect(id) || self.0.drag_ask.disconnect(id)
            || self.0.drag_drop.disconnect(id) || self.0.mount.disconnect(id) || self.0.unmount.disconnect(id)
    }

    fn icon(&self, name: &str, size: i32) -> Result<Image, ToolkitError> {
        let provider: Rc<dyn ImageIconProvider> = if name.starts_with("places-") { Rc::new(ButtonSymbol) } else { self.icons() };
        let img = Image::new_from_icon_name(Some(name), crate::icon_set::IconSize::BUTTON, provider).map_err(hierarchy_err)?;
        img.set_pixel_size(size).map_err(hierarchy_err)?;
        img.widget().show()?;
        Ok(img)
    }

    fn place_button(&self, place: &Place) -> Result<Button, ToolkitError> {
        use PlaceKind::*;
        let quick = section(place.kind) == 0;
        let button = Button::new(place.title.clone());
        button.widget().set_name(Some("placeRow"))?;
        button.set_relief(ButtonRelief::None)?;
        button.widget().set_size_request(-1, if quick { 34 } else { 40 });
        if quick { button.widget().get_style_context()?.add_class("quick")?; }

        let icon_name = match (place.kind, place.icon_name.as_deref()) {
            (Recent, _) => "places-recent-symbolic",
            (Home, _) => "places-home-symbolic",
            (OtherLocations, _) => "places-add-symbolic",
            (Desktop, Some("user-desktop-symbolic")) => "folder",
            (_, Some(name)) => name.strip_suffix("-symbolic").filter(|n| self.0.icons.has_icon(n)).unwrap_or(name),
            _ => "folder",
        };
        let img = self.icon(icon_name, if quick { 16 } else { 24 })?;
        let pinned = matches!(place.kind, Bookmark | Shortcut);
        if pinned || place.used_percent.is_some() {
            let content = WidgetBox::new(BoxOrientation::Horizontal, 10);
            content.widget().set_expand(crate::widget_layout::WidgetLayoutAxis::Horizontal, true)?;
            content.widget().show()?;
            content.pack_start(OwnedWidget::new(img), false, true, 0)?;
            let caption = WidgetBox::new(BoxOrientation::Vertical, 2);
            caption.widget().show()?;
            let label = Label::new(&place.title);
            label.set_ellipsize(TextEllipsizeMode::End)?;
            label.set_xalign(0.);
            label.widget().show()?;
            caption.pack_start(OwnedWidget::new(label), true, true, 0)?;
            if let Some(used) = place.used_percent {
                let meter = crate::level_bar::LevelBar::new();
                meter.widget().get_style_context()?.add_class("compact")?;
                meter.set_value(f64::from(used.min(100)) / 100.)?;
                meter.widget().show()?;
                caption.pack_start(OwnedWidget::new(meter), false, true, 0)?;
            }
            content.pack_start(OwnedWidget::new(caption), true, true, 0)?;
            if pinned { content.pack_start(OwnedWidget::new(self.icon("places-pin-symbolic", 16)?), false, true, 0)?; }
            button.set_child(Some(&OwnedWidget::new(content)))?;
        } else {
            if !quick { button.set_xalign(0.); }
            button.set_image_spacing(if quick { 5 } else { 10 });
            button.set_image(Some(&img))?;
            button.set_always_show_image(true)?;
            if let Some(label) = button.caption_label() { label.set_ellipsize(TextEllipsizeMode::End)?; }
        }
        button.widget().show()?;
        Ok(button)
    }

    fn connect_row_action(&self, trigger: &Button, row: &Button, action: fn(&Self, usize) -> Result<(), ToolkitError>) -> Result<(), ToolkitError> {
        let weak = Rc::downgrade(&self.0);
        let source = row.widget().downgrade();
        trigger.connect_clicked(move |_| {
            let (Some(inner), Some(source)) = (weak.upgrade(), source.upgrade()) else { return; };
            let sb = PlacesSidebar(inner);
            let index = sb.0.rows.borrow().iter().position(|r| r.button.widget().shares_state_with(&source));
            if let Some(i) = index && let Err(e) = action(&sb, i) { sb.0.error.replace(Some(e)); }
        })?;
        Ok(())
    }

    fn refresh(&self) -> Result<(), ToolkitError> {
        let (places, selected) = {
            let s = self.0.state.borrow();
            let mut places = s.catalog.places.clone();
            places.extend(s.shortcuts.iter().map(|l| Place::entry(shortcut_title(l), Some(l.clone()), PlaceKind::Shortcut, BOOKMARK_ICON)));
            places.retain(|p| visible_place(p, &s));
            if s.drop_targets.is_some() && s.new_bookmark_pending {
                places.push(Place::entry("New bookmark", None, PlaceKind::NewBookmark, "bookmark-new-symbolic"));
            }
            places.sort_by_key(|p| (section(p.kind), p.kind));
            (places, s.location.clone())
        };
        self.0.state.borrow_mut().new_bookmark_pending = false;
        let body = WidgetBox::new(BoxOrientation::Vertical, 2);
        body.widget().show()?;
        body.widget().set_margin_start(7);
        body.widget().set_margin_end(7);
        body.widget().set_margin_top(8);
        body.widget().set_margin_bottom(8);
        let mut rows = Vec::new();
        let quick = WidgetBox::new(BoxOrientation::Horizontal, 3);
        let mut previous = None;
        for place in places {
            let group = section(place.kind);
            if previous.is_some_and(|last| last != group) {
                let div = crate::separator::Separator::new(BoxOrientation::Horizontal);
                div.widget().set_name(Some("fileRule"))?;
                div.widget().show()?;
                body.pack_start(OwnedWidget::new(div), false, true, 6)?;
            }
            let button = self.place_button(&place)?;
            let is_sel = place.location.is_some() && place.location == selected;
            if is_sel { button.widget().set_state_flags(crate::widget::WidgetStateFlags::SELECTED, false)?; }
            self.connect_row_action(&button, &button, |sb, i| sb.activate(i, PlacesOpenFlags::NORMAL))?;
            if group == 0 {
                if previous.is_none() {
                    quick.widget().show()?;
                    body.pack_start(OwnedWidget::new(quick.clone()), false, true, 0)?;
                } else {
                    let rule = crate::separator::Separator::new(BoxOrientation::Vertical);
                    rule.widget().set_margin_top(7);
                    rule.widget().set_margin_bottom(7);
                    rule.widget().show()?;
                    quick.pack_start(OwnedWidget::new(rule), false, true, 0)?;
                }
                quick.pack_start(OwnedWidget::new(button.clone()), true, true, 0)?;
            } else if place.kind == PlaceKind::Volume && place.location.is_some() {
                let device = WidgetBox::new(BoxOrientation::Horizontal, 2);
                device.widget().show()?;
                device.pack_start(OwnedWidget::new(button.clone()), true, true, 0)?;
                let eject = Button::new("");
                eject.widget().set_name(Some("placeEject"))?;
                eject.set_relief(ButtonRelief::None)?;
                eject.set_image(Some(&self.icon("places-eject-symbolic", 16)?))?;
                eject.set_always_show_image(true)?;
                eject.widget().set_tooltip_text(Some("Eject"))?;
                eject.widget().show()?;
                self.connect_row_action(&eject, &button, Self::eject)?;
                device.pack_start(OwnedWidget::new(eject), false, true, 0)?;
                body.pack_start(OwnedWidget::new(device), false, true, 0)?;
            } else {
                body.pack_start(OwnedWidget::new(button.clone()), false, true, 0)?;
            }
            previous = Some(group);
            rows.push(PlaceRow { selected: is_sel, place, button });
        }
        self.0.scroller.set_child(Some(OwnedWidget::new(body))).map_err(hierarchy_err)?;
        self.0.rows.replace(rows);
        Ok(())
    }

    pub fn request_drag_action(&self, ctx: &crate::gdk_drag::GdkDragContext, dest: &PlaceLocation, src: &[PlaceLocation]) -> Result<i32, ToolkitError> {
        self.live()?;
        let ev = PlacesDragActionRequest { sidebar: self.clone(), context: ctx.clone(), destination: dest.clone(), source_files: Rc::from(src) };
        let mut action = 0;
        self.0.drag_action.emit_each(&ev, |v| action = v);
        Ok(action)
    }

    pub fn ask_drag_action(&self, actions: i32) -> Result<i32, ToolkitError> {
        self.live()?;
        let mut action = 0;
        self.0.drag_ask.emit_each(&PlacesDragAsk { sidebar: self.clone(), actions }, |v| action = v);
        Ok(action)
    }

    pub fn perform_drag_drop(&self, dest: &PlaceLocation, src: &[PlaceLocation], action: i32) -> Result<(), ToolkitError> {
        self.live()?;
        self.0.drag_drop.emit_each(&PlacesDragDrop { sidebar: self.clone(), destination: dest.clone(), source_files: Rc::from(src), action }, drop);
        Ok(())
    }

    pub fn notify_mount(&self, op: &crate::mount_operation::MountOperation) -> Result<(), ToolkitError> { self.notify_mount_operation(PlacesMountKind::Mount, op) }
    pub fn notify_unmount(&self, op: &crate::mount_operation::MountOperation) -> Result<(), ToolkitError> { self.notify_mount_operation(PlacesMountKind::Unmount, op) }

    fn notify_mount_operation(&self, kind: PlacesMountKind, op: &crate::mount_operation::MountOperation) -> Result<(), ToolkitError> {
        self.live()?;
        let sig = match kind { PlacesMountKind::Mount => &self.0.mount, PlacesMountKind::Unmount => &self.0.unmount };
        sig.emit_each(&PlacesMountNotification { sidebar: self.clone(), kind, operation: op.clone() }, drop);
        Ok(())
    }

    pub fn connect_drag_action_ask(&self, after: bool, cb: impl Fn(&PlacesDragAsk) -> i32 + 'static) -> HandlerId { self.0.drag_ask.connect(after, cb) }
    pub fn connect_drag_perform_drop(&self, after: bool, cb: impl Fn(&PlacesDragDrop) + 'static) -> HandlerId { self.0.drag_drop.connect(after, cb) }
}

fn section(kind: PlaceKind) -> u8 {
    match kind {
        PlaceKind::Recent | PlaceKind::Home => 0,
        PlaceKind::Volume | PlaceKind::Root => 2,
        PlaceKind::OtherLocations | PlaceKind::ConnectToServer => 3,
        _ => 1,
    }
}

fn validate_catalog(catalog: &PlacesCatalog) -> Result<(), ToolkitError> {
    for p in &catalog.places {
        if p.title.contains('\0') { return Err(err(ErrorKind::InvalidText, "places: invalid text")); }
        if !matches!(p.kind, PlaceKind::OtherLocations | PlaceKind::EnterLocation | PlaceKind::ConnectToServer | PlaceKind::NewBookmark | PlaceKind::Starred)
            && p.location.is_none() && !(p.kind == PlaceKind::Volume && p.volume.is_some())
        { return Err(err(ErrorKind::Io, "places: invalid location")); }
    }
    Ok(())
}

fn shortcut_title(loc: &PlaceLocation) -> String {
    crate::file_chooser::FileLocation::from_uri(loc.uri())
        .map_or_else(|_| loc.uri().to_owned(), |f| display_basename(f.path()))
}

fn visible_place(place: &Place, s: &PlacesState) -> bool {
    let local_only = s.booleans[PlacesBoolean::LocalOnly.index()];
    let remote = place.kind != PlaceKind::Recent && place.location.as_ref().is_some_and(|l| !l.is_local());
    if local_only && (remote || place.kind == PlaceKind::ConnectToServer) { return false; }
    if place.kind == PlaceKind::Root && s.booleans[PlacesBoolean::ShowOtherLocations.index()] { return false; }
    let prop = match place.kind {
        PlaceKind::Desktop => Some(PlacesBoolean::ShowDesktop),
        PlaceKind::Recent => Some(PlacesBoolean::ShowRecent),
        PlaceKind::Starred => Some(PlacesBoolean::ShowStarredLocation),
        PlaceKind::Trash => Some(PlacesBoolean::ShowTrash),
        PlaceKind::OtherLocations => Some(PlacesBoolean::ShowOtherLocations),
        PlaceKind::EnterLocation => Some(PlacesBoolean::ShowEnterLocation),
        PlaceKind::ConnectToServer => Some(PlacesBoolean::ShowConnectToServer),
        _ => None,
    };
    prop.is_none_or(|p| s.booleans[p.index()])
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum UserDirectory { Desktop, Documents, Download, Music, Pictures, PublicShare, Templates, Videos }

impl UserDirectory {
    pub const ALL: [Self; 8] = [Self::Desktop, Self::Documents, Self::Download, Self::Music, Self::Pictures, Self::PublicShare, Self::Templates, Self::Videos];
    fn info(self) -> (&'static str, &'static str) {
        match self {
            Self::Desktop => ("DESKTOP", "user-desktop-symbolic"),
            Self::Documents => ("DOCUMENTS", "folder-documents-symbolic"),
            Self::Download => ("DOWNLOAD", "folder-download-symbolic"),
            Self::Music => ("MUSIC", "folder-music-symbolic"),
            Self::Pictures => ("PICTURES", "folder-pictures-symbolic"),
            Self::PublicShare => ("PUBLICSHARE", "folder-publicshare-symbolic"),
            Self::Templates => ("TEMPLATES", "folder-templates-symbolic"),
            Self::Videos => ("VIDEOS", "folder-videos-symbolic"),
        }
    }
    pub fn icon_name(self) -> &'static str { self.info().1 }
    pub fn is_builtin(self) -> bool { !matches!(self, Self::Desktop | Self::Templates | Self::PublicShare) }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopBookmark { pub location: PlaceLocation, pub label: Option<String> }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopMount { pub name: String, pub path: PathBuf, pub icon_name: &'static str, pub used_percent: Option<u8> }

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DesktopVolumeMount { Fstab(PathBuf), UDisks2(String) }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopVolume { pub name: String, pub icon_name: String, pub mount: DesktopVolumeMount }

impl DesktopVolume {
    pub fn mount(&self) -> std::io::Result<PathBuf> {
        match &self.mount {
            DesktopVolumeMount::Fstab(mp) => {
                let st = std::process::Command::new("mount").arg(mp).stdin(std::process::Stdio::null()).status()?;
                if !st.success() { return Err(std::io::Error::other(format!("mount: {st}"))); }
                Ok(mp.clone())
            }
            DesktopVolumeMount::UDisks2(obj) => {
                let berr = |e: crate::desktop_bus::DesktopBusError| std::io::Error::other(e.to_string());
                let mut bus = DesktopBusConnection::connect_system().map_err(berr)?;
                let opts = BusValue::Array { element_signature: "{sv}".to_owned(), values: Vec::new() };
                let reply = bus.call_timeout(UDISKS_NAME, obj, UDISKS_FS, "Mount", vec![opts], crate::desktop_bus::MAX_DESKTOP_BUS_TIMEOUT).map_err(berr)?;
                match reply.body.as_slice() {
                    [BusValue::String(p)] if reply.kind == crate::desktop_bus::BusMessageKind::MethodReturn => Ok(PathBuf::from(p)),
                    _ => Err(std::io::Error::other(reply.error_name.unwrap_or_else(|| "UDisks2 Mount".to_owned()))),
                }
            }
        }
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct DesktopPlaces {
    pub home: Option<PathBuf>,
    pub user_directories: Vec<(UserDirectory, PathBuf)>,
    pub bookmarks: Vec<DesktopBookmark>,
    pub mounts: Vec<DesktopMount>,
    pub volumes: Vec<DesktopVolume>,
    pub bookmarks_file: Option<PathBuf>,
    pub discovered: bool,
}

impl DesktopPlaces {
    pub fn discover() -> Self {
        let home = std::env::var_os("HOME").filter(|h| !h.is_empty()).map(PathBuf::from);
        let config = std::env::var_os("XDG_CONFIG_HOME").filter(|c| !c.is_empty()).map(PathBuf::from)
            .or_else(|| home.as_ref().map(|h| h.join(".config")));
        let user_directories = match (&home, &config) {
            (Some(h), Some(c)) => read_user_directories(h, &c.join("user-dirs.dirs")),
            _ => Vec::new(),
        };
        let bookmarks_file = config.map(|c| c.join("gtk-3.0").join("bookmarks"));
        let mut places = Self {
            bookmarks: bookmarks_file.as_deref().map(read_bookmarks).unwrap_or_default(),
            bookmarks_file, ..Self::default()
        };
        if places.bookmarks.is_empty() {
            let legacy = home.as_ref().map(|h| read_bookmarks(&h.join(".gtk-bookmarks"))).unwrap_or_default();
            if !legacy.is_empty() && places.save_bookmarks(legacy.clone()).is_err() { places.bookmarks = legacy; }
        }
        let table = std::fs::read_to_string(MOUNTS_FILE).unwrap_or_default();
        let fstab = std::fs::read_to_string(FSTAB_FILE).unwrap_or_default();
        places.mounts = user_mounts(&table, home.as_deref());
        places.volumes = unmounted_volumes(&table, &fstab);
        places.home = home;
        places.user_directories = user_directories;
        places.discovered = true;
        places
    }

    pub fn user_directory(&self, kind: UserDirectory) -> Option<&Path> {
        self.user_directories.iter().find(|(k, _)| *k == kind).map(|(_, p)| p.as_path())
    }

    pub fn bookmark_label(&self, loc: &PlaceLocation) -> Option<&str> {
        self.bookmarks.iter().find(|b| b.location == *loc).and_then(|b| b.label.as_deref())
    }

    pub fn save_bookmarks(&mut self, bookmarks: Vec<DesktopBookmark>) -> std::io::Result<()> {
        let path = self.bookmarks_file.clone().ok_or(std::io::ErrorKind::NotFound)?;
        let mut text = String::new();
        for b in &bookmarks {
            text.push_str(b.location.uri());
            if let Some(l) = &b.label { text.push(' '); text.push_str(l); }
            text.push('\n');
        }
        let dir = path.parent().ok_or(std::io::ErrorKind::NotFound)?;
        std::fs::create_dir_all(dir)?;
        let tmp = dir.join(format!(".bookmarks.{}", std::process::id()));
        std::fs::write(&tmp, text)?;
        std::fs::rename(&tmp, &path)?;
        self.bookmarks = bookmarks;
        Ok(())
    }

    pub fn catalog(&self) -> PlacesCatalog {
        let mut places = Vec::new();
        if let Ok(recent) = PlaceLocation::from_uri(RECENT_URI) {
            places.push(Place::entry("Recent", Some(recent), PlaceKind::Recent, "document-open-recent-symbolic"));
        }
        let mut push = |title: String, path: &Path, kind, icon: &str| {
            if let Some(loc) = path_location(path) { places.push(Place::entry(title, Some(loc), kind, icon)); }
        };
        let home = self.home.as_deref();
        if let Some(h) = home { push("Home".to_owned(), h, PlaceKind::Home, "user-home-symbolic"); }
        if let Some(d) = self.user_directory(UserDirectory::Desktop).filter(|d| Some(*d) != home) {
            push("Desktop".to_owned(), d, PlaceKind::Desktop, "user-desktop-symbolic");
        }
        let mut shown: Vec<&Path> = Vec::new();
        for (kind, path) in &self.user_directories {
            if !kind.is_builtin() || Some(path.as_path()) == home || shown.contains(&path.as_path()) { continue; }
            shown.push(path);
            let title = path_location(path).and_then(|l| self.bookmark_label(&l).map(str::to_owned))
                .unwrap_or_else(|| display_basename(path));
            push(title, path, PlaceKind::UserDirectory, kind.icon_name());
        }
        if let Ok(trash) = PlaceLocation::from_uri(TRASH_URI) {
            places.push(Place::entry("Trash", Some(trash), PlaceKind::Trash, "user-trash-symbolic"));
        }
        for m in &self.mounts {
            if let Some(loc) = path_location(&m.path) {
                let mut place = Place::entry(m.name.clone(), Some(loc), PlaceKind::Volume, m.icon_name);
                place.used_percent = m.used_percent;
                places.push(place);
            }
        }
        for v in &self.volumes {
            places.push(Place { title: v.name.clone(), location: None, kind: PlaceKind::Volume, icon_name: Some(v.icon_name.clone()), volume: Some(v.clone()), used_percent: None });
        }
        if let Some(root) = path_location(Path::new("/")) {
            places.push(Place::entry("Computer", Some(root), PlaceKind::Root, HARDDISK_ICON));
        }
        for b in &self.bookmarks {
            let file = crate::file_chooser::FileLocation::from_uri(b.location.uri()).ok();
            let builtin = file.as_ref().is_some_and(|f| self.user_directories.iter().any(|(k, p)| k.is_builtin() && p == f.path()));
            if builtin || file.as_ref().is_some_and(|f| !f.path().exists()) { continue; }
            let title = b.label.clone().unwrap_or_else(|| file.as_ref().map_or_else(|| b.location.uri().to_owned(), |f| display_basename(f.path())));
            let icon = if file.is_some() { BOOKMARK_ICON } else { NETWORK_MOUNT_ICON };
            places.push(Place::entry(title, Some(b.location.clone()), PlaceKind::Bookmark, icon));
        }
        for (title, kind, icon) in [
            ("Starred", PlaceKind::Starred, "starred-symbolic"),
            ("Enter Location", PlaceKind::EnterLocation, "network-server-symbolic"),
            ("Connect to Server", PlaceKind::ConnectToServer, "network-server-symbolic"),
            ("Other Locations", PlaceKind::OtherLocations, "list-add-symbolic"),
        ] {
            places.push(Place::entry(title, None, kind, icon));
        }
        PlacesCatalog { places }
    }
}

fn path_location(path: &Path) -> Option<PlaceLocation> {
    PlaceLocation::from_uri(crate::file_chooser::FileLocation::from_path(path).ok()?.uri()).ok()
}

fn display_basename(path: &Path) -> String {
    path.file_name().map_or_else(|| path.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned())
}

fn read_user_directories(home: &Path, file: &Path) -> Vec<(UserDirectory, PathBuf)> {
    let mut found: Vec<(UserDirectory, PathBuf)> = Vec::new();
    for line in std::fs::read_to_string(file).unwrap_or_default().lines() {
        let Some(rest) = line.trim_start().strip_prefix("XDG_") else { continue; };
        let Some(kind) = UserDirectory::ALL.into_iter().find(|k| rest.strip_prefix(k.info().0).is_some_and(|r| r.starts_with("_DIR"))) else { continue; };
        let rest = &rest[kind.info().0.len() + 4..];
        let Some(rest) = rest.trim_start().strip_prefix('=').and_then(|r| r.trim_start().strip_prefix('"')) else { continue; };
        let (rel, rest) = match rest.strip_prefix("$HOME") {
            Some(r) => (true, r),
            None if rest.starts_with('/') => (false, rest),
            None => continue,
        };
        let Some(end) = rest.rfind('"') else { continue; };
        let val = rest[..end].strip_suffix('/').unwrap_or(&rest[..end]);
        let path = if rel { home.join(val.trim_start_matches('/')) } else { PathBuf::from(val) };
        found.retain(|(e, _)| *e != kind);
        found.push((kind, path));
    }
    if !found.iter().any(|(k, _)| *k == UserDirectory::Desktop) {
        found.push((UserDirectory::Desktop, home.join("Desktop")));
    }
    found.sort_by_key(|(k, _)| *k);
    found
}

fn read_bookmarks(file: &Path) -> Vec<DesktopBookmark> {
    std::fs::read_to_string(file).unwrap_or_default().lines().filter(|l| !l.is_empty()).filter_map(|l| {
        let (uri, label) = l.split_once(' ').map_or((l, None), |(u, lbl)| (u, Some(lbl.to_owned())));
        Some(DesktopBookmark { location: PlaceLocation::from_uri(uri).ok()?, label })
    }).collect()
}

fn unescape_mount_field(field: &str) -> String {
    let (mut bytes, raw, mut i) = (Vec::with_capacity(field.len()), field.as_bytes(), 0);
    while i < raw.len() {
        let oct = raw.get(i + 1..i + 4).and_then(|d| u8::from_str_radix(std::str::from_utf8(d).ok()?, 8).ok());
        match (raw[i], oct) {
            (b'\\', Some(v)) => { bytes.push(v); i += 4; }
            (b, _) => { bytes.push(b); i += 1; }
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn current_user() -> (Option<u32>, Option<String>) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let uid = std::fs::metadata("/proc/self").ok().map(|m| m.uid());
        let name = uid.and_then(|uid| {
            std::fs::read_to_string("/etc/passwd").ok()?.lines().find_map(|line| {
                let f: Vec<&str> = line.split(':').collect();
                (f.get(2)?.parse::<u32>().ok()? == uid).then(|| f[0].to_owned())
            })
        }).or_else(|| std::env::var("USER").ok());
        (uid, name)
    }
    #[cfg(not(unix))]
    {
        (None, std::env::var("USERNAME").or_else(|_| std::env::var("USER")).ok())
    }
}

fn user_mounts(table: &str, home: Option<&Path>) -> Vec<DesktopMount> {
    let (uid, user) = current_user();
    let accessible = |p: &Path| std::fs::read_dir(p).is_ok();
    let mut mounts: Vec<DesktopMount> = Vec::new();
    for line in table.lines() {
        let mut f = line.split_whitespace();
        let (Some(dev), Some(path), Some(fs)) = (f.next(), f.next(), f.next()) else { continue; };
        #[cfg(unix)]
        let dev = unescape_mount_field(dev);
        #[cfg(not(unix))]
        let _ = dev;
        let mp = unescape_mount_field(path);
        if SYSTEM_FS.contains(&fs) || mp.split('/').any(|p| p.starts_with('.')) { continue; }
        let runtime = match (uid, &user) {
            (Some(0), _) => mp.starts_with("/run/media/"),
            (_, Some(u)) => mp.strip_prefix("/run/media/").and_then(|r| r.strip_prefix(u.as_str())).is_some_and(|r| r.starts_with('/')),
            _ => false,
        };
        let path = PathBuf::from(&mp);
        let shown = if runtime || mp.starts_with("/media/") {
            let parent = path.parent().unwrap_or(Path::new("/"));
            let parent_ok = !parent.to_string_lossy().starts_with("/media/") || accessible(parent);
            #[cfg(unix)]
            let block = {
                use std::os::unix::fs::FileTypeExt;
                dev.starts_with('/') && std::fs::metadata(&dev).is_ok_and(|m| m.file_type().is_block_device())
            };
            #[cfg(not(unix))]
            let block = false;
            parent_ok && (!block || accessible(&path))
        } else {
            home.is_some_and(|h| path.starts_with(h) && path != h)
        };
        if !shown || mounts.iter().any(|m| m.path == path) { continue; }
        let name = guess_mount_name(&path);
        let used_percent = if dev.starts_with("/dev/") { disk_usage(&path) } else { None };
        mounts.push(DesktopMount { used_percent, icon_name: guess_mount_icon(fs, &name), name, path });
    }
    mounts
}

// Query local devices once during discovery, never during layout or painting.
fn disk_usage(path: &Path) -> Option<u8> {
    let out = std::process::Command::new("/usr/bin/stat").args(["-f", "--format=%b %f", "--"]).arg(path).output().ok()?;
    if !out.status.success() { return None; }
    let mut fields = std::str::from_utf8(&out.stdout).ok()?.split_whitespace();
    let total = fields.next()?.parse::<u64>().ok()?;
    let free = fields.next()?.parse::<u64>().ok()?;
    (total > 0).then(|| (100. * total.saturating_sub(free) as f64 / total as f64).round() as u8)
}

fn guess_mount_icon(fs: &str, name: &str) -> &'static str {
    let lower = name.to_lowercase();
    if ["nfs", "nfs4", "smbfs", "cifs", "ncpfs", "sshfs"].contains(&fs) { NETWORK_MOUNT_ICON }
    else if ["cdrom", "cdrw", "dvd", "cdwriter"].iter().any(|p| lower.starts_with(p)) { "media-optical-symbolic" }
    else if ["floppy", "zip", "jaz"].iter().any(|p| lower.starts_with(p)) { "media-floppy-symbolic" }
    else { HARDDISK_ICON }
}

fn guess_mount_name(path: &Path) -> String {
    if path == Path::new("/") { "Filesystem root".to_owned() } else { display_basename(path) }
}

struct FstabEntry { spec: String, mount_point: PathBuf, filesystem: String, options: Vec<String> }

fn read_fstab(fstab: &str) -> Vec<FstabEntry> {
    fstab.lines().filter(|l| !l.trim_start().starts_with('#')).filter_map(|line| {
        let mut f = line.split_whitespace();
        let (spec, mp, filesystem) = (unescape_mount_field(f.next()?), unescape_mount_field(f.next()?), f.next()?.to_owned());
        if ["ignore", "swap", "none"].contains(&mp.as_str()) { return None; }
        let options = f.next().unwrap_or_default().split(',').map(str::to_owned).collect();
        Some(FstabEntry { spec, mount_point: PathBuf::from(mp), filesystem, options })
    }).collect()
}

fn unmounted_volumes(table: &str, fstab: &str) -> Vec<DesktopVolume> {
    let mounted: Vec<PathBuf> = table.lines().filter_map(|l| l.split_whitespace().nth(1)).map(|p| PathBuf::from(unescape_mount_field(p))).collect();
    let entries = read_fstab(fstab);
    let has_opt = |e: &FstabEntry, names: &[&str]| e.options.iter().any(|o| names.contains(&o.split_once('=').map_or(o.as_str(), |(n, _)| n)));
    let mut vols: Vec<DesktopVolume> = entries.iter()
        .filter(|e| (has_opt(e, &["user", "users"]) || e.spec.starts_with("/vol")) && !has_opt(e, &["loop"]) && !mounted.contains(&e.mount_point))
        .map(|e| {
            let name = guess_mount_name(&e.mount_point);
            DesktopVolume { icon_name: guess_mount_icon(&e.filesystem, &name).to_owned(), name, mount: DesktopVolumeMount::Fstab(e.mount_point.clone()) }
        }).collect();
    vols.extend(udisks_volumes(&entries).unwrap_or_default());
    vols
}

type BusProps = Vec<(String, BusValue)>;
fn bprop<'a>(p: &'a BusProps, name: &str) -> Option<&'a BusValue> { p.iter().find(|(k, _)| k == name).map(|(_, v)| v) }
fn bstr(p: &BusProps, name: &str) -> String {
    match bprop(p, name) { Some(BusValue::String(s) | BusValue::ObjectPath(s)) => s.clone(), _ => String::new() }
}
fn bbool(p: &BusProps, name: &str) -> bool { matches!(bprop(p, name), Some(BusValue::Bool(true))) }

fn managed_objects(body: &[BusValue]) -> Vec<(String, Vec<(String, BusProps)>)> {
    fn arr(v: &BusValue) -> &[BusValue] { match v { BusValue::Array { values, .. } => values.as_slice(), _ => &[] } }
    let [objects] = body else { return Vec::new(); };
    arr(objects).iter().filter_map(|obj| {
        let BusValue::DictEntry(path, ifaces) = obj else { return None; };
        let BusValue::ObjectPath(path) = path.as_ref() else { return None; };
        let ifaces = arr(ifaces).iter().filter_map(|iface| {
            let BusValue::DictEntry(name, props) = iface else { return None; };
            let BusValue::String(name) = name.as_ref() else { return None; };
            let props = arr(props).iter().filter_map(|e| match e {
                BusValue::DictEntry(k, v) => match (k.as_ref(), v.as_ref()) {
                    (BusValue::String(k), BusValue::Variant(v)) => Some((k.clone(), (**v).clone())),
                    _ => None,
                },
                _ => None,
            }).collect();
            Some((name.clone(), props))
        }).collect();
        Some((path.clone(), ifaces))
    }).collect()
}

fn udisks_volumes(fstab: &[FstabEntry]) -> Result<Vec<DesktopVolume>, crate::desktop_bus::DesktopBusError> {
    let mut bus = DesktopBusConnection::connect_system()?;
    let started = bus.call("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "StartServiceByName",
        vec![BusValue::String(UDISKS_NAME.to_owned()), BusValue::U32(0)])?;
    if !matches!(started.body.as_slice(), [BusValue::U32(1 | 2)]) { return Ok(Vec::new()); }
    let reply = bus.call(UDISKS_NAME, UDISKS_PATH, "org.freedesktop.DBus.ObjectManager", "GetManagedObjects", Vec::new())?;
    let objects = managed_objects(&reply.body);
    let mut vols = Vec::new();
    for (path, ifaces) in &objects {
        let find = |n: &str| ifaces.iter().find(|(i, _)| i == n).map(|(_, p)| p);
        let (Some(block), Some(fs)) = (find(UDISKS_BLOCK), find(UDISKS_FS)) else { continue; };
        let drive_path = bstr(block, "Drive");
        let mounted = matches!(bprop(fs, "MountPoints"), Some(BusValue::Array { values, .. }) if !values.is_empty());
        if bbool(block, "HintIgnore") || bstr(block, "IdUsage") != "filesystem" || mounted || drive_path.is_empty() || drive_path == "/" {
            continue;
        }
        let mut dev_bytes = match bprop(block, "Device") { Some(BusValue::ByteArray(b)) => b.clone(), _ => Vec::new() };
        if dev_bytes.last() == Some(&0) { dev_bytes.pop(); }
        let device = PathBuf::from(String::from_utf8_lossy(&dev_bytes).into_owned());
        let (uuid, label) = (bstr(block, "IdUUID"), bstr(block, "IdLabel"));
        let listed = fstab.iter().any(|e| {
            (!uuid.is_empty() && e.spec.strip_prefix("UUID=") == Some(uuid.as_str()))
                || (!label.is_empty() && e.spec.strip_prefix("LABEL=") == Some(label.as_str()))
                || std::fs::canonicalize(&e.spec).is_ok_and(|s| s == device)
        });
        if listed { continue; }
        let hint = bstr(block, "HintName");
        let name = if !hint.is_empty() { hint } else if !label.is_empty() { label } else {
            let sz = match bprop(block, "Size") { Some(BusValue::U64(s)) => *s, _ => 0 };
            format!("{} Volume", crate::file_chooser::format_size(sz))
        };
        let symbolic = bstr(block, "HintSymbolicIconName");
        let icon_name = if !symbolic.is_empty() { symbolic } else {
            let drive = objects.iter().find(|(p, _)| *p == drive_path)
                .and_then(|(_, ifs)| ifs.iter().find(|(i, _)| i == UDISKS_DRIVE)).map(|(_, p)| p.clone()).unwrap_or_default();
            let optical = matches!(bprop(&drive, "MediaCompatibility"),
                Some(BusValue::Array { values, .. }) if values.iter().any(|m| matches!(m, BusValue::String(s) if s.starts_with("optical"))));
            let hint_icon = bstr(block, "HintIconName");
            let base = if !hint_icon.is_empty() { hint_icon }
                else if optical { "drive-optical".to_owned() }
                else if bstr(&drive, "ConnectionBus") == "usb" { "drive-removable-media-usb".to_owned() }
                else if bbool(&drive, "MediaRemovable") || bbool(&drive, "Removable") { "drive-removable-media".to_owned() }
                else { "drive-harddisk".to_owned() };
            format!("{base}-symbolic")
        };
        vols.push(DesktopVolume { name, icon_name, mount: DesktopVolumeMount::UDisks2(path.clone()) });
    }
    Ok(vols)
}

type FileStamp = Option<(Option<std::time::SystemTime>, u64, u64)>;
fn file_stamp(path: &Path) -> FileStamp {
    let m = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    let ino = { use std::os::unix::fs::MetadataExt; m.ino() };
    #[cfg(not(unix))]
    let ino = 0;
    Some((m.modified().ok(), m.len(), ino))
}

#[derive(Eq, PartialEq)]
struct PlacesStamp { files: [FileStamp; 3], mounts: String }
fn places_stamp(bookmarks: Option<&Path>) -> PlacesStamp {
    PlacesStamp {
        files: [file_stamp(Path::new(FSTAB_FILE)), file_stamp(Path::new(BLOCK_DEV_DIR)), bookmarks.and_then(file_stamp)],
        mounts: std::fs::read_to_string(MOUNTS_FILE).unwrap_or_default(),
    }
}

#[derive(Default)]
struct MonitorState { changed: bool, waker: Option<Waker> }

pub struct DesktopPlacesMonitor { shared: Arc<Mutex<MonitorState>>, _task: crate::concurrency::TaskHandle }

impl DesktopPlacesMonitor {
    pub fn new(places: &DesktopPlaces) -> std::io::Result<Self> {
        let shared = Arc::new(Mutex::new(MonitorState::default()));
        let bookmarks = places.bookmarks_file.clone();
        let mut stamp = places_stamp(bookmarks.as_deref());
        let task = crate::concurrency::thread("hex-places-monitor").share(&shared).run(move |ctx, watcher| {
            while ctx.sleep(POLL_INTERVAL) {
                let cur = places_stamp(bookmarks.as_deref());
                if cur == stamp { continue; }
                stamp = cur;
                let waker = {
                    let mut s = watcher.lock().unwrap_or_else(PoisonError::into_inner);
                    s.changed = true;
                    s.waker.take()
                };
                if let Some(w) = waker { w.wake(); }
            }
        });
        Ok(Self { shared, _task: task })
    }

    pub fn changed(&self) -> DesktopPlacesChange { DesktopPlacesChange(self.shared.clone()) }
}

pub struct DesktopPlacesChange(Arc<Mutex<MonitorState>>);
impl std::future::Future for DesktopPlacesChange {
    type Output = ();
    fn poll(self: std::pin::Pin<&mut Self>, ctx: &mut Context<'_>) -> Poll<()> {
        let mut s = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if std::mem::take(&mut s.changed) { Poll::Ready(()) }
        else { s.waker = Some(ctx.waker().clone()); Poll::Pending }
    }
}

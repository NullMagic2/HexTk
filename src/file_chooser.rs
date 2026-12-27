//! Module: hex_toolkit.file_chooser
//! Purpose: Local file selection, async folder listing/search, chooser widget, dialog, native portal, and button.

use crate::accelerator::{ACCEL_ALT, ACCEL_CONTROL, ACCEL_HYPER, ACCEL_META, ACCEL_MOD4, ACCEL_SHIFT, ACCEL_SUPER};
use crate::box_layout::BoxOrientation;
use crate::cell_renderer::{CellRendererPixbuf, CellRendererText, CellValue};
use crate::check_button::CheckButton;
use crate::clipboard::Clipboard;
use crate::column_store::{ColumnIter, ColumnListStore, ColumnModel, ColumnType, ColumnValue};
use crate::combo_box::{ComboBox, ComboBoxText, ComboProperty};
use crate::context::{MainContext, TaskId};
use crate::css::CssProvider;
use crate::desktop_bus::BusValue;
use crate::dialog::{
    DialogOutcome, DialogResponseRevision, DialogWindow, MessageButtons, MessageDialog,
    MessageType, NativeDialog, NativeDialogClass, ResponseId,
};
use crate::entry::{Entry, EntryClipboardServices};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::event_controller::{ClassHandlerSlot, ControllerError, EventController, EventControllerClass};
use crate::file_preview::FilePreview;
use crate::file_filter::{
    FileFilter, FileFilterFlags, FileFilterInfo, FileFilterVariant, FileFilterVariantRule,
    FilterMimeDatabase,
};
use crate::gdk_event::{GdkEvent, GdkEventType};
use crate::geometry::GdkRectangle;
use crate::icon_set::IconSize;
use crate::identity::OwnerId;
use crate::image::{Image, ImageIconProvider};
use crate::list_selection::ListSelectionMode;
use crate::paned::Paned;
use crate::places_sidebar::{
    DesktopBookmark, DesktopPlaces, DesktopPlacesMonitor, DesktopVolume, PlaceLocation,
    PlacesAction, PlacesBoolean, PlacesSidebar, UserDirectory,
};
use crate::popover::Popover;
use crate::scrolled_window::ScrolledWindow;
use crate::selection_data::SelectionTarget;
use crate::separator::Separator;
use crate::settings::Settings;
use crate::signal::{HandlerId, Signal};
use crate::style_context::STYLE_PROVIDER_PRIORITY_APPLICATION;
use crate::text_layout::TextEllipsizeMode;
use crate::tree_model_sort::TreeSortOrder;
use crate::tree_path::TreePath;
use crate::tree_view::{view_event_point, TreeView};
use crate::tree_view_column::TreeViewColumn;
use crate::unicode_normalization::{full_casefold, is_unicode_mark, normalize, NormalizationForm};
use crate::uri_launcher::{portal_option, portal_request, PortalCall, PortalOutcome, UriParent};
use crate::widget::{Button, Label, WidgetChange, WidgetError, WidgetEventKind, WidgetFocusDirection, WidgetState};
use crate::widget_box::WidgetBox;
use crate::widget_layout::{WidgetLayoutAxis, WidgetMargins};
use crate::widget_object::{OwnedWidget, WidgetObject};
use crate::window::{Window, WindowType};
use crate::window_group::WindowGroup;
use std::cell::{Cell, RefCell};
use std::collections::{HashSet, VecDeque};
#[cfg(unix)]
use std::ffi::OsString;
use std::fmt;
use std::future::Future;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::pin::Pin;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::task::{Context, Poll, Waker};
use std::time::SystemTime;

pub(crate) const FILE_URI_PREFIX: &str = "file://";
const NAVIGATION_STYLE: &str = "
    button#fileNavigation { font-size: 20px; font-weight: bold; min-width: 22px; padding: 1px 6px; background-color: transparent; border: 0; }
    button#fileNavigation:disabled { color: #696d75; }
    button#fileNavigation:hover, button#fileSearch:hover { background-color: rgba(128,128,128,0.22); }
    entry#fileSearch:focus { border-color: #0078d4; caret-color: #0078d4; }
    button#fileSearch { border: 0; background-color: transparent; }
    button#fileLocation, entry#fileLocation { border: 1px solid rgba(128,128,128,0.28); padding: 6px 10px; border-radius: 8px; }
    entry#fileLocation:focus { border: 2px solid #3869bb; padding: 5px 9px; }
";
const ACCEPT_RESPONSES: [ResponseId; 4] = [ResponseId::ACCEPT, ResponseId::OK, ResponseId::YES, ResponseId::APPLY];
const NATIVE_BUTTONS: [(&str, ResponseId); 2] = [("_Open", ResponseId::ACCEPT), ("_Cancel", ResponseId::CANCEL)];
const SIZE_UNITS: [&str; 6] = ["kB", "MB", "GB", "TB", "PB", "EB"];
const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const FOLDER_OVER_FILE_ERROR: &str = "The folder could not be created, as a file with the same \
name already exists.  Try using a different name for the folder, or rename the file first.";

fn err_m(k: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Model, k, msg) }
fn comp_err(e: impl fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Model, ErrorKind::InvalidArgument, format!("file chooser: component: {:?}", format!("{e:?}")))
}
fn win_err(e: impl fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Model, ErrorKind::Native, format!("file chooser: window: {:?}", format!("{e:?}")))
}
fn io_err(path: &Path, source: impl fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Model, ErrorKind::Io, format!("file chooser: io (path={:?}, source={source:?})", path.to_path_buf()))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileChooserAction { Open, Save, SelectFolder, CreateFolder }
fn is_saving(a: FileChooserAction) -> bool { matches!(a, FileChooserAction::Save | FileChooserAction::CreateFolder) }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[repr(i32)]
pub enum FileChooserConfirmation { #[default] Confirm = 0, AcceptFilename = 1, SelectAgain = 2 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum OpMode { Browse, Search, Recent, OtherLocations }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum FileChooserSortColumn { #[default] Name, Location, Size, Type, Modified }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FileChooserViewSettings {
    pub show_size_column: bool, pub show_type_column: bool, pub sort_column: FileChooserSortColumn,
    pub sort_ascending: bool, pub sort_directories_first: bool, pub clock_24h: bool, pub date_with_time: bool,
}
impl Default for FileChooserViewSettings {
    fn default() -> Self {
        Self { show_size_column: true, show_type_column: true, sort_column: FileChooserSortColumn::Name, sort_ascending: true, sort_directories_first: false, clock_24h: true, date_with_time: false }
    }
}

#[derive(Clone)]
pub struct FileChooserDesktopSettings {
    pub places: DesktopPlaces, pub location_title: Option<String>,
    pub folder_display_name: Option<FileChooserFile>, pub clipboard: Option<Clipboard>,
}
impl Default for FileChooserDesktopSettings { fn default() -> Self { Self::with_places(DesktopPlaces::discover()) } }
impl FileChooserDesktopSettings {
    fn with_places(places: DesktopPlaces) -> Self { Self { places, location_title: None, folder_display_name: None, clipboard: None } }
    pub fn home(&self) -> Option<FileLocation> { FileLocation::from_path(self.places.home.as_deref()?).ok() }
    pub fn desktop(&self) -> Option<FileLocation> { FileLocation::from_path(self.places.user_directory(UserDirectory::Desktop)?).ok() }
    pub fn bookmarks(&self) -> Vec<(FileLocation, Option<String>)> {
        self.places.bookmarks.iter().filter_map(|b| Some((FileLocation::from_uri(b.location.uri()).ok()?, b.label.clone()))).collect()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum WidgetAction {
    DesktopFolder, DownFolder, HomeFolder, LocationPopup(Option<String>), LocationPopupOnPaste,
    LocationTogglePopup, PlacesShortcut, QuickBookmark(i32), RecentShortcut, SearchShortcut, ShowHidden, UpFolder,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileChooserWidgetProperty { SearchMode, Subtitle }
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FileChooserWidgetPropertyValue { SearchMode(bool), Subtitle(Option<String>) }
#[derive(Clone, Debug)]
pub struct FileChooserWidgetNotification { pub property: FileChooserWidgetProperty, pub value: FileChooserWidgetPropertyValue }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FileLocation { path: PathBuf, uri: String }
impl FileLocation {
    pub fn from_path(path: &Path) -> Result<Self, ToolkitError> {
        if !path.is_absolute() { return Err(err_m(ErrorKind::Io, "file chooser: relative path")); }
        let normalized = normalize_path(path)?;
        let encoded = encode_uri_path(&path_bytes(&normalized)?)?;
        Ok(Self { path: normalized, uri: format!("{FILE_URI_PREFIX}{encoded}") })
    }
    pub fn from_uri(uri: &str) -> Result<Self, ToolkitError> {
        let rem = || err_m(ErrorKind::Unsupported, "file chooser: remote unsupported");
        let suffix = uri.strip_prefix(FILE_URI_PREFIX).ok_or_else(rem)?;
        let encoded = if suffix.starts_with('/') { suffix }
        else { suffix.strip_prefix("localhost/").map(|s| &uri[uri.len() - s.len() - 1..]).ok_or_else(rem)? };
        if encoded.contains(['?', '#']) { return Err(err_m(ErrorKind::InvalidText, "file chooser: invalid uri")); }
        Self::from_path(&path_from_bytes(decode_uri_path(encoded)?)?)
    }
    pub fn path(&self) -> &Path { &self.path }
    pub fn uri(&self) -> &str { &self.uri }
}

#[derive(Clone, Debug)]
pub struct FileChooserFile {
    location: FileLocation, display_name: String, directory: bool, hidden: bool,
    mime_type: Option<String>, size: Option<u64>, modified: Option<SystemTime>,
}
impl FileChooserFile {
    #[cfg(test)]
    fn from_observation(location: FileLocation, name: &str, directory: bool, hidden: bool, mime: Option<&str>) -> Self {
        Self { location, display_name: name.into(), directory, hidden, mime_type: mime.map(str::to_owned), size: None, modified: None }
    }
    pub fn size(&self) -> Option<u64> { self.size }
    pub fn modified(&self) -> Option<SystemTime> { self.modified }
    pub fn location(&self) -> &FileLocation { &self.location }
    pub fn display_name(&self) -> &str { &self.display_name }
    pub fn mime_type(&self) -> Option<&str> { self.mime_type.as_deref() }
}

pub trait FileChooserMetadataProvider: Send + Sync {
    fn mime_type(&self, path: &Path, metadata: &std::fs::Metadata) -> Result<Option<String>, String>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileChooserProperty { Action, CreateFolders, Filter, LocalOnly, SelectMultiple, ShowHidden }
#[derive(Clone)]
pub struct FileChooserNotification { pub property: FileChooserProperty }
#[derive(Clone, Debug)]
pub struct FileChooserSelection { pub files: Vec<FileLocation>, pub preview: Option<FileLocation> }

struct WorkerState<T> { result: Option<T>, waker: Option<Waker> }
struct WorkerFuture<T>(Arc<Mutex<WorkerState<T>>>);
impl<T> Future for WorkerFuture<T> {
    type Output = T;
    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<T> {
        let mut s = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        match s.result.take() { Some(r) => Poll::Ready(r), None => { s.waker = Some(cx.waker().clone()); Poll::Pending } }
    }
}
fn spawn_worker<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Result<WorkerFuture<T>, ToolkitError> {
    let sh = Arc::new(Mutex::new(WorkerState { result: None, waker: None }));
    let out = sh.clone();
    crate::concurrency::submit_io(move || {
        let r = work();
        let w = { let mut s = out.lock().unwrap_or_else(PoisonError::into_inner); s.result = Some(r); s.waker.take() };
        if let Some(w) = w { w.wake(); }
    }).map_err(|e| ToolkitError::message(ErrorDomain::Model, ErrorKind::Io, format!("file chooser: io pool: {e}")))?;
    Ok(WorkerFuture(sh))
}

struct DirListing {
    owner: OwnerId, request: u64, folder: FileLocation, files: Vec<FileChooserFile>,
    missing: Option<FileLocation>, activate: Option<FileLocation>,
}

#[derive(Default)]
struct FolderHistory { folders: Vec<FileLocation>, current: usize, requested: Option<usize> }
impl FolderHistory {
    fn visit(&mut self, folder: &FileLocation) {
        if let Some(i) = self.requested.take().filter(|&i| self.folders.get(i) == Some(folder)) { self.current = i; }
        else if self.folders.get(self.current) != Some(folder) {
            self.folders.truncate(self.current + 1);
            if self.folders.len() >= 100 { self.folders.remove(0); }
            self.folders.push(folder.clone());
            self.current = self.folders.len() - 1;
        }
    }
}

struct ChooserState {
    history: FolderHistory, next_request: u64, pending: Option<u64>, pending_select: Option<(FileLocation, bool)>,
    folder: Option<FileLocation>, files: Vec<FileChooserFile>, selection: Vec<FileLocation>,
    cursor: Option<FileLocation>, action: FileChooserAction, multiple: bool, hidden: bool,
    local_only: bool, create_folders: bool, filters: Vec<FileFilter>, filter: Option<FileFilter>,
    operation_mode: OpMode, search_return: OpMode, location_visible: bool, path_tip: Option<FileLocation>,
    desktop: FileChooserDesktopSettings, view: FileChooserViewSettings,
    search_results: Vec<FileChooserFile>, search_running: bool,
}

struct FolderControls {
    body: WidgetBox, open: Button, popover: Popover, name: Entry, create: Button, error: Label,
    handlers: RefCell<Vec<(Button, HandlerId)>>, name_handler: Cell<Option<HandlerId>>,
    change_handler: Cell<Option<HandlerId>>, check: Cell<u64>, check_task: Cell<Option<TaskId>>,
}
impl FolderControls {
    fn new() -> Result<Self, ToolkitError> {
        let (body, editor, row) = (WidgetBox::new(BoxOrientation::Horizontal, 0), WidgetBox::new(BoxOrientation::Vertical, 6), WidgetBox::new(BoxOrientation::Horizontal, 6));
        let (open, title, name, create, error) = (Button::new("New Folder"), Label::new("Folder Name"), Entry::new("")?, Button::new("Create"), Label::new(""));
        pack_visible(&row, &[(OwnedWidget::new(name.clone()), true), (OwnedWidget::new(create.clone()), false)])?;
        pack_visible(&editor, &[(OwnedWidget::new(title), false), (OwnedWidget::new(row), false), (OwnedWidget::new(error.clone()), false)])?;
        pack_visible(&body, &[(OwnedWidget::new(open.clone()), false)])?;
        editor.widget().set_visible(true)?;
        create.widget().set_sensitive(false)?; create.widget().set_can_default(true)?;
        let popover = Popover::new(Some(&open.widget())).map_err(comp_err)?;
        popover.set_transitions_enabled(false).map_err(comp_err)?;
        popover.set_child(Some(&OwnedWidget::new(editor))).map_err(comp_err)?;
        popover.set_default_widget(Some(&OwnedWidget::new(create.clone()))).map_err(comp_err)?;
        body.widget().set_no_show_all(true)?; body.widget().set_visible(false)?;
        Ok(Self {
            body, open, popover, name, create, error, handlers: RefCell::new(Vec::new()),
            name_handler: Cell::new(None), change_handler: Cell::new(None), check: Cell::new(0), check_task: Cell::new(None),
        })
    }
}
impl Drop for FolderControls {
    fn drop(&mut self) {
        for (b, h) in self.handlers.get_mut().drain(..) { b.disconnect_clicked(h); }
        if let Some(h) = self.name_handler.take() { self.name.disconnect_activate(h); }
        if let Some(h) = self.change_handler.take() { self.name.editable().disconnect_change(h); }
    }
}

struct FileListView {
    scrolled: ScrolledWindow, tree: TreeView, columns: Vec<(FileChooserSortColumn, TreeViewColumn)>,
    icons: CellRendererPixbuf, placeholder: Label, rows: RefCell<Vec<FileLocation>>, syncing: Cell<bool>,
}
impl FileListView {
    fn new() -> Result<Self, ToolkitError> {
        let tree = TreeView::new().map_err(comp_err)?;
        tree.widget().set_name(Some("fileList"))?;
        let icons = CellRendererPixbuf::new();
        let mut columns = Vec::new();
        for (kind, title, col_i, min_w) in [
            (FileChooserSortColumn::Name, "Name", 0, 156), (FileChooserSortColumn::Location, "Location", 2, 128),
            (FileChooserSortColumn::Size, "Size", 3, 80), (FileChooserSortColumn::Type, "Type", 4, 102),
            (FileChooserSortColumn::Modified, "Modified", 5, 128),
        ] {
            let col = TreeViewColumn::new().map_err(comp_err)?;
            col.set_title(title).map_err(comp_err)?;
            let hdr = col.get_button();
            hdr.widget().set_name(Some("fileColumn"))?;
            if let Some(c) = hdr.get_child() { c.widget_state().set_margin_start(10); c.widget_state().set_margin_end(8); }
            col.set_min_width(min_w).map_err(comp_err)?; col.set_clickable(true); col.set_resizable(true);
            if kind == FileChooserSortColumn::Name {
                let ic = icons.renderer();
                ic.set_padding(8, 4).map_err(comp_err)?;
                col.pack_start(&ic, false).map_err(comp_err)?;
                col.add_attribute(&ic, "icon-name", 1).map_err(comp_err)?;
                col.add_attribute(&ic, "sensitive", 6).map_err(comp_err)?;
                col.set_expand(true);
            }
            let txt = CellRendererText::new().renderer();
            txt.set_padding(if kind == FileChooserSortColumn::Name { 2 } else { 10 }, 6).map_err(comp_err)?;
            if matches!(kind, FileChooserSortColumn::Name | FileChooserSortColumn::Location) {
                txt.set_property("ellipsize", CellValue::I32(3)).map_err(comp_err)?;
            }
            if kind == FileChooserSortColumn::Size { txt.set_property("xalign", CellValue::F32(1.0)).map_err(comp_err)?; }
            col.pack_start(&txt, kind == FileChooserSortColumn::Name).map_err(comp_err)?;
            col.add_attribute(&txt, "text", col_i).map_err(comp_err)?;
            col.add_attribute(&txt, "sensitive", 6).map_err(comp_err)?;
            tree.append_column(&col).map_err(comp_err)?;
            columns.push((kind, col));
        }
        tree.set_headers_visible(true).map_err(comp_err)?; tree.set_enable_search(false); tree.widget().set_visible(true)?;
        let scrolled = ScrolledWindow::new().map_err(comp_err)?;
        scrolled.set_min_content_width(360); scrolled.set_min_content_height(220);
        scrolled.set_child(Some(OwnedWidget::new(tree.clone()))).map_err(comp_err)?;
        let placeholder = Label::new("No Results Found\nTry a different search");
        placeholder.widget().set_no_show_all(true)?;
        Ok(Self { scrolled, tree, columns, icons, placeholder, rows: RefCell::new(Vec::new()), syncing: Cell::new(false) })
    }
}

struct FileContextMenu {
    popover: Popover, open: Button, create: Button, refresh: Button, visit: Button, copy: Button,
    bookmark: Button, rename: Button, delete: Button, hidden: CheckButton, size: CheckButton,
    time: CheckButton, folders_first: CheckButton, rename_popover: Popover, rename_entry: Entry,
    rename_button: Button, rename_error: Label, syncing: Cell<bool>, targets: RefCell<Vec<FileChooserFile>>,
}
fn picker_toggle(text: &str) -> Result<CheckButton, ToolkitError> {
    let c = CheckButton::new(text); c.widget().set_name(Some("fileToggle"))?; c.button().set_xalign(0.0); Ok(c)
}
impl FileContextMenu {
    fn new(rel: &WidgetState) -> Result<Self, ToolkitError> {
        let body = WidgetBox::new(BoxOrientation::Vertical, 0);
        body.widget().set_margins(WidgetMargins { left: 6, right: 6, top: 6, bottom: 6 });
        let mk_btn = |t: &str| -> Result<Button, ToolkitError> {
            let b = Button::new(t); b.widget().set_name(Some("fileMenuItem"))?; b.set_xalign(0.0); Ok(b)
        };
        let (open, create, refresh, visit, copy, bookmark, rename, delete) = (
            mk_btn("Open")?, mk_btn("New Folder…")?, mk_btn("Refresh")?, mk_btn("Open Containing Folder")?,
            mk_btn("Copy Location")?, mk_btn("Add to Bookmarks")?, mk_btn("Rename…")?, mk_btn("Delete…")?,
        );
        let (hidden, size, time, folders_first) = (
            picker_toggle("Show Hidden Files and Folders")?, picker_toggle("Show Size Column")?,
            picker_toggle("Show Time")?, picker_toggle("Sort Folders before Files")?,
        );
        let div = Separator::new(BoxOrientation::Horizontal); div.widget().set_name(Some("fileRule"))?;
        pack_visible(&body, &[
            (OwnedWidget::new(open.clone()), false), (OwnedWidget::new(visit.clone()), false),
            (OwnedWidget::new(copy.clone()), false), (OwnedWidget::new(bookmark.clone()), false),
            (OwnedWidget::new(rename.clone()), false), (OwnedWidget::new(delete.clone()), false),
            (OwnedWidget::new(create.clone()), false), (OwnedWidget::new(refresh.clone()), false),
            (OwnedWidget::new(div), false), (OwnedWidget::new(hidden.clone()), false),
            (OwnedWidget::new(size.clone()), false), (OwnedWidget::new(time.clone()), false),
            (OwnedWidget::new(folders_first.clone()), false),
        ])?;
        body.widget().set_visible(true)?;
        let popover = Popover::new(Some(rel)).map_err(comp_err)?;
        popover.set_transitions_enabled(false).map_err(comp_err)?;
        popover.set_child(Some(&OwnedWidget::new(body))).map_err(comp_err)?;
        let (ed, row) = (WidgetBox::new(BoxOrientation::Vertical, 6), WidgetBox::new(BoxOrientation::Horizontal, 6));
        let (rename_entry, rename_button, rename_error) = (Entry::new("")?, Button::new("Rename"), Label::new(""));
        pack_visible(&row, &[(OwnedWidget::new(rename_entry.clone()), true), (OwnedWidget::new(rename_button.clone()), false)])?;
        pack_visible(&ed, &[(OwnedWidget::new(Label::new("File Name")), false), (OwnedWidget::new(row), false), (OwnedWidget::new(rename_error.clone()), false)])?;
        ed.widget().set_visible(true)?;
        let rename_popover = Popover::new(Some(rel)).map_err(comp_err)?;
        rename_popover.set_transitions_enabled(false).map_err(comp_err)?;
        rename_popover.set_child(Some(&OwnedWidget::new(ed))).map_err(comp_err)?;
        Ok(Self {
            popover, open, create, refresh, visit, copy, bookmark, rename, delete, hidden, size, time,
            folders_first, rename_popover, rename_entry, rename_button, rename_error,
            syncing: Cell::new(false), targets: RefCell::new(Vec::new()),
        })
    }
}

#[doc(hidden)]
pub struct ChooserInner {
    id: OwnerId, state: RefCell<ChooserState>, root: WidgetBox, paned: Paned, sidebar: PlacesSidebar,
    image_preview: FilePreview, preview_task: Cell<Option<TaskId>>,
    view: FileListView, menu: FileContextMenu, back: Button, forward: Button, up: Button, path: Button,
    cancel_location: Button, search: Button, show_hidden: CheckButton, filter_box: WidgetBox,
    filter_combo: ComboBoxText, syncing_filter: Cell<bool>, location_entry: Entry, name_entry: Entry,
    save_box: WidgetBox, syncing_name: Cell<bool>, new_folder: FolderControls, search_entry: Entry,
    subtitle_label: Label, context: MainContext, mime: RefCell<FilterMimeDatabase>,
    provider: Option<Arc<dyn FileChooserMetadataProvider>>,
    folder_creation: RefCell<Option<(Arc<AtomicBool>, TaskId)>>,
    search_task: RefCell<Option<(Arc<AtomicBool>, TaskId)>>,
    error_dialog: RefCell<Option<MessageDialog>>, refreshing: Cell<bool>,
    filter_handler: Cell<Option<HandlerId>>, changed: Signal<FileChooserNotification>,
    selection: Signal<FileChooserSelection>, folder: Signal<FileLocation>,
    preview: Signal<Option<FileLocation>>, activated: Signal<FileLocation>,
    folder_created: Signal<FileLocation>, widget_notifications: Signal<FileChooserWidgetNotification>,
    name_handler: Cell<Option<HandlerId>>, location_handler: Cell<Option<HandlerId>>,
    search_handler: Cell<Option<HandlerId>>, destroy_handler: Cell<Option<HandlerId>>,
    sidebar_handler: Cell<Option<HandlerId>>, input: RefCell<Option<EventController>>,
    paste_task: Cell<Option<TaskId>>, places_task: Cell<Option<TaskId>>, places_changed: Signal<()>,
}
impl Drop for ChooserInner {
    fn drop(&mut self) {
        for t in [self.preview_task.take(), self.places_task.take(), self.new_folder.check_task.take(), self.paste_task.take()].into_iter().flatten() {
            self.context.cancel(t);
        }
        for slot in [self.folder_creation.get_mut().take(), self.search_task.get_mut().take()].into_iter().flatten() {
            slot.0.store(true, Ordering::Release); self.context.cancel(slot.1);
        }
        if let Some(id) = self.destroy_handler.take() { self.root.widget().disconnect_changed(id); }
        if let Some(id) = self.name_handler.take() { self.name_entry.editable().disconnect_change(id); }
        if let Some(id) = self.location_handler.take() { self.location_entry.disconnect_activate(id); }
        if let Some(id) = self.search_handler.take() { self.search_entry.editable().disconnect_change(id); }
        if let Some(id) = self.sidebar_handler.take() { self.sidebar.disconnect(id); }
        if let Some(id) = self.filter_handler.take() { self.filter_combo.disconnect_changed(id); }
        if let Some(c) = self.input.get_mut().take() { let _ = c.detach(); }
    }
}

#[derive(Clone)]
pub struct FileChooser(Rc<ChooserInner>);
crate::impl_rc_handle!(FileChooser => ChooserInner);
pub type WeakFileChooser = crate::handle::WeakHandle<FileChooser>;

#[derive(Clone)]
pub struct FileChooserWidget(FileChooser);
impl std::ops::Deref for FileChooserWidget { type Target = FileChooser; fn deref(&self) -> &FileChooser { &self.0 } }
impl WidgetObject for FileChooserWidget {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.0.root.show_all_children() }
}
impl FileChooserWidget {
    pub fn new(action: FileChooserAction, ctx: MainContext, mime: FilterMimeDatabase) -> Result<Self, ToolkitError> {
        FileChooser::new(action, ctx, mime, None).map(Self)
    }
    pub fn with_desktop(action: FileChooserAction, ctx: MainContext, mime: FilterMimeDatabase, desktop: FileChooserDesktopSettings) -> Result<Self, ToolkitError> {
        FileChooser::with_desktop(action, ctx, mime, None, desktop).map(Self)
    }
    pub fn chooser(&self) -> FileChooser { self.0.clone() }
}

fn pack_visible(c: &WidgetBox, kids: &[(OwnedWidget, bool)]) -> Result<(), ToolkitError> {
    for (k, exp) in kids { c.pack_start(k.clone(), *exp, true, 0)?; k.widget_state().set_visible(true)?; }
    Ok(())
}
fn selection_mode(m: bool) -> ListSelectionMode { if m { ListSelectionMode::Multiple } else { ListSelectionMode::Single } }

impl FileChooser {
    pub fn new(action: FileChooserAction, ctx: MainContext, mime: FilterMimeDatabase, provider: Option<Arc<dyn FileChooserMetadataProvider>>) -> Result<Self, ToolkitError> {
        Self::with_desktop(action, ctx, mime, provider, FileChooserDesktopSettings::default())
    }

    pub fn with_desktop(
        action: FileChooserAction, context: MainContext, mime: FilterMimeDatabase,
        provider: Option<Arc<dyn FileChooserMetadataProvider>>, desktop: FileChooserDesktopSettings,
    ) -> Result<Self, ToolkitError> {
        if desktop.folder_display_name.as_ref().is_some_and(|m| !m.directory) {
            return Err(err_m(ErrorKind::InvalidArgument, "file chooser: invalid value"));
        }
        let root = WidgetBox::new(BoxOrientation::Vertical, 6);
        root.widget().set_constructed_type("GtkFileChooserWidget", "filechooser");
        let (rows, browse, places) = (WidgetBox::new(BoxOrientation::Vertical, 6), WidgetBox::new(BoxOrientation::Vertical, 6), WidgetBox::new(BoxOrientation::Vertical, 6));
        let (filter_box, header, save_box) = (WidgetBox::new(BoxOrientation::Horizontal, 6), WidgetBox::new(BoxOrientation::Horizontal, 6), WidgetBox::new(BoxOrientation::Horizontal, 6));
        let (location_entry, name_entry, search_entry) = (Entry::new("")?, Entry::new("")?, Entry::new("")?);
        name_entry.set_activates_default(true);
        search_entry.widget().set_name(Some("fileSearch"))?;
        if let Some(ml) = context.default_main_loop() { search_entry.set_cursor_blink_main_loop(Some(ml))?; }
        let new_folder = FolderControls::new()?;
        let subtitle_label = Label::new("");
        let view = FileListView::new()?;
        let menu = FileContextMenu::new(&view.tree.widget())?;
        let filter_combo = ComboBoxText::new().map_err(comp_err)?;
        filter_box.widget().set_expand(WidgetLayoutAxis::Horizontal, false).map_err(comp_err)?;
        filter_combo.widget().set_size_request(190, -1);
        filter_combo.combo_box().button().widget().set_name(Some("fileFilter"))?;
        let sidebar = PlacesSidebar::new(Default::default()).map_err(comp_err)?;
        view.icons.set_icon_provider(Some(sidebar.icons()));
        let nav = |lbl: &str, tip: &str| -> Result<Button, ToolkitError> {
            let b = Button::new(lbl); b.widget().set_name(Some("fileNavigation"))?;
            b.widget().set_tooltip_text(Some(tip))?; b.set_focus_on_click(false)?; Ok(b)
        };
        let (back, forward, up, path, cancel_location, search) = (
            nav("‹", "Back (Alt+Left)")?, nav("›", "Forward (Alt+Right)")?, nav("↑", "Parent folder (Alt+Up)")?,
            nav("/", "Edit or copy location (Ctrl+L)")?, nav("×", "Cancel editing (Esc)")?, nav("Search", "Search (Ctrl+F)")?,
        );
        path.widget().set_name(Some("fileLocation"))?; path.set_alignment(0.0, 0.5);
        search.widget().set_name(Some("fileSearch"))?; location_entry.widget().set_name(Some("fileLocation"))?;
        for (btn, name) in [(&back, "go-previous-symbolic"), (&forward, "go-next-symbolic"), (&up, "go-up-symbolic"), (&search, "system-search-symbolic")] {
            if sidebar.icons().has_icon(name) {
                let img = Image::new_from_icon_name(Some(name), IconSize::MENU, sidebar.icons()).map_err(comp_err)?;
                btn.set_label_option(None)?; btn.set_image(Some(&img))?; btn.set_always_show_image(true)?;
            }
        }
        pack_visible(&header, &[
            (OwnedWidget::new(back.clone()), false), (OwnedWidget::new(forward.clone()), false),
            (OwnedWidget::new(up.clone()), false), (OwnedWidget::new(path.clone()), true),
            (OwnedWidget::new(location_entry.clone()), true), (OwnedWidget::new(cancel_location.clone()), false),
            (OwnedWidget::new(search_entry.clone()), true), (OwnedWidget::new(search.clone()), false),
            (OwnedWidget::new(new_folder.body.clone()), false),
        ])?;
        pack_visible(&save_box, &[(OwnedWidget::new(Label::new("Name:")), false), (OwnedWidget::new(name_entry.clone()), true)])?;
        pack_visible(&rows, &[(OwnedWidget::new(view.scrolled.clone()), true), (OwnedWidget::new(view.placeholder.clone()), false)])?;
        pack_visible(&filter_box, &[(OwnedWidget::new(filter_combo.clone()), false)])?;
        let image_preview = FilePreview::new()?;
        image_preview.widget().set_no_show_all(true)?;
        rows.widget().show()?;
        let split = image_preview.split(&view.tree, OwnedWidget::new(rows), 390)?;
        pack_visible(&browse, &[(OwnedWidget::new(subtitle_label.clone()), false), (OwnedWidget::new(split), true), (OwnedWidget::new(filter_box.clone()), false)])?;
        let show_hidden = picker_toggle("Show hidden")?;
        show_hidden.widget().set_tooltip_text(Some("Show hidden files and folders (Ctrl+H)"))?;
        let footer_rule = Separator::new(BoxOrientation::Horizontal); footer_rule.widget().set_name(Some("fileRule"))?;
        pack_visible(&places, &[(OwnedWidget::new(sidebar.clone()), true), (OwnedWidget::new(footer_rule), false), (OwnedWidget::new(show_hidden.clone()), false)])?;
        places.widget().show()?; places.widget().set_margin_right(8);
        let paned = Paned::new(WidgetLayoutAxis::Horizontal);
        paned.add_first(OwnedWidget::new(places)).map_err(comp_err)?;
        browse.widget().set_visible(true)?;
        paned.add_second(OwnedWidget::new(browse)).map_err(comp_err)?;
        paned.widget().set_name(Some("filePanes"))?; paned.set_position(190);
        let divider = Separator::new(BoxOrientation::Horizontal); divider.widget().set_name(Some("fileRule"))?;
        pack_visible(&root, &[(OwnedWidget::new(save_box.clone()), false), (OwnedWidget::new(header), false), (OwnedWidget::new(divider), false), (OwnedWidget::new(paned.clone()), true)])?;
        new_folder.body.widget().set_visible(false)?; filter_box.widget().set_no_show_all(true)?; filter_box.widget().set_visible(false)?;
        // Parent show_all must respect the active chooser mode and the preview layout.
        for control in [save_box.widget().clone(), search_entry.widget().clone(), subtitle_label.widget().clone(),
            location_entry.widget().clone(), cancel_location.widget().clone(), path.widget().clone(), back.widget().clone(),
            forward.widget().clone(), up.widget().clone(), view.scrolled.widget().clone()] {
            control.set_no_show_all(true)?;
        }
        save_box.widget().set_visible(is_saving(action))?; search_entry.widget().set_visible(false)?;
        subtitle_label.widget().set_visible(false)?; location_entry.widget().set_visible(false)?;
        let chooser = Self(Rc::new(ChooserInner {
            id: OwnerId::new(),
            state: RefCell::new(ChooserState {
                history: FolderHistory::default(), next_request: 0, pending: None, pending_select: None,
                folder: None, files: Vec::new(), selection: Vec::new(), cursor: None, action,
                multiple: false, hidden: false, local_only: true, create_folders: true,
                filters: Vec::new(), filter: None, operation_mode: OpMode::Browse, search_return: OpMode::Browse,
                location_visible: false, path_tip: None, desktop, view: FileChooserViewSettings::default(),
                search_results: Vec::new(), search_running: false,
            }),
            root, paned, sidebar, image_preview, preview_task: Cell::new(None), view, menu, back, forward, up, path, cancel_location, search,
            show_hidden, filter_box, filter_combo, syncing_filter: Cell::new(false), location_entry,
            name_entry, save_box, syncing_name: Cell::new(false), new_folder, search_entry, subtitle_label,
            context, mime: RefCell::new(mime), provider, folder_creation: RefCell::new(None),
            search_task: RefCell::new(None), error_dialog: RefCell::new(None), refreshing: Cell::new(false),
            filter_handler: Cell::new(None), changed: Signal::new(), selection: Signal::new(),
            folder: Signal::new(), preview: Signal::new(), activated: Signal::new(),
            folder_created: Signal::new(), widget_notifications: Signal::new(),
            name_handler: Cell::new(None), location_handler: Cell::new(None), search_handler: Cell::new(None),
            destroy_handler: Cell::new(None), sidebar_handler: Cell::new(None), input: RefCell::new(None),
            paste_task: Cell::new(None), places_task: Cell::new(None), places_changed: Signal::new(),
        }));
        chooser.wire_all()?;
        chooser.rebuild_sidebar()?;
        chooser.refresh_rows()?;
        Ok(chooser)
    }

    fn wire_all(&self) -> Result<(), ToolkitError> {
        let w = self.downgrade();
        self.0.destroy_handler.set(Some(self.widget().connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(ch)) = (c, w.upgrade()) {
                if let Some(t) = ch.0.preview_task.take() { ch.0.context.cancel(t); }
                if let Some(t) = ch.0.paste_task.take() { ch.0.context.cancel(t); }
                if let Some((f, _)) = ch.0.folder_creation.borrow().as_ref() { f.store(true, Ordering::Release); }
                ch.cancel_search();
                ch.0.changed.disconnect_all(); ch.0.selection.disconnect_all(); ch.0.folder.disconnect_all();
                ch.0.preview.disconnect_all(); ch.0.activated.disconnect_all(); ch.0.folder_created.disconnect_all();
                ch.0.widget_notifications.disconnect_all(); ch.0.places_changed.disconnect_all();
            }
        })?));
        self.sync_entry_clipboards()?;
        // Folder controls
        for (btn, act) in [(&self.0.new_folder.open, Self::show_folder_creator as fn(&Self) -> Result<(), ToolkitError>), (&self.0.new_folder.create, Self::create_entered_folder)] {
            let w = self.downgrade();
            self.0.new_folder.handlers.borrow_mut().push((btn.clone(), btn.connect_clicked(move |_| { if let Some(c) = w.upgrade() { let _ = act(&c); } })?));
        }
        let (w1, w2) = (self.downgrade(), self.downgrade());
        self.0.new_folder.name_handler.set(Some(self.0.new_folder.name.connect_activate(move |_| { if let Some(c) = w1.upgrade() { let _ = c.create_entered_folder(); } })));
        self.0.new_folder.change_handler.set(Some(self.0.new_folder.name.editable().connect_change(move |ev| {
            if ev.before.text != ev.after.text { if let Some(c) = w2.upgrade() { let _ = c.check_folder_name(); } }
        })));
        // View
        let (w3, w4) = (self.downgrade(), self.downgrade());
        self.0.view.tree.connect_row_activated(move |ev| {
            if let Some(c) = w3.upgrade() { if let Some(loc) = c.row_location(&ev.path) { let _ = c.activate_file(&loc); } }
        });
        self.0.view.tree.get_selection().connect_changed(move |ev| {
            if let Some(c) = w4.upgrade().filter(|c| !c.0.view.syncing.get()) { let _ = c.view_selection_changed(&ev.selected); }
        });
        for &(kind, ref col) in &self.0.view.columns {
            let w = self.downgrade();
            col.connect_clicked(move |_| { if let Some(c) = w.upgrade() { let _ = c.sort_by(kind); } });
        }
        self.0.view.tree.get_selection().set_mode(selection_mode(false)).map_err(comp_err)?;
        // Context menu & toggles
        let tree = self.0.view.tree.widget();
        let (w5, w6) = (self.downgrade(), self.downgrade());
        tree.connect_specific_event(WidgetEventKind::ButtonPress, move |ev| {
            w5.upgrade().is_some_and(|c| ev.event.triggers_context_menu() && c.context_press(&ev.event).is_ok())
        })?;
        tree.connect_popup_menu(move |_| { if let Some(c) = w6.upgrade() { let _ = c.popup_file_context_at(None); } true })?;
        let menu = &self.0.menu;
        let acts: [(&Button, fn(&Self) -> Result<(), ToolkitError>); 9] = [
            (&menu.open, |c| c.activate_file(&c.single_target()?.location).map(drop)),
            (&menu.create, Self::show_folder_creator), (&menu.refresh, |c| c.reload_browse_folder().map(drop)),
            (&menu.visit, Self::visit_context_file), (&menu.copy, Self::copy_context_location),
            (&menu.bookmark, Self::bookmark_context_folders), (&menu.rename, Self::show_rename),
            (&menu.delete, Self::confirm_delete), (&menu.rename_button, Self::rename_context_file),
        ];
        for (btn, act) in acts {
            let w = self.downgrade();
            btn.connect_clicked(move |_| { if let Some(c) = w.upgrade() { let _ = c.0.menu.popover.popdown().map_err(comp_err).and_then(|()| act(&c)); } })?;
        }
        let toggles: [(&CheckButton, fn(&Self, bool) -> Result<(), ToolkitError>); 5] = [
            (&self.0.show_hidden, Self::set_show_hidden), (&menu.hidden, Self::set_show_hidden),
            (&menu.size, |c, v| { let mut vs = c.0.state.borrow().view; vs.show_size_column = v; c.set_view_settings(vs) }),
            (&menu.time, |c, v| { let mut vs = c.0.state.borrow().view; vs.date_with_time = v; c.set_view_settings(vs) }),
            (&menu.folders_first, |c, v| { let mut vs = c.0.state.borrow().view; vs.sort_directories_first = v; c.set_view_settings(vs) }),
        ];
        for (chk, t) in toggles {
            let w = self.downgrade();
            chk.connect_toggled(move |ch| { if let Some(c) = w.upgrade().filter(|c| !c.0.menu.syncing.get()) { let _ = t(&c, ch.current); } })?;
        }
        let w7 = self.downgrade();
        menu.rename_entry.editable().connect_change(move |ev| {
            if ev.before.text != ev.after.text { if let Some(c) = w7.upgrade() { let _ = c.check_rename_name(); } }
        });
        // Sidebar & places
        let w8 = self.downgrade();
        self.0.sidebar_handler.set(Some(self.0.sidebar.connect_action(move |act| {
            let Some(c) = w8.upgrade() else { return; };
            let _ = match act {
                PlacesAction::OpenLocation { location, .. } if location.uri() == "recent:///" => c.set_operation_mode(OpMode::Recent),
                PlacesAction::OpenLocation { location, .. } => FileLocation::from_uri(location.uri()).and_then(|f| {
                    if c.op_mode() != OpMode::Browse { c.set_operation_mode(OpMode::Browse)?; }
                    c.set_current_folder_file(&f).map(drop)
                }),
                PlacesAction::ShowOtherLocationsWithFlags(_) => c.set_operation_mode(OpMode::OtherLocations),
                PlacesAction::ShowEnterLocation => c.widget_action(&WidgetAction::LocationPopup(None)).map(drop),
                PlacesAction::ShowErrorMessage { primary, secondary } => c.error_message(primary, secondary),
                PlacesAction::MountVolume { volume, .. } => c.mount_volume(volume.clone(), |c, r| {
                    if c.op_mode() != OpMode::Browse { c.set_operation_mode(OpMode::Browse)?; }
                    c.set_current_folder_file(&r).map(drop)
                }),
                _ => Ok(()),
            };
        })));
        self.watch_places()?;
        // Navigation style & buttons
        let css = CssProvider::new();
        css.load_from_data(NAVIGATION_STYLE, STYLE_PROVIDER_PRIORITY_APPLICATION).map_err(comp_err)?;
        for w in [
            self.0.back.widget(), self.0.forward.widget(), self.0.up.widget(), self.0.path.widget(),
            self.0.cancel_location.widget(), self.0.search.widget(), &self.0.search_entry.widget(), &self.0.location_entry.widget(),
        ] { w.get_style_context().map_err(comp_err)?.add_css_provider(&css, STYLE_PROVIDER_PRIORITY_APPLICATION); }
        let navs: [(&Button, fn(&Self) -> Result<(), ToolkitError>); 6] = [
            (&self.0.back, |c| c.navigate_history(-1)), (&self.0.forward, |c| c.navigate_history(1)),
            (&self.0.up, |c| c.widget_action(&WidgetAction::UpFolder).map(drop)),
            (&self.0.path, |c| c.location_popup(None).map(drop)),
            (&self.0.cancel_location, Self::cancel_location),
            (&self.0.search, |c| c.set_search_mode(!c.get_search_mode())),
        ];
        for (btn, act) in navs {
            let w = self.downgrade();
            btn.connect_clicked(move |_| { if let Some(c) = w.upgrade() { let _ = act(&c); } })?;
        }
        self.refresh_widget_chrome()?;
        // Filter combo, name/location/search entries, keyboard input
        let (wf, wn, wl, ws) = (self.downgrade(), self.downgrade(), self.downgrade(), self.downgrade());
        self.0.filter_handler.set(Some(self.0.filter_combo.connect_changed(move |_| {
            if let Some(c) = wf.upgrade().filter(|c| !c.0.syncing_filter.get()) {
                let f = c.0.filter_combo.active().and_then(|i| c.list_filters().get(i).cloned());
                let _ = c.set_filter(f.as_ref());
            }
        })));
        self.0.name_handler.set(Some(self.0.name_entry.editable().connect_change(move |ev| {
            if ev.before.text != ev.after.text {
                if let Some(c) = wn.upgrade().filter(|c| !c.0.syncing_name.get()) {
                    { let mut st = c.0.state.borrow_mut(); st.selection.clear(); st.cursor = None; }
                    let _ = c.publish_selection();
                }
            }
        })));
        self.0.location_handler.set(Some(self.0.location_entry.connect_activate(move |_| {
            if let Some(c) = wl.upgrade() {
                let _ = c.0.location_entry.get_text().map_err(ToolkitError::from)
                    .and_then(|v| c.resolve_location_text(&v))
                    .and_then(|l| c.launch_listing(l, None, c.get_action() == FileChooserAction::Open).map(drop));
            }
        })));
        self.0.search_handler.set(Some(self.0.search_entry.editable().connect_change(move |ev| {
            if ev.before.text != ev.after.text {
                if let Some(c) = ws.upgrade() { if c.get_search_mode() { let _ = c.start_search().and_then(|()| c.refresh_rows()); } }
            }
        })));
        let ctrl = EventController::with_class(&self.widget(), Rc::new(ChooserInput(self.downgrade()))).map_err(|e| win_err(e.to_string()))?;
        ctrl.run_as_class_handler(ClassHandlerSlot::KeysAfterChainUp);
        *self.0.input.borrow_mut() = Some(ctrl);
        Ok(())
    }

    pub fn widget(&self) -> WidgetState { self.0.root.widget() }
    pub fn body(&self) -> WidgetBox { self.0.root.clone() }
    pub fn downgrade(&self) -> WeakFileChooser { crate::handle::RcHandle::downgrade(self) }
    pub fn places_sidebar(&self) -> PlacesSidebar { self.0.sidebar.clone() }
    pub fn paned(&self) -> Paned { self.0.paned.clone() }
    pub fn tree_view(&self) -> TreeView { self.0.view.tree.clone() }
    pub fn filter_combo(&self) -> ComboBoxText { self.0.filter_combo.clone() }
    pub fn search_entry(&self) -> Entry { self.0.search_entry.clone() }
    pub fn error_dialog(&self) -> Option<MessageDialog> { self.0.error_dialog.borrow().clone() }
    pub fn set_icon_provider(&self, p: Option<Rc<dyn ImageIconProvider>>) { self.0.view.icons.set_icon_provider(p); }
    fn live(&self) -> Result<(), ToolkitError> { self.widget().ensure_live()?; Ok(()) }
    fn notify(&self, property: FileChooserProperty) { self.0.changed.emit(&FileChooserNotification { property }); }
    fn op_mode(&self) -> OpMode { self.0.state.borrow().operation_mode }
    fn get_search_mode(&self) -> bool { self.op_mode() == OpMode::Search }

    pub fn get_action(&self) -> FileChooserAction { self.0.state.borrow().action }
    pub fn get_select_multiple(&self) -> bool { self.0.state.borrow().multiple }
    pub fn get_local_only(&self) -> bool { self.0.state.borrow().local_only }
    pub fn get_filter(&self) -> Option<FileFilter> { self.0.state.borrow().filter.clone() }
    pub fn list_filters(&self) -> Vec<FileFilter> { self.0.state.borrow().filters.clone() }
    fn get_current_folder_file(&self) -> Option<FileLocation> {
        let st = self.0.state.borrow();
        if st.operation_mode == OpMode::Recent { None } else { st.folder.clone() }
    }
    pub fn get_current_folder(&self) -> Option<PathBuf> { self.get_current_folder_file().map(|f| f.path) }
    fn get_files(&self) -> Result<Vec<FileLocation>, ToolkitError> {
        let (act, sel, fld) = { let s = self.0.state.borrow(); (s.action, s.selection.clone(), s.folder.clone()) };
        if !sel.is_empty() { return Ok(sel); }
        if is_saving(act) {
            let name = self.0.name_entry.get_text()?;
            if !name.is_empty() {
                if !matches!(Path::new(&name).components().next_back(), Some(Component::Normal(_))) {
                    return Err(err_m(ErrorKind::Io, "file chooser: relative path"));
                }
                return Ok(match fld { Some(f) => vec![FileLocation::from_path(&f.path.join(name))?], None => Vec::new() });
            }
        }
        if act == FileChooserAction::SelectFolder { return Ok(fld.into_iter().collect()); }
        Ok(sel)
    }
    pub fn get_file(&self) -> Result<Option<FileLocation>, ToolkitError> { Ok(self.get_files()?.into_iter().next()) }
    pub fn get_filename(&self) -> Result<Option<PathBuf>, ToolkitError> { Ok(self.get_file()?.map(|f| f.path)) }
    pub fn get_filenames(&self) -> Result<Vec<PathBuf>, ToolkitError> { Ok(self.get_files()?.into_iter().map(|f| f.path).collect()) }
    pub fn get_uri(&self) -> Result<Option<String>, ToolkitError> { Ok(self.get_file()?.map(|f| f.uri)) }
    pub fn get_uris(&self) -> Result<Vec<String>, ToolkitError> { Ok(self.get_files()?.into_iter().map(|f| f.uri).collect()) }

    pub fn add_pattern_filter(&self, name: &str, patterns: &str) -> Result<FileFilter, ToolkitError> {
        let mut globs = patterns.split(';').map(str::trim).filter(|p| !p.is_empty()).peekable();
        if name.trim().is_empty() || globs.peek().is_none() { return Err(err_m(ErrorKind::InvalidArgument, "file chooser: invalid value")); }
        let f = FileFilter::new(); f.set_name(Some(name));
        for g in globs { f.add_pattern(if g == "*.*" { "*" } else { g }); }
        self.add_filter(&f)?;
        Ok(f)
    }

    pub fn set_action(&self, action: FileChooserAction) -> Result<(), ToolkitError> {
        self.live()?;
        if self.get_action() == action { self.notify(FileChooserProperty::Action); return Ok(()); }
        let mul_changed = {
            let mut st = self.0.state.borrow_mut();
            st.action = action;
            let ch = st.multiple && is_saving(action);
            if ch { st.multiple = false; }
            st.selection.clear(); st.cursor = None; ch
        };
        self.0.save_box.widget().set_visible(is_saving(action))?;
        self.notify(FileChooserProperty::Action);
        if mul_changed {
            self.0.view.tree.get_selection().set_mode(selection_mode(false)).map_err(comp_err)?;
            self.notify(FileChooserProperty::SelectMultiple);
        }
        self.refresh_widget_chrome()?; self.publish_selection()?; self.refresh_rows()
    }

    pub fn set_select_multiple(&self, v: bool) -> Result<(), ToolkitError> {
        self.live()?;
        if v && is_saving(self.get_action()) { return Err(err_m(ErrorKind::Io, "file chooser: wrong action")); }
        if self.get_select_multiple() == v { self.notify(FileChooserProperty::SelectMultiple); return Ok(()); }
        let ch = { let mut st = self.0.state.borrow_mut(); st.multiple = v; let c = !v && st.selection.len() > 1; st.selection.truncate(1); c };
        self.notify(FileChooserProperty::SelectMultiple);
        self.0.view.tree.get_selection().set_mode(selection_mode(v)).map_err(comp_err)?;
        if ch { self.publish_selection()?; }
        Ok(())
    }

    fn set_show_hidden(&self, v: bool) -> Result<(), ToolkitError> {
        self.live()?;
        if self.0.state.borrow().hidden == v { self.notify(FileChooserProperty::ShowHidden); return Ok(()); }
        self.0.state.borrow_mut().hidden = v;
        self.0.show_hidden.synchronize_active(v)?; self.0.menu.hidden.synchronize_active(v)?;
        self.notify(FileChooserProperty::ShowHidden);
        if self.get_search_mode() { self.start_search()?; }
        self.refresh_rows()
    }

    pub fn set_local_only(&self, v: bool) -> Result<(), ToolkitError> {
        self.live()?;
        if self.get_local_only() == v { self.notify(FileChooserProperty::LocalOnly); return Ok(()); }
        self.0.state.borrow_mut().local_only = v;
        self.notify(FileChooserProperty::LocalOnly);
        self.0.sidebar.set_boolean(PlacesBoolean::LocalOnly, v).map_err(comp_err)?;
        self.refresh_widget_chrome()
    }

    pub fn set_create_folders(&self, v: bool) -> Result<(), ToolkitError> {
        self.live()?; self.0.state.borrow_mut().create_folders = v;
        self.refresh_folder_controls()?; self.notify(FileChooserProperty::CreateFolders); Ok(())
    }

    fn folder_controls_allowed(&self) -> bool {
        let st = self.0.state.borrow();
        st.create_folders && st.action != FileChooserAction::Open && st.operation_mode == OpMode::Browse && st.folder.is_some()
    }
    fn refresh_folder_controls(&self) -> Result<(), ToolkitError> {
        let ok = self.folder_controls_allowed();
        self.0.new_folder.body.widget().set_visible(ok && is_saving(self.get_action()))?;
        if !ok { self.0.new_folder.popover.popdown().map_err(comp_err)?; }
        Ok(())
    }
    fn show_folder_creator(&self) -> Result<(), ToolkitError> {
        self.live()?;
        if !self.folder_controls_allowed() { return Err(err_m(ErrorKind::Io, "file chooser: folder creation disabled")); }
        let anchor = if is_saving(self.get_action()) { self.0.new_folder.open.widget() } else { self.0.path.widget() };
        self.0.new_folder.popover.set_relative_to(Some(anchor)).map_err(comp_err)?;
        self.0.new_folder.name.set_text("")?;
        self.check_folder_name()?;
        self.0.new_folder.popover.popup().map_err(comp_err)?;
        self.0.new_folder.name.widget().grab_focus()?;
        Ok(())
    }
    fn check_folder_name(&self) -> Result<(), ToolkitError> {
        let c = &self.0.new_folder;
        let rev = c.check.get().wrapping_add(1); c.check.set(rev);
        if let Some(t) = c.check_task.take() { self.0.context.cancel(t); }
        c.create.widget().set_sensitive(false)?;
        let name = c.name.get_text()?;
        let refusal = match name.as_str() {
            "" => Some(""), "." => Some("A folder cannot be called “.”"), ".." => Some("A folder cannot be called “..”"),
            s if s.contains('/') => Some("Folder names cannot contain “/”"), _ => None,
        };
        c.error.set_text(refusal.unwrap_or(""))?;
        let Some(fld) = self.get_current_folder_file().filter(|_| refusal.is_none()) else { return Ok(()); };
        let path = fld.path.join(&name);
        let fut = spawn_worker(move || std::fs::symlink_metadata(&path).map(|m| m.is_dir()))?;
        let w = self.downgrade();
        c.check_task.set(Some(self.0.context.spawn_local(async move {
            let found = fut.await;
            let Some(ch) = w.upgrade() else { return; };
            if ch.0.new_folder.check.get() != rev { return; }
            ch.0.new_folder.check_task.set(None);
            let (msg, sens) = match found {
                Ok(true) => ("A folder with that name already exists".into(), false),
                Ok(false) => ("A file with that name already exists".into(), false),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (String::new(), true),
                Err(e) => (e.to_string(), false),
            };
            let _ = ch.0.new_folder.error.set_text(&msg).and_then(|_| ch.0.new_folder.create.widget().set_sensitive(sens));
        })));
        Ok(())
    }
    fn create_entered_folder(&self) -> Result<(), ToolkitError> {
        if !self.0.new_folder.create.widget().is_sensitive() { return Ok(()); }
        let name = self.0.new_folder.name.get_text()?;
        if self.0.folder_creation.borrow().is_some() { return Err(err_m(ErrorKind::Busy, "file chooser: busy")); }
        self.live()?;
        if !self.0.state.borrow().create_folders { return Err(err_m(ErrorKind::Io, "file chooser: folder creation disabled")); }
        let mut parts = Path::new(&name).components();
        if !matches!(parts.next(), Some(Component::Normal(_))) || parts.next().is_some()
            || name.contains(['\0', std::path::MAIN_SEPARATOR]) || matches!(name.as_str(), "." | "..")
        { return Err(err_m(ErrorKind::InvalidArgument, "file chooser: invalid value")); }
        let parent = self.get_current_folder_file().ok_or_else(|| err_m(ErrorKind::NotFound, "file chooser: unknown file"))?;
        let target = FileLocation::from_path(&parent.path.join(&name))?;
        self.0.new_folder.popover.popdown().map_err(comp_err)?;
        let cancelled = Arc::new(AtomicBool::new(false));
        let (wf, tf, path) = (cancelled.clone(), cancelled.clone(), target.path.clone());
        let fut = spawn_worker(move || {
            if wf.load(Ordering::Acquire) { return Err(err_m(ErrorKind::Unavailable, "file chooser: cancelled")); }
            std::fs::create_dir(&path).map_err(|e| io_err(&path, e))
        })?;
        let w = self.downgrade();
        let task = self.0.context.spawn_local(async move {
            let res = fut.await;
            if let Some(ch) = w.upgrade() {
                ch.0.folder_creation.replace(None);
                if !tf.load(Ordering::Acquire) && ch.0.state.borrow().folder.as_ref() == Some(&parent) {
                    match res {
                        Ok(()) => { let _ = ch.0.new_folder.error.set_text(""); ch.0.folder_created.emit(&target); let _ = ch.launch_listing(target, None, false); }
                        Err(e) => { let _ = ch.error_message("The folder could not be created", &e.to_string()); }
                    }
                }
            }
        });
        self.0.folder_creation.replace(Some((cancelled, task)));
        Ok(())
    }

    pub fn add_filter(&self, f: &FileFilter) -> Result<(), ToolkitError> {
        self.live()?;
        if self.list_filters().iter().any(|x| x.same_filter(f)) { return Err(err_m(ErrorKind::AlreadyAttached, "file chooser: duplicate")); }
        self.0.state.borrow_mut().filters.push(f.clone());
        if self.get_filter().is_none() { self.set_filter(Some(f)) } else { self.rebuild_filter_selector() }
    }
    pub fn remove_filter(&self, f: &FileFilter) -> Result<(), ToolkitError> {
        let i = self.list_filters().iter().position(|x| x.same_filter(f)).ok_or_else(|| err_m(ErrorKind::NotFound, "file chooser: unknown filter"))?;
        self.0.state.borrow_mut().filters.remove(i);
        if self.get_filter().is_some_and(|x| x.same_filter(f)) {
            let next = self.list_filters().into_iter().next();
            self.set_filter(next.as_ref())?;
        }
        self.rebuild_filter_selector()
    }
    pub fn set_filter(&self, f: Option<&FileFilter>) -> Result<(), ToolkitError> {
        self.live()?;
        let same = match (self.get_filter(), f) { (None, None) => true, (Some(a), Some(b)) => a.same_filter(b), _ => false };
        let filters = self.list_filters();
        if same || f.is_some_and(|f| !filters.is_empty() && !filters.iter().any(|x| x.same_filter(f))) {
            self.notify(FileChooserProperty::Filter); return Ok(());
        }
        self.0.state.borrow_mut().filter = f.cloned();
        self.notify(FileChooserProperty::Filter);
        self.rebuild_filter_selector()?; self.refresh_rows()
    }
    fn rebuild_filter_selector(&self) -> Result<(), ToolkitError> {
        let (filters, cur) = (self.list_filters(), self.get_filter());
        self.0.syncing_filter.set(true);
        let res = (|| {
            self.0.filter_combo.remove_all();
            for f in &filters { self.0.filter_combo.append_text(&f.get_name().unwrap_or_default()).map_err(comp_err)?; }
            self.0.filter_combo.set_active(cur.as_ref().and_then(|c| filters.iter().position(|x| x.same_filter(c)))).map_err(comp_err)
        })();
        self.0.syncing_filter.set(false); res?;
        Ok(self.0.filter_box.widget().set_visible(!filters.is_empty())?)
    }

    pub fn visible_files(&self) -> Result<Vec<FileChooserFile>, ToolkitError> {
        self.live()?;
        let (hidden, files, filter, search) = {
            let st = self.0.state.borrow();
            let search = st.operation_mode == OpMode::Search;
            let mut files = match st.operation_mode {
                OpMode::Recent | OpMode::OtherLocations => Vec::new(),
                OpMode::Search if st.search_return == OpMode::OtherLocations => Vec::new(),
                _ => st.files.clone(),
            };
            if search { for f in &st.search_results { if !files.iter().any(|x| x.location == f.location) { files.push(f.clone()); } } }
            (st.hidden, files, st.filter.clone(), search)
        };
        let mime = self.0.mime.borrow().clone();
        let words = if search { search_words(&self.0.search_entry.get_text()?) } else { Vec::new() };
        let folders_only = self.get_action() == FileChooserAction::SelectFolder;
        let mut out = Vec::new();
        for f in files {
            if (folders_only && !f.directory) || (!hidden && f.hidden) || (search && !search_matches(&words, &f.display_name)) { continue; }
            if let (false, Some(flt)) = (f.directory, &filter) {
                let need = flt.get_needed();
                let info = FileFilterInfo {
                    filename: f.location.path.to_str().filter(|_| need.contains(FileFilterFlags::FILENAME)),
                    uri: Some(f.location.uri.as_str()).filter(|_| need.contains(FileFilterFlags::URI)),
                    display_name: Some(&f.display_name),
                    mime_type: f.mime_type.as_deref().filter(|_| need.contains(FileFilterFlags::MIME_TYPE)),
                };
                if !flt.filter(&info, &mime) { continue; }
            }
            out.push(f);
        }
        Ok(out)
    }

    fn selectable(&self, f: &FileChooserFile) -> bool {
        match self.get_action() { FileChooserAction::Open | FileChooserAction::Save => true, _ => f.directory }
    }
    fn select_observed(&self, loc: &FileLocation, exclusive: bool) -> Result<(), ToolkitError> {
        let vis = self.visible_files()?;
        let f = vis.iter().find(|f| f.location == *loc).ok_or_else(|| err_m(ErrorKind::NotFound, "file chooser: unknown file"))?;
        if !self.selectable(f) { return Err(err_m(ErrorKind::Io, "file chooser: wrong action")); }
        {
            let mut st = self.0.state.borrow_mut();
            if exclusive || !st.multiple { st.selection.clear(); }
            if !st.selection.contains(loc) { st.selection.push(loc.clone()); }
            st.cursor = Some(loc.clone());
        }
        self.publish_selection()
    }
    pub fn unselect_uri(&self, uri: &str) -> Result<(), ToolkitError> {
        self.live()?;
        let loc = FileLocation::from_uri(uri)?;
        {
            let mut st = self.0.state.borrow_mut();
            if !st.selection.contains(&loc) { return Ok(()); }
            st.selection.retain(|x| x != &loc);
            if st.cursor.as_ref() == Some(&loc) { st.cursor = st.selection.first().cloned(); }
        }
        self.publish_selection()
    }
    pub fn unselect_all(&self) -> Result<(), ToolkitError> {
        self.live()?;
        { let mut st = self.0.state.borrow_mut(); st.pending_select = None; if st.selection.is_empty() { return Ok(()); } st.selection.clear(); st.cursor = None; }
        self.publish_selection()
    }
    pub fn select_all(&self) -> Result<(), ToolkitError> {
        self.live()?;
        if !self.get_select_multiple() { return Ok(()); }
        let (browse, act) = (self.op_mode() == OpMode::Browse, self.get_action());
        let sel: Vec<_> = self.visible_files()?.iter().filter(|f| match (browse, act) {
            (false, _) => self.selectable(f), (true, FileChooserAction::Open) => !f.directory,
            (true, FileChooserAction::SelectFolder) => f.directory, (true, _) => false,
        }).map(|f| f.location.clone()).collect();
        { let mut st = self.0.state.borrow_mut(); st.cursor = sel.first().cloned(); st.selection = sel; }
        self.publish_selection()
    }
    fn publish_selection(&self) -> Result<(), ToolkitError> { self.sync_view_selection()?; self.emit_selection() }
    fn emit_selection(&self) -> Result<(), ToolkitError> {
        let ev = FileChooserSelection { files: self.get_files()?, preview: self.0.state.borrow().cursor.clone() };
        self.update_image_preview(ev.preview.as_ref().filter(|_| ev.files.len() == 1))?;
        self.0.selection.emit(&ev); self.0.preview.emit(&ev.preview); Ok(())
    }

    /// Decode only local, bounded raster files, off the UI thread. A new selection
    /// invalidates the previous result, including navigation into another folder.
    fn update_image_preview(&self, selected: Option<&FileLocation>) -> Result<(), ToolkitError> {
        if let Some(task) = self.0.preview_task.take() { self.0.context.cancel(task); }
        let preview = &self.0.image_preview;
        if preview.pixels().is_some() { preview.set_pixels(None)?; }
        let Some(file) = selected.filter(|file| self.get_action() == FileChooserAction::Open
            && file.path().extension().and_then(|e| e.to_str()).is_some_and(|ext|
                ["png", "jpg", "jpeg"].iter().any(|e| ext.eq_ignore_ascii_case(e)))) else {
            return self.show_image_preview(false);
        };
        let path = file.path.clone();
        let Ok(worker) = spawn_worker(move || {
            let options = crate::png::PngDecodeOptions {
                max_bytes: 16 * 1024 * 1024, max_decoded_bytes: 64 * 1024 * 1024,
                ..crate::png::PngDecodeOptions::pixbuf()
            };
            let meta = std::fs::symlink_metadata(&path).ok()?;
            if !meta.is_file() || meta.len() > options.max_bytes as u64 { return None; }
            let mut bytes = Vec::new();
            use std::io::Read;
            std::fs::File::open(path).ok()?.take(options.max_bytes as u64 + 1).read_to_end(&mut bytes).ok()?;
            if bytes.len() > options.max_bytes || !(bytes.starts_with(b"\x89PNG\r\n\x1a\n") || crate::jpeg::is_jpeg(&bytes)) { return None; }
            crate::image::decode_image_bytes(&bytes, options).ok().map(|image| image.first_frame())
        }) else { return self.show_image_preview(false); };
        let weak = self.downgrade();
        let expected = file.clone();
        self.0.preview_task.set(Some(self.0.context.spawn_local(async move {
            let pixels = worker.await;
            let Some(chooser) = weak.upgrade() else { return };
            chooser.0.preview_task.set(None);
            if chooser.0.state.borrow().cursor.as_ref() != Some(&expected) || chooser.widget().is_destroyed() { return; }
            let preview = &chooser.0.image_preview;
            let visible = pixels.is_some() && preview.set_pixels(pixels).is_ok();
            let _ = chooser.show_image_preview(visible);
        })));
        Ok(())
    }
    fn activate_file(&self, file: &FileLocation) -> Result<Option<TaskId>, ToolkitError> {
        self.widget().ensure_interactive()?;
        let vis = self.visible_files()?;
        let f = vis.iter().find(|e| e.location == *file).ok_or_else(|| err_m(ErrorKind::NotFound, "file chooser: unknown file"))?;
        if f.directory { return self.set_current_folder_file(file).map(Some); }
        self.select_observed(file, false)?;
        self.0.activated.emit(file);
        Ok(None)
    }

    fn refresh_rows(&self) -> Result<(), ToolkitError> {
        self.live()?;
        if self.0.refreshing.replace(true) { return Err(err_m(ErrorKind::Busy, "file chooser: reentrant refresh")); }
        let res = self.rebuild_rows();
        self.0.refreshing.set(false);
        res?;
        {
            let mut st = self.0.state.borrow_mut();
            if !st.selection.is_empty() {
                let rows = self.0.view.rows.borrow();
                let vis: HashSet<_> = rows.iter().map(|r| &r.path).collect();
                st.selection.retain(|i| vis.contains(&i.path));
                if st.cursor.as_ref().is_some_and(|i| !vis.contains(&i.path)) { st.cursor = st.selection.first().cloned(); }
            }
        }
        self.publish_selection()
    }

    fn launch_listing(&self, folder: FileLocation, target: Option<(FileLocation, bool)>, open_file: bool) -> Result<TaskId, ToolkitError> {
        self.live()?;
        let req = {
            let mut st = self.0.state.borrow_mut();
            st.next_request += 1; st.pending = Some(st.next_request); st.history.requested = None;
            if target.is_some() { st.pending_select = target; }
            st.next_request
        };
        let (owner, prov, mime) = (self.0.id, self.0.provider.clone(), self.0.mime.borrow().clone());
        let fut = spawn_worker(move || read_listing(owner, req, folder, prov.as_deref(), &mime, open_file))?;
        let w = self.downgrade();
        Ok(self.0.context.spawn_local(async move {
            let obs = fut.await;
            if let Some(ch) = w.upgrade() {
                if let Err(e) = obs.and_then(|l| ch.apply_listing(l)) {
                    if e.has_tag("file chooser: io") || e.has_tag("file chooser: wrong action") {
                        let _ = ch.error_message("The folder contents could not be displayed", &e.to_string());
                    }
                }
            }
        }))
    }
    fn set_current_folder_file(&self, f: &FileLocation) -> Result<TaskId, ToolkitError> { self.launch_listing(f.clone(), None, false) }
    pub fn set_current_folder(&self, f: &Path) -> Result<TaskId, ToolkitError> { self.set_current_folder_file(&FileLocation::from_path(f)?) }

    fn select_file(&self, file: &FileLocation) -> Result<Option<TaskId>, ToolkitError> {
        self.live()?;
        let Some(fld) = file.path.parent() else { return self.set_current_folder_file(file).map(Some); };
        let loaded = {
            let st = self.0.state.borrow();
            st.operation_mode == OpMode::Browse && st.pending.is_none() && st.folder.as_ref().is_some_and(|c| c.path == fld)
        };
        if loaded {
            if !self.0.state.borrow().files.iter().any(|e| e.location == *file) {
                return Err(err_m(ErrorKind::NotFound, "file chooser: unknown file"));
            }
            self.show_and_select(file, false)?;
            return Ok(None);
        }
        Ok(Some(self.launch_listing(FileLocation::from_path(fld)?, Some((file.clone(), false)), false)?))
    }

    fn show_and_select(&self, loc: &FileLocation, exclusive: bool) -> Result<(), ToolkitError> {
        let Some(f) = self.0.state.borrow().files.iter().find(|f| f.location == *loc).cloned() else { return Ok(()); };
        if f.hidden && !self.0.state.borrow().hidden { self.set_show_hidden(true)?; }
        if !self.visible_files()?.iter().any(|x| x.location == *loc) && self.get_filter().is_some() { self.set_filter(None)?; }
        if !self.visible_files()?.iter().any(|x| x.location == *loc) || !self.selectable(&f) { return Ok(()); }
        self.select_observed(loc, exclusive)?;
        if is_saving(self.get_action()) && !f.directory {
            self.0.syncing_name.set(true);
            let r = self.0.name_entry.set_text(&f.display_name);
            self.0.syncing_name.set(false);
            r?;
        }
        Ok(())
    }

    pub fn select_uri(&self, uri: &str) -> Result<Option<TaskId>, ToolkitError> { self.select_file(&FileLocation::from_uri(uri)?) }
    pub fn set_filename(&self, p: &Path) -> Result<Option<TaskId>, ToolkitError> { self.unselect_all()?; self.select_file(&FileLocation::from_path(p)?) }
    pub fn set_uri(&self, u: &str) -> Result<Option<TaskId>, ToolkitError> { self.unselect_all()?; self.select_file(&FileLocation::from_uri(u)?) }

    fn apply_listing(&self, l: DirListing) -> Result<(), ToolkitError> {
        self.live()?;
        if l.owner != self.0.id || self.0.state.borrow().pending != Some(l.request) { return Err(err_m(ErrorKind::Stale, "file chooser: stale")); }
        let (old_mode, editing) = (self.op_mode(), self.0.location_entry.widget().has_focus());
        {
            let mut st = self.0.state.borrow_mut();
            st.pending = None;
            if !st.path_tip.as_ref().is_some_and(|t| t.path.starts_with(&l.folder.path)) { st.path_tip = Some(l.folder.clone()); }
            st.operation_mode = OpMode::Browse; st.history.visit(&l.folder);
            st.folder = Some(l.folder.clone()); st.files = l.files;
            st.selection.clear(); st.cursor = None; st.location_visible = false;
        }
        let text = l.folder.path.to_str().unwrap_or(&l.folder.uri);
        self.0.path.set_label(text)?;
        if let Some(lbl) = self.0.path.caption_label() { lbl.set_ellipsize(TextEllipsizeMode::Start)?; }
        self.0.location_entry.set_text(text)?;
        self.cancel_search(); self.refresh_widget_chrome()?; self.sync_sidebar_location()?;
        if old_mode == OpMode::Search { self.notify_widget_prop(FileChooserWidgetProperty::SearchMode); }
        self.0.folder.emit(&l.folder);
        self.refresh_rows()?;
        if editing { self.0.view.tree.widget().grab_focus()?; }
        let pend = self.0.state.borrow_mut().pending_select.take();
        if let Some((t, ex)) = pend { self.show_and_select(&t, ex)?; }
        if let Some(f) = l.activate { self.show_and_select(&f, true)?; return self.activate_file(&f).map(drop); }
        if let Some(m) = l.missing { self.show_and_select(&m, false)?; }
        Ok(())
    }

    pub fn subtitle(&self) -> Option<String> {
        let st = self.0.state.borrow();
        match st.operation_mode {
            OpMode::Search => {
                let title = st.desktop.location_title.clone()
                    .or_else(|| st.desktop.folder_display_name.as_ref().filter(|m| st.folder.as_ref() == Some(&m.location)).map(|m| m.display_name.clone()))
                    .or_else(|| st.folder.as_ref().map(file_label));
                Some(title.map_or_else(|| "Searching".into(), |t| format!("Searching in {t}")))
            }
            OpMode::Browse if st.location_visible => Some(if st.local_only { "Enter location" } else { "Enter location or URL" }.into()),
            _ => None,
        }
    }

    fn sync_entry_clipboards(&self) -> Result<(), ToolkitError> {
        let svcs = self.0.state.borrow().desktop.clipboard.clone().map(|clipboard| EntryClipboardServices { clipboard, context: self.0.context.clone() });
        for e in [&self.0.location_entry, &self.0.name_entry, &self.0.search_entry, &self.0.new_folder.name, &self.0.menu.rename_entry] {
            e.set_clipboard_services(svcs.clone())?;
        }
        Ok(())
    }
    fn watch_places(&self) -> Result<(), ToolkitError> {
        if let Some(t) = self.0.places_task.take() { self.0.context.cancel(t); }
        let places = self.0.state.borrow().desktop.places.clone();
        if !places.discovered { return Ok(()); }
        let mon = DesktopPlacesMonitor::new(&places).map_err(|e| ToolkitError::message(ErrorDomain::Model, ErrorKind::Io, format!("file chooser: thread spawn: {e:?}")))?;
        let w = self.downgrade();
        self.0.places_task.set(Some(self.0.context.spawn_local(async move {
            loop { mon.changed().await; let Some(c) = w.upgrade() else { return; }; let _ = c.reload_places(); }
        })));
        Ok(())
    }
    fn reload_places(&self) -> Result<(), ToolkitError> {
        self.live()?;
        self.0.state.borrow_mut().desktop.places = DesktopPlaces::discover();
        self.rebuild_sidebar()?; self.0.places_changed.emit(&()); Ok(())
    }
    fn mount_volume(&self, vol: DesktopVolume, opened: impl FnOnce(&FileChooser, FileLocation) -> Result<(), ToolkitError> + 'static) -> Result<(), ToolkitError> {
        self.live()?;
        let name = vol.name.clone();
        let fut = spawn_worker(move || vol.mount())?;
        let w = self.downgrade();
        self.0.context.spawn_local(async move {
            let res = fut.await;
            let Some(ch) = w.upgrade() else { return; };
            let _ = match res {
                Ok(root) => ch.reload_places().and_then(|()| opened(&ch, FileLocation::from_path(&root)?)),
                Err(e) => ch.error_message(&format!("Unable to access “{name}”"), &e.to_string()),
            };
        });
        Ok(())
    }
    fn set_view_settings(&self, vs: FileChooserViewSettings) -> Result<(), ToolkitError> {
        self.live()?; self.0.state.borrow_mut().view = vs; self.refresh_rows()
    }
    pub fn set_search_mode(&self, on: bool) -> Result<(), ToolkitError> {
        if on { return self.set_operation_mode(OpMode::Search); }
        let (m, saved) = { let st = self.0.state.borrow(); (st.operation_mode, st.search_return) };
        let next = if m == OpMode::OtherLocations || (m == OpMode::Search && saved == OpMode::OtherLocations) { OpMode::OtherLocations } else { OpMode::Browse };
        self.set_operation_mode(next)?;
        if next == OpMode::Browse { self.reload_browse_folder()?; }
        Ok(())
    }
    fn set_operation_mode(&self, mode: OpMode) -> Result<(), ToolkitError> {
        self.live()?;
        let old = self.op_mode();
        {
            let mut st = self.0.state.borrow_mut();
            if mode == OpMode::Search && old != OpMode::Search { st.search_return = old; }
            if mode == OpMode::Browse { st.location_visible = false; }
            st.operation_mode = mode; st.selection.clear(); st.cursor = None; st.pending = None;
        }
        if mode != OpMode::Search { self.cancel_search(); }
        self.refresh_widget_chrome()?; self.sync_sidebar_location()?;
        if mode == OpMode::Search { self.start_search()?; }
        self.refresh_rows()?;
        if (old == OpMode::Search) != (mode == OpMode::Search) { self.notify_widget_prop(FileChooserWidgetProperty::SearchMode); }
        if mode == OpMode::Search { self.0.search_entry.widget().grab_focus()?; }
        Ok(())
    }
    fn refresh_widget_chrome(&self) -> Result<(), ToolkitError> {
        let mode = self.op_mode();
        let (browse, search, loc_vis) = (mode == OpMode::Browse, mode == OpMode::Search, self.0.state.borrow().location_visible);
        let (back, fwd, up) = {
            let st = self.0.state.borrow();
            (st.history.current > 0, st.history.current + 1 < st.history.folders.len(), st.folder.as_ref().is_some_and(|f| f.path.parent().is_some()))
        };
        for (b, en) in [(&self.0.back, back), (&self.0.forward, fwd), (&self.0.up, up)] { b.widget().set_sensitive(en)?; b.widget().set_visible(browse)?; }
        self.0.search_entry.widget().set_visible(search)?;
        if let Some(ic) = self.0.search.image() {
            ic.set_from_icon_name(Some(if search { "window-close-symbolic" } else { "system-search-symbolic" }), IconSize::MENU).map_err(comp_err)?;
        } else { self.0.search.set_label(if search { "Close search" } else { "Search" })?; }
        self.0.path.widget().set_visible(browse && !loc_vis)?;
        self.0.location_entry.widget().set_visible(browse && loc_vis)?;
        self.0.cancel_location.widget().set_visible(browse && loc_vis)?;
        let sub = self.subtitle().filter(|_| !browse);
        self.0.subtitle_label.set_text(sub.as_deref().unwrap_or(""))?;
        self.0.subtitle_label.widget().set_visible(sub.is_some())?;
        self.refresh_folder_controls()?;
        self.notify_widget_prop(FileChooserWidgetProperty::Subtitle);
        Ok(())
    }
    fn notify_widget_prop(&self, property: FileChooserWidgetProperty) {
        let value = match property {
            FileChooserWidgetProperty::SearchMode => FileChooserWidgetPropertyValue::SearchMode(self.get_search_mode()),
            FileChooserWidgetProperty::Subtitle => FileChooserWidgetPropertyValue::Subtitle(self.subtitle()),
        };
        self.0.widget_notifications.emit(&FileChooserWidgetNotification { property, value });
    }
    fn show_folder(&self, f: Option<FileLocation>) -> Result<Option<TaskId>, ToolkitError> { f.as_ref().map(|f| self.set_current_folder_file(f)).transpose() }

    fn widget_action(&self, act: &WidgetAction) -> Result<Option<TaskId>, ToolkitError> {
        self.live()?;
        use WidgetAction as A;
        let desk = self.0.state.borrow().desktop.clone();
        match act {
            A::ShowHidden => { self.set_show_hidden(!self.0.state.borrow().hidden)?; Ok(None) }
            A::HomeFolder => self.show_folder(desk.home()),
            A::DesktopFolder if desk.desktop() == desk.home() => Ok(None),
            A::DesktopFolder => self.show_folder(desk.desktop()),
            A::QuickBookmark(i) => self.show_folder(usize::try_from(*i).ok().and_then(|i| self.0.sidebar.get_nth_bookmark(i)).and_then(|l| FileLocation::from_uri(l.uri()).ok())),
            A::UpFolder => match self.get_current_folder().and_then(|f| f.parent().map(Path::to_path_buf)) {
                Some(p) => self.navigate_path_bar(&FileLocation::from_path(&p)?).map(Some),
                None => Ok(None),
            },
            A::DownFolder => {
                let (fld, tip) = { let s = self.0.state.borrow(); (s.folder.clone(), s.path_tip.clone()) };
                match fld.zip(tip).and_then(|(f, t)| Some(f.path.join(t.path.strip_prefix(&f.path).ok()?.components().next()?.as_os_str()))) {
                    Some(c) => self.navigate_path_bar(&FileLocation::from_path(&c)?).map(Some),
                    None => Ok(None),
                }
            }
            A::RecentShortcut => { self.set_operation_mode(OpMode::Recent)?; Ok(None) }
            A::SearchShortcut if self.get_search_mode() => { self.set_operation_mode(OpMode::Browse)?; self.reload_browse_folder() }
            A::SearchShortcut => { self.set_operation_mode(OpMode::Search)?; Ok(None) }
            A::PlacesShortcut => { self.0.sidebar.widget().child_focus(WidgetFocusDirection::TabForward)?; Ok(None) }
            A::LocationPopup(p) => self.location_popup(p.as_deref()),
            A::LocationTogglePopup => {
                if self.0.state.borrow().location_visible && self.0.location_entry.widget().has_focus() { self.cancel_location()?; }
                else { self.location_popup(None)?; }
                Ok(None)
            }
            A::LocationPopupOnPaste => self.location_popup_on_paste().map(Some),
        }
    }

    fn location_popup(&self, path: Option<&str>) -> Result<Option<TaskId>, ToolkitError> {
        if self.op_mode() != OpMode::Browse { self.set_operation_mode(OpMode::Browse)?; }
        let e = &self.0.location_entry;
        if let Some(p) = path { e.set_text(p)?; } else if let Some(f) = self.get_current_folder_file() { e.set_text(f.path.to_str().unwrap_or(&f.uri))?; }
        self.0.state.borrow_mut().location_visible = true;
        self.refresh_widget_chrome()?;
        e.widget().grab_focus()?;
        if path.is_some() { e.editable().set_position(None); } else { e.editable().select_region(0, None); }
        Ok(None)
    }
    fn cancel_location(&self) -> Result<(), ToolkitError> {
        self.0.state.borrow_mut().location_visible = false; self.refresh_widget_chrome()?; self.0.view.tree.widget().grab_focus()?; Ok(())
    }
    fn location_popup_on_paste(&self) -> Result<TaskId, ToolkitError> {
        let cb = self.0.state.borrow().desktop.clipboard.clone().ok_or_else(|| err_m(ErrorKind::InvalidArgument, "file chooser: invalid value"))?;
        if let Some(t) = self.0.paste_task.take() { self.0.context.cancel(t); }
        let req = cb.request_text();
        let w = self.downgrade();
        let task = self.0.context.spawn_local(async move {
            let res = req.await;
            let Some(ch) = w.upgrade() else { return; };
            ch.0.paste_task.set(None);
            if let Ok(Some(v)) = res {
                if !FileLocation::from_uri(&v).is_ok_and(|f| ch.select_file(&f).is_ok()) { let _ = ch.location_popup(Some(&v)); }
            }
        });
        self.0.paste_task.set(Some(task));
        Ok(task)
    }
    fn resolve_location_text(&self, v: &str) -> Result<FileLocation, ToolkitError> {
        if v.starts_with(FILE_URI_PREFIX) { return FileLocation::from_uri(v); }
        let (home, fld) = { let s = self.0.state.borrow(); (s.desktop.home(), s.folder.clone()) };
        let rel = || err_m(ErrorKind::Io, "file chooser: relative path");
        let p = if v == "~" { home.ok_or_else(rel)?.path }
        else if let Some(s) = v.strip_prefix("~/") { home.ok_or_else(rel)?.path.join(s) }
        else if Path::new(v).is_absolute() { PathBuf::from(v) }
        else { fld.or(home).ok_or_else(rel)?.path.join(v) };
        FileLocation::from_path(&p)
    }
    fn rebuild_sidebar(&self) -> Result<(), ToolkitError> {
        let cat = self.0.state.borrow().desktop.places.catalog();
        self.0.sidebar.set_catalog(cat).map_err(comp_err)?;
        self.0.sidebar.set_boolean(PlacesBoolean::ShowOtherLocations, true).map_err(comp_err)?;
        self.0.sidebar.set_boolean(PlacesBoolean::LocalOnly, self.get_local_only()).map_err(comp_err)?;
        self.sync_sidebar_location()
    }
    fn sync_sidebar_location(&self) -> Result<(), ToolkitError> {
        let (mode, fld) = { let s = self.0.state.borrow(); (s.operation_mode, s.folder.clone()) };
        let uri = match mode { OpMode::Recent => Some("recent:///".into()), OpMode::OtherLocations => None, _ => fld.map(|f| f.uri) };
        let loc = uri.map(|u| PlaceLocation::from_uri(&u)).transpose().map_err(comp_err)?;
        if self.0.sidebar.get_location() != loc { self.0.sidebar.set_location(loc.as_ref()).map_err(comp_err)?; }
        Ok(())
    }
    fn reload_browse_folder(&self) -> Result<Option<TaskId>, ToolkitError> {
        let f = { let s = self.0.state.borrow(); s.folder.clone().or_else(|| s.desktop.home()) };
        self.show_folder(f)
    }
    fn navigate_path_bar(&self, fld: &FileLocation) -> Result<TaskId, ToolkitError> {
        let tip = self.0.state.borrow().path_tip.clone();
        let child = tip.and_then(|t| Some(fld.path.join(t.path.strip_prefix(&fld.path).ok()?.components().next()?.as_os_str())))
            .map(|p| FileLocation::from_path(&p)).transpose()?;
        if child.as_ref().is_some_and(|c| c.path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.'))) { self.set_show_hidden(true)?; }
        self.launch_listing(fld.clone(), child.map(|c| (c, true)), false)
    }
    fn navigate_history(&self, off: isize) -> Result<(), ToolkitError> {
        let (idx, fld) = {
            let st = self.0.state.borrow();
            let Some(i) = st.history.current.checked_add_signed(off) else { return Ok(()); };
            let Some(f) = st.history.folders.get(i) else { return Ok(()); };
            (i, f.clone())
        };
        self.set_current_folder_file(&fld)?;
        self.0.state.borrow_mut().history.requested = Some(idx);
        Ok(())
    }

    fn row_location(&self, p: &TreePath) -> Option<FileLocation> {
        self.0.view.rows.borrow().get(usize::try_from(*p.indices().first()?).ok()?).cloned()
    }
    fn sort_by(&self, col: FileChooserSortColumn) -> Result<(), ToolkitError> {
        {
            let mut st = self.0.state.borrow_mut();
            if st.view.sort_column == col { st.view.sort_ascending = !st.view.sort_ascending; }
            else { st.view.sort_column = col; st.view.sort_ascending = true; }
        }
        self.refresh_rows()
    }
    fn view_selection_changed(&self, selected: &[TreePath]) -> Result<(), ToolkitError> {
        let vis = self.visible_files()?;
        let files: Vec<FileChooserFile> = selected.iter().filter_map(|p| self.row_location(p))
            .filter_map(|l| vis.iter().find(|f| f.location == l)).filter(|f| self.selectable(f)).cloned().collect();
        {
            let mut st = self.0.state.borrow_mut();
            st.selection = files.iter().map(|f| f.location.clone()).collect();
            st.cursor = st.selection.first().cloned();
        }
        if let ([f], true) = (&files[..], is_saving(self.get_action())) {
            if !f.directory { self.0.syncing_name.set(true); let r = self.0.name_entry.set_text(&f.display_name); self.0.syncing_name.set(false); r?; }
        }
        self.emit_selection()
    }
    fn sync_view_selection(&self) -> Result<(), ToolkitError> {
        let (sel, cur) = { let s = self.0.state.borrow(); (s.selection.clone(), s.cursor.clone()) };
        let rows = self.0.view.rows.borrow().clone();
        let idx = |l: &FileLocation| rows.iter().position(|r| r == l);
        let tp = |i: usize| TreePath::from_indices(&[i as i32]).map_err(comp_err);
        self.0.view.syncing.set(true);
        let res = (|| {
            if let Some(i) = cur.as_ref().and_then(idx) {
                self.0.view.tree.set_cursor(&tp(i)?, self.0.view.columns.first().map(|(_, c)| c), false).map_err(comp_err)?;
            }
            let ts = self.0.view.tree.get_selection();
            ts.unselect_all().map_err(comp_err)?;
            for i in sel.iter().filter_map(idx) { ts.select_path(&tp(i)?).map_err(comp_err)?; }
            Ok(())
        })();
        self.0.view.syncing.set(false); res
    }
    // Preserve the configured columns while the image temporarily shares the list area.
    fn sync_columns(&self) {
        let compact = self.0.image_preview.widget().is_visible();
        let vs = self.0.state.borrow().view;
        let mode = self.op_mode();
        for &(kind, ref col) in &self.0.view.columns {
            col.set_visible((!compact || kind == FileChooserSortColumn::Name) && match kind {
                FileChooserSortColumn::Location => matches!(mode, OpMode::Search | OpMode::Recent),
                FileChooserSortColumn::Size => vs.show_size_column && self.get_action() != FileChooserAction::SelectFolder,
                FileChooserSortColumn::Type => vs.show_type_column,
                _ => true,
            });
            col.set_sort_indicator(kind == vs.sort_column);
            col.set_sort_order(if vs.sort_ascending { TreeSortOrder::Ascending } else { TreeSortOrder::Descending });
        }
    }

    fn show_image_preview(&self, visible: bool) -> Result<(), ToolkitError> {
        if self.0.image_preview.widget().is_visible() != visible {
            self.0.image_preview.widget().set_visible(visible)?;
            self.sync_columns();
        }
        Ok(())
    }

    fn rebuild_rows(&self) -> Result<(), ToolkitError> {
        let mut files = self.visible_files()?;
        let (vs, mode, home, running) = { let s = self.0.state.borrow(); (s.view, s.operation_mode, s.desktop.home(), s.search_running) };
        sort_files(&mut files, vs, home.as_ref());
        let (mime, zone, now) = (self.0.mime.borrow().clone(), local_zone(), unix_seconds(SystemTime::now()));
        let store = ColumnListStore::new(&[ColumnType::String, ColumnType::String, ColumnType::String, ColumnType::String, ColumnType::String, ColumnType::String, ColumnType::Bool]).map_err(comp_err)?;
        for f in &files {
            let t = |s: String| ColumnValue::String(Some(s));
            let m = f.modified.map_or_else(String::new, |tm| format_modified(unix_seconds(tm), now, &zone, vs));
            store.insert_with_values(-1, &[
                (0, t(f.display_name.clone())), (1, t(file_icon_name(f, &mime))), (2, t(location_text(f, home.as_ref()))),
                (3, t(f.size.filter(|_| !f.directory).map_or_else(String::new, format_size))),
                (4, t(type_text(f, &mime))), (5, t(m)), (6, ColumnValue::Bool(self.selectable(f))),
            ]).map_err(comp_err)?;
        }
        self.sync_columns();
        self.0.view.syncing.set(true);
        let r = self.0.view.tree.set_model(Some(store.model()));
        self.0.view.syncing.set(false);
        r.map_err(comp_err)?;
        self.0.view.rows.replace(files.iter().map(|f| f.location.clone()).collect());
        let empty = mode == OpMode::Search && files.is_empty() && !running && !search_words(&self.0.search_entry.get_text()?).is_empty();
        self.0.view.placeholder.widget().set_visible(empty)?;
        self.0.view.scrolled.widget().set_visible(!empty)?;
        Ok(())
    }

    fn start_search(&self) -> Result<(), ToolkitError> {
        self.cancel_search();
        let words = search_words(&self.0.search_entry.get_text()?);
        let (root, hidden) = { let mut s = self.0.state.borrow_mut(); s.search_results.clear(); (s.folder.clone().or_else(|| s.desktop.home()), s.hidden) };
        let Some(root) = root.filter(|_| !words.is_empty() && self.get_search_mode()) else { return Ok(()); };
        let cancelled = Arc::new(AtomicBool::new(false));
        let (wf, tf, prov, mime) = (cancelled.clone(), cancelled.clone(), self.0.provider.clone(), self.0.mime.borrow().clone());
        let fut = spawn_worker(move || crawl_search(&root, &words, hidden, &wf, prov.as_deref(), &mime))?;
        self.0.state.borrow_mut().search_running = true;
        let w = self.downgrade();
        let task = self.0.context.spawn_local(async move {
            let found = fut.await;
            let Some(ch) = w.upgrade() else { return; };
            if tf.load(Ordering::Acquire) { return; }
            ch.0.search_task.replace(None);
            { let mut s = ch.0.state.borrow_mut(); s.search_running = false; s.search_results = found; }
            if ch.get_search_mode() { let _ = ch.refresh_rows(); }
        });
        self.0.search_task.replace(Some((cancelled, task)));
        Ok(())
    }
    fn cancel_search(&self) {
        if let Some((f, t)) = self.0.search_task.borrow_mut().take() { f.store(true, Ordering::Release); self.0.context.cancel(t); }
        self.0.state.borrow_mut().search_running = false;
    }

    fn error_message(&self, primary: &str, secondary: &str) -> Result<(), ToolkitError> {
        let parent = self.widget().containing_window()?;
        let prompt = MessageDialog::new(parent.as_ref(), MessageType::Error, MessageButtons::Ok, primary)?;
        prompt.format_secondary_text(Some(secondary))?;
        let d = prompt.dialog(); d.window().set_destroy_with_parent(true);
        let fut = d.response_async(true)?;
        d.window().widget().set_visible(true)?;
        self.0.error_dialog.replace(Some(prompt.clone()));
        let w = self.downgrade();
        self.0.context.spawn_local(async move {
            let _ = fut.await;
            prompt.dialog().window().widget().destroy();
            if let Some(ch) = w.upgrade() {
                let mut cur = ch.0.error_dialog.borrow_mut();
                if cur.as_ref().is_some_and(|s| s.dialog().window().widget().is_destroyed()) { cur.take(); }
            }
        });
        Ok(())
    }

    fn type_to_search(&self, ch: char) -> Result<bool, ToolkitError> {
        if ch.is_control() || self.op_mode() != OpMode::Browse || is_saving(self.get_action())
            || [&self.0.name_entry, &self.0.location_entry, &self.0.search_entry, &self.0.new_folder.name, &self.0.menu.rename_entry].iter().any(|e| e.widget().has_focus())
        { return Ok(false); }
        self.0.search_entry.set_text(&ch.to_string())?;
        self.set_operation_mode(OpMode::Search)?;
        self.0.search_entry.editable().set_position(None);
        Ok(true)
    }
    fn context_press(&self, ev: &GdkEvent) -> Result<(), ToolkitError> {
        let tree = &self.0.view.tree;
        let Some((x, y)) = view_event_point(tree, ev).map_err(comp_err)? else { return Ok(()); };
        let (bx, by) = tree.convert_widget_to_bin_window_coords(x, y).map_err(comp_err)?;
        let hit = tree.get_path_at_pos(bx, by).map_err(comp_err)?;
        tree.widget().grab_focus()?;
        if let Some(loc) = hit.and_then(|(p, ..)| self.row_location(&p)) {
            if !self.0.state.borrow().selection.contains(&loc) { self.select_observed(&loc, true)?; }
        } else { self.unselect_all()?; }
        self.popup_file_context_at(Some(GdkRectangle { x: x as i32, y: y as i32, width: 1, height: 1 }))
    }
    fn popup_file_context_at(&self, pt: Option<GdkRectangle>) -> Result<(), ToolkitError> {
        self.widget().ensure_interactive()?;
        let vis = self.visible_files()?;
        let (mut chosen, cur, mode, vs, hid) = { let s = self.0.state.borrow(); (s.selection.clone(), s.cursor.clone(), s.operation_mode, s.view, s.hidden) };
        if pt.is_none() && chosen.is_empty() { chosen.extend(cur); }
        let targets: Vec<FileChooserFile> = chosen.iter().filter_map(|l| vis.iter().find(|f| f.location == *l)).cloned().collect();
        let (m, browse, single) = (&self.0.menu, mode == OpMode::Browse, targets.len() == 1);
        m.open.widget().set_visible(single)?; m.visit.widget().set_visible(!browse && single)?;
        m.copy.widget().set_visible(!targets.is_empty())?; m.copy.widget().set_sensitive(self.location_clipboard().is_some())?;
        m.bookmark.widget().set_visible(targets.iter().any(|f| f.directory))?;
        m.rename.widget().set_visible(browse && single)?; m.delete.widget().set_visible(browse && single)?;
        m.create.widget().set_visible(self.folder_controls_allowed())?; m.refresh.widget().set_visible(browse)?;
        m.popover.set_pointing_to(pt).map_err(comp_err)?;
        m.size.widget().set_visible(self.get_action() != FileChooserAction::SelectFolder)?;
        m.syncing.set(true);
        let r = m.hidden.set_active(hid).and_then(|()| m.size.set_active(vs.show_size_column))
            .and_then(|()| m.time.set_active(vs.date_with_time)).and_then(|()| m.folders_first.set_active(vs.sort_directories_first));
        m.syncing.set(false); r?;
        m.targets.replace(targets);
        m.popover.popup().map_err(comp_err)
    }
    fn single_target(&self) -> Result<FileChooserFile, ToolkitError> {
        match &self.0.menu.targets.borrow()[..] { [f] => Ok(f.clone()), _ => Err(err_m(ErrorKind::NotFound, "file chooser: unknown file")) }
    }
    fn visit_context_file(&self) -> Result<(), ToolkitError> {
        let f = self.single_target()?; self.set_operation_mode(OpMode::Browse)?; self.select_file(&f.location).map(drop)
    }
    fn location_clipboard(&self) -> Option<Clipboard> {
        self.0.state.borrow().desktop.clipboard.clone().or_else(|| self.widget().get_clipboard(SelectionTarget::new("CLIPBOARD").ok()?).ok())
    }
    fn copy_context_location(&self) -> Result<(), ToolkitError> {
        let cb = self.location_clipboard().ok_or_else(|| err_m(ErrorKind::InvalidArgument, "file chooser: invalid value"))?;
        let uris: Vec<_> = self.0.menu.targets.borrow().iter().map(|f| f.location.uri.clone()).collect();
        drop(cb.set_text(&uris.join(" "))); Ok(())
    }
    fn bookmark_context_folders(&self) -> Result<(), ToolkitError> {
        let flds: Vec<_> = self.0.menu.targets.borrow().iter().filter(|f| f.directory).map(|f| f.location.clone()).collect();
        let mut desk = self.0.state.borrow().desktop.clone();
        let mut bms = desk.places.bookmarks.clone();
        for f in flds {
            let loc = PlaceLocation::from_uri(f.uri()).map_err(comp_err)?;
            if !bms.iter().any(|b| b.location == loc) { bms.insert(0, DesktopBookmark { location: loc, label: None }); }
        }
        let p = desk.places.bookmarks_file.clone().unwrap_or_default();
        desk.places.save_bookmarks(bms).map_err(|e| io_err(&p, e))?;
        self.live()?;
        self.0.state.borrow_mut().desktop = desk;
        self.sync_entry_clipboards()?;
        if let Some(t) = self.0.paste_task.take() { self.0.context.cancel(t); }
        self.watch_places()?; self.rebuild_sidebar()?; self.0.places_changed.emit(&()); self.refresh_widget_chrome()
    }
    fn show_rename(&self) -> Result<(), ToolkitError> {
        let f = self.single_target()?;
        self.0.menu.rename_entry.set_text(&f.display_name)?;
        self.check_rename_name()?;
        self.0.menu.rename_popover.popup().map_err(comp_err)?;
        self.0.menu.rename_entry.widget().grab_focus()?; Ok(())
    }
    fn check_rename_name(&self) -> Result<(), ToolkitError> {
        let m = &self.0.menu;
        let name = m.rename_entry.get_text()?;
        let orig = self.single_target().ok();
        let refu = match name.as_str() {
            "" => Some(""), "." => Some("A file cannot be called “.”"), ".." => Some("A file cannot be called “..”"),
            s if s.contains('/') => Some("File names cannot contain “/”"), _ => None,
        };
        let taken = refu.is_none() && orig.as_ref().is_some_and(|f| f.display_name != name)
            && self.0.state.borrow().files.iter().any(|f| f.display_name == name);
        m.rename_error.set_text(refu.unwrap_or(if taken { "A file with that name already exists" } else { "" }))?;
        m.rename_button.widget().set_sensitive(refu.is_none() && !taken)?;
        Ok(())
    }
    fn rename_context_file(&self) -> Result<(), ToolkitError> {
        let (f, name) = (self.single_target()?, self.0.menu.rename_entry.get_text()?);
        self.0.menu.rename_popover.popdown().map_err(comp_err)?;
        if name == f.display_name { return Ok(()); }
        let (src, dst) = (f.location.path.clone(), f.location.path.with_file_name(&name));
        self.finish_file_op(spawn_worker(move || std::fs::rename(&src, &dst).map_err(|e| io_err(&src, e)))?, "The file could not be renamed");
        Ok(())
    }
    fn confirm_delete(&self) -> Result<(), ToolkitError> {
        let f = self.single_target()?;
        let parent = self.widget().containing_window()?;
        let pr = MessageDialog::new(parent.as_ref(), MessageType::Question, MessageButtons::None, &format!("Are you sure you want to permanently delete “{}”?", f.display_name))?;
        pr.format_secondary_text(Some("If you delete an item, it will be permanently lost."))?;
        let d = pr.dialog();
        d.add_button("_Cancel", ResponseId::CANCEL)?;
        let del = d.add_button("_Delete", ResponseId::ACCEPT)?;
        del.widget().get_style_context().map_err(comp_err)?.add_class("destructive-action").map_err(comp_err)?;
        d.set_default_response(ResponseId::ACCEPT)?;
        let fut = d.response_async(true)?; d.window().widget().set_visible(true)?;
        let w = self.downgrade();
        self.0.context.spawn_local(async move {
            let out = fut.await; pr.dialog().window().widget().destroy();
            let Some(ch) = w.upgrade() else { return; };
            if out != DialogOutcome::Response(ResponseId::ACCEPT) { return; }
            let (p, dir) = (f.location.path.clone(), f.directory);
            if let Ok(op) = spawn_worker(move || (if dir { std::fs::remove_dir(&p) } else { std::fs::remove_file(&p) }).map_err(|e| io_err(&p, e))) {
                ch.finish_file_op(op, "The file could not be deleted");
            }
        });
        Ok(())
    }
    fn finish_file_op(&self, op: WorkerFuture<Result<(), ToolkitError>>, failure: &'static str) {
        let w = self.downgrade();
        self.0.context.spawn_local(async move {
            let res = op.await;
            let Some(ch) = w.upgrade() else { return; };
            let _ = match res { Ok(()) => ch.reload_browse_folder().map(drop), Err(e) => ch.error_message(failure, &e.to_string()) };
        });
    }

    crate::signal_methods! {
        pub connect connect_property_notify(&FileChooserNotification) => [0.changed];
        pub connect connect_selection_changed(&FileChooserSelection) => [0.selection];
        pub connect connect_current_folder_changed(&FileLocation) => [0.folder];
        pub connect connect_update_preview(&Option<FileLocation>) => [0.preview];
        pub connect connect_file_activated(&FileLocation) => [0.activated];
        pub connect connect_folder_created(&FileLocation) => [0.folder_created];
        pub disconnect disconnect_folder_created => [0.folder_created];
        pub connect connect_widget_property_notify(&FileChooserWidgetNotification) => [0.widget_notifications];
    }
    pub fn disconnect(&self, id: HandlerId) -> bool {
        self.0.changed.disconnect(id) || self.0.selection.disconnect(id)
            || self.0.folder.disconnect(id) || self.0.preview.disconnect(id) || self.0.activated.disconnect(id)
    }
}

struct ChooserInput(WeakFileChooser);
impl EventControllerClass for ChooserInput {
    fn handle_event(&self, _: &EventController, ev: &GdkEvent) -> Result<bool, ControllerError> {
        let Some(ch) = self.0.upgrade() else { return Ok(false); };
        if ev.get_event_type() != GdkEventType::KeyPress { return Ok(false); }
        let mods = ev.get_state().unwrap_or(0) & (ACCEL_SHIFT | ACCEL_CONTROL | ACCEL_ALT | ACCEL_MOD4 | ACCEL_SUPER | ACCEL_HYPER | ACCEL_META);
        let Some(name) = ev.get_keyval().and_then(crate::keysym::keyval_name) else { return Ok(false); };
        let (alt, editing, in_list) = (
            mods == ACCEL_ALT,
            ch.0.state.borrow().location_visible && ch.op_mode() == OpMode::Browse,
            ch.0.view.tree.widget().has_focus(),
        );
        let nav = match (mods, name.as_str()) {
            (0, "F5") if ch.op_mode() == OpMode::Browse => Some(ch.reload_browse_folder().map(drop)),
            (0, "BackSpace") if in_list => Some(ch.widget_action(&WidgetAction::UpFolder).map(drop)),
            (m, "n" | "N") if m == (ACCEL_CONTROL | ACCEL_SHIFT) && ch.folder_controls_allowed() => Some(ch.show_folder_creator()),
            (ACCEL_ALT, "Left" | "KP_Left") => Some(ch.navigate_history(-1)),
            (ACCEL_ALT, "Right" | "KP_Right") => Some(ch.navigate_history(1)),
            (0, "Escape") if editing => Some(ch.cancel_location()),
            (0, "Escape") if ch.get_search_mode() => Some(ch.set_search_mode(false)),
            _ if editing && ch.0.location_entry.widget().has_focus() && !alt && !(mods == ACCEL_CONTROL && name == "l") => return Ok(false),
            _ => None,
        };
        if nav.is_some() { return Ok(true); }
        if matches!((mods, name.as_str()), (0, "Menu") | (ACCEL_SHIFT, "F10")) { return Ok(ch.popup_file_context_at(None).is_ok()); }
        use WidgetAction as A;
        let act = match (mods, name.as_str()) {
            (ACCEL_CONTROL, "l") => A::LocationTogglePopup, (ACCEL_CONTROL, "v") => A::LocationPopupOnPaste,
            (ACCEL_CONTROL, "h") => A::ShowHidden, (ACCEL_CONTROL, "f") => A::SearchShortcut,
            (0, "slash") => A::LocationPopup(Some("/".into())), (0, "asciitilde" | "dead_tilde") => A::LocationPopup(Some("~".into())),
            (_, "Up" | "KP_Up") if alt || mods == ACCEL_ALT | ACCEL_SHIFT => A::UpFolder,
            (_, "Down" | "KP_Down") if alt || mods == ACCEL_ALT | ACCEL_SHIFT => A::DownFolder,
            (_, "Home" | "KP_Home") if alt => A::HomeFolder, (_, "d") if alt => A::DesktopFolder,
            (_, "s") if alt => A::SearchShortcut, (_, "r") if alt => A::RecentShortcut, (_, "p") if alt => A::PlacesShortcut,
            (_, d) if alt && d.len() == 1 && d.as_bytes()[0].is_ascii_digit() => A::QuickBookmark(if d == "0" { 9 } else { i32::from(d.as_bytes()[0] - b'1') }),
            (0 | ACCEL_SHIFT, _) => return Ok(ev.get_keyval().and_then(crate::keysym::keyval_to_unicode).is_some_and(|c| matches!(ch.type_to_search(c), Ok(true)))),
            _ => return Ok(false),
        };
        ch.widget().ensure_interactive()?;
        Ok(ch.widget_action(&act).is_ok())
    }
}

struct SaveReq { token: OwnerId, file: FileLocation, response: ResponseId, rev: DialogResponseRevision, task: Option<TaskId> }
struct DialogInner {
    dialog: DialogWindow, chooser: FileChooserWidget, handlers: RefCell<Vec<HandlerId>>,
    response_guard: Cell<Option<HandlerId>>, destroyed: RefCell<Vec<(WidgetState, HandlerId)>>,
    pending_save: RefCell<Option<SaveReq>>, bypass: Cell<Option<ResponseId>>,
}
impl Drop for DialogInner {
    fn drop(&mut self) {
        if let Some(h) = self.response_guard.take() { self.dialog.disconnect(h); }
        for h in self.handlers.get_mut().drain(..) { self.chooser.disconnect(h); }
        for (w, h) in self.destroyed.get_mut().drain(..) { w.disconnect_changed(h); }
        if let Some(t) = self.pending_save.get_mut().take().and_then(|mut p| p.task.take()) { self.chooser.0.0.context.cancel(t); }
    }
}

#[derive(Clone)]
pub struct FileChooserDialog(Rc<DialogInner>);
impl WidgetObject for FileChooserDialog {
    fn widget_state(&self) -> WidgetState { self.window().widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.dialog.show_all_children() }
}

impl FileChooserDialog {
    pub fn new(title: Option<&str>, parent: Option<&Window>, action: FileChooserAction, ctx: MainContext, mime: FilterMimeDatabase, buttons: &[(&str, ResponseId)]) -> Result<Self, ToolkitError> {
        Self::with_settings(title, parent, action, ctx, mime, buttons, None)
    }
    pub fn with_settings(title: Option<&str>, parent: Option<&Window>, action: FileChooserAction, ctx: MainContext, mime: FilterMimeDatabase, buttons: &[(&str, ResponseId)], settings: Option<&Settings>) -> Result<Self, ToolkitError> {
        Self::with_chooser(title, parent, FileChooserWidget::new(action, ctx, mime)?, buttons, settings)
    }
    pub fn with_desktop(title: Option<&str>, parent: Option<&Window>, action: FileChooserAction, ctx: MainContext, mime: FilterMimeDatabase, buttons: &[(&str, ResponseId)], desktop: FileChooserDesktopSettings) -> Result<Self, ToolkitError> {
        Self::with_chooser(title, parent, FileChooserWidget::with_desktop(action, ctx, mime, desktop)?, buttons, None)
    }
    fn with_chooser(title: Option<&str>, parent: Option<&Window>, chooser: FileChooserWidget, buttons: &[(&str, ResponseId)], settings: Option<&Settings>) -> Result<Self, ToolkitError> {
        let settings = match settings { Some(s) => Some(s.clone()), None => parent.map(|p| p.widget().bound_settings()).transpose()?.flatten() };
        let env = parent.map(Window::environment);
        let dialog = DialogWindow::with_preferences(title, Some(false), env.as_ref(), settings.as_ref())?;
        dialog.window().widget().set_constructed_type("GtkFileChooserDialog", "window");
        dialog.window().set_default_size(1020, 640);
        dialog.add_buttons(buttons)?;
        dialog.get_vbox().widget().set_margins(WidgetMargins { left: 12, right: 12, top: 10, bottom: 12 });
        dialog.get_vbox().set_spacing(10);
        if let Some(b) = dialog.get_widget_for_response(ResponseId::ACCEPT) { b.widget_state().set_name(Some("fileAccept"))?; }
        dialog.window().set_transient_for(parent).map_err(win_err)?;
        dialog.get_content_area().pack_start(OwnedWidget::new(chooser.clone()), true, true, 0)?;
        chooser.widget().set_visible(true)?;
        let focus = if is_saving(chooser.get_action()) { OwnedWidget::new(chooser.0.0.name_entry.clone()) } else { OwnedWidget::new(chooser.tree_view()) };
        dialog.window().set_focus(Some(&focus)).map_err(comp_err)?;
        let owner = Self(Rc::new(DialogInner {
            dialog, chooser, handlers: RefCell::new(Vec::new()), response_guard: Cell::new(None),
            destroyed: RefCell::new(Vec::new()), pending_save: RefCell::new(None), bypass: Cell::new(None),
        }));
        let wg = Rc::downgrade(&owner.0);
        owner.0.response_guard.set(Some(owner.0.dialog.connect_response_guard(move |(_, r)| {
            wg.upgrade().is_some_and(|i| Self(i).defer_save(*r).unwrap_or(true))
        })));
        let cancel = |w: Weak<DialogInner>| move || { if let Some(i) = w.upgrade() { Self(i).cancel_save(); } };
        let (c1, c2, wa, wm) = (cancel(Rc::downgrade(&owner.0)), cancel(Rc::downgrade(&owner.0)), Rc::downgrade(&owner.0), Rc::downgrade(&owner.0));
        owner.0.handlers.borrow_mut().extend([
            owner.0.chooser.connect_property_notify(move |_| c1()),
            owner.0.chooser.connect_selection_changed(move |_| c2()),
            owner.0.chooser.connect_file_activated(move |_| { if let Some(i) = wa.upgrade() { let _ = Self(i).activate_accept(); } }),
        ]);
        owner.window().widget().connect_mapping_changed(move |c| { if c.current { if let Some(i) = wm.upgrade() { let _ = Self(i).prepare_on_map(); } } })?;
        for w in [owner.window().widget(), owner.0.chooser.widget()] {
            let cd = cancel(Rc::downgrade(&owner.0));
            owner.0.destroyed.borrow_mut().push((w.clone(), w.connect_changed(move |c| { if matches!(c, WidgetChange::Destroyed) { cd(); } })?));
        }
        Ok(owner)
    }

    pub fn dialog(&self) -> DialogWindow { self.0.dialog.clone() }
    pub fn chooser(&self) -> FileChooser { self.0.chooser.chooser() }
    pub fn window(&self) -> Window { self.0.dialog.window() }
    fn cancel_save(&self) { if let Some(t) = self.0.pending_save.take().and_then(|p| p.task) { self.0.chooser.0.0.context.cancel(t); } }
    fn take_save(&self, tok: OwnerId) -> Option<SaveReq> {
        let mut p = self.0.pending_save.borrow_mut();
        if p.as_ref().is_some_and(|x| x.token == tok) { p.take() } else { None }
    }
    fn accept_response(&self, sens: bool) -> Result<Option<ResponseId>, ToolkitError> {
        let d = &self.0.dialog;
        let mut cands: Vec<_> = d.get_action_area().show_all_children()?.iter()
            .filter_map(|c| { let w = c.widget_state(); d.get_response_for_widget(&w).map(|id| (id, w)) }).collect();
        for r in ACCEPT_RESPONSES { if let Some(o) = d.get_widget_for_response(r) { cands.push((r, o.widget_state())); } }
        Ok(cands.into_iter().find(|(r, w)| ACCEPT_RESPONSES.contains(r) && (!sens || w.is_sensitive())).map(|(r, _)| r))
    }
    fn activate_accept(&self) -> Result<(), ToolkitError> {
        if self.window().activate_default() { return Ok(()); }
        if let Some(r) = self.accept_response(true)? { self.0.dialog.response(r)?; }
        Ok(())
    }
    fn prepare_on_map(&self) -> Result<(), ToolkitError> {
        if let Some(r) = self.accept_response(true)? { self.0.dialog.set_default_response(r)?; }
        let ch = self.chooser();
        let home = {
            let st = ch.0.state.borrow();
            if st.operation_mode != OpMode::Browse || st.folder.is_some() || st.pending.is_some() { return Ok(()); }
            st.desktop.home()
        };
        ch.show_folder(home)?; Ok(())
    }
    fn defer_save(&self, resp: ResponseId) -> Result<bool, ToolkitError> {
        if self.0.bypass.take() == Some(resp) { return Ok(false); }
        if !ACCEPT_RESPONSES.contains(&resp) { self.cancel_save(); return Ok(false); }
        let ch = &self.0.chooser;
        match ch.get_action() {
            FileChooserAction::Open => {
                let files = ch.get_files()?;
                let [single] = &files[..] else { return Ok(files.is_empty()); };
                let is_dir = ch.visible_files()?.iter().any(|f| f.location == *single && f.directory);
                if is_dir { ch.set_current_folder_file(single)?; }
                Ok(is_dir)
            }
            FileChooserAction::SelectFolder | FileChooserAction::Save => Ok(ch.get_file()?.is_none()),
            FileChooserAction::CreateFolder => {
                if self.0.pending_save.borrow().is_some() { return Ok(true); }
                let Some(file) = ch.get_file()? else { return Ok(true); };
                let path = file.path.clone();
                let fut = spawn_worker(move || match std::fs::symlink_metadata(&path) {
                    Ok(m) => Ok(Some(m.is_dir())),
                    Err(e) if e.kind() == io::ErrorKind::NotFound => std::fs::create_dir(&path).map(|()| None).map_err(|e| io_err(&path, e)),
                    Err(e) => Err(io_err(&path, e)),
                })?;
                let tok = OwnerId::new();
                self.0.pending_save.replace(Some(SaveReq { token: tok, file: file.clone(), response: resp, rev: self.0.dialog.model().response_revision(), task: None }));
                let w = Rc::downgrade(&self.0);
                let task = ch.0.0.context.spawn_local(async move {
                    let created = fut.await;
                    let Some(i) = w.upgrade() else { return; };
                    let o = Self(i.clone());
                    let _ = match created {
                        Ok(None) => o.complete_save(tok),
                        Ok(Some(true)) => { o.take_save(tok); i.chooser.set_current_folder_file(&file).map(drop) }
                        Ok(Some(false)) => { o.take_save(tok); i.chooser.error_message(FOLDER_OVER_FILE_ERROR, &io::Error::from(io::ErrorKind::AlreadyExists).to_string()) }
                        Err(e) => { o.take_save(tok); i.chooser.error_message("The folder could not be created", &e.to_string()) }
                    };
                });
                if let Some(p) = self.0.pending_save.borrow_mut().as_mut() { p.task = Some(task); }
                Ok(true)
            }
        }
    }
    fn complete_save(&self, tok: OwnerId) -> Result<(), ToolkitError> {
        let p = self.take_save(tok).ok_or_else(|| err_m(ErrorKind::Stale, "file chooser: stale"))?;
        self.window().widget().ensure_live()?;
        if self.0.chooser.get_file()?.as_ref() != Some(&p.file) { return Err(err_m(ErrorKind::Stale, "file chooser: stale")); }
        self.0.bypass.set(Some(p.response));
        let r = self.0.dialog.response_if_revision(p.response, p.rev);
        self.0.bypass.set(None);
        Ok(r?)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileChooserNativeProperty { AcceptLabel, CancelLabel }
#[derive(Clone, Debug)]
pub struct FileChooserNativeNotification { pub property: FileChooserNativeProperty }
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileChooserNativeMode { Fallback, Portal }

struct NativePortal { cancelled: Arc<AtomicBool>, grab: Option<(WindowGroup, Window)> }
impl Drop for NativePortal {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Release);
        if let Some((g, w)) = self.grab.take() { g.remove_grab(&w.widget()); w.widget().destroy(); }
    }
}

struct NativeInner {
    native: NativeDialog, fallback: FileChooserDialog, accept_label: RefCell<Option<String>>,
    cancel_label: RefCell<Option<String>>, mode: Cell<FileChooserNativeMode>, portal: RefCell<Option<NativePortal>>,
    portal_files: RefCell<Vec<FileLocation>>, current_folder: RefCell<Option<FileLocation>>,
    current_file: RefCell<Option<FileLocation>>, current_name: RefCell<Option<String>>,
    response_hook: Cell<Option<HandlerId>>, preview_hook: Cell<Option<HandlerId>>,
    notify: Signal<FileChooserNativeNotification>, preview: Signal<Option<FileLocation>>,
    error: RefCell<Option<ToolkitError>>,
}
impl Drop for NativeInner {
    fn drop(&mut self) {
        drop(self.portal.get_mut().take());
        if let Some(h) = self.response_hook.take() { self.fallback.dialog().disconnect(h); }
        if let Some(h) = self.preview_hook.take() { self.fallback.chooser().disconnect(h); }
        let _ = self.native.destroy();
    }
}

struct NativeClass(Weak<NativeInner>);
impl NativeDialogClass for NativeClass {
    fn show(&self, _: &NativeDialog) -> Result<(), ToolkitError> {
        let o = FileChooserNative(self.0.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Dialog, ErrorKind::Stale, "dialog window: stale"))?);
        o.portal_show().and_then(|p| if p { Ok(()) } else { o.prepare_show() }).map_err(|e| {
            let msg = e.to_string(); o.0.error.replace(Some(e));
            ToolkitError::message(ErrorDomain::Dialog, ErrorKind::InvalidArgument, format!("dialog window: source: {msg:?}"))
        })
    }
    fn hide(&self, native: &NativeDialog) -> Result<(), ToolkitError> {
        if let Some(i) = self.0.upgrade() { if i.portal.borrow_mut().take().is_some() { return Ok(()); } }
        native.window().widget().set_visible(false)?; Ok(())
    }
}

#[derive(Clone)]
pub struct FileChooserNative(Rc<NativeInner>);
impl FileChooserNative {
    pub fn new(title: Option<&str>, parent: Option<&Window>, action: FileChooserAction, accept: Option<&str>, cancel: Option<&str>, ctx: MainContext, mime: FilterMimeDatabase) -> Result<Self, ToolkitError> {
        Self::with_fallback(FileChooserDialog::new(title, parent, action, ctx, mime, &NATIVE_BUTTONS)?, accept, cancel)
    }
    pub fn with_desktop(title: Option<&str>, parent: Option<&Window>, action: FileChooserAction, ctx: MainContext, mime: FilterMimeDatabase, desktop: FileChooserDesktopSettings) -> Result<Self, ToolkitError> {
        Self::with_fallback(FileChooserDialog::with_desktop(title, parent, action, ctx, mime, &NATIVE_BUTTONS, desktop)?, None, None)
    }
    fn with_fallback(fallback: FileChooserDialog, accept: Option<&str>, cancel: Option<&str>) -> Result<Self, ToolkitError> {
        fallback.dialog().set_default_response(ResponseId::ACCEPT)?;
        let owner = Self(Rc::new_cyclic(|weak| NativeInner {
            native: NativeDialog::with_class(fallback.window(), Rc::new(NativeClass(weak.clone()))),
            fallback, accept_label: RefCell::new(accept.map(str::to_owned)), cancel_label: RefCell::new(cancel.map(str::to_owned)),
            mode: Cell::new(FileChooserNativeMode::Fallback), portal: RefCell::new(None), portal_files: RefCell::new(Vec::new()),
            current_folder: RefCell::new(None), current_file: RefCell::new(None), current_name: RefCell::new(None),
            response_hook: Cell::new(None), preview_hook: Cell::new(None), notify: Signal::new(),
            preview: Signal::new(), error: RefCell::new(None),
        }));
        let (w1, w2) = (Rc::downgrade(&owner.0), Rc::downgrade(&owner.0));
        owner.0.response_hook.set(Some(owner.0.fallback.dialog().connect_response(move |(_, r)| {
            if let Some(i) = w1.upgrade() { if i.native.get_visible() { if let Err(e) = i.native.response(*r) { i.error.replace(Some(e.into())); } } }
        })));
        owner.0.preview_hook.set(Some(owner.chooser().connect_update_preview(move |p| {
            if let Some(i) = w2.upgrade() { if i.native.get_visible() { i.preview.emit(p); } }
        })));
        owner.0.fallback.window().widget().connect_specific_event(WidgetEventKind::Delete, |_| true)?;
        Ok(owner)
    }
    pub fn native_dialog(&self) -> NativeDialog { self.0.native.clone() }
    pub fn fallback_dialog(&self) -> FileChooserDialog { self.0.fallback.clone() }
    pub fn chooser(&self) -> FileChooser { self.0.fallback.chooser() }
    pub fn get_mode(&self) -> FileChooserNativeMode { self.0.mode.get() }
    pub fn show(&self) -> Result<(), ToolkitError> { Ok(self.0.native.show()?) }
    pub fn hide(&self) -> Result<(), ToolkitError> { Ok(self.0.native.hide()?) }
    pub fn destroy(&self) -> Result<(), ToolkitError> { Ok(self.0.native.destroy()?) }
    pub fn take_error(&self) -> Option<ToolkitError> { self.0.error.borrow_mut().take() }
    fn set_lbl(&self, p: FileChooserNativeProperty, v: Option<&str>) {
        if self.0.fallback.window().widget().is_destroyed() { return; }
        match p { FileChooserNativeProperty::AcceptLabel => &self.0.accept_label, FileChooserNativeProperty::CancelLabel => &self.0.cancel_label }.replace(v.map(str::to_owned));
        self.0.notify.emit(&FileChooserNativeNotification { property: p });
    }
    pub fn set_accept_label(&self, v: Option<&str>) { self.set_lbl(FileChooserNativeProperty::AcceptLabel, v); }
    pub fn set_cancel_label(&self, v: Option<&str>) { self.set_lbl(FileChooserNativeProperty::CancelLabel, v); }
    pub fn property(&self, name: &str) -> Option<Option<String>> {
        match name { "accept-label" => Some(self.0.accept_label.borrow().clone()), "cancel-label" => Some(self.0.cancel_label.borrow().clone()), _ => None }
    }
    pub fn set_property(&self, name: &str, v: Option<&str>) -> Result<(), ToolkitError> {
        match name { "accept-label" => self.set_accept_label(v), "cancel-label" => self.set_cancel_label(v), _ => return Err(err_m(ErrorKind::InvalidArgument, "file chooser: invalid value")) }
        Ok(())
    }
    fn get_files(&self) -> Result<Vec<FileLocation>, ToolkitError> {
        match self.0.mode.get() { FileChooserNativeMode::Portal => Ok(self.0.portal_files.borrow().clone()), FileChooserNativeMode::Fallback => self.chooser().get_files() }
    }
    pub fn get_file(&self) -> Result<Option<FileLocation>, ToolkitError> { Ok(self.get_files()?.into_iter().next()) }
    pub fn get_filename(&self) -> Result<Option<PathBuf>, ToolkitError> { Ok(self.get_file()?.map(|f| f.path)) }
    pub fn get_uri(&self) -> Result<Option<String>, ToolkitError> { Ok(self.get_file()?.map(|f| f.uri)) }
    pub fn get_uris(&self) -> Result<Vec<String>, ToolkitError> { Ok(self.get_files()?.into_iter().map(|f| f.uri).collect()) }
    pub fn set_current_folder(&self, f: &Path) -> Result<TaskId, ToolkitError> {
        let loc = FileLocation::from_path(f)?;
        let t = self.chooser().set_current_folder_file(&loc)?;
        self.0.current_folder.replace(Some(loc)); self.0.current_file.replace(None);
        Ok(t)
    }

    fn portal_show(&self) -> Result<bool, ToolkitError> {
        let ch = self.chooser();
        let (method, dir) = match ch.get_action() {
            FileChooserAction::Open => ("OpenFile", false), FileChooserAction::Save => ("SaveFile", false),
            FileChooserAction::SelectFolder => ("OpenFile", true), FileChooserAction::CreateFolder => return Ok(false),
        };
        if !(Path::new("/.flatpak-info").exists() || std::env::var_os("SNAP").is_some() || std::env::var("GTK_USE_PORTAL").is_ok_and(|v| v.starts_with('1'))) {
            return Ok(false);
        }
        let nat = &self.0.native;
        let parent = nat.get_transient_for().filter(|p| p.widget().is_visible()).and_then(|p| p.widget().get_window())
            .and_then(|w| UriParent::x11(&w).ok()).map(|p| p.as_str().to_owned()).unwrap_or_default();
        let mut opts = vec![
            portal_option("multiple", BusValue::Bool(ch.get_select_multiple())),
            portal_option("directory", BusValue::Bool(dir)), portal_option("modal", BusValue::Bool(nat.get_modal())),
        ];
        if let Some(l) = self.0.accept_label.borrow().clone() { opts.push(portal_option("accept_label", BusValue::String(l))); }
        let filters: Vec<BusValue> = ch.list_filters().iter().filter_map(filter_to_bus).collect();
        if !filters.is_empty() { opts.push(portal_option("filters", BusValue::Array { element_signature: "(sa(us))".into(), values: filters })); }
        if let Some(f) = ch.get_filter().as_ref().and_then(filter_to_bus) { opts.push(portal_option("current_filter", f)); }
        if let Some(n) = self.0.current_name.borrow().clone() { opts.push(portal_option("current_name", BusValue::String(n))); }
        for (k, f) in [("current_folder", self.0.current_folder.borrow().clone()), ("current_file", self.0.current_file.borrow().clone())] {
            if let Some(mut b) = f.as_ref().and_then(|f| path_bytes(f.path()).ok()) { b.push(0); opts.push(portal_option(k, BusValue::ByteArray(b))); }
        }
        let call = PortalCall {
            interface: "org.freedesktop.portal.FileChooser", method, minimum_version: if dir { 3 } else { 1 },
            arguments: vec![BusValue::String(parent), BusValue::String(nat.get_title().map(|t| t.to_string()).unwrap_or_default())],
            options: opts, timeout: None, await_response: true,
        };
        let cancelled = Arc::new(AtomicBool::new(false));
        let wf = cancelled.clone();
        let fut = spawn_worker(move || portal_request(call, &wf))?;
        let grab = if nat.get_modal() {
            let own = nat.get_transient_for().unwrap_or_else(|| self.0.fallback.window());
            let inv = Window::with_type_environment(WindowType::Popup, &own.environment()).map_err(win_err)?;
            let g = own.get_group(); g.add_window(&inv).map_err(comp_err)?; g.add_grab(&OwnedWidget::new(inv.clone())).map_err(comp_err)?;
            Some((g, inv))
        } else { None };
        self.0.mode.set(FileChooserNativeMode::Portal);
        self.0.portal.replace(Some(NativePortal { cancelled: cancelled.clone(), grab }));
        let w = Rc::downgrade(&self.0);
        ch.0.context.spawn_local(async move {
            let out = fut.await;
            let Some(i) = w.upgrade() else { return; };
            if !i.portal.borrow().as_ref().is_some_and(|p| Arc::ptr_eq(&p.cancelled, &cancelled)) { return; }
            let n = Self(i);
            if let Err(e) = n.portal_finished(out) { n.0.error.replace(Some(e)); }
        });
        Ok(true)
    }

    fn portal_finished(&self, out: PortalOutcome) -> Result<(), ToolkitError> {
        drop(self.0.portal.borrow_mut().take());
        let (code, res) = match out {
            PortalOutcome::Unavailable(_) => { self.0.mode.set(FileChooserNativeMode::Fallback); return self.prepare_show(); }
            PortalOutcome::Failed(_) => { if self.0.native.get_visible() { self.0.native.response(ResponseId::DELETE_EVENT)?; } return Ok(()); }
            PortalOutcome::Response(c, r) => (c, r),
        };
        let resp = match code { 0 => ResponseId::ACCEPT, 1 => ResponseId::CANCEL, _ => ResponseId::DELETE_EVENT };
        let ch = self.chooser();
        let mut files = Vec::new();
        for (k, v) in &res {
            match (k.as_str(), v) {
                ("uris", BusValue::Array { values, .. }) => files.extend(values.iter().filter_map(|u| match u { BusValue::String(s) => FileLocation::from_uri(s).ok(), _ => None })),
                ("current_filter", v) => if let Some(ret) = bus_to_filter(v) {
                    let listed = ch.list_filters().into_iter().find(|f| f.get_name() == ret.get_name());
                    let _ = ch.set_filter(Some(listed.as_ref().unwrap_or(&ret)));
                },
                _ => {}
            }
        }
        self.0.portal_files.replace(files);
        Ok(self.0.native.response(resp)?)
    }

    fn prepare_show(&self) -> Result<(), ToolkitError> {
        let win = self.0.fallback.window(); win.widget().ensure_live()?;
        let accept = self.0.accept_label.borrow().clone().unwrap_or_else(|| match self.chooser().get_action() { FileChooserAction::Save => "_Save", _ => "_Open" }.into());
        let cancel = self.0.cancel_label.borrow().clone().unwrap_or_else(|| "_Cancel".into());
        for (r, l) in [(ResponseId::ACCEPT, accept), (ResponseId::CANCEL, cancel)] {
            let o = self.0.fallback.dialog().get_widget_for_response(r).ok_or_else(|| err_m(ErrorKind::Stale, "file chooser: stale"))?;
            o.downcast_ref::<Button>().ok_or_else(|| err_m(ErrorKind::InvalidArgument, "file chooser: invalid value"))?.set_label(l)?;
        }
        win.set_modal(self.0.native.get_modal()).map_err(win_err)?;
        win.widget().set_visible(true)?; Ok(())
    }

    crate::signal_methods! {
        pub connect connect_notify(&FileChooserNativeNotification) => [0.notify];
        pub connect connect_update_preview(&Option<FileLocation>) => [0.preview];
    }
    pub fn disconnect(&self, h: HandlerId) -> bool { self.0.notify.disconnect(h) || self.0.preview.disconnect(h) }
}

fn filter_to_bus(f: &FileFilter) -> Option<BusValue> {
    let v = f.to_gvariant().ok()?;
    let rules = v.rules.into_iter().map(|r| BusValue::Struct(vec![BusValue::U32(r.kind), BusValue::String(r.value)])).collect();
    Some(BusValue::Struct(vec![BusValue::String(v.name), BusValue::Array { element_signature: "(us)".into(), values: rules }]))
}
fn bus_to_filter(v: &BusValue) -> Option<FileFilter> {
    let BusValue::Struct(fs) = v else { return None; };
    let [BusValue::String(name), BusValue::Array { values, .. }] = fs.as_slice() else { return None; };
    let rules = values.iter().filter_map(|r| match r {
        BusValue::Struct(ps) => match ps.as_slice() { [BusValue::U32(k), BusValue::String(s)] => Some(FileFilterVariantRule { kind: *k, value: s.clone() }), _ => None },
        _ => None,
    }).collect();
    Some(FileFilter::new_from_gvariant(&FileFilterVariant { name: name.clone(), rules }))
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FileChooserButtonProperty { Dialog, Title, WidthChars }
#[derive(Clone)]
pub enum FileChooserButtonValue { Dialog(FileChooserDialog), Title(Option<String>), WidthChars(i32) }
#[derive(Clone)]
pub struct FileChooserButtonNotification { pub property: FileChooserButtonProperty, pub value: FileChooserButtonValue }
#[derive(Clone, Debug)]
pub struct FileChooserButtonSelection { pub file: Option<FileLocation> }
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FolderComboTarget { Folder(FileLocation), Volume(DesktopVolume), Separator, Empty, Other }

#[doc(hidden)]
pub struct FileChooserButtonInner {
    root: WidgetBox, button: Button, image: Image, label: Label, combo: ComboBox,
    combo_store: RefCell<Option<ColumnListStore>>, combo_targets: RefCell<Vec<FolderComboTarget>>,
    current_folder: RefCell<Option<FileLocation>>, syncing_combo: Cell<bool>,
    combo_handler: Cell<Option<HandlerId>>, popup_shown_handler: Cell<Option<HandlerId>>,
    action_handler: Cell<Option<HandlerId>>, dialog: FileChooserDialog, open: Cell<bool>,
    selected: RefCell<Option<FileLocation>>, pending: RefCell<Option<FileLocation>>, width_chars: Cell<i32>,
    file_set: Signal<FileChooserButtonSelection>, notify: Signal<FileChooserButtonNotification>,
    clicked: Cell<Option<HandlerId>>, response: Cell<Option<HandlerId>>, selection: Cell<Option<HandlerId>>,
    places_handler: Cell<Option<HandlerId>>,
}
impl Drop for FileChooserButtonInner {
    fn drop(&mut self) {
        if let Some(h) = self.clicked.take() { self.button.disconnect_clicked(h); }
        if let Some(h) = self.response.take() { self.dialog.0.dialog.disconnect(h); }
        if let Some(h) = self.selection.take() { self.dialog.chooser().disconnect(h); }
        if let Some(h) = self.action_handler.take() { self.dialog.chooser().disconnect(h); }
        if let Some(h) = self.combo_handler.take() { self.combo.disconnect_changed(h); }
        if let Some(h) = self.popup_shown_handler.take() { self.combo.disconnect_property_changed(h); }
        if let Some(h) = self.places_handler.take() { self.dialog.chooser().0.places_changed.disconnect(h); }
    }
}

#[derive(Clone)]
pub struct FileChooserButton(Rc<FileChooserButtonInner>);
crate::impl_rc_handle!(FileChooserButton => FileChooserButtonInner);
pub type WeakFileChooserButton = crate::handle::WeakHandle<FileChooserButton>;
impl WidgetObject for FileChooserButton {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.0.root.show_all_children() }
}

impl FileChooserButton {
    pub fn new(title: Option<&str>, action: FileChooserAction, ctx: MainContext, mime: FilterMimeDatabase) -> Result<Self, ToolkitError> {
        if is_saving(action) { return Err(err_m(ErrorKind::Io, "file chooser: wrong action")); }
        let dialog = FileChooserDialog::new(Some(title.unwrap_or("Select a File")), None, action, ctx, mime, &NATIVE_BUTTONS)?;
        dialog.dialog().set_default_response(ResponseId::ACCEPT)?;
        let root = WidgetBox::new(BoxOrientation::Horizontal, 0);
        root.widget().set_constructed_type("GtkFileChooserButton", "filechooserbutton");
        let button = Button::new("");
        let content = WidgetBox::new(BoxOrientation::Horizontal, 4);
        let (image, label, open_icon) = (Image::new(), Label::new("(None)"), Image::new());
        label.set_ellipsize(TextEllipsizeMode::Middle)?; label.set_xalign(0.0);
        open_icon.set_from_icon_name(Some("document-open-symbolic"), IconSize::BUTTON).map_err(comp_err)?;
        pack_visible(&content, &[(OwnedWidget::new(image.clone()), false), (OwnedWidget::new(label.clone()), true), (OwnedWidget::new(open_icon), false)])?;
        content.widget().set_visible(true)?;
        button.set_child(Some(&OwnedWidget::new(content)))?;
        let combo = ComboBox::new().map_err(comp_err)?;
        let (ic, nm) = (CellRendererPixbuf::new().renderer(), CellRendererText::new().renderer());
        nm.set_property("ellipsize", CellValue::I32(3)).map_err(comp_err)?;
        combo.cell_layout().pack_start(&ic, false).map_err(comp_err)?; combo.cell_layout().add_attribute(&ic, "icon-name", 0).map_err(comp_err)?;
        combo.cell_layout().pack_start(&nm, true).map_err(comp_err)?; combo.cell_layout().add_attribute(&nm, "text", 1).map_err(comp_err)?;
        combo.set_row_separator_func(Some(Rc::new(|m: &ColumnModel, it: &ColumnIter| matches!(m.get_value(it, 2), Ok(ColumnValue::Bool(true)))))).map_err(comp_err)?;
        root.pack_start(OwnedWidget::new(button.clone()), true, true, 0)?;
        root.pack_start(OwnedWidget::new(combo.clone()), true, true, 0)?;
        dialog.window().widget().connect_specific_event(WidgetEventKind::Delete, |_| true)?;
        let owner = Self(Rc::new(FileChooserButtonInner {
            root, button, image, label, combo, combo_store: RefCell::new(None), combo_targets: RefCell::new(Vec::new()),
            current_folder: RefCell::new(None), syncing_combo: Cell::new(false), combo_handler: Cell::new(None),
            popup_shown_handler: Cell::new(None), action_handler: Cell::new(None), dialog, open: Cell::new(false),
            selected: RefCell::new(None), pending: RefCell::new(None), width_chars: Cell::new(-1),
            file_set: Signal::new(), notify: Signal::new(), clicked: Cell::new(None), response: Cell::new(None),
            selection: Cell::new(None), places_handler: Cell::new(None),
        }));
        let (w1, w2, w3, w4, w5, w6, w7, w8) = (owner.downgrade(), owner.downgrade(), owner.downgrade(), owner.downgrade(), owner.downgrade(), owner.downgrade(), owner.downgrade(), owner.downgrade());
        owner.0.clicked.set(Some(owner.0.button.connect_clicked(move |_| { if let Some(o) = w1.upgrade() { let _ = o.open(); } })?));
        owner.0.response.set(Some(owner.0.dialog.0.dialog.connect_response(move |(_, r)| { if let Some(o) = w2.upgrade() { let _ = o.respond(*r); } })));
        owner.0.selection.set(Some(owner.0.dialog.chooser().connect_selection_changed(move |_| {
            let Some(o) = w3.upgrade() else { return; };
            let Some(p) = o.0.pending.borrow().clone().filter(|_| !o.0.open.get()) else { return; };
            if o.0.dialog.chooser().get_file().ok().flatten() == Some(p.clone()) { o.0.pending.replace(None); let _ = o.commit_file(Some(p), false); }
        })));
        owner.0.combo_handler.set(Some(owner.0.combo.connect_changed(move |_| { if let Some(o) = w4.upgrade().filter(|o| !o.0.syncing_combo.get()) { let _ = o.combo_changed(); } })));
        owner.0.popup_shown_handler.set(Some(owner.0.combo.connect_property_changed(move |c| {
            if c.property == ComboProperty::PopupShown { if let Some(o) = w5.upgrade() { let _ = o.popup_shown_changed(); } }
        })));
        owner.0.action_handler.set(Some(owner.0.dialog.chooser().connect_property_notify(move |ev| {
            if ev.property == FileChooserProperty::Action { if let Some(o) = w6.upgrade() { let _ = o.sync_action(); } }
        })));
        owner.0.places_handler.set(Some(owner.0.dialog.chooser().0.places_changed.connect(move |_| { if let Some(o) = w7.upgrade() { let _ = o.rebuild_folder_combo(); } })));
        owner.widget().connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(o)) = (c, w8.upgrade()) { o.0.file_set.disconnect_all(); o.0.notify.disconnect_all(); o.0.dialog.window().widget().destroy(); }
        })?;
        owner.sync_action()?;
        if let Some(f) = owner.0.dialog.chooser().get_file()? { owner.commit_file(Some(f), false)?; }
        owner.rebuild_folder_combo()?;
        Ok(owner)
    }

    pub fn widget(&self) -> WidgetState { self.0.root.widget() }
    pub fn button(&self) -> Button { self.0.button.clone() }
    pub fn folder_combo(&self) -> ComboBox { self.0.combo.clone() }
    pub fn dialog(&self) -> FileChooserDialog { self.0.dialog.clone() }
    pub fn downgrade(&self) -> WeakFileChooserButton { crate::handle::RcHandle::downgrade(self) }
    pub fn get_file(&self) -> Option<FileLocation> { self.0.selected.borrow().clone() }
    pub fn get_title(&self) -> Option<String> { self.0.dialog.window().title().map(|t| t.to_string()) }
    pub fn get_focus_on_click(&self) -> bool { self.0.button.widget().focus_on_click() }

    pub fn set_title(&self, title: &str) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        self.0.dialog.window().set_title(Some(title)).map_err(win_err)?;
        self.0.notify.emit(&FileChooserButtonNotification { property: FileChooserButtonProperty::Title, value: FileChooserButtonValue::Title(Some(title.into())) });
        Ok(())
    }
    pub fn set_width_chars(&self, width: i32) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        self.0.width_chars.set(width); self.0.label.set_width_chars(width.max(-1)); self.widget().queue_resize()?;
        self.0.notify.emit(&FileChooserButtonNotification { property: FileChooserButtonProperty::WidthChars, value: FileChooserButtonValue::WidthChars(width) });
        Ok(())
    }
    pub fn set_focus_on_click(&self, focus: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.get_focus_on_click() == focus { return Ok(()); }
        self.0.button.set_focus_on_click(focus)?; self.widget().notify_property("focus-on-click"); Ok(())
    }
    pub fn set_property(&self, v: FileChooserButtonValue) -> Result<(), ToolkitError> {
        match v {
            FileChooserButtonValue::Dialog(_) => Err(err_m(ErrorKind::InvalidArgument, "file chooser: construct only")),
            FileChooserButtonValue::Title(Some(t)) => self.set_title(&t),
            FileChooserButtonValue::Title(None) => Err(err_m(ErrorKind::InvalidArgument, "file chooser: invalid value")),
            FileChooserButtonValue::WidthChars(w) => self.set_width_chars(w),
        }
    }
    pub fn property(&self, p: FileChooserButtonProperty) -> Result<FileChooserButtonValue, ToolkitError> {
        self.widget().ensure_live()?;
        match p {
            FileChooserButtonProperty::Dialog => Err(err_m(ErrorKind::InvalidArgument, "file chooser: construct only")),
            FileChooserButtonProperty::Title => Ok(FileChooserButtonValue::Title(self.get_title())),
            FileChooserButtonProperty::WidthChars => Ok(FileChooserButtonValue::WidthChars(self.0.width_chars.get())),
        }
    }

    fn sync_action(&self) -> Result<(), ToolkitError> {
        let f = self.0.dialog.chooser().get_action() == FileChooserAction::SelectFolder;
        self.0.button.widget().set_visible(!f)?; self.0.combo.widget().set_visible(f)?;
        self.rebuild_folder_combo()
    }
    fn folder_icon(places: &DesktopPlaces, p: &Path) -> String {
        if places.home.as_deref() == Some(p) { return "user-home".into(); }
        places.user_directories.iter().find(|(_, c)| c == p)
            .map_or_else(|| "folder".into(), |(k, _)| k.icon_name().strip_suffix("-symbolic").unwrap_or(k.icon_name()).into())
    }
    fn rebuild_folder_combo(&self) -> Result<(), ToolkitError> {
        let desk = self.0.dialog.chooser().0.state.borrow().desktop.clone();
        let places = &desk.places;
        let is_dir = |f: &FileLocation| std::fs::metadata(f.path()).is_ok_and(|m| m.is_dir());
        let mut rows: Vec<(Option<String>, String, FolderComboTarget)> = Vec::new();
        let home = desk.home();
        if let Some(h) = home.clone().filter(is_dir) { rows.push((Some(Self::folder_icon(places, h.path())), file_label(&h), FolderComboTarget::Folder(h))); }
        if let Some(d) = desk.desktop().filter(|f| Some(f) != home.as_ref() && is_dir(f)) { rows.push((Some("user-desktop".into()), "Desktop".into(), FolderComboTarget::Folder(d))); }
        for m in &places.mounts {
            if let Ok(f) = FileLocation::from_path(&m.path) {
                rows.push((Some(m.icon_name.strip_suffix("-symbolic").unwrap_or(m.icon_name).into()), m.name.clone(), FolderComboTarget::Folder(f)));
            }
        }
        for v in &places.volumes {
            rows.push((Some(v.icon_name.strip_suffix("-symbolic").unwrap_or(&v.icon_name).into()), v.name.clone(), FolderComboTarget::Volume(v.clone())));
        }
        if !places.bookmarks.is_empty() { rows.push((None, String::new(), FolderComboTarget::Separator)); }
        for (f, lbl) in desk.bookmarks().into_iter().filter(|(f, _)| is_dir(f)) {
            rows.push((Some(Self::folder_icon(places, f.path())), lbl.unwrap_or_else(|| file_label(&f)), FolderComboTarget::Folder(f)));
        }
        let sel = self.get_file();
        let mut active = sel.as_ref().and_then(|f| { let t = FolderComboTarget::Folder(f.clone()); rows.iter().position(|(_, _, r)| *r == t) });
        if active.is_none() { if let Some(f) = &sel { self.0.current_folder.replace(Some(f.clone())); } }
        if let Some(f) = self.0.current_folder.borrow().clone() {
            rows.push((None, String::new(), FolderComboTarget::Separator));
            let name = PlaceLocation::from_uri(f.uri()).ok().and_then(|l| places.bookmark_label(&l).map(str::to_owned)).unwrap_or_else(|| file_label(&f));
            rows.push((Some(Self::folder_icon(places, f.path())), name, FolderComboTarget::Folder(f)));
            if active.is_none() && sel.is_some() { active = Some(rows.len() - 1); }
        }
        rows.push((None, String::new(), FolderComboTarget::Separator));
        rows.push((None, "Other…".into(), FolderComboTarget::Other));
        if sel.is_none() && !self.0.combo.get_popup_shown() { rows.push((None, "(None)".into(), FolderComboTarget::Empty)); active = Some(rows.len() - 1); }
        let store = ColumnListStore::new(&[ColumnType::String, ColumnType::String, ColumnType::Bool]).map_err(comp_err)?;
        for (ic, nm, t) in &rows {
            store.insert_with_values(-1, &[(0, ColumnValue::String(ic.clone())), (1, ColumnValue::String(Some(nm.clone()))), (2, ColumnValue::Bool(*t == FolderComboTarget::Separator))]).map_err(comp_err)?;
        }
        self.0.syncing_combo.set(true);
        let r = self.0.combo.set_model(Some(store.model().clone())).and_then(|()| self.0.combo.set_active(active));
        self.0.syncing_combo.set(false);
        self.0.combo_store.replace(Some(store));
        self.0.combo_targets.replace(rows.into_iter().map(|(_, _, t)| t).collect());
        r.map_err(comp_err)
    }
    fn popup_shown_changed(&self) -> Result<(), ToolkitError> {
        if !self.0.combo.get_popup_shown() { return self.rebuild_folder_combo(); }
        let idx = { let ts = self.0.combo_targets.borrow(); if ts.last() == Some(&FolderComboTarget::Empty) { ts.len() - 1 } else { return Ok(()); } };
        let Some(store) = self.0.combo_store.borrow().clone() else { return Ok(()); };
        let mut it = ColumnIter::invalid();
        if !store.model().iter_nth_child(&mut it, None, idx).map_err(comp_err)? { return Ok(()); }
        self.0.syncing_combo.set(true); let r = store.remove(&mut it); self.0.syncing_combo.set(false);
        r.map_err(comp_err)?;
        self.0.combo_targets.borrow_mut().pop(); Ok(())
    }
    fn combo_changed(&self) -> Result<(), ToolkitError> {
        let tgt = self.0.combo.get_active().map_err(comp_err)?.and_then(|i| self.0.combo_targets.borrow().get(i).cloned());
        match tgt {
            Some(FolderComboTarget::Folder(f)) => {
                let ch = self.0.dialog.chooser(); ch.unselect_all()?; ch.set_current_folder_file(&f)?;
                self.commit_file(Some(f), true)?; self.rebuild_folder_combo()
            }
            Some(FolderComboTarget::Volume(v)) => {
                self.rebuild_folder_combo()?;
                let w = self.downgrade();
                self.0.dialog.chooser().mount_volume(v, move |ch, r| {
                    let Some(o) = w.upgrade() else { return Ok(()); };
                    ch.unselect_all()?; ch.set_current_folder_file(&r)?; o.commit_file(Some(r), true)?; o.rebuild_folder_combo()
                })
            }
            Some(FolderComboTarget::Other) => { self.rebuild_folder_combo()?; self.open() }
            _ => Ok(()),
        }
    }
    pub fn open(&self) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.0.pending.borrow().is_some() { return Err(err_m(ErrorKind::Busy, "file chooser: busy")); }
        if !self.0.open.replace(true) {
            let ch = self.0.dialog.chooser(); ch.unselect_all()?;
            if let Some(f) = self.get_file() { ch.select_file(&f)?; }
        }
        let win = self.0.dialog.window();
        if let Some(p) = self.widget().containing_window()? {
            win.set_transient_for(Some(&p)).map_err(win_err)?;
            win.inherit_modality(&p).map_err(|e| win_err(e.to_string()))?;
        }
        win.widget().show()?; Ok(())
    }
    fn respond(&self, resp: ResponseId) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if !self.0.open.get() { return Ok(()); }
        let file = if ACCEPT_RESPONSES.contains(&resp) {
            Some(self.0.dialog.chooser().get_file()?.ok_or_else(|| err_m(ErrorKind::NotFound, "file chooser: unknown file"))?)
        } else { None };
        self.0.open.set(false);
        let r = match file {
            Some(f) if self.0.selected.borrow().as_ref() == Some(&f) => { self.0.file_set.emit(&FileChooserButtonSelection { file: Some(f) }); Ok(()) }
            Some(f) => self.commit_file(Some(f), true),
            None => Ok(()),
        };
        if !self.0.open.get() { self.0.dialog.window().widget().hide()?; }
        r
    }
    fn commit_file(&self, file: Option<FileLocation>, user: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if *self.0.selected.borrow() == file { return Ok(()); }
        self.0.selected.replace(file.clone());
        let cap = file.as_ref().map(file_label).unwrap_or_else(|| "(None)".into());
        self.0.label.set_label(cap)?;
        let icon = file.as_ref().map(|f| {
            let ch = self.0.dialog.chooser();
            let mime = ch.0.mime.borrow().clone();
            ch.0.state.borrow().files.iter().find(|c| c.location == *f).map(|c| file_icon_name(c, &mime)).unwrap_or_else(|| {
                if std::fs::metadata(f.path()).is_ok_and(|m| m.is_dir()) { Self::folder_icon(&ch.0.state.borrow().desktop.places, f.path()) }
                else {
                    let ct = f.path().file_name().and_then(|n| mime.types_for_file_name(&n.to_string_lossy()).into_iter().next()).unwrap_or_else(|| "application/octet-stream".into());
                    mime.icon_names(&ct).into_iter().next().unwrap_or_default()
                }
            })
        });
        self.0.image.set_from_icon_name(icon.as_deref(), IconSize::MENU).map_err(comp_err)?;
        self.rebuild_folder_combo()?;
        if user { self.0.file_set.emit(&FileChooserButtonSelection { file }); }
        Ok(())
    }

    crate::signal_methods! {
        pub connect connect_file_set(&FileChooserButtonSelection) => [0.file_set];
        pub connect connect_property_notify(&FileChooserButtonNotification) => [0.notify];
    }
    pub fn disconnect(&self, h: HandlerId) -> bool { self.0.file_set.disconnect(h) || self.0.notify.disconnect(h) }
}

fn file_label(loc: &FileLocation) -> String {
    loc.path.file_name().map_or_else(|| loc.path.to_string_lossy().into_owned(), |n| n.to_string_lossy().into_owned())
}
fn search_key(t: &str) -> String {
    full_casefold(&normalize(t, NormalizationForm::Nfd).chars().filter(|c| !is_unicode_mark(*c)).collect::<String>())
}
fn search_words(q: &str) -> Vec<String> { search_key(q).split(' ').filter(|w| !w.is_empty()).map(str::to_owned).collect() }
fn search_matches(words: &[String], name: &str) -> bool { let k = search_key(name); words.iter().all(|w| k.contains(w.as_str())) }

fn crawl_search(root: &FileLocation, words: &[String], hidden: bool, cancelled: &AtomicBool, prov: Option<&dyn FileChooserMetadataProvider>, mime: &FilterMimeDatabase) -> Vec<FileChooserFile> {
    let (mut found, mut q) = (Vec::new(), VecDeque::from([root.path.clone()]));
    while let Some(fld) = q.pop_front() {
        if cancelled.load(Ordering::Acquire) { return Vec::new(); }
        let Ok(entries) = std::fs::read_dir(&fld) else { continue; };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if !hidden && name.starts_with('.') { continue; }
            let p = e.path();
            if std::fs::symlink_metadata(&p).is_ok_and(|m| m.is_dir()) { q.push_back(p.clone()); }
            if search_matches(words, &name) { if let Ok(f) = observe_entry(&p, name, prov, mime) { found.push(f); } }
        }
    }
    found
}

fn observe_entry(path: &Path, display_name: String, prov: Option<&dyn FileChooserMetadataProvider>, mime: &FilterMimeDatabase) -> Result<FileChooserFile, ToolkitError> {
    let m = std::fs::metadata(path).or_else(|_| std::fs::symlink_metadata(path)).map_err(|e| io_err(path, e))?;
    let mime_type = match prov {
        Some(p) => p.mime_type(path, &m).map_err(|msg| ToolkitError::message(ErrorDomain::Model, ErrorKind::InvalidArgument, format!("file chooser: metadata (path={:?}, message={msg:?})", path.to_path_buf())))?,
        None => mime.query_file_content_type(path).ok(),
    };
    Ok(FileChooserFile {
        location: FileLocation::from_path(path)?, directory: m.is_dir(), hidden: display_name.starts_with('.'),
        display_name, mime_type, size: Some(m.len()), modified: m.modified().ok(),
    })
}

fn read_listing(owner: OwnerId, request: u64, mut folder: FileLocation, prov: Option<&dyn FileChooserMetadataProvider>, mime: &FilterMimeDatabase, open_file: bool) -> Result<DirListing, ToolkitError> {
    let (mut failure, mut missing): (Option<(PathBuf, io::Error)>, Option<FileLocation>) = (None, None);
    let info = loop {
        match std::fs::metadata(&folder.path) {
            Ok(i) => break i,
            Err(e) => {
                let failed = folder.clone();
                let Some(parent) = failed.path.parent() else {
                    let (p, err) = failure.unwrap_or((failed.path, e));
                    return Err(io_err(&p, err));
                };
                folder = FileLocation::from_path(parent)?;
                missing.get_or_insert_with(|| failed.clone());
                failure.get_or_insert((failed.path, e));
            }
        }
    };
    let activate = if info.is_dir() { None }
    else if open_file && info.is_file() && missing.is_none() {
        let p = FileLocation::from_path(folder.path.parent().ok_or_else(|| err_m(ErrorKind::Io, "file chooser: wrong action"))?)?;
        Some(std::mem::replace(&mut folder, p))
    } else { return Err(err_m(ErrorKind::Io, "file chooser: wrong action")); };
    let mut files = Vec::new();
    for e in std::fs::read_dir(&folder.path).map_err(|e| io_err(&folder.path, e))? {
        let e = e.map_err(|e| io_err(&folder.path, e))?;
        files.push(observe_entry(&e.path(), e.file_name().to_string_lossy().into_owned(), prov, mime)?);
    }
    files.sort_by(|a, b| b.directory.cmp(&a.directory).then_with(|| a.display_name.cmp(&b.display_name)).then_with(|| a.location.path.cmp(&b.location.path)));
    Ok(DirListing { owner, request, folder, files, missing, activate })
}

fn sort_files(files: &mut [FileChooserFile], s: FileChooserViewSettings, home: Option<&FileLocation>) {
    files.sort_by(|a, b| {
        if s.sort_directories_first && a.directory != b.directory { return b.directory.cmp(&a.directory); }
        let by_name = || cmp_names(&a.display_name, &b.display_name);
        let ord = match s.sort_column {
            FileChooserSortColumn::Name => by_name(),
            FileChooserSortColumn::Location => location_text(a, home).cmp(&location_text(b, home)).then_with(by_name),
            FileChooserSortColumn::Size => a.size.cmp(&b.size).then_with(by_name),
            FileChooserSortColumn::Type => a.mime_type.cmp(&b.mime_type).then_with(by_name),
            FileChooserSortColumn::Modified => a.modified.cmp(&b.modified).then_with(by_name),
        };
        if s.sort_ascending { ord } else { ord.reverse() }
    });
}
fn cmp_names(a: &str, b: &str) -> std::cmp::Ordering {
    let (a, b) = (search_key(a), search_key(b));
    let (mut l, mut r) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (l.peek().copied(), r.peek().copied()) {
            (None, None) => return a.cmp(&b), (None, Some(_)) => return std::cmp::Ordering::Less,
            (Some(_), None) => return std::cmp::Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let take = |it: &mut std::iter::Peekable<std::str::Chars<'_>>| {
                    let mut s = String::new(); while let Some(d) = it.next_if(char::is_ascii_digit) { s.push(d); }
                    s.trim_start_matches('0').to_owned()
                };
                let (x, y) = (take(&mut l), take(&mut r));
                let ord = x.len().cmp(&y.len()).then_with(|| x.cmp(&y));
                if ord != std::cmp::Ordering::Equal { return ord; }
            }
            (Some(x), Some(y)) => { if x != y { return x.cmp(&y); } l.next(); r.next(); }
        }
    }
}
fn file_icon_name(f: &FileChooserFile, mime: &FilterMimeDatabase) -> String {
    if f.directory { return "folder".into(); }
    mime.icon_names(f.mime_type.as_deref().unwrap_or("application/octet-stream")).into_iter().next().unwrap_or_default()
}
fn type_text(f: &FileChooserFile, mime: &FilterMimeDatabase) -> String {
    if f.directory { return "Folder".into(); }
    let Some(ct) = f.mime_type.as_deref() else { return "Unknown".into(); };
    match mime.generic_icon_name(ct).as_str() {
        "application-x-executable" | "text-x-script" => "Program", "audio-x-generic" => "Audio",
        "font-x-generic" => "Font", "image-x-generic" => "Image", "package-x-generic" => "Archive",
        "text-html" => "Markup", "text-x-generic" | "text-x-generic-template" => "Text",
        "video-x-generic" => "Video", "x-office-address-book" => "Contacts", "x-office-calendar" => "Calendar",
        "x-office-document" => "Document", "x-office-presentation" => "Presentation",
        "x-office-spreadsheet" => "Spreadsheet", _ => "Unknown",
    }.into()
}
fn location_text(f: &FileChooserFile, home: Option<&FileLocation>) -> String {
    let Some(p) = f.location.path.parent() else { return String::new(); };
    match home.map(|h| p.strip_prefix(&h.path)) {
        Some(Ok(r)) if r.as_os_str().is_empty() => "Home".into(),
        Some(Ok(r)) => r.to_string_lossy().into_owned(),
        _ => p.to_string_lossy().into_owned(),
    }
}
pub(crate) fn format_size(sz: u64) -> String {
    if (sz as f64) < 1000.0 { return if sz == 1 { "1 byte".into() } else { format!("{sz} bytes") }; }
    let (mut v, mut u) = (sz as f64 / 1000.0, 0);
    while v >= 1000.0 && u + 1 < SIZE_UNITS.len() { v /= 1000.0; u += 1; }
    format!("{v:.1} {}", SIZE_UNITS[u])
}
fn unix_seconds(t: SystemTime) -> i64 {
    match t.duration_since(SystemTime::UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_secs()).unwrap_or(i64::MAX),
        Err(e) => -i64::try_from(e.duration().as_secs()).unwrap_or(i64::MAX),
    }
}
fn format_modified(sec: i64, now: i64, zone: &LocalZone, s: FileChooserViewSettings) -> String {
    let (loc, loc_now) = (sec + i64::from(zone.offset_at(sec)), now + i64::from(zone.offset_at(now)));
    let (day, today) = (loc.div_euclid(86_400), loc_now.div_euclid(86_400));
    let (y, mo, d) = civil_from_days(day);
    let sod = loc.rem_euclid(86_400);
    let (h, mi) = (sod / 3600, sod % 3600 / 60);
    let time = if s.clock_24h { format!("{h:02}:{mi:02}") } else {
        format!("{:>2}:{mi:02} {}", match h % 12 { 0 => 12, o => o }, if h < 12 { "AM" } else { "PM" })
    };
    let ago = today - day;
    let date = if ago < 1 { return time; }
    else if ago < 2 { "Yesterday".into() }
    else if ago < 7 { WEEKDAYS[day.rem_euclid(7) as usize].into() }
    else if civil_from_days(today).0 == y { format!("{d} {}", MONTHS[mo - 1]) }
    else { format!("{d} {} {y}", MONTHS[mo - 1]) };
    if s.date_with_time { format!("{date} {time}") } else { date }
}
fn civil_from_days(days: i64) -> (i64, usize, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, mo) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    (yoe + era * 400 + i64::from(mo <= 2), mo as usize, d)
}

struct LocalZone { transitions: Vec<(i64, i32)>, initial: i32 }
impl LocalZone {
    fn offset_at(&self, s: i64) -> i32 {
        match self.transitions.partition_point(|(at, _)| *at <= s) { 0 => self.initial, i => self.transitions[i - 1].1 }
    }
}
fn local_zone() -> Arc<LocalZone> {
    static ZONE: OnceLock<Arc<LocalZone>> = OnceLock::new();
    ZONE.get_or_init(|| {
        let utc = LocalZone { transitions: Vec::new(), initial: 0 };
        let path = match std::env::var("TZ") {
            Ok(n) if n.is_empty() || n.starts_with("UTC") => return Arc::new(utc),
            Ok(n) => { let n = n.trim_start_matches(':'); if n.starts_with('/') { PathBuf::from(n) } else { Path::new("/usr/share/zoneinfo").join(n) } }
            Err(_) => PathBuf::from("/etc/localtime"),
        };
        let mut bytes = Vec::new();
        let ok = std::fs::File::open(path).and_then(|f| { use io::Read; f.take(1 << 20).read_to_end(&mut bytes) }).is_ok();
        Arc::new(if ok { parse_tzif(&bytes).unwrap_or(utc) } else { utc })
    }).clone()
}
fn parse_tzif(b: &[u8]) -> Option<LocalZone> {
    let counts = |h: &[u8]| -> Option<[usize; 6]> {
        if h.get(..4)? != b"TZif" { return None; }
        let mut c = [0; 6];
        for (i, v) in c.iter_mut().enumerate() { *v = u32::from_be_bytes(h.get(20 + i * 4..24 + i * 4)?.try_into().ok()?) as usize; }
        Some(c)
    };
    let blen = |c: [usize; 6], tb: usize, lb: usize| c[3] * tb + c[3] + c[4] * 6 + c[5] + c[2] * lb + c[1] + c[0];
    let v1 = counts(b)?;
    let v1_len = blen(v1, 4, 8);
    let (st, c, tb) = if *b.get(4)? >= b'2' { (88 + v1_len, counts(b.get(44 + v1_len..)?)?, 8) } else { (44, v1, 4) };
    let data = b.get(st..st + blen(c, tb, 0))?;
    let (tc, tyc) = (c[3], c[4]);
    let (types_at, infos_at) = (tc * tb, tc * tb + tc);
    let off = |i: usize| -> Option<i32> { Some(i32::from_be_bytes(data.get(infos_at + i * 6..infos_at + i * 6 + 4)?.try_into().ok()?)) };
    let mut transitions = Vec::with_capacity(tc);
    for i in 0..tc {
        let raw = data.get(i * tb..(i + 1) * tb)?;
        let at = if tb == 8 { i64::from_be_bytes(raw.try_into().ok()?) } else { i64::from(i32::from_be_bytes(raw.try_into().ok()?)) };
        let k = usize::from(*data.get(types_at + i)?);
        if k >= tyc { return None; }
        transitions.push((at, off(k)?));
    }
    Some(LocalZone { transitions, initial: if tyc > 0 { off(0)? } else { 0 } })
}

pub(crate) fn encode_uri_path(bytes: &[u8]) -> Result<String, ToolkitError> {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    if bytes.contains(&0) { return Err(err_m(ErrorKind::Io, "file chooser: interior nul")); }
    let mut out = String::with_capacity(bytes.len() * 3);
    for &b in bytes {
        if b.is_ascii_alphanumeric() || b"/-._~:".contains(&b) { out.push(char::from(b)); }
        else { out.push('%'); out.push(char::from(HEX[usize::from(b >> 4)])); out.push(char::from(HEX[usize::from(b & 0x0f)])); }
    }
    Ok(out)
}
pub(crate) fn decode_uri_path(encoded: &str) -> Result<Vec<u8>, ToolkitError> {
    let (raw, mut out, mut i) = (encoded.as_bytes(), Vec::with_capacity(encoded.len()), 0);
    while i < raw.len() {
        let b = if raw[i] == b'%' {
            let h = raw.get(i + 1).and_then(|c| char::from(*c).to_digit(16));
            let l = raw.get(i + 2).and_then(|c| char::from(*c).to_digit(16));
            let Some((h, l)) = h.zip(l) else { return Err(err_m(ErrorKind::InvalidText, "file chooser: invalid uri")); };
            i += 3; ((h << 4) | l) as u8
        } else { i += 1; raw[i - 1] };
        if b == 0 { return Err(err_m(ErrorKind::Io, "file chooser: interior nul")); }
        out.push(b);
    }
    Ok(out)
}

#[cfg(windows)]
fn normalize_path(_: &Path) -> Result<PathBuf, ToolkitError> { Err(err_m(ErrorKind::Unsupported, "file chooser: unsupported encoding")) }
#[cfg(not(windows))]
fn normalize_path(p: &Path) -> Result<PathBuf, ToolkitError> { Ok(p.components().filter(|c| *c != Component::CurDir).collect()) }

#[cfg(unix)]
fn path_bytes(p: &Path) -> Result<Vec<u8>, ToolkitError> { use std::os::unix::ffi::OsStrExt; Ok(p.as_os_str().as_bytes().to_vec()) }
#[cfg(not(unix))]
fn path_bytes(p: &Path) -> Result<Vec<u8>, ToolkitError> { Ok(p.to_str().ok_or_else(|| err_m(ErrorKind::Unsupported, "file chooser: unsupported encoding"))?.as_bytes().to_vec()) }

#[cfg(unix)]
fn path_from_bytes(b: Vec<u8>) -> Result<PathBuf, ToolkitError> { use std::os::unix::ffi::OsStringExt; Ok(PathBuf::from(OsString::from_vec(b))) }
#[cfg(not(unix))]
fn path_from_bytes(b: Vec<u8>) -> Result<PathBuf, ToolkitError> {
    Ok(PathBuf::from(String::from_utf8(b).map_err(|_| err_m(ErrorKind::Unsupported, "file chooser: unsupported encoding"))?))
}

#[cfg(test)]
mod navigation_tests {
    use super::*;

    #[test]
    fn file_patterns_visibility_and_selection_stay_in_sync() {
        let chooser = FileChooserWidget::new(
            FileChooserAction::Open,
            MainContext::new(),
            FilterMimeDatabase::new(),
        ).unwrap().chooser();
        assert!(!chooser.get_select_multiple());
        chooser.set_select_multiple(true).unwrap();
        let items = ["lib.rs", "Cargo.toml", "LICENSE", ".secret.rs", ".config", "src"];
        chooser.0.state.borrow_mut().files = items.iter().map(|name| {
            FileChooserFile::from_observation(
                FileLocation::from_path(&std::env::temp_dir().join(name)).unwrap(),
                name,
                matches!(*name, ".config" | "src"),
                name.starts_with('.'),
                None,
            )
        }).collect();
        let all = chooser.add_pattern_filter("All files", "*.*").unwrap();
        let source = chooser.add_pattern_filter("Source", "*.rs; *.toml").unwrap();
        assert!(chooser.add_pattern_filter("Empty", "; ").is_err());
        chooser.select_all().unwrap();
        assert_eq!(chooser.get_filenames().unwrap().len(), 3);
        chooser.set_filter(Some(&source)).unwrap();
        assert_eq!(chooser.get_filenames().unwrap().len(), 2);
        chooser.0.show_hidden.set_active(true).unwrap();
        assert!(chooser.0.menu.hidden.is_active());
        assert_eq!(chooser.visible_files().unwrap().len(), 5);
        chooser.select_all().unwrap();
        assert_eq!(chooser.get_filenames().unwrap().len(), 3);
        chooser.set_show_hidden(false).unwrap();
        assert_eq!(chooser.get_filenames().unwrap().len(), 2);
        chooser.set_filter(Some(&all)).unwrap();
        chooser.set_action(FileChooserAction::SelectFolder).unwrap();
        assert_eq!(chooser.visible_files().unwrap().len(), 1);
        chooser.set_show_hidden(true).unwrap();
        assert_eq!(chooser.visible_files().unwrap().len(), 2);
        chooser.set_action(FileChooserAction::Save).unwrap();
        assert_eq!(chooser.tree_view().get_selection().get_mode(), selection_mode(false));
        assert!(chooser.set_select_multiple(true).is_err());
    }

    #[test]
    fn mapping_loads_home_once_unless_navigation_is_already_pending() {
        for action in [FileChooserAction::Open, FileChooserAction::SelectFolder] {
            let desktop = DesktopPlaces { home: Some(std::env::temp_dir()), ..Default::default() };
            let dialog = FileChooserDialog::with_desktop(
                Some("Choose"),
                None,
                action,
                MainContext::new(),
                FilterMimeDatabase::new(),
                &NATIVE_BUTTONS,
                FileChooserDesktopSettings::with_places(desktop),
            ).unwrap();
            let chooser = dialog.chooser();
            assert!(chooser.0.state.borrow().pending.is_none());
            dialog.prepare_on_map().unwrap();
            let first = chooser.0.state.borrow().pending.unwrap();
            dialog.prepare_on_map().unwrap();
            assert_eq!(chooser.0.state.borrow().pending, Some(first));
            chooser.set_current_folder(&std::env::current_dir().unwrap()).unwrap();
            let explicit = chooser.0.state.borrow().pending.unwrap();
            assert_ne!(first, explicit);
            dialog.prepare_on_map().unwrap();
            assert_eq!(chooser.0.state.borrow().pending, Some(explicit));
            dialog.window().widget().destroy();
        }
    }

    #[test]
    fn back_then_reload_preserves_forward_and_a_new_visit_branches() {
        let mut history = FolderHistory::default();
        let [root, a, b] = ["/", "/a", "/b"].map(|path| FileLocation::from_path(Path::new(path)).unwrap());
        history.visit(&root);
        history.visit(&a);
        history.requested = Some(0);
        history.visit(&root);
        history.visit(&root);
        assert_eq!(history.current, 0);
        assert_eq!(history.folders[1], a);
        history.visit(&b);
        assert_eq!(history.folders, [root, b]);
        assert_eq!(history.current, 1);
    }
}

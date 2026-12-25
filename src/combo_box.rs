//! Module: hex_toolkit::combo_box
//! Purpose: Own typed and column-backed combo selection, optional Entry, and popup menu trees.

use crate::box_layout::BoxOrientation;
use crate::cell_area::{CellArea, CellAreaApply, CellAreaContext, CellAreaSource, CellView};
use crate::cell_renderer::{CellAttribute, CellLayout, CellRenderContext, CellRendererText};
use crate::column_store::{ColumnIter, ColumnListStore, ColumnModel, ColumnSignalKind, ColumnType, ColumnValue};
use crate::entry::Entry;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_event::{GdkEvent, GdkEventType};
use crate::gdk_window::{GdkAnchorHints, GdkGravity, GdkWindowTypeHint};
use crate::geometry::GdkRectangle;
use crate::handle::{RcHandle, WeakHandle};
use crate::identity::OwnerId;
use crate::list_model::{ListModel, ListRowHandle, ListRowSnapshot};
use crate::list_selection::{ListSelection, ListSelectionChangeKind, ListSelectionMode};
use crate::menu::{Menu, MenuEnvironment, MenuItem, MenuNativePopup, MenuProperty, MenuPropertyValue, SeparatorMenuItem};
use crate::range::RangeAction;
use crate::signal::{HandlerId, Signal};
use crate::tree_path::TreePath;
use crate::widget::{Button, ButtonRelief, WidgetChange, WidgetClass, WidgetDraw, WidgetError, WidgetEvent, WidgetNativeClassFuture, WidgetState};
use crate::widget_box::WidgetBox;
use crate::widget_layout::{FrameShadowType, WidgetAxisSize, WidgetBaselines, WidgetLayoutAxis, WidgetLayoutDirection, WidgetRequestMode};
use crate::widget_object::{OwnedWidget, WidgetObject, collect_show_all_children};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

const COMBO_MENU_ANCHOR_DY: i32 = -2;
const COMBO_TEXT_COLUMN: usize = 0;
const COMBO_TEXT_ID_COLUMN: usize = 1;
const COLUMN_COMBO_SIGNALS: [ColumnSignalKind; 5] = [
    ColumnSignalKind::RowChanged, ColumnSignalKind::RowDeleted, ColumnSignalKind::RowInserted,
    ColumnSignalKind::RowsReordered, ColumnSignalKind::RowHasChildToggled,
];

fn err_missing_model() -> ToolkitError { ToolkitError::new(ErrorDomain::Entry, ErrorKind::NotFound, "column combo: missing model") }
fn err_invalid_col() -> ToolkitError { ToolkitError::new(ErrorDomain::Entry, ErrorKind::InvalidArgument, "column combo: invalid column") }
fn err_invalid_iter() -> ToolkitError { ToolkitError::new(ErrorDomain::Entry, ErrorKind::InvalidArgument, "column combo: invalid iter") }
fn err_unrelated() -> ToolkitError { ToolkitError::new(ErrorDomain::Entry, ErrorKind::Native, "column combo: unrelated window") }
fn err_widget(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Entry, ErrorKind::InvalidArgument, format!("combo box: widget: {e:?}")) }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ComboRemovalPolicy { Clear, FirstAvailable }

impl ComboRemovalPolicy {
    fn selection_mode(self) -> ListSelectionMode {
        match self { Self::Clear => ListSelectionMode::Single, Self::FirstAvailable => ListSelectionMode::Browse }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ComboBoxChangeKind { ActiveChanged, ModelChanged, ModelReplaced, RemovalPolicyChanged, EntryTextChanged }

#[derive(Debug)]
pub struct ComboBoxChange<T> { pub kind: ComboBoxChangeKind, pub active: Option<ListRowSnapshot<T>> }
impl<T> Clone for ComboBoxChange<T> {
    fn clone(&self) -> Self { Self { kind: self.kind, active: self.active.clone() } }
}

#[doc(hidden)]
pub struct Inner<T: 'static> {
    owner: OwnerId,
    widget: WidgetState,
    selection: ListSelection<T>,
    entry: Option<Entry>,
    changed: Signal<ComboBoxChange<T>>,
    activated: Signal<Option<ListRowSnapshot<T>>>,
}

impl<T: 'static> Drop for Inner<T> {
    fn drop(&mut self) { if let Some(e) = &self.entry { e.widget().release_container_parent(self.owner); } }
}

pub struct ComboBoxModel<T: 'static> { inner: Rc<Inner<T>> }
impl<T: 'static> Clone for ComboBoxModel<T> { fn clone(&self) -> Self { Self { inner: self.inner.clone() } } }

impl<T: 'static> WidgetObject for ComboBoxModel<T> {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        match &self.inner.entry {
            Some(e) => collect_show_all_children(std::iter::once(&OwnedWidget::new(e.clone()))),
            None => Ok(Vec::new()),
        }
    }
}

impl<T: 'static> RcHandle for ComboBoxModel<T> {
    type Inner = Inner<T>;
    fn as_rc(&self) -> &Rc<Self::Inner> { &self.inner }
    fn from_rc(inner: Rc<Self::Inner>) -> Self { Self { inner } }
}

pub type WeakComboBoxModel<T> = WeakHandle<ComboBoxModel<T>>;

impl<T: 'static> ComboBoxModel<T> {
    pub fn new(model: ListModel<T>) -> Result<Self, ToolkitError> { Self::construct(model, None) }
    pub fn new_with_entry(model: ListModel<T>, entry: Entry) -> Result<Self, ToolkitError> { Self::construct(model, Some(entry)) }

    fn construct(model: ListModel<T>, entry: Option<Entry>) -> Result<Self, ToolkitError> {
        let combo = Self {
            inner: Rc::new(Inner {
                owner: OwnerId::new(), widget: WidgetState::new_builtin("GtkComboBox", "combobox"),
                selection: ListSelection::new(model, ListSelectionMode::Single), entry,
                changed: Signal::new(), activated: Signal::new(),
            }),
        };
        let src = combo.downgrade();
        combo.widget().set_owned_body_capture(move || src.upgrade().map(OwnedWidget::new)).expect("fresh model combo body capture");
        if let Some(e) = &combo.inner.entry {
            let tr = e.widget().prepare_parent_transition(Some(&combo.inner.widget)).map_err(err_widget)?;
            e.widget().claim_container_parent(combo.inner.owner, &combo.inner.widget).map_err(err_widget)?;
            tr.publish_now().map_err(|err| err_widget(err.into_widget_error()))?;
        }
        combo.attach_observers();
        Ok(combo)
    }

    fn attach_observers(&self) {
        let w = self.downgrade();
        let _ = self.inner.widget.connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(combo)) = (c, w.upgrade()) {
                combo.inner.changed.disconnect_all();
                combo.inner.activated.disconnect_all();
            }
        });
        let w = self.downgrade();
        self.inner.selection.connect_changed(move |ch| {
            let Some(c) = w.upgrade().filter(|c| !c.inner.widget.is_destroyed()) else { return; };
            let kind = match ch.kind {
                ListSelectionChangeKind::SelectionChanged => ComboBoxChangeKind::ActiveChanged,
                ListSelectionChangeKind::ModeChanged => ComboBoxChangeKind::RemovalPolicyChanged,
                ListSelectionChangeKind::ModelChanged => ComboBoxChangeKind::ModelChanged,
                ListSelectionChangeKind::ModelReplaced => ComboBoxChangeKind::ModelReplaced,
            };
            c.inner.changed.emit(&ComboBoxChange { kind, active: ch.rows.first().cloned() });
        });
        let Some(entry) = &self.inner.entry else { return; };
        let w = self.downgrade();
        entry.editable().connect_text_changed(move |_| {
            if let Some(c) = w.upgrade().filter(|c| !c.inner.widget.is_destroyed()) {
                c.inner.changed.emit(&ComboBoxChange { kind: ComboBoxChangeKind::EntryTextChanged, active: c.active_row() });
            }
        });
        let w = self.downgrade();
        entry.connect_activate(move |_| { if let Some(c) = w.upgrade() { let _ = c.forward_activation(); } });
    }

    fn forward_activation(&self) -> Result<(), ToolkitError> {
        self.ensure_interactive()?;
        if let Some(e) = &self.inner.entry {
            e.widget().ensure_interactive().map_err(|err| ToolkitError::message(ErrorDomain::Entry, ErrorKind::InvalidArgument, format!("combo box: entry: {:?}", ToolkitError::from(err))))?;
        }
        self.inner.activated.emit(&self.active_row());
        Ok(())
    }

    fn ensure_interactive(&self) -> Result<(), ToolkitError> { self.inner.widget.ensure_interactive().map_err(err_widget) }
    fn ensure_live(&self) -> Result<(), ToolkitError> { self.inner.widget.ensure_live().map_err(err_widget) }
    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn model(&self) -> ListModel<T> { self.inner.selection.model() }
    pub fn entry(&self) -> Option<Entry> { self.inner.entry.clone() }
    pub fn selected_rows(&self) -> Vec<ListRowSnapshot<T>> { self.inner.selection.selected_rows() }
    pub fn active_row(&self) -> Option<ListRowSnapshot<T>> { self.selected_rows().into_iter().next() }
    pub fn active_handle(&self) -> Option<ListRowHandle> { self.active_row().map(|r| r.handle) }
    pub fn active_index(&self) -> Option<usize> { self.active_row().map(|r| r.index) }
    pub fn downgrade(&self) -> WeakComboBoxModel<T> { RcHandle::downgrade(self) }
    pub fn active_path(&self) -> Result<Option<TreePath>, ToolkitError> {
        self.active_row().map(|r| r.path().map_err(|e| ToolkitError::message(ErrorDomain::Entry, ErrorKind::Io, format!("combo box: path: {e:?}")))).transpose()
    }
    pub fn set_active_handle(&self, h: Option<ListRowHandle>) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        match h { Some(h) => self.inner.selection.select(h)?, None => self.inner.selection.unselect_all() }
        Ok(())
    }
    pub fn set_active_index(&self, i: Option<usize>) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        self.set_active_handle(i.map(|i| self.model().handle_at(i)).transpose()?)
    }
    pub fn set_active_path(&self, p: Option<&TreePath>) -> Result<(), ToolkitError> {
        self.ensure_live()?;
        self.set_active_handle(p.map(|p| self.model().handle_for_path(p)).transpose()?)
    }
    pub fn set_model(&self, m: ListModel<T>) -> Result<(), ToolkitError> { self.ensure_live()?; self.inner.selection.set_model(m); Ok(()) }
    pub fn removal_policy(&self) -> ComboRemovalPolicy {
        if self.inner.selection.mode() == ListSelectionMode::Browse { ComboRemovalPolicy::FirstAvailable } else { ComboRemovalPolicy::Clear }
    }
    pub fn set_removal_policy(&self, p: ComboRemovalPolicy) -> Result<(), ToolkitError> { self.ensure_live()?; self.inner.selection.set_mode(p.selection_mode()); Ok(()) }
    pub fn select_user(&self, h: ListRowHandle) -> Result<(), ToolkitError> { self.ensure_interactive()?; self.set_active_handle(Some(h)) }
    pub fn activate(&self) -> Result<(), ToolkitError> { self.ensure_interactive()?; self.inner.activated.emit(&self.active_row()); Ok(()) }

    crate::signal_methods! {
        pub connect connect_changed(&ComboBoxChange<T>) => [inner.changed];
        pub disconnect disconnect_changed => [inner.changed];
        pub connect connect_activate(&Option<ListRowSnapshot<T>>) => [inner.activated];
        pub disconnect disconnect_activate => [inner.activated];
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ComboTextRow { pub id: Option<String>, pub text: String }

#[derive(Clone)]
pub struct ComboBoxText { combo: ComboBox }

impl WidgetObject for ComboBoxText {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn parent_instance(&self) -> Option<OwnedWidget> { Some(OwnedWidget::new(self.combo.clone())) }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.combo.show_all_children() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.combo.forall_children() }
}

impl ComboBoxText {
    pub fn new() -> Result<Self, ToolkitError> { Self::construct(false) }
    pub fn new_with_entry() -> Result<Self, ToolkitError> { Self::construct(true) }

    fn construct(with_entry: bool) -> Result<Self, ToolkitError> {
        let model = ColumnListStore::new(&[ColumnType::String, ColumnType::String])?.model().clone();
        let combo = if with_entry { ComboBox::new_with_model_and_entry(model)? } else { ComboBox::new_with_model(model)? };
        combo.widget().set_constructed_type("GtkComboBoxText", "combobox");
        combo.set_entry_text_column(Some(COMBO_TEXT_COLUMN))?;
        combo.set_id_column(Some(COMBO_TEXT_ID_COLUMN))?;
        if !with_entry {
            let cell = combo.text_renderer();
            cell.renderer().set_alignment(0.5, 0.5)?;
            if let Some(view) = &combo.0.cell_view { view.widget().set_margin_start(crate::misc::MIN_ARROW_SIZE as i16); }
            let layout = combo.cell_layout();
            layout.pack_start(&cell.renderer(), true)?;
            layout.add_attribute(&cell.renderer(), "text", COMBO_TEXT_COLUMN)?;
        }
        Ok(Self { combo })
    }

    pub fn combo_box(&self) -> ComboBox { self.combo.clone() }
    pub fn widget(&self) -> WidgetState { self.combo.widget() }
    pub fn entry(&self) -> Option<Entry> { self.combo.entry() }
    pub fn active(&self) -> Option<usize> { self.combo.get_active().ok().flatten() }
    pub fn set_active(&self, pos: Option<usize>) -> Result<(), ToolkitError> { self.combo.set_active(pos) }
    pub fn get_active_id(&self) -> Option<String> { self.combo.get_active_id().ok().flatten() }
    pub fn set_active_id(&self, id: Option<&str>) -> Result<bool, ToolkitError> { self.combo.set_active_id(id) }
    pub fn insert_text(&self, pos: i32, text: &str) -> Result<(), ToolkitError> { self.insert(pos, None, text) }
    pub fn append(&self, id: Option<&str>, text: &str) -> Result<(), ToolkitError> { self.insert(-1, id, text) }
    pub fn append_text(&self, text: &str) -> Result<(), ToolkitError> { self.append(None, text) }
    pub fn prepend(&self, id: Option<&str>, text: &str) -> Result<(), ToolkitError> { self.insert(0, id, text) }
    pub fn prepend_text(&self, text: &str) -> Result<(), ToolkitError> { self.prepend(None, text) }
    pub fn remove_all(&self) { if let Ok(s) = self.current_store() { let _ = s.clear(); } }
    pub fn connect_changed(&self, cb: impl Fn(&ComboBox) + 'static) -> HandlerId { self.combo.connect_changed(cb) }
    pub fn disconnect_changed(&self, h: HandlerId) -> bool { self.combo.disconnect_changed(h) }

    pub fn get_active_text(&self) -> Result<Option<String>, ToolkitError> {
        if self.widget().is_destroyed() { return Ok(None); }
        if let Some(entry) = self.entry() { return Ok(Some(entry.get_text()?)); }
        let Some(iter) = self.combo.get_active_iter() else { return Ok(None); };
        let col = self.combo.get_entry_text_column().unwrap_or(COMBO_TEXT_COLUMN);
        match self.current_store()?.get_value(&iter, col)? {
            ColumnValue::String(t) => Ok(t),
            _ => Err(ToolkitError::new(ErrorDomain::Model, ErrorKind::InvalidArgument, "column store: invalid column")),
        }
    }

    fn current_store(&self) -> Result<ColumnListStore, ToolkitError> {
        self.combo.get_model().as_ref().and_then(ColumnListStore::from_model)
            .ok_or(ToolkitError::new(ErrorDomain::Entry, ErrorKind::ForeignChild, "combo text: foreign model"))
    }

    pub fn insert(&self, pos: i32, id: Option<&str>, text: &str) -> Result<(), ToolkitError> {
        let chk = |s: &str| if s.contains('\0') { Err(ToolkitError::new(ErrorDomain::Entry, ErrorKind::InvalidText, "combo text: invalid string")) } else { Ok(s.to_owned()) };
        let (text, id, store) = (chk(text)?, id.map(chk).transpose()?, self.current_store()?);
        let text_col = match self.combo.get_entry_text_column() {
            Some(c) => c, None if self.combo.get_has_entry() => return Err(err_invalid_col()), None => COMBO_TEXT_COLUMN,
        };
        let mut vals = vec![(text_col, ColumnValue::String(Some(text)))];
        if let Some(id) = id { vals.push((self.combo.get_id_column().ok_or_else(err_invalid_col)?, ColumnValue::String(Some(id)))); }
        let iter = if pos < 0 { store.append()? } else { store.insert(pos)? };
        for (c, v) in vals { store.set_value(&iter, c, v)?; }
        Ok(())
    }

    pub fn remove(&self, pos: i32) -> Result<bool, ToolkitError> {
        let store = self.current_store()?;
        let Ok(idx) = usize::try_from(pos) else { return Ok(false); };
        let mut iter = ColumnIter::invalid();
        if !store.iter_nth_child(&mut iter, None, idx)? { return Ok(false); }
        store.remove(&mut iter)?;
        Ok(true)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ComboButtonSensitivity { #[default] Auto, On, Off }

crate::define_property_enum! {
    pub enum ComboProperty {
        PopupFixedWidth => "popup-fixed-width", CellArea => "cell-area", PopupShown => "popup-shown",
        WrapWidth => "wrap-width", RowSpanColumn => "row-span-column", ColumnSpanColumn => "column-span-column",
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ComboPropertyValue { Bool(bool), CellArea(Option<CellArea>), Number(usize), Column(Option<usize>) }
pub(crate) type ComboCellArea = CellAreaSource;
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ComboPropertyNotification { pub property: ComboProperty, pub value: ComboPropertyValue }
pub struct ComboFormatRequest { pub model: ColumnModel, pub iter: ColumnIter, pub path: TreePath, pub text: Option<String> }
#[derive(Clone)]
pub struct ComboFormatEntryText { pub combo: ComboBox, pub path: String }
#[derive(Clone)]
pub struct ComboMoveActive { pub combo: ComboBox, pub scroll: Option<RangeAction> }

#[derive(Default)]
struct EmissionStops(RefCell<Vec<Rc<Cell<bool>>>>);
impl EmissionStops {
    fn run<R>(&self, f: impl FnOnce(&Cell<bool>) -> R) -> R {
        let s = Rc::new(Cell::new(false));
        self.0.borrow_mut().push(s.clone());
        let r = f(&s);
        self.0.borrow_mut().pop();
        r
    }
    fn stop(&self) -> bool { self.0.borrow().last().cloned().map(|s| s.set(true)).is_some() }
}

struct ComboWidgetClass { owner: Weak<ColumnComboInner>, parent: Rc<dyn WidgetClass> }

macro_rules! fwd_parent {
    ($(fn $name:ident (&self $(, $arg:ident : $ty:ty)*) -> $ret:ty;)*) => {
        $(fn $name (&self $(, $arg: $ty)*) -> $ret { self.parent.$name($($arg),*) })*
    };
}

impl WidgetClass for ComboWidgetClass {
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { self.parent.map(w) }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { self.parent.unmap(w) }
    fwd_parent! {
        fn draw_checked(&self, d: &WidgetDraw) -> Result<bool, ToolkitError>;
        fn get_request_mode(&self, w: &WidgetState) -> WidgetRequestMode;
        fn get_preferred_width(&self, w: &WidgetState) -> WidgetAxisSize;
        fn get_preferred_height(&self, w: &WidgetState) -> WidgetAxisSize;
        fn get_preferred_width_for_height(&self, w: &WidgetState, h: i32) -> WidgetAxisSize;
        fn get_preferred_height_for_width(&self, w: &WidgetState, width: i32) -> WidgetAxisSize;
        fn has_baseline_support(&self, w: &WidgetState) -> bool;
        fn get_preferred_height_and_baseline_for_width(&self, w: &WidgetState, width: i32) -> (WidgetAxisSize, WidgetBaselines);
        fn direction_changed(&self, w: &WidgetState, prev: WidgetLayoutDirection) -> ();
    }
    fn size_allocate(&self, w: &WidgetState, alloc: GdkRectangle, bl: i32) -> Result<(), ToolkitError> {
        self.parent.size_allocate(w, alloc, bl)?;
        if let Some(i) = self.owner.upgrade() { let c = ComboBox(i); if c.get_popup_shown() { let _ = c.update_popup_width(); } }
        Ok(())
    }
    fn destroy(&self, _: &WidgetState) { if let Some(i) = self.owner.upgrade() { ComboBox(i).retire_base(); } }
    fn key_press_event(&self, ev: &WidgetEvent) -> bool {
        let handled = ev.widget.key_event_default(ev);
        if handled || ev.widget.is_destroyed() { return handled; }
        let Some(i) = self.owner.upgrade() else { return false; };
        let c = ComboBox(i);
        c.handle_popup_key(&ev.event).and_then(|ok| if ok { Ok(true) } else { c.handle_move_key(&ev.event) }).unwrap_or(true)
    }
}

pub type ComboRowSeparator = Rc<dyn Fn(&ColumnModel, &ColumnIter) -> bool>;
pub type ComboEntryFormatter = Rc<dyn Fn(&ComboFormatRequest) -> Option<String>>;

#[derive(Default)]
struct ComboState {
    popup: RefCell<Option<Rc<ComboPopup>>>,
    render_context: RefCell<Option<CellRenderContext>>,
    render_generation: Cell<u64>,
    area_handler: Cell<Option<HandlerId>>,
    model: RefCell<Option<ColumnModel>>,
    handlers: RefCell<Vec<(ColumnModel, ColumnSignalKind, HandlerId)>>,
    model_generation: Cell<u64>,
    active: Cell<Option<ColumnIter>>,
    pending_active: Cell<Option<usize>>,
    text_column: Cell<Option<usize>>,
    id_column: Cell<Option<usize>>,
    sensitivity: Cell<ComboButtonSensitivity>,
    wrap_width: Cell<usize>,
    row_span: Cell<Option<usize>>,
    column_span: Cell<Option<usize>>,
    separator: RefCell<Option<ComboRowSeparator>>,
    formatter: RefCell<Option<ComboEntryFormatter>>,
    syncing: Cell<bool>,
    pending_sync: Cell<bool>,
    retired: Cell<bool>,
    move_stops: EmissionStops,
    format_stops: EmissionStops,
}

struct ColumnComboInner {
    widget: WidgetState,
    body: WidgetBox,
    button: Button,
    entry: Option<Entry>,
    cell_view: Option<CellView>,
    layout: CellLayout,
    area: RefCell<Option<CellArea>>,
    renderer: CellRendererText,
    has_frame: Cell<bool>,
    popup_fixed_width: Cell<bool>,
    st: ComboState,
    changed: Signal<ComboBox>,
    popup_requested: Signal<ComboBox>,
    popdown_requested: Signal<ComboBox, bool>,
    move_active: Signal<ComboMoveActive>,
    move_active_after: Signal<ComboMoveActive>,
    property_notify: Signal<ComboPropertyNotification>,
    format_entry: Signal<ComboFormatEntryText, Option<String>>,
    format_entry_after: Signal<ComboFormatEntryText, Option<String>>,
}

impl ColumnComboInner {
    fn disconnect_external(&self) {
        if let (Some(a), Some(h)) = (self.area.borrow().as_ref(), self.st.area_handler.take()) { a.disconnect_apply_attributes(h); }
        for (m, k, h) in self.st.handlers.take() { m.disconnect(k, h); }
    }
}
impl Drop for ColumnComboInner { fn drop(&mut self) { self.disconnect_external(); } }

#[derive(Clone)]
pub struct ComboBox(Rc<ColumnComboInner>);

impl WidgetObject for ComboBox {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        if self.0.st.retired.get() { return Ok(Vec::new()); }
        let mut ch = vec![OwnedWidget::new(self.0.button.clone())];
        if let Some(e) = &self.0.entry { ch.push(OwnedWidget::new(e.clone())); }
        collect_show_all_children(ch.iter())
    }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        match (&self.0.entry, self.0.st.retired.get()) {
            (Some(e), false) => collect_show_all_children(std::iter::once(&OwnedWidget::new(e.clone()))),
            _ => Ok(Vec::new()),
        }
    }
}

impl ComboBox {
    pub fn new() -> Result<Self, ToolkitError> { Self::construct(None, false, CellLayout::new()) }
    pub fn new_with_entry() -> Result<Self, ToolkitError> { Self::construct(None, true, CellLayout::new()) }
    pub fn new_with_model(m: ColumnModel) -> Result<Self, ToolkitError> { Self::construct(Some(m), false, CellLayout::new()) }
    pub fn new_with_model_and_entry(m: ColumnModel) -> Result<Self, ToolkitError> { Self::construct(Some(m), true, CellLayout::new()) }
    pub fn new_with_area(a: impl Into<ComboCellArea>) -> Result<Self, ToolkitError> { Self::construct(None, false, a) }
    pub fn new_with_area_and_entry(a: impl Into<ComboCellArea>) -> Result<Self, ToolkitError> { Self::construct(None, true, a) }

    fn construct(model: Option<ColumnModel>, with_entry: bool, source: impl Into<ComboCellArea>) -> Result<Self, ToolkitError> {
        let area = source.into().resolve()?;
        let (layout, renderer) = (area.layout(), CellRendererText::new());
        let (entry, cell_view) = if with_entry {
            layout.pack_start(&renderer.renderer(), true)?;
            (Some(Entry::new("")?), None)
        } else {
            (None, Some(CellView::new_with_context(&area, &area.create_context())?))
        };
        let combo = Self(Rc::new_cyclic(|weak: &Weak<ColumnComboInner>| {
            let body = WidgetBox::with_class_wrapper(BoxOrientation::Horizontal, 0, |parent| Rc::new(ComboWidgetClass { owner: weak.clone(), parent }));
            body.widget().set_constructed_type("GtkComboBox", "combobox");
            ColumnComboInner {
                widget: body.widget(), body, button: Button::new(""), entry, cell_view, layout,
                area: RefCell::new(Some(area)), renderer, has_frame: Cell::new(true), popup_fixed_width: Cell::new(true),
                st: ComboState::default(), changed: Signal::new(), popup_requested: Signal::new(),
                popdown_requested: Signal::new(), move_active: Signal::new(), move_active_after: Signal::new(),
                property_notify: Signal::new(), format_entry: Signal::new(), format_entry_after: Signal::new(),
            }
        }));
        let src = Rc::downgrade(&combo.0);
        combo.widget().set_owned_body_capture(move || src.upgrade().map(|i| OwnedWidget::new(ComboBox(i)))).expect("fresh column combo body capture");
        let button = &combo.0.button;
        combo.0.body.pack_end(OwnedWidget::new(button.clone()), !with_entry, true, 0)?;
        let w = Rc::downgrade(&combo.0);
        combo.widget().connect_changed(move |c| { if let (WidgetChange::Destroyed, Some(i)) = (c, w.upgrade()) { ComboBox(i).retire_base(); } })?;
        button.widget().show()?;
        if let Some(e) = &combo.0.entry { e.widget().show()?; }
        let w = Rc::downgrade(&combo.0);
        combo.0.st.area_handler.set(Some(combo.cell_area().expect("fresh ComboBox cell area").connect_apply_attributes_after(move |r| {
            if let Some(i) = w.upgrade() { let _ = ComboBox(i).update_popup_row_sensitivity(r); }
        })));
        let content = WidgetBox::new(BoxOrientation::Horizontal, 0);
        if let Some(v) = &combo.0.cell_view {
            content.widget().set_expand(WidgetLayoutAxis::Horizontal, true).map_err(|e| ToolkitError::message(ErrorDomain::Entry, ErrorKind::InvalidArgument, format!("column combo: layout: {e:?}")))?;
            v.set_fit_model(true)?; v.set_draw_sensitive(true)?; v.widget().show()?;
            content.pack_start(OwnedWidget::new(v.clone()), true, true, 0)?;
        }
        let arrow = crate::misc::Arrow::new(crate::misc::ArrowType::Down, FrameShadowType::None);
        arrow.widget().show()?;
        content.pack_end(OwnedWidget::new(arrow), false, true, 0)?;
        content.widget().show()?;
        button.set_child(Some(&OwnedWidget::new(content)))?;
        let w = Rc::downgrade(&combo.0);
        button.connect_clicked(move |_| { if let Some(i) = w.upgrade() { let c = ComboBox(i); let _ = if c.get_popup_shown() { c.popdown() } else { c.popup() }; } })?;
        if let Some(e) = &combo.0.entry {
            combo.0.body.pack_start(OwnedWidget::new(e.clone()), true, true, 0)?;
            let w = Rc::downgrade(&combo.0);
            e.editable().connect_text_changed(move |_| {
                let Some(i) = w.upgrade() else { return; };
                if i.st.syncing.get() || i.widget.is_destroyed() { return; }
                i.st.active.set(None);
                ComboBox(i).emit_changed();
            });
        }
        combo.ensure_popup()?;
        combo.set_model(model)?;
        combo.refresh_button()?;
        Ok(combo)
    }

    fn retire_base(&self) {
        if self.0.st.retired.replace(true) { return; }
        self.0.st.active.set(None);
        self.0.st.pending_active.set(None);
        if let Some(p) = self.0.st.popup.take() { p.menu.widget().destroy(); }
        self.0.disconnect_external();
        let i = &self.0;
        i.changed.disconnect_all(); i.popup_requested.disconnect_all(); i.popdown_requested.disconnect_all();
        i.move_active.disconnect_all(); i.move_active_after.disconnect_all(); i.property_notify.disconnect_all();
        i.format_entry.disconnect_all(); i.format_entry_after.disconnect_all();
        drop((i.st.model.take(), i.area.take(), i.st.separator.take()));
        if let Some(e) = &i.entry { e.widget().destroy(); }
        i.button.widget().destroy();
    }

    fn writable(&self) -> Result<(), ToolkitError> {
        if self.0.st.retired.get() { Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Destroyed, "widget: destroyed")) } else { Ok(()) }
    }

    pub fn widget(&self) -> WidgetState { self.0.widget.clone() }
    pub fn button(&self) -> Button { self.0.button.clone() }
    pub fn entry(&self) -> Option<Entry> { if self.0.widget.is_destroyed() { None } else { self.0.entry.clone() } }
    pub fn get_has_entry(&self) -> bool { self.0.entry.is_some() }
    pub fn get_model(&self) -> Option<ColumnModel> { self.0.st.model.borrow().clone() }
    pub fn cell_layout(&self) -> CellLayout { self.0.layout.clone() }
    pub fn cell_area(&self) -> Option<CellArea> { self.0.area.borrow().clone() }
    pub fn text_renderer(&self) -> CellRendererText { self.0.renderer.clone() }
    pub fn get_id_column(&self) -> Option<usize> { self.0.st.id_column.get() }
    pub fn get_entry_text_column(&self) -> Option<usize> { self.0.st.text_column.get() }
    pub fn get_row_separator_func(&self) -> Option<ComboRowSeparator> { self.0.st.separator.borrow().clone() }
    pub fn get_button_sensitivity(&self) -> ComboButtonSensitivity { self.0.st.sensitivity.get() }
    pub fn get_focus_on_click(&self) -> bool { self.0.widget.focus_on_click() }
    pub fn get_has_frame(&self) -> bool { self.0.has_frame.get() }
    pub fn get_popup_fixed_width(&self) -> bool { self.0.popup_fixed_width.get() }
    pub fn get_wrap_width(&self) -> usize { self.0.st.wrap_width.get() }
    pub fn get_row_span_column(&self) -> Option<usize> { self.0.st.row_span.get() }
    pub fn get_column_span_column(&self) -> Option<usize> { self.0.st.column_span.get() }

    pub fn set_model(&self, model: Option<ColumnModel>) -> Result<(), ToolkitError> {
        self.writable()?;
        if match (&*self.0.st.model.borrow(), &model) { (None, None) => true, (Some(a), Some(b)) => a.same_model(b), _ => false } { return Ok(()); }
        if let Some(m) = &model {
            for c in [self.0.st.text_column.get(), self.0.st.id_column.get()].into_iter().flatten() { check_col_type(m, c, ColumnType::String)?; }
            for c in [self.0.st.row_span.get(), self.0.st.column_span.get()].into_iter().flatten() { check_col_type(m, c, ColumnType::I32)?; }
        }
        for (src, k, h) in self.0.st.handlers.take() { src.disconnect(k, h); }
        if let Some(m) = &model {
            let hs = COLUMN_COMBO_SIGNALS.into_iter().map(|kind| {
                let w = Rc::downgrade(&self.0);
                let h = m.connect(kind, move |_| { if let Some(i) = w.upgrade().filter(|i| !i.widget.is_destroyed()) { let _ = ComboBox(i).reconcile(kind); } });
                (m.clone(), kind, h)
            }).collect();
            self.0.st.handlers.replace(hs);
        }
        self.0.st.model_generation.set(self.0.st.model_generation.get() + 1);
        drop(self.0.st.model.replace(model));
        self.0.st.active.set(None);
        self.refresh_button()?;
        let res = match self.0.st.pending_active.take() {
            Some(idx) if self.get_model().is_some() => self.set_active(Some(idx)),
            pending => { self.0.st.pending_active.set(pending); self.synchronize() }
        };
        self.0.widget.notify_property("model");
        res
    }

    fn reconcile(&self, kind: ColumnSignalKind) -> Result<(), ToolkitError> {
        let before = self.0.st.active.get();
        let model = self.get_model().ok_or_else(err_missing_model)?;
        if before.is_some_and(|it| !model.iter_is_valid(&it)) { self.0.st.active.set(None); }
        self.refresh_button()?;
        self.synchronize()?;
        let after = self.0.st.active.get();
        if before != after || (kind == ColumnSignalKind::RowDeleted && after.is_none()) { self.emit_changed(); }
        Ok(())
    }

    fn refresh_button(&self) -> Result<(), ToolkitError> {
        let en = match self.0.st.sensitivity.get() {
            ComboButtonSensitivity::On => true, ComboButtonSensitivity::Off => false,
            ComboButtonSensitivity::Auto => self.get_model().is_some_and(|m| !m.is_empty()),
        };
        self.0.button.widget().set_sensitive(en)?;
        Ok(())
    }

    pub fn get_active_iter(&self) -> Option<ColumnIter> {
        let it = self.0.st.active.get()?;
        self.get_model().filter(|m| m.iter_is_valid(&it)).map(|_| it)
    }

    pub fn get_active(&self) -> Result<Option<usize>, ToolkitError> {
        let Some(it) = self.get_active_iter() else { return Ok(None); };
        Ok(self.get_model().ok_or_else(err_missing_model)?.get_path(&it)?.indices().first().map(|i| *i as usize))
    }

    pub fn set_active(&self, index: Option<usize>) -> Result<(), ToolkitError> {
        self.writable()?;
        let Some(model) = self.get_model() else { self.0.st.pending_active.set(index); return self.set_active_iter(None); };
        let Some(index) = index else { return self.set_active_iter(None); };
        let mut iter = ColumnIter::invalid();
        if !model.iter_nth_child(&mut iter, None, index)? {
            self.0.st.active.set(None); self.synchronize()?; self.emit_changed(); return Ok(());
        }
        self.set_active_iter(Some(iter))
    }

    pub fn set_active_iter(&self, iter: Option<ColumnIter>) -> Result<(), ToolkitError> {
        self.writable()?;
        if let Some(it) = iter { if !self.get_model().is_some_and(|m| m.iter_is_valid(&it)) { return Err(err_invalid_iter()); } }
        if self.0.st.active.get() == iter { return Ok(()); }
        self.0.st.active.set(iter);
        self.synchronize()?;
        self.emit_changed();
        Ok(())
    }

    pub fn select_user(&self, iter: ColumnIter) -> Result<(), ToolkitError> {
        self.widget().ensure_interactive()?;
        let model = self.get_model().ok_or_else(err_missing_model)?;
        if !model.iter_is_valid(&iter) { return Err(err_invalid_iter()); }
        if self.is_separator(&model, &iter) { return Err(ToolkitError::new(ErrorDomain::Entry, ErrorKind::InvalidArgument, "column combo: separator")); }
        self.set_active_iter(Some(iter))
    }

    fn is_separator(&self, m: &ColumnModel, it: &ColumnIter) -> bool { self.0.st.separator.borrow().clone().is_some_and(|f| f(m, it)) }

    pub fn get_active_id(&self) -> Result<Option<String>, ToolkitError> {
        let (Some(it), Some(col)) = (self.get_active_iter(), self.0.st.id_column.get()) else { return Ok(None); };
        column_combo_text(&self.get_model().ok_or_else(err_missing_model)?, &it, col)
    }

    pub fn set_active_id(&self, id: Option<&str>) -> Result<bool, ToolkitError> {
        self.writable()?;
        let Some(id) = id else { self.set_active(None)?; return Ok(true); };
        let model = self.get_model().ok_or_else(err_missing_model)?;
        let col = self.0.st.id_column.get().ok_or_else(err_invalid_col)?;
        let mut iter = ColumnIter::invalid();
        let mut more = model.get_iter_first(&mut iter)?;
        while more {
            if column_combo_text(&model, &iter, col)?.as_deref() == Some(id) {
                self.set_active_iter(Some(iter))?;
                self.0.widget.notify_property("active-id");
                return Ok(true);
            }
            more = model.iter_next(&mut iter)?;
        }
        self.0.widget.notify_property("active-id");
        Ok(false)
    }

    pub fn set_id_column(&self, column: Option<usize>) -> Result<(), ToolkitError> {
        self.writable()?;
        if let (Some(m), Some(c)) = (self.get_model(), column) { check_col_type(&m, c, ColumnType::String)?; }
        if self.0.st.id_column.replace(column) != column {
            self.0.widget.notify_property("id-column");
            self.0.widget.notify_property("active-id");
        }
        Ok(())
    }

    pub fn set_entry_text_column(&self, column: Option<usize>) -> Result<(), ToolkitError> {
        self.writable()?;
        if let (Some(m), Some(c)) = (self.get_model(), column) { check_col_type(&m, c, ColumnType::String)?; }
        if self.0.st.text_column.get() == column { return Ok(()); }
        self.0.st.text_column.set(column);
        self.0.widget.notify_property("entry-text-column");
        if self.0.entry.is_some() {
            let attrs = column.map(|c| CellAttribute { property: "text".to_owned(), column: c });
            self.0.layout.set_attributes(&self.0.renderer.renderer(), attrs.as_slice())?;
        }
        self.refresh_popup()
    }

    fn synchronize(&self) -> Result<(), ToolkitError> {
        if self.0.st.syncing.replace(true) { self.0.st.pending_sync.set(true); return Ok(()); }
        let res = loop {
            self.0.st.pending_sync.set(false);
            let r = self.synchronize_once();
            if r.is_err() || !self.0.st.pending_sync.get() { break r; }
        };
        self.0.st.syncing.set(false);
        res
    }

    fn synchronize_once(&self) -> Result<(), ToolkitError> {
        self.refresh_popup()?;
        let (model, active) = (self.get_model(), self.get_active_iter());
        let Some(view) = &self.0.cell_view else {
            let (Some(m), Some(it)) = (model.as_ref(), active) else { self.0.renderer.set_text(None)?; return Ok(()); };
            let text = self.format_entry_text(&m.get_string_from_iter(&it)?)?;
            self.0.renderer.set_text(text.as_deref())?;
            if let (Some(e), Some(t)) = (&self.0.entry, &text) { e.set_text(t)?; }
            return Ok(());
        };
        if !match (view.get_model(), model.as_ref()) { (None, None) => true, (Some(a), Some(b)) => a.same_model(b), _ => false } {
            view.set_model(model.as_ref())?;
        }
        if let Some(m) = model.as_ref() { view.set_displayed_row(active.map(|it| m.get_path(&it)).transpose()?.as_ref())?; }
        Ok(())
    }

    fn emit_changed(&self) {
        if self.0.st.syncing.get() { self.0.st.pending_sync.set(true); return; }
        self.0.changed.emit(self);
        self.0.widget.notify_property("active");
        if self.0.st.id_column.get().is_some() { self.0.widget.notify_property("active-id"); }
    }

    crate::signal_methods! {
        pub connect_ret connect_format_entry_text(&ComboFormatEntryText, Option<String>) => [0.format_entry];
        pub connect_ret connect_format_entry_text_after(&ComboFormatEntryText, Option<String>) => [0.format_entry_after];
        pub connect connect_changed(&ComboBox) => [0.changed];
        pub connect_after connect_changed_after(&ComboBox) => [0.changed];
        pub disconnect disconnect_changed => [0.changed];
        pub connect connect_move_active(&ComboMoveActive) => [0.move_active];
        pub connect connect_move_active_after(&ComboMoveActive) => [0.move_active_after];
        pub connect connect_property_changed(&ComboPropertyNotification) => [0.property_notify];
        pub disconnect disconnect_property_changed => [0.property_notify];
        pub connect connect_popup(&ComboBox) => [0.popup_requested];
        pub connect_ret connect_popdown(&ComboBox, bool) => [0.popdown_requested];
    }

    pub fn disconnect_format_entry_text(&self, h: HandlerId) -> bool { self.0.format_entry.disconnect(h) || self.0.format_entry_after.disconnect(h) }
    pub fn set_format_entry_text_handler_blocked(&self, h: HandlerId, b: bool) -> bool { self.0.format_entry.set_blocked(h, b) || self.0.format_entry_after.set_blocked(h, b) }
    pub fn stop_format_entry_text_emission(&self) -> bool { self.0.st.format_stops.stop() }
    pub fn disconnect_move_active(&self, h: HandlerId) -> bool { self.0.move_active.disconnect(h) || self.0.move_active_after.disconnect(h) }
    pub fn set_move_active_handler_blocked(&self, h: HandlerId, b: bool) -> bool { self.0.move_active.set_blocked(h, b) || self.0.move_active_after.set_blocked(h, b) }
    pub fn stop_move_active_emission(&self) -> bool { self.0.st.move_stops.stop() }
    pub fn set_property_handler_blocked(&self, h: HandlerId, b: bool) -> bool { self.0.property_notify.set_blocked(h, b) }
    pub fn disconnect_popup_signal(&self, h: HandlerId) -> bool { self.0.popup_requested.disconnect(h) || self.0.popdown_requested.disconnect(h) }

    pub fn format_entry_text(&self, path: &str) -> Result<Option<String>, ToolkitError> {
        let ev = ComboFormatEntryText { combo: self.clone(), path: path.to_owned() };
        let (before, after) = (self.0.format_entry.snapshot_ids(), self.0.format_entry_after.snapshot_ids());
        let emit = |sig: &Signal<ComboFormatEntryText, Option<String>>, ids: &[HandlerId], stopped: &Cell<bool>| {
            let mut text = None;
            sig.emit_in(&ev, ids, |_, r| { text = r; text.is_some() }, || stopped.get());
            text
        };
        let text = self.0.st.format_stops.run(|stopped| {
            let mut text = emit(&self.0.format_entry, &before, stopped);
            if text.is_none() && !stopped.get() {
                text = match self.0.st.formatter.borrow().clone() {
                    Some(f) => self.format_request(path)?.as_ref().and_then(|r| f(r)),
                    None => self.format_entry_text_default(path)?,
                };
            }
            if text.is_none() && !stopped.get() { text = emit(&self.0.format_entry_after, &after, stopped); }
            Ok::<_, ToolkitError>(text)
        })?;
        if text.as_ref().is_some_and(|t| t.contains('\0')) {
            return Err(ToolkitError::new(ErrorDomain::Entry, ErrorKind::InvalidText, "column combo: invalid text"));
        }
        Ok(text)
    }

    pub(crate) fn format_entry_text_default(&self, path: &str) -> Result<Option<String>, ToolkitError> {
        if self.0.st.text_column.get().is_none() { return Ok(None); }
        Ok(self.format_request(path)?.and_then(|r| r.text))
    }

    fn format_request(&self, path: &str) -> Result<Option<ComboFormatRequest>, ToolkitError> {
        let Some(model) = self.get_model() else { return Ok(None); };
        let mut iter = ColumnIter::invalid();
        if !model.get_iter_from_string(&mut iter, path)? { return Err(err_invalid_iter()); }
        let text = self.0.st.text_column.get().map(|c| column_combo_text(&model, &iter, c)).transpose()?.flatten();
        Ok(Some(ComboFormatRequest { path: model.get_path(&iter)?, model, iter, text }))
    }

    pub fn move_active(&self, scroll: impl Into<Option<RangeAction>>) -> Result<(), ToolkitError> {
        self.writable()?;
        let req = ComboMoveActive { combo: self.clone(), scroll: scroll.into() };
        let (before, after) = (self.0.move_active.snapshot_ids(), self.0.move_active_after.snapshot_ids());
        self.0.st.move_stops.run(|stopped| {
            self.0.move_active.emit_in(&req, &before, |_, ()| false, || stopped.get());
            if stopped.get() { return Ok(()); }
            let r = self.move_active_default(req.scroll);
            if !stopped.get() { self.0.move_active_after.emit_in(&req, &after, |_, ()| false, || stopped.get()); }
            r
        })
    }

    pub(crate) fn move_active_default(&self, scroll: Option<RangeAction>) -> Result<(), ToolkitError> {
        let Some(model) = self.get_model() else { return self.bell(); };
        let (active, Some(scroll)) = (self.get_active_iter(), scroll) else { return Ok(()); };
        let (back, end) = match scroll {
            RangeAction::StepBackward | RangeAction::StepUp | RangeAction::StepLeft => (true, active.is_none()),
            RangeAction::StepForward | RangeAction::StepDown | RangeAction::StepRight => (false, active.is_none()),
            RangeAction::PageBackward | RangeAction::PageUp | RangeAction::PageLeft | RangeAction::Start => (false, true),
            RangeAction::PageForward | RangeAction::PageDown | RangeAction::PageRight | RangeAction::End => (true, true),
            RangeAction::None | RangeAction::Jump => return Ok(()),
        };
        let (mut passed, mut selected, mut failure) = (false, None, None);
        model.foreach(|_, _, iter| {
            if !end {
                if Some(*iter) == active { passed = true; return back; }
                if !back && !passed { return false; }
            }
            match self.row_sensitive(&model, iter) {
                Ok(false) => false, Ok(true) => { selected = Some(*iter); !back }
                Err(e) => { failure = Some(e); true }
            }
        })?;
        if let Some(e) = failure { return Err(e); }
        match selected.filter(|s| Some(*s) != active) { Some(s) => self.set_active_iter(Some(s)), None => self.bell() }
    }

    fn row_sensitive(&self, model: &ColumnModel, iter: &ColumnIter) -> Result<bool, ToolkitError> {
        if self.is_separator(model, iter) { return Ok(false); }
        let Some(area) = self.cell_area() else { return Ok(true); };
        area.apply_attributes(model, iter, false, false)?;
        Ok(area_sensitive(&area))
    }

    fn bell(&self) -> Result<(), ToolkitError> {
        if !self.widget().is_destroyed() {
            self.widget().request_error_bell().map_err(|e| ToolkitError::message(ErrorDomain::Entry, ErrorKind::InvalidArgument, format!("column combo: bell: {e:?}")))?;
        }
        Ok(())
    }

    fn toplevel_mod_mask(&self) -> Result<u32, ToolkitError> {
        let body = self.widget().get_toplevel()?.capture_typed_owned_body::<crate::window::Window>()?;
        Ok(body.as_ref().and_then(|b| b.downcast_ref::<crate::window::Window>()).map(crate::window::Window::accelerator_policy).unwrap_or_default().get_default_mod_mask())
    }

    fn handle_popup_key(&self, ev: &GdkEvent) -> Result<bool, ToolkitError> {
        if ev.get_event_type() != GdkEventType::KeyPress { return Ok(false); }
        let Some(key) = ev.get_keyval() else { return Ok(false); };
        let is = |ns: &[&str]| ns.iter().any(|n| crate::keysym::keyval_from_name(n) == key);
        let mods = ev.get_state().unwrap_or(0) & self.toplevel_mod_mask()?;
        let alt = mods == crate::accelerator::ACCEL_ALT;
        if alt && is(&["Down", "KP_Down"]) { self.emit_popup()?; return Ok(true); }
        if (alt && is(&["Up", "KP_Up"])) || (mods == 0 && is(&["Escape"])) { return self.emit_popdown(); }
        Ok(false)
    }

    fn handle_move_key(&self, ev: &GdkEvent) -> Result<bool, ToolkitError> {
        if ev.get_event_type() != GdkEventType::KeyPress { return Ok(false); }
        let Some(key) = ev.get_keyval() else { return Ok(false); };
        let scroll = [
            ("Up", RangeAction::StepUp), ("KP_Up", RangeAction::StepUp), ("Down", RangeAction::StepDown), ("KP_Down", RangeAction::StepDown),
            ("Page_Up", RangeAction::PageUp), ("KP_Page_Up", RangeAction::PageUp), ("Page_Down", RangeAction::PageDown), ("KP_Page_Down", RangeAction::PageDown),
            ("Home", RangeAction::Start), ("KP_Home", RangeAction::Start), ("End", RangeAction::End), ("KP_End", RangeAction::End),
        ].into_iter().find_map(|(n, s)| (crate::keysym::keyval_from_name(n) == key).then_some(s));
        let Some(scroll) = scroll else { return Ok(false); };
        if ev.get_state().unwrap_or(0) & self.toplevel_mod_mask()? != 0 { return Ok(false); }
        self.move_active(scroll)?;
        Ok(true)
    }

    pub fn set_row_separator_func(&self, sep: Option<ComboRowSeparator>) -> Result<(), ToolkitError> {
        self.writable()?;
        drop(self.0.st.separator.replace(sep));
        self.invalidate_popup();
        self.refresh_popup()
    }

    pub fn set_button_sensitivity(&self, s: ComboButtonSensitivity) -> Result<(), ToolkitError> {
        self.writable()?;
        if self.0.st.sensitivity.replace(s) != s { self.refresh_button()?; self.0.widget.notify_property("button-sensitivity"); }
        Ok(())
    }

    pub fn set_focus_on_click(&self, en: bool) -> Result<(), ToolkitError> {
        self.writable()?;
        self.0.widget.set_focus_on_click(en)?;
        self.0.button.set_focus_on_click(en)?;
        Ok(())
    }

    pub fn set_has_frame(&self, framed: bool) -> Result<(), ToolkitError> {
        self.writable()?;
        if self.0.has_frame.replace(framed) == framed { return Ok(()); }
        if let Some(e) = &self.0.entry { e.set_has_frame(framed); }
        self.0.button.set_relief(if framed { ButtonRelief::Normal } else { ButtonRelief::None })?;
        self.0.widget.notify_property("has-frame");
        Ok(())
    }

    pub fn set_popup_fixed_width(&self, v: bool) -> Result<(), ToolkitError> {
        self.writable()?;
        if self.0.popup_fixed_width.replace(v) == v { return Ok(()); }
        if !self.widget().is_destroyed() && self.get_popup_shown() { self.update_popup_width()?; }
        self.notify(ComboProperty::PopupFixedWidth);
        Ok(())
    }

    pub fn property(&self, p: ComboProperty) -> ComboPropertyValue {
        use {ComboProperty as P, ComboPropertyValue as V};
        match p {
            P::PopupFixedWidth => V::Bool(self.get_popup_fixed_width()), P::CellArea => V::CellArea(self.cell_area()),
            P::PopupShown => V::Bool(self.get_popup_shown()), P::WrapWidth => V::Number(self.get_wrap_width()),
            P::RowSpanColumn => V::Column(self.get_row_span_column()), P::ColumnSpanColumn => V::Column(self.get_column_span_column()),
        }
    }

    fn notify(&self, property: ComboProperty) {
        self.0.widget.notify_property(property.name());
        self.0.property_notify.emit(&ComboPropertyNotification { property, value: self.property(property) });
    }

    pub fn set_wrap_width(&self, w: usize) -> Result<(), ToolkitError> {
        self.writable()?;
        if self.0.st.wrap_width.replace(w) != w { self.refresh_popup()?; self.notify(ComboProperty::WrapWidth); }
        Ok(())
    }

    pub fn set_row_span_column(&self, col: Option<usize>) -> Result<(), ToolkitError> { self.set_span_column(&self.0.st.row_span, col, ComboProperty::RowSpanColumn) }
    pub fn set_column_span_column(&self, col: Option<usize>) -> Result<(), ToolkitError> { self.set_span_column(&self.0.st.column_span, col, ComboProperty::ColumnSpanColumn) }

    fn set_span_column(&self, slot: &Cell<Option<usize>>, col: Option<usize>, prop: ComboProperty) -> Result<(), ToolkitError> {
        self.writable()?;
        if let Some(c) = col { check_col_type(&self.get_model().ok_or_else(err_missing_model)?, c, ColumnType::I32)?; }
        if slot.replace(col) != col { self.refresh_popup()?; self.notify(prop); }
        Ok(())
    }

    fn update_popup_row_sensitivity(&self, req: &CellAreaApply) -> Result<(), ToolkitError> {
        if !self.get_model().is_some_and(|m| m.same_model(&req.model)) { return Ok(()); }
        let Some(popup) = self.0.st.popup.borrow().clone() else { return Ok(()); };
        let items: Vec<_> = popup.rows.borrow().iter().filter(|r| r.iter == req.iter && r.has_view).map(|r| r.item.clone()).collect();
        let Some(area) = self.cell_area().filter(|_| !items.is_empty()) else { return Ok(()); };
        let sens = area_sensitive(&area);
        for item in items { item.widget().set_sensitive(item.get_submenu().is_some() || sens)?; }
        Ok(())
    }

    fn ensure_popup(&self) -> Result<Rc<ComboPopup>, ToolkitError> {
        if let Some(p) = self.0.st.popup.borrow().clone() { return Ok(p); }
        let environment = MenuEnvironment::default();
        let menu = Menu::new(&environment)?;
        menu.attach_to_widget(&self.widget(), None)?;
        menu.set_property(MenuProperty::MenuTypeHint, MenuPropertyValue::TypeHint(GdkWindowTypeHint::Combo))?;
        let w = Rc::downgrade(&self.0);
        menu.widget().connect_changed(move |c| {
            if matches!(c, WidgetChange::Visible(_) | WidgetChange::Destroyed) {
                if let Some(i) = w.upgrade() { ComboBox(i).notify(ComboProperty::PopupShown); }
            }
        })?;
        let popup = Rc::new(ComboPopup {
            menu, scroll_handler: Cell::new(None), environment, rows: RefCell::new(Vec::new()),
            stamp: Cell::new(None), building: Cell::new(false), dirty: Cell::new(false), native: RefCell::new(None),
        });
        self.0.st.popup.replace(Some(popup.clone()));
        Ok(popup)
    }

    fn invalidate_popup(&self) { self.0.st.render_generation.set(self.0.st.render_generation.get() + 1); }

    fn refresh_popup(&self) -> Result<(), ToolkitError> {
        let popup = self.ensure_popup()?;
        if popup.building.replace(true) { popup.dirty.set(true); self.0.st.pending_sync.set(true); return Ok(()); }
        let res = loop {
            popup.dirty.set(false);
            let r = self.refresh_popup_contents(&popup);
            if !popup.dirty.get() { break r; }
        };
        popup.building.set(false);
        res
    }

    fn refresh_popup_contents(&self, popup: &ComboPopup) -> Result<(), ToolkitError> {
        let (model, wrap) = (self.get_model(), self.get_wrap_width());
        let stamp = ComboPopupStamp {
            model_generation: self.0.st.model_generation.get(),
            model_revision: model.as_ref().map(ColumnModel::revision),
            layout_revision: self.0.layout.revision(), wrap,
            row_span: self.get_row_span_column().filter(|_| wrap > 0),
            column_span: self.get_column_span_column().filter(|_| wrap > 0),
            render_generation: self.0.st.render_generation.get(),
        };
        if popup.stamp.get() == Some(stamp) { return Ok(()); }
        let Some(area) = self.cell_area() else { return Ok(()); };
        let staged = Menu::new(&popup.environment)?;
        let rows = match &model {
            Some(m) => { let mut b = ComboPopupBuild { combo: self, popup, model: m, area, rows: Vec::new() }; b.level(&staged, None)?; b.rows }
            None => Vec::new(),
        };
        popup.stamp.set(None);
        let shell = popup.menu.shell();
        for item in shell.items() { shell.remove(&item)?; }
        let grid = staged.attachments();
        for item in staged.shell().items() {
            let item = staged.shell().remove(&item)?;
            shell.append(&item)?;
            if let Some(r) = grid.iter().find(|r| r.item == item.id()) { popup.menu.attach(&item, r.left, r.right, r.top, r.bottom)?; }
        }
        drop(popup.rows.replace(rows));
        popup.stamp.set(Some(stamp));
        Ok(())
    }

    pub fn popup_menu(&self) -> Result<Menu, ToolkitError> { self.refresh_popup()?; Ok(self.ensure_popup()?.menu.clone()) }
    pub fn get_popup_shown(&self) -> bool {
        self.0.st.popup.borrow().as_ref().is_some_and(|p| !p.menu.widget().is_destroyed() && p.menu.widget().is_visible())
    }

    pub fn set_cell_render_context(&self, ctx: Option<CellRenderContext>) -> Result<(), ToolkitError> {
        self.invalidate_popup();
        self.0.st.render_context.replace(ctx.clone());
        if let Some(view) = &self.0.cell_view { view.set_render_context(ctx.map(|mut h| { h.widget = view.widget(); h }))?; }
        self.refresh_popup()
    }

    pub fn bind_popup_native(&self, native: &crate::window::WindowNative, parent: &crate::window::Window, context: &crate::context::MainContext) -> Result<MenuNativePopup, ToolkitError> {
        self.refresh_popup()?;
        let popup = self.ensure_popup()?;
        if !self.widget().get_toplevel()?.shares_state_with(&parent.widget()) { return Err(err_unrelated()); }
        native.owner().set_transient_for(Some(parent)).map_err(|e| ToolkitError::message(ErrorDomain::Entry, ErrorKind::InvalidArgument, format!("column combo: transient: {e:?}")))?;
        let binding = MenuNativePopup::bind(&popup.menu, native, context)?;
        popup.native.replace(Some(binding.clone()));
        Ok(binding)
    }

    pub fn popup(&self) -> Result<(), ToolkitError> { if self.widget().get_mapped() { self.emit_popup() } else { Ok(()) } }

    pub fn emit_popup(&self) -> Result<(), ToolkitError> {
        self.0.popup_requested.emit(self);
        if self.widget().is_destroyed() { return Ok(()); }
        let rt = self.widget().current_event_runtime()?;
        let dev = rt.as_ref().and_then(crate::context::EventRuntime::get_current_event_device)
            .or_else(|| self.widget().get_window()?.get_display().native_display()?.get_default_seat()?.get_pointer());
        match dev {
            Some(d) => self.popup_for_device(&d),
            None if self.widget().get_realized() => self.show_popup(),
            None => Ok(()),
        }
    }

    pub fn emit_popdown(&self) -> Result<bool, ToolkitError> {
        self.0.popdown_requested.emit_all(self);
        if self.widget().is_destroyed() || !self.get_popup_shown() { return Ok(false); }
        self.popdown()?;
        Ok(true)
    }

    fn content_width(&self) -> Result<i32, ToolkitError> {
        let nat = |e: ToolkitError| crate::menu::menu_native_error(e);
        let style = self.widget().get_style_context().map_err(nat)?.capture().map_err(nat)?.computed();
        Ok(crate::css_paint::css_gadget_content(style, self.widget().allocation()).map_err(nat)?.width)
    }

    fn popup_anchor(&self) -> WidgetState {
        match (&self.0.cell_view, &self.0.entry) { (Some(v), _) => v.widget(), (None, Some(e)) => e.widget(), _ => self.widget() }
    }

    fn update_popup_width(&self) -> Result<(), ToolkitError> {
        let Some(popup) = self.0.st.popup.borrow().clone() else { return Ok(()); };
        let menu = popup.menu.widget();
        menu.set_size_request(-1, -1);
        if self.get_wrap_width() > 0 { return Ok(()); }
        let req = menu.get_preferred_width().map_err(|e| ToolkitError::message(ErrorDomain::Entry, ErrorKind::InvalidArgument, format!("column combo: class: {e:?}")))?;
        let pref = if self.get_popup_fixed_width() { req.minimum } else { req.natural };
        menu.set_size_request(self.content_width()?.max(pref), -1);
        Ok(())
    }

    fn show_popup(&self) -> Result<(), ToolkitError> {
        self.refresh_popup()?;
        let popup = self.ensure_popup()?;
        if popup.menu.widget().is_visible() { return Ok(()); }
        if let Some(idx) = self.get_active()? { popup.menu.set_active(idx)?; }
        self.update_popup_width()?;
        self.place_popup(&popup)
    }

    fn place_popup(&self, popup: &ComboPopup) -> Result<(), ToolkitError> {
        if let Some(h) = popup.scroll_handler.take() { popup.menu.disconnect_popped_up(h); }
        let (menu, anchor) = (&popup.menu, self.popup_anchor());
        if self.get_wrap_width() > 0 || self.0.cell_view.is_none() {
            let hints = GdkAnchorHints::FLIP_Y.union(GdkAnchorHints::SLIDE).union(GdkAnchorHints::RESIZE);
            menu.set_property(MenuProperty::AnchorHints, MenuPropertyValue::AnchorHints(hints))?;
            menu.set_property(MenuProperty::RectAnchorDx, MenuPropertyValue::Integer(0))?;
            return menu.popup_at_widget(&anchor, GdkGravity::SouthWest, GdkGravity::NorthWest);
        }
        let items = menu.shell().items();
        let shown = |it: &MenuItem| it.widget().is_visible();
        let active = menu.get_active().filter(shown).or_else(|| items.iter().find(|it| shown(it)).cloned());
        let mut dy = COMBO_MENU_ANCHOR_DY;
        if let Some(act) = &active {
            let ht = |it: &MenuItem| it.widget().get_preferred_height().map(|s| s.minimum)
                .map_err(|e| ToolkitError::message(ErrorDomain::Entry, ErrorKind::InvalidArgument, format!("column combo: class: {e:?}")));
            for it in items.iter().take_while(|it| it.id() != act.id()) { if shown(it) { dy -= ht(it)?; } }
            dy -= ht(act)? / 2;
            menu.shell().select_item(act)?;
        }
        menu.set_property(MenuProperty::AnchorHints, MenuPropertyValue::AnchorHints(GdkAnchorHints::SLIDE.union(GdkAnchorHints::RESIZE)))?;
        menu.set_property(MenuProperty::RectAnchorDy, MenuPropertyValue::Integer(dy))?;
        popup.scroll_handler.set(Some(menu.connect_popped_up(|ev| { let _ = ev.menu.update_scroll_offset(&ev.geometry); })));
        menu.popup_at_widget(&anchor, GdkGravity::West, GdkGravity::NorthWest)
    }

    pub fn popup_for_device(&self, dev: &crate::gdk_device::GdkDevice) -> Result<(), ToolkitError> {
        if !self.widget().get_realized() { return Ok(()); }
        if self.widget().get_window().is_none_or(|w| w.get_display() != dev.get_display()) { return Err(err_unrelated()); }
        self.show_popup()
    }

    pub fn popdown(&self) -> Result<(), ToolkitError> {
        let Some(p) = self.0.st.popup.borrow().clone() else { return Ok(()); };
        match p.native.borrow().clone() { Some(n) => n.popdown(), None => p.menu.popdown() }
    }
}

fn area_sensitive(area: &CellArea) -> bool {
    let mut sens = false;
    area.foreach(|c| { sens |= c.get_sensitive(); sens });
    sens
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct ComboPopupStamp {
    model_generation: u64, model_revision: Option<u64>, layout_revision: u64,
    wrap: usize, row_span: Option<usize>, column_span: Option<usize>, render_generation: u64,
}

struct ComboPopupRow { iter: ColumnIter, item: MenuItem, has_view: bool, activation: Option<HandlerId> }
impl Drop for ComboPopupRow { fn drop(&mut self) { if let Some(h) = self.activation.take() { self.item.disconnect(h); } } }

struct ComboPopup {
    menu: Menu, scroll_handler: Cell<Option<HandlerId>>, environment: MenuEnvironment,
    rows: RefCell<Vec<ComboPopupRow>>, stamp: Cell<Option<ComboPopupStamp>>,
    building: Cell<bool>, dirty: Cell<bool>, native: RefCell<Option<MenuNativePopup>>,
}
impl Drop for ComboPopup {
    fn drop(&mut self) {
        if let Some(h) = self.scroll_handler.take() { self.menu.disconnect_popped_up(h); }
        let _ = self.menu.detach();
    }
}

struct ComboPopupBuild<'a> { combo: &'a ComboBox, popup: &'a ComboPopup, model: &'a ColumnModel, area: CellArea, rows: Vec<ComboPopupRow> }

impl ComboPopupBuild<'_> {
    fn level(&mut self, menu: &Menu, parent: Option<ColumnIter>) -> Result<(), ToolkitError> {
        let count = self.model.iter_n_children(parent.as_ref())?;
        let ctx = self.area.create_context();
        let mut occ: Vec<[u32; 4]> = menu.attachments().iter().map(|r| [r.left, r.right, r.top, r.bottom]).collect();
        let (mut siblings, mut has_sub) = (Vec::new(), false);
        for index in 0..count {
            let mut iter = ColumnIter::invalid();
            if !self.model.iter_nth_child(&mut iter, parent.as_ref(), index)? { break; }
            let row = if self.combo.is_separator(self.model, &iter) {
                ComboPopupRow { iter, item: SeparatorMenuItem::new()?.menu_item(), has_view: false, activation: None }
            } else { self.item_row(iter, &ctx, &mut has_sub)? };
            row.item.widget().show()?;
            if self.combo.get_wrap_width() > 0 {
                let cols = combo_popup_span(self.model, &iter, self.combo.get_column_span_column())?;
                let rows = combo_popup_span(self.model, &iter, self.combo.get_row_span_column())?;
                let r = self.grid_position(&occ, cols, rows)?;
                menu.attach(&row.item, r[0], r[1], r[2], r[3])?;
                occ.push(r);
            } else { menu.shell().append(&row.item)?; }
            siblings.push(row.item.clone());
            self.rows.push(row);
        }
        for item in siblings { item.set_reserve_indicator(has_sub)?; }
        Ok(())
    }

    fn item_row(&mut self, iter: ColumnIter, ctx: &CellAreaContext, has_sub: &mut bool) -> Result<ComboPopupRow, ToolkitError> {
        let view = CellView::new_with_context(&self.area, ctx)?;
        view.set_model(Some(self.model))?;
        view.set_displayed_row(Some(&self.model.get_path(&iter)?))?;
        if let Some(mut host) = self.combo.0.st.render_context.borrow().clone() {
            host.widget = view.widget();
            view.set_render_context(Some(host))?;
        }
        let children = self.model.iter_has_child(&iter)?;
        view.set_draw_sensitive(children)?;
        view.widget().show()?;
        let item = MenuItem::new()?;
        item.button().set_child(Some(&OwnedWidget::new(view)))?;
        if children {
            let sub = Menu::new(&self.popup.environment)?;
            self.level(&sub, Some(iter))?;
            item.set_submenu(Some(&sub))?;
            *has_sub = true;
        }
        self.area.apply_attributes(self.model, &iter, false, false)?;
        item.widget().set_sensitive(children || area_sensitive(&self.area))?;
        let (weak, model) = (Rc::downgrade(&self.combo.0), self.model.clone());
        let activation = item.connect_activate(move |it| {
            let Some(i) = weak.upgrade() else { return; };
            let c = ComboBox(i);
            if it.get_submenu().is_some() || !it.widget().is_sensitive()
                || !c.get_model().is_some_and(|m| m.same_model(&model)) || !model.iter_is_valid(&iter)
            { return; }
            let _ = c.select_user(iter).and_then(|()| c.popdown());
        });
        Ok(ComboPopupRow { iter, item, has_view: true, activation: Some(activation) })
    }

    fn grid_position(&self, occ: &[[u32; 4]], cols: u32, rows: u32) -> Result<[u32; 4], ToolkitError> {
        let wrap = u32::try_from(self.combo.get_wrap_width()).unwrap_or(u32::MAX);
        if cols == 0 || rows == 0 || cols > wrap { return Err(err_invalid_col()); }
        let (mut x, mut y) = (0, 0);
        if self.combo.get_row_span_column().is_none() && self.combo.get_column_span_column().is_none() {
            if let Some(p) = occ.last() { x = p[1]; y = p[2]; }
            if x + cols > wrap { x = 0; y += 1; }
            return Ok([x, x + cols, y, y + rows]);
        }
        loop {
            if x + cols > wrap { x = 0; y += 1; }
            if !occ.iter().any(|o| x + cols > o[0] && x < o[1] && y + rows > o[2] && y < o[3]) {
                return Ok([x, x + cols, y, y + rows]);
            }
            x += 1;
        }
    }
}

fn combo_popup_span(model: &ColumnModel, iter: &ColumnIter, col: Option<usize>) -> Result<u32, ToolkitError> {
    let Some(col) = col else { return Ok(1); };
    match model.get_value(iter, col)? { ColumnValue::I32(v) if v > 0 => Ok(v as u32), _ => Err(err_invalid_col()) }
}
fn check_col_type(model: &ColumnModel, col: usize, expected: ColumnType) -> Result<(), ToolkitError> {
    if model.get_column_type(col)? == expected { Ok(()) } else { Err(err_invalid_col()) }
}
fn column_combo_text(model: &ColumnModel, iter: &ColumnIter, col: usize) -> Result<Option<String>, ToolkitError> {
    match model.get_value(iter, col)? { ColumnValue::String(v) => Ok(v), _ => Err(err_invalid_col()) }
}

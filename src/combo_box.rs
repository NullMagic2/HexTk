//! Module: hex_toolkit::combo_box
//! Purpose: Own typed and column-backed combo selection, optional Entry, classic field and popup
//! vector rendering, dynamic monitor-clamped popup placement, and keyboard/pointer interaction.
//! Created: 2026-10-05
//! Architecture: Extends ComboBox and ComboBoxText with unified Standard, Editable, With-Icon,
//! and Disabled modes, theme-resolved Classic Light/Dark/Ocaso styles, and CPU/GPU overlay popups.

#![deny(unsafe_code)]

use crate::accessibility::AccessibleRole;
use crate::box_layout::BoxOrientation;
use crate::cell_area::{CellArea, CellAreaApply, CellAreaContext, CellAreaSource, CellView};
use crate::cell_renderer::{CellAttribute, CellLayout, CellRenderContext, CellRendererText};
use crate::color::{ProfiledColor, RgbProfile};
use crate::column_store::{ColumnIter, ColumnListStore, ColumnModel, ColumnSignalKind, ColumnType, ColumnValue};
use crate::effects::{EffectSettings, current_effect_settings};
use crate::entry::Entry;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::frame::{
    linear_gradient_paint, rounded_rect_path, snap_coord, snap_thickness, stroke_rounded_rect,
};
use crate::gdk_event::{GdkEvent, GdkEventType};
use crate::gdk_window::{GdkAnchorHints, GdkGravity, GdkWindowTypeHint};
use crate::geometry::{GdkRectangle, PixelRect};
use crate::handle::{RcHandle, WeakHandle};
use crate::identity::OwnerId;
use crate::image::{ImagePixels, ImageSnapshot};
use crate::list_model::{ListModel, ListRowHandle, ListRowSnapshot};
use crate::list_selection::{ListSelection, ListSelectionChangeKind, ListSelectionMode};
use crate::menu::{Menu, MenuEnvironment, MenuItem, MenuNativePopup, MenuProperty, MenuPropertyValue, SeparatorMenuItem};
use crate::range::RangeAction;
use crate::signal::{HandlerId, Signal};
use crate::surface::RgbaPixel;
use crate::text_attributes::TextFontDescription;
use crate::text_layout::{ShapedTextLayout, ShapedTextLayoutOptions, TextEllipsisOptions, TextEllipsizeMode};
use crate::text_run::{MissingGlyphPolicy, TextShapeDirection};
use crate::theme::{Theme, ThemeColor, ThemeVariant, current_theme};
use crate::tree_path::TreePath;
use crate::vector_path::{FlattenOptions, PathBuilder, PathCommand, PathFillRule, PathPoint};
use crate::vector_render::{
    VectorClipRect, VectorClippedPaintFill, VectorCompositing, VectorPaint, VectorPaintFill,
};
use crate::vector_stroke::{StrokeCap, StrokeGeometry, StrokeJoin, StrokeOptions};
use crate::widget::{
    Button, ButtonRelief, WidgetChange, WidgetClass, WidgetDraw, WidgetDrawContext, WidgetError,
    WidgetEvent, WidgetNativeClassFuture, WidgetState, WidgetStateFlags,
};
use crate::widget_box::WidgetBox;
use crate::widget_layout::{FrameShadowType, WidgetAxisSize, WidgetBaselines, WidgetLayoutAxis, WidgetLayoutDirection, WidgetRequestMode};
use crate::widget_object::{OwnedWidget, WidgetObject, collect_show_all_children};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const COMBO_FIELD_MIN_HEIGHT_PX: u32 = 36;
pub const COMBO_TOUCH_TARGET_PX: u32 = 44;
pub const COMBO_ARROW_WIDTH_PX: u32 = 35;
pub const COMBO_FIELD_PAD_H_PX: i32 = 12;
pub const COMBO_ICON_WIDTH_PX: i32 = 19;
pub const COMBO_ICON_HEIGHT_PX: i32 = 15;
pub const COMBO_ICON_TEXT_GAP_PX: i32 = 9;
pub const COMBO_POPUP_PADDING_PX: i32 = 4;
pub const COMBO_POPUP_ROW_MIN_HEIGHT_PX: i32 = 31;
pub const COMBO_POPUP_SEPARATOR_HEIGHT_PX: i32 = 9;
pub const COMBO_POPUP_MAX_HEIGHT_PX: i32 = 200;
pub const COMBO_POPUP_CORNER_EXTRA_PX: f64 = 2.0;

const COMBO_POPUP_ANCHOR_GAP_PX: i32 = 4;
const COMBO_POPUP_WORK_MARGIN_PX: i32 = 4;
const COMBO_FOCUS_CLIP_MARGIN_PX: i32 = 4;
const COMBO_TYPEAHEAD_TIMEOUT: Duration = Duration::from_millis(750);
const COMBO_WHEEL_STEP_PX: i32 = 31;
const COMBO_PAGE_STEP_ROWS: usize = 5;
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
        self.combo.shift_row_meta_removed(idx);
        Ok(true)
    }

    /// Appends a row with a leading icon (19x15 px slot) aligned identically in field and popup.
    pub fn append_with_icon(&self, id: Option<&str>, text: &str, icon: ComboIcon) -> Result<usize, ToolkitError> {
        let idx = self.combo.row_count();
        self.append(id, text)?;
        self.combo.set_row_icon(idx, Some(icon));
        Ok(idx)
    }

    /// Appends a disabled row that renders muted and is skipped by pointer and keyboard activation.
    pub fn append_disabled(&self, text: &str) -> Result<usize, ToolkitError> {
        let idx = self.combo.row_count();
        self.append(None, text)?;
        self.combo.set_row_sensitive(idx, false);
        Ok(idx)
    }

    /// Appends a non-interactive separator row to the popup list.
    pub fn append_separator(&self) -> Result<usize, ToolkitError> {
        let idx = self.combo.row_count();
        self.append(None, "")?;
        self.combo.set_row_separator(idx, true);
        Ok(idx)
    }

    pub fn set_text(&self, text: &str) -> Result<(), ToolkitError> {
        self.combo.set_text(text)
    }

    pub fn text(&self) -> String {
        self.combo.text()
    }

    pub fn set_touch_target(&self, enabled: bool) {
        self.combo.set_touch_target(enabled);
    }

    pub fn touch_target(&self) -> bool {
        self.combo.touch_target()
    }

    pub fn open_popup(&self) -> Result<(), ToolkitError> {
        self.combo.open_popup()
    }

    pub fn close_popup(&self) -> Result<(), ToolkitError> {
        self.combo.close_popup()
    }

    pub fn toggle_popup(&self) -> Result<(), ToolkitError> {
        self.combo.toggle_popup()
    }

    pub fn is_popup_open(&self) -> bool {
        self.combo.is_popup_open()
    }

    pub fn highlighted_index(&self) -> Option<usize> {
        self.combo.highlighted_index()
    }

    pub fn handle_key_press(&self, keyval: u32, modifiers: u32) -> Result<bool, ToolkitError> {
        self.combo.handle_key_press(keyval, modifiers)
    }

    pub fn click_field_at(&self, x: i32, y: i32) -> Result<bool, ToolkitError> {
        self.combo.click_field_at(x, y)
    }

    pub fn click_popup_at(&self, x: i32, y: i32) -> Result<bool, ToolkitError> {
        self.combo.click_popup_at(x, y)
    }

    pub fn scroll_popup(&self, delta_y: i32) -> i32 {
        self.combo.scroll_popup(delta_y)
    }

    pub fn popup_placement(&self) -> Option<ComboPopupPlacement> {
        self.combo.popup_placement()
    }

    pub fn set_allow_custom_values(&self, allow: bool) {
        self.combo.set_allow_custom_values(allow);
    }

    pub fn set_validator(&self, validator: Option<ComboValidator>) {
        self.combo.set_validator(validator);
    }

    pub fn validate_text(&self, text: &str) -> bool {
        self.combo.validate_text(text)
    }
}

/// Optional leading icon rendered inside a ComboBox field and its popup rows.
#[derive(Clone, Debug)]
pub enum ComboIcon {
    Folder { top: RgbaPixel, body: RgbaPixel, rim: RgbaPixel },
    Named(String),
    Pixels(Arc<ImagePixels>),
}

impl PartialEq for ComboIcon {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Folder { top: a1, body: b1, rim: c1 }, Self::Folder { top: a2, body: b2, rim: c2 }) => {
                a1 == a2 && b1 == b2 && c1 == c2
            }
            (Self::Named(a), Self::Named(b)) => a == b,
            (Self::Pixels(a), Self::Pixels(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

impl ComboIcon {
    pub const fn folder_gold() -> Self {
        Self::Folder {
            top: RgbaPixel::new(0xFF, 0xE3, 0xA0, 255),
            body: RgbaPixel::new(0xED, 0xAC, 0x43, 255),
            rim: RgbaPixel::new(0xB5, 0x77, 0x27, 255),
        }
    }

    pub const fn folder_azure() -> Self {
        Self::Folder {
            top: RgbaPixel::new(0xC5, 0xEA, 0xFF, 255),
            body: RgbaPixel::new(0x62, 0x9E, 0xE4, 255),
            rim: RgbaPixel::new(0x45, 0x73, 0xAE, 255),
        }
    }

    pub const fn folder_mint() -> Self {
        Self::Folder {
            top: RgbaPixel::new(0xBC, 0xF3, 0xE4, 255),
            body: RgbaPixel::new(0x5C, 0xB6, 0xA3, 255),
            rim: RgbaPixel::new(0x3D, 0x8B, 0x79, 255),
        }
    }

    pub const fn folder_lilac() -> Self {
        Self::Folder {
            top: RgbaPixel::new(0xDB, 0xCF, 0xFF, 255),
            body: RgbaPixel::new(0x9F, 0x86, 0xDC, 255),
            rim: RgbaPixel::new(0x7B, 0x5E, 0xBD, 255),
        }
    }

    pub fn from_name(name: impl Into<String>) -> Self {
        Self::Named(name.into())
    }

    pub fn from_pixels(pixels: Arc<ImagePixels>) -> Self {
        Self::Pixels(pixels)
    }
}

/// Direction chosen dynamically for a ComboBox popup relative to its field.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ComboPopupDirection {
    Below,
    Above,
}

/// Computed monitor-clamped popup geometry and vertical scroll bounds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ComboPopupPlacement {
    pub rect: GdkRectangle,
    pub direction: ComboPopupDirection,
    pub scrollable: bool,
    pub content_height: i32,
    pub max_scroll: i32,
}

/// Computes dynamic ComboBox popup placement clamped to work_area (prefers below, flips above).
pub fn compute_combo_popup_placement(
    anchor: GdkRectangle,
    work_area: GdkRectangle,
    popup_width: i32,
    content_height: i32,
    max_height: i32,
) -> ComboPopupPlacement {
    let margin = COMBO_POPUP_WORK_MARGIN_PX;
    let gap = COMBO_POPUP_ANCHOR_GAP_PX;
    let max_w = (work_area.width - margin * 2).max(1);
    let max_h = (work_area.height - margin * 2).max(1);
    let width = popup_width.max(anchor.width).max(1).min(max_w);
    let min_x = work_area.x + margin;
    let max_x = (work_area.x + work_area.width - margin - width).max(min_x);
    let x = anchor.x.clamp(min_x, max_x);

    let desired_h = content_height.max(COMBO_POPUP_ROW_MIN_HEIGHT_PX + COMBO_POPUP_PADDING_PX * 2).min(max_height.max(1)).min(max_h);
    let space_below = (work_area.y + work_area.height - margin) - (anchor.y + anchor.height + gap);
    let space_above = (anchor.y - gap) - (work_area.y + margin);

    let (direction, height, y) = if space_below >= desired_h || space_below >= space_above {
        let h = desired_h.min(space_below.max(COMBO_POPUP_ROW_MIN_HEIGHT_PX)).min(max_h);
        let y_min = work_area.y + margin;
        let y_max = (work_area.y + work_area.height - margin - h).max(y_min);
        let py = (anchor.y + anchor.height + gap).clamp(y_min, y_max);
        (ComboPopupDirection::Below, h, py)
    } else {
        let h = desired_h.min(space_above.max(COMBO_POPUP_ROW_MIN_HEIGHT_PX)).min(max_h);
        let y_min = work_area.y + margin;
        let y_max = (work_area.y + work_area.height - margin - h).max(y_min);
        let py = (anchor.y - gap - h).clamp(y_min, y_max);
        (ComboPopupDirection::Above, h, py)
    };

    let scrollable = content_height > height;
    let max_scroll = (content_height - height).max(0);
    ComboPopupPlacement {
        rect: GdkRectangle { x, y, width, height },
        direction,
        scrollable,
        content_height,
        max_scroll,
    }
}

/// Theme-resolved colors, corners, and effect switches for Classic ComboBox fields and popups.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ComboBoxStyle {
    pub corner_radius: f64,
    pub popup_radius: f64,
    pub stroke_width: f64,
    pub field_top: RgbaPixel,
    pub field_mid: RgbaPixel,
    pub field_bottom: RgbaPixel,
    pub field_border: RgbaPixel,
    pub field_border_hover: RgbaPixel,
    pub field_border_focus: RgbaPixel,
    pub field_focus_halo: RgbaPixel,
    pub field_inner_highlight: RgbaPixel,
    pub field_shadow: RgbaPixel,
    pub field_text: RgbaPixel,
    pub entry_bg: RgbaPixel,
    pub entry_inset_shadow: RgbaPixel,
    pub separator_dark: RgbaPixel,
    pub separator_light: RgbaPixel,
    pub chevron_normal: RgbaPixel,
    pub chevron_open: RgbaPixel,
    pub disabled_top: RgbaPixel,
    pub disabled_bottom: RgbaPixel,
    pub disabled_border: RgbaPixel,
    pub disabled_text: RgbaPixel,
    pub popup_bg: RgbaPixel,
    pub popup_border: RgbaPixel,
    pub popup_shadow_far: RgbaPixel,
    pub popup_shadow_near: RgbaPixel,
    pub popup_text: RgbaPixel,
    pub popup_text_disabled: RgbaPixel,
    pub popup_highlight_bg: RgbaPixel,
    pub popup_highlight_text: RgbaPixel,
    pub popup_checkmark: RgbaPixel,
    pub popup_separator: RgbaPixel,
    pub scrollbar_thumb: RgbaPixel,
    pub gradients_enabled: bool,
    pub shadows_enabled: bool,
    pub highlights_enabled: bool,
}

impl ComboBoxStyle {
    /// Resolves ComboBox styling for Classic Light, Classic Dark, or custom Ocaso themes.
    pub fn resolve(theme: &Theme, effects: &EffectSettings) -> Self {
        let is_dark = theme.variant == ThemeVariant::Dark;
        let defaults = Theme::for_variant(theme.variant);
        let custom_accent = theme.accent != defaults.accent;
        let custom_palette = theme.palette.surfaces.window != defaults.palette.surfaces.window
            || theme.palette.surfaces.popup != defaults.palette.surfaces.popup;

        let gradients_enabled = effects.effective_gradients().needs_gradient_pass();
        let shadows_enabled = effects.effective_shadows().needs_shadow_pass();
        let highlights_enabled = effects.effective_border_highlights().needs_rim_pass();
        let corner_radius = theme.metrics.sanitized().corner_radius;
        let popup_radius = if corner_radius <= 0.0 { 0.0 } else { corner_radius + COMBO_POPUP_CORNER_EXTRA_PX };
        let stroke_width = theme.metrics.sanitized().border_width.clamp(1.0, 4.0);

        let mut style = if is_dark {
            let acc = if custom_accent { theme.resolved_accent.base } else { ThemeColor::from_hex(0x4E76B8) };
            let acc_px = acc.pixel();
            Self {
                corner_radius,
                popup_radius,
                stroke_width,
                field_top: RgbaPixel::new(0x34, 0x39, 0x44, 255),
                field_mid: RgbaPixel::new(0x2D, 0x31, 0x3B, 255),
                field_bottom: RgbaPixel::new(0x25, 0x29, 0x32, 255),
                field_border: RgbaPixel::new(0x4A, 0x52, 0x64, 255),
                field_border_hover: acc.mix(ThemeColor::WHITE, 0.25).pixel(),
                field_border_focus: acc_px,
                field_focus_halo: RgbaPixel::new(acc_px.red, acc_px.green, acc_px.blue, 96),
                field_inner_highlight: RgbaPixel::new(0xFF, 0xFF, 0xFF, 30),
                field_shadow: RgbaPixel::new(0x05, 0x07, 0x0C, 72),
                field_text: RgbaPixel::new(0xEC, 0xEF, 0xF5, 255),
                entry_bg: RgbaPixel::new(0x16, 0x19, 0x22, 255),
                entry_inset_shadow: RgbaPixel::new(0x05, 0x07, 0x0C, 96),
                separator_dark: RgbaPixel::new(0x0C, 0x0F, 0x16, 160),
                separator_light: RgbaPixel::new(0xFF, 0xFF, 0xFF, 24),
                chevron_normal: RgbaPixel::new(0xD2, 0xD8, 0xE4, 255),
                chevron_open: acc.mix(ThemeColor::WHITE, 0.3).pixel(),
                disabled_top: RgbaPixel::new(0x25, 0x28, 0x31, 180),
                disabled_bottom: RgbaPixel::new(0x21, 0x24, 0x2C, 160),
                disabled_border: RgbaPixel::new(0x36, 0x3C, 0x4A, 255),
                disabled_text: RgbaPixel::new(0x6C, 0x74, 0x88, 255),
                popup_bg: RgbaPixel::new(0x23, 0x27, 0x32, 255),
                popup_border: RgbaPixel::new(0x48, 0x50, 0x62, 255),
                popup_shadow_far: RgbaPixel::new(0x05, 0x07, 0x0E, 128),
                popup_shadow_near: RgbaPixel::new(0x05, 0x07, 0x0E, 80),
                popup_text: RgbaPixel::new(0xEC, 0xEF, 0xF5, 255),
                popup_text_disabled: RgbaPixel::new(0x6C, 0x74, 0x88, 255),
                popup_highlight_bg: acc.mix(ThemeColor::from_hex(0x232732), 0.70).pixel(),
                popup_highlight_text: RgbaPixel::WHITE,
                popup_checkmark: acc.mix(ThemeColor::WHITE, 0.30).pixel(),
                popup_separator: RgbaPixel::new(0x48, 0x50, 0x62, 160),
                scrollbar_thumb: RgbaPixel::new(0x6E, 0x78, 0x8C, 180),
                gradients_enabled,
                shadows_enabled,
                highlights_enabled,
            }
        } else {
            let acc = if custom_accent { theme.resolved_accent.base } else { ThemeColor::from_hex(0x41659F) };
            let acc_px = acc.pixel();
            let hi_bg = ThemeColor::WHITE.mix(acc, 0.16).pixel();
            let hi_txt = if custom_accent { theme.resolved_accent.on_soft.pixel() } else { RgbaPixel::new(0x15, 0x2E, 0x52, 255) };
            Self {
                corner_radius,
                popup_radius,
                stroke_width,
                field_top: RgbaPixel::new(0xFF, 0xFF, 0xFF, 255),
                field_mid: RgbaPixel::new(0xF7, 0xF8, 0xFA, 255),
                field_bottom: RgbaPixel::new(0xE4, 0xE8, 0xEE, 255),
                field_border: RgbaPixel::new(0xA5, 0xAF, 0xBC, 255),
                field_border_hover: RgbaPixel::new(0x72, 0x8C, 0xAA, 255),
                field_border_focus: acc_px,
                field_focus_halo: RgbaPixel::new(acc_px.red, acc_px.green, acc_px.blue, 76),
                field_inner_highlight: RgbaPixel::WHITE,
                field_shadow: RgbaPixel::new(0x20, 0x27, 0x35, 24),
                field_text: RgbaPixel::new(0x26, 0x2E, 0x39, 255),
                entry_bg: RgbaPixel::WHITE,
                entry_inset_shadow: RgbaPixel::new(0x20, 0x27, 0x35, 25),
                separator_dark: RgbaPixel::new(0x87, 0x94, 0xA4, 82),
                separator_light: RgbaPixel::new(0xFF, 0xFF, 0xFF, 172),
                chevron_normal: RgbaPixel::new(0x26, 0x2E, 0x39, 255),
                chevron_open: acc_px,
                disabled_top: RgbaPixel::new(0xF2, 0xF4, 0xF6, 143),
                disabled_bottom: RgbaPixel::new(0xE6, 0xE9, 0xEF, 112),
                disabled_border: RgbaPixel::new(0xBC, 0xC3, 0xCE, 255),
                disabled_text: RgbaPixel::new(0x78, 0x80, 0x8B, 255),
                popup_bg: RgbaPixel::new(0xFD, 0xFD, 0xFE, 255),
                popup_border: RgbaPixel::new(0xA9, 0xB2, 0xBF, 255),
                popup_shadow_far: RgbaPixel::new(0x1F, 0x2C, 0x44, 69),
                popup_shadow_near: RgbaPixel::new(0x22, 0x2D, 0x41, 26),
                popup_text: RgbaPixel::new(0x25, 0x2F, 0x3E, 255),
                popup_text_disabled: RgbaPixel::new(0x81, 0x89, 0x97, 255),
                popup_highlight_bg: hi_bg,
                popup_highlight_text: hi_txt,
                popup_checkmark: acc_px,
                popup_separator: RgbaPixel::new(0xA9, 0xB2, 0xBF, 128),
                scrollbar_thumb: RgbaPixel::new(0x9A, 0xA4, 0xB4, 180),
                gradients_enabled,
                shadows_enabled,
                highlights_enabled,
            }
        };

        if custom_palette {
            style.popup_bg = theme.palette.surfaces.popup.pixel();
            style.entry_bg = theme.palette.surfaces.inset.pixel();
            style.field_border = theme.palette.borders.default.pixel();
            style.popup_border = theme.palette.borders.default.pixel();
            style.field_text = theme.palette.text.primary.pixel();
            style.popup_text = theme.palette.text.primary.pixel();
            style.disabled_text = theme.palette.text.disabled.pixel();
            style.popup_text_disabled = theme.palette.text.disabled.pixel();
        }

        style
    }

    pub fn current() -> Self {
        Self::resolve(&current_theme(), &current_effect_settings())
    }
}

pub type ComboValidator = Rc<dyn Fn(&str) -> bool>;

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
    fn can_draw_directly(&self) -> bool { true }
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { self.parent.map(w) }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { self.parent.unmap(w) }
    fwd_parent! {
        fn get_request_mode(&self, w: &WidgetState) -> WidgetRequestMode;
        fn get_preferred_width(&self, w: &WidgetState) -> WidgetAxisSize;
        fn get_preferred_width_for_height(&self, w: &WidgetState, h: i32) -> WidgetAxisSize;
        fn has_baseline_support(&self, w: &WidgetState) -> bool;
        fn direction_changed(&self, w: &WidgetState, prev: WidgetLayoutDirection) -> ();
    }

    fn get_preferred_height_and_baseline_for_width(&self, w: &WidgetState, width: i32) -> (WidgetAxisSize, WidgetBaselines) {
        let (mut sz, bl) = self.parent.get_preferred_height_and_baseline_for_width(w, width);
        if let Some(i) = self.owner.upgrade() {
            let floor = ComboBox(i).min_field_height();
            sz.minimum = sz.minimum.max(floor);
            sz.natural = sz.natural.max(floor);
        }
        (sz, bl)
    }

    fn get_preferred_height(&self, w: &WidgetState) -> WidgetAxisSize {
        let mut sz = self.parent.get_preferred_height(w);
        if let Some(i) = self.owner.upgrade() {
            let floor = ComboBox(i).min_field_height();
            sz.minimum = sz.minimum.max(floor);
            sz.natural = sz.natural.max(floor);
        }
        sz
    }

    fn get_preferred_height_for_width(&self, w: &WidgetState, width: i32) -> WidgetAxisSize {
        let mut sz = self.parent.get_preferred_height_for_width(w, width);
        if let Some(i) = self.owner.upgrade() {
            let floor = ComboBox(i).min_field_height();
            sz.minimum = sz.minimum.max(floor);
            sz.natural = sz.natural.max(floor);
        }
        sz
    }

    fn draw_checked(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        let Some(i) = self.owner.upgrade() else { return Ok(false); };
        let combo = ComboBox(i);
        combo.draw_classic_field(&draw.context)?;
        if let Some(entry) = &combo.0.entry {
            entry.widget().draw_checked(&draw.context)?;
        }
        Ok(false)
    }

    fn size_allocate(&self, w: &WidgetState, alloc: GdkRectangle, bl: i32) -> Result<(), ToolkitError> {
        self.parent.size_allocate(w, alloc, bl)?;
        if let Some(i) = self.owner.upgrade() {
            let c = ComboBox(i);
            c.allocate_classic_children(alloc, bl)?;
            if c.get_popup_shown() { let _ = c.update_popup_width(); }
        }
        Ok(())
    }

    fn destroy(&self, _: &WidgetState) { if let Some(i) = self.owner.upgrade() { ComboBox(i).retire_base(); } }

    fn key_press_event(&self, ev: &WidgetEvent) -> bool {
        let handled = ev.widget.key_event_default(ev);
        if handled || ev.widget.is_destroyed() { return handled; }
        let Some(i) = self.owner.upgrade() else { return false; };
        let c = ComboBox(i);
        if let Some(keyval) = ev.event.get_keyval() {
            let mods = ev.event.get_state().unwrap_or(0);
            if c.handle_key_press(keyval, mods).unwrap_or(false) {
                return true;
            }
        }
        c.handle_popup_key(&ev.event).and_then(|ok| if ok { Ok(true) } else { c.handle_move_key(&ev.event) }).unwrap_or(true)
    }
}

pub type ComboRowSeparator = Rc<dyn Fn(&ColumnModel, &ColumnIter) -> bool>;
pub type ComboEntryFormatter = Rc<dyn Fn(&ComboFormatRequest) -> Option<String>>;

#[derive(Default)]
struct ComboRowMeta {
    icons: HashMap<usize, ComboIcon>,
    disabled: HashMap<usize, bool>,
    separators: HashMap<usize, bool>,
}

#[derive(Default)]
struct ComboOverlayState {
    open: Cell<bool>,
    hovered: Cell<bool>,
    touch_target: Cell<bool>,
    highlighted: Cell<Option<usize>>,
    scroll_offset: Cell<i32>,
    last_placement: Cell<Option<ComboPopupPlacement>>,
    work_area_override: Cell<Option<GdkRectangle>>,
    allow_custom_values: Cell<bool>,
    validator: RefCell<Option<ComboValidator>>,
    typeahead_buffer: RefCell<String>,
    typeahead_last: Cell<Option<Instant>>,
    row_meta: RefCell<ComboRowMeta>,
}

#[derive(Default)]
struct ComboState {
    popup: RefCell<Option<Rc<ComboPopup>>>,
    overlay: ComboOverlayState,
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

#[doc(hidden)]
pub struct ColumnComboInner {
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

#[derive(Clone)]
pub struct WeakComboBox(Weak<ColumnComboInner>);

impl WeakComboBox {
    pub fn upgrade(&self) -> Option<ComboBox> {
        self.0.upgrade().map(ComboBox)
    }
}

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
        combo.0.st.overlay.allow_custom_values.set(with_entry);
        if let Ok(acc) = combo.widget().get_accessible() {
            acc.set_role(AccessibleRole::COMBO_BOX);
            acc.set_expanded(false);
        }
        let button = &combo.0.button;
        combo.0.body.pack_end(OwnedWidget::new(button.clone()), !with_entry, true, 0)?;
        let w = Rc::downgrade(&combo.0);
        combo.widget().connect_changed(move |c| { if let (WidgetChange::Destroyed, Some(i)) = (c, w.upgrade()) { ComboBox(i).retire_base(); } })?;
        button.widget().show()?;
        if let Some(e) = &combo.0.entry {
            e.set_has_frame(false);
            if let Ok(ctx) = e.widget().get_style_context() {
                let _ = ctx.add_class("combo-entry");
            }
            e.widget().show()?;
        }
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
        button.connect_clicked(move |_| {
            if let Some(i) = w.upgrade() {
                let c = ComboBox(i);
                let _ = c.toggle_popup();
            }
        })?;
        if let Some(e) = &combo.0.entry {
            combo.0.body.pack_start(OwnedWidget::new(e.clone()), true, true, 0)?;
            let w = Rc::downgrade(&combo.0);
            e.editable().connect_text_changed(move |_| {
                let Some(i) = w.upgrade() else { return; };
                if i.st.syncing.get() || i.widget.is_destroyed() { return; }
                let c = ComboBox(i);
                c.0.st.active.set(None);
                c.sync_accessible_state();
                c.emit_changed();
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
        if before.is_some_and(|it| !model.iter_is_valid(&it)) {
            self.0.st.active.set(None);
        }
        self.reconcile_overlay_indices();
        self.refresh_button()?;
        self.synchronize()?;
        let after = self.0.st.active.get();
        if before != after || (kind == ColumnSignalKind::RowDeleted && after.is_none()) {
            self.emit_changed();
        }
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
            let (Some(m), Some(it)) = (model.as_ref(), active) else {
                self.0.renderer.set_text(None)?;
                self.sync_accessible_state();
                return Ok(());
            };
            let text = self.format_entry_text(&m.get_string_from_iter(&it)?)?;
            self.0.renderer.set_text(text.as_deref())?;
            if let (Some(e), Some(t)) = (&self.0.entry, &text) { e.set_text(t)?; }
            self.sync_accessible_state();
            return Ok(());
        };
        if !match (view.get_model(), model.as_ref()) { (None, None) => true, (Some(a), Some(b)) => a.same_model(b), _ => false } {
            view.set_model(model.as_ref())?;
        }
        if let Some(m) = model.as_ref() { view.set_displayed_row(active.map(|it| m.get_path(&it)).transpose()?.as_ref())?; }
        self.sync_accessible_state();
        let _ = self.widget().queue_draw();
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
        self.0.st.overlay.open.get()
            || self.0.st.popup.borrow().as_ref().is_some_and(|p| !p.menu.widget().is_destroyed() && p.menu.widget().is_visible())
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
        self.close_popup()?;
        let Some(p) = self.0.st.popup.borrow().clone() else { return Ok(()); };
        match p.native.borrow().clone() { Some(n) => n.popdown(), None => p.menu.popdown() }
    }

    pub fn downgrade(&self) -> WeakComboBox {
        WeakComboBox(Rc::downgrade(&self.0))
    }

    pub fn row_count(&self) -> usize {
        self.get_model()
            .and_then(|m| m.iter_n_children(None).ok())
            .unwrap_or(0)
    }

    pub fn row_text(&self, index: usize) -> Option<String> {
        let model = self.get_model()?;
        let mut iter = ColumnIter::invalid();
        if !model.iter_nth_child(&mut iter, None, index).ok()? {
            return None;
        }
        let col = self.get_entry_text_column().unwrap_or(COMBO_TEXT_COLUMN);
        column_combo_text(&model, &iter, col).ok().flatten()
    }

    pub fn set_row_icon(&self, index: usize, icon: Option<ComboIcon>) {
        let mut meta = self.0.st.overlay.row_meta.borrow_mut();
        match icon {
            Some(i) => { meta.icons.insert(index, i); }
            None => { meta.icons.remove(&index); }
        }
        let _ = self.widget().queue_draw();
    }

    pub fn row_icon(&self, index: usize) -> Option<ComboIcon> {
        self.0.st.overlay.row_meta.borrow().icons.get(&index).cloned()
    }

    pub fn set_row_sensitive(&self, index: usize, sensitive: bool) {
        let mut meta = self.0.st.overlay.row_meta.borrow_mut();
        if sensitive {
            meta.disabled.remove(&index);
        } else {
            meta.disabled.insert(index, true);
        }
        let _ = self.widget().queue_draw();
    }

    pub fn row_sensitive_at(&self, index: usize) -> bool {
        if self.is_separator_at(index) {
            return false;
        }
        if self.0.st.overlay.row_meta.borrow().disabled.get(&index).copied().unwrap_or(false) {
            return false;
        }
        let Some(model) = self.get_model() else { return false; };
        let mut iter = ColumnIter::invalid();
        if !model.iter_nth_child(&mut iter, None, index).unwrap_or(false) {
            return false;
        }
        self.row_sensitive(&model, &iter).unwrap_or(true)
    }

    pub fn set_row_separator(&self, index: usize, separator: bool) {
        let mut meta = self.0.st.overlay.row_meta.borrow_mut();
        if separator {
            meta.separators.insert(index, true);
        } else {
            meta.separators.remove(&index);
        }
        let _ = self.widget().queue_draw();
    }

    pub fn is_separator_at(&self, index: usize) -> bool {
        if self.0.st.overlay.row_meta.borrow().separators.get(&index).copied().unwrap_or(false) {
            return true;
        }
        let Some(model) = self.get_model() else { return false; };
        let mut iter = ColumnIter::invalid();
        if !model.iter_nth_child(&mut iter, None, index).unwrap_or(false) {
            return false;
        }
        self.is_separator(&model, &iter)
    }

    fn shift_row_meta_removed(&self, removed: usize) {
        let mut meta = self.0.st.overlay.row_meta.borrow_mut();
        let shift_map = |old: &mut HashMap<usize, ComboIcon>| {
            let mut next = HashMap::new();
            for (k, v) in old.drain() {
                if k < removed { next.insert(k, v); } else if k > removed { next.insert(k - 1, v); }
            }
            *old = next;
        };
        let shift_flags = |old: &mut HashMap<usize, bool>| {
            let mut next = HashMap::new();
            for (k, v) in old.drain() {
                if k < removed { next.insert(k, v); } else if k > removed { next.insert(k - 1, v); }
            }
            *old = next;
        };
        shift_map(&mut meta.icons);
        shift_flags(&mut meta.disabled);
        shift_flags(&mut meta.separators);
    }

    pub fn text(&self) -> String {
        if let Some(e) = &self.0.entry {
            return e.get_text().unwrap_or_default();
        }
        self.get_active()
            .ok()
            .flatten()
            .and_then(|idx| self.row_text(idx))
            .unwrap_or_default()
    }

    pub fn set_text(&self, text: &str) -> Result<(), ToolkitError> {
        self.writable()?;
        if let Some(e) = &self.0.entry {
            if !self.validate_text(text) {
                return Err(ToolkitError::new(ErrorDomain::Entry, ErrorKind::InvalidText, "combo box: validation rejected"));
            }
            let matching = (0..self.row_count()).find(|&i| self.row_text(i).as_deref() == Some(text));
            if !self.allow_custom_values() && matching.is_none() {
                return Err(ToolkitError::new(ErrorDomain::Entry, ErrorKind::InvalidText, "combo box: custom value disallowed"));
            }
            self.0.st.syncing.set(true);
            let res = e.set_text(text);
            self.0.st.syncing.set(false);
            res?;
            if let Some(idx) = matching {
                self.set_active(Some(idx))?;
            } else {
                self.0.st.active.set(None);
                self.sync_accessible_state();
                self.emit_changed();
            }
            return Ok(());
        }
        let matching = (0..self.row_count()).find(|&i| self.row_text(i).as_deref() == Some(text) && self.row_sensitive_at(i));
        self.set_active(matching)
    }

    pub fn set_allow_custom_values(&self, allow: bool) {
        self.0.st.overlay.allow_custom_values.set(allow);
    }

    pub fn allow_custom_values(&self) -> bool {
        self.0.st.overlay.allow_custom_values.get()
    }

    pub fn set_validator(&self, validator: Option<ComboValidator>) {
        self.0.st.overlay.validator.replace(validator);
    }

    pub fn validate_text(&self, text: &str) -> bool {
        self.0
            .st
            .overlay
            .validator
            .borrow()
            .as_ref()
            .is_none_or(|f| f(text))
    }

    pub fn touch_target(&self) -> bool {
        self.0.st.overlay.touch_target.get()
    }

    pub fn set_touch_target(&self, enabled: bool) {
        if self.0.st.overlay.touch_target.replace(enabled) != enabled {
            let _ = self.widget().queue_resize();
        }
    }

    pub fn set_hovered(&self, hovered: bool) {
        let effective = hovered && self.widget().is_effectively_sensitive();
        if self.0.st.overlay.hovered.replace(effective) != effective {
            let _ = self.widget().queue_draw();
        }
    }

    pub fn is_hovered(&self) -> bool {
        self.0.st.overlay.hovered.get() && self.widget().is_effectively_sensitive()
    }

    pub fn set_work_area_override(&self, area: Option<GdkRectangle>) {
        self.0.st.overlay.work_area_override.set(area);
        if self.is_popup_open() {
            let _ = self.recompute_popup_placement(None);
        }
    }

    pub fn is_popup_open(&self) -> bool {
        self.0.st.overlay.open.get()
    }

    pub fn highlighted_index(&self) -> Option<usize> {
        self.0.st.overlay.highlighted.get()
    }

    pub fn set_highlighted_index(&self, index: Option<usize>) {
        let next = index.filter(|&i| i < self.row_count() && self.row_sensitive_at(i));
        if self.0.st.overlay.highlighted.replace(next) != next {
            if let Some(idx) = next {
                self.ensure_row_visible(idx);
            }
            let _ = self.queue_toplevel_draw();
        }
    }

    pub fn popup_scroll_offset(&self) -> i32 {
        self.0.st.overlay.scroll_offset.get()
    }

    pub fn popup_placement(&self) -> Option<ComboPopupPlacement> {
        if self.is_popup_open() {
            self.0.st.overlay.last_placement.get()
        } else {
            None
        }
    }

    pub fn open_popup(&self) -> Result<(), ToolkitError> {
        self.writable()?;
        if !self.widget().is_effectively_sensitive() {
            return Ok(());
        }
        if self.row_count() == 0 {
            return Ok(());
        }
        if self.0.st.overlay.open.replace(true) {
            return Ok(());
        }
        let initial = self
            .get_active()?
            .filter(|&i| self.row_sensitive_at(i))
            .or_else(|| self.first_enabled_row());
        self.0.st.overlay.highlighted.set(initial);
        self.0.st.overlay.scroll_offset.set(0);
        let _ = self.recompute_popup_placement(None);
        if let Some(idx) = initial {
            self.ensure_row_visible(idx);
        }
        if let Some(win) = self.enclosing_window() {
            win.set_active_combo_popup(Some(self.downgrade()));
        }
        self.sync_accessible_state();
        self.notify(ComboProperty::PopupShown);
        let _ = self.queue_toplevel_draw();
        Ok(())
    }

    pub fn close_popup(&self) -> Result<(), ToolkitError> {
        if !self.0.st.overlay.open.replace(false) {
            return Ok(());
        }
        self.0.st.overlay.last_placement.set(None);
        if let Some(win) = self.enclosing_window() {
            win.clear_active_combo_popup(&self.widget());
        }
        self.restore_field_focus();
        self.sync_accessible_state();
        self.notify(ComboProperty::PopupShown);
        let _ = self.queue_toplevel_draw();
        Ok(())
    }

    pub fn toggle_popup(&self) -> Result<(), ToolkitError> {
        if self.is_popup_open() {
            self.close_popup()
        } else {
            self.open_popup()
        }
    }

    pub fn scroll_popup(&self, delta_y: i32) -> i32 {
        if !self.is_popup_open() {
            return 0;
        }
        let max_scroll = self
            .0
            .st
            .overlay
            .last_placement
            .get()
            .map_or(0, |p| p.max_scroll);
        let next = (self.0.st.overlay.scroll_offset.get() + delta_y).clamp(0, max_scroll);
        if self.0.st.overlay.scroll_offset.replace(next) != next {
            let _ = self.queue_toplevel_draw();
        }
        next
    }

    pub fn scroll_popup_wheel(&self, steps: i32) -> i32 {
        self.scroll_popup(steps.saturating_mul(COMBO_WHEEL_STEP_PX))
    }

    /// Handles a pointer click at window/local coordinates on the combo field.
    pub fn click_field_at(&self, x: i32, y: i32) -> Result<bool, ToolkitError> {
        if !self.widget().is_effectively_sensitive() {
            return Ok(false);
        }
        let alloc = self.widget().allocation();
        if x < alloc.x || x >= alloc.x + alloc.width || y < alloc.y || y >= alloc.y + alloc.height {
            return Ok(false);
        }
        if let Some(entry) = &self.0.entry {
            let arrow = self.arrow_rect(alloc);
            if x >= arrow.x && x < arrow.x + arrow.width {
                self.toggle_popup()?;
                return Ok(true);
            }
            if self.is_popup_open() {
                self.close_popup()?;
            }
            let _ = entry.widget().grab_focus();
            return Ok(true);
        }
        self.toggle_popup()?;
        Ok(true)
    }

    /// Handles a pointer hover inside an open popup; updates highlight without committing selection.
    pub fn hover_popup_at(&self, x: i32, y: i32) -> Option<usize> {
        if !self.is_popup_open() {
            return None;
        }
        let row = self.popup_row_at(x, y);
        if let Some(idx) = row
            && self.row_sensitive_at(idx)
        {
            self.set_highlighted_index(Some(idx));
            return Some(idx);
        }
        None
    }

    /// Handles a pointer click while popup is open; commits enabled row or dismisses on outside click.
    pub fn click_popup_at(&self, x: i32, y: i32) -> Result<bool, ToolkitError> {
        if !self.is_popup_open() {
            return Ok(false);
        }
        let Some(placement) = self.0.st.overlay.last_placement.get() else {
            self.close_popup()?;
            return Ok(false);
        };
        let r = placement.rect;
        let inside = x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height;
        if !inside {
            self.close_popup()?;
            return Ok(true);
        }
        if let Some(idx) = self.popup_row_at(x, y)
            && self.row_sensitive_at(idx)
        {
            self.commit_row_and_close(idx)?;
            return Ok(true);
        }
        Ok(true)
    }

    /// Dismisses an open popup due to an outside click without committing the highlighted option.
    pub fn click_outside_popup(&self) -> Result<bool, ToolkitError> {
        if !self.is_popup_open() {
            return Ok(false);
        }
        self.close_popup()?;
        Ok(true)
    }

    /// Handles keyboard navigation, commitment, dismissal, and prefix type-ahead search.
    pub fn handle_key_press(&self, keyval: u32, modifiers: u32) -> Result<bool, ToolkitError> {
        if !self.widget().is_effectively_sensitive() {
            return Ok(false);
        }
        let is = |name: &str| keyval == crate::keysym::keyval_from_name(name);
        let alt = (modifiers & crate::accelerator::ACCEL_ALT) != 0;
        let ctrl_or_super = (modifiers
            & (crate::accelerator::ACCEL_CONTROL
                | crate::accelerator::ACCEL_SUPER
                | crate::accelerator::ACCEL_META))
            != 0;

        if alt && (is("Down") || is("KP_Down")) {
            self.open_popup()?;
            return Ok(true);
        }
        if alt && (is("Up") || is("KP_Up")) {
            self.close_popup()?;
            return Ok(true);
        }

        if self.is_popup_open() {
            if is("Escape") {
                self.close_popup()?;
                return Ok(true);
            }
            if is("Return") || is("KP_Enter") || (!self.get_has_entry() && (is("space") || is("KP_Space"))) {
                if let Some(idx) = self.highlighted_index().filter(|&i| self.row_sensitive_at(i)) {
                    self.commit_row_and_close(idx)?;
                } else {
                    self.close_popup()?;
                }
                return Ok(true);
            }
            if is("Down") || is("KP_Down") {
                let next = self.step_enabled_row(self.highlighted_index(), 1);
                if next.is_some() { self.set_highlighted_index(next); }
                return Ok(true);
            }
            if is("Up") || is("KP_Up") {
                let next = self.step_enabled_row(self.highlighted_index(), -1);
                if next.is_some() { self.set_highlighted_index(next); }
                return Ok(true);
            }
            if is("Home") || is("KP_Home") {
                self.set_highlighted_index(self.first_enabled_row());
                return Ok(true);
            }
            if is("End") || is("KP_End") {
                self.set_highlighted_index(self.last_enabled_row());
                return Ok(true);
            }
            if is("Page_Down") || is("KP_Page_Down") {
                let next = self.page_enabled_row(self.highlighted_index(), COMBO_PAGE_STEP_ROWS as isize);
                if next.is_some() { self.set_highlighted_index(next); }
                return Ok(true);
            }
            if is("Page_Up") || is("KP_Page_Up") {
                let next = self.page_enabled_row(self.highlighted_index(), -(COMBO_PAGE_STEP_ROWS as isize));
                if next.is_some() { self.set_highlighted_index(next); }
                return Ok(true);
            }
            if !self.get_has_entry() && !ctrl_or_super && !alt
                && let Some(ch) = crate::keysym::keyval_to_unicode(keyval)
                && !ch.is_control()
            {
                return Ok(self.typeahead_search(ch, true)?);
            }
            return Ok(false);
        }

        // Closed state interactions.
        if !self.get_has_entry() && (is("space") || is("KP_Space") || is("Return") || is("KP_Enter")) {
            self.open_popup()?;
            return Ok(true);
        }
        if is("Down") || is("KP_Down") {
            if let Some(next) = self.step_enabled_row(self.get_active()?, 1) {
                self.set_active(Some(next))?;
            }
            return Ok(true);
        }
        if is("Up") || is("KP_Up") {
            if let Some(next) = self.step_enabled_row(self.get_active()?, -1) {
                self.set_active(Some(next))?;
            }
            return Ok(true);
        }
        if !self.get_has_entry() && (is("Home") || is("KP_Home")) {
            if let Some(first) = self.first_enabled_row() { self.set_active(Some(first))?; }
            return Ok(true);
        }
        if !self.get_has_entry() && (is("End") || is("KP_End")) {
            if let Some(last) = self.last_enabled_row() { self.set_active(Some(last))?; }
            return Ok(true);
        }
        if !self.get_has_entry() && !ctrl_or_super && !alt
            && let Some(ch) = crate::keysym::keyval_to_unicode(keyval)
            && !ch.is_control()
        {
            return Ok(self.typeahead_search(ch, false)?);
        }
        Ok(false)
    }

    fn typeahead_search(&self, ch: char, highlight_only: bool) -> Result<bool, ToolkitError> {
        let now = Instant::now();
        let reset = self
            .0
            .st
            .overlay
            .typeahead_last
            .get()
            .is_none_or(|prev| now.duration_since(prev) > COMBO_TYPEAHEAD_TIMEOUT);
        self.0.st.overlay.typeahead_last.set(Some(now));
        let query = {
            let mut buf = self.0.st.overlay.typeahead_buffer.borrow_mut();
            if reset {
                buf.clear();
            }
            for lc in ch.to_lowercase() {
                buf.push(lc);
            }
            buf.clone()
        };
        let count = self.row_count();
        let find_prefix = |prefix: &str| {
            (0..count).find(|&i| {
                self.row_sensitive_at(i)
                    && self
                        .row_text(i)
                        .is_some_and(|t| t.to_lowercase().starts_with(prefix))
            })
        };
        let found = find_prefix(&query).or_else(|| {
            let single: String = ch.to_lowercase().collect();
            let m = find_prefix(&single);
            if m.is_some() {
                *self.0.st.overlay.typeahead_buffer.borrow_mut() = single;
            }
            m
        });
        if let Some(idx) = found {
            if highlight_only {
                self.set_highlighted_index(Some(idx));
            } else {
                self.set_active(Some(idx))?;
            }
            return Ok(true);
        }
        Ok(false)
    }

    fn commit_row_and_close(&self, idx: usize) -> Result<(), ToolkitError> {
        if self.get_active()? != Some(idx) {
            self.set_active(Some(idx))?;
        } else if let (Some(e), Some(txt)) = (&self.0.entry, self.row_text(idx)) {
            self.0.st.syncing.set(true);
            let _ = e.set_text(&txt);
            self.0.st.syncing.set(false);
        }
        self.close_popup()
    }

    fn restore_field_focus(&self) {
        if let Some(e) = &self.0.entry {
            let _ = e.widget().grab_focus();
        } else {
            let _ = self.widget().grab_focus();
        }
    }

    fn first_enabled_row(&self) -> Option<usize> {
        (0..self.row_count()).find(|&i| self.row_sensitive_at(i))
    }

    fn last_enabled_row(&self) -> Option<usize> {
        (0..self.row_count()).rev().find(|&i| self.row_sensitive_at(i))
    }

    fn step_enabled_row(&self, current: Option<usize>, delta: isize) -> Option<usize> {
        let count = self.row_count();
        if count == 0 {
            return None;
        }
        let mut cursor = match current {
            Some(c) => c as isize + delta,
            None => if delta >= 0 { 0 } else { count as isize - 1 },
        };
        while cursor >= 0 && (cursor as usize) < count {
            let idx = cursor as usize;
            if self.row_sensitive_at(idx) {
                return Some(idx);
            }
            cursor += delta;
        }
        None
    }

    fn page_enabled_row(&self, current: Option<usize>, step: isize) -> Option<usize> {
        let count = self.row_count();
        if count == 0 {
            return None;
        }
        let target = match current {
            Some(c) => (c as isize + step).clamp(0, count as isize - 1) as usize,
            None => if step >= 0 { 0 } else { count - 1 },
        };
        if self.row_sensitive_at(target) {
            return Some(target);
        }
        let dir = if step >= 0 { 1 } else { -1 };
        self.step_enabled_row(Some(target), dir)
            .or_else(|| self.step_enabled_row(Some(target), -dir))
    }

    fn reconcile_overlay_indices(&self) {
        let count = self.row_count();
        if let Some(hi) = self.0.st.overlay.highlighted.get()
            && (hi >= count || !self.row_sensitive_at(hi))
        {
            self.0.st.overlay.highlighted.set(self.first_enabled_row());
        }
        if self.is_popup_open() {
            if count == 0 {
                let _ = self.close_popup();
            } else {
                let _ = self.recompute_popup_placement(None);
                let max_s = self.0.st.overlay.last_placement.get().map_or(0, |p| p.max_scroll);
                let cur = self.0.st.overlay.scroll_offset.get();
                if cur > max_s {
                    self.0.st.overlay.scroll_offset.set(max_s);
                }
            }
        }
    }

    fn sync_accessible_state(&self) {
        if let Ok(acc) = self.widget().get_accessible() {
            acc.set_expanded(self.is_popup_open());
            let txt = self.text();
            acc.set_value(if txt.is_empty() { None } else { Some(txt.as_str()) });
        }
    }

    fn min_field_height(&self) -> i32 {
        let theme_hit = current_theme().metrics.sanitized().min_hit_target;
        if self.touch_target() || theme_hit >= COMBO_TOUCH_TARGET_PX as i32 {
            COMBO_TOUCH_TARGET_PX as i32
        } else {
            COMBO_FIELD_MIN_HEIGHT_PX as i32
        }
    }

    fn arrow_width(&self) -> i32 {
        if self.touch_target() || current_theme().metrics.sanitized().min_hit_target >= COMBO_TOUCH_TARGET_PX as i32 {
            COMBO_TOUCH_TARGET_PX as i32
        } else {
            COMBO_ARROW_WIDTH_PX as i32
        }
    }

    fn popup_row_height(&self) -> i32 {
        if self.touch_target() || current_theme().metrics.sanitized().min_hit_target >= COMBO_TOUCH_TARGET_PX as i32 {
            COMBO_TOUCH_TARGET_PX as i32
        } else {
            COMBO_POPUP_ROW_MIN_HEIGHT_PX
        }
    }

    fn row_height_at(&self, index: usize) -> i32 {
        if self.is_separator_at(index) {
            COMBO_POPUP_SEPARATOR_HEIGHT_PX
        } else {
            self.popup_row_height()
        }
    }

    fn popup_content_height(&self) -> i32 {
        let mut h = COMBO_POPUP_PADDING_PX * 2;
        for i in 0..self.row_count() {
            h += self.row_height_at(i);
        }
        h
    }

    fn row_y_span(&self, target: usize) -> (i32, i32) {
        let mut y = COMBO_POPUP_PADDING_PX;
        for i in 0..target {
            y += self.row_height_at(i);
        }
        (y, y + self.row_height_at(target))
    }

    fn ensure_row_visible(&self, index: usize) {
        let Some(p) = self.0.st.overlay.last_placement.get() else { return; };
        if !p.scrollable {
            self.0.st.overlay.scroll_offset.set(0);
            return;
        }
        let (ry0, ry1) = self.row_y_span(index);
        let mut off = self.0.st.overlay.scroll_offset.get();
        let view_h = p.rect.height;
        if ry0 - COMBO_POPUP_PADDING_PX < off {
            off = (ry0 - COMBO_POPUP_PADDING_PX).max(0);
        } else if ry1 + COMBO_POPUP_PADDING_PX > off + view_h {
            off = (ry1 + COMBO_POPUP_PADDING_PX - view_h).min(p.max_scroll);
        }
        self.0.st.overlay.scroll_offset.set(off.clamp(0, p.max_scroll));
    }

    fn popup_row_at(&self, x: i32, y: i32) -> Option<usize> {
        let p = self.0.st.overlay.last_placement.get()?;
        let r = p.rect;
        if x < r.x + COMBO_POPUP_PADDING_PX
            || x >= r.x + r.width - COMBO_POPUP_PADDING_PX
            || y < r.y + COMBO_POPUP_PADDING_PX
            || y >= r.y + r.height - COMBO_POPUP_PADDING_PX
        {
            return None;
        }
        let local_y = (y - r.y) + self.0.st.overlay.scroll_offset.get();
        let mut cursor = COMBO_POPUP_PADDING_PX;
        for i in 0..self.row_count() {
            let rh = self.row_height_at(i);
            if local_y >= cursor && local_y < cursor + rh {
                return Some(i);
            }
            cursor += rh;
        }
        None
    }

    fn arrow_rect(&self, alloc: GdkRectangle) -> GdkRectangle {
        let aw = self.arrow_width().min(alloc.width);
        let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
        GdkRectangle {
            x: if rtl { alloc.x } else { alloc.x + alloc.width - aw },
            y: alloc.y,
            width: aw,
            height: alloc.height,
        }
    }

    fn enclosing_window(&self) -> Option<crate::window::Window> {
        let top = self.widget().get_toplevel().ok()?;
        let owned = top.capture_typed_owned_body::<crate::window::Window>().ok()??;
        owned.downcast_ref::<crate::window::Window>().cloned()
    }

    fn queue_toplevel_draw(&self) -> Result<(), ToolkitError> {
        let _ = self.widget().queue_draw();
        if let Some(w) = self.enclosing_window() {
            let _ = w.widget().queue_draw();
        }
        Ok(())
    }

    fn recompute_popup_placement(&self, fallback_window: Option<GdkRectangle>) -> ComboPopupPlacement {
        let anchor = self.widget().allocation();
        let work_area = self
            .0
            .st
            .overlay
            .work_area_override
            .get()
            .or(fallback_window)
            .or_else(|| self.enclosing_window().map(|w| w.widget().allocation()))
            .filter(|r| r.width > 0 && r.height > 0)
            .unwrap_or(GdkRectangle { x: 0, y: 0, width: 1024, height: 768 });
        let content_h = self.popup_content_height();
        let placement = compute_combo_popup_placement(
            anchor,
            work_area,
            anchor.width,
            content_h,
            COMBO_POPUP_MAX_HEIGHT_PX,
        );
        self.0.st.overlay.last_placement.set(Some(placement));
        let cur_scroll = self.0.st.overlay.scroll_offset.get();
        let clamped_scroll = if placement.scrollable {
            cur_scroll.clamp(0, placement.max_scroll)
        } else {
            0
        };
        self.0.st.overlay.scroll_offset.set(clamped_scroll);
        placement
    }

    fn allocate_classic_children(&self, alloc: GdkRectangle, bl: i32) -> Result<(), ToolkitError> {
        let aw = self.arrow_width().min(alloc.width);
        let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
        if let Some(entry) = &self.0.entry {
            let entry_w = (alloc.width - aw - 2).max(1);
            let entry_x = if rtl { alloc.x + aw + 1 } else { alloc.x + 1 };
            let entry_rect = GdkRectangle {
                x: entry_x,
                y: alloc.y + 1,
                width: entry_w,
                height: (alloc.height - 2).max(1),
            };
            entry.widget().size_allocate_with_baseline(entry_rect, bl)?;
            let btn_rect = self.arrow_rect(alloc);
            self.0.button.widget().size_allocate_with_baseline(btn_rect, bl)?;
        }
        let clip = GdkRectangle {
            x: alloc.x.saturating_sub(COMBO_FOCUS_CLIP_MARGIN_PX),
            y: alloc.y.saturating_sub(COMBO_FOCUS_CLIP_MARGIN_PX),
            width: alloc.width.saturating_add(COMBO_FOCUS_CLIP_MARGIN_PX * 2),
            height: alloc.height.saturating_add(COMBO_FOCUS_CLIP_MARGIN_PX * 2),
        };
        let _ = self.widget().set_allocation_clip(clip);
        Ok(())
    }

    fn draw_classic_field(&self, ctx: &WidgetDrawContext) -> Result<(), ToolkitError> {
        let alloc = self.widget().allocation();
        if alloc.width <= 0 || alloc.height <= 0 {
            return Ok(());
        }
        let expanded = PixelRect::new(
            i64::from(alloc.x - COMBO_FOCUS_CLIP_MARGIN_PX),
            i64::from(alloc.y - COMBO_FOCUS_CLIP_MARGIN_PX),
            (alloc.width + COMBO_FOCUS_CLIP_MARGIN_PX * 2) as u32,
            (alloc.height + COMBO_FOCUS_CLIP_MARGIN_PX * 2) as u32,
        )?;
        let Some(visible) = ctx.clip.intersection(expanded) else {
            return Ok(());
        };
        let clip = Some(VectorClipRect::from_rect(visible)?);
        let style = ComboBoxStyle::current();
        let scale = ctx.device_scale();
        let s = snap_thickness(style.stroke_width, scale);
        let x = snap_coord(f64::from(alloc.x), scale);
        let y = snap_coord(f64::from(alloc.y), scale);
        let w = (snap_coord(f64::from(alloc.x + alloc.width), scale) - x).max(2.0);
        let h = (snap_coord(f64::from(alloc.y + alloc.height), scale) - y).max(2.0);
        let r = style.corner_radius.clamp(0.0, (w.min(h) * 0.5).max(0.0));

        let flags = self.widget().get_state_flags();
        let sensitive = !flags.contains(WidgetStateFlags::INSENSITIVE) && self.widget().is_effectively_sensitive();
        let open = sensitive && self.is_popup_open();
        let entry_focused = self.0.entry.as_ref().is_some_and(|e| e.widget().is_focus());
        let focused = sensitive && (open || entry_focused || self.widget().is_focus() || flags.contains(WidgetStateFlags::FOCUSED));
        let hovered = sensitive && (self.is_hovered() || flags.contains(WidgetStateFlags::PRELIGHT));
        let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
        let editable = self.0.entry.is_some();
        let aw = f64::from(self.arrow_width().min(alloc.width));

        let mut fills = Vec::with_capacity(14);

        // 1. Subtle drop shadow below field.
        if sensitive && style.shadows_enabled && style.field_shadow.alpha > 0 {
            let sh = rounded_rect_path(x, y + 1.5, w, h, [r; 4])?;
            fills.push(VectorClippedPaintFill {
                fill: VectorPaintFill {
                    path: Arc::new(sh),
                    rule: PathFillRule::NonZero,
                    paint: VectorPaint::Solid(ProfiledColor::from_pixel(style.field_shadow, RgbProfile::Srgb)),
                },
                clip,
            });
        }

        // 2. Soft focus/open outer ring (2 px accent at 30%).
        if focused && style.field_focus_halo.alpha > 0 {
            let halo = stroke_rounded_rect(x - 1.0, y - 1.0, w + 2.0, h + 2.0, [r + 1.0; 4], 2.0)?;
            fills.push(VectorClippedPaintFill {
                fill: VectorPaintFill {
                    path: Arc::new(halo),
                    rule: PathFillRule::NonZero,
                    paint: VectorPaint::Solid(ProfiledColor::from_pixel(style.field_focus_halo, RgbProfile::Srgb)),
                },
                clip,
            });
        }

        // 3. Outer field face fill (classic button gradient or muted disabled face).
        let face_path = Arc::new(rounded_rect_path(x + s * 0.5, y + s * 0.5, (w - s).max(1.0), (h - s).max(1.0), [(r - s * 0.5).max(0.0); 4])?);
        let face_paint = if !sensitive {
            if style.gradients_enabled {
                linear_gradient_paint(x, y, x, y + h, &[(0.0, style.disabled_top), (1.0, style.disabled_bottom)])?
            } else {
                VectorPaint::Solid(ProfiledColor::from_pixel(style.disabled_bottom, RgbProfile::Srgb))
            }
        } else if style.gradients_enabled {
            linear_gradient_paint(
                x,
                y,
                x,
                y + h,
                &[(0.0, style.field_top), (0.46, style.field_mid), (1.0, style.field_bottom)],
            )?
        } else {
            VectorPaint::Solid(ProfiledColor::from_pixel(style.field_mid, RgbProfile::Srgb))
        };
        fills.push(VectorClippedPaintFill {
            fill: VectorPaintFill { path: face_path, rule: PathFillRule::NonZero, paint: face_paint },
            clip,
        });

        // 4. Editable inset white entry region with subtle top inset shadow.
        if editable && sensitive {
            let ir = (r - s).max(0.0);
            let (ex, ew, radii) = if rtl {
                (x + aw, (w - aw - s).max(1.0), [0.0, ir, ir, 0.0])
            } else {
                (x + s, (w - aw - s).max(1.0), [ir, 0.0, 0.0, ir])
            };
            let entry_rect = rounded_rect_path(ex, y + s, ew, (h - s * 2.0).max(1.0), radii)?;
            fills.push(VectorClippedPaintFill {
                fill: VectorPaintFill {
                    path: Arc::new(entry_rect),
                    rule: PathFillRule::NonZero,
                    paint: VectorPaint::Solid(ProfiledColor::from_pixel(style.entry_bg, RgbProfile::Srgb)),
                },
                clip,
            });
            if style.shadows_enabled && style.entry_inset_shadow.alpha > 0 {
                let inset_sh = rounded_rect_path(ex, y + s, ew, 2.0, [ir.min(2.0), 0.0, 0.0, 0.0])?;
                let clear = RgbaPixel::new(style.entry_inset_shadow.red, style.entry_inset_shadow.green, style.entry_inset_shadow.blue, 0);
                let sh_paint = linear_gradient_paint(ex, y + s, ex, y + s + 2.0, &[(0.0, style.entry_inset_shadow), (1.0, clear)])?;
                fills.push(VectorClippedPaintFill {
                    fill: VectorPaintFill { path: Arc::new(inset_sh), rule: PathFillRule::NonZero, paint: sh_paint },
                    clip,
                });
            }
        }

        // 5. Top inner white highlight line inside the button face (inset past corner curves).
        if style.highlights_enabled && style.field_inner_highlight.alpha > 0 && (!editable || !sensitive) {
            let hi_col = if sensitive {
                style.field_inner_highlight
            } else {
                RgbaPixel::new(
                    style.field_inner_highlight.red,
                    style.field_inner_highlight.green,
                    style.field_inner_highlight.blue,
                    style.field_inner_highlight.alpha / 2,
                )
            };
            let hi_inset = r.max(s + 1.0);
            let hi_w = (w - hi_inset * 2.0).max(0.0);
            if hi_w > 1.0 {
                let hi = rounded_rect_path(x + hi_inset, y + s, hi_w, s, [0.0; 4])?;
                fills.push(VectorClippedPaintFill {
                    fill: VectorPaintFill {
                        path: Arc::new(hi),
                        rule: PathFillRule::NonZero,
                        paint: VectorPaint::Solid(ProfiledColor::from_pixel(hi_col, RgbProfile::Srgb)),
                    },
                    clip,
                });
            }
        }

        // 6. Vertical separator between content and arrow area.
        let sep_x = snap_coord(if rtl { x + aw } else { x + w - aw }, scale);
        let sep_inset = if editable { s } else { 6.0 };
        let sep_y = y + sep_inset;
        let sep_h = (h - sep_inset * 2.0).max(1.0);
        let sep_dark = rounded_rect_path(sep_x, sep_y, s, sep_h, [0.0; 4])?;
        fills.push(VectorClippedPaintFill {
            fill: VectorPaintFill {
                path: Arc::new(sep_dark),
                rule: PathFillRule::NonZero,
                paint: VectorPaint::Solid(ProfiledColor::from_pixel(style.separator_dark, RgbProfile::Srgb)),
            },
            clip,
        });
        if style.highlights_enabled && style.separator_light.alpha > 0 {
            let sep_light = rounded_rect_path(sep_x + s, sep_y, s, sep_h, [0.0; 4])?;
            fills.push(VectorClippedPaintFill {
                fill: VectorPaintFill {
                    path: Arc::new(sep_light),
                    rule: PathFillRule::NonZero,
                    paint: VectorPaint::Solid(ProfiledColor::from_pixel(style.separator_light, RgbProfile::Srgb)),
                },
                clip,
            });
        }

        // 7. Shared outer 1 px border.
        let border_col = if !sensitive {
            style.disabled_border
        } else if focused {
            style.field_border_focus
        } else if hovered {
            style.field_border_hover
        } else {
            style.field_border
        };
        let border = stroke_rounded_rect(x + s * 0.5, y + s * 0.5, (w - s).max(1.0), (h - s).max(1.0), [(r - s * 0.5).max(0.0); 4], s)?;
        fills.push(VectorClippedPaintFill {
            fill: VectorPaintFill {
                path: Arc::new(border),
                rule: PathFillRule::NonZero,
                paint: VectorPaint::Solid(ProfiledColor::from_pixel(border_col, RgbProfile::Srgb)),
            },
            clip,
        });

        // 8. Centered downward (or upward when open) chevron in arrow area.
        let chev_cx = if rtl { x + aw * 0.5 } else { x + w - aw * 0.5 };
        let chev_cy = y + h * 0.5;
        let chev_col = if !sensitive {
            style.disabled_text
        } else if open {
            style.chevron_open
        } else {
            style.chevron_normal
        };
        push_chevron(&mut fills, chev_cx, chev_cy, open, chev_col, clip)?;

        // 9. Standard / With-Icon collapsed content (optional icon + active text).
        let mut custom_image: Option<(Arc<ImagePixels>, PixelRect)> = None;
        if !editable {
            let active_idx = self.get_active().ok().flatten();
            let icon = active_idx.and_then(|i| self.row_icon(i));
            let text = self.text();
            let pad_h = f64::from(COMBO_FIELD_PAD_H_PX);
            let content_left = if rtl { x + aw + pad_h } else { x + pad_h };
            let content_right = if rtl { x + w - pad_h } else { x + w - aw - pad_h };
            let mut text_x = content_left;
            let mut text_w = (content_right - content_left).max(0.0);

            if let Some(ref ic) = icon {
                let iw = f64::from(COMBO_ICON_WIDTH_PX);
                let ih = f64::from(COMBO_ICON_HEIGHT_PX);
                let ix = if rtl { content_right - iw } else { content_left };
                let iy = y + (h - ih) * 0.5;
                if let ComboIcon::Pixels(px) = ic {
                    if let Ok(ir) = PixelRect::new(ix.round() as i64, iy.round() as i64, COMBO_ICON_WIDTH_PX as u32, COMBO_ICON_HEIGHT_PX as u32) {
                        custom_image = Some((Arc::clone(px), ir));
                    }
                } else {
                    push_combo_icon(&mut fills, ic, ix, iy, style.gradients_enabled, style.shadows_enabled, !sensitive, clip)?;
                }
                let advance = iw + f64::from(COMBO_ICON_TEXT_GAP_PX);
                if !rtl {
                    text_x += advance;
                }
                text_w = (text_w - advance).max(0.0);
            }

            if !text.is_empty() && text_w > 1.0 {
                let text_col = if sensitive { style.field_text } else { style.disabled_text };
                push_combo_text(&mut fills, &text, text_x, y, text_w, h, 14.0, text_col, rtl, clip)?;
            }
        }

        ctx.paint_vector_paints_with_compositing(&fills, VectorCompositing::LinearSamples)?;
        if let Some((px, ir)) = custom_image {
            let snap = ImageSnapshot::from_pixels(px);
            let _ = ctx.paint_image(&snap, ir);
        }
        Ok(())
    }

    /// Paints the native ComboBox popup overlay at window level, escaping parent container clipping.
    pub(crate) fn draw_popup_overlay(
        &self,
        ctx: &WidgetDrawContext,
        window_bounds: GdkRectangle,
    ) -> Result<(), ToolkitError> {
        if !self.is_popup_open() || self.widget().is_destroyed() {
            return Ok(());
        }
        let placement = self.recompute_popup_placement(Some(window_bounds));
        let r = placement.rect;
        if r.width <= 0 || r.height <= 0 {
            return Ok(());
        }
        let style = ComboBoxStyle::current();
        let scale = ctx.device_scale();
        let s = snap_thickness(style.stroke_width, scale);
        let x = snap_coord(f64::from(r.x), scale);
        let y = snap_coord(f64::from(r.y), scale);
        let w = (snap_coord(f64::from(r.x + r.width), scale) - x).max(2.0);
        let h = (snap_coord(f64::from(r.y + r.height), scale) - y).max(2.0);
        let rad = style.popup_radius.clamp(0.0, (w.min(h) * 0.5).max(0.0));
        let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;

        let shadow_clip = PixelRect::new(
            i64::from(r.x - 16),
            i64::from(r.y - 12),
            (r.width + 32) as u32,
            (r.height + 32) as u32,
        )?;
        let Some(visible_outer) = ctx.clip.intersection(shadow_clip) else {
            return Ok(());
        };
        let outer_clip = Some(VectorClipRect::from_rect(visible_outer)?);
        let mut fills = Vec::with_capacity(32);

        // 1. Subtle multi-layer popup drop shadow.
        if style.shadows_enabled {
            for (dy, expand, col) in [
                (7.0, 4.0, RgbaPixel::new(style.popup_shadow_far.red, style.popup_shadow_far.green, style.popup_shadow_far.blue, style.popup_shadow_far.alpha / 3)),
                (5.0, 2.0, RgbaPixel::new(style.popup_shadow_far.red, style.popup_shadow_far.green, style.popup_shadow_far.blue, style.popup_shadow_far.alpha / 2)),
                (2.0, 0.5, style.popup_shadow_near),
            ] {
                if col.alpha > 0 {
                    let sp = rounded_rect_path(x - expand, y + dy - expand * 0.5, w + expand * 2.0, h + expand, [rad + expand * 0.5; 4])?;
                    fills.push(VectorClippedPaintFill {
                        fill: VectorPaintFill {
                            path: Arc::new(sp),
                            rule: PathFillRule::NonZero,
                            paint: VectorPaint::Solid(ProfiledColor::from_pixel(col, RgbProfile::Srgb)),
                        },
                        clip: outer_clip,
                    });
                }
            }
        }

        // 2. Opaque near-white popup surface and 1 px neutral outline.
        let bg = rounded_rect_path(x + s * 0.5, y + s * 0.5, (w - s).max(1.0), (h - s).max(1.0), [(rad - s * 0.5).max(0.0); 4])?;
        fills.push(VectorClippedPaintFill {
            fill: VectorPaintFill {
                path: Arc::new(bg),
                rule: PathFillRule::NonZero,
                paint: VectorPaint::Solid(ProfiledColor::from_pixel(style.popup_bg, RgbProfile::Srgb)),
            },
            clip: outer_clip,
        });
        let outline = stroke_rounded_rect(x + s * 0.5, y + s * 0.5, (w - s).max(1.0), (h - s).max(1.0), [(rad - s * 0.5).max(0.0); 4], s)?;
        fills.push(VectorClippedPaintFill {
            fill: VectorPaintFill {
                path: Arc::new(outline),
                rule: PathFillRule::NonZero,
                paint: VectorPaint::Solid(ProfiledColor::from_pixel(style.popup_border, RgbProfile::Srgb)),
            },
            clip: outer_clip,
        });

        // 3. Clipped inner row list (respects vertical scroll offset).
        let pad = COMBO_POPUP_PADDING_PX;
        let inner_rect = PixelRect::new(
            i64::from(r.x + pad),
            i64::from(r.y + pad),
            (r.width - pad * 2).max(1) as u32,
            (r.height - pad * 2).max(1) as u32,
        )?;
        let Some(visible_inner) = ctx.clip.intersection(inner_rect) else {
            ctx.paint_vector_paints_with_compositing(&fills, VectorCompositing::LinearSamples)?;
            return Ok(());
        };
        let row_clip = Some(VectorClipRect::from_rect(visible_inner)?);

        let active_idx = self.get_active().ok().flatten();
        let highlighted_idx = self.highlighted_index();
        let scroll = self.0.st.overlay.scroll_offset.get();
        let mut cur_y = r.y + pad - scroll;
        let row_x = f64::from(r.x + pad);
        let row_w = f64::from((r.width - pad * 2).max(1));
        let mut custom_images: Vec<(Arc<ImagePixels>, PixelRect)> = Vec::new();
        let any_icon = (0..self.row_count()).any(|i| self.row_icon(i).is_some());

        for idx in 0..self.row_count() {
            let rh = self.row_height_at(idx);
            let ry0 = cur_y;
            let ry1 = cur_y + rh;
            cur_y = ry1;
            if ry1 <= r.y + pad || ry0 >= r.y + r.height - pad {
                continue;
            }

            if self.is_separator_at(idx) {
                let sy = snap_coord(f64::from(ry0) + f64::from(rh) * 0.5, scale);
                let sep = rounded_rect_path(row_x + 6.0, sy, (row_w - 12.0).max(1.0), s, [0.0; 4])?;
                fills.push(VectorClippedPaintFill {
                    fill: VectorPaintFill {
                        path: Arc::new(sep),
                        rule: PathFillRule::NonZero,
                        paint: VectorPaint::Solid(ProfiledColor::from_pixel(style.popup_separator, RgbProfile::Srgb)),
                    },
                    clip: row_clip,
                });
                continue;
            }

            let row_enabled = self.row_sensitive_at(idx);
            let is_highlighted = row_enabled && highlighted_idx == Some(idx);
            let is_committed = active_idx == Some(idx);

            if is_highlighted {
                let pill_r = if style.corner_radius <= 0.0 { 0.0 } else { 5.0 };
                let pill = rounded_rect_path(row_x, f64::from(ry0), row_w, f64::from(rh), [pill_r; 4])?;
                fills.push(VectorClippedPaintFill {
                    fill: VectorPaintFill {
                        path: Arc::new(pill),
                        rule: PathFillRule::NonZero,
                        paint: VectorPaint::Solid(ProfiledColor::from_pixel(style.popup_highlight_bg, RgbProfile::Srgb)),
                    },
                    clip: row_clip,
                });
            }

            // Align icon & text consistently with collapsed field (4 px popup pad + 8 px row pad = 12 px).
            let row_pad_h = 8.0;
            let check_reserve = 24.0;
            let left_edge = row_x + row_pad_h;
            let right_edge = row_x + row_w - row_pad_h;
            let mut text_x = if rtl { left_edge + check_reserve } else { left_edge };
            let mut text_w = (right_edge - left_edge - check_reserve).max(0.0);

            if any_icon {
                let iw = f64::from(COMBO_ICON_WIDTH_PX);
                let ih = f64::from(COMBO_ICON_HEIGHT_PX);
                let advance = iw + f64::from(COMBO_ICON_TEXT_GAP_PX);
                if let Some(ic) = self.row_icon(idx) {
                    let ix = if rtl { right_edge - iw } else { left_edge };
                    let iy = f64::from(ry0) + (f64::from(rh) - ih) * 0.5;
                    if let ComboIcon::Pixels(px) = ic {
                        if let Ok(ir) = PixelRect::new(ix.round() as i64, iy.round() as i64, COMBO_ICON_WIDTH_PX as u32, COMBO_ICON_HEIGHT_PX as u32) {
                            custom_images.push((px, ir));
                        }
                    } else {
                        push_combo_icon(&mut fills, &ic, ix, iy, style.gradients_enabled, style.shadows_enabled, !row_enabled, row_clip)?;
                    }
                }
                if !rtl {
                    text_x += advance;
                }
                text_w = (text_w - advance).max(0.0);
            }

            if let Some(txt) = self.row_text(idx)
                && !txt.is_empty()
                && text_w > 1.0
            {
                let fg = if !row_enabled {
                    style.popup_text_disabled
                } else if is_highlighted {
                    style.popup_highlight_text
                } else {
                    style.popup_text
                };
                push_combo_text(&mut fills, &txt, text_x, f64::from(ry0), text_w, f64::from(rh), 14.0, fg, rtl, row_clip)?;
            }

            if is_committed {
                let cx = if rtl { left_edge + 9.0 } else { right_edge - 11.0 };
                let cy = f64::from(ry0) + f64::from(rh) * 0.5;
                push_checkmark(&mut fills, cx, cy, style.popup_checkmark, row_clip)?;
            }
        }

        // 4. Subtle scrollbar thumb for scrollable long lists.
        if placement.scrollable && placement.content_height > 0 {
            let track_h = f64::from((r.height - pad * 2).max(1));
            let thumb_h = (track_h * (f64::from(r.height) / f64::from(placement.content_height))).clamp(18.0, track_h);
            let frac = if placement.max_scroll > 0 { f64::from(scroll) / f64::from(placement.max_scroll) } else { 0.0 };
            let thumb_y = f64::from(r.y + pad) + frac * (track_h - thumb_h);
            let thumb_x = if rtl { f64::from(r.x + 2) } else { f64::from(r.x + r.width - 6) };
            let thumb = rounded_rect_path(thumb_x, thumb_y, 4.0, thumb_h, [2.0; 4])?;
            fills.push(VectorClippedPaintFill {
                fill: VectorPaintFill {
                    path: Arc::new(thumb),
                    rule: PathFillRule::NonZero,
                    paint: VectorPaint::Solid(ProfiledColor::from_pixel(style.scrollbar_thumb, RgbProfile::Srgb)),
                },
                clip: outer_clip,
            });
        }

        ctx.paint_vector_paints_with_compositing(&fills, VectorCompositing::LinearSamples)?;
        for (px, ir) in custom_images {
            let snap = ImageSnapshot::from_pixels(px);
            let _ = ctx.paint_image(&snap, ir);
        }
        Ok(())
    }
}

fn push_chevron(
    out: &mut Vec<VectorClippedPaintFill>,
    cx: f64,
    cy: f64,
    upward: bool,
    color: RgbaPixel,
    clip: Option<VectorClipRect>,
) -> Result<(), ToolkitError> {
    let pt = |px, py| PathPoint::new(px, py).map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "chevron point"));
    let pe = |_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "chevron cmd");
    let mut b = PathBuilder::new();
    let dx = 4.2;
    let dy = 2.2;
    if upward {
        b.push(PathCommand::Move(pt(cx - dx, cy + dy)?)).map_err(pe)?;
        b.push(PathCommand::Line(pt(cx, cy - dy)?)).map_err(pe)?;
        b.push(PathCommand::Line(pt(cx + dx, cy + dy)?)).map_err(pe)?;
    } else {
        b.push(PathCommand::Move(pt(cx - dx, cy - dy)?)).map_err(pe)?;
        b.push(PathCommand::Line(pt(cx, cy + dy)?)).map_err(pe)?;
        b.push(PathCommand::Line(pt(cx + dx, cy - dy)?)).map_err(pe)?;
    }
    let flat = b.snapshot().flatten(FlattenOptions::default()).map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::Render, "chevron flatten"))?;
    let opts = StrokeOptions { width: 1.85, cap: StrokeCap::Round, join: StrokeJoin::Round, ..StrokeOptions::default() };
    let geom = StrokeGeometry::prepare(&flat, &opts).map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::Render, "chevron stroke"))?;
    out.push(VectorClippedPaintFill {
        fill: VectorPaintFill {
            path: Arc::new(geom.into_flattened()),
            rule: PathFillRule::NonZero,
            paint: VectorPaint::Solid(ProfiledColor::from_pixel(color, RgbProfile::Srgb)),
        },
        clip,
    });
    Ok(())
}

fn push_checkmark(
    out: &mut Vec<VectorClippedPaintFill>,
    cx: f64,
    cy: f64,
    color: RgbaPixel,
    clip: Option<VectorClipRect>,
) -> Result<(), ToolkitError> {
    let pt = |px, py| PathPoint::new(px, py).map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "check point"));
    let pe = |_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "check cmd");
    let mut b = PathBuilder::new();
    b.push(PathCommand::Move(pt(cx - 4.5, cy + 0.3)?)).map_err(pe)?;
    b.push(PathCommand::Line(pt(cx - 1.3, cy + 3.6)?)).map_err(pe)?;
    b.push(PathCommand::Line(pt(cx + 4.8, cy - 3.4)?)).map_err(pe)?;
    let flat = b.snapshot().flatten(FlattenOptions::default()).map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::Render, "check flatten"))?;
    let opts = StrokeOptions { width: 2.0, cap: StrokeCap::Round, join: StrokeJoin::Round, ..StrokeOptions::default() };
    let geom = StrokeGeometry::prepare(&flat, &opts).map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::Render, "check stroke"))?;
    out.push(VectorClippedPaintFill {
        fill: VectorPaintFill {
            path: Arc::new(geom.into_flattened()),
            rule: PathFillRule::NonZero,
            paint: VectorPaint::Solid(ProfiledColor::from_pixel(color, RgbProfile::Srgb)),
        },
        clip,
    });
    Ok(())
}

pub(crate) fn push_combo_icon(
    out: &mut Vec<VectorClippedPaintFill>,
    icon: &ComboIcon,
    x: f64,
    y: f64,
    gradients: bool,
    shadows: bool,
    muted: bool,
    clip: Option<VectorClipRect>,
) -> Result<(), ToolkitError> {
    let (mut top, mut body, mut rim) = match icon {
        ComboIcon::Folder { top, body, rim } => (*top, *body, *rim),
        ComboIcon::Named(name) => {
            if name.contains("desktop") {
                (RgbaPixel::new(0xC5, 0xEA, 0xFF, 255), RgbaPixel::new(0x62, 0x9E, 0xE4, 255), RgbaPixel::new(0x45, 0x73, 0xAE, 255))
            } else if name.contains("download") {
                (RgbaPixel::new(0xBC, 0xF3, 0xE4, 255), RgbaPixel::new(0x5C, 0xB6, 0xA3, 255), RgbaPixel::new(0x3D, 0x8B, 0x79, 255))
            } else if name.contains("picture") {
                (RgbaPixel::new(0xDB, 0xCF, 0xFF, 255), RgbaPixel::new(0x9F, 0x86, 0xDC, 255), RgbaPixel::new(0x7B, 0x5E, 0xBD, 255))
            } else {
                (RgbaPixel::new(0xFF, 0xE3, 0xA0, 255), RgbaPixel::new(0xED, 0xAC, 0x43, 255), RgbaPixel::new(0xB5, 0x77, 0x27, 255))
            }
        }
        ComboIcon::Pixels(_) => return Ok(()),
    };
    if muted {
        top.alpha = 140;
        body.alpha = 140;
        rim.alpha = 140;
    }
    let w = f64::from(COMBO_ICON_WIDTH_PX);
    let body_y = y + 3.0;
    let body_h = 12.0;

    // Folder tab (top-left, 8x3 px).
    let tab_fill = rounded_rect_path(x + 0.5, y + 0.5, 8.0, 4.0, [2.0, 2.5, 0.0, 0.0])?;
    out.push(VectorClippedPaintFill {
        fill: VectorPaintFill {
            path: Arc::new(tab_fill),
            rule: PathFillRule::NonZero,
            paint: VectorPaint::Solid(ProfiledColor::from_pixel(body, RgbProfile::Srgb)),
        },
        clip,
    });
    let tab_rim = stroke_rounded_rect(x + 0.5, y + 0.5, 8.0, 4.0, [2.0, 2.5, 0.0, 0.0], 1.0)?;
    out.push(VectorClippedPaintFill {
        fill: VectorPaintFill {
            path: Arc::new(tab_rim),
            rule: PathFillRule::NonZero,
            paint: VectorPaint::Solid(ProfiledColor::from_pixel(rim, RgbProfile::Srgb)),
        },
        clip,
    });

    if shadows && !muted {
        let sh = rounded_rect_path(x + 0.5, body_y + 1.0, w - 1.0, body_h, [1.5, 2.5, 2.5, 2.5])?;
        out.push(VectorClippedPaintFill {
            fill: VectorPaintFill {
                path: Arc::new(sh),
                rule: PathFillRule::NonZero,
                paint: VectorPaint::Solid(ProfiledColor::from_pixel(RgbaPixel::new(0x20, 0x2B, 0x38, 28), RgbProfile::Srgb)),
            },
            clip,
        });
    }

    let body_path = rounded_rect_path(x + 0.5, body_y, w - 1.0, body_h, [1.5, 2.5, 2.5, 2.5])?;
    let body_paint = if gradients {
        linear_gradient_paint(x, body_y, x, body_y + body_h, &[(0.0, top), (1.0, body)])?
    } else {
        VectorPaint::Solid(ProfiledColor::from_pixel(body, RgbProfile::Srgb))
    };
    out.push(VectorClippedPaintFill {
        fill: VectorPaintFill { path: Arc::new(body_path), rule: PathFillRule::NonZero, paint: body_paint },
        clip,
    });

    let body_rim = stroke_rounded_rect(x + 0.5, body_y, w - 1.0, body_h, [1.5, 2.5, 2.5, 2.5], 1.0)?;
    out.push(VectorClippedPaintFill {
        fill: VectorPaintFill {
            path: Arc::new(body_rim),
            rule: PathFillRule::NonZero,
            paint: VectorPaint::Solid(ProfiledColor::from_pixel(rim, RgbProfile::Srgb)),
        },
        clip,
    });
    Ok(())
}

fn push_combo_text(
    out: &mut Vec<VectorClippedPaintFill>,
    text: &str,
    x: f64,
    y: f64,
    max_w: f64,
    box_h: f64,
    font_size_px: f64,
    color: RgbaPixel,
    rtl: bool,
    clip: Option<VectorClipRect>,
) -> Result<(), ToolkitError> {
    if text.is_empty() || max_w <= 1.0 {
        return Ok(());
    }
    let font_map = crate::system_fonts::default_font_map();
    let desc = TextFontDescription { family: Some("Ubuntu".to_owned()), ..TextFontDescription::default() };
    let font = font_map
        .resolve(&desc)
        .or_else(|_| font_map.resolve(&TextFontDescription::default()))
        .map_err(|e| ToolkitError::message(ErrorDomain::Render, ErrorKind::Render, format!("combo text font: {e:?}")))?
        .font();
    let dir = if rtl { TextShapeDirection::RightToLeft } else { TextShapeDirection::LeftToRight };
    let origin = PathPoint::new(0.0, 0.0)
        .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "combo text origin"))?;
    let mut opts = ShapedTextLayoutOptions::new(origin, max_w, font_size_px, dir);
    opts.missing_glyphs = MissingGlyphPolicy::Notdef;
    let shaping = crate::system_fonts::default_text_services().shaping.clone();
    let ellipsis = TextEllipsisOptions {
        mode: TextEllipsizeMode::End,
        maximum_lines_per_paragraph: Some(1),
    };
    let layout = ShapedTextLayout::from_text_ellipsized_clipped(font, text, opts, &shaping, ellipsis)?;
    let line_h = layout.height();
    let layout_w = layout
        .lines()
        .iter()
        .map(|l| l.width())
        .fold(0.0_f64, f64::max);
    let tx = if rtl { x + (max_w - layout_w).max(0.0) } else { x };
    let ty = y + (box_h - line_h) * 0.5;
    let pos_origin = PathPoint::new(tx, ty)
        .map_err(|_| ToolkitError::new(ErrorDomain::Render, ErrorKind::InvalidArgument, "combo text pos"))?;
    let positioned = layout.positioned(pos_origin)?;
    let fills = positioned.vector_fills(
        FlattenOptions::default(),
        ProfiledColor::from_pixel(color, RgbProfile::Srgb),
    )?;
    for fill in fills {
        out.push(VectorClippedPaintFill { fill: fill.into(), clip });
    }
    Ok(())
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

//! Module: hex_toolkit.icon_view
//! Purpose: Own model-backed icon cells, wrapping geometry, selection, and local actions.

use crate::adjustment::Adjustment;
use crate::box_layout::BoxOrientation;
use crate::cell_area::{CellArea, CellAreaBox, CellAreaContext, CellFocusDirection};
use crate::cell_renderer::{
    CellEditable, CellPaint, CellRenderContext, CellRenderer, CellRendererFlags,
    CellRendererPixbuf, CellRendererText, CellValue,
};
use crate::column_store::{
    ColumnIter, ColumnModel, ColumnSignalKind, ColumnType, TREE_MODEL_ROW_TARGET,
    TreeDragSelectionData, tree_get_row_drag_data, tree_set_row_drag_data,
};
use crate::context::RuntimeTimer;
use crate::css_paint::{CssBoxPainter, CssGadget, StylePrimitive, StyleRenderRequest, css_border_visible};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::event_controller::{
    ControllerError, ControllerKeyEvent, EventController, EventControllerClass, EventControllerKey,
    PropagationPhase,
};
use crate::flow_box::{FlowBox, FlowBoxClass, FlowBoxMovementStep, selection_masks};
use crate::gdk_drag::GdkDragAction;
use crate::gdk_event::{GdkEvent, GdkEventPoint, GdkEventType};
use crate::geometry::{GdkRectangle, PixelRect};
use crate::list_selection::ListSelectionMode;
use crate::selection_data::{SelectionFormat, SelectionTarget, SelectionTargetEntry};
use crate::signal::{HandlerId, Signal};
use crate::tree_path::TreePath;
use crate::widget::{WidgetDragDataContext, WidgetError, WidgetFocusDirection, WidgetState};
use crate::widget_layout::{WidgetAxisSize, WidgetLayoutAxis, WidgetLayoutDirection};
use crate::widget_object::{OwnedWidget, WidgetObject};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::rc::{Rc, Weak};

const DEFAULT_ICON_PADDING: u32 = 6;
const DEFAULT_ICON_MARGIN: u32 = 6;
const DEFAULT_ICON_SPACING: u32 = 6;
const ICON_VIEW_STYLE_CLASS: &str = "view";
const ICON_RUBBER_BAND_NODE: &str = "rubberband";
const ICON_DROP_MARKER_WIDTH: u32 = 2;
const ICON_DROP_MARKER_OVERHANG: i64 = 1;
const ICON_SCROLL_STEP_FRACTION: f64 = 0.1;
const ICON_SCROLL_PAGE_FRACTION: f64 = 0.9;
const ICON_TEXT_MINIMUM_WRAP_WIDTH: i64 = 50;
const FAILED_ICON_REQUEST: WidgetAxisSize = WidgetAxisSize { minimum: -1, natural: -1 };
const ICON_DRAG_SCROLL_INTERVAL_MS: u64 = 50;
const ICON_DRAG_SCROLL_EDGE_PADDINGS: i64 = 2;
const ICON_MODEL_SIGNALS: [ColumnSignalKind; 5] = [
    ColumnSignalKind::RowChanged,
    ColumnSignalKind::RowDeleted,
    ColumnSignalKind::RowInserted,
    ColumnSignalKind::RowsReordered,
    ColumnSignalKind::RowHasChildToggled,
];

fn iv_err(kind: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Style, kind, msg) }
fn source(error: impl fmt::Display) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Style, ErrorKind::InvalidArgument, format!("icon view: source: {:?}", error.to_string()))
}
fn debug_source(error: impl fmt::Debug) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Style, ErrorKind::InvalidArgument, format!("icon view: source: {:?}", format!("{error:?}")))
}
fn narrow_i32(value: i64) -> Result<i32, ToolkitError> {
    i32::try_from(value).map_err(|_| iv_err(ErrorKind::InvalidArgument, "icon view: invalid value"))
}
fn narrow_u32(value: i64) -> Result<u32, ToolkitError> {
    u32::try_from(value).map_err(|_| iv_err(ErrorKind::InvalidArgument, "icon view: invalid value"))
}

pub struct IconViewItemEvent { pub view: IconView, pub model: ColumnModel, pub path: TreePath, pub iter: ColumnIter }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IconViewAction { SelectAll, UnselectAll, SelectCursorItem, ToggleCursorItem, ActivateCursorItem, MoveCursor }

#[derive(Clone)]
pub struct IconViewActionRequest { pub view: IconView, pub action: IconViewAction, pub step: FlowBoxMovementStep, pub count: i32 }

struct ActiveIconAction { action: IconViewAction, stopped: Cell<bool> }
struct IconPaintItem<'a> { allocated: &'a IconViewItemAllocation, context: &'a CellAreaContext, focused: bool, draw_focus: bool }
#[derive(Clone, Copy, Default)]
struct CursorModifiers { extend: bool, modify: bool }

struct IconFlowClass(RefCell<WeakIconView>);

impl FlowBoxClass for IconFlowClass {
    fn size_allocate(&self, _: &FlowBox, a: GdkRectangle) -> bool {
        let Some(view) = self.0.borrow().upgrade() else { return false };
        let Some(host) = view.cell_context() else { return false };
        if let Ok(bounds) = PixelRect::new(a.x.into(), a.y.into(), a.width.max(0).unsigned_abs(), a.height.max(0).unsigned_abs()) {
            let _ = view.allocate(&host, bounds);
        }
        true
    }
    fn measure(&self, _: &FlowBox, axis: WidgetLayoutAxis, for_size: i32) -> Option<WidgetAxisSize> {
        self.0.borrow().upgrade()?.request(axis, for_size).unwrap_or(Some(FAILED_ICON_REQUEST))
    }
    fn draw(&self, _: &FlowBox, draw: &crate::widget::WidgetDraw) -> Option<bool> {
        let _ = self.0.borrow().upgrade()?.draw_view(draw);
        Some(false)
    }
    fn focus(&self, flow: &FlowBox, _: WidgetFocusDirection) -> Result<bool, ToolkitError> {
        let w = flow.widget();
        if !w.can_focus() || w.has_focus() { return Ok(false); }
        w.grab_focus()?;
        Ok(true)
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum IconViewDropPosition { #[default] NoDrop, Into, Left, Right, Above, Below }

crate::define_property_enum! {
    pub enum IconViewProperty {
        ActivateOnSingleClick => "activate-on-single-click",
        CellArea => "cell-area",
        ColumnSpacing => "column-spacing",
        Columns => "columns",
        ItemOrientation => "item-orientation",
        ItemPadding => "item-padding",
        ItemWidth => "item-width",
        Margin => "margin",
        Model => "model",
        RowSpacing => "row-spacing",
        SelectionMode => "selection-mode",
        Spacing => "spacing",
        TextColumn => "text-column",
        MarkupColumn => "markup-column",
        TooltipColumn => "tooltip-column",
        PixbufColumn => "pixbuf-column",
        Reorderable => "reorderable",
    }
}

#[derive(Clone)]
pub enum IconViewValue {
    Bool(bool),
    I32(i32),
    Orientation(BoxOrientation),
    SelectionMode(ListSelectionMode),
    Model(Option<ColumnModel>),
    Area(Option<CellArea>),
}

#[derive(Clone)]
struct Item {
    iter: ColumnIter,
    record: Rc<ItemRecord>,
}

#[derive(Default)]
struct ItemRecord {
    selected: Cell<bool>,
    selected_before_rubberband: Cell<bool>,
    accessible: RefCell<Option<crate::accessibility::Accessible>>,
}

impl Item {
    fn new(iter: ColumnIter) -> Self { Self { iter, record: Rc::new(ItemRecord::default()) } }
    fn is_selected(&self) -> bool { self.record.selected.get() }
}

struct IconItemAccessibleClass(Weak<ItemRecord>);

impl crate::accessibility::AccessibleClass for IconItemAccessibleClass {
    fn is_selected(&self, _: &crate::accessibility::Accessible) -> Result<bool, ToolkitError> {
        Ok(self.0.upgrade().is_some_and(|r| r.selected.get()))
    }
}

struct IconRubberBand {
    start: (i64, i64),
    end: (i64, i64),
    overlay: Option<Box<CssGadget>>,
}

impl IconRubberBand {
    fn rect(&self) -> Result<PixelRect, ToolkitError> {
        let ((x, y), (u, v)) = (self.start, self.end);
        let side = |d: u64| u32::try_from(d + 1).map_err(|_| iv_err(ErrorKind::InvalidArgument, "icon view: invalid value"));
        PixelRect::new(x.min(u), y.min(v), side(x.abs_diff(u))?, side(y.abs_diff(v))?)
    }
}

struct ModelBinding {
    model: ColumnModel,
    handlers: Vec<(ColumnSignalKind, HandlerId)>,
}

impl Drop for ModelBinding {
    fn drop(&mut self) {
        for (kind, handler) in self.handlers.drain(..) {
            self.model.disconnect(kind, handler);
        }
    }
}

#[derive(Clone, Copy)]
struct IconViewScrollRequest {
    iter: ColumnIter,
    alignment: Option<(f32, f32)>,
}

struct IconItemFit {
    min_items: i64,
    min_item_size: i64,
    max_items: i64,
    max_item_size: i64,
}

#[derive(Clone)]
pub struct IconViewItemAllocation {
    pub iter: ColumnIter,
    pub background: PixelRect,
    pub cell: PixelRect,
    pub row: usize,
    pub column: usize,
}

#[derive(Clone)]
pub struct IconViewAllocation {
    pub bounds: PixelRect,
    pub items: Vec<IconViewItemAllocation>,
    pub content_width: u32,
    pub content_height: u32,
}

#[derive(Clone)]
pub struct IconViewDragConfiguration {
    pub start_button_mask: u32,
    pub targets: crate::selection_data::SelectionTargetList,
    pub actions: crate::gdk_drag::GdkDragActions,
}

pub struct IconViewModelDrag {
    model: ColumnModel,
    iter: ColumnIter,
    context: crate::widget::WeakWidgetDragContext,
}

impl IconViewModelDrag {
    pub fn source_path(&self) -> Result<TreePath, ToolkitError> {
        if !self.model.iter_is_valid(&self.iter) {
            return Err(iv_err(ErrorKind::Stale, "icon view: stale operation"));
        }
        self.model.get_path(&self.iter).map_err(source)
    }
}

#[derive(Clone, Copy)]
struct IconDestRow {
    iter: Option<ColumnIter>,
    empty_view_drop: bool,
    drop_append_mode: bool,
}

#[derive(Default)]
struct IconDropRecord {
    context: Option<IconDropBinding>,
    status_pending: Option<GdkDragAction>,
    status: Option<GdkDragAction>,
    dest_row: Option<IconDestRow>,
}

enum IconDropBinding {
    Source(crate::widget::WeakWidgetDragContext),
    Destination(crate::gdk_drag::WeakGdkDropContext),
}

impl IconDropBinding {
    fn new(context: &WidgetDragDataContext) -> Self {
        match context {
            WidgetDragDataContext::Source(d) => Self::Source(d.downgrade()),
            WidgetDragDataContext::Destination(d) => Self::Destination(d.downgrade()),
        }
    }

    fn matches(&self, context: &WidgetDragDataContext) -> bool {
        match (self, context) {
            (Self::Source(b), WidgetDragDataContext::Source(d)) => b.same_context(d.native()),
            (Self::Destination(b), WidgetDragDataContext::Destination(d)) => b.upgrade().is_some_and(|b| b.same_context(d)),
            _ => false,
        }
    }
}

#[derive(Clone, Copy)]
enum ManagedIconCell {
    Text,
    Pixbuf,
}

struct State {
    model: Option<ModelBinding>,
    items: Vec<Item>,
    cursor: Option<ColumnIter>,
    anchor: Option<ColumnIter>,
    last_single_clicked: Option<ColumnIter>,
    draw_focus: bool,
    empty_view_drop: bool,
    row_contexts: Vec<CellAreaContext>,
    item_orientation: BoxOrientation,
    item_width: i32,
    spacing: i32,
    columns: i32,
    padding: u32,
    margin: u32,
    text_column: i32,
    markup_column: i32,
    tooltip_column: i32,
    pixbuf_column: i32,
    icon_name_column: i32,
    drag_destination: Option<ColumnIter>,
    drag_position: IconViewDropPosition,
    reorderable: bool,
    drag_source: Option<IconViewDragConfiguration>,
    drag_dest: Option<IconViewDragConfiguration>,
    allocation: Option<Rc<IconViewAllocation>>,
    scroll_request: Option<IconViewScrollRequest>,
}

struct IconEditorChild {
    editor: CellEditable,
    area: PixelRect,
}

#[doc(hidden)]
pub struct Inner {
    flow: FlowBox,
    uniform: bool,
    area: RefCell<Option<CellArea>>,
    context: RefCell<Option<CellAreaContext>>,
    disposed: Cell<bool>,
    lifecycle: Cell<Option<HandlerId>>,
    text: RefCell<Option<CellRendererText>>,
    pixbuf: RefCell<Option<CellRendererPixbuf>>,
    state: RefCell<State>,
    syncing: Cell<bool>,
    frame_context: RefCell<Option<CellRenderContext>>,
    frame_theme: Cell<u64>,
    tooltip_handler: Cell<Option<HandlerId>>,
    selection: Signal<IconView>,
    activated: Signal<IconViewItemEvent>,
    action: Signal<IconViewActionRequest, bool>,
    action_after: Signal<IconViewActionRequest, bool>,
    active_actions: RefCell<Vec<Rc<ActiveIconAction>>>,
    keys: RefCell<Option<EventControllerKey>>,
    drag_controller: RefCell<Option<EventController>>,
    model_drag: RefCell<Option<IconViewModelDrag>>,
    model_drag_handlers: RefCell<Vec<HandlerId>>,
    pressed_button: Cell<Option<u32>>,
    press_start: Cell<(i64, i64)>,
    last_press: Cell<Option<(u32, i64, i64)>>,
    rubber_band: RefCell<Option<IconRubberBand>>,
    event_last: Cell<(i64, i64)>,
    scroll_timer: RefCell<Option<RuntimeTimer>>,
    drop_record: RefCell<IconDropRecord>,
    editor: RefCell<Option<IconEditorChild>>,
    area_handlers: RefCell<Vec<HandlerId>>,
    scroll_policies: crate::viewport::ScrollablePolicies,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let widget = self.flow.widget();
        if let Some(area) = self.area.get_mut().as_ref() {
            if let [added, removed] = std::mem::take(self.area_handlers.get_mut())[..] {
                area.disconnect_add_editable(added);
                area.disconnect_remove_editable(removed);
            }
        }
        if let Some(h) = self.tooltip_handler.take() { widget.disconnect_query_tooltip(h); }
        for h in self.model_drag_handlers.get_mut().drain(..) { widget.disconnect_drag_handler(h); }
        if let Some(h) = self.lifecycle.take() { widget.disconnect_changed(h); }
        if let Some(c) = self.drag_controller.get_mut().take() { let _ = c.detach(); }
        if let Some(k) = self.keys.get_mut().take() { let _ = k.controller().detach(); }
        for item in std::mem::take(&mut self.state.get_mut().items) {
            let _ = IconView::detach_item_accessible(&widget, &item);
        }
    }
}

#[derive(Clone)]
pub struct IconView(Rc<Inner>);

crate::impl_rc_handle!(IconView => Inner);
pub type WeakIconView = crate::handle::WeakHandle<IconView>;

struct IconAccessibleClass(WeakIconView);

impl crate::accessibility::AccessibleClass for IconAccessibleClass {
    fn ref_child(&self, accessible: &crate::accessibility::Accessible, index: i32) -> Result<Option<crate::accessibility::Accessible>, ToolkitError> {
        let Some(view) = self.0.upgrade() else { return Ok(None) };
        view.accessible_child(accessible, index)
            .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("cell accessible: source: {:?}", e.to_string())))
    }
}

impl WidgetObject for IconView {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        Ok(self.0.editor.borrow().iter().map(|c| c.editor.object()).collect())
    }
    fn scrollable(&self) -> Option<&dyn crate::viewport::Scrollable> { Some(self) }
}

impl crate::viewport::Scrollable for IconView {
    fn scroll_adjustment(&self, axis: WidgetLayoutAxis) -> Adjustment {
        match axis { WidgetLayoutAxis::Horizontal => self.get_hadjustment(), WidgetLayoutAxis::Vertical => self.get_vadjustment() }
            .unwrap_or_else(|| Adjustment::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0).expect("zero adjustment is finite"))
    }
    fn set_scroll_adjustment(&self, axis: WidgetLayoutAxis, adjustment: Option<Adjustment>) -> Result<(), Box<dyn std::error::Error>> {
        Ok(self.set_scroll_adjustment(axis == WidgetLayoutAxis::Horizontal, adjustment.as_ref())?)
    }
    fn scroll_policy(&self, axis: WidgetLayoutAxis) -> crate::viewport::ViewportScrollPolicy {
        self.0.scroll_policies.get(axis)
    }
}

impl IconView {
    pub fn new() -> Result<Self, ToolkitError> {
        Self::new_with_area(&CellAreaBox::new().map_err(source)?.area())
    }

    pub fn new_with_model(model: &ColumnModel) -> Result<Self, ToolkitError> {
        let view = Self::new()?;
        view.set_model(Some(model))?;
        Ok(view)
    }

    pub fn new_with_area(area: &CellArea) -> Result<Self, ToolkitError> {
        Self::with_area(area, false)
    }

    /// Classic grid of named icons over centered, single-line labels.
    /// Both columns contain strings. The grid wraps as its host changes width.
    pub fn new_with_icons(model: &ColumnModel, text_column: i32, icon_column: i32) -> Result<Self, ToolkitError> {
        let view = Self::icon_grid(text_column, icon_column)?;
        view.set_model(Some(model))?;
        Ok(view)
    }

    // Fixed-size icons and single-line labels need just one measurement.
    pub(crate) fn icon_grid(text: i32, icon: i32) -> Result<Self, ToolkitError> {
        if text < 0 || icon < 0 { return Err(iv_err(ErrorKind::InvalidArgument, "icon view: invalid column")); }
        let area = CellAreaBox::new()?.area();
        let view = Self::with_area(&area, true)?;
        view.set_item_width(120)?;
        view.set_item_padding(10)?;
        view.set_margin(14)?;
        view.set_column_spacing(12)?;
        view.set_row_spacing(10)?;
        view.set_spacing(6)?;
        view.0.state.borrow_mut().icon_name_column = icon;
        view.update_pixbuf_cell()?;
        let icons = view.pixbuf_renderer().expect("icon column installed");
        icons.set_pixel_size(68)?;
        icons.renderer().set_fixed_size(100, 68)?;
        view.set_text_column(text)?;
        view.text_renderer().unwrap().renderer().set_property("ellipsize", CellValue::I32(2))?;
        view.set_tooltip_column(text)?;
        Ok(view)
    }

    fn with_area(area: &CellArea, uniform: bool) -> Result<Self, ToolkitError> {
        let flow_class = Rc::new(IconFlowClass(RefCell::new(WeakIconView::new())));
        let flow = FlowBox::with_class(flow_class.clone());
        let w = flow.widget();
        w.set_constructed_type("GtkIconView", "iconview");
        w.set_can_focus(true).map_err(source)?;
        w.set_has_window(true).map_err(source)?;
        w.get_style_context().map_err(source)?.add_class(ICON_VIEW_STYLE_CLASS).map_err(source)?;
        flow.detach_cursor_keys().map_err(source)?;
        flow.detach_pointer_input().map_err(source)?;
        let empty = || Adjustment::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0).map_err(source);
        flow.set_hadjustment(Some(empty()?)).map_err(source)?;
        flow.set_vadjustment(Some(empty()?)).map_err(source)?;
        flow.set_activate_on_single_click(false).map_err(source)?;
        flow.set_selection_mode(ListSelectionMode::Single).map_err(source)?;
        flow.set_column_spacing(DEFAULT_ICON_SPACING);
        flow.set_row_spacing(DEFAULT_ICON_SPACING);
        area.set_orientation(BoxOrientation::Vertical);
        let context = area.create_context();
        let view = Self(Rc::new(Inner {
            flow,
            uniform,
            area: RefCell::new(Some(area.clone())),
            context: RefCell::new(Some(context)),
            disposed: Cell::new(false),
            lifecycle: Cell::new(None),
            text: RefCell::new(None),
            pixbuf: RefCell::new(None),
            state: RefCell::new(State {
                model: None, items: Vec::new(), cursor: None, anchor: None, last_single_clicked: None,
                draw_focus: true, empty_view_drop: false, row_contexts: Vec::new(),
                item_orientation: BoxOrientation::Vertical, item_width: -1, spacing: 0, columns: -1,
                padding: DEFAULT_ICON_PADDING, margin: DEFAULT_ICON_MARGIN,
                text_column: -1, markup_column: -1, tooltip_column: -1, pixbuf_column: -1, icon_name_column: -1,
                drag_destination: None, drag_position: IconViewDropPosition::NoDrop, reorderable: false,
                drag_source: None, drag_dest: None, allocation: None, scroll_request: None,
            }),
            syncing: Cell::new(false),
            frame_context: RefCell::new(None),
            frame_theme: Cell::new(crate::theme::theme_generation()),
            tooltip_handler: Cell::new(None),
            selection: Signal::new(),
            activated: Signal::new(),
            action: Signal::new(),
            action_after: Signal::new(),
            active_actions: RefCell::new(Vec::new()),
            keys: RefCell::new(None),
            drag_controller: RefCell::new(None),
            model_drag: RefCell::new(None),
            model_drag_handlers: RefCell::new(Vec::new()),
            pressed_button: Cell::new(None),
            press_start: Cell::new((0, 0)),
            last_press: Cell::new(None),
            rubber_band: RefCell::new(None),
            event_last: Cell::new((0, 0)),
            scroll_timer: RefCell::new(None),
            drop_record: RefCell::new(IconDropRecord::default()),
            editor: RefCell::new(None),
            area_handlers: RefCell::new(Vec::new()),
            scroll_policies: crate::viewport::ScrollablePolicies::default(),
        }));
        flow_class.0.replace(view.downgrade());
        let widget = view.widget();
        let weak = view.downgrade();
        let meta = widget.style_class();
        let acc_type = meta.accessible_type().derive(move || Ok(crate::accessibility::Accessible::with_class(Rc::new(IconAccessibleClass(weak.clone())))));
        meta.set_accessible_type(&acc_type).map_err(source)?;
        meta.set_accessible_role(crate::accessibility::AccessibleRole::LAYERED_PANE);
        let weak = view.downgrade();
        widget.set_owned_body_capture(move || weak.upgrade().map(OwnedWidget::new)).map_err(source)?;
        let weak = view.downgrade();
        view.0.lifecycle.set(Some(widget.connect_changed(move |c| {
            if matches!(c, crate::widget::WidgetChange::Destroyed) {
                if let Some(v) = weak.upgrade() { v.dispose_services(); }
            }
        }).map_err(source)?));
        let mask = crate::gdk_event::GdkEventMask::BUTTON_PRESS
            .union(crate::gdk_event::GdkEventMask::BUTTON_RELEASE)
            .union(crate::gdk_event::GdkEventMask::POINTER_MOTION);
        let drag = EventController::with_class_mask(&widget, Rc::new(IconDragPointer(view.downgrade())), mask).map_err(source)?;
        drag.set_propagation_phase(PropagationPhase::Target).map_err(source)?;
        view.0.drag_controller.replace(Some(drag));
        let keys = EventControllerKey::new(&widget).map_err(source)?;
        keys.controller().run_as_class_handler(crate::event_controller::ClassHandlerSlot::AfterChainUp);
        let weak = view.downgrade();
        keys.connect_key_pressed(move |event| weak.upgrade().is_some_and(|v| v.route_key(event)));
        view.0.keys.replace(Some(keys));
        view.install_drag_class_handlers()?;
        let (w1, w2) = (view.downgrade(), view.downgrade());
        let added = area.connect_add_editable(move |e| { if let Some(v) = w1.upgrade() { let _ = v.add_editable(e); } });
        let removed = area.connect_remove_editable(move |e| { if let Some(v) = w2.upgrade() { let _ = v.remove_editable(&e.editor); } });
        view.0.area_handlers.borrow_mut().extend([added, removed]);
        Ok(view)
    }

    pub fn widget(&self) -> WidgetState { self.0.flow.widget() }
    pub fn downgrade(&self) -> WeakIconView { crate::handle::RcHandle::downgrade(self) }
    pub fn cell_area(&self) -> Option<CellArea> { self.0.area.borrow().clone() }
    pub fn get_scroll_policy(&self, axis: WidgetLayoutAxis) -> crate::viewport::ViewportScrollPolicy { self.0.scroll_policies.get(axis) }
    pub fn set_scroll_policy(&self, axis: WidgetLayoutAxis, policy: crate::viewport::ViewportScrollPolicy) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        self.0.scroll_policies.set(&self.widget(), axis, policy).map_err(source)
    }

    fn write_refused(&self) -> bool { self.widget().is_destroyed() }
    fn ensure_writable(&self) -> Result<(), ToolkitError> {
        if self.write_refused() { Err(iv_err(ErrorKind::Destroyed, "icon view: destroyed")) } else { Ok(()) }
    }
    fn area(&self) -> Result<CellArea, ToolkitError> { self.cell_area().ok_or_else(|| iv_err(ErrorKind::Destroyed, "icon view: destroyed")) }
    fn area_context(&self) -> Result<CellAreaContext, ToolkitError> { self.0.context.borrow().clone().ok_or_else(|| iv_err(ErrorKind::Destroyed, "icon view: destroyed")) }
    fn notify(&self, property: IconViewProperty) { self.widget().notify_property(property.name()); }
    fn stop_editing(&self) -> Result<(), ToolkitError> { self.cell_area().map_or(Ok(()), |a| a.stop_editing(true).map_err(source)) }
    fn invalidate_item_sizes(&self) -> Result<(), ToolkitError> { self.0.state.borrow_mut().allocation = None; self.widget().queue_resize_and_draw().map_err(source) }

    fn add_editable(&self, event: &crate::cell_area::CellAreaAddEditable) -> Result<(), ToolkitError> {
        let editor = event.editor.widget();
        editor.set_parent(&self.widget()).map_err(debug_source)?;
        editor.set_allocation_unchecked(gdk_rectangle(event.cell)?).map_err(source)?;
        self.0.editor.replace(Some(IconEditorChild { editor: event.editor.clone(), area: event.cell }));
        self.widget().queue_draw().map_err(source)
    }

    fn remove_editable(&self, editor: &CellEditable) -> Result<(), ToolkitError> {
        let w = editor.widget();
        if w.has_focus() { self.widget().grab_focus().map_err(source)?; }
        if self.0.editor.borrow().as_ref().is_some_and(|c| c.editor.widget().shares_state_with(&w)) {
            self.0.editor.take();
        }
        w.unparent().map_err(debug_source)?;
        self.widget().queue_draw().map_err(source)
    }

    fn paint_editor(&self, paint: &mut CellPaint, host: &CellRenderContext, clip: crate::vector_render::VectorClipRect) -> Result<(), ToolkitError> {
        let Some((editor, area)) = self.0.editor.borrow().as_ref().map(|c| (c.editor.clone(), c.area)) else { return Ok(()) };
        let img = crate::widget_paint::WidgetPaintSnapshot::capture_entry_with_context(&editor.entry(), area, true, host.direction)
            .map_err(source)?
            .paint_entry(host.font.clone(), host.style, host.flatten, host.style.disabled.text)
            .map_err(source)?;
        let clips = img.clips();
        for (i, fill) in img.fills().iter().enumerate() {
            let own = clips.and_then(|c| c[i]).map_or(clip, |o| o.intersection(clip));
            paint.clipped_fills.push(fill.clone().with_clip(own).into());
        }
        Ok(())
    }

    fn dispose_services(&self) {
        if self.0.disposed.replace(true) { return; }
        let (model, items) = {
            let mut s = self.0.state.borrow_mut();
            s.cursor = None; s.anchor = None; s.row_contexts.clear();
            s.drag_destination = None; s.allocation = None; s.scroll_request = None;
            (s.model.take(), std::mem::take(&mut s.items))
        };
        for item in &items { let _ = Self::detach_item_accessible(&self.widget(), item); }
        let (had_model, had_sel) = (model.is_some(), items.iter().any(Item::is_selected));
        drop(model);
        if had_model { self.notify(IconViewProperty::Model); }
        if had_sel { self.0.selection.emit(self); }
        self.0.selection.disconnect_all();
        self.0.activated.disconnect_all();
        self.0.action.disconnect_all();
        self.0.action_after.disconnect_all();
        drop(items);
        self.0.context.take();
        self.0.frame_context.take();
        self.0.model_drag.take();
        self.0.scroll_timer.take();
        self.0.drop_record.take();
        self.0.flow.retire_scroll_adjustments();
        if let Some(area) = self.cell_area() {
            let _ = area.stop_editing(true);
            if let [added, removed] = self.0.area_handlers.take()[..] {
                area.disconnect_add_editable(added);
                area.disconnect_remove_editable(removed);
            }
        }
        self.0.editor.take();
        self.0.area.take();
        self.0.text.take();
        self.0.pixbuf.take();
    }

    // --- Model & synchronization ---

    pub fn get_model(&self) -> Option<ColumnModel> { self.0.state.borrow().model.as_ref().map(|b| b.model.clone()) }

    fn resolve(&self, path: &TreePath) -> Result<(ColumnModel, ColumnIter), ToolkitError> {
        let model = self.get_model().ok_or_else(|| iv_err(ErrorKind::NotFound, "icon view: missing model"))?;
        if path.depth() != 1 { return Err(iv_err(ErrorKind::Io, "icon view: invalid path")); }
        let mut iter = ColumnIter::invalid();
        if !model.get_iter(&mut iter, path).map_err(source)? { return Err(iv_err(ErrorKind::Io, "icon view: invalid path")); }
        Ok((model, iter))
    }

    fn item(&self, path: &TreePath) -> Result<Item, ToolkitError> {
        let (_, iter) = self.resolve(path)?;
        let idx = path.indices().first().copied().unwrap_or(-1);
        let s = self.0.state.borrow();
        usize::try_from(idx).ok().and_then(|i| s.items.get(i)).filter(|it| it.iter == iter)
            .or_else(|| s.items.iter().find(|it| it.iter == iter))
            .cloned()
            .ok_or_else(|| iv_err(ErrorKind::Io, "icon view: invalid path"))
    }

    fn model_rows(model: &ColumnModel) -> Result<Vec<ColumnIter>, ToolkitError> {
        let count = model.iter_n_children(None).map_err(source)?;
        let mut rows = Vec::with_capacity(count);
        for i in 0..count {
            let mut iter = ColumnIter::invalid();
            if !model.iter_nth_child(&mut iter, None, i).map_err(source)? {
                return Err(iv_err(ErrorKind::Io, "icon view: invalid path"));
            }
            rows.push(iter);
        }
        Ok(rows)
    }

    fn validate_string_column(model: &ColumnModel, col: i32) -> Result<(), ToolkitError> {
        if col >= 0 && model.get_column_type(col as usize).map_err(source)? != ColumnType::String {
            return Err(iv_err(ErrorKind::InvalidArgument, "icon view: invalid column"));
        }
        Ok(())
    }

    fn validate_pixbuf_column(model: &ColumnModel, col: i32) -> Result<(), ToolkitError> {
        if col < 0 { return Ok(()); }
        let ty = std::any::TypeId::of::<std::sync::Arc<crate::image::ImagePixels>>();
        match model.get_column_type(col as usize).map_err(source)? {
            ColumnType::Object(Some(t)) | ColumnType::Boxed(t) if t == ty => Ok(()),
            _ => Err(iv_err(ErrorKind::InvalidArgument, "icon view: invalid column")),
        }
    }

    pub fn set_model(&self, model: Option<&ColumnModel>) -> Result<(), ToolkitError> {
        self.widget().ensure_live().map_err(source)?;
        if match (self.get_model(), model) { (None, None) => true, (Some(a), Some(b)) => a.same_model(b), _ => false } {
            return Ok(());
        }
        self.0.state.borrow_mut().scroll_request = None;
        self.stop_editing()?;
        let dirty = self.unselect_all_internal()?;
        if let Some(m) = model {
            Self::validate_pixbuf_column(m, self.get_pixbuf_column())?;
            Self::validate_string_column(m, self.0.state.borrow().icon_name_column)?;
            Self::validate_string_column(m, self.get_text_column())?;
            Self::validate_string_column(m, self.get_markup_column())?;
        }
        self.0.model_drag.take();
        let (retired, items) = {
            let mut s = self.0.state.borrow_mut();
            s.cursor = None; s.anchor = None; s.drag_destination = None;
            s.drag_position = IconViewDropPosition::NoDrop; s.empty_view_drop = false;
            s.allocation = None; s.row_contexts.clear();
            (s.model.take(), std::mem::take(&mut s.items))
        };
        drop(retired);
        self.retire_items(items)?;
        if let Some(m) = model {
            let handlers = ICON_MODEL_SIGNALS.map(|kind| {
                let weak = self.downgrade();
                (kind, m.connect(kind, move |_| { if let Some(v) = weak.upgrade() { let _ = v.synchronize(); } }))
            });
            self.0.state.borrow_mut().model = Some(ModelBinding { model: m.clone(), handlers: handlers.to_vec() });
        }
        self.synchronize()?;
        self.notify(IconViewProperty::Model);
        if dirty { self.selection_changed(); }
        Ok(()) // synchronize_items already queued the resize.
    }

    fn retire_items(&self, items: Vec<Item>) -> Result<(), ToolkitError> {
        let mut first = None;
        for item in items {
            if let Err(e) = Self::detach_item_accessible(&self.widget(), &item) { first.get_or_insert(e); }
        }
        first.map_or(Ok(()), Err)
    }

    fn detach_item_accessible(widget: &WidgetState, item: &Item) -> Result<(), ToolkitError> {
        let child = item.record.accessible.borrow_mut().take();
        if let (Some(parent), Some(child)) = (widget.peek_accessible(), child) {
            child.retire_parent(&parent).map_err(source)?;
        }
        Ok(())
    }

    pub fn synchronize(&self) -> Result<(), ToolkitError> {
        if self.0.syncing.replace(true) { return Ok(()); }
        let res = self.synchronize_items();
        self.0.syncing.set(false);
        if res? { self.selection_changed(); }
        Ok(())
    }

    fn synchronize_items(&self) -> Result<bool, ToolkitError> {
        let rows = match self.get_model() { Some(m) => Self::model_rows(&m)?, None => Vec::new() };
        let present: BTreeSet<ColumnIter> = rows.iter().copied().collect();
        let retired = {
            let mut s = self.0.state.borrow_mut();
            s.allocation = None;
            let mut known: BTreeMap<ColumnIter, Item> = std::mem::take(&mut s.items).into_iter().map(|i| (i.iter, i)).collect();
            s.items = rows.iter().map(|it| known.remove(it).unwrap_or_else(|| Item::new(*it))).collect();
            if !s.cursor.is_some_and(|it| present.contains(&it)) { s.cursor = None; }
            if !s.anchor.is_some_and(|it| present.contains(&it)) { s.anchor = None; }
            if !s.last_single_clicked.is_some_and(|it| present.contains(&it)) { s.last_single_clicked = None; }
            known.into_values().collect::<Vec<_>>()
        };
        let lost = retired.iter().any(Item::is_selected);
        self.retire_items(retired)?;
        self.widget().queue_resize_and_draw().map_err(source)?;
        Ok(lost)
    }

    // --- Selection & accessibility ---

    pub fn get_selection_mode(&self) -> ListSelectionMode { self.0.flow.selection_mode() }
    pub fn get_accessible(&self) -> Result<crate::accessibility::Accessible, ToolkitError> { self.widget().get_accessible().map_err(source) }

    pub fn set_selection_mode(&self, mode: ListSelectionMode) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        let prev = self.get_selection_mode();
        if prev == mode { return Ok(()); }
        if prev != ListSelectionMode::Browse && (mode == ListSelectionMode::None || prev == ListSelectionMode::Multiple) {
            if self.unselect_all_internal()? { self.selection_changed(); }
        }
        self.0.flow.commit_selection_mode(mode);
        self.notify(IconViewProperty::SelectionMode);
        Ok(())
    }

    fn accessible_child(&self, parent: &crate::accessibility::Accessible, index: i32) -> Result<Option<crate::accessibility::Accessible>, ToolkitError> {
        let Some(item) = usize::try_from(index).ok().and_then(|i| self.0.state.borrow().items.get(i).cloned()) else {
            return Ok(None);
        };
        let cached = item.record.accessible.borrow().clone();
        let acc = cached.unwrap_or_else(|| {
            let a = crate::accessibility::Accessible::with_class(Rc::new(IconItemAccessibleClass(Rc::downgrade(&item.record))));
            a.set_role(crate::accessibility::AccessibleRole::ICON);
            item.record.accessible.replace(Some(a.clone()));
            a
        });
        if !acc.get_parent().is_some_and(|c| c.same_object(parent)) {
            acc.set_parent(Some(parent)).map_err(source)?;
        }
        Ok(Some(acc))
    }

    fn unselect_all_internal(&self) -> Result<bool, ToolkitError> {
        self.unselect_except(None)
    }

    fn unselect_except(&self, keep: Option<ColumnIter>) -> Result<bool, ToolkitError> {
        let items: Vec<_> = self.0.state.borrow().items.iter()
            .filter(|i| i.is_selected() && Some(i.iter) != keep).cloned().collect();
        let mut dirty = false;
        for item in &items { dirty |= self.set_item_selected(item, false)?; }
        Ok(dirty)
    }

    fn redraw_item(&self, iter: ColumnIter) -> Result<(), ToolkitError> {
        let state = self.0.state.borrow();
        let Some(layout) = &state.allocation else { return Ok(()) };
        let Some(item) = layout.items.iter().find(|item| item.iter == iter) else { return Ok(()) };
        let (dx, dy) = self.bin_window_position()?;
        let rect = item.background.translated(dx - layout.bounds.x(), dy - layout.bounds.y())?;
        drop(state);
        self.widget().queue_draw_area(rect.x() as i32, rect.y() as i32, rect.width() as i32, rect.height() as i32)
    }

    fn set_item_selected(&self, item: &Item, value: bool) -> Result<bool, ToolkitError> {
        if item.record.selected.replace(value) == value { return Ok(false); }
        self.redraw_item(item.iter)?;
        if let Some(acc) = item.record.accessible.borrow().clone() { acc.notify_selected(value); }
        Ok(true)
    }

    pub fn get_selected_items(&self) -> Result<Vec<TreePath>, ToolkitError> {
        let Some(model) = self.get_model() else { return Ok(Vec::new()) };
        self.0.state.borrow().items.iter().filter(|i| i.is_selected())
            .map(|i| model.get_path(&i.iter).map_err(source)).collect()
    }

    fn item_at_first_index(&self, path: &TreePath) -> Result<Item, ToolkitError> {
        let idx = path.indices().first().copied().ok_or_else(|| iv_err(ErrorKind::Io, "icon view: invalid path"))?;
        usize::try_from(idx).ok().and_then(|i| self.0.state.borrow().items.get(i).cloned())
            .ok_or_else(|| iv_err(ErrorKind::Io, "icon view: invalid path"))
    }

    pub fn path_is_selected(&self, path: &TreePath) -> Result<bool, ToolkitError> {
        match self.item_at_first_index(path) {
            Ok(item) => Ok(item.is_selected()),
            Err(ref e) if e.has_tag("icon view: invalid path") || e.has_tag("icon view: missing model") => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub fn select_path(&self, path: &TreePath) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        self.get_model().ok_or_else(|| iv_err(ErrorKind::NotFound, "icon view: missing model"))?;
        self.select_item(&self.item_at_first_index(path)?)
    }

    pub fn unselect_path(&self, path: &TreePath) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        self.get_model().ok_or_else(|| iv_err(ErrorKind::NotFound, "icon view: missing model"))?;
        self.unselect_item(&self.item_at_first_index(path)?)
    }

    fn select_item(&self, item: &Item) -> Result<(), ToolkitError> {
        let mode = self.get_selection_mode();
        if item.is_selected() || mode == ListSelectionMode::None { return Ok(()); }
        if mode != ListSelectionMode::Multiple { self.unselect_all_internal()?; }
        self.set_item_selected(item, true)?;
        self.selection_changed();
        Ok(())
    }

    fn unselect_item(&self, item: &Item) -> Result<(), ToolkitError> {
        if !item.is_selected() || matches!(self.get_selection_mode(), ListSelectionMode::None | ListSelectionMode::Browse) { return Ok(()); }
        self.set_item_selected(item, false)?;
        self.selection_changed();
        Ok(())
    }

    pub fn select_all(&self) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        if self.get_selection_mode() != ListSelectionMode::Multiple { return Ok(()); }
        let items = self.0.state.borrow().items.clone();
        let mut dirty = false;
        for item in &items { dirty |= self.set_item_selected(item, true)?; }
        if dirty { self.selection_changed(); }
        Ok(())
    }

    pub fn unselect_all(&self) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        if self.get_selection_mode() == ListSelectionMode::Browse { return Ok(()); }
        if self.unselect_all_internal()? { self.selection_changed(); }
        Ok(())
    }

    pub fn selected_foreach(&self, mut f: impl FnMut(&IconView, &TreePath)) -> Result<(), ToolkitError> {
        for path in &self.get_selected_items()? { f(self, path); }
        Ok(())
    }

    fn selection_changed(&self) { self.0.selection.emit(self); }

    pub fn item_activated(&self, path: &TreePath) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        let (model, iter) = self.resolve(path)?;
        self.0.activated.emit(&IconViewItemEvent { view: self.clone(), model, path: path.clone(), iter });
        Ok(())
    }

    fn set_draw_focus(&self, visible: bool) -> Result<(), ToolkitError> {
        let mut state = self.0.state.borrow_mut();
        if state.draw_focus == visible { return Ok(()); }
        state.draw_focus = visible;
        let cursor = state.cursor;
        drop(state);
        if let Some(iter) = cursor && self.widget().has_focus() { self.redraw_item(iter)?; }
        Ok(())
    }

    pub fn click_item(&self, path: &TreePath, clicks: u32) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        self.widget().ensure_interactive().map_err(source)?;
        let item = self.item(path)?;
        self.set_draw_focus(false)?;
        self.set_cursor_item(item.iter, None)?;
        let single = self.get_activate_on_single_click();
        let activates = (clicks == 1 && single) || (clicks == 2 && !single);
        if clicks == 1 || activates { self.select_item(&item)?; }
        if activates { self.item_activated(path)?; }
        Ok(())
    }

    // --- Properties & managed renderers ---

    pub fn get_activate_on_single_click(&self) -> bool { self.0.flow.activate_on_single_click() }
    pub fn set_activate_on_single_click(&self, value: bool) {
        if !self.write_refused() && self.get_activate_on_single_click() != value {
            self.0.flow.commit_activate_on_single_click(value);
            self.notify(IconViewProperty::ActivateOnSingleClick);
        }
    }

    pub fn get_item_orientation(&self) -> BoxOrientation { self.0.state.borrow().item_orientation }
    pub fn set_item_orientation(&self, value: BoxOrientation) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        if self.get_item_orientation() == value { return Ok(()); }
        self.0.state.borrow_mut().item_orientation = value;
        if let Some(area) = self.cell_area() {
            area.set_orientation(value);
            self.area_context()?.reset();
        }
        self.stop_editing()?;
        self.invalidate_item_sizes()?;
        if self.cell_area().is_some() {
            self.update_text_cell()?;
            self.update_pixbuf_cell()?;
        }
        self.notify(IconViewProperty::ItemOrientation);
        Ok(())
    }

    fn set_layout_field<T: Copy + PartialEq>(&self, prop: IconViewProperty, get: impl Fn(&State) -> T, set: impl FnOnce(&mut State, T), value: T) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        if get(&self.0.state.borrow()) == value { return Ok(()); }
        set(&mut self.0.state.borrow_mut(), value);
        self.stop_editing()?;
        self.invalidate_item_sizes()?;
        self.notify(prop);
        Ok(())
    }

    pub fn get_spacing(&self) -> i32 { self.0.state.borrow().spacing }
    pub fn set_spacing(&self, value: i32) -> Result<(), ToolkitError> {
        self.set_layout_field(IconViewProperty::Spacing, |s| s.spacing, |s, v| s.spacing = v, value)?;
        self.area()?.set_spacing(value);
        Ok(())
    }
    pub fn get_columns(&self) -> i32 { self.0.state.borrow().columns }
    pub fn set_columns(&self, value: i32) -> Result<(), ToolkitError> { self.set_layout_field(IconViewProperty::Columns, |s| s.columns, |s, v| s.columns = v, value) }
    pub fn get_item_padding(&self) -> u32 { self.0.state.borrow().padding }
    pub fn set_item_padding(&self, value: u32) -> Result<(), ToolkitError> { self.set_layout_field(IconViewProperty::ItemPadding, |s| s.padding, |s, v| s.padding = v, value) }
    pub fn get_margin(&self) -> u32 { self.0.state.borrow().margin }
    pub fn set_margin(&self, value: u32) -> Result<(), ToolkitError> { self.set_layout_field(IconViewProperty::Margin, |s| s.margin, |s, v| s.margin = v, value) }

    pub fn get_item_width(&self) -> i32 { self.0.state.borrow().item_width }
    pub fn set_item_width(&self, value: i32) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        if self.get_item_width() == value { return Ok(()); }
        self.0.state.borrow_mut().item_width = value;
        self.stop_editing()?;
        self.invalidate_item_sizes()?;
        if self.cell_area().is_some() { self.update_text_cell()?; }
        self.notify(IconViewProperty::ItemWidth);
        Ok(())
    }

    fn set_flow_spacing(&self, prop: IconViewProperty, cur: u32, set: impl FnOnce(&FlowBox, u32), value: u32) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        if cur == value { return Ok(()); }
        let _freeze = self.widget().freeze_notify();
        set(&self.0.flow, value);
        self.stop_editing()?;
        self.invalidate_item_sizes()?;
        self.notify(prop);
        Ok(())
    }

    pub fn get_column_spacing(&self) -> u32 { self.0.flow.column_spacing() }
    pub fn set_column_spacing(&self, value: u32) -> Result<(), ToolkitError> {
        self.set_flow_spacing(IconViewProperty::ColumnSpacing, self.get_column_spacing(), FlowBox::set_column_spacing, value)
    }
    pub fn get_row_spacing(&self) -> u32 { self.0.flow.row_spacing() }
    pub fn set_row_spacing(&self, value: u32) -> Result<(), ToolkitError> {
        self.set_flow_spacing(IconViewProperty::RowSpacing, self.get_row_spacing(), FlowBox::set_row_spacing, value)
    }

    pub fn get_text_column(&self) -> i32 { self.0.state.borrow().text_column }
    pub fn set_text_column(&self, value: i32) -> Result<(), ToolkitError> { self.ensure_writable()?; self.set_text_source_column(value, false) }
    pub fn get_markup_column(&self) -> i32 { self.0.state.borrow().markup_column }
    pub fn set_markup_column(&self, value: i32) -> Result<(), ToolkitError> { self.ensure_writable()?; self.set_text_source_column(value, true) }
    pub fn get_pixbuf_column(&self) -> i32 { self.0.state.borrow().pixbuf_column }
    pub fn text_renderer(&self) -> Option<CellRendererText> { self.0.text.borrow().clone() }
    pub fn pixbuf_renderer(&self) -> Option<CellRendererPixbuf> { self.0.pixbuf.borrow().clone() }

    fn managed_renderer(&self, kind: ManagedIconCell) -> Option<CellRenderer> {
        match kind {
            ManagedIconCell::Text => self.text_renderer().map(|c| c.renderer()),
            ManagedIconCell::Pixbuf => self.pixbuf_renderer().map(|c| c.renderer()),
        }
    }

    fn ensure_managed_cell(&self, kind: ManagedIconCell) -> Result<CellRenderer, ToolkitError> {
        if let Some(r) = self.managed_renderer(kind) { return Ok(r); }
        let area = self.area()?;
        let (renderer, packed) = match kind {
            ManagedIconCell::Text => {
                let cell = CellRendererText::new();
                let r = cell.renderer();
                self.0.text.replace(Some(cell));
                let p = area.layout_pack_end(&r, false);
                (r, p)
            }
            ManagedIconCell::Pixbuf => {
                let cell = CellRendererPixbuf::new();
                let r = cell.renderer();
                self.0.pixbuf.replace(Some(cell));
                let p = area.layout_pack_start(&r, false);
                (r, p)
            }
        };
        if let Err(e) = packed {
            match kind { ManagedIconCell::Text => { self.0.text.take(); } ManagedIconCell::Pixbuf => { self.0.pixbuf.take(); } }
            return Err(source(e));
        }
        Ok(renderer)
    }

    fn remove_managed_cell(&self, kind: ManagedIconCell) -> Result<(), ToolkitError> {
        let Some(r) = self.managed_renderer(kind) else { return Ok(()) };
        let res = self.area()?.remove(&r).map_err(source);
        match kind { ManagedIconCell::Text => { self.0.text.take(); } ManagedIconCell::Pixbuf => { self.0.pixbuf.take(); } }
        res
    }

    fn update_text_cell(&self) -> Result<(), ToolkitError> {
        let (col, prop) = if self.get_markup_column() >= 0 { (self.get_markup_column(), "markup") } else { (self.get_text_column(), "text") };
        if col < 0 { return self.remove_managed_cell(ManagedIconCell::Text); }
        let renderer = self.ensure_managed_cell(ManagedIconCell::Text)?;
        let layout = self.area()?.layout();
        layout.clear_attributes(&renderer).map_err(source)?;
        layout.add_attribute(&renderer, prop, col as usize).map_err(source)?;
        let (align, xalign, yalign) = if self.get_item_orientation() == BoxOrientation::Vertical { (1, 0.5, 0.0) } else { (0, 0.0, 0.5) };
        let _freeze = renderer.freeze_notifications();
        for (name, val) in [("alignment", CellValue::I32(align)), ("wrap-mode", CellValue::I32(2)), ("xalign", CellValue::F32(xalign)), ("yalign", CellValue::F32(yalign))] {
            renderer.set_property(name, val).map_err(source)?;
        }
        Ok(())
    }

    fn update_pixbuf_cell(&self) -> Result<(), ToolkitError> {
        let col = self.get_pixbuf_column();
        let (col, property) = if col >= 0 { (col, "pixbuf") }
            else { (self.0.state.borrow().icon_name_column, "icon-name") };
        if col < 0 { return self.remove_managed_cell(ManagedIconCell::Pixbuf); }
        let renderer = self.ensure_managed_cell(ManagedIconCell::Pixbuf)?;
        let layout = self.area()?.layout();
        layout.clear_attributes(&renderer).map_err(source)?;
        layout.add_attribute(&renderer, property, col as usize).map_err(source)?;
        let _freeze = renderer.freeze_notifications();
        let (x, y) = if property == "icon-name" { (0.5, 0.5) }
            else if self.get_item_orientation() == BoxOrientation::Vertical { (0.5, 1.0) } else { (0.0, 0.0) };
        renderer.set_alignment(x, y).map_err(source)
    }

    fn adjust_wrap_width(&self, host: &CellRenderContext) -> Result<(), ToolkitError> {
        let Some(text) = self.text_renderer() else { return Ok(()) };
        if self.0.uniform && self.get_item_orientation() == BoxOrientation::Vertical && self.get_item_width() > 0 {
            return text.renderer().set_property("width", CellValue::I32(self.get_item_width()));
        }
        let mut host = host.clone();
        host.widget = self.widget();
        let pixbuf = self.pixbuf_renderer();
        let pw = match &pixbuf {
            Some(p) => i64::from(p.renderer().get_preferred_width(&host).map_err(source)?.minimum),
            None => 0,
        };
        let iw = i64::from(self.get_item_width());
        let mut w = if iw >= 0 {
            let avail = if self.get_item_orientation() == BoxOrientation::Vertical { iw } else { iw - pw };
            avail - i64::from(self.get_item_padding()) * 4
        } else {
            (pw * 2).max(ICON_TEXT_MINIMUM_WRAP_WIDTH)
        };
        if pixbuf.is_some() { w = (w * 2).max(ICON_TEXT_MINIMUM_WRAP_WIDTH); }
        let w = narrow_i32(w)?;
        let r = text.renderer();
        r.set_property("wrap-width", CellValue::I32(w)).map_err(source)?;
        r.set_property("width", CellValue::I32(w)).map_err(source)
    }

    fn set_column_prop(&self, value: i32, cur: i32, prop: IconViewProperty, pixbuf: bool, assign: impl FnOnce(&mut State)) -> Result<(), ToolkitError> {
        if cur == value { return Ok(()); }
        if value < -1 { return Err(iv_err(ErrorKind::InvalidArgument, "icon view: invalid column")); }
        if let Some(m) = self.get_model() {
            if pixbuf { Self::validate_pixbuf_column(&m, value)?; } else { Self::validate_string_column(&m, value)?; }
        }
        { let mut s = self.0.state.borrow_mut(); assign(&mut s); s.allocation = None; }
        if !self.0.disposed.get() {
            self.stop_editing()?;
            if pixbuf { self.update_pixbuf_cell()?; } else { self.update_text_cell()?; }
            self.widget().queue_resize_and_draw().map_err(source)?;
        }
        self.notify(prop);
        Ok(())
    }

    fn set_text_source_column(&self, value: i32, markup: bool) -> Result<(), ToolkitError> {
        let (cur, prop) = if markup { (self.get_markup_column(), IconViewProperty::MarkupColumn) } else { (self.get_text_column(), IconViewProperty::TextColumn) };
        self.set_column_prop(value, cur, prop, false, |s| if markup { s.markup_column = value; } else { s.text_column = value; })
    }

    pub fn set_pixbuf_column(&self, column: i32) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        self.set_column_prop(column, self.get_pixbuf_column(), IconViewProperty::PixbufColumn, true, |s| s.pixbuf_column = column)
    }

    // --- Pointer, rubber band, and drag-and-drop ---

    pub fn model_drag_source(&self) -> Option<IconViewDragConfiguration> { self.0.state.borrow().drag_source.clone() }
    pub fn model_drag_dest(&self) -> Option<IconViewDragConfiguration> { self.0.state.borrow().drag_dest.clone() }
    pub fn get_reorderable(&self) -> bool { self.0.state.borrow().reorderable }

    pub fn enable_model_drag_source(&self, start_button_mask: u32, targets: &[SelectionTargetEntry], actions: crate::gdk_drag::GdkDragActions) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        let w = self.widget();
        w.ensure_live().map_err(source)?;
        w.drag_source_set(0, targets, actions).map_err(source)?;
        self.0.state.borrow_mut().drag_source = Some(IconViewDragConfiguration {
            start_button_mask,
            targets: crate::selection_data::SelectionTargetList::from_table(targets),
            actions,
        });
        self.unset_reorderable();
        Ok(())
    }

    pub fn enable_model_drag_dest(&self, targets: &[SelectionTargetEntry], actions: crate::gdk_drag::GdkDragActions) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        let w = self.widget();
        w.ensure_live().map_err(source)?;
        w.drag_dest_set(Default::default(), Some(targets), actions).map_err(source)?;
        self.0.state.borrow_mut().drag_dest = Some(IconViewDragConfiguration {
            start_button_mask: 0,
            targets: crate::selection_data::SelectionTargetList::from_table(targets),
            actions,
        });
        self.unset_reorderable();
        Ok(())
    }

    pub fn unset_model_drag_source(&self) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        let w = self.widget();
        w.ensure_live().map_err(source)?;
        if self.0.state.borrow_mut().drag_source.take().is_some() { w.drag_source_unset().map_err(source)?; }
        self.unset_reorderable();
        Ok(())
    }

    pub fn unset_model_drag_dest(&self) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        let w = self.widget();
        w.ensure_live().map_err(source)?;
        if self.0.state.borrow_mut().drag_dest.take().is_some() { w.drag_dest_unset().map_err(source)?; }
        self.unset_reorderable();
        Ok(())
    }

    fn unset_reorderable(&self) {
        if std::mem::replace(&mut self.0.state.borrow_mut().reorderable, false) {
            self.notify(IconViewProperty::Reorderable);
        }
    }

    pub fn set_reorderable(&self, value: bool) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        self.widget().ensure_live().map_err(source)?;
        if self.get_reorderable() == value { return Ok(()); }
        if value {
            use crate::selection_data::SelectionTargetFlags;
            let flags = SelectionTargetFlags::new(SelectionTargetFlags::SAME_WIDGET).map_err(source)?;
            let targets = [SelectionTargetEntry::new(TREE_MODEL_ROW_TARGET, flags, 0).map_err(source)?];
            let actions = crate::gdk_drag::GdkDragActions::new([GdkDragAction::Move]);
            self.enable_model_drag_source(crate::gdk_event::GDK_BUTTON1_MASK, &targets, actions)?;
            self.enable_model_drag_dest(&targets, actions)?;
        } else {
            self.unset_model_drag_source()?;
            self.unset_model_drag_dest()?;
        }
        self.0.state.borrow_mut().reorderable = value;
        self.notify(IconViewProperty::Reorderable);
        Ok(())
    }

    pub(crate) fn set_drag_dest_item(&self, path: Option<&TreePath>, position: IconViewDropPosition) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        let empty = match (path, self.get_model()) {
            (Some(p), Some(m)) => position == IconViewDropPosition::Above && p.indices() == [0] && m.iter_n_children(None).map_err(source)? == 0,
            _ => false,
        };
        let iter = path.and_then(|p| self.resolve(p).ok().map(|(_, it)| it));
        let previous = {
            let mut s = self.0.state.borrow_mut();
            if s.drag_destination == iter && s.drag_position == position && s.empty_view_drop == empty { return Ok(()); }
            s.drag_position = position;
            s.empty_view_drop = empty;
            std::mem::replace(&mut s.drag_destination, iter)
        };
        if let Some(old) = previous { self.redraw_item(old)?; }
        if let Some(new) = iter && Some(new) != previous { self.redraw_item(new)?; }
        Ok(())
    }

    pub(crate) fn get_drag_dest_item(&self) -> Result<(Option<TreePath>, IconViewDropPosition), ToolkitError> {
        let (iter, pos, empty) = { let s = self.0.state.borrow(); (s.drag_destination, s.drag_position, s.empty_view_drop) };
        let path = match (iter, self.get_model()) {
            (Some(it), Some(m)) if m.iter_is_valid(&it) => Some(m.get_path(&it).map_err(source)?),
            _ if empty => Some(TreePath::new_first()),
            _ => None,
        };
        Ok((path, pos))
    }

    pub fn get_dest_item_at_pos(&self, x: i64, y: i64) -> Result<Option<(TreePath, IconViewDropPosition)>, ToolkitError> {
        if x < 0 || y < 0 { return Err(iv_err(ErrorKind::InvalidArgument, "icon view: invalid value")); }
        let [h, v] = self.axes()?;
        let Some((item, _)) = self.item_at_coords((x as f64 + h.get_value()).trunc() as i64, (y as f64 + v.get_value()).trunc() as i64, false)? else {
            return Ok(None);
        };
        let bounds = self.stored_layout()?.bounds;
        let (l, t) = (item.cell.x() - bounds.x(), item.cell.y() - bounds.y());
        let (w, h) = (i64::from(item.cell.width()), i64::from(item.cell.height()));
        let pos = if x < l + w / 4 { IconViewDropPosition::Left }
            else if x > l + w * 3 / 4 { IconViewDropPosition::Right }
            else if y < t + h / 4 { IconViewDropPosition::Above }
            else if y > t + h * 3 / 4 { IconViewDropPosition::Below }
            else { IconViewDropPosition::Into };
        Ok(Some((self.item_path(&item.iter)?, pos)))
    }

    pub fn create_drag_icon(
        &self,
        path: &TreePath,
        context: &CellRenderContext,
        renderer: &crate::renderer::Renderer,
        output_profile: crate::color::RgbProfile,
        coverage: crate::vector_render::VectorCoverage,
    ) -> Result<crate::renderer::VectorRenderedFrame, ToolkitError> {
        let item = self.item_at_first_index(path)?;
        let (alloc, row_ctx, _) = self.laid_out_item(item.iter)?.ok_or_else(|| iv_err(ErrorKind::NotFound, "icon view: missing allocation"))?;
        let mut host = context.clone();
        host.widget = self.widget();
        let style = self.widget().get_style_context().map_err(source)?;
        let outer = alloc.background;
        let clip = crate::vector_render::VectorClipRect::from_rect(outer).map_err(source)?;
        let mut req = StyleRenderRequest::new(host.clone(), outer);
        req.clip = Some(clip);
        let mut paint = req.paint_default(StylePrimitive::Background, Some(&style)).map_err(source)?;
        let focused = self.widget().has_focus() && self.0.state.borrow().cursor == Some(item.iter);
        paint.clipped_fills.extend(self.paint_item(&IconPaintItem { allocated: &alloc, context: &row_ctx, focused, draw_focus: false }, &host, &style, clip, None)?.clipped_fills);
        let tf = crate::vector_transform::VectorTransform::translation(-(outer.x() as f64), -(outer.y() as f64)).map_err(source)?;
        let fills = paint.clipped_fills.into_iter().map(|f| f.transformed(tf).map_err(source)).collect::<Result<Vec<_>, _>>()?;
        let dims = crate::geometry::PixelDimensions::new(outer.width(), outer.height()).map_err(source)?;
        let scene = crate::vector_render::VectorScene::prepare_clipped_paints(dims, crate::surface::RgbaPixel::BLACK, output_profile, coverage, &fills).map_err(source)?;
        renderer.render_vector(&scene).map_err(source)
    }

    fn event_bin_point(&self, point: GdkEventPoint) -> Result<(i64, i64), ToolkitError> {
        if !point.x.is_finite() || !point.y.is_finite() {
            return Err(iv_err(ErrorKind::InvalidArgument, "icon view: invalid value"));
        }
        self.convert_widget_to_bin_window_coords(point.x.trunc() as i64, point.y.trunc() as i64)
    }

    fn press_item(&self, event: &GdkEvent) -> Result<(), ToolkitError> {
        let (Some(button), Some(point)) = (event.get_button(), event.get_coords()) else { return Ok(()) };
        let laid_out = self.0.state.borrow().allocation.is_some();
        let Some(model) = self.get_model().filter(|_| laid_out) else { return Ok(()) };
        if button != crate::gdk_event::GDK_BUTTON_PRIMARY || event.get_event_type() == GdkEventType::DoubleButtonPress {
            return Ok(());
        }
        let w = self.widget();
        if w.can_focus() && !w.has_focus() { w.grab_focus().map_err(source)?; }
        let (x, y) = self.event_bin_point(point)?;
        let state = event.get_state().unwrap_or(0);
        let masks = selection_masks(&w);
        let (extend, modify) = (state & masks.extend == masks.extend, state & masks.modify == masks.modify);
        let mode = self.get_selection_mode();
        let cell = self.item_at_coords(x, y, true)?.and_then(|(_, c)| c);
        let target = self.item_at_coords(x, y, false)?
            .and_then(|(a, _)| Some((self.item_for(a.iter)?, a)))
            .filter(|(it, _)| cell.is_some() || it.is_selected());
        let mut dirty = false;
        match &target {
            Some((item, alloc)) => {
                let cursor_cell = cell.clone().filter(CellRenderer::is_activatable);
                self.scroll_to_item(item.iter, None)?;
                if mode == ListSelectionMode::None {
                    self.set_cursor_item(item.iter, cursor_cell.as_ref())?;
                } else if mode == ListSelectionMode::Multiple && extend {
                    self.set_cursor_item(item.iter, cursor_cell.as_ref())?;
                    dirty = self.select_from_anchor(alloc)?;
                } else {
                    let selected = item.is_selected();
                    if (mode == ListSelectionMode::Multiple || (mode == ListSelectionMode::Single && selected)) && modify {
                        dirty |= self.set_item_selected(item, !selected)?;
                    } else {
                        dirty |= self.unselect_except(Some(item.iter))?;
                        dirty |= self.set_item_selected(item, true)?;
                    }
                    self.set_cursor_item(item.iter, cursor_cell.as_ref())?;
                    self.0.state.borrow_mut().anchor = Some(item.iter);
                }
                self.0.state.borrow_mut().last_single_clicked = Some(item.iter);
                self.stop_editing()?;
                if cursor_cell.is_some() { self.activate_item(item, false)?; }
            }
            None => {
                if mode != ListSelectionMode::Browse && !modify { dirty = self.unselect_all_internal()?; }
                if mode == ListSelectionMode::Multiple { self.start_rubber_band(x, y)?; }
            }
        }
        self.set_draw_focus(false)?;
        if dirty { self.selection_changed(); }
        if self.second_press(event.get_time(), x, y) {
            let hit = self.item_at_coords(x, y, false)?.map(|(it, _)| it.iter);
            let first = self.0.state.borrow_mut().last_single_clicked.take();
            self.0.pressed_button.set(None);
            if !self.get_activate_on_single_click() && let Some(iter) = hit && first == Some(iter) {
                self.item_activated(&model.get_path(&iter).map_err(source)?)?;
            }
        }
        Ok(())
    }

    fn second_press(&self, time: u32, x: i64, y: i64) -> bool {
        let setting = |name, def: u32| u32::try_from(self.widget().setting_integer(name, i64::from(def))).unwrap_or(def);
        let limit = setting("gtk-double-click-time", crate::settings::DEFAULT_DOUBLE_CLICK_MILLISECONDS);
        let dist = i64::from(setting("gtk-double-click-distance", crate::settings::DEFAULT_DOUBLE_CLICK_DISTANCE));
        let matched = self.0.last_press.get().is_some_and(|(t, lx, ly)| {
            time.wrapping_sub(t) < limit && (x - lx).abs() <= dist && (y - ly).abs() <= dist
        });
        self.0.last_press.set(if matched { None } else { Some((time, x, y)) });
        matched
    }

    // Pointer and keyboard ranges have the same rectangular selection.
    fn select_from_anchor(&self, target: &IconViewItemAllocation) -> Result<bool, ToolkitError> {
        let layout = self.stored_layout()?;
        let anchor = *self.0.state.borrow_mut().anchor.get_or_insert(target.iter);
        let anchor = layout.items.iter().find(|a| a.iter == anchor).unwrap_or(target);
        let rows = anchor.row.min(target.row)..=anchor.row.max(target.row);
        let cols = anchor.column.min(target.column)..=anchor.column.max(target.column);
        let changes: Vec<_> = self.0.state.borrow().items.iter().zip(&layout.items).filter_map(|(it, a)| {
            let selected = rows.contains(&a.row) && cols.contains(&a.column);
            (it.is_selected() != selected).then(|| (it.clone(), selected))
        }).collect();
        let dirty = !changes.is_empty();
        for (item, selected) in changes { self.set_item_selected(&item, selected)?; }
        Ok(dirty)
    }

    fn start_rubber_band(&self, x: i64, y: i64) -> Result<(), ToolkitError> {
        if self.0.rubber_band.borrow().is_some() { return Ok(()); }
        for item in &self.0.state.borrow().items {
            item.record.selected_before_rubberband.set(item.record.selected.get());
        }
        let parent = self.widget().get_style_context().map_err(source)?;
        // Classic shows selection on the tiles alone. Only a theme that paints
        // the drag rectangle needs to invalidate it as the pointer moves.
        let style = parent.capture()?.child(ICON_RUBBER_BAND_NODE, &[], parent.get_state())?.computed();
        let overlay = if style.background.alpha() > 0.0 || style.background_image.is_some() || css_border_visible(&style) {
            Some(Box::new(CssGadget::new(style)?))
        } else { None };
        self.0.rubber_band.replace(Some(IconRubberBand { start: (x, y), end: (x, y), overlay }));
        Ok(())
    }

    fn update_rubber_band(&self, x: i64, y: i64) -> Result<(), ToolkitError> {
        let ((x1, y1), (x2, y2), damage) = {
            let mut band = self.0.rubber_band.borrow_mut();
            let Some(band) = band.as_mut() else { return Ok(()) };
            let end = (x.max(0), y.max(0));
            if band.end == end { return Ok(()); }
            let old = band.rect()?;
            band.end = end;
            let damage = if band.overlay.is_some() { Some([old, band.rect()?]) } else { None };
            (band.start, band.end, damage)
        };
        let rect = (x1.min(x2), y1.min(y2), x1.abs_diff(x2), y1.abs_diff(y2));
        let layout = self.stored_layout()?;
        let mut dirty = false;
        for (index, alloc) in layout.items.iter().enumerate() {
            let Some(item) = self.0.state.borrow().items.get(index).cloned() else { continue };
            let inside = self.item_hit_test(&layout, alloc, rect)?;
            dirty |= self.set_item_selected(&item, inside ^ item.record.selected_before_rubberband.get())?;
        }
        if let Some([old, new]) = damage {
            self.redraw_band(old)?;
            self.redraw_band(new)?;
        }
        if dirty { self.selection_changed(); }
        Ok(())
    }

    fn item_hit_test(&self, layout: &IconViewAllocation, alloc: &IconViewItemAllocation, (x, y, w, h): (i64, i64, u64, u64)) -> Result<bool, ToolkitError> {
        let (w, h) = (i64::try_from(w).map_err(|_| iv_err(ErrorKind::InvalidArgument, "icon view: invalid value"))?,
                      i64::try_from(h).map_err(|_| iv_err(ErrorKind::InvalidArgument, "icon view: invalid value"))?);
        let (ox, oy) = (layout.bounds.x(), layout.bounds.y());
        let overlaps = |r: PixelRect| {
            let (l, t) = (r.x() - ox, r.y() - oy);
            (x + w).min(l + i64::from(r.width())) > x.max(l) && (y + h).min(t + i64::from(r.height())) > y.max(t)
        };
        if !overlaps(alloc.cell) { return Ok(false); }
        let (Some(ctx), Some(host)) = (self.0.state.borrow().row_contexts.get(alloc.row).cloned(), self.0.frame_context.borrow().clone()) else {
            return Ok(false);
        };
        self.apply_item(&alloc.iter)?;
        let area = self.area()?;
        for r in area.layout().get_cells() {
            if area.get_cell_allocation(&ctx, &host, &r, alloc.cell).map_err(source)?.is_some_and(overlaps) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn redraw_band(&self, rect: PixelRect) -> Result<(), ToolkitError> {
        let (x, y) = self.bin_window_position()?;
        let rect = rect.translated(x, y)?;
        self.widget().queue_draw_area(rect.x() as i32, rect.y() as i32, rect.width() as i32, rect.height() as i32)
    }

    fn stop_rubber_band(&self) -> Result<(), ToolkitError> {
        if let Some(band) = self.0.rubber_band.take() && band.overlay.is_some() { self.redraw_band(band.rect()?)?; }
        Ok(())
    }

    fn track_drag_press(&self, event: &GdkEvent) -> Result<(), ToolkitError> {
        let (Some(btn), Some(pt)) = (event.get_button(), event.get_coords()) else { return Ok(()) };
        if event.get_event_type() == GdkEventType::ButtonRelease {
            if self.0.pressed_button.get() == Some(btn) { self.0.pressed_button.set(None); }
            self.stop_rubber_band()?;
            self.0.scroll_timer.take();
            let plain = event.get_state().unwrap_or(0) & (crate::accelerator::ACCEL_SHIFT | crate::accelerator::ACCEL_CONTROL);
            if btn == crate::gdk_event::GDK_BUTTON_PRIMARY && plain == 0 && self.get_activate_on_single_click() {
                if let Some(first) = self.0.state.borrow_mut().last_single_clicked.take() {
                    if let Some(m) = self.get_model().filter(|_| self.0.state.borrow().allocation.is_some()) {
                        let (x, y) = self.event_bin_point(pt)?;
                        if self.item_at_coords(x, y, false)?.map(|(it, _)| it.iter) == Some(first) {
                            self.item_activated(&m.get_path(&first).map_err(source)?)?;
                        }
                    }
                }
            }
            return Ok(());
        }
        if btn != crate::gdk_event::GDK_BUTTON_PRIMARY || self.0.pressed_button.get().is_some() || self.get_model().is_none() || self.0.state.borrow().allocation.is_none() {
            return Ok(());
        }
        let (x, y) = self.event_bin_point(pt)?;
        let Some((item, _)) = self.item_at_coords(x, y, false)? else { return Ok(()) };
        if self.item_at_coords(x, y, true)?.is_some() || self.item_for(item.iter).is_some_and(|i| i.is_selected()) {
            self.0.pressed_button.set(Some(btn));
            self.0.press_start.set((x, y));
        }
        Ok(())
    }

    fn motion(&self, event: &GdkEvent) -> Result<bool, ToolkitError> {
        if self.0.rubber_band.borrow().is_some() {
            let Some(pt) = event.get_coords() else { return Ok(false) };
            let (x, y) = self.event_bin_point(pt)?;
            self.update_rubber_band(x, y)?;
            return Ok(true);
        }
        let Some(cfg) = self.model_drag_source() else { return Ok(false) };
        let (Some(btn), Some(pt)) = (self.0.pressed_button.get(), event.get_coords()) else { return Ok(false) };
        let (x, y) = self.event_bin_point(pt)?;
        let (sx, sy) = self.0.press_start.get();
        let w = self.widget();
        if !w.drag_check_threshold(narrow_i32(sx)?, narrow_i32(sy)?, narrow_i32(x)?, narrow_i32(y)?).map_err(source)? {
            return Ok(false);
        }
        let Some(model) = self.get_model() else { return Ok(false) };
        self.0.pressed_button.set(None);
        let Some(path) = self.get_path_at_pos(sx, sy)? else { return Ok(false) };
        if !model.row_draggable(&path).map_err(source)? { return Ok(false) };
        let (_, iter) = self.resolve(&path)?;
        let Some(rt) = w.current_event_runtime().map_err(source)? else { return Ok(false) };
        let targets = w.drag_source_get_target_list();
        let (ev, weak, sx, sy) = (event.clone(), self.downgrade(), narrow_i32(sx)?, narrow_i32(sy)?);
        rt.context().spawn_local(async move {
            if let Ok(ctx) = w.drag_begin_with_coordinates(targets.as_ref(), cfg.actions, btn, Some(&ev), sx, sy).await {
                if let Some(view) = weak.upgrade() {
                    view.0.model_drag.replace(Some(IconViewModelDrag { model, iter, context: ctx.downgrade() }));
                }
            }
        });
        Ok(true)
    }

    fn source_row(&self, context: &crate::widget::WidgetDragContext) -> Option<TreePath> {
        let drag = self.0.model_drag.borrow();
        let d = drag.as_ref()?;
        if !d.context.same_context(context.native()) { return None; }
        d.source_path().ok()
    }

    fn class_drag_begin(&self, event: &crate::widget::WidgetDragSourceEvent) -> Result<(), ToolkitError> {
        {
            let s = self.0.state.borrow();
            if (s.drag_source.is_none() && s.drag_dest.is_none()) || s.allocation.is_none() { return Ok(()); }
        }
        let (x, y) = self.0.press_start.get();
        let Some((item, _)) = self.item_at_coords(x, y, true)? else { return Ok(()) };
        let Some(host) = self.0.frame_context.borrow().clone() else { return Ok(()) };
        let path = self.item_path(&item.iter)?;
        let profile = crate::color::RgbProfile::Srgb;
        let frame = self.create_drag_icon(&path, &host, &crate::renderer::Renderer::software(), profile, Default::default())?;
        let bounds = self.stored_layout()?.bounds;
        let pad = i64::from(self.get_item_padding());
        let hs = |p: i64, c: i64, o: i64| i16::try_from(p - (c - o) + pad).map_err(|_| iv_err(ErrorKind::InvalidArgument, "icon view: invalid value"));
        let hotspot = (hs(x, item.cell.x(), bounds.x())?, hs(y, item.cell.y(), bounds.y())?);
        let img = crate::image::Image::new_from_pixels(std::sync::Arc::new(crate::image::ImagePixels::new(frame.into_surface(), profile)));
        event.context.set_icon(&img, hotspot).map_err(source)
    }

    fn class_drag_data_get(&self, request: &crate::widget::WidgetDragDataRequest) -> Result<(), ToolkitError> {
        let mut data = request.data().map_err(source)?;
        let Some(model) = self.get_model() else { return Ok(()) };
        let Some(path) = self.source_row(&request.event.context).filter(|_| self.model_drag_source().is_some()) else { return Ok(()) };
        let mut row = TreeDragSelectionData::new(data.target().clone());
        if !model.drag_data_get(&path, &mut row).map_err(source)? {
            tree_set_row_drag_data(&mut row, &model, &path).map_err(source)?;
        }
        if tree_get_row_drag_data(&row).map_err(source)?.is_none() { return Ok(()); }
        let text = path.to_path_string().ok_or_else(|| iv_err(ErrorKind::Io, "icon view: invalid path"))?;
        data.set(SelectionTarget::new(TREE_MODEL_ROW_TARGET).map_err(source)?, SelectionFormat::Bits8, text.as_bytes());
        request.set_data(data).map_err(source)
    }

    fn class_drag_data_delete(&self, context: &crate::widget::WidgetDragContext) -> Result<(), ToolkitError> {
        let Some(model) = self.get_model() else { return Ok(()) };
        let Some(path) = self.source_row(context).filter(|_| self.model_drag_source().is_some()) else { return Ok(()) };
        model.drag_data_delete(&path).map_err(source)?;
        self.0.model_drag.take();
        Ok(())
    }

    fn bind_drop_record(&self, ctx: &WidgetDragDataContext) {
        if self.0.drop_record.borrow().context.as_ref().is_some_and(|b| b.matches(ctx)) { return; }
        *self.0.drop_record.borrow_mut() = IconDropRecord { context: Some(IconDropBinding::new(ctx)), ..Default::default() };
    }

    fn spawn_drag_work(&self, work: impl std::future::Future<Output = Result<(), ToolkitError>> + 'static) {
        if let Some(rt) = self.widget().current_event_runtime().ok().flatten() {
            rt.context().spawn_local(async move { let _ = work.await; });
        }
    }

    fn drag_status(&self, ctx: &WidgetDragDataContext, action: Option<GdkDragAction>, time: u32) {
        self.0.drop_record.borrow_mut().status = action;
        if let WidgetDragDataContext::Destination(drop) = ctx {
            let drop = drop.clone();
            self.spawn_drag_work(async move { drop.drag_status(action, time).await.map_err(source) });
        }
    }

    fn add_scroll_timeout(&self) {
        if self.0.scroll_timer.borrow().is_some() { return; }
        let Some(timing) = self.widget().timer_event_runtime().ok().flatten().and_then(|r| r.timing_service()).and_then(|s| s.upgrade()) else { return };
        let weak = self.downgrade();
        let timer = timing.timeout(ICON_DRAG_SCROLL_INTERVAL_MS, move || {
            if let Some(v) = weak.upgrade() {
                v.0.scroll_timer.take();
                let _ = v.autoscroll();
                v.add_scroll_timeout();
            }
        });
        self.0.scroll_timer.replace(timer.ok());
    }

    fn autoscroll(&self) -> Result<(), ToolkitError> {
        let (x, y) = self.0.event_last.get();
        let w = self.widget();
        let band = ICON_DRAG_SCROLL_EDGE_PADDINGS * i64::from(self.get_item_padding());
        let off = |pt: i64, ext: i32| if pt - band > 0 { (pt - (i64::from(ext) - band)).max(0) } else { pt - band };
        let [h, v] = self.axes()?;
        for (adj, d) in [(v, off(y, w.allocated_height())), (h, off(x, w.allocated_width()))] {
            if d != 0 { adj.set_value(adj.get_value() + d as f64).map_err(source)?; }
        }
        Ok(())
    }

    fn set_destination(&self, ctx: &WidgetDragDataContext, pos: GdkEventPoint) -> Result<Option<(Option<GdkDragAction>, SelectionTargetEntry)>, ToolkitError> {
        if self.model_drag_dest().is_none() {
            self.set_drag_dest_item(None, IconViewDropPosition::Left)?;
            self.0.scroll_timer.take();
            return Ok(None);
        }
        let w = self.widget();
        let Some(target) = w.drag_dest_find_target(ctx, w.drag_dest_get_target_list().as_ref()).map_err(source)? else { return Ok(None) };
        if !pos.x.is_finite() || !pos.y.is_finite() { return Err(iv_err(ErrorKind::InvalidArgument, "icon view: invalid value")); }
        let (x, y) = (pos.x.trunc() as i64, pos.y.trunc() as i64);
        let item = if x >= 0 && y >= 0 && self.0.state.borrow().allocation.is_some() { self.get_dest_item_at_pos(x, y)? } else { None };
        let (path, dp) = match item {
            Some(i) => i,
            None => match self.get_model().map(|m| m.iter_n_children(None).map_err(source)).transpose()?.unwrap_or(0).checked_sub(1) {
                Some(last) => (TreePath::from_indices(&[i32::try_from(last).map_err(|_| iv_err(ErrorKind::Io, "icon view: invalid path"))?]).map_err(source)?, IconViewDropPosition::Below),
                None => (TreePath::new_first(), IconViewDropPosition::Above),
            },
        };
        let mut suggested = ctx.get_suggested_action();
        if ctx.source_widget().is_some_and(|s| s.shares_state_with(&w)) && ctx.get_actions().contains(GdkDragAction::Move) {
            suggested = Some(GdkDragAction::Move);
        }
        self.set_drag_dest_item(Some(&path), dp)?;
        Ok(Some((suggested, target)))
    }

    fn logical_destination(&self) -> Result<Option<(TreePath, bool)>, ToolkitError> {
        let (Some(path), pos) = self.get_drag_dest_item()? else { return Ok(None) };
        if !matches!(pos, IconViewDropPosition::Right | IconViewDropPosition::Below) { return Ok(Some((path, false))); }
        let mut next = path.clone();
        next.next().map_err(source)?;
        let has_next = match self.get_model() {
            Some(m) => {
                let mut it = ColumnIter::default();
                m.get_iter(&mut it, &path).map_err(source)? && m.get_iter(&mut it, &next).map_err(source)?
            }
            None => false,
        };
        Ok(Some(if has_next { (next, false) } else { (path, true) }))
    }

    fn request_drag_data(&self, ctx: &WidgetDragDataContext, entry: &SelectionTargetEntry, pos: GdkEventPoint, time: u32) -> Result<(), ToolkitError> {
        let w = self.widget();
        match ctx {
            WidgetDragDataContext::Destination(drop) => {
                let svc = w.drop_selection_service(drop).ok_or_else(|| iv_err(ErrorKind::Stale, "icon view: stale operation"))?;
                let transfer = w.drag_get_data(drop, &svc, entry.target.clone(), pos, time).map_err(source)?;
                self.spawn_drag_work(async move { transfer.await.map_err(source) });
            }
            WidgetDragDataContext::Source(drag) => {
                let Some(sw) = drag.source_widget() else { return Ok(()) };
                let data = sw.drag_source_get_data(drag, &entry.target, time).map_err(source)?;
                w.dispatch_drag_data_received(drag, pos, data, entry.info, time).map_err(source)?;
            }
        }
        Ok(())
    }

    fn class_drag_motion(&self, event: &crate::widget::WidgetDragDestinationEvent) -> Result<bool, ToolkitError> {
        self.bind_drop_record(&event.context);
        let Some((suggested, target)) = self.set_destination(&event.context, event.position)? else { return Ok(false) };
        self.0.event_last.set((event.position.x.trunc() as i64, event.position.y.trunc() as i64));
        if self.get_drag_dest_item()?.0.is_none() && !self.0.state.borrow().empty_view_drop {
            self.drag_status(&event.context, None, event.time);
            return Ok(true);
        }
        self.add_scroll_timeout();
        if target.target.name() == TREE_MODEL_ROW_TARGET {
            self.0.drop_record.borrow_mut().status_pending = suggested;
            self.request_drag_data(&event.context, &target, event.position, event.time)?;
        } else {
            self.0.drop_record.borrow_mut().status_pending = None;
            self.drag_status(&event.context, suggested, event.time);
        }
        Ok(true)
    }

    fn class_drag_drop(&self, event: &crate::widget::WidgetDragDestinationEvent) -> Result<bool, ToolkitError> {
        self.bind_drop_record(&event.context);
        self.0.scroll_timer.take();
        self.0.drop_record.borrow_mut().status_pending = None;
        if self.model_drag_dest().is_none() || self.get_model().is_none() { return Ok(false); }
        let Some((_, target)) = self.set_destination(&event.context, event.position)? else { return Ok(false) };
        if let Some((path, append)) = self.logical_destination()? {
            let empty = self.0.state.borrow().empty_view_drop;
            let iter = self.resolve(&path).ok().map(|(_, it)| it);
            self.0.drop_record.borrow_mut().dest_row = Some(IconDestRow { iter, empty_view_drop: empty, drop_append_mode: append });
        }
        self.set_drag_dest_item(None, IconViewDropPosition::Left)?;
        self.request_drag_data(&event.context, &target, event.position, event.time)?;
        Ok(true)
    }

    pub fn row_drag_data(event: &crate::widget::WidgetDragDataReceived) -> Result<TreeDragSelectionData, ToolkitError> {
        let data = event.data().map_err(source)?;
        let mut row = TreeDragSelectionData::new(data.target().clone());
        let is_row = data.data_type().is_some_and(|t| t.name() == TREE_MODEL_ROW_TARGET);
        let model = if is_row {
            event.event.context.source_widget().and_then(|w| w.capture_owned_body().ok().flatten()).and_then(|b| {
                b.downcast_ref::<IconView>().and_then(IconView::get_model)
                    .or_else(|| b.downcast_ref::<crate::tree_view::TreeView>().and_then(|tv| tv.get_model()))
            })
        } else {
            None
        };
        if let (Some(m), Some(text)) = (model, data.data().and_then(|b| std::str::from_utf8(b).ok())) {
            let path = TreePath::from_string(text).map_err(source)?;
            if !m.drag_data_get(&path, &mut row).map_err(source)? {
                tree_set_row_drag_data(&mut row, &m, &path).map_err(source)?;
            }
        }
        Ok(row)
    }

    fn class_drag_data_received(&self, event: &crate::widget::WidgetDragDataReceived) -> Result<(), ToolkitError> {
        let Some(model) = self.get_model() else { return Ok(()) };
        let ctx = &event.event.context;
        if self.model_drag_dest().is_none() || !self.0.drop_record.borrow().context.as_ref().is_some_and(|b| b.matches(ctx)) {
            return Ok(());
        }
        let row = Self::row_drag_data(event)?;
        if let Some(action) = self.0.drop_record.borrow().status_pending {
            let possible = match self.logical_destination()? { Some((p, _)) => model.row_drop_possible(&p, &row).map_err(source)?, None => false };
            let status = possible.then_some(action);
            self.drag_status(ctx, status, event.event.time);
            if status.is_none() { self.set_drag_dest_item(None, IconViewDropPosition::Left)?; }
            return Ok(());
        }
        let Some(dr) = self.0.drop_record.borrow().dest_row else { return Ok(()) };
        let mut path = match dr.iter {
            Some(it) if model.iter_is_valid(&it) => model.get_path(&it).map_err(source)?,
            _ if dr.empty_view_drop => TreePath::new_first(),
            _ => return Ok(()),
        };
        if dr.drop_append_mode { path.next().map_err(source)?; }
        let accepted = event.data().map_err(source)?.get_length() >= 0 && model.drag_data_received(&path, &row).map_err(source)?;
        let selected = match ctx { WidgetDragDataContext::Source(_) => self.0.drop_record.borrow().status, WidgetDragDataContext::Destination(d) => d.get_selected_action() };
        let delete = selected == Some(GdkDragAction::Move);
        match ctx {
            WidgetDragDataContext::Destination(drop) => {
                let svc = self.widget().drop_selection_service(drop).ok_or_else(|| iv_err(ErrorKind::Stale, "icon view: stale operation"))?;
                let (drop, t) = (drop.clone(), event.event.time);
                self.spawn_drag_work(async move { drop.finish(&svc, accepted, delete, t).await.map_err(source) });
            }
            WidgetDragDataContext::Source(drag) => {
                if let Some(sw) = drag.source_widget().filter(|_| accepted && delete) {
                    sw.dispatch_drag_data_delete(drag).map_err(source)?;
                }
            }
        }
        self.0.drop_record.borrow_mut().dest_row = None;
        Ok(())
    }

    fn install_drag_class_handlers(&self) -> Result<(), ToolkitError> {
        let w = self.widget();
        let (w1, w2, w3, w4, w5, w6, w7) = (
            self.downgrade(), self.downgrade(), self.downgrade(), self.downgrade(),
            self.downgrade(), self.downgrade(), self.downgrade(),
        );
        let handlers = [
            w.connect_drag_begin_after(move |e| { if let Some(v) = w1.upgrade() { let _ = v.class_drag_begin(e); } }).map_err(source)?,
            w.connect_drag_data_get_after(move |r| { if let Some(v) = w2.upgrade() { let _ = v.class_drag_data_get(r); } }).map_err(source)?,
            w.connect_drag_data_delete_after(move |e| { if let Some(v) = w3.upgrade() { let _ = v.class_drag_data_delete(&e.context); } }).map_err(source)?,
            w.connect_drag_motion(true, move |e| w4.upgrade().is_some_and(|v| v.class_drag_motion(e).unwrap_or(false))).map_err(source)?,
            w.connect_drag_drop(true, move |e| w5.upgrade().is_some_and(|v| v.class_drag_drop(e).unwrap_or(false))).map_err(source)?,
            w.connect_drag_leave(true, move |_| { if let Some(v) = w6.upgrade() { let _ = v.set_drag_dest_item(None, IconViewDropPosition::Left); v.0.scroll_timer.take(); } }).map_err(source)?,
            w.connect_drag_data_received(true, move |e| { if let Some(v) = w7.upgrade() { let _ = v.class_drag_data_received(e); } }).map_err(source)?,
        ];
        self.0.model_drag_handlers.borrow_mut().extend(handlers);
        Ok(())
    }

    // --- Tooltips ---

    pub fn get_tooltip_column(&self) -> i32 { self.0.state.borrow().tooltip_column }

    pub fn set_tooltip_column(&self, value: i32) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        let prev = self.get_tooltip_column();
        if prev == value { return Ok(()); }
        let w = self.widget();
        if value == -1 {
            if let Some(h) = self.0.tooltip_handler.take() { w.disconnect_query_tooltip(h); }
            w.set_has_tooltip(false).map_err(source)?;
        } else if prev == -1 {
            if self.0.tooltip_handler.get().is_none() {
                let weak = self.downgrade();
                let h = w.connect_query_tooltip(move |q| weak.upgrade().is_some_and(|v| v.query_column_tooltip(q).unwrap_or(false))).map_err(source)?;
                self.0.tooltip_handler.set(Some(h));
            }
            w.set_has_tooltip(true).map_err(source)?;
        }
        self.0.state.borrow_mut().tooltip_column = value;
        self.notify(IconViewProperty::TooltipColumn);
        Ok(())
    }

    fn query_column_tooltip(&self, query: &crate::widget::WidgetTooltipQuery) -> Result<bool, ToolkitError> {
        let col = self.get_tooltip_column();
        if col < 0 { return Ok(false); }
        let Some(item) = self.get_tooltip_context(i64::from(query.x), i64::from(query.y), query.keyboard)? else { return Ok(false) };
        let crate::column_store::ColumnValue::String(Some(markup)) = item.model.get_value(&item.iter, col as usize).map_err(source)? else { return Ok(false) };
        query.tooltip.set_markup(Some(&markup)).map_err(source)?;
        self.set_tooltip_item(&query.tooltip, &item.path)?;
        Ok(true)
    }

    pub fn tooltip_text(&self, path: &TreePath) -> Result<Option<String>, ToolkitError> {
        let col = self.get_tooltip_column();
        if col < 0 { return Ok(None); }
        let (model, iter) = self.resolve(path)?;
        match model.get_value(&iter, col as usize).map_err(source)? {
            crate::column_store::ColumnValue::String(text) => Ok(text),
            _ => Err(iv_err(ErrorKind::InvalidArgument, "icon view: invalid column")),
        }
    }

    pub fn get_tooltip_context(&self, x: i64, y: i64, keyboard: bool) -> Result<Option<IconViewItemEvent>, ToolkitError> {
        let path = if keyboard { self.get_cursor()?.0 } else {
            let (bx, by) = self.convert_widget_to_bin_window_coords(x, y)?;
            self.get_path_at_pos(bx, by)?
        };
        let Some(path) = path else { return Ok(None) };
        let (model, iter) = self.resolve(&path)?;
        Ok(Some(IconViewItemEvent { view: self.clone(), model, path, iter }))
    }

    pub fn set_tooltip_item(&self, tooltip: &crate::tooltip::Tooltip, path: &TreePath) -> Result<(), ToolkitError> {
        self.set_tooltip_cell(tooltip, path, None)
    }

    pub fn set_tooltip_cell(&self, tooltip: &crate::tooltip::Tooltip, path: &TreePath, renderer: Option<&CellRenderer>) -> Result<(), ToolkitError> {
        let Some(rect) = self.get_cell_rect(path, renderer)? else { return Ok(()) };
        tooltip.set_tip_area(Some(gdk_rectangle(rect)?)).map_err(source)
    }

    // --- Cursor & keyboard actions ---

    pub fn get_cursor(&self) -> Result<(Option<TreePath>, Option<CellRenderer>), ToolkitError> {
        let (Some(m), Some(it)) = (self.get_model(), self.0.state.borrow().cursor) else { return Ok((None, None)) };
        if !m.iter_is_valid(&it) { return Ok((None, None)); }
        Ok((Some(m.get_path(&it).map_err(source)?), self.cell_area().and_then(|a| a.get_focus_cell())))
    }

    pub fn set_cursor(&self, path: &TreePath, cell: Option<&CellRenderer>, start_editing: bool) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        let area = self.area()?;
        area.stop_editing(true).map_err(source)?;
        if let Some(c) = cell {
            if !area.layout().get_cells().iter().any(|o| o.id() == c.id()) {
                return Err(iv_err(ErrorKind::InvalidArgument, "icon view: invalid value"));
            }
        }
        let item = self.item(path)?;
        self.set_cursor_item(item.iter, cell)?;
        self.scroll_to_path(path, false, 0.0, 0.0)?;
        if start_editing { self.activate_item(&item, true)?; }
        Ok(())
    }

    fn set_cursor_item(&self, iter: ColumnIter, cell: Option<&CellRenderer>) -> Result<(), ToolkitError> {
        let area = self.area()?;
        let focus = area.get_focus_cell();
        if self.0.state.borrow().cursor == Some(iter) && cell.is_none_or(|c| focus.is_some_and(|f| f.id() == c.id())) {
            return Ok(());
        }
        let previous = self.0.state.borrow_mut().cursor.replace(iter);
        if self.widget().has_focus() && self.0.state.borrow().draw_focus {
            if let Some(old) = previous { self.redraw_item(old)?; }
            self.redraw_item(iter)?;
        }
        match cell {
            Some(c) => area.set_focus_cell(Some(c)),
            None if area.get_focus_cell().is_none() => { area.focus(CellFocusDirection::TabForward).map_err(source)?; }
            None => {}
        }
        if let Some(idx) = self.0.state.borrow().items.iter().position(|i| i.iter == iter).and_then(|i| i32::try_from(i).ok()) {
            let acc = self.get_accessible()?;
            if let Some(child) = acc.ref_child(idx).map_err(source)? { acc.notify_active_descendant(Some(&child)); }
        }
        Ok(())
    }

    fn cursor_item(&self) -> Option<Item> {
        let s = self.0.state.borrow();
        let c = s.cursor?;
        s.items.iter().find(|i| i.iter == c).cloned()
    }

    fn item_for(&self, iter: ColumnIter) -> Option<Item> {
        self.0.state.borrow().items.iter().find(|i| i.iter == iter).cloned()
    }

    fn laid_out_item(&self, iter: ColumnIter) -> Result<Option<(IconViewItemAllocation, CellAreaContext, CellRenderContext)>, ToolkitError> {
        if self.0.state.borrow().allocation.is_none() { return Ok(None); }
        let Some(mut item) = self.stored_layout()?.items.iter().find(|i| i.iter == iter).cloned() else { return Ok(None) };
        let [h, v] = self.axes()?;
        let (dx, dy) = (-(h.get_value().trunc() as i64), -(v.get_value().trunc() as i64));
        item.background = item.background.translated(dx, dy)?;
        item.cell = item.cell.translated(dx, dy)?;
        let ctx = self.0.state.borrow().row_contexts.get(item.row).cloned();
        let host = self.0.frame_context.borrow().clone();
        Ok(ctx.zip(host).map(|(c, h)| (item, c, h)))
    }

    fn apply_item(&self, iter: &ColumnIter) -> Result<(), ToolkitError> {
        let m = self.get_model().ok_or_else(|| iv_err(ErrorKind::NotFound, "icon view: missing model"))?;
        self.area()?.apply_attributes(&m, iter, false, false).map_err(source)
    }

    fn activate_item(&self, item: &Item, edit_only: bool) -> Result<bool, ToolkitError> {
        let Some((alloc, ctx, host)) = self.laid_out_item(item.iter)? else { return Ok(false) };
        self.apply_item(&item.iter)?;
        self.area()?.activate(&ctx, &host, alloc.cell, CellRendererFlags::default(), edit_only).map_err(source)
    }

    pub fn dispatch_action(&self, action: IconViewAction, step: FlowBoxMovementStep, count: i32) -> Result<bool, ToolkitError> {
        self.ensure_writable()?;
        let active = Rc::new(ActiveIconAction { action, stopped: Cell::new(false) });
        self.0.active_actions.borrow_mut().push(active.clone());
        let request = IconViewActionRequest { view: self.clone(), action, step, count };
        let stopped = || active.stopped.get();
        let mut result = false;
        let ids = self.0.action.snapshot_ids();
        self.0.action.emit_in(&request, &ids, |_, r| { result = r; false }, stopped);
        let res = if !stopped() { self.default_action(&request) } else { Ok(result) };
        if let Ok(r) = res {
            result = r;
            if !stopped() {
                let ids = self.0.action_after.snapshot_ids();
                self.0.action_after.emit_in(&request, &ids, |_, r| { result = r; false }, stopped);
            }
        }
        self.0.active_actions.borrow_mut().retain(|o| !Rc::ptr_eq(o, &active));
        res.map(|_| result)
    }

    pub fn stop_action_emission(&self, action: IconViewAction) -> bool {
        let found = self.0.active_actions.borrow().iter().rev().find(|a| a.action == action).cloned();
        found.inspect(|a| a.stopped.set(true)).is_some()
    }

    pub fn default_action(&self, request: &IconViewActionRequest) -> Result<bool, ToolkitError> {
        match request.action {
            IconViewAction::SelectAll => self.select_all()?,
            IconViewAction::UnselectAll => self.unselect_all()?,
            IconViewAction::SelectCursorItem => {
                if let Some(item) = self.cursor_item() { self.unselect_all_internal()?; self.select_item(&item)?; }
            }
            IconViewAction::ToggleCursorItem => {
                if let Some(item) = self.cursor_item() {
                    match self.get_selection_mode() {
                        ListSelectionMode::None => {}
                        ListSelectionMode::Single if item.is_selected() => self.unselect_item(&item)?,
                        ListSelectionMode::Browse | ListSelectionMode::Single => self.select_item(&item)?,
                        ListSelectionMode::Multiple => { self.set_item_selected(&item, !item.is_selected())?; self.selection_changed(); }
                    }
                }
            }
            IconViewAction::ActivateCursorItem => {
                let Some(item) = self.cursor_item() else { return Ok(false) };
                self.activate_item(&item, false)?;
                let m = self.get_model().ok_or_else(|| iv_err(ErrorKind::NotFound, "icon view: missing model"))?;
                self.item_activated(&m.get_path(&item.iter).map_err(source)?)?;
                return Ok(true);
            }
            IconViewAction::MoveCursor => return self.move_cursor(request.step, request.count),
        }
        Ok(false)
    }

    fn move_cursor(&self, step: FlowBoxMovementStep, count: i32) -> Result<bool, ToolkitError> {
        let w = self.widget();
        if !w.has_focus() { return Ok(false); }
        self.area()?.stop_editing(false).map_err(source)?;
        w.grab_focus().map_err(source)?;
        let mods = {
            let state = w.current_event_runtime().map_err(source)?.and_then(|r| r.get_current_event()).and_then(|e| e.get_state());
            state.map_or(CursorModifiers::default(), |st| {
                let m = selection_masks(&w);
                CursorModifiers { extend: st & m.extend == m.extend, modify: st & m.modify == m.modify }
            })
        };
        match step {
            FlowBoxMovementStep::LogicalPositions | FlowBoxMovementStep::VisualPositions => self.move_cursor_line(count, false, mods)?,
            FlowBoxMovementStep::DisplayLines => self.move_cursor_line(count, true, mods)?,
            FlowBoxMovementStep::Pages => self.move_cursor_page(count, mods)?,
            FlowBoxMovementStep::BufferEnds => self.move_cursor_end(count, mods)?,
        }
        self.set_draw_focus(true)?;
        Ok(true)
    }

    fn move_cursor_line(&self, count: i32, vertical: bool, mods: CursorModifiers) -> Result<(), ToolkitError> {
        let w = self.widget();
        let count = if !vertical && w.direction() == WidgetLayoutDirection::RightToLeft { -count } else { count };
        let (dir, focus) = match (vertical, count < 0) {
            (true, true) => (CellFocusDirection::Up, WidgetFocusDirection::Up),
            (true, false) => (CellFocusDirection::Down, WidgetFocusDirection::Down),
            (false, true) => (CellFocusDirection::Left, WidgetFocusDirection::Left),
            (false, false) => (CellFocusDirection::Right, WidgetFocusDirection::Right),
        };
        let area = self.area()?;
        let Some(allocation) = self.0.state.borrow().allocation.clone() else { return Ok(()) };
        let layout = &allocation.items;
        let mut saved = None;
        let target = match self.0.state.borrow().cursor {
            None => {
                let first = if count > 0 { layout.first() } else { layout.last() };
                if let Some(f) = first { self.apply_item(&f.iter)?; area.focus(dir).map_err(source)?; }
                first.cloned()
            }
            Some(cursor) => {
                saved = area.get_focus_cell();
                let step = if count > 0 { 1 } else { -1 };
                let (dr, dc) = if vertical { (step, 0) } else { (0, step) };
                let mut cur = layout.iter().find(|i| i.iter == cursor);
                while let Some(it) = cur {
                    self.apply_item(&it.iter)?;
                    if area.focus(dir).map_err(source)? { break; }
                    cur = it.row.checked_add_signed(dr).zip(it.column.checked_add_signed(dc))
                        .and_then(|(r, c)| layout.iter().find(|o| o.row == r && o.column == c));
                }
                cur.cloned()
            }
        };
        let Some(target) = target else {
            if !w.keynav_failed(focus).map_err(source)? {
                let tab = if count < 0 { WidgetFocusDirection::TabBackward } else { WidgetFocusDirection::TabForward };
                w.get_toplevel().map_err(source)?.child_focus(tab).map_err(source)?;
            }
            area.set_focus_cell(saved.as_ref());
            return Ok(());
        };
        self.finish_cursor_move(&target, area.get_focus_cell().as_ref(), mods)
    }

    fn move_cursor_page(&self, count: i32, mods: CursorModifiers) -> Result<(), ToolkitError> {
        let Some(allocation) = self.0.state.borrow().allocation.clone() else { return Ok(()) };
        let layout = &allocation.items;
        let Some(start) = self.0.state.borrow().cursor.and_then(|c| layout.iter().position(|i| i.iter == c)) else { return Ok(()) };
        let col = layout[start].column;
        let page = self.get_vadjustment().map_or(0.0, |a| a.get_page_size());
        let limit = (layout[start].cell.y() as f64 + f64::from(count) * page).trunc() as i64;
        let mut idx = start;
        loop {
            let next = if count > 0 { (idx + 1..layout.len()).find(|&n| layout[n].column == col) } else { (0..idx).rev().find(|&n| layout[n].column == col) };
            let Some(next) = next else { break };
            if (count > 0 && layout[next].cell.y() > limit) || (count <= 0 && layout[next].cell.y() < limit) { break; }
            idx = next;
        }
        if idx == start { let _ = self.widget().request_error_bell(); }
        self.finish_cursor_move(&layout[idx], None, mods)
    }

    fn move_cursor_end(&self, count: i32, mods: CursorModifiers) -> Result<(), ToolkitError> {
        let Some(allocation) = self.0.state.borrow().allocation.clone() else { return Ok(()) };
        let layout = &allocation.items;
        let Some(target) = (if count < 0 { layout.first() } else { layout.last() }) else { return Ok(()) };
        if self.0.state.borrow().cursor == Some(target.iter) { let _ = self.widget().request_error_bell(); }
        self.finish_cursor_move(target, None, mods)
    }

    fn finish_cursor_move(&self, target: &IconViewItemAllocation, cell: Option<&CellRenderer>, mods: CursorModifiers) -> Result<(), ToolkitError> {
        let mode = self.get_selection_mode();
        {
            let mut s = self.0.state.borrow_mut();
            if mods.modify || !mods.extend || s.anchor.is_none() || mode != ListSelectionMode::Multiple {
                s.anchor = Some(target.iter);
            }
        }
        self.set_cursor_item(target.iter, cell)?;
        let dirty = !mods.modify && mode != ListSelectionMode::None && self.select_from_anchor(target)?;
        self.scroll_to_item(target.iter, None)?;
        if dirty { self.selection_changed(); }
        Ok(())
    }

    // --- Scroll & layout ---

    pub fn get_hadjustment(&self) -> Option<Adjustment> { self.0.flow.hadjustment() }
    pub fn get_vadjustment(&self) -> Option<Adjustment> { self.0.flow.vadjustment() }
    fn axes(&self) -> Result<[Adjustment; 2], ToolkitError> {
        let err = || iv_err(ErrorKind::Destroyed, "icon view: destroyed");
        Ok([self.get_hadjustment().ok_or_else(err)?, self.get_vadjustment().ok_or_else(err)?])
    }
    pub fn set_hadjustment(&self, adj: Option<&Adjustment>) -> Result<(), ToolkitError> { self.ensure_writable()?; self.set_scroll_adjustment(true, adj) }
    pub fn set_vadjustment(&self, adj: Option<&Adjustment>) -> Result<(), ToolkitError> { self.ensure_writable()?; self.set_scroll_adjustment(false, adj) }

    fn set_scroll_adjustment(&self, horiz: bool, adj: Option<&Adjustment>) -> Result<(), ToolkitError> {
        let adj = match adj { Some(a) => a.clone(), None => Adjustment::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0).map_err(source)? };
        let old = if horiz { self.get_hadjustment() } else { self.get_vadjustment() };
        if old.is_some_and(|o| o.same_owner(&adj)) { return Ok(()); }
        if horiz { self.0.flow.set_hadjustment(Some(adj)) } else { self.0.flow.set_vadjustment(Some(adj)) }.map_err(source)?;
        self.widget().notify_property(if horiz { "hadjustment" } else { "vadjustment" });
        self.invalidate_item_sizes()
    }

    fn configure_viewport(&self, alloc: &IconViewAllocation) -> Result<(), ToolkitError> {
        let [h, v] = self.axes()?;
        let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
        for (axis, page, content, mirrored) in [(h, alloc.bounds.width(), alloc.content_width, rtl), (v, alloc.bounds.height(), alloc.content_height, false)] {
            let page = f64::from(page);
            let upper = page.max(f64::from(content));
            let val = if mirrored { (upper - page) - (axis.get_upper() - axis.get_value() - axis.get_page_size()) } else { axis.get_value() }.min(upper - page).max(0.0);
            axis.configure(val, 0.0, upper, page * ICON_SCROLL_STEP_FRACTION, page * ICON_SCROLL_PAGE_FRACTION, page).map_err(source)?;
        }
        Ok(())
    }

    pub fn scroll_to_path(&self, path: &TreePath, use_align: bool, row_align: f32, col_align: f32) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        if !(0.0..=1.0).contains(&row_align) || !(0.0..=1.0).contains(&col_align) {
            return Err(iv_err(ErrorKind::InvalidArgument, "icon view: invalid value"));
        }
        let m = self.get_model().ok_or_else(|| iv_err(ErrorKind::NotFound, "icon view: missing model"))?;
        let mut iter = ColumnIter::invalid();
        let found = match path.indices().first() {
            Some(&first) => m.get_iter(&mut iter, &TreePath::from_indices(&[first]).map_err(source)?).map_err(source)?,
            None => false,
        };
        let alignment = use_align.then_some((row_align, col_align));
        if !found || self.laid_out_item(iter)?.is_none() || !self.widget().get_realized() {
            self.0.state.borrow_mut().scroll_request = found.then_some(IconViewScrollRequest { iter, alignment });
            return Ok(());
        }
        self.scroll_to_item(iter, alignment)
    }

    pub fn resume_logical_scroll(&self) -> Result<(), ToolkitError> {
        if self.widget().get_realized() && self.0.state.borrow().allocation.is_some() {
            self.apply_scroll_request()?;
        }
        Ok(())
    }

    fn apply_scroll_request(&self) -> Result<(), ToolkitError> {
        let Some(req) = self.0.state.borrow_mut().scroll_request.take() else { return Ok(()) };
        let m = self.get_model().ok_or_else(|| iv_err(ErrorKind::NotFound, "icon view: missing model"))?;
        if m.iter_is_valid(&req.iter) { self.scroll_to_item(req.iter, req.alignment)?; }
        Ok(())
    }

    fn scroll_to_item(&self, iter: ColumnIter, alignment: Option<(f32, f32)>) -> Result<(), ToolkitError> {
        let Some((item, _, _)) = self.laid_out_item(iter)? else { return Ok(()) };
        let bounds = self.stored_layout()?.bounds;
        let bg = item.background;
        let [h, v] = self.axes()?;
        for (axis, lead, sz, vp, align) in [
            (v, bg.y() - bounds.y(), i64::from(bg.height()), i64::from(bounds.height()), alignment.map(|(r, _)| r)),
            (h, bg.x() - bounds.x(), i64::from(bg.width()), i64::from(bounds.width()), alignment.map(|(_, c)| c)),
        ] {
            let val = axis.get_value();
            if let Some(a) = align { axis.set_value(val + lead as f64 - f64::from(a) * (vp - sz) as f64).map_err(source)?; }
            else if lead < 0 { axis.animate_to_value(val + lead as f64).map_err(source)?; }
            else if lead + sz > vp { axis.animate_to_value(val + (lead + sz - vp) as f64).map_err(source)?; }
        }
        Ok(())
    }

    pub fn allocate(&self, context: &CellRenderContext, bounds: PixelRect) -> Result<IconViewAllocation, ToolkitError> {
        self.widget().ensure_live().map_err(source)?;
        let mut host = context.clone();
        host.widget = self.widget();
        let items = self.ordered_items()?;
        let area = self.area()?;
        let shared = self.area_context()?;
        let (pad, margin, col_sp, row_sp) = (i64::from(self.get_item_padding()), i64::from(self.get_margin()), i64::from(self.get_column_spacing()), i64::from(self.get_row_spacing()));
        let width = i64::from(bounds.width());
        let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
        let mut cells = Vec::with_capacity(items.len());
        let mut row_contexts: Vec<CellAreaContext> = Vec::new();
        let (mut content_w, mut content_h, mut n_cols) = (width, i64::from(bounds.height()), 1i64);
        if !items.is_empty() {
            shared.reset();
            for (i, item) in self.measured_items(&items).iter().enumerate() {
                self.apply_item(&item.iter)?;
                if i == 0 { self.adjust_wrap_width(&host)?; }
                area.get_preferred_width(&shared, &host).map_err(source)?;
            }
            let (mut min_w, mut nat_w) = shared.get_preferred_width();
            if self.get_item_width() >= 0 { min_w = min_w.max(self.get_item_width()); nat_w = min_w; }
            let min_w = (i64::from(min_w) + 2 * pad).max(1) + col_sp;
            let nat_w = (i64::from(nat_w) + 2 * pad).max(1) + col_sp;
            let size = width - 2 * margin + col_sp;
            n_cols = match self.get_columns() { c if c > 0 => i64::from(c), _ if size <= min_w => 1, _ => size / min_w };
            let share = (size / n_cols).min(nat_w).max(min_w);
            let item_w = share - col_sp - 2 * pad;
            let item_w_u32 = narrow_u32(item_w)?;
            let stride = item_w + 2 * pad + col_sp;
            content_w = (n_cols * stride - col_sp + 2 * margin).max(width);
            let mut y = margin;
            let per_row = usize::try_from(n_cols).map_err(|_| iv_err(ErrorKind::InvalidArgument, "icon view: invalid value"))?;
            for (row, chunk) in items.chunks(per_row).enumerate() {
                let rctx = if self.0.uniform && row > 0 {
                    row_contexts[0].clone()
                } else {
                    let ctx = area.copy_context(&shared).map_err(source)?;
                    for item in self.measured_items(chunk) {
                        self.apply_item(&item.iter)?;
                        area.get_preferred_height_for_width(&ctx, &host, item_w_u32).map_err(source)?;
                    }
                    let height = ctx.get_preferred_height_for_width(item_w_u32).map_err(source)?.minimum;
                    ctx.allocate(narrow_i32(item_w)?, narrow_i32(height.into())?);
                    ctx
                };
                let h = narrow_u32(i64::from(rctx.get_allocation().1))?;
                for (column, item) in chunk.iter().enumerate() {
                    let mut x = margin + column as i64 * stride + pad;
                    if rtl { x = content_w - item_w - x; }
                    let cell = PixelRect::new(bounds.x() + x, bounds.y() + y + pad, item_w_u32, h).map_err(source)?;
                    let background = PixelRect::new(cell.x() - pad, cell.y() - pad, narrow_u32(item_w + 2 * pad)?, narrow_u32(i64::from(h) + 2 * pad)?).map_err(source)?;
                    cells.push(IconViewItemAllocation { iter: item.iter, background, cell, row, column });
                }
                row_contexts.push(rctx);
                y += i64::from(h) + 2 * pad + row_sp;
            }
            content_h = y - row_sp + margin;
        }
        let per_line = usize::try_from(n_cols).map_err(|_| iv_err(ErrorKind::InvalidArgument, "icon view: invalid value"))?;
        self.0.flow.allocate_explicit(gdk_rectangle(bounds)?, &[], per_line).map_err(source)?;
        let alloc = Rc::new(IconViewAllocation { bounds, items: cells, content_width: narrow_u32(content_w)?, content_height: narrow_u32(content_h.max(0))? });
        { let mut s = self.0.state.borrow_mut(); s.allocation = Some(alloc.clone()); s.row_contexts = row_contexts; }
        self.0.frame_context.replace(Some(host));
        self.0.frame_theme.set(crate::theme::theme_generation());
        self.configure_viewport(&alloc)?;
        if self.widget().get_realized() { self.apply_scroll_request()?; }
        self.allocation()
    }

    // A theme switch can change text colors without changing the allocation.
    fn cell_context(&self) -> Option<CellRenderContext> {
        let generation = crate::theme::theme_generation();
        if let Some(host) = self.0.frame_context.borrow().as_ref() && self.0.frame_theme.get() == generation {
            return Some(host.clone());
        }
        let host = CellRenderContext::for_widget(&self.widget()).ok()?;
        self.0.frame_theme.set(generation);
        self.0.frame_context.replace(Some(host.clone()));
        Some(host)
    }

    fn request(&self, axis: WidgetLayoutAxis, for_size: i32) -> Result<Option<WidgetAxisSize>, ToolkitError> {
        self.widget().ensure_live().map_err(source)?;
        let margins = 2 * i64::from(self.get_margin());
        let items = self.ordered_items()?;
        let Some(first) = items.first() else {
            let m = narrow_i32(margins)?;
            return Ok(Some(WidgetAxisSize { minimum: m, natural: m }));
        };
        let Some(mut host) = self.cell_context() else {
            return Ok(None);
        };
        host.widget = self.widget();
        self.apply_item(&first.iter)?;
        self.adjust_wrap_width(&host)?;
        let n_items = i64::try_from(items.len()).map_err(|_| iv_err(ErrorKind::InvalidArgument, "icon view: invalid value"))?;
        let (cols, col_sp, row_sp) = (i64::from(self.get_columns()), i64::from(self.get_column_spacing()), i64::from(self.get_row_spacing()));
        let lines = |c: i64, p: i64| (c + p - 1) / p;
        let stacked = |(mn, nt): (i64, i64), c: i64, sp: i64| ((mn + sp) * c - sp, (nt + sp) * c - sp);
        let (min, nat) = match (axis, for_size < 0) {
            (WidgetLayoutAxis::Horizontal, true) => {
                let it = self.preferred_item_size(&host, &items, axis, -1)?;
                if cols > 0 { stacked(it, cols, col_sp) } else { (it.0, stacked(it, n_items, col_sp).1) }
            }
            (WidgetLayoutAxis::Horizontal, false) => {
                let fit = self.items_for_size(&host, &items, WidgetLayoutAxis::Vertical, for_size.into())?;
                stacked(self.preferred_item_size(&host, &items, axis, fit.min_item_size)?, lines(n_items, fit.min_items), col_sp)
            }
            (WidgetLayoutAxis::Vertical, true) => {
                let it = self.preferred_item_size(&host, &items, axis, -1)?;
                if cols > 0 { stacked(it, lines(n_items, cols), row_sp) } else { (it.0, stacked(it, n_items, row_sp).1) }
            }
            (WidgetLayoutAxis::Vertical, false) => {
                let fit = self.items_for_size(&host, &items, WidgetLayoutAxis::Horizontal, for_size.into())?;
                stacked(self.preferred_item_size(&host, &items, axis, fit.max_item_size)?, lines(n_items, fit.max_items), row_sp)
            }
        };
        Ok(Some(WidgetAxisSize { minimum: narrow_i32(min + margins)?, natural: narrow_i32(nat + margins)? }))
    }

    fn measured_items<'a>(&self, items: &'a [Item]) -> &'a [Item] {
        if self.0.uniform { &items[..items.len().min(1)] } else { items }
    }

    fn preferred_item_size(&self, host: &CellRenderContext, items: &[Item], axis: WidgetLayoutAxis, for_size: i64) -> Result<(i64, i64), ToolkitError> {
        let items = self.measured_items(items);
        let area = self.area()?;
        let ctx = area.create_context();
        let pad = 2 * i64::from(self.get_item_padding());
        let constrained = u32::try_from(for_size - pad).ok().filter(|s| *s > 0);
        if constrained.is_some() {
            for item in items { self.apply_item(&item.iter)?; area.get_preferred_width(&ctx, host).map_err(source)?; }
        }
        let horiz = axis == WidgetLayoutAxis::Horizontal;
        for item in items {
            self.apply_item(&item.iter)?;
            match (horiz, constrained) {
                (true, None) => area.get_preferred_width(&ctx, host),
                (true, Some(s)) => area.get_preferred_width_for_height(&ctx, host, s),
                (false, None) => area.get_preferred_height(&ctx, host),
                (false, Some(s)) => area.get_preferred_height_for_width(&ctx, host, s),
            }.map_err(source)?;
        }
        let (mut min, mut nat) = match (horiz, constrained) {
            (true, None) => { let (a, b) = ctx.get_preferred_width(); (i64::from(a), i64::from(b)) }
            (false, None) => { let (a, b) = ctx.get_preferred_height(); (i64::from(a), i64::from(b)) }
            (true, Some(s)) => { let r = ctx.get_preferred_width_for_height(s).map_err(source)?; (r.minimum.into(), r.natural.into()) }
            (false, Some(s)) => { let r = ctx.get_preferred_height_for_width(s).map_err(source)?; (r.minimum.into(), r.natural.into()) }
        };
        let fixed = i64::from(self.get_item_width());
        if horiz && fixed >= 0 { min = min.max(fixed); nat = min; }
        Ok(((min + pad).max(1), (nat + pad).max(1)))
    }

    fn items_for_size(&self, host: &CellRenderContext, items: &[Item], axis: WidgetLayoutAxis, size: i64) -> Result<IconItemFit, ToolkitError> {
        let (min, nat) = self.preferred_item_size(host, items, axis, -1)?;
        let horiz = axis == WidgetLayoutAxis::Horizontal;
        let sp = i64::from(if horiz { self.get_column_spacing() } else { self.get_row_spacing() });
        let size = size - 2 * i64::from(self.get_margin()) + sp;
        let (min, nat) = (min + sp, nat + sp);
        let cols = i64::from(self.get_columns());
        let (min_items, max_items) = if cols > 0 {
            let n = i64::try_from(items.len()).map_err(|_| iv_err(ErrorKind::InvalidArgument, "icon view: invalid value"))?;
            let c = if horiz { cols } else { (n + cols - 1) / cols };
            (c, c)
        } else {
            (if size <= nat { 1 } else { size / nat }, if size <= min { 1 } else { size / min })
        };
        let pad = 2 * i64::from(self.get_item_padding());
        let item_size = |c: i64| (size / c).min(nat).max(min) - sp - pad;
        Ok(IconItemFit { min_items, min_item_size: item_size(min_items), max_items, max_item_size: item_size(max_items) })
    }

    fn ordered_items(&self) -> Result<Vec<Item>, ToolkitError> {
        let Some(m) = self.get_model() else { return Ok(Vec::new()) };
        Ok(self.0.state.borrow().items.iter().filter(|i| m.iter_is_valid(&i.iter)).cloned().collect())
    }

    fn stored_layout(&self) -> Result<Rc<IconViewAllocation>, ToolkitError> {
        self.0.state.borrow().allocation.clone().ok_or_else(|| iv_err(ErrorKind::NotFound, "icon view: missing allocation"))
    }

    pub fn allocation(&self) -> Result<IconViewAllocation, ToolkitError> {
        let mut alloc = (*self.stored_layout()?).clone();
        let [h, v] = self.axes()?;
        let (x, y) = (-h.get_value().trunc() as i64, -v.get_value().trunc() as i64);
        for item in &mut alloc.items {
            item.background = item.background.translated(x, y).map_err(source)?;
            item.cell = item.cell.translated(x, y).map_err(source)?;
        }
        Ok(alloc)
    }

    fn item_grid_index(&self, path: &TreePath, select: impl Fn(&IconViewItemAllocation) -> usize) -> Result<i32, ToolkitError> {
        let res = self.resolve(path).and_then(|(_, it)| Ok(self.stored_layout()?.items.iter().find(|i| i.iter == it).cloned()));
        match res {
            Ok(item) => Ok(item.map_or(-1, |i| select(&i) as i32)),
            Err(ref e) if e.has_tag("icon view: missing allocation") => Ok(0),
            Err(ref e) if e.has_tag("icon view: invalid path") || e.has_tag("icon view: missing model") => Ok(-1),
            Err(e) => Err(e),
        }
    }

    pub fn get_item_row(&self, path: &TreePath) -> Result<i32, ToolkitError> { self.item_grid_index(path, |i| i.row) }
    pub fn get_item_column(&self, path: &TreePath) -> Result<i32, ToolkitError> { self.item_grid_index(path, |i| i.column) }

    fn bin_window_position(&self) -> Result<(i64, i64), ToolkitError> {
        if !self.widget().get_realized() { return Ok((0, 0)); }
        let [h, v] = self.axes()?;
        Ok((-(h.get_value().trunc() as i64), -(v.get_value().trunc() as i64)))
    }

    pub fn convert_widget_to_bin_window_coords(&self, x: i64, y: i64) -> Result<(i64, i64), ToolkitError> {
        self.widget().ensure_live().map_err(source)?;
        let (l, t) = self.bin_window_position()?;
        Ok((x - l, y - t))
    }

    fn item_at_coords(&self, x: i64, y: i64, only_in_cell: bool) -> Result<Option<(IconViewItemAllocation, Option<CellRenderer>)>, ToolkitError> {
        let layout = self.stored_layout()?;
        let (ox, oy) = (layout.bounds.x(), layout.bounds.y());
        let (hc, hr) = (i64::from(self.get_column_spacing() / 2), i64::from(self.get_row_spacing() / 2));
        for item in &layout.items {
            let c = item.cell;
            let (l, t) = (c.x() - ox, c.y() - oy);
            let (r, b) = (l + i64::from(c.width()), t + i64::from(c.height()));
            if x < l - hc || x > r + hc || y < t - hr || y > b + hr { continue; }
            if !only_in_cell { return Ok(Some((item.clone(), None))); }
            let mut found = None;
            if x >= l && x <= r && y >= t && y <= b {
                if let (Some(ctx), Some(host)) = (self.0.state.borrow().row_contexts.get(item.row).cloned(), self.0.frame_context.borrow().clone()) {
                    self.apply_item(&item.iter)?;
                    found = self.area()?.get_cell_at_position(&ctx, &host, c, ox + x, oy + y).map_err(source)?.map(|c| c.renderer);
                }
            }
            return Ok(found.map(|ren| (item.clone(), Some(ren))));
        }
        Ok(None)
    }

    fn item_path(&self, iter: &ColumnIter) -> Result<TreePath, ToolkitError> {
        self.get_model().ok_or_else(|| iv_err(ErrorKind::NotFound, "icon view: missing model"))?.get_path(iter).map_err(source)
    }

    pub fn get_path_at_pos(&self, x: i64, y: i64) -> Result<Option<TreePath>, ToolkitError> {
        self.item_at_coords(x, y, true)?.map(|(it, _)| self.item_path(&it.iter)).transpose()
    }

    pub fn get_item_at_pos(&self, x: i64, y: i64) -> Result<Option<(TreePath, Option<CellRenderer>)>, ToolkitError> {
        self.item_at_coords(x, y, true)?.map(|(it, c)| Ok((self.item_path(&it.iter)?, c))).transpose()
    }

    pub fn get_cell_rect(&self, path: &TreePath, renderer: Option<&CellRenderer>) -> Result<Option<PixelRect>, ToolkitError> {
        let item = self.item(path)?;
        let layout = self.stored_layout()?;
        let Some(alloc) = layout.items.iter().find(|c| c.iter == item.iter) else { return Ok(None) };
        let rect = match renderer {
            None => alloc.background,
            Some(r) => {
                let ctx = self.0.state.borrow().row_contexts.get(alloc.row).cloned().ok_or_else(|| iv_err(ErrorKind::NotFound, "icon view: missing allocation"))?;
                let host = self.0.frame_context.borrow().clone().ok_or_else(|| iv_err(ErrorKind::NotFound, "icon view: missing allocation"))?;
                self.apply_item(&item.iter)?;
                let Some(found) = self.area()?.get_cell_allocation(&ctx, &host, r, alloc.cell).map_err(source)? else { return Ok(None) };
                found
            }
        };
        let (l, t) = self.bin_window_position()?;
        rect.translated(l - layout.bounds.x(), t - layout.bounds.y()).map(Some).map_err(source)
    }

    pub fn get_visible_range(&self) -> Result<Option<(TreePath, TreePath)>, ToolkitError> {
        let state = self.0.state.borrow();
        let Some(layout) = state.allocation.as_ref() else { return Ok(None); };
        let [h, v] = self.axes()?;
        let (l, t) = (h.get_value().trunc() as i64, v.get_value().trunc() as i64);
        let (r, b) = ((h.get_value() + h.get_page_size()).trunc() as i64, (v.get_value() + v.get_page_size()).trunc() as i64);
        let mut vis = layout.items.iter().filter(|it| {
            let (x, y) = (it.cell.x() - layout.bounds.x(), it.cell.y() - layout.bounds.y());
            x + i64::from(it.cell.width()) >= l && y + i64::from(it.cell.height()) >= t && x <= r && y <= b
        });
        let Some(first) = vis.next() else { return Ok(None) };
        let last = vis.next_back().unwrap_or(first);
        Ok(Some((self.item_path(&first.iter)?, self.item_path(&last.iter)?)))
    }

    // --- Painting ---

    pub fn render(&self, context: &CellRenderContext) -> Result<CellPaint, ToolkitError> {
        self.render_region(context, None)
    }

    fn render_region(&self, context: &CellRenderContext, draw: Option<&crate::widget::WidgetDrawContext>) -> Result<CellPaint, ToolkitError> {
        let alloc = self.stored_layout()?;
        let [h, v] = self.axes()?;
        let (dx, dy) = (h.get_value().trunc() as i64, v.get_value().trunc() as i64);
        let (cursor, dest, pos, draw_focus) = {
            let s = self.0.state.borrow();
            (s.cursor, s.drag_destination, s.drag_position, s.draw_focus)
        };
        let mut host = context.clone();
        host.widget = self.widget();
        let style = self.widget().get_style_context().map_err(source)?;
        let has_focus = self.widget().has_focus();
        let bounds = alloc.bounds;
        let Some(visible) = bounds.intersection(draw.map_or(bounds, |ctx| ctx.clip)) else { return Ok(CellPaint::default()); };
        let clip = crate::vector_render::VectorClipRect::from_rect(visible)?;
        let mut paint = CellPaint::default();
        // Rows are laid out top-to-bottom, including in RTL. Only translate
        // the cells intersecting this damage region, even in a large model.
        let damage = visible.translated(dx, dy)?;
        let first = alloc.items.partition_point(|i| i.background.bottom() <= damage.y());
        for item in alloc.items[first..].iter().take_while(|i| i.background.y() < damage.bottom()) {
            if item.background.intersection(damage).is_none() { continue; }
            let rctx = self.0.state.borrow().row_contexts.get(item.row).cloned()
                .ok_or_else(|| iv_err(ErrorKind::NotFound, "icon view: missing allocation"))?;
            let mut item = item.clone();
            item.cell = item.cell.translated(-dx, -dy)?;
            item.background = item.background.translated(-dx, -dy)?;
            let p = self.paint_item(&IconPaintItem { allocated: &item, context: &rctx, focused: has_focus && cursor == Some(item.iter), draw_focus }, &host, &style, clip, draw)?;
            paint.clipped_fills.extend(p.clipped_fills);
        }
        if let Some(item) = dest.and_then(|it| alloc.items.iter().find(|i| i.iter == it)) {
            paint.clipped_fills.extend(icon_drop_marker(item.cell.translated(-dx, -dy)?, pos, &host, &style, clip)?.clipped_fills);
        }
        self.paint_rubber_band(&mut paint, &host, clip)?;
        self.paint_editor(&mut paint, &host, clip)?;
        Ok(paint)
    }

    fn paint_rubber_band(&self, paint: &mut CellPaint, host: &CellRenderContext, clip: crate::vector_render::VectorClipRect) -> Result<(), ToolkitError> {
        let band = self.0.rubber_band.borrow();
        let Some(band) = band.as_ref() else { return Ok(()) };
        let Some(overlay) = &band.overlay else { return Ok(()) };
        let layout = self.stored_layout()?;
        let (l, t) = self.bin_window_position()?;
        let rect = band.rect()?.translated(layout.bounds.x() + l, layout.bounds.y() + t)?;
        let mut painter = CssBoxPainter::with_clip_rect(clip, host.flatten);
        painter.paint_box(&overlay.style, rect, overlay.border_widths())?;
        paint.clipped_fills.extend(painter.into_fills());
        Ok(())
    }

    fn draw_view(&self, draw: &crate::widget::WidgetDraw) -> Result<(), ToolkitError> {
        if self.0.state.borrow().allocation.is_none() { return Ok(()); }
        let Some(mut host) = self.cell_context() else { return Ok(()) };
        let w = draw.widget.clone();
        host.widget = w.clone();
        host.has_focus = w.has_focus();
        host.direction = w.direction();
        host.state = crate::widget_path::WidgetPathState::from_bits(w.get_state_flags().bits()).map_err(source)?;
        let bounds = self.stored_layout()?.bounds;
        let style = w.get_style_context().map_err(source)?;
        let mut req = StyleRenderRequest::new(host.clone(), bounds);
        let Some(visible) = bounds.intersection(draw.context.clip) else { return Ok(()) };
        req.clip = Some(crate::vector_render::VectorClipRect::from_rect(visible)?);
        let background = req.paint_default(StylePrimitive::Background, Some(&style)).map_err(source)?;
        draw.context.paint_vector_paints(&background.clipped_fills).map_err(source)?;
        let paint = self.render_region(&host, Some(&draw.context))?;
        for batch in paint.clipped_fills.chunks(crate::vector_render::MAX_VECTOR_FILL_JOBS) {
            draw.context.paint_vector_paints(batch).map_err(source)?;
        }
        Ok(())
    }

    fn paint_item(&self, item: &IconPaintItem<'_>, host: &CellRenderContext, style: &crate::style_context::StyleContext, clip: crate::vector_render::VectorClipRect, draw: Option<&crate::widget::WidgetDrawContext>) -> Result<CellPaint, ToolkitError> {
        let alloc = item.allocated;
        let body = self.item_for(alloc.iter).ok_or_else(|| iv_err(ErrorKind::NotFound, "icon view: missing allocation"))?;
        let mut flags = CellRendererFlags::default();
        if body.is_selected() { flags = flags.union(CellRendererFlags::SELECTED); }
        if item.focused { flags = flags.union(CellRendererFlags::FOCUSED); }
        let mut paint = CellPaint::default();
        let glass = body.is_selected() && match draw {
            Some(ctx) => host.widget.paint_object_selection(ctx, alloc.background)?,
            None => false,
        };
        if !glass {
            for prim in [StylePrimitive::Background, StylePrimitive::Frame] {
                let mut req = StyleRenderRequest::new(host.clone(), alloc.background);
                req.context.state = CellRenderer::host_state(host, flags);
                req.clip = Some(clip);
                paint.clipped_fills.extend(req.paint_default(prim, Some(style)).map_err(source)?.clipped_fills);
            }
        }
        self.apply_item(&alloc.iter)?;
        let rendered = self.area()?.render(item.context, host, alloc.cell, alloc.cell, flags, item.draw_focus).map_err(source)?;
        paint.clipped_fills.extend(rendered.clipped_fills.into_iter().map(|mut f| {
            f.clip = Some(f.clip.map_or(clip, |o| o.intersection(clip)));
            f
        }));
        Ok(paint)
    }

    // --- Generic properties & signals ---

    pub fn get_property(&self, property: IconViewProperty) -> IconViewValue {
        use IconViewProperty as P;
        use IconViewValue as V;
        match property {
            P::ActivateOnSingleClick => V::Bool(self.get_activate_on_single_click()),
            P::CellArea => V::Area(self.cell_area()),
            P::ColumnSpacing => V::I32(self.get_column_spacing() as i32),
            P::Columns => V::I32(self.get_columns()),
            P::ItemOrientation => V::Orientation(self.get_item_orientation()),
            P::ItemPadding => V::I32(self.get_item_padding() as i32),
            P::ItemWidth => V::I32(self.get_item_width()),
            P::Margin => V::I32(self.get_margin() as i32),
            P::Model => V::Model(self.get_model()),
            P::RowSpacing => V::I32(self.get_row_spacing() as i32),
            P::SelectionMode => V::SelectionMode(self.get_selection_mode()),
            P::Spacing => V::I32(self.get_spacing()),
            P::TextColumn => V::I32(self.get_text_column()),
            P::MarkupColumn => V::I32(self.get_markup_column()),
            P::TooltipColumn => V::I32(self.get_tooltip_column()),
            P::PixbufColumn => V::I32(self.get_pixbuf_column()),
            P::Reorderable => V::Bool(self.get_reorderable()),
        }
    }

    pub fn set_property(&self, property: IconViewProperty, value: IconViewValue) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        let _freeze = self.widget().freeze_notify();
        let always_model = matches!((property, &value), (IconViewProperty::Model, IconViewValue::Model(_)));
        use IconViewProperty as P;
        use IconViewValue as V;
        let res = match (property, value) {
            (P::Reorderable, V::Bool(v)) => self.set_reorderable(v),
            (P::ActivateOnSingleClick, V::Bool(v)) => { self.set_activate_on_single_click(v); Ok(()) }
            (P::ColumnSpacing, V::I32(v)) if v >= 0 => self.set_column_spacing(v as u32),
            (P::Columns, V::I32(v)) if v >= -1 => self.set_columns(v),
            (P::ItemOrientation, V::Orientation(v)) => self.set_item_orientation(v),
            (P::ItemPadding, V::I32(v)) if v >= 0 => self.set_item_padding(v as u32),
            (P::ItemWidth, V::I32(v)) if v >= -1 => self.set_item_width(v),
            (P::Margin, V::I32(v)) if v >= 0 => self.set_margin(v as u32),
            (P::Model, V::Model(v)) => self.set_model(v.as_ref()),
            (P::RowSpacing, V::I32(v)) if v >= 0 => self.set_row_spacing(v as u32),
            (P::SelectionMode, V::SelectionMode(v)) => self.set_selection_mode(v),
            (P::Spacing, V::I32(v)) if v >= 0 => self.set_spacing(v),
            (P::TextColumn, V::I32(v)) => self.set_text_column(v),
            (P::MarkupColumn, V::I32(v)) => self.set_markup_column(v),
            (P::PixbufColumn, V::I32(v)) => self.set_pixbuf_column(v),
            (P::TooltipColumn, V::I32(v)) => self.set_tooltip_column(v),
            _ => Err(iv_err(ErrorKind::InvalidArgument, "icon view: invalid value")),
        };
        if always_model { self.notify(IconViewProperty::Model); }
        res
    }

    crate::signal_methods! {
        pub connect connect_item_activated(&IconViewItemEvent) => [0.activated];
        pub connect connect_selection_changed(&IconView) => [0.selection];
        pub connect_ret connect_action(&IconViewActionRequest, bool) => [0.action];
        pub connect_ret connect_action_after(&IconViewActionRequest, bool) => [0.action_after];
    }

    pub fn connect_select_all(&self, cb: impl Fn(&IconViewActionRequest) -> bool + 'static) -> HandlerId {
        self.connect_action(move |r| r.action == IconViewAction::SelectAll && cb(r))
    }
    pub fn connect_unselect_all(&self, cb: impl Fn(&IconViewActionRequest) -> bool + 'static) -> HandlerId {
        self.connect_action(move |r| r.action == IconViewAction::UnselectAll && cb(r))
    }
    pub fn connect_move_cursor(&self, cb: impl Fn(&IconViewActionRequest) -> bool + 'static) -> HandlerId {
        self.connect_action(move |r| r.action == IconViewAction::MoveCursor && cb(r))
    }

    pub fn disconnect(&self, handler: HandlerId) -> bool {
        self.0.activated.disconnect(handler) || self.0.selection.disconnect(handler)
            || self.0.action.disconnect(handler) || self.0.action_after.disconnect(handler)
    }

    fn route_key(&self, event: &ControllerKeyEvent) -> bool {
        let Some((action, step, count)) = icon_key_binding(event, selection_masks(&self.widget()).default) else { return false };
        match self.dispatch_action(action, step, count) {
            Ok(handled) => handled || !matches!(action, IconViewAction::MoveCursor | IconViewAction::ActivateCursorItem),
            Err(_) => true,
        }
    }
}

fn icon_key_binding(event: &ControllerKeyEvent, default_mask: u32) -> Option<(IconViewAction, FlowBoxMovementStep, i32)> {
    use crate::accelerator::{ACCEL_CONTROL, ACCEL_SHIFT};
    use FlowBoxMovementStep::{BufferEnds, DisplayLines, LogicalPositions, Pages, VisualPositions};
    let state = event.state & default_mask;
    let keyval = crate::keysym::lower_keyval(event.keyval);
    let is = |names: &[&str]| names.iter().any(|n| crate::keysym::keyval_from_name(n) == keyval);
    if is(&["a"]) && state == ACCEL_CONTROL { return Some((IconViewAction::SelectAll, LogicalPositions, 0)); }
    if is(&["a"]) && state == ACCEL_CONTROL | ACCEL_SHIFT { return Some((IconViewAction::UnselectAll, LogicalPositions, 0)); }
    if is(&["space", "KP_Space"]) && state == ACCEL_CONTROL { return Some((IconViewAction::ToggleCursorItem, LogicalPositions, 0)); }
    if is(&["space", "KP_Space", "Return", "ISO_Enter", "KP_Enter"]) && state == 0 {
        return Some((IconViewAction::ActivateCursorItem, LogicalPositions, 0));
    }
    if is(&["p", "n"]) && (state == ACCEL_CONTROL || state == ACCEL_SHIFT) {
        return Some((IconViewAction::MoveCursor, DisplayLines, if is(&["p"]) { -1 } else { 1 }));
    }
    if ![0, ACCEL_SHIFT, ACCEL_CONTROL, ACCEL_CONTROL | ACCEL_SHIFT].contains(&state) { return None; }
    let (step, count) = if is(&["Up", "KP_Up"]) { (DisplayLines, -1) }
        else if is(&["Down", "KP_Down"]) { (DisplayLines, 1) }
        else if is(&["Home", "KP_Home"]) { (BufferEnds, -1) }
        else if is(&["End", "KP_End"]) { (BufferEnds, 1) }
        else if is(&["Page_Up", "KP_Page_Up"]) { (Pages, -1) }
        else if is(&["Page_Down", "KP_Page_Down"]) { (Pages, 1) }
        else if is(&["Right", "KP_Right"]) { (VisualPositions, 1) }
        else if is(&["Left", "KP_Left"]) { (VisualPositions, -1) }
        else { return None };
    Some((IconViewAction::MoveCursor, step, count))
}

fn gdk_rectangle(rect: PixelRect) -> Result<GdkRectangle, ToolkitError> {
    Ok(GdkRectangle { x: narrow_i32(rect.x())?, y: narrow_i32(rect.y())?, width: narrow_i32(rect.width().into())?, height: narrow_i32(rect.height().into())? })
}

struct IconDragPointer(WeakIconView);

impl EventControllerClass for IconDragPointer {
    fn handle_event(&self, _: &EventController, event: &GdkEvent) -> Result<bool, ControllerError> {
        let Some(view) = self.0.upgrade() else { return Ok(false) };
        let res = match event.get_event_type() {
            GdkEventType::ButtonPress | GdkEventType::DoubleButtonPress => view.track_drag_press(event).and_then(|()| view.press_item(event)).map(|()| false),
            GdkEventType::ButtonRelease => view.track_drag_press(event).map(|()| false),
            GdkEventType::MotionNotify => view.motion(event),
            _ => Ok(false),
        };
        Ok(res.unwrap_or(false))
    }
}

fn icon_drop_marker(cell: PixelRect, position: IconViewDropPosition, host: &CellRenderContext, style: &crate::style_context::StyleContext, clip: crate::vector_render::VectorClipRect) -> Result<CellPaint, ToolkitError> {
    let band = ICON_DROP_MARKER_WIDTH;
    let marker = match position {
        IconViewDropPosition::NoDrop => return Ok(CellPaint::default()),
        IconViewDropPosition::Into => Ok(cell),
        IconViewDropPosition::Above => PixelRect::new(cell.x(), cell.y() - ICON_DROP_MARKER_OVERHANG, cell.width(), band),
        IconViewDropPosition::Left => PixelRect::new(cell.x() - ICON_DROP_MARKER_OVERHANG, cell.y(), band, cell.height()),
        IconViewDropPosition::Below => PixelRect::new(cell.x(), cell.bottom() - ICON_DROP_MARKER_OVERHANG, cell.width(), band),
        IconViewDropPosition::Right => PixelRect::new(cell.right() - ICON_DROP_MARKER_OVERHANG, cell.y(), band, cell.height()),
    }.map_err(source)?;
    let mut req = StyleRenderRequest::new(host.clone(), marker);
    req.clip = Some(clip);
    req.paint_default(StylePrimitive::Focus, Some(style)).map_err(source)
}

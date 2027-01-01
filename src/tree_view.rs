//! Hierarchical tree/list view widget (GTK3.24 `GtkTreeView` / `GtkTreeSelection` semantics).

use crate::accelerator::{ACCEL_ALT, ACCEL_CONTROL, ACCEL_HYPER, ACCEL_LOCK, ACCEL_MOD2, ACCEL_SHIFT, ACCEL_SUPER};
use crate::adjustment::Adjustment;
use crate::box_layout::BoxOrientation;
use crate::cell_area::CellFocusDirection;
use crate::cell_renderer::{CellActivation, CellEditable, CellPaint, CellRenderContext, CellRenderer, CellRendererFlags, CellRendererMode};
use crate::column_store::{COLUMN_MODEL_LIST_ONLY, ColumnIter, ColumnModel, ColumnModelEvent, ColumnSignalKind};
use crate::context::{RuntimeTimer, RuntimeTimingService, WeakRuntimeTimingService};
use crate::entry::Entry;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::event_controller::{ClassHandlerSlot, ControllerError, ControllerKeyEvent, EventController, EventControllerClass, PropagationPhase};
use crate::gdk_device::{GdkDevice, GdkDeviceType, GdkInputSource, WeakGdkDevice};
use crate::gdk_event::{GdkEvent, GdkEventMask, GdkEventPayload, GdkEventType, GdkScrollDirection};
use crate::gdk_window::GdkWindow;
use crate::geometry::{GdkRectangle, PixelRect};
use crate::list_selection::ListSelectionMode;
use crate::popover::{Popover, WeakPopover};
use crate::signal::{HandlerId, Signal};
use crate::style_values::{StyleObject, StylePropertySpec, StyleValue};
use crate::tree_path::TreePath;
use crate::tree_view_column::{TreeColumnProperty, TreeColumnSizing, TreeViewColumn};
use crate::vector_render::VectorClipRect;
use crate::viewport::{Scrollable, ScrollablePolicies, ViewportScrollPolicy};
use crate::widget::{
    WidgetChange, WidgetClass, WidgetDraw, WidgetError, WidgetEvent,
    WidgetFocusDirection, WidgetFocusRequest, WidgetNativeClassFuture, WidgetState,
    WidgetTooltipQuery, WidgetWindowOrigin,
};
use crate::widget_box::{WidgetBox, WidgetBoxChildId};
use crate::widget_layout::{WidgetAxisAllocation, WidgetAxisSize, WidgetBaselines, WidgetLayoutAxis, WidgetLayoutDirection, WidgetRequestMode};
use crate::widget_object::{OwnedWidget, WidgetObject};
use crate::widget_paint::{WidgetPaintPadding, WidgetPaintStyle};
use crate::window::{Window, WindowType};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::rc::{Rc, Weak};

const TREE_SEARCH_DIALOG_TIMEOUT_MS: u64 = 5_000;
const TREE_SEARCH_POPDOWN_GRACE_MS: u64 = 200;
const TREE_SEARCH_ROW_ALIGNMENT: f64 = 0.5;
const TREE_SEARCH_ENTRY_WIDTH_CHARS: i32 = 20;
const TREE_SEARCH_POPUP_BORDER: u16 = 3;
const TREE_HEADER_RESIZE_EDGE_WIDTH: i64 = 4;
const TREE_COLUMN_DRAG_DEAD_MULTIPLIER: i64 = 10;
const TREE_COLUMN_DROP_MARKER_WIDTH: u32 = 2;
const TREE_SEPARATOR_LINE_HEIGHT: u32 = 2;
const TREE_FOCUS_PADDING: u32 = 1;
const INITIAL_TREE_HEADER_HEIGHT: u32 = 1;
const TREE_GUIDE_LIGHT_COLOR: u32 = 0x92a4bc;
const TREE_GUIDE_ELBOW_RADIUS_PX: f64 = 7.5;
const TREE_GUIDE_LABEL_GAP_PX: f64 = 8.0;
const TREE_GUIDE_ARROW_GAP_PX: f64 = 6.0;
const TREE_GUIDE_PARENT_ICON_GAP_PX: f64 = 7.0;
const TREE_GUIDE_FLATTEN_TOLERANCE: f64 = 0.05;
const TREE_GUIDE_FLATTEN_DEPTH: u8 = 16;
const TREE_GUIDE_STROKE_ARC_TOLERANCE: f64 = 0.05;
const TREE_GUIDE_STROKE_MITER_LIMIT: f64 = 4.0;
const TREE_GUIDE_SELECTED_MIX_LIGHT: f64 = 0.14;
const TREE_GUIDE_SELECTED_MIX_DARK: f64 = 0.18;
const TREE_GUIDE_DARK_TEXT_MIX: f64 = 0.25;
const TREE_GUIDE_INSENSITIVE_ALPHA: f64 = 0.55;
const TREE_GUIDE_MIN_BRANCH_RUN_PX: f64 = 3.0;
const TREE_GUIDE_MIN_CONTENT_GAP_PX: f64 = 2.0;
const TREE_NATIVE_MAIN: usize = 0;
const TREE_NATIVE_BIN: usize = 1;
const TREE_NATIVE_HEADER: usize = 2;
const TREE_NATIVE_WINDOW_COUNT: usize = 3;
const TREE_NATIVE_BIN_EVENTS: GdkEventMask = GdkEventMask::SCROLL
    .union(GdkEventMask::SMOOTH_SCROLL).union(GdkEventMask::POINTER_MOTION)
    .union(GdkEventMask::ENTER_NOTIFY).union(GdkEventMask::LEAVE_NOTIFY)
    .union(GdkEventMask::BUTTON_PRESS).union(GdkEventMask::BUTTON_RELEASE);
const TREE_NATIVE_HEADER_EVENTS: GdkEventMask = GdkEventMask::SCROLL
    .union(GdkEventMask::SMOOTH_SCROLL).union(GdkEventMask::ENTER_NOTIFY)
    .union(GdkEventMask::LEAVE_NOTIFY).union(GdkEventMask::BUTTON_PRESS)
    .union(GdkEventMask::BUTTON_RELEASE).union(GdkEventMask::KEY_PRESS)
    .union(GdkEventMask::KEY_RELEASE);
const MODEL_SIGNALS: [ColumnSignalKind; 5] = [
    ColumnSignalKind::RowChanged, ColumnSignalKind::RowDeleted, ColumnSignalKind::RowInserted,
    ColumnSignalKind::RowsReordered, ColumnSignalKind::RowHasChildToggled,
];

fn service(e: impl fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Model, ErrorKind::InvalidArgument, format!("tree view: service: {e:?}")) }
fn tv_err(kind: ErrorKind, msg: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Model, kind, msg) }
fn no_model() -> ToolkitError { tv_err(ErrorKind::NotFound, "tree view: no model") }
fn invalid() -> ToolkitError { tv_err(ErrorKind::InvalidArgument, "tree view: invalid value") }
fn foreign() -> ToolkitError { tv_err(ErrorKind::ForeignChild, "tree view: foreign column") }
fn no_alloc() -> ToolkitError { tv_err(ErrorKind::NotFound, "tree view: missing allocation") }

pub struct TreeRowEvent { pub model: ColumnModel, pub iter: ColumnIter, pub path: TreePath, pub column: Option<TreeViewColumn> }
pub struct TreeSelectionChange { pub model: Option<ColumnModel>, pub selected: Vec<TreePath> }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TreeViewAction {
    SelectAll, UnselectAll, SelectCursorRow, ToggleCursorRow,
    SelectCursorParent, ExpandCollapseCursorRow, MoveCursor, StartInteractiveSearch,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum TreeMovementStep { LogicalPositions, VisualPositions, #[default] DisplayLines, Pages, BufferEnds }

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct TreeViewActionArguments {
    pub step: TreeMovementStep,
    pub count: i32,
    pub start_editing: bool,
    pub logical: bool,
    pub expand: bool,
    pub open_all: bool,
    pub extend_selection: bool,
    pub modify_selection: bool,
}

#[derive(Clone)]
pub struct TreeViewActionRequest { pub view: TreeView, pub action: TreeViewAction, pub arguments: TreeViewActionArguments }

pub type TreeRowSeparatorFunction = Rc<dyn Fn(&ColumnModel, &ColumnIter) -> bool>;
pub type TreeSearchEqualFunction = fn(&ColumnModel, usize, &str, &ColumnIter, Option<&dyn Any>) -> bool;
pub type TreeSearchDestroyFunction = fn(Option<&dyn Any>);
pub type TreeSearchEqualClosure = Rc<dyn Fn(&ColumnModel, usize, &str, &ColumnIter) -> bool>;
struct TreeSearchClosureData { callback: TreeSearchEqualClosure }

struct ModelBinding { model: ColumnModel, handlers: Vec<(ColumnSignalKind, HandlerId)> }
impl Drop for ModelBinding {
    fn drop(&mut self) { for (k, h) in self.handlers.drain(..) { self.model.disconnect(k, h); } }
}

struct ColumnBinding { column: TreeViewColumn, admission: WidgetBoxChildId, changed: HandlerId }
impl Drop for ColumnBinding { fn drop(&mut self) { self.column.disconnect_changed(self.changed); } }

struct TreeAdjustmentBinding { source: Adjustment, handler: HandlerId }
impl Drop for TreeAdjustmentBinding { fn drop(&mut self) { self.source.disconnect_value_changed(self.handler); } }

#[derive(Clone)]
struct TreePendingScroll { model: ColumnModel, row: Option<ColumnIter>, column: Option<TreeViewColumn>, alignment: Option<(f64, f64)> }
#[derive(Clone, Copy)]
struct TreeRowPress { x: i64, y: i64, state: u32, time: u32, double: bool }
#[derive(Clone)]
struct TreeViewFrame { icons: bool, context: CellRenderContext, theme_generation: u64, bounds: PixelRect, heights: TreeRowHeights, header_height: u32 }

#[derive(Default)]
struct TreeRowCache {
    key: Option<TreeMeasureKey>,
    heights: BTreeMap<ColumnIter, u32>,
    paddings: Vec<u32>,
    summaries: BTreeMap<ColumnIter, crate::cell_area::CellAreaLeadingSummary>,
}

#[derive(Clone, Copy, Debug)]
struct TreeAncestorGuide {
    stem_logical_x: f64,
    has_next_sibling: bool,
    is_immediate_parent: bool,
}

#[derive(Clone, Debug)]
struct TreeRowLane {
    expander_logical_start: u32,
    expander_logical_width: u32,
    cell_indent: u32,
    has_children: bool,
    leading_icon: Option<crate::cell_renderer::CellLeadingIconMetrics>,
    first_content_inset: u32,
    own_stem_logical_x: f64,
    ancestors: Vec<TreeAncestorGuide>,
}

#[derive(Clone)]
struct TreeMeasureKey {
    font: usize, style: WidgetPaintStyle, direction: WidgetLayoutDirection,
    columns: Vec<TreeViewColumn>, expander: Option<TreeViewColumn>,
    separators: (i32, i32, u32), fixed_height: bool, indentation: u32, show_expanders: bool,
}
impl PartialEq for TreeMeasureKey {
    fn eq(&self, o: &Self) -> bool {
        let same_exp = match (&self.expander, &o.expander) {
            (Some(a), Some(b)) => TreeView::same_column(a, b), (None, None) => true, _ => false,
        };
        self.font == o.font && self.style == o.style && self.direction == o.direction
            && self.columns.len() == o.columns.len()
            && self.columns.iter().zip(&o.columns).all(|(a, b)| TreeView::same_column(a, b))
            && same_exp && self.separators == o.separators && self.fixed_height == o.fixed_height
            && self.indentation == o.indentation && self.show_expanders == o.show_expanders
    }
}

struct TreeRowValidation { columns: Vec<TreeViewColumn>, widths: Vec<u32>, heights: Vec<u32> }
struct TreeSeparators { horizontal: i32, vertical: i32, expander: u32 }
#[derive(Clone)]
enum TreeRowHeights { Uniform(u32), Measured }

struct TreeViewEditor {
    iter: ColumnIter, column: TreeViewColumn, renderer: CellRenderer, editor: CellEditable,
    done: HandlerId, removed: HandlerId, canceled: bool,
}
impl Drop for TreeViewEditor {
    fn drop(&mut self) {
        self.editor.disconnect_editing_done(self.done);
        self.editor.disconnect_remove_widget(self.removed);
        self.editor.set_editing_canceled(self.canceled);
        let w = self.editor.widget();
        if w.checked_container_parent().ok().flatten().is_some() { let _ = w.unparent(); }
        let _ = self.renderer.stop_editing(self.canceled);
    }
}

pub type TreePathHit = (TreePath, TreeViewColumn, i64, i64);

#[derive(Clone)]
pub struct TreeCellAllocation { pub iter: ColumnIter, pub column: TreeViewColumn, pub background: PixelRect, pub cell: PixelRect }

#[derive(Clone)]
pub struct TreeViewAllocation {
    pub bounds: PixelRect, pub header_height: u32, pub row_height: u32,
    pub content_width: u32, pub content_height: u32, pub cells: Vec<TreeCellAllocation>,
}

impl TreeViewAllocation {
    fn visible_cells(&self, rect: PixelRect) -> impl Iterator<Item = &TreeCellAllocation> {
        let first = self.cells.partition_point(|c| c.background.bottom() <= rect.y());
        self.cells[first..].iter().take_while(move |c| c.background.y() < rect.bottom())
            .filter(move |c| c.background.intersection(rect).is_some())
    }
}

struct TreeSearchMenuWatch { popover: WeakPopover, closed: HandlerId, lifecycle: HandlerId }
impl Drop for TreeSearchMenuWatch {
    fn drop(&mut self) {
        if let Some(p) = self.popover.upgrade() { p.disconnect_closed(self.closed); p.widget().disconnect_changed(self.lifecycle); }
    }
}

struct TreeSearchPopup {
    window: Window, entry: Entry, changed: HandlerId, activated: HandlerId, preedit: HandlerId,
    populate: HandlerId, events: HandlerId, key: EventController,
    focus_device: RefCell<Option<WeakGdkDevice>>, menu: RefCell<Option<TreeSearchMenuWatch>>,
    menu_open: Cell<bool>, popdown_disabled: Cell<bool>, popdown_timeout: RefCell<Option<RuntimeTimer>>,
    selected_ordinal: Cell<usize>, timeout: RefCell<Option<RuntimeTimer>>,
}
impl Drop for TreeSearchPopup {
    fn drop(&mut self) {
        self.timeout.take(); self.popdown_timeout.take(); self.menu.take();
        self.window.widget().disconnect_event(self.events);
        self.entry.disconnect_populate_popup(self.populate);
        self.entry.disconnect_preedit_changed(self.preedit);
        self.entry.editable().disconnect_text_changed(self.changed);
        self.entry.disconnect_activate(self.activated);
        let _ = self.key.detach();
        self.window.widget().destroy();
        self.entry.widget().destroy();
    }
}

struct TreeSearchImObservation {
    context: crate::im_context::ImContext, commit: HandlerId, preedit: HandlerId,
    committed: Rc<Cell<bool>>, changed: Rc<Cell<bool>>,
}
impl TreeSearchImObservation {
    fn new(ctx: &crate::im_context::ImContext) -> Self {
        let (committed, changed) = (Rc::new(Cell::new(false)), Rc::new(Cell::new(false)));
        let (f1, f2) = (committed.clone(), changed.clone());
        let commit = ctx.connect_commit(move |_| f1.set(true));
        let preedit = ctx.connect_preedit_changed(move |_| f2.set(true));
        Self { context: ctx.clone(), commit, preedit, committed, changed }
    }
}
impl Drop for TreeSearchImObservation {
    fn drop(&mut self) { self.context.disconnect(self.commit); self.context.disconnect(self.preedit); }
}

fn is_search_dismiss_key(k: u32) -> bool { matches!(k, 0xff1b | 0xff09 | 0xff89 | 0xfe20) }

impl TreeView {
    fn position_search_popup_default(&self, window: &Window) -> Result<(), ToolkitError> {
        let (tree, work) = self.native_search_context()?;
        let width = window.widget().preferred_axis(WidgetLayoutAxis::Horizontal, -1).map_err(service)?.minimum.max(1);
        let height = window.widget().preferred_axis(WidgetLayoutAxis::Vertical, width).map_err(service)?.minimum.max(1);
        let (tr, tb) = (i64::from(tree.x) + i64::from(tree.width), i64::from(tree.y) + i64::from(tree.height));
        let (wr, wb) = (i64::from(work.x) + i64::from(work.width), i64::from(work.y) + i64::from(work.height));
        let x = narrow(if tr > wr { wr - i64::from(width) } else { (tr - i64::from(width)).max(i64::from(work.x)) })?;
        let y = narrow(if tb + i64::from(height) > wb { wb - i64::from(height) } else { tb.max(i64::from(work.y)) })?;
        window.widget().size_allocate_with_baseline(GdkRectangle { x: 0, y: 0, width, height }, -1).map_err(service)?;
        if x >= 0 && y >= 0 { window.parse_geometry(&format!("+{x}+{y}")); }
        Ok(())
    }

    fn native_search_context(&self) -> Result<(GdkRectangle, GdkRectangle), ToolkitError> {
        let unsup = || tv_err(ErrorKind::Unsupported, "tree view: unsupported");
        let win = self.native_window_set().map_err(|_| unsup())?[TREE_NATIVE_MAIN].clone();
        let display = win.native_display();
        let desktop = display.native_desktop().ok_or_else(unsup)?;
        let target = win.clone();
        let (origin, monitor) = display.worker().wait_native(async move {
            (target.get_origin().await, desktop.get_monitor_at_window(&target).await)
        }).map_err(service)?;
        let (origin, work) = (origin.map_err(service)?, monitor.map_err(service)?.ok_or_else(unsup)?.get_workarea());
        let alloc = self.widget().allocation();
        Ok((
            GdkRectangle { x: whole_pixel(origin.x)?, y: whole_pixel(origin.y)?, width: alloc.width, height: alloc.height },
            GdkRectangle { x: whole_pixel(work.x)?, y: whole_pixel(work.y)?, width: whole_pixel(work.width)?, height: whole_pixel(work.height)? },
        ))
    }

    fn current_search_popup(&self) -> Option<Rc<TreeSearchPopup>> { self.0.search_popup.borrow().clone() }

    fn send_search_focus_change(&self, popup: &TreeSearchPopup, target: &WidgetState, focus_in: bool) -> Result<(), ToolkitError> {
        if !target.get_realized() { return Ok(()); }
        let Some(native) = target.get_window() else { return Ok(()); };
        let mgr = native.event_device_manager().ok_or_else(|| tv_err(ErrorKind::Unsupported, "tree view: unsupported"))?;
        let trigger = popup.focus_device.borrow().as_ref().and_then(WeakGdkDevice::upgrade);
        for kind in [GdkDeviceType::Master, GdkDeviceType::Slave, GdkDeviceType::Floating] {
            for kb in mgr.list_devices(kind) {
                if kb.get_source() != GdkInputSource::Keyboard
                    || (kb.get_device_type() != GdkDeviceType::Master && native.get_device_events(&kb).map_err(service)?.bits() == 0)
                { continue; }
                let ev = GdkEvent::native_focus(&native, trigger.clone(), focus_in).map_err(service)?;
                let _ = target.send_focus_change(&ev, true);
            }
        }
        Ok(())
    }

    fn hide_search_popup(&self) -> Result<(), ToolkitError> {
        let Some(popup) = self.current_search_popup() else { return Ok(()); };
        if popup.popdown_disabled.get() { return Ok(()); }
        popup.timeout.take();
        self.send_search_focus_change(&popup, &popup.entry.widget(), false)?;
        popup.window.widget().hide().map_err(service)?;
        popup.entry.set_text("").map_err(service)?;
        self.send_search_focus_change(&popup, &self.widget(), true)
    }

    fn timing(&self, purpose: &str) -> Result<RuntimeTimingService, ToolkitError> {
        self.0.hover_timing.borrow().as_ref().and_then(WeakRuntimeTimingService::upgrade)
            .ok_or_else(|| service(format!("{purpose} requires an active runtime timing service")))
    }
    fn uses_timing(&self, src: &WeakRuntimeTimingService) -> bool {
        self.0.hover_timing.borrow().as_ref().is_some_and(|c| c.same_service(src))
    }

    fn arm_search_timeout(&self, popup: &TreeSearchPopup) -> Result<(), ToolkitError> {
        if !popup.window.widget().is_visible() { return Ok(()); }
        let timing = self.timing("interactive search")?;
        popup.timeout.take();
        let (src, weak) = (timing.downgrade(), self.downgrade());
        *popup.timeout.borrow_mut() = Some(timing.timeout(TREE_SEARCH_DIALOG_TIMEOUT_MS, move || {
            if let Some(v) = weak.upgrade().filter(|v| v.uses_timing(&src)) {
                if let Some(p) = v.current_search_popup() { p.timeout.take(); }
                let _ = v.hide_search_popup();
            }
        }).map_err(service)?);
        Ok(())
    }

    fn search_popup_changed(&self, popup: &TreeSearchPopup) -> Result<(), ToolkitError> {
        self.arm_search_timeout(popup)?;
        self.get_selection().unselect_all()?;
        let text = popup.entry.get_text().map_err(service)?;
        popup.selected_ordinal.set(usize::from(!text.is_empty() && self.search_nth(&text, 1, true)?.is_some()));
        Ok(())
    }

    fn move_search_match(&self, popup: &TreeSearchPopup, up: bool) -> Result<bool, ToolkitError> {
        let text = popup.entry.get_text().map_err(service)?;
        if text.is_empty() { return Ok(true); }
        let sel = popup.selected_ordinal.get();
        let next = if up { match sel.checked_sub(1).filter(|&n| n != 0) { Some(n) => n, None => return Ok(false) } } else { sel + 1 };
        self.get_selection().unselect_all()?;
        let found = self.search_nth(&text, next, true)?.is_some();
        if found { popup.selected_ordinal.set(next); } else if sel != 0 { self.search_nth(&text, sel, true)?; }
        Ok(found)
    }

    fn search_primary_modifier(&self, popup: &TreeSearchPopup) -> Result<u32, ToolkitError> {
        let screen = popup.entry.widget().bound_native_screen().map_err(service)?
            .or(self.widget().bound_native_screen().map_err(service)?);
        if let Some(km) = screen.map(|s| s.get_prepared_keymap()).transpose().map_err(service)?.flatten() {
            return popup.entry.widget().get_modifier_mask(&km, crate::gdk_keymap::GdkModifierIntent::PrimaryAccelerator).map_err(service);
        }
        Ok(popup.window.accelerator_policy().primary_modifier())
    }

    fn search_popup_key(&self, popup: &TreeSearchPopup, ev: &ControllerKeyEvent) -> Result<bool, ToolkitError> {
        let up = match ev.keyval {
            k if is_search_dismiss_key(k) => { self.hide_search_popup()?; return Ok(true); }
            0xff52 | 0xff97 => true,
            0xff54 | 0xff99 => false,
            k if k == u32::from(b'g') || k == u32::from(b'G') => {
                let prim = self.search_primary_modifier(popup)?;
                let mods = ev.state & (prim | ACCEL_SHIFT);
                if mods == prim | ACCEL_SHIFT { true } else if mods == prim { false } else { return Ok(false); }
            }
            _ => return Ok(false),
        };
        if !self.move_search_match(popup, up)? { popup.entry.widget().request_error_bell().map_err(service)?; }
        if popup.timeout.borrow().is_some() { self.arm_search_timeout(popup)?; }
        Ok(true)
    }

    fn search_popup_event(&self, popup: &TreeSearchPopup, ev: &GdkEvent) -> Result<bool, ToolkitError> {
        match ev.get_event_type() {
            GdkEventType::Delete | GdkEventType::ButtonPress => {
                let dev = (ev.get_event_type() == GdkEventType::ButtonPress).then(|| ev.get_device().and_then(|d| d.get_associated_device())).flatten();
                *popup.focus_device.borrow_mut() = dev.as_ref().map(GdkDevice::downgrade);
                self.hide_search_popup()?;
                Ok(true)
            }
            GdkEventType::Scroll => {
                let up = match ev.get_scroll_direction() { Some(GdkScrollDirection::Up) => true, Some(GdkScrollDirection::Down) => false, _ => return Ok(false) };
                self.move_search_match(popup, up)?;
                if popup.timeout.borrow().is_some() { self.arm_search_timeout(popup)?; }
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn watch_search_menu(&self, popup: &TreeSearchPopup, menu: &Popover) -> Result<(), ToolkitError> {
        popup.menu_open.set(true); popup.popdown_disabled.set(true);
        popup.popdown_timeout.take(); popup.menu.take();
        let w1 = self.downgrade();
        let closed = menu.connect_closed(move |_| { if let Some(v) = w1.upgrade() { v.search_menu_closed(); } });
        let w2 = self.downgrade();
        let lifecycle = match menu.widget().connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) { if let Some(v) = w2.upgrade() { v.search_menu_closed(); } }
        }) {
            Ok(h) => h,
            Err(e) => { menu.disconnect_closed(closed); return Err(service(e)); }
        };
        *popup.menu.borrow_mut() = Some(TreeSearchMenuWatch { popover: menu.downgrade(), closed, lifecycle });
        Ok(())
    }

    fn search_menu_closed(&self) {
        if let Some(p) = self.current_search_popup() {
            if p.menu_open.replace(false) { let _ = self.arm_search_popdown(&p); }
        }
    }

    fn arm_search_popdown(&self, popup: &TreeSearchPopup) -> Result<(), ToolkitError> {
        let timing = self.timing("search menu retirement")?;
        let (src, weak) = (timing.downgrade(), self.downgrade());
        *popup.popdown_timeout.borrow_mut() = Some(timing.timeout_full(
            crate::context::HIGH_TIMEOUT_PRIORITY, TREE_SEARCH_POPDOWN_GRACE_MS,
            move || {
                if let Some(v) = weak.upgrade().filter(|v| v.uses_timing(&src)) {
                    if let Some(p) = v.current_search_popup().filter(|p| !p.menu_open.get()) {
                        p.popdown_timeout.take(); p.popdown_disabled.set(false);
                    }
                }
            },
        ).map_err(service)?);
        Ok(())
    }

    fn visible_search_popup(&self) -> Option<Rc<TreeSearchPopup>> {
        self.current_search_popup().filter(|p| p.window.widget().is_visible())
    }

    fn ensure_search_popup(&self) -> Result<Rc<TreeSearchPopup>, ToolkitError> {
        if let Some(p) = self.current_search_popup().filter(|p| !p.window.widget().is_destroyed()) { return Ok(p); }
        let parent = self.widget().containing_window().map_err(service)?;
        let env = parent.as_ref().map(|p| p.environment()).unwrap_or_else(crate::window_group::WindowEnvironment::new);
        let window = Window::with_type_environment(WindowType::Popup, &env).map_err(service)?;
        let entry = Entry::new("").map_err(service)?;
        entry.set_width_chars(TREE_SEARCH_ENTRY_WIDTH_CHARS);
        entry.widget().show().map_err(service)?;
        let container = WidgetBox::new(BoxOrientation::Horizontal, 0);
        let b = TREE_SEARCH_POPUP_BORDER as i16;
        container.widget().set_margins(crate::widget_layout::WidgetMargins { left: b, right: b, top: b, bottom: b });
        container.pack_start(OwnedWidget::new(entry.clone()), true, true, 0).map_err(service)?;
        container.widget().show().map_err(service)?;
        window.set_modal(true).map_err(service)?;
        window.set_child(Some(&OwnedWidget::new(container))).map_err(service)?;
        if let Some(p) = parent { window.set_transient_for(Some(&p)).map_err(service)?; }
        let w = self.downgrade();
        let changed = entry.editable().connect_text_changed(move |_| {
            if let Some(v) = w.upgrade() { if let Some(p) = v.visible_search_popup() { let _ = v.search_popup_changed(&p); } }
        });
        let w = self.downgrade();
        let preedit = entry.connect_preedit_changed(move |_| {
            if let Some(v) = w.upgrade() { if let Some(p) = v.visible_search_popup() { let _ = v.arm_search_timeout(&p); } }
        });
        let w = self.downgrade();
        let populate = entry.connect_populate_popup(false, move |req| {
            if req.popup.downcast_ref::<crate::menu::Menu>().is_none() { return; }
            let (Some(v), Some(p)) = (w.upgrade(), w.upgrade().and_then(|v| v.visible_search_popup())) else { return };
            if let Some(menu) = req.entry.current_popup() {
                if menu.child().is_some_and(|c| c.widget_state().shares_state_with(&req.popup.widget_state())) {
                    let _ = v.watch_search_menu(&p, &menu);
                }
            }
        });
        let w = self.downgrade();
        let activated = entry.connect_activate(move |_| {
            if let Some(v) = w.upgrade() {
                let _ = v.hide_search_popup().and_then(|_| {
                    let (path, col) = v.get_cursor()?;
                    if let Some(path) = path { if v.get_selection().path_is_selected(&path)? { v.row_activated(&path, col.as_ref())?; } }
                    Ok(())
                });
            }
        });
        let key = EventController::with_class(&entry.widget(), Rc::new(TreeSearchKeyController(self.downgrade()))).map_err(service)?;
        key.set_propagation_phase(PropagationPhase::Capture).map_err(service)?;
        let w = self.downgrade();
        let events = window.widget().connect_event(move |ev| {
            let Some(v) = w.upgrade() else { return false; };
            let Some(p) = v.visible_search_popup() else { return false; };
            v.search_popup_event(&p, &ev.event).unwrap_or(true)
        }).map_err(service)?;
        let popup = Rc::new(TreeSearchPopup {
            window, entry, changed, activated, preedit, populate, events, key,
            focus_device: RefCell::new(None), menu: RefCell::new(None),
            menu_open: Cell::new(false), popdown_disabled: Cell::new(false),
            popdown_timeout: RefCell::new(None), selected_ordinal: Cell::new(0), timeout: RefCell::new(None),
        });
        drop(self.0.search_popup.replace(Some(popup.clone())));
        Ok(popup)
    }

    fn show_search_popup_with_device(&self, keybinding: bool, device: Option<&GdkDevice>) -> Result<bool, ToolkitError> {
        if !keybinding && !self.get_enable_search() { return Ok(false); }
        if self.visible_search_popup().is_some() { return Ok(true); }
        let focused = self.widget().has_focus() || self.get_columns().iter().any(|c| c.get_visible() && c.get_button().widget().has_focus());
        if !focused || self.get_search_column() < 0 { return Ok(false); }
        let popup = self.ensure_search_popup()?;
        if keybinding { popup.entry.set_text("").map_err(service)?; }
        self.position_search_popup_default(&popup.window)?;
        popup.entry.grab_focus_without_selecting().map_err(service)?;
        *popup.focus_device.borrow_mut() = device.map(GdkDevice::downgrade);
        popup.window.widget().show().map_err(service)?;
        self.send_search_focus_change(&popup, &popup.entry.widget(), true)?;
        self.search_popup_changed(&popup)?;
        Ok(true)
    }

    fn search_keypress_after_bindings(&self, ev: &GdkEvent) -> Result<bool, ToolkitError> {
        if ev.get_event_type() != GdkEventType::KeyPress || !self.widget().has_focus()
            || !self.get_enable_search() || ev.get_keyval().is_some_and(is_search_dismiss_key)
        { return Ok(false); }
        let popup = self.ensure_search_popup()?;
        if popup.window.widget().is_visible() { return Ok(false); }
        let ctx = popup.entry.input_method().map_err(service)?;
        let _ = ctx.take_error();
        let obs = TreeSearchImObservation::new(&ctx);
        let filtered = ctx.filter_keypress(ev);
        let (committed, preedit) = (obs.committed.get(), obs.changed.get());
        drop(obs);
        if let Some(e) = ctx.take_error() { return Err(service(e)); }
        filtered.map_err(service)?;
        if !committed && !preedit { return Ok(false); }
        if !self.show_search_popup_with_device(false, ev.get_device().as_ref())? {
            popup.entry.set_text("").map_err(service)?;
            return Ok(false);
        }
        let text = popup.entry.get_text().map_err(service)?;
        if !text.is_empty() && self.get_model().is_some() { self.search(&text)?; }
        self.widget().grab_focus().map_err(service)?;
        Ok(true)
    }
}

crate::define_property_enum! {
    pub enum TreeViewProperty {
        ActivateOnSingleClick => "activate-on-single-click", HeadersVisible => "headers-visible",
        HeadersClickable => "headers-clickable", ShowExpanders => "show-expanders",
        LevelIndentation => "level-indentation", EnableSearch => "enable-search",
        SearchColumn => "search-column", Model => "model", ExpanderColumn => "expander-column",
        TooltipColumn => "tooltip-column", GridLines => "enable-grid-lines",
        EnableTreeLines => "enable-tree-lines", FixedHeightMode => "fixed-height-mode",
        UbuntuAlmostFixedHeightMode => "ubuntu-almost-fixed-height-mode",
        HoverSelection => "hover-selection", HoverExpand => "hover-expand",
        RulesHint => "rules-hint", RubberBanding => "rubber-banding", Reorderable => "reorderable",
    }
}

struct ViewState {
    model: Option<ModelBinding>, is_list: bool, columns: Vec<ColumnBinding>,
    visible: Option<Rc<Vec<(ColumnIter, TreePath)>>>, row_cache: TreeRowCache,
    expanded: Vec<ColumnIter>, cursor: Option<ColumnIter>, focus_column: Option<TreeViewColumn>,
    headers_visible: bool, activate_single: bool, show_expanders: bool, indentation: u32,
    enable_search: bool, search_column: i32, tooltip_column: i32,
    separator: Option<TreeRowSeparatorFunction>, search_equal: TreeSearchEqualFunction,
    search_equal_data: Option<Rc<dyn Any>>, search_equal_destroy: Option<TreeSearchDestroyFunction>,
    destroy_rows: Vec<(ColumnIter, Rc<TreePath>)>, expander_column: Option<TreeViewColumn>,
    allocation: Option<Rc<TreeViewAllocation>>, tree_lines: bool, fixed_height: bool, draw_keyfocus: bool,
    hadjustment: Adjustment, vadjustment: Adjustment,
}

// Single-column views can decorate a whole row while retaining native hit testing,
// scrolling, selection and keyboard handling (including nonselectable headings).
type RowPainter = dyn Fn(&CellRenderContext, &crate::widget::WidgetDrawContext,
    &ColumnModel, &ColumnIter, PixelRect, bool) -> Result<(), ToolkitError>;

#[doc(hidden)]
pub struct ViewInner {
    row_painter: std::cell::OnceCell<(u32, Box<RowPainter>)>,
    body: WidgetBox, headers: WidgetBox, rows: WidgetBox, state: RefCell<ViewState>,
    selection: TreeSelection, syncing: Cell<bool>,
    columns_changed: Signal<TreeView>, cursor_changed: Signal<TreeView>,
    row_activated: Signal<TreeRowEvent>, row_expanded: Signal<TreeRowEvent>,
    row_collapsed: Signal<TreeRowEvent>, test_expand: Signal<TreeRowEvent, bool>,
    test_collapse: Signal<TreeRowEvent, bool>, actions: Signal<TreeViewActionRequest, bool>,
    search_device: RefCell<Option<WeakGdkDevice>>, search_popup: RefCell<Option<Rc<TreeSearchPopup>>>,
    retiring: Cell<bool>, tooltip_handler: Cell<Option<HandlerId>>, search_lifecycle: Cell<Option<HandlerId>>,
    input_controller: RefCell<Option<EventController>>, header_controller: RefCell<Option<EventController>>,
    frame: RefCell<Option<TreeViewFrame>>, pending_scroll: RefCell<Option<TreePendingScroll>>,
    header_extent: Cell<u32>, vertical_origin: Cell<Option<i32>>, cursor_offset: Cell<i64>,
    vertical_binding: RefCell<Option<TreeAdjustmentBinding>>, horizontal_binding: RefCell<Option<TreeAdjustmentBinding>>,
    editor: RefCell<Option<TreeViewEditor>>, pending_editor: RefCell<Option<(ColumnIter, TreeViewColumn, Option<CellRenderer>)>>,
    header_resize: RefCell<Option<TreeHeaderResize>>, hover_timing: RefCell<Option<WeakRuntimeTimingService>>,
    column_drag: RefCell<Option<TreeColumnDrag>>, header_cursor: Cell<bool>, last_press: Cell<Option<(u32, i64, i64)>>,
    native_busy: Cell<bool>, native_windows: RefCell<Option<TreeNativeWindows>>, scroll_policies: ScrollablePolicies,
}

impl Drop for ViewInner {
    fn drop(&mut self) {
        if let Some(h) = self.tooltip_handler.take() { self.body.widget().disconnect_query_tooltip(h); }
        for c in [&mut self.header_controller, &mut self.input_controller] {
            if let Some(c) = c.get_mut().take() { let _ = c.detach(); }
        }
        if let Some(h) = self.search_lifecycle.take() { self.body.widget().disconnect_changed(h); }
        let destroyed = self.body.widget().is_destroyed();
        let st = self.state.get_mut();
        let data = st.search_equal_data.take();
        if !destroyed { retire_tree_search_data(data, st.search_equal_destroy.take()); }
    }
}

#[derive(Clone)]
pub struct TreeView(Rc<ViewInner>);
crate::impl_rc_handle!(TreeView => ViewInner);
pub type WeakTreeView = crate::handle::WeakHandle<TreeView>;

impl WidgetObject for TreeView {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { Ok(Vec::new()) }
    fn forall_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> {
        let mut children = self.0.body.forall_children()?;
        if let Some(editor) = self.get_edit_widget() { children.push(editor.object()); }
        Ok(children)
    }
    fn scrollable(&self) -> Option<&dyn Scrollable> { Some(self) }
}

impl Scrollable for TreeView {
    fn scroll_adjustment(&self, axis: WidgetLayoutAxis) -> Adjustment {
        match axis { WidgetLayoutAxis::Horizontal => self.get_hadjustment(), WidgetLayoutAxis::Vertical => self.get_vadjustment() }
    }
    fn set_scroll_adjustment(&self, axis: WidgetLayoutAxis, adj: Option<Adjustment>) -> Result<(), Box<dyn std::error::Error>> {
        match axis { WidgetLayoutAxis::Horizontal => self.set_hadjustment(adj)?, WidgetLayoutAxis::Vertical => self.set_vadjustment(adj)? }
        Ok(())
    }
    fn scroll_border(&self) -> Option<WidgetPaintPadding> {
        Some(WidgetPaintPadding { top: self.effective_header_height(), ..Default::default() })
    }
    fn scroll_policy(&self, axis: WidgetLayoutAxis) -> ViewportScrollPolicy { self.0.scroll_policies.get(axis) }
}

impl TreeView {
    pub fn get_scroll_policy(&self, axis: WidgetLayoutAxis) -> ViewportScrollPolicy { self.0.scroll_policies.get(axis) }
    pub fn set_scroll_policy(&self, axis: WidgetLayoutAxis, policy: ViewportScrollPolicy) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        self.0.scroll_policies.set(&self.widget(), axis, policy).map_err(service)
    }

    pub fn new_with_model(model: &ColumnModel) -> Result<Self, ToolkitError> {
        let view = Self::new()?;
        view.set_model(Some(model))?;
        Ok(view)
    }

    pub fn new() -> Result<Self, ToolkitError> {
        let widget_class = Rc::new(RefCell::new(Weak::new()));
        let weak_class = widget_class.clone();
        let body = WidgetBox::with_class_wrapper(BoxOrientation::Vertical, 0, move |parent| {
            Rc::new(TreeViewWidgetClass { parent, view: weak_class })
        });
        body.widget().set_constructed_type("GtkTreeView", "treeview");
        body.widget().set_has_window(true).map_err(service)?;
        let sc = body.widget().style_class();
        let no_color = || StyleValue::Object(StyleObject::new(None::<crate::gdk_values::GdkColor>));
        for (name, default) in [
            ("expander-size", StyleValue::Number(14.0)), ("horizontal-separator", StyleValue::Number(4.0)),
            ("vertical-separator", StyleValue::Number(2.0)), ("indent-expanders", StyleValue::Bool(true)),
            ("allow-rules", StyleValue::Bool(true)), ("even-row-color", no_color()), ("odd-row-color", no_color()),
            ("grid-line-width", StyleValue::Number(1.0)), ("tree-line-width", StyleValue::Number(1.0)),
            ("grid-line-pattern", StyleValue::Text("\u{1}\u{1}".to_owned())), ("tree-line-pattern", StyleValue::Text(String::new())),
        ] {
            if sc.find_style_property(name).is_none() {
                sc.install_style_property(StylePropertySpec { name: name.to_owned(), default }).map_err(service)?;
            }
        }
        body.widget().set_can_focus(true).map_err(service)?;
        body.widget().get_style_context().map_err(service)?.add_class("view").map_err(service)?;
        let (headers, rows) = (WidgetBox::new(BoxOrientation::Horizontal, 0), WidgetBox::new(BoxOrientation::Vertical, 0));
        headers.widget().set_css_node_name(Some("header")).map_err(service)?;
        headers.widget().set_visible(true).map_err(service)?;
        rows.widget().set_visible(true).map_err(service)?;
        body.pack_start(OwnedWidget::new(headers.clone()), false, true, 0).map_err(service)?;
        body.pack_start(OwnedWidget::new(rows.clone()), true, true, 0).map_err(service)?;
        let hadjustment = Adjustment::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0).map_err(service)?;
        let vadjustment = Adjustment::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0).map_err(service)?;
        let view = Self(Rc::new_cyclic(|weak| ViewInner {
            row_painter: Default::default(),
            body, headers, rows,
            state: RefCell::new(ViewState {
                model: None, is_list: false, columns: Vec::new(), visible: None, row_cache: TreeRowCache::default(),
                expanded: Vec::new(), cursor: None, focus_column: None, headers_visible: true, activate_single: false,
                show_expanders: true, indentation: 0, enable_search: true, search_column: -1, tooltip_column: -1,
                separator: None, search_equal: tree_search_equal_default, search_equal_data: None,
                search_equal_destroy: None, destroy_rows: Vec::new(), expander_column: None, allocation: None,
                tree_lines: true, fixed_height: false, draw_keyfocus: true, hadjustment, vadjustment,
            }),
            selection: TreeSelection(Rc::new(SelectionInner {
                view: WeakTreeView::from_weak(weak.clone()),
                state: RefCell::new(SelectionState { mode: ListSelectionMode::Single, selected: Vec::new(), anchor: None }),
                changed: Signal::new(), mode_changed: Signal::new(), held_changed: Cell::new(None),
            })),
            syncing: Cell::new(false), columns_changed: Signal::new(), cursor_changed: Signal::new(),
            row_activated: Signal::new(), row_expanded: Signal::new(), row_collapsed: Signal::new(),
            test_expand: Signal::new(), test_collapse: Signal::new(), actions: Signal::new(),
            search_device: RefCell::new(None), search_popup: RefCell::new(None), retiring: Cell::new(false),
            tooltip_handler: Cell::new(None), search_lifecycle: Cell::new(None),
            input_controller: RefCell::new(None), header_controller: RefCell::new(None),
            frame: RefCell::new(None), pending_scroll: RefCell::new(None), header_extent: Cell::new(INITIAL_TREE_HEADER_HEIGHT),
            vertical_origin: Cell::new(Some(0)), cursor_offset: Cell::new(0),
            vertical_binding: RefCell::new(None), horizontal_binding: RefCell::new(None),
            editor: RefCell::new(None), pending_editor: RefCell::new(None), header_resize: RefCell::new(None),
            hover_timing: RefCell::new(None), column_drag: RefCell::new(None), header_cursor: Cell::new(false),
            last_press: Cell::new(None), native_busy: Cell::new(false), native_windows: RefCell::new(None),
            scroll_policies: ScrollablePolicies::default(),
        }));
        *widget_class.borrow_mut() = Rc::downgrade(&view.0);
        view.bind_adjustment(true);
        view.bind_adjustment(false);
        let weak = view.downgrade();
        view.widget().set_owned_body_capture(move || weak.upgrade().map(OwnedWidget::new)).map_err(service)?;
        let weak = view.downgrade();
        let lifecycle = view.widget().connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) { if let Some(v) = weak.upgrade() { drop(v.0.search_popup.take()); } }
        }).map_err(service)?;
        view.0.search_lifecycle.set(Some(lifecycle));
        for (class, phase, slot) in [
            (Rc::new(TreePointerController(view.downgrade())) as Rc<dyn EventControllerClass>, None, &view.0.input_controller),
            (Rc::new(TreeHeaderResizeController(view.downgrade())), Some(PropagationPhase::Capture), &view.0.header_controller),
        ] {
            let ctrl = EventController::with_class(&view.widget(), class).map_err(service)?;
            if let Some(p) = phase { ctrl.set_propagation_phase(p).map_err(service)?; }
            else { ctrl.run_as_class_handler(ClassHandlerSlot::KeysAfterChainUp); }
            *slot.borrow_mut() = Some(ctrl);
        }
        Ok(view)
    }

    pub fn widget(&self) -> WidgetState { self.0.body.widget() }
    pub fn task_scope(&self) -> crate::concurrency::TaskScope { self.widget().task_scope() }

    pub fn stream_rows<T: Send + 'static, F: FnMut(Vec<T>) + 'static>(
        &self, context: &crate::context::MainContext, on_batch: F,
    ) -> crate::data_models::UiStream<T> {
        let (stream, _sub) = crate::data_models::UiStream::scoped(context, &self.widget().task_scope(), on_batch);
        let s = stream.clone();
        let _ = self.widget().connect_changed(move |c| { if matches!(c, WidgetChange::Destroyed) { s.close(); } });
        if self.widget().is_destroyed() { stream.close(); }
        stream
    }

    fn write_refused(&self) -> bool { self.widget().is_destroyed() }
    fn ensure_writable(&self) -> Result<(), ToolkitError> {
        if self.write_refused() { return Err(tv_err(ErrorKind::Destroyed, "tree view: destroyed")); }
        Ok(())
    }
    pub fn body(&self) -> WidgetBox { self.0.body.clone() }
    pub fn downgrade(&self) -> WeakTreeView { crate::handle::RcHandle::downgrade(self) }
    pub fn get_model(&self) -> Option<ColumnModel> { self.0.state.borrow().model.as_ref().map(|b| b.model.clone()) }
    pub fn get_selection(&self) -> TreeSelection { self.0.selection.clone() }
    pub fn has_focus(&self) -> Result<bool, ToolkitError> { Ok(self.widget().has_focus()) }
    fn invalidate(&self) { self.stop_cell_editing(true); self.0.state.borrow_mut().allocation = None; }

    fn disconnect_view_handlers(&self) {
        self.0.columns_changed.disconnect_all(); self.0.cursor_changed.disconnect_all();
        self.0.row_activated.disconnect_all(); self.0.row_expanded.disconnect_all();
        self.0.row_collapsed.disconnect_all(); self.0.test_expand.disconnect_all();
        self.0.test_collapse.disconnect_all(); self.0.actions.disconnect_all();
    }

    fn retire_view_owners(&self) {
        if self.0.retiring.replace(true) { return; }
        self.0.pending_scroll.take(); self.0.pending_editor.take();
        if let Some(mut ed) = self.0.editor.take() { ed.canceled = true; }
        loop {
            let binding = {
                let mut st = self.0.state.borrow_mut();
                if st.columns.is_empty() { break; }
                let b = st.columns.remove(0);
                if st.focus_column.as_ref().is_some_and(|c| Self::same_column(c, &b.column)) { st.focus_column = None; }
                if st.expander_column.as_ref().is_some_and(|c| Self::same_column(c, &b.column)) { st.expander_column = None; }
                b
            };
            binding.column.bind_tree_view(None);
            let _ = self.0.headers.remove(binding.admission);
            let _ = binding.column.bind_sort_model(None);
            drop(binding);
            self.emit_columns_changed();
        }
        let retired_vis = {
            let mut st = self.0.state.borrow_mut();
            st.expanded.clear(); st.cursor = None; st.allocation = None; st.destroy_rows.clear(); st.visible.take()
        };
        drop(retired_vis);
        self.0.frame.take(); self.0.header_resize.take();
        { let mut sel = self.0.selection.0.state.borrow_mut(); sel.selected.clear(); sel.anchor = None; }
        self.0.search_popup.take();
        let sep = self.0.state.borrow_mut().separator.take(); drop(sep);
        let (data, destroy) = { let mut st = self.0.state.borrow_mut(); (st.search_equal_data.take(), st.search_equal_destroy) };
        if data.is_some() { retire_tree_search_data(data, destroy); }
        let model = self.0.state.borrow_mut().model.take();
        if model.is_some() {
            drop(model);
            self.0.state.borrow_mut().search_column = -1;
            self.notify_property(TreeViewProperty::Model);
        }
    }

    pub fn set_model(&self, model: Option<&ColumnModel>) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        let cur = self.get_model();
        if match (&cur, model) { (None, None) => true, (Some(a), Some(b)) => a.same_model(b), _ => false } { return Ok(()); }
        let had = cur.is_some();
        self.invalidate(); self.invalidate_row_cache();
        self.0.pending_scroll.take();
        if had { self.0.vertical_origin.set(Some(0)); }
        let retired = {
            let mut st = self.0.state.borrow_mut();
            st.expanded.clear(); st.destroy_rows.clear(); st.cursor = None;
            if had { st.search_column = -1; }
            st.model.take()
        };
        drop(retired);
        self.get_selection().commit_selected(Vec::new());
        if had { self.emit_cursor_changed(); }
        if let Some(model) = model {
            let mut binding = ModelBinding { model: model.clone(), handlers: Vec::new() };
            for kind in MODEL_SIGNALS {
                let w = self.downgrade();
                binding.handlers.push((kind, model.connect(kind, move |ev| { if let Some(v) = w.upgrade() { let _ = v.model_changed(ev); } })));
            }
            {
                let mut st = self.0.state.borrow_mut();
                st.model = Some(binding);
                st.is_list = model.get_flags() & COLUMN_MODEL_LIST_ONLY != 0;
            }
            if self.get_search_column() == -1 {
                for i in 0..model.get_n_columns() {
                    let ty = model.get_column_type(i).map_err(service)?;
                    if model.can_transform_to_string(&ty) { self.0.state.borrow_mut().search_column = i as i32; break; }
                }
            }
        }
        for col in self.get_columns() { col.bind_sort_model(model).map_err(service)?; }
        self.synchronize()?;
        self.notify_property(TreeViewProperty::Model);
        self.get_selection().emit_changed()?;
        Ok(())
    }

    fn model_changed(&self, event: &ColumnModelEvent) -> Result<(), ToolkitError> {
        let successor = self.deleted_cursor_successor(event)?;
        if let Some(model) = self.get_model() {
            let rows = self.0.state.borrow().destroy_rows.clone();
            let mut retained = Vec::with_capacity(rows.len());
            for (iter, _) in rows {
                if model.iter_is_valid(&iter) {
                    retained.push((iter, Rc::new(model.get_path(&iter).map_err(service)?)));
                }
            }
            self.0.state.borrow_mut().destroy_rows = retained;
        }
        self.invalidate();
        self.invalidate_rows_for(event);
        if matches!(event.kind, ColumnSignalKind::RowDeleted | ColumnSignalKind::RowHasChildToggled) {
            if let Some(model) = self.get_model() {
                let kept = self.0.state.borrow().expanded.iter().copied()
                    .filter(|i| model.iter_is_valid(i) && model.iter_has_child(i).unwrap_or(false))
                    .collect();
                self.0.state.borrow_mut().expanded = kept;
            }
        }
        for col in self.get_columns() {
            if col.get_sizing() != TreeColumnSizing::GrowOnly { col.get_cell_area().reset_contexts(); }
        }
        let sel = self.get_selection();
        if successor.is_some() { sel.0.held_changed.set(Some(false)); }
        let synced = self.synchronize();
        let held = sel.0.held_changed.take() == Some(true);
        synced?;
        if let Some(row) = successor { self.replace_cursor(row)?; }
        if held { sel.emit_changed()?; }
        Ok(())
    }

    fn deleted_cursor_successor(&self, event: &ColumnModelEvent) -> Result<Option<Option<ColumnIter>>, ToolkitError> {
        let model = self.get_model().ok_or_else(no_model)?;
        let (cursor, rows) = { let s = self.0.state.borrow(); (s.cursor, s.destroy_rows.clone()) };
        let Some(cursor) = cursor.filter(|c| event.kind == ColumnSignalKind::RowDeleted && !model.iter_is_valid(c))
        else { return Ok(None); };
        let Some(idx) = rows.iter().position(|(i, _)| *i == cursor) else { return Ok(Some(None)); };
        let depth = rows[idx].1.depth();
        let live = |i: &ColumnIter| model.iter_is_valid(i);
        let next = rows[idx + 1..].iter().find(|(i, _)| live(i));
        let prev = || rows[..idx].iter().rev().find(|(i, p)| p.depth() <= depth && live(i));
        Ok(Some(next.or_else(prev).map(|(i, _)| *i)))
    }

    fn focus_to_cursor(&self) -> Result<(), ToolkitError> {
        let Some(model) = self.get_model() else { return Ok(()); };
        let rows = self.visible_rows()?;
        if rows.is_empty() || !self.widget().get_realized() { return Ok(()); }
        if self.get_cursor()?.0.is_none() {
            let target = match self.get_selection().get_selected_rows()?.1.into_iter().next() {
                Some(path) => self.resolve(&path).ok().map(|(_, iter)| iter),
                None => rows.iter().map(|(i, _)| *i).find(|i| !self.is_separator(&model, i)),
            };
            if let Some(iter) = target {
                if self.get_selection().get_mode() == ListSelectionMode::Multiple {
                    self.0.state.borrow_mut().cursor = Some(iter);
                    self.widget().queue_draw().map_err(service)?;
                    self.emit_cursor_changed();
                } else { self.replace_cursor(Some(iter))?; }
            }
        }
        if self.get_cursor()?.0.is_some() {
            let first = self.get_columns().into_iter().find(TreeViewColumn::get_visible);
            let entered = {
                let mut s = self.0.state.borrow_mut();
                s.draw_keyfocus = true;
                let e = s.focus_column.is_none();
                if e { s.focus_column = first.clone(); }
                e.then_some(first).flatten()
            };
            if let Some(col) = entered {
                let area = col.get_cell_area();
                if area.get_focus_cell().is_none() {
                    let dir = if self.widget().direction() == WidgetLayoutDirection::RightToLeft {
                        CellFocusDirection::Left
                    } else { CellFocusDirection::Right };
                    area.focus(dir).map_err(service)?;
                }
            }
        }
        Ok(())
    }

    fn replace_cursor(&self, row: Option<ColumnIter>) -> Result<(), ToolkitError> {
        let model = self.get_model().ok_or_else(no_model)?;
        let row = row.filter(|i| model.iter_is_valid(i) && !self.is_separator(&model, i));
        self.0.state.borrow_mut().cursor = row;
        if let Some(iter) = row {
            self.get_selection().select_cursor_node(self, &model, &iter, false, false)?;
        }
        self.widget().queue_draw().map_err(service)?;
        self.emit_cursor_changed();
        Ok(())
    }

    fn all_rows(model: &ColumnModel) -> Result<Vec<(ColumnIter, TreePath)>, ToolkitError> {
        let mut rows = Vec::new();
        model.foreach(|_, path, iter| { rows.push((*iter, path.clone())); false }).map_err(service)?;
        Ok(rows)
    }

    pub fn visible_rows(&self) -> Result<Vec<(ColumnIter, TreePath)>, ToolkitError> {
        Ok(self.shared_visible_rows()?.as_ref().clone())
    }

    fn shared_visible_rows(&self) -> Result<Rc<Vec<(ColumnIter, TreePath)>>, ToolkitError> {
        if let Some(rows) = self.0.state.borrow().visible.clone() { return Ok(rows); }
        let mut rows = Vec::new();
        if let Some(model) = self.get_model() {
            let expanded: BTreeSet<ColumnIter> = self.0.state.borrow().expanded.iter().copied().collect();
            Self::collect_visible(&model, None, &expanded, &mut Vec::new(), &mut rows)?;
        }
        let rows = Rc::new(rows);
        self.0.state.borrow_mut().visible = Some(rows.clone());
        Ok(rows)
    }

    fn collect_visible(
        model: &ColumnModel, parent: Option<&ColumnIter>, expanded: &BTreeSet<ColumnIter>,
        indices: &mut Vec<i32>, rows: &mut Vec<(ColumnIter, TreePath)>,
    ) -> Result<(), ToolkitError> {
        let mut child = ColumnIter::invalid();
        if !model.iter_children(&mut child, parent).map_err(service)? { return Ok(()); }
        let mut idx = 0_i32;
        loop {
            indices.push(idx);
            rows.push((child, TreePath::from_indices(indices).map_err(service)?));
            if expanded.contains(&child) { Self::collect_visible(model, Some(&child), expanded, indices, rows)?; }
            indices.pop();
            idx += 1;
            if !model.iter_next(&mut child).map_err(service)? { return Ok(()); }
        }
    }

    fn resolve(&self, path: &TreePath) -> Result<(ColumnModel, ColumnIter), ToolkitError> {
        let model = self.get_model().ok_or_else(no_model)?;
        let mut iter = ColumnIter::invalid();
        if !model.get_iter(&mut iter, path).map_err(service)?
            || model.get_path(&iter).map_err(service)? != *path
        { return Err(tv_err(ErrorKind::Io, "tree view: invalid path")); }
        Ok((model, iter))
    }

    fn is_separator(&self, model: &ColumnModel, iter: &ColumnIter) -> bool {
        self.0.state.borrow().separator.clone().is_some_and(|f| f(model, iter))
    }

    pub fn synchronize(&self) -> Result<(), ToolkitError> {
        if self.0.syncing.replace(true) { return Ok(()); }
        let res = self.rebuild_rows();
        self.0.syncing.set(false);
        res
    }

    fn rebuild_rows(&self) -> Result<(), ToolkitError> {
        self.stop_cell_editing(true);
        if let Some(model) = self.get_model() {
            let mut s = self.0.state.borrow_mut();
            s.expanded.retain(|i| model.iter_is_valid(i));
            if s.cursor.is_some_and(|i| !model.iter_is_valid(&i)) { s.cursor = None; }
        }
        self.0.state.borrow_mut().visible = None;
        let visible = self.shared_visible_rows()?;
        self.0.state.borrow_mut().destroy_rows = visible.iter().map(|(i, p)| (*i, Rc::new(p.clone()))).collect();
        self.get_selection().reconcile(&visible)?;
        self.widget().queue_resize_and_draw().map_err(service)
    }

    pub fn get_columns(&self) -> Vec<TreeViewColumn> {
        self.0.state.borrow().columns.iter().map(|b| b.column.clone()).collect()
    }
    pub fn get_n_columns(&self) -> usize { self.0.state.borrow().columns.len() }
    pub fn same_column(a: &TreeViewColumn, b: &TreeViewColumn) -> bool {
        a.header().widget().shares_state_with(&b.header().widget())
    }
    fn column_index(&self, col: &TreeViewColumn) -> Option<usize> {
        self.0.state.borrow().columns.iter().position(|b| Self::same_column(&b.column, col))
    }
    fn owns_column(&self, col: &TreeViewColumn) -> bool { self.column_index(col).is_some() }

    pub fn append_column(&self, col: &TreeViewColumn) -> Result<usize, ToolkitError> {
        self.insert_column(col, -1)
    }

    pub fn insert_column(&self, col: &TreeViewColumn, position: i32) -> Result<usize, ToolkitError> {
        self.ensure_writable()?;
        if self.get_fixed_height_mode() && col.get_sizing() != TreeColumnSizing::Fixed { return Err(invalid()); }
        if col.header().widget().has_container_parent() || self.owns_column(col) {
            return Err(tv_err(ErrorKind::AlreadyAttached, "tree view: already attached"));
        }
        self.invalidate();
        col.bind_sort_model(self.get_model().as_ref()).map_err(service)?;
        let admission = self.0.headers.pack_start(OwnedWidget::new(col.header()), col.get_expand(), true, 0).map_err(service)?;
        let weak = self.downgrade();
        let changed = col.connect_changed(move |prop| {
            if matches!(prop, TreeColumnProperty::Width | TreeColumnProperty::XOffset) { return; }
            if let Some(view) = weak.upgrade() { view.invalidate(); let _ = view.synchronize(); }
        });
        let index = usize::try_from(position).map_or(self.get_n_columns(), |p| p.min(self.get_n_columns()));
        self.0.state.borrow_mut().columns.insert(index, ColumnBinding { column: col.clone(), admission, changed });
        col.bind_tree_view(Some(self));
        self.0.headers.reorder_child(admission, index as i32).map_err(service)?;
        self.synchronize()?;
        self.emit_columns_changed();
        Ok(self.get_n_columns())
    }

    pub fn remove_column(&self, col: &TreeViewColumn) -> Result<usize, ToolkitError> {
        self.ensure_writable()?;
        let index = self.column_index(col).ok_or_else(foreign)?;
        self.invalidate();
        let retired = self.0.state.borrow_mut().columns.remove(index);
        col.bind_tree_view(None);
        self.0.headers.remove(retired.admission).map_err(service)?;
        col.bind_sort_model(None).map_err(service)?;
        drop(retired);
        {
            let mut s = self.0.state.borrow_mut();
            let same = |o: &Option<TreeViewColumn>| o.as_ref().is_some_and(|o| Self::same_column(o, col));
            if same(&s.focus_column) { s.focus_column = None; }
            if same(&s.expander_column) { s.expander_column = None; }
        }
        self.synchronize()?;
        self.emit_columns_changed();
        Ok(self.get_n_columns())
    }

    fn move_column_after(&self, col: &TreeViewColumn, base: Option<&TreeViewColumn>) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        let from = self.column_index(col).ok_or_else(foreign)?;
        if base.is_some_and(|b| Self::same_column(b, col)) { return Ok(()); }
        let to = match base { Some(b) => self.column_index(b).ok_or_else(foreign)? + 1, None => 0 };
        if to == from { return Ok(()); }
        self.invalidate();
        let (id, idx) = {
            let mut s = self.0.state.borrow_mut();
            let item = s.columns.remove(from);
            let id = item.admission;
            let idx = if from < to { to - 1 } else { to };
            s.columns.insert(idx, item);
            (id, idx)
        };
        self.0.headers.reorder_child(id, idx as i32).map_err(service)?;
        self.synchronize()?;
        self.emit_columns_changed();
        Ok(())
    }

    fn emit_columns_changed(&self) { self.0.columns_changed.emit(self); }
    fn emit_cursor_changed(&self) { self.0.cursor_changed.emit(self); }

    fn row_event(&self, path: &TreePath, col: Option<&TreeViewColumn>) -> Result<TreeRowEvent, ToolkitError> {
        if col.is_some_and(|c| !self.owns_column(c)) { return Err(foreign()); }
        let (model, iter) = self.resolve(path)?;
        Ok(TreeRowEvent { model, iter, path: path.clone(), column: col.cloned() })
    }

    pub fn row_expanded(&self, path: &TreePath) -> Result<bool, ToolkitError> {
        let (_, iter) = self.resolve(path)?;
        Ok(self.0.state.borrow().expanded.contains(&iter))
    }

    fn ancestors_expanded(&self, path: &TreePath) -> Result<bool, ToolkitError> {
        let mut anc = path.clone();
        while anc.up() && anc.depth() != 0 {
            if !self.row_expanded(&anc)? { return Ok(false); }
        }
        Ok(true)
    }

    fn change_expansion(&self, path: &TreePath, expand: bool) -> Result<bool, ToolkitError> {
        let event = self.row_event(path, None)?;
        if !event.model.iter_has_child(&event.iter).map_err(service)?
            || self.row_expanded(path)? == expand
            || !self.ancestors_expanded(path)?
        { return Ok(false); }
        let veto = if expand { self.0.test_expand.emit_handled(&event) } else { self.0.test_collapse.emit_handled(&event) }.is_some();
        if veto || self.write_refused() { return Ok(false); }
        let hidden_cursor = !expand && self.get_cursor()?.0.is_some_and(|c| path.is_ancestor(&c));
        self.invalidate();
        self.invalidate_row(&event.iter);
        {
            let mut s = self.0.state.borrow_mut();
            if expand { s.expanded.push(event.iter); } else {
                let model = &event.model;
                s.expanded.retain(|i| *i != event.iter && !model.get_path(i).is_ok_and(|o| path.is_ancestor(&o)));
            }
        }
        self.synchronize()?;
        if hidden_cursor { self.replace_cursor(Some(event.iter))?; }
        if expand { self.0.row_expanded.emit(&event); } else { self.0.row_collapsed.emit(&event); }
        Ok(true)
    }

    pub fn expand_row(&self, path: &TreePath, open_all: bool) -> Result<bool, ToolkitError> {
        self.ensure_writable()?;
        let changed = self.change_expansion(path, true)?;
        if open_all {
            let (model, _) = self.resolve(path)?;
            for (_, desc) in Self::all_rows(&model)? {
                if path.is_ancestor(&desc) { self.change_expansion(&desc, true)?; }
            }
        }
        Ok(changed)
    }

    pub fn collapse_row(&self, path: &TreePath) -> Result<bool, ToolkitError> {
        self.ensure_writable()?;
        self.change_expansion(path, false)
    }

    fn expand_ancestors(&self, path: &TreePath) -> Result<(), ToolkitError> {
        let (mut ancs, mut cur) = (Vec::new(), path.clone());
        while cur.up() { if cur.depth() != 0 { ancs.push(cur.clone()); } }
        for anc in ancs.into_iter().rev() { self.expand_row(&anc, false)?; }
        Ok(())
    }

    pub fn row_activated(&self, path: &TreePath, col: Option<&TreeViewColumn>) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        let (model, iter) = self.resolve(path)?;
        let event = TreeRowEvent { model, iter, path: path.clone(), column: col.cloned() };
        if !self.is_separator(&event.model, &event.iter) {
            let sig = &self.0.row_activated;
            sig.emit_in(&event, &sig.phase_ids(false), |_, ()| false, || false);
            sig.emit_in(&event, &sig.phase_ids(true), |_, ()| false, || false);
        }
        Ok(())
    }

    pub fn get_cursor(&self) -> Result<(Option<TreePath>, Option<TreeViewColumn>), ToolkitError> {
        let s = self.0.state.borrow();
        let path = match (&s.model, s.cursor) {
            (Some(b), Some(i)) if b.model.iter_is_valid(&i) => Some(b.model.get_path(&i).map_err(service)?),
            _ => None,
        };
        Ok((path, s.focus_column.clone()))
    }

    pub fn set_cursor(&self, path: &TreePath, col: Option<&TreeViewColumn>, start_editing: bool) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        let event = match self.row_event(path, col) {
            Ok(e) => e,
            Err(ref e) if e.has_tag("tree view: no model") => return Ok(()),
            Err(ref e) if e.has_tag("tree view: invalid path") => {
                self.stop_cell_editing(true);
                self.0.state.borrow_mut().cursor = None;
                self.emit_cursor_changed();
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        let valid = self.ancestors_expanded(path)? && !self.is_separator(&event.model, &event.iter);
        if !valid { self.stop_cell_editing(true); } else { self.invalidate(); }
        {
            let mut s = self.0.state.borrow_mut();
            s.cursor = valid.then_some(event.iter);
            if let Some(c) = col.filter(|c| c.get_visible()) { s.focus_column = Some(c.clone()); }
        }
        if !valid { self.emit_cursor_changed(); return Ok(()); }
        self.get_selection().select_cursor_node(self, &event.model, &event.iter, false, false)?;
        self.emit_cursor_changed();
        if start_editing && col.is_some_and(TreeViewColumn::get_visible) {
            self.request_cell_editing(path, col, None)?;
        }
        Ok(())
    }

    fn request_cell_editing(
        &self, path: &TreePath, col: Option<&TreeViewColumn>, renderer: Option<&CellRenderer>,
    ) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        let (_, iter) = self.resolve(path)?;
        let col = col.cloned().or_else(|| self.0.state.borrow().focus_column.clone())
            .or_else(|| self.get_columns().into_iter().find(TreeViewColumn::get_visible))
            .ok_or_else(foreign)?;
        if !self.owns_column(&col) { return Err(foreign()); }
        if renderer.is_some_and(|r| !col.layout().get_cells().iter().any(|c| c.id() == r.id())) {
            return Err(invalid());
        }
        self.stop_cell_editing(true);
        *self.0.pending_editor.borrow_mut() = Some((iter, col, renderer.cloned()));
        let frame = self.0.frame.borrow().clone();
        if let Some(frame) = frame {
            if self.allocation().is_err() { self.layout_frame(&frame)?; } else { self.start_pending_editor()?; }
        }
        Ok(())
    }

    pub fn get_edit_widget(&self) -> Option<CellEditable> {
        self.0.editor.borrow().as_ref().map(|e| e.editor.clone())
    }
    pub fn has_pending_cell_editing(&self) -> bool { self.0.pending_editor.borrow().is_some() }
    fn stop_cell_editing(&self, canceled: bool) { self.finish_cell_editing(canceled, !canceled); }

    fn finish_cell_editing(&self, canceled: bool, complete: bool) {
        self.0.pending_editor.take();
        if let Some(mut ed) = self.0.editor.take() {
            let focused = ed.editor.entry().widget().is_focus();
            ed.canceled = canceled;
            ed.editor.set_editing_canceled(canceled);
            if complete { ed.editor.editing_done(); }
            drop(ed);
            if focused && !self.widget().is_destroyed() { let _ = self.widget().grab_focus(); }
        }
    }

    fn start_pending_editor(&self) -> Result<(), ToolkitError> {
        let Some((iter, col, requested)) = self.0.pending_editor.take() else { return Ok(()); };
        let model = self.get_model().ok_or_else(no_model)?;
        if !model.iter_is_valid(&iter) { return Ok(()); }
        let path = model.get_path(&iter).map_err(service)?;
        let alloc = self.allocation()?;
        if !alloc.cells.iter().any(|c| c.iter == iter && Self::same_column(&c.column, &col)) { return Ok(()); }
        let frame = self.0.frame.borrow().clone().ok_or_else(no_alloc)?;
        self.set_column_cell_data(&col, &model, &iter)?;
        let editable = |r: &CellRenderer| r.snapshot().mode == CellRendererMode::Editable;
        let renderer = requested.or_else(|| {
            col.layout().get_cells().into_iter().find(|r| r.get_visible() && r.get_sensitive() && editable(r))
        });
        let Some(renderer) = renderer.filter(|r| editable(r)) else { return Ok(()); };
        let activation = CellActivation {
            event: None,
            path: path.to_path_string().unwrap_or_default(),
            background_area: rect_from_gdk(self.get_background_area(Some(&path), Some(&col))?)?,
            cell_area: rect_from_gdk(self.get_cell_area(Some(&path), Some(&col))?)?,
            flags: CellRendererFlags::FOCUSED,
        };
        let Some(editor) = renderer.start_editing(&frame.context, &activation).map_err(service)? else { return Ok(()); };
        let widget = editor.widget();
        if let Ok(wins) = self.native_window_set() {
            widget.set_parent_window(Some(wins[TREE_NATIVE_BIN].clone())).map_err(service)?;
        }
        widget.set_visible(true).map_err(service)?;
        widget.set_parent(&self.widget()).map_err(service)?;
        let weak = self.downgrade();
        let done = editor.connect_editing_done(move |e| {
            if let Some(v) = weak.upgrade() { v.finish_cell_editing(e.editing_canceled(), false); }
        });
        let weak = self.downgrade();
        let removed = editor.connect_remove_widget(move |_| {
            if let Some(v) = weak.upgrade() { v.finish_cell_editing(true, false); }
        });
        let _retired = self.0.editor.replace(Some(TreeViewEditor {
            iter, column: col, renderer, editor: editor.clone(), done, removed, canceled: true,
        }));
        self.allocate_editor()?;
        editor.start_editing().map_err(service)?;
        editor.entry().widget().grab_focus().map_err(service)?;
        self.0.state.borrow_mut().draw_keyfocus = true;
        self.widget().queue_draw().map_err(service)
    }

    pub fn click_row(&self, path: &TreePath, col: Option<&TreeViewColumn>, clicks: u32) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        self.widget().ensure_interactive().map_err(service)?;
        self.set_cursor(path, col, false)?;
        self.0.state.borrow_mut().draw_keyfocus = false;
        self.widget().queue_draw().map_err(service)?;
        if self.get_activate_on_single_click() || clicks >= 2 { self.row_activated(path, col)?; }
        Ok(())
    }

    fn press_row(&self, press: TreeRowPress) -> Result<bool, ToolkitError> {
        let TreeRowPress { x, y, state, time, double } = press;
        let Some(model) = self.get_model() else { return Ok(false); };
        self.ensure_layout()?;
        if self.allocation().is_err() { return Ok(false); }
        let (bin_x, bin_y) = self.convert_widget_to_bin_window_coords(x, y)?;
        if bin_y < 0 { return Ok(false); }
        let Some((path, col, _, _)) = self.get_path_at_pos(bin_x, bin_y)?
            .filter(|(p, _, _, _)| self.resolve(p).is_ok_and(|(_, i)| !self.is_separator(&model, &i)))
        else { self.widget().grab_focus().map_err(service)?; return Ok(true); };
        let (_, iter) = self.resolve(&path)?;
        self.0.state.borrow_mut().focus_column = Some(col.clone());
        if double { return Ok(true); }
        if model.iter_has_child(&iter).map_err(service)? && self.expander_hit(&path, &col, bin_x)? {
            self.0.last_press.set(None);
            if self.row_expanded(&path)? { self.collapse_row(&path)?; } else { self.expand_row(&path, false)?; }
            return Ok(true);
        }
        let mods = state & TREE_BINDING_MODIFIERS;
        let renderer = self.cell_at_position(&path, &col, bin_x)?;
        if let Some(r) = &renderer { col.focus_cell(r).map_err(service)?; }
        if mods == 0 && self.press_cell(&path, &col, renderer.as_ref())? { return Ok(true); }
        self.stop_cell_editing(false);
        self.0.state.borrow_mut().cursor = Some(iter);
        let sel = self.get_selection();
        if mods & ACCEL_CONTROL != 0 {
            self.emit_cursor_changed();
            sel.select_cursor_node(self, &model, &iter, false, true)?;
        } else if mods & ACCEL_SHIFT != 0 {
            self.emit_cursor_changed();
            sel.select_cursor_node(self, &model, &iter, true, false)?;
        } else {
            sel.select_cursor_node(self, &model, &iter, false, false)?;
            self.emit_cursor_changed();
        }
        self.0.state.borrow_mut().draw_keyfocus = false;
        self.widget().queue_draw().map_err(service)?;
        if self.second_press(time, bin_x, bin_y) {
            if !self.get_activate_on_single_click() { self.row_activated(&path, Some(&col))?; }
            return Ok(true);
        }
        self.widget().grab_focus().map_err(service)?;
        Ok(true)
    }

    fn second_press(&self, time: u32, x: i64, y: i64) -> bool {
        let setting = |name, def: u32| u32::try_from(self.widget().setting_integer(name, i64::from(def))).unwrap_or(def);
        let limit = setting("gtk-double-click-time", crate::settings::DEFAULT_DOUBLE_CLICK_MILLISECONDS);
        let dist = i64::from(setting("gtk-double-click-distance", crate::settings::DEFAULT_DOUBLE_CLICK_DISTANCE));
        let matched = self.0.last_press.get().is_some_and(|(lt, lx, ly)| {
            time.wrapping_sub(lt) < limit && (x - lx).abs() <= dist && (y - ly).abs() <= dist
        });
        self.0.last_press.set(if matched { None } else { Some((time, x, y)) });
        matched
    }

    fn cell_at_position(&self, path: &TreePath, col: &TreeViewColumn, bin_x: i64) -> Result<Option<CellRenderer>, ToolkitError> {
        let Some(frame) = self.0.frame.borrow().clone() else { return Ok(None); };
        let (model, iter) = self.resolve(path)?;
        self.set_column_cell_data(col, &model, &iter)?;
        let area = self.get_cell_area(Some(path), Some(col))?;
        col.allocate(&frame.context, rect_from_gdk(area)?).map_err(service)?;
        for r in col.layout().get_cells() {
            if !r.get_visible() { continue; }
            if let Some((off, w)) = col.cell_get_position(&r).map_err(service)? {
                let start = i64::from(area.x) + i64::from(off);
                if (start..start + i64::from(w)).contains(&bin_x) { return Ok(Some(r)); }
            }
        }
        Ok(None)
    }

    fn press_cell(&self, path: &TreePath, col: &TreeViewColumn, renderer: Option<&CellRenderer>) -> Result<bool, ToolkitError> {
        let Some(r) = renderer.filter(|r| r.get_sensitive()) else { return Ok(false); };
        let (_, iter) = self.resolve(path)?;
        let anchor = self.get_selection().0.state.borrow().anchor == Some(iter);
        if !anchor && col.layout().get_cells().iter().any(|c| c.snapshot().mode == CellRendererMode::Editable) {
            return Ok(false);
        }
        match r.snapshot().mode {
            CellRendererMode::Activatable => { self.activate_cell(path, col, r)?; Ok(false) }
            CellRendererMode::Editable => {
                self.request_cell_editing(path, Some(col), Some(r))?;
                Ok(self.get_edit_widget().is_some())
            }
            CellRendererMode::Inert => Ok(false),
        }
    }

    pub fn dispatch_action(&self, action: TreeViewAction, arguments: TreeViewActionArguments) -> Result<bool, ToolkitError> {
        self.ensure_writable()?;
        let req = TreeViewActionRequest { view: self.clone(), action, arguments };
        self.0.actions.emit_all(&req);
        self.default_action(&req)
    }

    pub fn default_action(&self, req: &TreeViewActionRequest) -> Result<bool, ToolkitError> {
        let args = &req.arguments;
        let sel = self.get_selection();
        match req.action {
            TreeViewAction::SelectAll | TreeViewAction::UnselectAll => {
                if !self.has_focus()? || sel.get_mode() != ListSelectionMode::Multiple { return Ok(false); }
                if req.action == TreeViewAction::SelectAll { sel.select_all()?; } else { sel.unselect_all()?; }
                Ok(true)
            }
            TreeViewAction::SelectCursorRow => self.real_select_cursor_row(args),
            TreeViewAction::ToggleCursorRow => self.real_toggle_cursor_row(),
            TreeViewAction::SelectCursorParent => self.real_select_cursor_parent(args),
            TreeViewAction::ExpandCollapseCursorRow => self.real_expand_collapse_cursor_row(args),
            TreeViewAction::MoveCursor => self.real_move_cursor(args),
            TreeViewAction::StartInteractiveSearch => self.show_search_popup(),
        }
    }

    fn cursor_row(&self, rows: &[(ColumnIter, TreePath)]) -> Option<(usize, ColumnIter, TreePath)> {
        let cursor = self.0.state.borrow().cursor?;
        rows.iter().position(|(i, _)| *i == cursor).map(|idx| (idx, rows[idx].0, rows[idx].1.clone()))
    }

    fn first_focusable(&self, model: &ColumnModel, rows: &[(ColumnIter, TreePath)], start: usize, fwd: bool) -> Option<usize> {
        let mut idx = start;
        loop {
            let (iter, _) = rows.get(idx)?;
            if !self.is_separator(model, iter) { return Some(idx); }
            idx = if fwd { idx + 1 } else { idx.checked_sub(1)? };
        }
    }

    fn move_cursor_to(
        &self, row: Option<&(ColumnIter, TreePath)>, select: bool, clamp: bool, args: &TreeViewActionArguments,
    ) -> Result<(), ToolkitError> {
        let model = self.get_model().ok_or_else(no_model)?;
        let row = row.filter(|(i, _)| !self.is_separator(&model, i));
        self.0.state.borrow_mut().cursor = row.map(|(i, _)| *i);
        if let Some((iter, path)) = row {
            if select && !args.modify_selection {
                self.get_selection().select_cursor_node(self, &model, iter, args.extend_selection, false)?;
            }
            if self.0.state.borrow().cursor != Some(*iter) || !model.iter_is_valid(iter) { return Ok(()); }
            if clamp { self.clamp_row_visible(path)?; }
        }
        self.widget().queue_draw().map_err(service)?;
        self.emit_cursor_changed();
        Ok(())
    }

    fn clamp_row_visible(&self, path: &TreePath) -> Result<(), ToolkitError> {
        if self.widget().get_realized() { self.scroll_to_cell(Some(path), None, None)?; }
        Ok(())
    }

    fn focus_class(&self, dir: WidgetFocusDirection) -> Result<bool, ToolkitError> {
        use WidgetFocusDirection as D;
        let w = self.widget();
        if !w.is_effectively_sensitive() || !w.can_focus() { return Ok(false); }
        let hdr_focused = w.get_focus_child().is_some();
        self.stop_cell_editing(false);
        if hdr_focused {
            return match dir {
                D::Left | D::Right => { self.header_focus(dir, true)?; Ok(true) }
                D::TabBackward | D::Up => Ok(false),
                D::TabForward | D::Down => { w.grab_focus().map_err(service)?; Ok(true) }
            };
        }
        if !w.has_focus() { w.grab_focus().map_err(service)?; return Ok(true); }
        match dir {
            D::TabBackward => self.header_focus(dir, false),
            D::TabForward => Ok(false),
            _ => { w.grab_focus().map_err(service)?; Ok(true) }
        }
    }

    fn header_focus(&self, dir: WidgetFocusDirection, clamp: bool) -> Result<bool, ToolkitError> {
        use WidgetFocusDirection as D;
        if !self.get_headers_visible() { return Ok(false); }
        let w = self.widget();
        let cols = self.get_columns();
        let btn = |c: &TreeViewColumn| c.get_button().widget().clone();
        let focus = w.containing_window().map_err(service)?.and_then(|win| win.get_focus()).map(|f| f.widget_state());
        let mut child = focus.and_then(|f| cols.iter().map(btn).find(|h| h.shares_state_with(&f) || f.is_ancestor(h).unwrap_or(false)));
        let focusable = |c: &TreeViewColumn| btn(c).can_focus() && c.get_visible() && (c.get_clickable() || c.get_reorderable());
        let Some(first) = cols.iter().position(focusable) else { return Ok(false); };
        let last = cols.iter().rposition(focusable).unwrap_or(first);
        let focus_col = self.0.state.borrow().focus_column.clone();
        let rtl = w.direction() == WidgetLayoutDirection::RightToLeft;
        let grab = |t: &WidgetState| t.grab_focus().map_err(service);
        match (dir, &child) {
            (D::TabBackward | D::TabForward | D::Up | D::Down, Some(_)) => return Ok(false),
            (D::TabBackward | D::TabForward | D::Up | D::Down, None) => {
                let t = focus_col.as_ref().map(btn).filter(WidgetState::can_focus).unwrap_or_else(|| btn(&cols[first]));
                grab(&t)?;
                child = Some(t);
            }
            (_, None) => {
                let t = match (&focus_col, dir) {
                    (Some(c), _) => btn(c),
                    (None, D::Left) => btn(&cols[last]),
                    (None, _) => btn(&cols[first]),
                };
                grab(&t)?;
                child = Some(t);
            }
            (_, Some(cur)) => {
                let cur = cur.clone();
                if !cur.child_focus(dir).map_err(service)? {
                    let idx = cols.iter().position(|c| btn(c).shares_state_with(&cur));
                    let fwd = dir == if rtl { D::Left } else { D::Right };
                    match idx {
                        Some(i) if (i == first && !fwd) || (i == last && fwd) => self.error_bell(),
                        Some(i) => {
                            let ok = |c: &&TreeViewColumn| c.get_visible() && btn(c).can_focus();
                            let next = if fwd { cols[i + 1..].iter().find(ok) } else { cols[..i].iter().rev().find(ok) };
                            if let Some(c) = next { let t = btn(c); grab(&t)?; child = Some(t); }
                        }
                        None => {}
                    }
                }
            }
        }
        let Some(child) = child else { return Ok(false); };
        if let Some(c) = cols.iter().find(|c| btn(c).shares_state_with(&child)) {
            self.0.state.borrow_mut().focus_column = Some(c.clone());
        }
        if clamp {
            let fc = self.0.state.borrow().focus_column.clone();
            self.clamp_column_visible(fc.as_ref())?;
        }
        Ok(true)
    }

    fn clamp_column_visible(&self, col: Option<&TreeViewColumn>) -> Result<(), ToolkitError> {
        let Some(col) = col else { return Ok(()); };
        let adj = self.get_hadjustment();
        let (x, w, v, page) = (f64::from(col.get_x_offset()), f64::from(col.get_width()), adj.get_value(), adj.get_page_size());
        let target = if w > page || v > x { x } else if v + page < x + w { x + w - page } else { return Ok(()); };
        adj.set_value(target).map_err(service)
    }

    fn error_bell(&self) { let _ = self.widget().request_error_bell(); }

    fn set_column_cell_data(&self, col: &TreeViewColumn, model: &ColumnModel, iter: &ColumnIter) -> Result<(), ToolkitError> {
        let expanded = self.0.state.borrow().expanded.contains(iter);
        let has_child = model.iter_has_child(iter).map_err(service)?;
        col.cell_set_cell_data(model, iter, has_child, expanded).map_err(service)
    }

    fn real_move_cursor(&self, args: &TreeViewActionArguments) -> Result<bool, ToolkitError> {
        if self.get_model().is_none() || self.visible_rows()?.is_empty() || !self.has_focus()? { return Ok(false); }
        self.stop_cell_editing(false);
        self.0.state.borrow_mut().draw_keyfocus = true;
        self.widget().grab_focus().map_err(service)?;
        match args.step {
            TreeMovementStep::LogicalPositions | TreeMovementStep::VisualPositions => self.move_cursor_left_right(args)?,
            TreeMovementStep::DisplayLines => self.move_cursor_up_down(args)?,
            TreeMovementStep::Pages => self.move_cursor_page_up_down(args)?,
            TreeMovementStep::BufferEnds => self.move_cursor_start_end(args)?,
        }
        Ok(true)
    }

    fn move_cursor_up_down(&self, args: &TreeViewActionArguments) -> Result<(), ToolkitError> {
        let count = args.count;
        let model = self.get_model().ok_or_else(no_model)?;
        let rows = self.visible_rows()?;
        if !self.has_focus()? { return Ok(()); }
        let Some((idx, iter, path)) = self.cursor_row(&rows) else { return Ok(()); };
        let up = count < 0;
        let dir = if up { CellFocusDirection::Up } else { CellFocusDirection::Down };
        let focus_col = self.0.state.borrow().focus_column.clone();
        let area = focus_col.as_ref().map(TreeViewColumn::get_cell_area);
        let mut last_focus = None;
        if let (Some(col), Some(area)) = (&focus_col, &area) {
            if count == -1 || count == 1 {
                self.set_column_cell_data(col, &model, &iter)?;
                last_focus = area.get_focus_cell();
                if area.is_activatable() {
                    if area.focus(dir).map_err(service)? { return Ok(()); }
                } else {
                    area.set_focus_cell(None);
                }
            }
        }
        let sel = self.get_selection();
        let mode = sel.get_mode();
        let mut target = if sel.count_selected_rows() == 0 && mode != ListSelectionMode::None
            && !args.modify_selection && !self.is_separator(&model, &iter)
        { Some(idx) } else if count == -1 { idx.checked_sub(1) } else { Some(idx + 1).filter(|&n| n < rows.len()) };
        target = target.and_then(|start| self.first_focusable(&model, &rows, start, count != -1));
        if mode == ListSelectionMode::Multiple && target.is_none() {
            let opp = if count == -1 { idx + 1 < rows.len() } else { idx > 0 };
            target = (!opp && !sel.iter_is_selected(&iter)).then_some(idx);
        }
        let mut grab = true;
        match target {
            Some(t) => {
                self.move_cursor_to(Some(&rows[t]), true, true, args)?;
                if let Some(area) = &area { area.focus(dir).map_err(service)?; }
            }
            None => {
                self.clamp_row_visible(&path)?;
                if args.extend_selection { self.error_bell(); } else {
                    let (kn, tab) = if up { (WidgetFocusDirection::Up, WidgetFocusDirection::TabBackward) }
                        else { (WidgetFocusDirection::Down, WidgetFocusDirection::TabForward) };
                    if !self.widget().keynav_failed(kn).map_err(service)? {
                        self.widget().get_toplevel().map_err(service)?.child_focus(tab).map_err(service)?;
                        grab = false;
                    }
                }
                if let Some(area) = &area { area.set_focus_cell(last_focus.as_ref()); }
            }
        }
        if grab { self.widget().grab_focus().map_err(service)?; }
        Ok(())
    }

    fn move_cursor_page_up_down(&self, args: &TreeViewActionArguments) -> Result<(), ToolkitError> {
        let model = self.get_model().ok_or_else(no_model)?;
        let rows = self.visible_rows()?;
        if !self.has_focus()? { return Ok(()); }
        let Some((_, _, old_path)) = self.cursor_row(&rows) else { return Ok(()); };
        let Ok(alloc) = self.allocation() else { return Ok(()); };
        let Some((_, row_y, _)) = self.row_extent(&alloc, &model, &old_path)? else { return Ok(()); };
        let win_y = self.convert_tree_to_bin_window_coords(0, row_y)?.1;
        let vadj = self.get_vadjustment();
        let sep = i64::from(self.tree_style_integer("vertical-separator")?);
        let inc = vadj.get_page_increment().trunc() as i64;
        let (lo, hi) = (vadj.get_lower().trunc() as i64, vadj.get_upper().trunc() as i64 - sep);
        let mut y = (row_y + self.0.cursor_offset.get() + i64::from(args.count) * inc).clamp(lo.min(hi), hi.max(lo));
        let h = i64::from(alloc.content_height);
        if y >= h { y = h - 1; }
        let Some((found, off)) = self.row_at_tree_y(&alloc, y)? else { return Ok(()); };
        self.0.cursor_offset.set(off);
        let Some(start) = rows.iter().position(|(i, _)| *i == found) else { return Ok(()); };
        let fwd = args.count != -1;
        let Some(target) = self.first_focusable(&model, &rows, start, fwd)
            .or_else(|| self.first_focusable(&model, &rows, start, !fwd)) else { return Ok(()); };
        self.move_cursor_to(Some(&rows[target]), true, false, args)?;
        if let Some((_, new_y, _)) = self.row_extent(&alloc, &model, &rows[target].1)? {
            if self.widget().get_realized() { self.scroll_to_point(-1, narrow(new_y - win_y)?)?; }
        }
        self.clamp_row_visible(&rows[target].1)?;
        self.widget().queue_draw().map_err(service)?;
        if rows[target].1 == old_path { self.error_bell(); }
        self.widget().grab_focus().map_err(service)?;
        Ok(())
    }

    fn move_cursor_start_end(&self, args: &TreeViewActionArguments) -> Result<(), ToolkitError> {
        let model = self.get_model().ok_or_else(no_model)?;
        let rows = self.visible_rows()?;
        if !self.has_focus()? || rows.is_empty() { return Ok(()); }
        let Some((_, _, old_path)) = self.cursor_row(&rows) else { return Ok(()); };
        let target = if args.count == -1 { self.first_focusable(&model, &rows, 0, true) }
            else { self.first_focusable(&model, &rows, rows.len() - 1, false) };
        let Some(t) = target else { return Ok(()); };
        if rows[t].1 != old_path {
            self.move_cursor_to(Some(&rows[t]), true, true, args)?;
            self.widget().grab_focus().map_err(service)?;
        } else { self.error_bell(); }
        Ok(())
    }

    fn move_cursor_left_right(&self, args: &TreeViewActionArguments) -> Result<(), ToolkitError> {
        let model = self.get_model().ok_or_else(no_model)?;
        let rows = self.visible_rows()?;
        if !self.has_focus()? { return Ok(()); }
        let Some((_, iter, _)) = self.cursor_row(&rows) else { return Ok(()); };
        let mut cols = self.get_columns();
        if self.widget().direction() == WidgetLayoutDirection::RightToLeft { cols.reverse(); }
        let focus_col = self.0.state.borrow().focus_column.clone();
        let (mut last_focus, mut pos) = (None, 0);
        if let Some(f) = &focus_col {
            let area = f.get_cell_area();
            last_focus = Some((area.clone(), area.get_focus_cell()));
            pos = cols.iter().position(|c| Self::same_column(c, f)).unwrap_or(cols.len());
        }
        let dir = if args.count > 0 { CellFocusDirection::Right } else { CellFocusDirection::Left };
        let (mut found, mut idx) = (None, Some(pos));
        while let Some(cur) = idx.filter(|&i| i < cols.len()) {
            let col = &cols[cur];
            if col.get_visible() {
                self.set_column_cell_data(col, &model, &iter)?;
                if col.get_cell_area().focus(dir).map_err(service)? { found = Some(col.clone()); break; }
            }
            idx = if args.count == 1 { Some(cur + 1) } else { cur.checked_sub(1) };
        }
        match found {
            Some(col) => {
                self.0.state.borrow_mut().focus_column = Some(col);
                self.widget().queue_draw().map_err(service)?;
                self.emit_cursor_changed();
                self.widget().grab_focus().map_err(service)?;
            }
            None => {
                self.error_bell();
                if let Some((area, cell)) = last_focus { area.set_focus_cell(cell.as_ref()); }
            }
        }
        let fc = self.0.state.borrow().focus_column.clone();
        self.clamp_column_visible(fc.as_ref())
    }

    fn start_cursor_editing(&self, path: &TreePath, col: &TreeViewColumn) -> Result<bool, ToolkitError> {
        if !self.widget().get_realized() { return Ok(false); }
        let (model, iter) = self.resolve(path)?;
        self.set_column_cell_data(col, &model, &iter)?;
        let eligible = |r: &CellRenderer| r.get_visible() && r.snapshot().mode != CellRendererMode::Inert;
        let renderer = match col.get_cell_area().get_focus_cell() {
            Some(f) => eligible(&f).then_some(f),
            None => col.layout().get_cells().into_iter().find(eligible),
        };
        let Some(r) = renderer.filter(CellRenderer::get_sensitive) else { return Ok(false); };
        if r.snapshot().mode == CellRendererMode::Editable {
            self.request_cell_editing(path, Some(col), Some(&r))?;
            return Ok(self.get_edit_widget().is_some() || self.has_pending_cell_editing());
        }
        self.activate_cell(path, col, &r)
    }

    fn ensure_layout(&self) -> Result<(), ToolkitError> {
        let frame = self.0.frame.borrow().clone();
        if let Some(frame) = frame {
            if self.allocation().is_err() { self.layout_frame(&frame)?; }
        }
        Ok(())
    }

    fn activate_cell(&self, path: &TreePath, col: &TreeViewColumn, r: &CellRenderer) -> Result<bool, ToolkitError> {
        self.ensure_layout()?;
        let Some(frame) = self.0.frame.borrow().clone() else { return Ok(false); };
        let area = self.get_cell_area(Some(path), Some(col))?;
        let (x, y) = self.convert_bin_window_to_widget_coords(i64::from(area.x), i64::from(area.y))?;
        let rect = PixelRect::new(x + frame.bounds.x(), y + frame.bounds.y(), area.width.max(0) as u32, area.height.max(0) as u32).map_err(service)?;
        let act = CellActivation {
            event: None, path: path.to_path_string().unwrap_or_default(),
            background_area: rect, cell_area: rect, flags: CellRendererFlags::FOCUSED,
        };
        r.activate(&frame.context, &act).map_err(service)
    }

    fn real_select_cursor_row(&self, args: &TreeViewActionArguments) -> Result<bool, ToolkitError> {
        if !self.has_focus()? { return Ok(false); }
        let model = self.get_model().ok_or_else(no_model)?;
        let rows = self.visible_rows()?;
        let Some((_, iter, path)) = self.cursor_row(&rows) else { return Ok(false); };
        let fc = self.0.state.borrow().focus_column.clone();
        if !args.extend_selection && args.start_editing {
            if let Some(col) = &fc { if self.start_cursor_editing(&path, col)? { return Ok(true); } }
        }
        self.get_selection().select_cursor_node(self, &model, &iter, args.extend_selection, args.modify_selection)?;
        if !model.iter_is_valid(&iter) || model.get_path(&iter).map_err(service)? != path { return Ok(false); }
        self.clamp_row_visible(&path)?;
        self.widget().grab_focus().map_err(service)?;
        self.widget().queue_draw().map_err(service)?;
        if !args.extend_selection { self.row_activated(&path, fc.as_ref())?; }
        Ok(true)
    }

    fn real_toggle_cursor_row(&self) -> Result<bool, ToolkitError> {
        if !self.has_focus()? { return Ok(false); }
        let model = self.get_model().ok_or_else(no_model)?;
        let rows = self.visible_rows()?;
        let Some((_, iter, path)) = self.cursor_row(&rows) else { return Ok(false); };
        self.get_selection().select_cursor_node(self, &model, &iter, false, true)?;
        if self.0.state.borrow().cursor != Some(iter) || !model.iter_is_valid(&iter) { return Ok(false); }
        self.clamp_row_visible(&path)?;
        self.widget().grab_focus().map_err(service)?;
        self.widget().queue_draw().map_err(service)?;
        Ok(true)
    }

    fn real_select_cursor_parent(&self, args: &TreeViewActionArguments) -> Result<bool, ToolkitError> {
        if !self.has_focus()? { return Ok(false); }
        let rows = self.visible_rows()?;
        let Some((_, _, mut path)) = self.cursor_row(&rows) else { return Ok(false); };
        if path.depth() <= 1 || !path.up() { return Ok(false); }
        let parent = rows.iter().find(|(_, r)| *r == path).cloned();
        let sel = TreeViewActionArguments { modify_selection: args.modify_selection, ..Default::default() };
        self.move_cursor_to(parent.as_ref(), true, true, &sel)?;
        self.widget().grab_focus().map_err(service)?;
        Ok(true)
    }

    fn real_expand_collapse_cursor_row(&self, args: &TreeViewActionArguments) -> Result<bool, ToolkitError> {
        if !self.has_focus()? { return Ok(false); }
        let model = self.get_model().ok_or_else(no_model)?;
        let rows = self.visible_rows()?;
        let Some((_, iter, path)) = self.cursor_row(&rows) else { return Ok(false); };
        if !model.iter_has_child(&iter).map_err(service)? { return Ok(false); }
        let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
        if args.expand != (!args.logical && rtl) { self.expand_row(&path, args.open_all)?; }
        else { self.collapse_row(&path)?; }
        Ok(true)
    }

    fn with_search_device<T>(&self, device: Option<&GdkDevice>, f: impl FnOnce() -> T) -> T {
        let prev = self.0.search_device.replace(device.map(GdkDevice::downgrade));
        let res = f();
        *self.0.search_device.borrow_mut() = prev;
        res
    }

    fn show_search_popup(&self) -> Result<bool, ToolkitError> {
        let dev = self.0.search_device.borrow().as_ref().and_then(WeakGdkDevice::upgrade);
        self.show_search_popup_with_device(true, dev.as_ref())
    }

    pub fn get_enable_tree_lines(&self) -> bool { self.0.state.borrow().tree_lines }
    pub fn set_enable_tree_lines(&self, v: bool) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        if self.get_enable_tree_lines() != v {
            self.invalidate();
            self.0.state.borrow_mut().tree_lines = v;
            self.widget().queue_draw().map_err(service)?;
            self.notify_property(TreeViewProperty::EnableTreeLines);
        }
        Ok(())
    }

    fn get_fixed_height_mode(&self) -> bool { self.0.state.borrow().fixed_height }
    pub fn set_fixed_height_mode(&self, v: bool) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        if v && self.get_columns().iter().any(|c| c.get_sizing() != TreeColumnSizing::Fixed) { return Err(invalid()); }
        if self.get_fixed_height_mode() != v {
            self.invalidate();
            self.0.state.borrow_mut().fixed_height = v;
            self.widget().queue_resize_and_draw().map_err(service)?;
            self.notify_property(TreeViewProperty::FixedHeightMode);
        }
        Ok(())
    }

    fn set_flag(&self, prop: TreeViewProperty, v: bool, field: impl FnOnce(&mut ViewState) -> &mut bool) -> bool {
        let changed = std::mem::replace(field(&mut self.0.state.borrow_mut()), v) != v;
        if changed { self.notify_property(prop); }
        changed
    }

    fn bind_hover_timing(&self, svc: WeakRuntimeTimingService) -> Result<(), ToolkitError> {
        if self.uses_timing(&svc) { return Ok(()); }
        let popup = self.current_search_popup();
        if let Some(p) = &popup { p.timeout.take(); p.popdown_timeout.take(); }
        let active = svc.upgrade().is_some();
        *self.0.hover_timing.borrow_mut() = Some(svc);
        if let Some(p) = popup.filter(|p| active && p.window.widget().is_visible()) {
            self.arm_search_timeout(&p)?;
            if p.popdown_disabled.get() && !p.menu_open.get() { self.arm_search_popdown(&p)?; }
        }
        Ok(())
    }

    pub fn get_headers_visible(&self) -> bool { self.0.state.borrow().headers_visible }
    pub fn set_headers_visible(&self, v: bool) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        if self.get_headers_visible() == v { return Ok(()); }
        self.invalidate();
        self.0.state.borrow_mut().headers_visible = v;
        self.0.headers.widget().set_child_visible(v).map_err(service)?;
        self.widget().queue_resize_and_draw().map_err(service)?;
        self.notify_property(TreeViewProperty::HeadersVisible);
        Ok(())
    }

    pub fn get_activate_on_single_click(&self) -> bool { self.0.state.borrow().activate_single }
    pub fn set_activate_on_single_click(&self, v: bool) {
        if !self.write_refused() { self.set_flag(TreeViewProperty::ActivateOnSingleClick, v, |s| &mut s.activate_single); }
    }

    pub fn get_show_expanders(&self) -> bool { self.0.state.borrow().show_expanders }
    pub fn set_show_expanders(&self, v: bool) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        if self.get_show_expanders() == v { return Ok(()); }
        self.invalidate();
        self.0.state.borrow_mut().show_expanders = v;
        self.synchronize()?;
        self.widget().queue_resize_and_draw().map_err(service)?;
        self.notify_property(TreeViewProperty::ShowExpanders);
        Ok(())
    }

    pub(crate) fn get_expander_size(&self) -> Result<i32, ToolkitError> { self.tree_style_integer("expander-size") }

    fn tree_style_integer(&self, name: &str) -> Result<i32, ToolkitError> {
        match self.widget().style_get_property(name).map_err(service)? {
            StyleValue::Number(v) if v.is_finite() && v >= 0.0 && v <= f64::from(i32::MAX) && v.fract() == 0.0 => Ok(v as i32),
            _ => Err(invalid()),
        }
    }

    fn get_level_indentation(&self) -> u32 { self.0.state.borrow().indentation }

    pub fn get_expander_column(&self) -> Option<TreeViewColumn> {
        if self.0.state.borrow().is_list { return None; }
        self.0.state.borrow().expander_column.clone()
            .or_else(|| self.get_columns().into_iter().find(TreeViewColumn::get_visible))
    }

    fn get_enable_search(&self) -> bool { self.0.state.borrow().enable_search }
    pub fn set_enable_search(&self, v: bool) {
        if !self.write_refused() { self.set_flag(TreeViewProperty::EnableSearch, v, |s| &mut s.enable_search); }
    }

    fn get_search_column(&self) -> i32 { self.0.state.borrow().search_column }
    pub fn set_search_column(&self, col: i32) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        if col < -1 { return Err(invalid()); }
        if self.get_search_column() != col {
            self.0.state.borrow_mut().search_column = col;
            self.notify_property(TreeViewProperty::SearchColumn);
        }
        Ok(())
    }

    fn set_search_equal_func(&self, f: TreeSearchEqualFunction, data: Option<Rc<dyn Any>>, destroy: Option<TreeSearchDestroyFunction>) {
        if self.write_refused() { retire_tree_search_data(data, destroy); return; }
        let (old_data, old_destroy) = {
            let mut s = self.0.state.borrow_mut();
            (s.search_equal_data.take(), s.search_equal_destroy.take())
        };
        retire_tree_search_data(old_data, old_destroy);
        let mut s = self.0.state.borrow_mut();
        s.search_equal = f;
        s.search_equal_data = data;
        s.search_equal_destroy = destroy;
    }

    fn get_search_equal_func(&self) -> TreeSearchEqualFunction { self.0.state.borrow().search_equal }
    fn get_search_equal_data(&self) -> Option<Rc<dyn Any>> { self.0.state.borrow().search_equal_data.clone() }
    pub fn set_search_equal_closure(&self, callback: TreeSearchEqualClosure) {
        if self.write_refused() { return; }
        self.set_search_equal_func(tree_search_equal_closure, Some(Rc::new(TreeSearchClosureData { callback })), None);
    }

    pub fn search(&self, key: &str) -> Result<Option<TreePath>, ToolkitError> { self.search_nth(key, 1, false) }

    fn search_nth(&self, key: &str, ordinal: usize, visible_only: bool) -> Result<Option<TreePath>, ToolkitError> {
        let model = self.get_model().ok_or_else(no_model)?;
        let col = self.get_search_column();
        if col < 0 || ordinal == 0 { return Ok(None); }
        let cb = self.get_search_equal_func();
        let rows = if visible_only { self.visible_rows()? } else { Self::all_rows(&model)? };
        let mut matches = 0;
        for (iter, path) in rows {
            let data = self.get_search_equal_data();
            if cb(&model, col as usize, key, &iter, data.as_deref()) { continue; }
            matches += 1;
            if matches == ordinal {
                if visible_only { self.scroll_to_cell(Some(&path), None, Some((TREE_SEARCH_ROW_ALIGNMENT, 0.0)))?; }
                else { self.expand_ancestors(&path)?; }
                self.set_cursor(&path, None, false)?;
                return Ok(Some(path));
            }
        }
        Ok(None)
    }

    pub(crate) fn set_row_painter(&self, separator_height: u32, paint: Box<RowPainter>) {
        assert!(self.0.row_painter.set((separator_height, paint)).is_ok());
    }

    pub fn get_row_separator_func(&self) -> Option<TreeRowSeparatorFunction> { self.0.state.borrow().separator.clone() }
    pub fn set_row_separator_func(&self, f: Option<TreeRowSeparatorFunction>) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        self.invalidate();
        self.invalidate_row_cache();
        let retired = std::mem::replace(&mut self.0.state.borrow_mut().separator, f);
        drop(retired);
        self.synchronize()?;
        self.widget().queue_resize_and_draw().map_err(service)
    }

    pub fn get_tooltip_column(&self) -> i32 { self.0.state.borrow().tooltip_column }
    pub fn set_tooltip_column(&self, col: i32) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        let prev = self.get_tooltip_column();
        if prev == col { return Ok(()); }
        if col == -1 {
            if let Some(h) = self.0.tooltip_handler.take() { self.widget().disconnect_query_tooltip(h); }
            self.widget().set_has_tooltip(false).map_err(service)?;
        } else if prev == -1 {
            if self.0.tooltip_handler.get().is_none() {
                let weak = self.downgrade();
                let h = self.widget().connect_query_tooltip(move |q| {
                    weak.upgrade().is_some_and(|v| v.query_column_tooltip(q).unwrap_or(false))
                }).map_err(service)?;
                self.0.tooltip_handler.set(Some(h));
            }
            self.widget().set_has_tooltip(true).map_err(service)?;
        }
        self.0.state.borrow_mut().tooltip_column = col;
        self.notify_property(TreeViewProperty::TooltipColumn);
        Ok(())
    }

    fn query_column_tooltip(&self, query: &WidgetTooltipQuery) -> Result<bool, ToolkitError> {
        let col = self.get_tooltip_column();
        if col < 0 { return Ok(false); }
        let Some(row) = self.get_tooltip_context(i64::from(query.x), i64::from(query.y), query.keyboard)? else { return Ok(false); };
        let val = row.model.get_value(&row.iter, col as usize).map_err(service)?;
        let Ok(Some(markup)) = row.model.transform_to_string(&val) else { return Ok(false); };
        query.tooltip.set_markup(Some(&markup)).map_err(service)?;
        self.set_tooltip_row(&query.tooltip, &row.path)?;
        Ok(true)
    }

    pub fn tooltip_text(&self, path: &TreePath) -> Result<Option<String>, ToolkitError> {
        let col = self.get_tooltip_column();
        if col < 0 { return Ok(None); }
        let (model, iter) = self.resolve(path)?;
        let val = model.get_value(&iter, col as usize).map_err(service)?;
        model.transform_to_string(&val).map_err(service)
    }

    pub fn get_tooltip_context(&self, x: i64, y: i64, keyboard: bool) -> Result<Option<TreeRowEvent>, ToolkitError> {
        if keyboard {
            let (path, col) = self.get_cursor()?;
            return path.as_ref().map(|p| self.row_event(p, col.as_ref())).transpose();
        }
        let (x, y) = self.convert_widget_to_bin_window_coords(x, y)?;
        self.get_path_at_pos(x, y)?.map(|(p, c, _, _)| self.row_event(&p, Some(&c))).transpose()
    }

    pub fn set_tooltip_row(&self, tooltip: &crate::tooltip::Tooltip, path: &TreePath) -> Result<(), ToolkitError> {
        self.set_tooltip_cell(tooltip, Some(path), None, None)
    }

    pub fn set_tooltip_cell(
        &self, tooltip: &crate::tooltip::Tooltip, path: Option<&TreePath>,
        col: Option<&TreeViewColumn>, renderer: Option<&CellRenderer>,
    ) -> Result<(), ToolkitError> {
        let mut rect = GdkRectangle::default();
        if let Some(col) = col {
            let (x, w) = if let Some(r) = renderer {
                let cell = self.get_cell_area(path, Some(col))?;
                let (off, w) = col.cell_get_position(r).map_err(service)?.ok_or_else(invalid)?;
                (i64::from(cell.x) + i64::from(off), i64::from(w))
            } else {
                let bg = self.get_background_area(None, Some(col))?;
                (i64::from(bg.x), i64::from(bg.width))
            };
            rect.x = narrow(self.convert_bin_window_to_widget_coords(x, 0)?.0)?;
            rect.width = narrow(w)?;
        } else { rect.width = self.widget().allocation().width; }
        if let Some(path) = path {
            let bg = self.get_background_area(Some(path), None)?;
            rect.y = narrow(self.convert_bin_window_to_widget_coords(0, i64::from(bg.y))?.1)?;
            rect.height = bg.height;
        } else {
            let h = self.get_vadjustment().get_page_size().trunc();
            if !(0.0..=f64::from(i32::MAX)).contains(&h) { return Err(invalid()); }
            rect.height = h as i32;
        }
        tooltip.set_tip_area(Some(rect)).map_err(service)
    }

    pub fn get_hadjustment(&self) -> Adjustment { self.0.state.borrow().hadjustment.clone() }
    pub fn get_vadjustment(&self) -> Adjustment { self.0.state.borrow().vadjustment.clone() }
    pub fn set_hadjustment(&self, adj: Option<Adjustment>) -> Result<(), ToolkitError> { self.set_adjustment(false, adj) }
    pub fn set_vadjustment(&self, adj: Option<Adjustment>) -> Result<(), ToolkitError> { self.set_adjustment(true, adj) }

    fn set_adjustment(&self, vertical: bool, adj: Option<Adjustment>) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        let adj = match adj {
            Some(a) => a,
            None => Adjustment::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0).map_err(service)?,
        };
        let cur = if vertical { self.get_vadjustment() } else { self.get_hadjustment() };
        if !cur.same_owner(&adj) {
            self.invalidate();
            let retired = {
                let mut s = self.0.state.borrow_mut();
                let slot = if vertical { &mut s.vadjustment } else { &mut s.hadjustment };
                std::mem::replace(slot, adj)
            };
            drop(retired);
            self.bind_adjustment(vertical);
            self.widget().notify_property(if vertical { "vadjustment" } else { "hadjustment" });
        }
        Ok(())
    }

    fn sync_vertical_origin(&self) {
        if self.widget().is_destroyed() || (!self.widget().get_realized() && self.0.frame.borrow().is_none()) { return; }
        if self.widget().get_realized() {
            if let Some(native) = self.0.native_windows.borrow().as_ref() {
                self.0.vertical_origin.set(native.vertical.get());
                return;
            }
        }
        self.cache_vertical_origin();
    }

    fn cache_vertical_origin(&self) {
        let v = self.get_vadjustment().get_value().trunc();
        self.0.vertical_origin.set((v >= f64::from(i32::MIN) && v <= f64::from(i32::MAX)).then_some(v as i32));
    }

    fn bind_adjustment(&self, vertical: bool) {
        let source = if vertical { self.get_vadjustment() } else { self.get_hadjustment() };
        let weak = self.downgrade();
        let handler = source.connect_value_changed(move |_| { if let Some(v) = weak.upgrade() { v.adjustment_changed(); } });
        let binding = Some(TreeAdjustmentBinding { source, handler });
        let _retired = if vertical { self.0.vertical_binding.replace(binding) } else { self.0.horizontal_binding.replace(binding) };
        self.adjustment_changed();
    }

    fn adjustment_changed(&self) {
        if self.widget().is_destroyed() { return; }
        if !self.widget().get_realized() { self.sync_vertical_origin(); return; }
        if self.0.native_windows.borrow().is_none() {
            self.sync_vertical_origin();
            let _ = self.widget().queue_draw();
            return;
        }
        if self.0.native_busy.get() || self.update_native_geometry(TreeNativeUpdate::Adjustment).is_err() {
            let _ = self.widget().queue_allocate();
        }
    }

    fn notify_property(&self, prop: TreeViewProperty) { self.widget().notify_property(prop.name()); }

    crate::signal_methods! {
        pub connect connect_columns_changed(&TreeView) => [0.columns_changed];
        pub connect connect_cursor_changed(&TreeView) => [0.cursor_changed];
        pub connect connect_row_activated(&TreeRowEvent) => [0.row_activated];
        pub connect_after connect_row_activated_after(&TreeRowEvent) => [0.row_activated];
        pub connect connect_row_expanded(&TreeRowEvent) => [0.row_expanded];
        pub connect connect_row_collapsed(&TreeRowEvent) => [0.row_collapsed];
        pub connect_ret connect_test_expand_row(&TreeRowEvent, bool) => [0.test_expand];
        pub connect_ret connect_test_collapse_row(&TreeRowEvent, bool) => [0.test_collapse];
        pub connect_ret connect_action(&TreeViewActionRequest, bool) => [0.actions];
    }

    pub fn disconnect(&self, h: HandlerId) -> bool {
        self.0.columns_changed.disconnect(h) || self.0.cursor_changed.disconnect(h)
            || self.0.row_activated.disconnect(h) || self.0.row_expanded.disconnect(h)
            || self.0.row_collapsed.disconnect(h) || self.0.test_expand.disconnect(h)
            || self.0.test_collapse.disconnect(h) || self.0.actions.disconnect(h)
    }
}

struct SelectionState { mode: ListSelectionMode, selected: Vec<ColumnIter>, anchor: Option<ColumnIter> }

struct SelectionInner {
    view: WeakTreeView,
    state: RefCell<SelectionState>,
    changed: Signal<TreeSelectionChange>,
    mode_changed: Signal<ListSelectionMode>,
    held_changed: Cell<Option<bool>>,
}

#[derive(Clone)]
pub struct TreeSelection(Rc<SelectionInner>);

impl TreeSelection {
    pub fn get_tree_view(&self) -> Option<TreeView> { self.0.view.upgrade().filter(|v| !v.write_refused()) }
    pub fn get_mode(&self) -> ListSelectionMode { self.0.state.borrow().mode }
    fn view(&self) -> Result<TreeView, ToolkitError> {
        self.get_tree_view().ok_or_else(|| tv_err(ErrorKind::Destroyed, "tree view: destroyed"))
    }
    fn count_selected_rows(&self) -> usize { self.get_selected_rows().map_or(0, |(_, r)| r.len()) }

    pub fn get_selected_rows(&self) -> Result<(Option<ColumnModel>, Vec<TreePath>), ToolkitError> {
        let model = self.view()?.get_model();
        let selected = self.0.state.borrow().selected.clone();
        let mut paths = Vec::new();
        if let Some(m) = &model {
            for (i, p) in TreeView::all_rows(m)? { if selected.contains(&i) { paths.push(p); } }
        }
        Ok((model, paths))
    }

    pub fn iter_is_selected(&self, iter: &ColumnIter) -> bool {
        self.0.state.borrow().selected.contains(iter)
            && self.get_tree_view().and_then(|v| v.get_model()).is_some_and(|m| m.iter_is_valid(iter))
    }

    pub fn path_is_selected(&self, path: &TreePath) -> Result<bool, ToolkitError> {
        match self.view()?.resolve(path) {
            Ok((_, i)) => Ok(self.iter_is_selected(&i)),
            Err(ref e) if e.has_tag("tree view: invalid path") || e.has_tag("tree view: no model") => Ok(false),
            Err(e) => Err(e),
        }
    }

    fn commit_selected(&self, selected: Vec<ColumnIter>) -> bool {
        let mut s = self.0.state.borrow_mut();
        if s.selected == selected { return false; }
        let old = std::mem::replace(&mut s.selected, selected);
        // Programmatic selection changes have no pointer event to invalidate the row.
        if let Some(view) = self.get_tree_view()
            && let Ok(layout) = view.stored_layout()
            && let Ok(visible) = view.visible_pixel_rect()
        {
            let mut last = None;
            for cell in layout.visible_cells(visible) {
                if last == Some(cell.iter) { continue; }
                last = Some(cell.iter);
                if old.contains(&cell.iter) != s.selected.contains(&cell.iter) {
                    let y = cell.background.y() - visible.y() + i64::from(layout.header_height);
                    let _ = view.widget().queue_draw_area(0, y as i32, layout.bounds.width() as i32, cell.background.height() as i32);
                }
            }
        }
        true
    }

    fn emit_changed(&self) -> Result<(), ToolkitError> {
        let (model, selected) = self.get_selected_rows()?;
        self.0.changed.emit(&TreeSelectionChange { model, selected });
        Ok(())
    }

    fn replace_selected(&self, selected: Vec<ColumnIter>) -> Result<(), ToolkitError> {
        if self.commit_selected(selected) {
            if self.0.held_changed.get().is_some() { self.0.held_changed.set(Some(true)); }
            else { self.emit_changed()?; }
        }
        Ok(())
    }

    fn reconcile(&self, visible: &[(ColumnIter, TreePath)]) -> Result<(), ToolkitError> {
        let selected = {
            let s = self.0.state.borrow();
            let mut sel: Vec<_> = s.selected.iter().copied()
                .filter(|i| visible.iter().any(|(r, _)| r == i)).collect();
            match s.mode {
                ListSelectionMode::None => sel.clear(),
                ListSelectionMode::Single | ListSelectionMode::Browse => sel.truncate(1),
                ListSelectionMode::Multiple => {}
            }
            sel
        };
        self.replace_selected(selected)
    }

    pub fn set_mode(&self, mode: ListSelectionMode) -> Result<(), ToolkitError> {
        let view = self.view()?;
        let (old, anchor, was_selected) = {
            let s = self.0.state.borrow();
            (s.mode, s.anchor, s.anchor.is_some_and(|a| s.selected.contains(&a)))
        };
        if old == mode { return Ok(()); }
        if mode != ListSelectionMode::Multiple {
            let model = view.get_model();
            if model.is_some() { self.unselect_all()?; }
            if mode == ListSelectionMode::None {
                self.0.state.borrow_mut().anchor = None;
            } else if was_selected {
                if let Some(a) = anchor.filter(|a| model.as_ref().is_some_and(|m| m.iter_is_valid(a))) {
                    self.select_iter(&a)?;
                }
            }
        }
        self.0.state.borrow_mut().mode = mode;
        self.0.mode_changed.emit(&mode);
        Ok(())
    }

    fn change_iters(&self, iters: &[ColumnIter], select: bool, bulk: bool) -> Result<(), ToolkitError> {
        let view = self.view()?;
        let model = view.get_model().ok_or_else(no_model)?;
        let mode = self.get_mode();
        if mode == ListSelectionMode::None { return Ok(()); }
        if bulk && select && mode != ListSelectionMode::Multiple {
            return Err(tv_err(ErrorKind::InvalidArgument, "tree view: multiple required"));
        }
        let visible = view.visible_rows()?;
        let mut changed = false;
        let res = (|| {
            for iter in iters {
                if !visible.iter().any(|(r, _)| r == iter) || self.iter_is_selected(iter) == select
                    || view.is_separator(&model, iter) { continue; }
                let mut selected = self.0.state.borrow().selected.clone();
                if select {
                    if mode != ListSelectionMode::Multiple {
                        if selected.iter().any(|c| view.is_separator(&model, c)) { return Ok(()); }
                        selected.clear();
                    }
                    selected.push(*iter);
                    if !bulk { self.0.state.borrow_mut().anchor = Some(*iter); }
                } else {
                    selected.retain(|c| c != iter);
                    let mut s = self.0.state.borrow_mut();
                    if mode != ListSelectionMode::Multiple && s.anchor == Some(*iter) { s.anchor = None; }
                }
                if bulk { changed |= self.commit_selected(selected); } else { self.replace_selected(selected)?; }
            }
            Ok(())
        })();
        if changed { let notified = self.emit_changed(); if res.is_ok() { notified?; } }
        res
    }

    fn select_cursor_node(
        &self, view: &TreeView, model: &ColumnModel, iter: &ColumnIter, extend: bool, toggle: bool,
    ) -> Result<(), ToolkitError> {
        let mode = self.get_mode();
        let current = self.0.state.borrow().selected.clone();
        let selected = current.contains(iter);
        let anchor = self.0.state.borrow().anchor.filter(|a| model.iter_is_valid(a));
        let mut next = current.clone();
        let ok = |i: &ColumnIter| !view.is_separator(model, i);
        match mode {
            ListSelectionMode::None => return Ok(()),
            ListSelectionMode::Single | ListSelectionMode::Browse => {
                if toggle && mode == ListSelectionMode::Single && selected {
                    if !ok(iter) { return Ok(()); }
                    next.clear();
                } else {
                    if current.iter().any(|o| o != iter && !ok(o)) || (!selected && !ok(iter)) { return Ok(()); }
                    self.0.state.borrow_mut().anchor = Some(*iter);
                    next = vec![*iter];
                }
            }
            ListSelectionMode::Multiple => match anchor {
                None if extend => {
                    self.0.state.borrow_mut().anchor = Some(*iter);
                    if !selected && ok(iter) { next.push(*iter); }
                }
                Some(anchor) if extend => {
                    if !toggle { next = current.iter().copied().filter(|o| !ok(o)).collect(); }
                    for row in self.range_rows(view, &anchor, iter)? {
                        if !next.contains(&row) && ok(&row) { next.push(row); }
                    }
                }
                _ if toggle => {
                    self.0.state.borrow_mut().anchor = Some(*iter);
                    if ok(iter) {
                        if selected { next.retain(|o| o != iter); } else { next.push(*iter); }
                    }
                }
                _ => {
                    next = current.iter().copied().filter(|o| !ok(o)).collect();
                    self.0.state.borrow_mut().anchor = Some(*iter);
                    if !next.contains(iter) && ok(iter) { next.push(*iter); }
                }
            },
        }
        self.replace_selected(next)
    }

    fn range_rows(&self, view: &TreeView, start: &ColumnIter, end: &ColumnIter) -> Result<Vec<ColumnIter>, ToolkitError> {
        let rows = view.visible_rows()?;
        let pos = |t: &ColumnIter| rows.iter().position(|(i, _)| i == t);
        let (Some(a), Some(b)) = (pos(start), pos(end)) else { return Ok(Vec::new()); };
        Ok(rows[a.min(b)..=a.max(b)].iter().map(|(i, _)| *i).collect())
    }

    pub fn select_iter(&self, iter: &ColumnIter) -> Result<(), ToolkitError> { self.change_iters(&[*iter], true, false) }
    pub fn unselect_iter(&self, iter: &ColumnIter) -> Result<(), ToolkitError> { self.change_iters(&[*iter], false, false) }
    pub fn select_path(&self, path: &TreePath) -> Result<(), ToolkitError> { let (_, i) = self.view()?.resolve(path)?; self.select_iter(&i) }
    pub fn unselect_path(&self, path: &TreePath) -> Result<(), ToolkitError> { let (_, i) = self.view()?.resolve(path)?; self.unselect_iter(&i) }

    pub fn select_all(&self) -> Result<(), ToolkitError> {
        let iters: Vec<_> = self.view()?.visible_rows()?.into_iter().map(|(i, _)| i).collect();
        self.change_iters(&iters, true, true)
    }

    pub fn unselect_all(&self) -> Result<(), ToolkitError> {
        if self.view()?.get_model().is_none() { return Ok(()); }
        let selected = self.0.state.borrow().selected.clone();
        self.change_iters(&selected, false, true)
    }

    pub fn select_range(&self, start: &TreePath, end: &TreePath) -> Result<(), ToolkitError> { self.change_range(start, end, true) }
    pub fn unselect_range(&self, start: &TreePath, end: &TreePath) -> Result<(), ToolkitError> { self.change_range(start, end, false) }

    fn change_range(&self, start: &TreePath, end: &TreePath, select: bool) -> Result<(), ToolkitError> {
        if select && self.get_mode() != ListSelectionMode::Multiple {
            return Err(tv_err(ErrorKind::InvalidArgument, "tree view: multiple required"));
        }
        let rows = self.view()?.visible_rows()?;
        let pos = |t: &TreePath| rows.iter().position(|(_, p)| p == t).ok_or_else(|| tv_err(ErrorKind::Io, "tree view: invalid path"));
        let (a, b) = (pos(start)?, pos(end)?);
        self.0.state.borrow_mut().anchor = Some(rows[a].0);
        let chosen: Vec<_> = rows[a.min(b)..=a.max(b)].iter().map(|(i, _)| *i).collect();
        self.change_iters(&chosen, select, true)
    }

    pub fn selected_foreach(&self, mut f: impl FnMut(&ColumnModel, &TreePath, &ColumnIter)) -> Result<usize, ToolkitError> {
        let model = self.view()?.get_model().ok_or_else(no_model)?;
        let selected = self.0.state.borrow().selected.clone();
        let mut count = 0;
        for (i, p) in TreeView::all_rows(&model)? {
            if selected.contains(&i) { f(&model, &p, &i); count += 1; }
        }
        Ok(count)
    }

    crate::signal_methods! {
        pub connect connect_changed(&TreeSelectionChange) => [0.changed];
        pub disconnect disconnect_changed => [0.changed];
        pub connect connect_mode_changed(&ListSelectionMode) => [0.mode_changed];
        pub disconnect disconnect_mode_changed => [0.mode_changed];
    }
}

fn scroll_cell_axis_destination(
    start: i32, extent: i32, vis_start: i32, vis_extent: i32, align: Option<f64>, orient: BoxOrientation,
) -> Result<i32, ToolkitError> {
    if let Some(a) = align {
        let mut dest = f64::from(start as f32 - (i64::from(vis_extent) - i64::from(extent)) as f32 * a as f32);
        if orient == BoxOrientation::Vertical { dest = dest.max(0.0); }
        return whole_pixel(dest);
    }
    let mut dest = i64::from(vis_start);
    if start < vis_start { dest = i64::from(start); }
    if i64::from(start) + i64::from(extent) > i64::from(vis_start) + i64::from(vis_extent) {
        dest = i64::from(start) + i64::from(extent) - i64::from(vis_extent);
    }
    narrow(dest)
}

fn narrow(value: i64) -> Result<i32, ToolkitError> { i32::try_from(value).map_err(|_| invalid()) }

fn whole_pixel(value: f64) -> Result<i32, ToolkitError> {
    let v = value.trunc();
    if !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&v) { return Err(invalid()); }
    Ok(v as i32)
}

fn rect_from_gdk(r: GdkRectangle) -> Result<PixelRect, ToolkitError> {
    PixelRect::new(i64::from(r.x), i64::from(r.y), r.width.max(0) as u32, r.height.max(0) as u32).map_err(service)
}

impl TreeView {
    pub fn allocate(&self, ctx: &CellRenderContext, bounds: PixelRect, row_height: u32, header_height: u32) -> Result<TreeViewAllocation, ToolkitError> {
        if row_height == 0 || row_height > i32::MAX as u32 { return Err(invalid()); }
        self.layout_rows(ctx, bounds, TreeRowHeights::Uniform(row_height), header_height)
    }

    fn layout_frame(&self, frame: &TreeViewFrame) -> Result<TreeViewAllocation, ToolkitError> {
        self.layout_rows(&frame.context, frame.bounds, frame.heights.clone(), frame.header_height)
    }

    fn layout_rows(&self, ctx: &CellRenderContext, bounds: PixelRect, heights: TreeRowHeights, header_height: u32) -> Result<TreeViewAllocation, ToolkitError> {
        if header_height > i32::MAX as u32 || bounds.width() > i32::MAX as u32 || bounds.height() > i32::MAX as u32 {
            return Err(invalid());
        }
        self.0.header_extent.set(header_height);
        if bounds.width() > 0 && bounds.height() > 0 {
            self.widget().set_allocation_unchecked(GdkRectangle {
                x: narrow(bounds.x())?, y: narrow(bounds.y())?, width: bounds.width() as i32, height: bounds.height() as i32,
            }).map_err(service)?;
        }
        let rows = self.visible_rows()?;
        let val = self.validate_rows(ctx, &rows)?;
        let (cols, mut widths) = (val.columns, val.widths);
        let row_heights: Vec<u32> = match &heights {
            TreeRowHeights::Uniform(h) => vec![*h; rows.len()],
            TreeRowHeights::Measured => val.heights.into_iter().map(|h| h.max(1)).collect(),
        };
        let row_height = match heights {
            TreeRowHeights::Uniform(h) => h,
            TreeRowHeights::Measured => row_heights.iter().copied().max().unwrap_or(1),
        };
        let expandable = cols.iter().filter(|c| c.get_expand()).count() as u32;
        let (mut extra, mut rem) = (bounds.width().saturating_sub(widths.iter().sum()), expandable);
        for (i, c) in cols.iter().enumerate() {
            if c.get_expand() {
                let add = extra / rem;
                widths[i] += add;
                extra -= add;
                rem -= 1;
            }
        }
        if let (0, Some(last)) = (expandable, widths.last_mut()) { *last += extra; }
        let width: u32 = widths.iter().sum();
        let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
        let mut visual: Vec<(TreeViewColumn, u32)> = cols.iter().cloned().zip(widths.iter().copied()).collect();
        if rtl { visual.reverse(); }
        let mut col_off = 0_i64;
        for (c, w) in &visual {
            c.set_view_allocation(col_off, *w).map_err(service)?;
            col_off += i64::from(*w);
        }
        let height = row_heights.iter().try_fold(0_u32, |t, &h| t.checked_add(h))
            .filter(|&t| t <= i32::MAX as u32).ok_or_else(invalid)?;
        let header = if self.get_headers_visible() { header_height.min(bounds.height()) } else { 0 };
        let expander = self.get_expander_column();
        let seps = self.tree_separators()?;
        let model = self.get_model();
        let mut cells = Vec::with_capacity(rows.len() * visual.len());
        let mut y = 0_i64;
        for ((iter, path), &rh) in rows.iter().zip(&row_heights) {
            let sep = model.as_ref().is_some_and(|m| self.is_separator(m, iter));
            let mut x = 0_i64;
            for (c, w) in &visual {
                let w = *w;
                let background = PixelRect::new(x, y, w, rh).map_err(service)?;
                let indent = if expander.as_ref().is_some_and(|e| Self::same_column(e, c)) {
                    if let Some(m) = model.as_ref() {
                        self.row_lane_layout(ctx, c, m, iter, &seps)?.cell_indent
                    } else {
                        self.expander_indentation(path.depth(), seps.expander)?
                    }
                } else { 0 };
                let cw = w.saturating_sub(seps.horizontal.unsigned_abs()).saturating_sub(indent);
                let cx = x + i64::from(seps.horizontal / 2) + if rtl { 0 } else { i64::from(indent) };
                let (cy, ch) = if sep { (y, rh) } else { (y + i64::from(seps.vertical / 2), rh.saturating_sub(seps.vertical.unsigned_abs())) };
                let cell = PixelRect::new(cx, cy, cw, ch).map_err(service)?;
                cells.push(TreeCellAllocation { iter: *iter, column: c.clone(), background, cell });
                x += i64::from(w);
            }
            y += i64::from(rh);
        }
        let (h, v) = (self.get_hadjustment(), self.get_vadjustment());
        h.configure(h.get_value(), 0.0, f64::from(width), 1.0, f64::from(bounds.width()), f64::from(bounds.width())).map_err(service)?;
        v.configure(v.get_value(), 0.0, f64::from(height), f64::from(row_height), f64::from(bounds.height() - header), f64::from(bounds.height() - header)).map_err(service)?;
        self.cache_vertical_origin();
        let alloc = TreeViewAllocation { bounds, header_height: header, row_height, content_width: width, content_height: height, cells };
        if header > 0 { self.allocate_headers(&visual, header)?; }
        self.0.state.borrow_mut().allocation = Some(Rc::new(alloc.clone()));
        self.allocate_editor()?;
        let icons = visual.iter().any(|(col, _)| col.layout().get_cells().iter().any(|c| c.get_visible() && c.is_icon()));
        *self.0.frame.borrow_mut() = Some(TreeViewFrame { icons, context: ctx.clone(), theme_generation: crate::theme::theme_generation(), bounds, heights, header_height });
        self.sync_vertical_origin();
        if self.0.native_busy.get() { self.widget().queue_allocate().map_err(service)?; }
        else { self.update_native_geometry(TreeNativeUpdate::Allocate).map_err(service)?; }
        self.start_pending_editor()?;
        self.flush_pending_scroll()?;
        Ok(alloc)
    }

    fn measured_rows<'a>(&self, rows: &'a [(ColumnIter, TreePath)]) -> &'a [(ColumnIter, TreePath)] {
        if self.get_fixed_height_mode() { &rows[..rows.len().min(1)] } else { rows }
    }

    fn measure_key(&self, ctx: &CellRenderContext, cols: &[TreeViewColumn], seps: &TreeSeparators) -> TreeMeasureKey {
        TreeMeasureKey {
            font: std::sync::Arc::as_ptr(&ctx.font) as *const u8 as usize,
            style: ctx.style, direction: ctx.direction, columns: cols.to_vec(),
            expander: self.get_expander_column(), separators: (seps.horizontal, seps.vertical, seps.expander),
            fixed_height: self.get_fixed_height_mode(), indentation: self.get_level_indentation(),
            show_expanders: self.get_show_expanders(),
        }
    }

    fn invalidate_row_cache(&self) { let _ = std::mem::take(&mut self.0.state.borrow_mut().row_cache); }
    fn invalidate_row(&self, iter: &ColumnIter) {
        let mut s = self.0.state.borrow_mut();
        s.row_cache.heights.remove(iter);
        s.row_cache.summaries.remove(iter);
    }

    fn invalidate_rows_for(&self, event: &ColumnModelEvent) {
        match (event.kind, event.iter) {
            (ColumnSignalKind::RowChanged | ColumnSignalKind::RowHasChildToggled, Some(i)) => self.invalidate_row(&i),
            (ColumnSignalKind::RowDeleted, _) => if let Some(m) = self.get_model() {
                let mut s = self.0.state.borrow_mut();
                s.row_cache.heights.retain(|i, _| m.iter_is_valid(i));
                s.row_cache.summaries.retain(|i, _| m.iter_is_valid(i));
            },
            _ => {}
        }
    }

    fn validate_rows(&self, ctx: &CellRenderContext, rows: &[(ColumnIter, TreePath)]) -> Result<TreeRowValidation, ToolkitError> {
        let cols: Vec<_> = self.get_columns().into_iter().filter(TreeViewColumn::get_visible).collect();
        let seps = self.tree_separators()?;
        let key = self.measure_key(ctx, &cols, &seps);
        let cacheable = cols.iter().all(|c| c.get_sizing() == TreeColumnSizing::GrowOnly);
        let fresh = {
            let mut s = self.0.state.borrow_mut();
            let fresh = !cacheable || s.row_cache.key.as_ref() != Some(&key);
            if fresh {
                s.row_cache = TreeRowCache {
                    key: Some(key),
                    heights: BTreeMap::new(),
                    paddings: vec![seps.horizontal.unsigned_abs(); cols.len()],
                    summaries: BTreeMap::new(),
                };
            }
            fresh
        };
        if fresh { for c in &cols { c.prepare_measurement_pass().map_err(service)?; } }
        let model = self.get_model();
        let pending: Vec<_> = {
            let s = self.0.state.borrow();
            self.measured_rows(rows).iter().filter(|(i, _)| !s.row_cache.heights.contains_key(i)).cloned().collect()
        };
        if let Some(m) = model.as_ref().filter(|_| !cols.is_empty()) {
            self.validate_row_widths(ctx, m, &cols, &seps, &pending)?;
            self.validate_row_heights(ctx, m, &cols, &seps, &pending)?;
        }
        let paddings = self.0.state.borrow().row_cache.paddings.clone();
        let mut widths = Vec::with_capacity(cols.len());
        for (c, pad) in cols.iter().zip(paddings) {
            widths.push(c.requested_width_padded(ctx, pad).map_err(service)?.natural());
        }
        let heights = if cols.is_empty() || model.is_none() { vec![0; rows.len()] } else {
            let s = self.0.state.borrow();
            let cached = &s.row_cache.heights;
            let first = rows.first().and_then(|(i, _)| cached.get(i)).copied();
            let fixed = self.get_fixed_height_mode();
            rows.iter().map(|(i, _)| (if fixed { first } else { cached.get(i).copied() }).unwrap_or_default()).collect()
        };
        Ok(TreeRowValidation { columns: cols, widths, heights })
    }

    fn validate_row_widths(
        &self, ctx: &CellRenderContext, model: &ColumnModel, cols: &[TreeViewColumn],
        seps: &TreeSeparators, pending: &[(ColumnIter, TreePath)],
    ) -> Result<(), ToolkitError> {
        let expander = self.get_expander_column();
        let horiz = seps.horizontal.unsigned_abs();
        for (iter, _) in pending {
            let expanded = self.0.state.borrow().expanded.contains(iter);
            let has_child = model.iter_has_child(iter).map_err(service)?;
            for col in cols {
                col.cell_set_cell_data(model, iter, has_child, expanded).map_err(service)?;
                col.requested_width(ctx).map_err(service)?;
            }
        }
        if let Some(exp_col) = expander.as_ref() {
            if let Some(exp_idx) = cols.iter().position(|c| Self::same_column(exp_col, c)) {
                self.0.state.borrow_mut().row_cache.summaries.clear();
                for (iter, _) in pending {
                    let lane = self.row_lane_layout(ctx, exp_col, model, iter, seps)?;
                    let pad = horiz.saturating_add(lane.cell_indent);
                    if let Some(slot) = self.0.state.borrow_mut().row_cache.paddings.get_mut(exp_idx) {
                        *slot = (*slot).max(pad);
                    }
                }
            }
        }
        Ok(())
    }

    fn validate_row_heights(
        &self, ctx: &CellRenderContext, model: &ColumnModel, cols: &[TreeViewColumn],
        seps: &TreeSeparators, pending: &[(ColumnIter, TreePath)],
    ) -> Result<(), ToolkitError> {
        let vert = seps.vertical.unsigned_abs();
        for (iter, _) in pending {
            let mut h = 0_u32;
            if self.is_separator(model, iter) {
                h = self.0.row_painter.get().map_or(TREE_SEPARATOR_LINE_HEIGHT + 2 * TREE_FOCUS_PADDING, |p| p.0);
            } else {
                let expanded = self.0.state.borrow().expanded.contains(iter);
                let has_child = model.iter_has_child(iter).map_err(service)?;
                for col in cols {
                    col.cell_set_cell_data(model, iter, has_child, expanded).map_err(service)?;
                    let (_, cell) = col.cell_get_size(ctx).map_err(service)?;
                    h = h.max(cell.saturating_add(vert)).max(seps.expander);
                }
            }
            self.0.state.borrow_mut().row_cache.heights.insert(*iter, h);
        }
        Ok(())
    }

    fn tree_separators(&self) -> Result<TreeSeparators, ToolkitError> {
        let horizontal = self.tree_style_integer("horizontal-separator")?;
        let vertical = self.tree_style_integer("vertical-separator")?;
        let expander = u32::try_from(self.get_expander_size()? + horizontal / 2).map_err(|_| invalid())?;
        Ok(TreeSeparators { horizontal, vertical, expander })
    }

    fn expander_indentation(&self, depth: usize, expander: u32) -> Result<u32, ToolkitError> {
        let d = u32::try_from(depth.max(1)).map_err(|_| invalid())?;
        let mut indent = (d - 1).saturating_mul(self.get_level_indentation());
        if self.get_show_expanders() { indent = indent.saturating_add(d.saturating_mul(expander)); }
        Ok(indent)
    }

    fn layout_context(&self) -> Result<CellRenderContext, ToolkitError> {
        match CellRenderContext::for_widget(&self.widget()) {
            Ok(c) => Ok(c),
            Err(e) => self.0.frame.borrow().as_ref().map(|f| f.context.clone()).ok_or_else(|| service(e)),
        }
    }

    fn preferred_size(&self, axis: WidgetLayoutAxis) -> Result<u32, ToolkitError> {
        let header = self.refresh_header_measurement()?;
        let rows = self.visible_rows()?;
        if !self.get_columns().iter().any(TreeViewColumn::get_visible) {
            return Ok(match axis {
                WidgetLayoutAxis::Horizontal => 0,
                WidgetLayoutAxis::Vertical => self.effective_header_height(),
            });
        }
        let val = self.validate_rows(&self.layout_context()?, &rows)?;
        let sum = |vs: &[u32]| vs.iter().try_fold(0_u32, |t, &v| t.checked_add(v)).ok_or_else(invalid);
        match axis {
            WidgetLayoutAxis::Horizontal => sum(&val.widths),
            WidgetLayoutAxis::Vertical => sum(&val.heights)?
                .checked_add(if self.get_headers_visible() { header } else { 0 }).ok_or_else(invalid),
        }
    }

    fn allocate_for_widget(&self, alloc: GdkRectangle) -> Result<bool, ToolkitError> {
        let header = self.refresh_header_measurement()?;
        let ctx = match self.layout_context() {
            Ok(c) => c,
            Err(_) if !self.get_columns().iter().any(TreeViewColumn::get_visible) => return Ok(false),
            Err(e) => return Err(e),
        };
        self.layout_rows(&ctx, rect_from_gdk(alloc)?, TreeRowHeights::Measured, header)?;
        Ok(true)
    }

    fn allocate_headers(&self, cols: &[(TreeViewColumn, u32)], header: u32) -> Result<(), ToolkitError> {
        let mut x = 0_i64;
        let last_idx = cols.iter().rposition(|(_, w)| *w > 0);
        for (idx, (c, w)) in cols.iter().enumerate() {
            let is_last = Some(idx) == last_idx;
            if let Ok(sc) = c.get_button().widget().get_style_context() {
                if is_last {
                    let _ = sc.add_class("treeview-header-last");
                } else {
                    sc.remove_class("treeview-header-last");
                }
            }
            if *w > 0 {
                let rect = GdkRectangle { x: narrow(x)?, y: 0, width: narrow(i64::from(*w))?, height: narrow(i64::from(header))? };
                c.header().widget().set_allocation_unchecked(rect).map_err(service)?;
                c.get_button().widget().set_allocation_unchecked(rect).map_err(service)?;
                c.allocate_header_child(rect, -1).map_err(service)?;
            }
            x += i64::from(*w);
        }
        Ok(())
    }

    fn allocate_editor(&self) -> Result<(), ToolkitError> {
        let Some((iter, col, editor)) = self.0.editor.borrow().as_ref().map(|e| (e.iter, e.column.clone(), e.editor.widget()))
        else { return Ok(()); };
        let Some(model) = self.get_model().filter(|m| m.iter_is_valid(&iter)) else { return Ok(()); };
        let mut rect = self.get_cell_area(Some(&model.get_path(&iter).map_err(service)?), Some(&col))?;
        let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
        let w = editor.get_preferred_width().map_err(service)?.minimum;
        if w > rect.width { if rtl { rect.x -= w - rect.width; } rect.width = w; }
        let h = editor.get_preferred_height().map_err(service)?.minimum;
        if h > rect.height { rect.y -= (h - rect.height) / 2; rect.height = h; }
        let alloc = self.widget().allocation();
        let min_x = tree_native_coordinate(self.get_hadjustment().get_value()).map_err(service)?;
        let max_x = min_x + alloc.width - rect.width;
        let max_y = alloc.height - narrow(i64::from(self.effective_header_height()))? - rect.height;
        rect.x = if rtl { rect.x.max(min_x).min(max_x) } else { rect.x.min(max_x).max(min_x) };
        rect.y = rect.y.min(max_y).max(0);
        editor.set_allocation(rect).map_err(service)
    }

    pub fn allocation(&self) -> Result<TreeViewAllocation, ToolkitError> {
        Ok((*self.stored_layout()?).clone())
    }

    fn stored_layout(&self) -> Result<Rc<TreeViewAllocation>, ToolkitError> {
        self.0.state.borrow().allocation.clone().ok_or_else(no_alloc)
    }
    fn effective_header_height(&self) -> u32 { if self.get_headers_visible() { self.0.header_extent.get() } else { 0 } }

    fn refresh_header_measurement(&self) -> Result<u32, ToolkitError> {
        let mut extent = 0;
        for c in self.get_columns() {
            let (min, _) = c.get_button().widget().get_preferred_size().map_err(service)?;
            extent = extent.max(u32::try_from(min.height).map_err(|_| invalid())?);
        }
        self.0.header_extent.set(extent);
        Ok(extent)
    }

    fn horizontal_scroll_coordinate(&self, coord: i64, sub: bool) -> Result<i64, ToolkitError> {
        let (c, adj) = (f64::from(narrow(coord)?), self.get_hadjustment().get_value());
        whole_pixel(if sub { c - adj } else { c + adj }).map(i64::from)
    }
    fn vertical_scroll_coordinate(&self) -> Result<i64, ToolkitError> {
        self.0.vertical_origin.get().map(i64::from).ok_or_else(invalid)
    }
    fn tree_to_widget_for(&self, alloc: &TreeViewAllocation, x: i64, y: i64) -> Result<(i64, i64), ToolkitError> {
        Ok((self.horizontal_scroll_coordinate(x, true)?, y - self.vertical_scroll_coordinate()? + i64::from(alloc.header_height)))
    }
    fn convert_tree_to_widget_coords(&self, x: i64, y: i64) -> Result<(i64, i64), ToolkitError> {
        Ok((self.horizontal_scroll_coordinate(x, true)?, y - self.vertical_scroll_coordinate()? + i64::from(self.effective_header_height())))
    }
    pub fn convert_widget_to_bin_window_coords(&self, x: i64, y: i64) -> Result<(i64, i64), ToolkitError> {
        Ok((self.horizontal_scroll_coordinate(x, false)?, y - i64::from(self.effective_header_height())))
    }
    pub fn convert_bin_window_to_widget_coords(&self, x: i64, y: i64) -> Result<(i64, i64), ToolkitError> {
        Ok((self.horizontal_scroll_coordinate(x, true)?, y + i64::from(self.effective_header_height())))
    }
    fn convert_bin_window_to_tree_coords(&self, x: i64, y: i64) -> Result<(i64, i64), ToolkitError> {
        Ok((x, y + self.vertical_scroll_coordinate()?))
    }
    pub fn convert_tree_to_bin_window_coords(&self, x: i64, y: i64) -> Result<(i64, i64), ToolkitError> {
        Ok((x, y - self.vertical_scroll_coordinate()?))
    }

    pub fn get_visible_rect(&self) -> Result<GdkRectangle, ToolkitError> {
        let a = self.widget().allocation();
        Ok(GdkRectangle {
            x: whole_pixel(self.get_hadjustment().get_value())?,
            y: whole_pixel(self.get_vadjustment().get_value())?,
            width: a.width,
            height: a.height - narrow(i64::from(self.effective_header_height()))?,
        })
    }

    fn visible_pixel_rect(&self) -> Result<PixelRect, ToolkitError> { rect_from_gdk(self.get_visible_rect()?) }

    fn row_at_tree_y(&self, alloc: &TreeViewAllocation, y: i64) -> Result<Option<(ColumnIter, i64)>, ToolkitError> {
        if y < 0 { return Ok(None); }
        if !alloc.cells.is_empty() {
            return Ok(alloc.cells.iter().find(|c| y >= c.background.y() && y < c.background.bottom())
                .map(|c| (c.iter, y - c.background.y())));
        }
        let rh = i64::from(alloc.row_height);
        Ok(self.visible_rows()?.get((y / rh) as usize).map(|(i, _)| (*i, y % rh)))
    }

    pub fn get_visible_range(&self) -> Result<Option<(TreePath, TreePath)>, ToolkitError> {
        let Some(model) = self.get_model() else { return Ok(None); };
        if self.visible_rows()?.is_empty() { return Ok(None); }
        self.ensure_layout()?;
        let alloc = self.allocation()?;
        let first_y = self.vertical_scroll_coordinate()?;
        let page = self.get_vadjustment().get_page_size();
        let last_y = if f64::from(alloc.content_height) < page { i64::from(alloc.content_height) - 1 }
            else { i64::from(whole_pixel(first_y as f64 + page - 1.0)?) };
        let (Some((a, _)), Some((b, _))) = (self.row_at_tree_y(&alloc, first_y)?, self.row_at_tree_y(&alloc, last_y)?)
        else { return Ok(None); };
        Ok(Some((model.get_path(&a).map_err(service)?, model.get_path(&b).map_err(service)?)))
    }

    pub fn get_path_at_pos(&self, x: i64, y: i64) -> Result<Option<TreePathHit>, ToolkitError> {
        if x < 0 || y < 0 || x as f64 > self.get_hadjustment().get_upper() { return Ok(None); }
        let Some(model) = self.get_model() else { return Ok(None); };
        if self.visible_rows()?.is_empty() || self.0.frame.borrow().is_none() { return Ok(None); }
        self.ensure_layout()?;
        let alloc = self.allocation()?;
        let mut cols = self.get_columns();
        if self.widget().direction() == WidgetLayoutDirection::RightToLeft { cols.reverse(); }
        let (mut rem, mut chosen) = (x, None);
        for c in cols.into_iter().filter(TreeViewColumn::get_visible) {
            let w = i64::from(c.get_width());
            chosen = Some((c, rem));
            if rem < w { break; }
            rem -= w;
        }
        let Some((col, cx)) = chosen else { return Ok(None); };
        let ty = self.convert_bin_window_to_tree_coords(0, y)?.1;
        let Some((iter, cy)) = self.row_at_tree_y(&alloc, ty)? else { return Ok(None); };
        Ok(Some((model.get_path(&iter).map_err(service)?, col, cx, cy)))
    }

    fn row_leading_summary(
        &self,
        ctx: &CellRenderContext,
        expander_col: &TreeViewColumn,
        model: &ColumnModel,
        iter: &ColumnIter,
    ) -> Result<crate::cell_area::CellAreaLeadingSummary, ToolkitError> {
        if let Some(hit) = self.0.state.borrow().row_cache.summaries.get(iter).copied() {
            return Ok(hit);
        }
        self.set_column_cell_data(expander_col, model, iter)?;
        let summary = expander_col.leading_cell_summary(ctx).map_err(service)?;
        self.0.state.borrow_mut().row_cache.summaries.insert(*iter, summary);
        Ok(summary)
    }

    fn row_lane_layout(
        &self,
        ctx: &CellRenderContext,
        expander_col: &TreeViewColumn,
        model: &ColumnModel,
        iter: &ColumnIter,
        seps: &TreeSeparators,
    ) -> Result<TreeRowLane, ToolkitError> {
        let mut chain = vec![*iter];
        let mut cur = *iter;
        loop {
            let mut parent = ColumnIter::invalid();
            if !model.iter_parent(&mut parent, &cur).map_err(service)? {
                break;
            }
            chain.push(parent);
            cur = parent;
        }
        chain.reverse();
        let depth = chain.len();
        let show_expanders = self.get_show_expanders();
        let level_indent = self.get_level_indentation();
        let indent_expanders = match self.widget().style_get_property("indent-expanders").map_err(service)? {
            StyleValue::Bool(b) => b,
            _ => return Err(invalid()),
        };
        let horiz_half = (seps.horizontal / 2).max(0) as u32;
        let exp_w = seps.expander;
        let col_spacing = expander_col.get_spacing().max(0) as u32;
        let mut ancestors = Vec::with_capacity(depth.saturating_sub(1));
        let mut lane_origin = 0_u32;
        let mut parent_had_icon = false;
        let mut final_expander_start = 0_u32;
        let mut final_cell_indent = 0_u32;
        let mut final_has_children = false;
        let mut final_summary = crate::cell_area::CellAreaLeadingSummary::default();
        let mut final_own_stem = f64::from(exp_w) * 0.5;
        for (idx, row_iter) in chain.iter().enumerate() {
            let is_target = idx + 1 == depth;
            let has_children = model.iter_has_child(row_iter).map_err(service)?;
            let summary = self.row_leading_summary(ctx, expander_col, model, row_iter)?;
            let (expander_start, cell_indent) = if !show_expanders {
                (0, (idx as u32).saturating_mul(level_indent))
            } else if idx == 0 {
                (0, exp_w)
            } else if parent_had_icon {
                if has_children {
                    (lane_origin.saturating_add(horiz_half), lane_origin.saturating_add(exp_w))
                } else {
                    (lane_origin, lane_origin)
                }
            } else {
                (lane_origin, lane_origin.saturating_add(exp_w))
            };
            let cell_start = horiz_half.saturating_add(cell_indent);
            let own_stem = match summary.leading_icon {
                Some(icon) => f64::from(cell_start) + icon.center_offset,
                None => f64::from(expander_start) + f64::from(exp_w) * 0.5,
            };
            if is_target {
                final_expander_start = expander_start;
                final_cell_indent = cell_indent;
                final_has_children = has_children;
                final_summary = summary;
                final_own_stem = own_stem;
            } else {
                let mut sib = chain[idx + 1];
                let has_next_sibling = model.iter_next(&mut sib).map_err(service)?;
                ancestors.push(TreeAncestorGuide {
                    stem_logical_x: own_stem,
                    has_next_sibling,
                    is_immediate_parent: idx + 2 == depth,
                });
                if let Some(icon) = summary.leading_icon {
                    let after_icon = cell_start.saturating_add(icon.slot_width).saturating_add(col_spacing);
                    lane_origin = after_icon.saturating_sub(horiz_half).saturating_add(level_indent);
                    parent_had_icon = true;
                } else {
                    lane_origin = expander_start
                        .saturating_add(if indent_expanders { exp_w } else { 0 })
                        .saturating_add(level_indent);
                    parent_had_icon = false;
                }
            }
        }
        Ok(TreeRowLane {
            expander_logical_start: final_expander_start,
            expander_logical_width: exp_w,
            cell_indent: final_cell_indent,
            has_children: final_has_children,
            leading_icon: final_summary.leading_icon,
            first_content_inset: final_summary.first_content_inset,
            own_stem_logical_x: final_own_stem,
            ancestors,
        })
    }

    fn slot_range_for_direction(
        &self,
        logical_start: u32,
        logical_width: u32,
        column_width: u32,
        direction: WidgetLayoutDirection,
    ) -> std::ops::Range<i64> {
        let off = i64::from(logical_start);
        let extent = i64::from(logical_width);
        let w = i64::from(column_width);
        let start = if direction == WidgetLayoutDirection::RightToLeft { w - off - extent } else { off };
        start.max(0)..(start + extent).min(w)
    }

    fn expander_slot(&self, depth: usize, width: u32) -> Result<std::ops::Range<i64>, ToolkitError> {
        let extent = i64::from(self.tree_separators()?.expander);
        let indent = match self.widget().style_get_property("indent-expanders").map_err(service)? {
            StyleValue::Bool(b) => b,
            _ => return Err(invalid()),
        };
        let off = depth.saturating_sub(1) as i64 * (i64::from(self.get_level_indentation()) + if indent { extent } else { 0 });
        let w = i64::from(width);
        let start = if self.widget().direction() == WidgetLayoutDirection::RightToLeft { w - off - extent } else { off };
        Ok(start.max(0)..(start + extent).min(w))
    }

    fn expander_hit(&self, path: &TreePath, col: &TreeViewColumn, x: i64) -> Result<bool, ToolkitError> {
        if !self.get_show_expanders() || !self.get_expander_column().is_some_and(|c| Self::same_column(&c, col)) {
            return Ok(false);
        }
        let area = self.column_background_area(col)?;
        let slot = if let (Some(model), Ok(ctx)) = (self.get_model(), self.layout_context()) {
            let mut iter = ColumnIter::invalid();
            if model.get_iter(&mut iter, path).map_err(service)? {
                let seps = self.tree_separators()?;
                let lane = self.row_lane_layout(&ctx, col, &model, &iter, &seps)?;
                self.slot_range_for_direction(
                    lane.expander_logical_start,
                    lane.expander_logical_width,
                    area.width(),
                    self.widget().direction(),
                )
            } else {
                self.expander_slot(path.depth(), area.width())?
            }
        } else {
            self.expander_slot(path.depth(), area.width())?
        };
        Ok(slot.contains(&(x - area.x())))
    }

    pub(crate) fn column_background_area(&self, col: &TreeViewColumn) -> Result<PixelRect, ToolkitError> {
        let mut cols = self.get_columns();
        if self.widget().direction() == WidgetLayoutDirection::RightToLeft { cols.reverse(); }
        let mut x = 0_i64;
        for cur in cols {
            let w = if cur.get_visible() { cur.get_width().max(0) as u32 } else { 0 };
            if Self::same_column(&cur, col) { return PixelRect::new(x, 0, w, 0).map_err(service); }
            x += i64::from(w);
        }
        Err(invalid())
    }

    pub fn get_cell_area(&self, path: Option<&TreePath>, col: Option<&TreeViewColumn>) -> Result<GdkRectangle, ToolkitError> {
        self.ensure_layout()?;
        let alloc = self.allocation()?;
        let model = self.get_model();
        let horiz = self.tree_style_integer("horizontal-separator")?;
        let vert = self.tree_style_integer("vertical-separator")?;
        let expander = self.get_expander_size()? + horiz / 2;
        let mut area = GdkRectangle::default();
        if let Some(c) = col {
            if !self.owns_column(c) { return Err(invalid()); }
            area.x = c.get_x_offset() + horiz / 2;
            area.width = c.get_width() - horiz;
        }
        let (Some(path), Some(model)) = (path, model.as_ref()) else { return Ok(area); };
        let Some((iter, ry, rh)) = self.row_extent(&alloc, model, path)? else { return Ok(area); };
        let (_, y) = self.convert_tree_to_bin_window_coords(0, ry)?;
        let rh = narrow(i64::from(rh))?;
        let sep = self.is_separator(model, &iter);
        area.y = narrow(y + i64::from(if sep { 0 } else { vert / 2 }))?;
        area.height = if sep { rh } else { rh.max(expander) - vert };
        if let Some(c) = col.filter(|c| self.get_expander_column().is_some_and(|e| Self::same_column(c, &e))) {
            let indent = if self.get_show_expanders() && model.get_flags() & COLUMN_MODEL_LIST_ONLY == 0 {
                if let Ok(ctx) = self.layout_context() {
                    let seps = self.tree_separators()?;
                    i64::from(self.row_lane_layout(&ctx, c, model, &iter, &seps)?.cell_indent)
                } else {
                    let d = path.depth() as i64;
                    (d - 1) * i64::from(self.get_level_indentation()) + d * i64::from(expander)
                }
            } else {
                (path.depth() as i64 - 1) * i64::from(self.get_level_indentation())
            };
            if self.widget().direction() != WidgetLayoutDirection::RightToLeft { area.x = narrow(i64::from(area.x) + indent)?; }
            area.width = narrow((i64::from(area.width) - indent).max(0))?;
        }
        Ok(area)
    }

    fn row_extent(&self, alloc: &TreeViewAllocation, model: &ColumnModel, path: &TreePath) -> Result<Option<(ColumnIter, i64, u32)>, ToolkitError> {
        let mut iter = ColumnIter::invalid();
        if !model.get_iter(&mut iter, path).map_err(service)? { return Ok(None); }
        let rows = self.visible_rows()?;
        let Some(idx) = rows.iter().position(|(r, _)| *r == iter) else { return Ok(None); };
        let (y, h) = alloc.cells.iter().find(|c| c.iter == iter)
            .map_or((idx as i64 * i64::from(alloc.row_height), alloc.row_height), |c| (c.background.y(), c.background.height()));
        Ok(Some((iter, y, h)))
    }

    fn get_background_area(&self, path: Option<&TreePath>, col: Option<&TreeViewColumn>) -> Result<GdkRectangle, ToolkitError> {
        let mut rect = GdkRectangle::default();
        if let Some(p) = path {
            let Some(model) = self.get_model() else { return Ok(rect); };
            let Some((_, y, h)) = self.row_extent(&self.allocation()?, &model, p)? else { return Ok(rect); };
            rect.y = narrow(self.convert_tree_to_bin_window_coords(0, y)?.1)?;
            rect.height = narrow(i64::from(h))?;
        }
        if let Some(c) = col {
            let bg = self.column_background_area(c)?;
            rect.x = narrow(bg.x())?;
            rect.width = narrow(i64::from(bg.width()))?;
        }
        Ok(rect)
    }

    fn scroll_to_point(&self, x: i32, y: i32) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        if !self.widget().get_realized() { return Err(tv_err(ErrorKind::Unsupported, "tree view: unsupported")); }
        if x != -1 { self.get_hadjustment().animate_to_value(f64::from(x)).map_err(service)?; }
        if y != -1 { self.get_vadjustment().animate_to_value(f64::from(y)).map_err(service)?; }
        Ok(())
    }

    pub(crate) fn scroll_to_cell(&self, path: Option<&TreePath>, col: Option<&TreeViewColumn>, align: Option<(f64, f64)>) -> Result<(), ToolkitError> {
        self.ensure_writable()?;
        let model = self.get_model().ok_or_else(no_model)?;
        if path.is_none() && col.is_none() { return Err(invalid()); }
        if align.is_some_and(|(r, c)| !(0.0..=1.0).contains(&r) || !(0.0..=1.0).contains(&c)) { return Err(invalid()); }
        if col.is_some_and(|c| !self.owns_column(c)) { return Err(foreign()); }
        let row = path.map(|p| self.resolve(p).map(|(_, i)| i)).transpose()?;
        let req = TreePendingScroll { model, row, column: col.cloned(), alignment: align };
        let ready = self.widget().is_visible() && self.widget().get_realized() && !self.widget().needs_allocate() && self.allocation().is_ok();
        if !ready {
            *self.0.pending_scroll.borrow_mut() = Some(req);
            return self.widget().queue_allocate().map_err(service);
        }
        self.0.pending_scroll.take();
        self.apply_scroll_cell(&req, false)
    }

    fn flush_pending_scroll(&self) -> Result<(), ToolkitError> {
        // Row scrolling only needs layout and adjustments, including for offscreen widgets.
        if !self.widget().is_visible() { return Ok(()); }
        let Ok(alloc) = self.allocation() else { return Ok(()); };
        if alloc.bounds.height() <= alloc.header_height { return Ok(()); }
        let Some(req) = self.0.pending_scroll.take() else { return Ok(()); };
        if !self.get_model().is_some_and(|m| m.same_model(&req.model)) { return Ok(()); }
        self.apply_scroll_cell(&req, true)
    }

    fn apply_scroll_cell(&self, req: &TreePendingScroll, deferred: bool) -> Result<(), ToolkitError> {
        let row = req.row.filter(|r| req.model.iter_is_valid(r));
        let path = row.map(|r| req.model.get_path(&r).map_err(service)).transpose()?;
        let col = req.column.as_ref().filter(|c| self.owns_column(c));
        if path.is_none() && col.is_none() { return Ok(()); }
        let rect = self.get_background_area(path.as_ref(), col)?;
        let vis = self.get_visible_rect()?;
        let horiz = if col.is_some() {
            scroll_cell_axis_destination(rect.x, rect.width, vis.x, vis.width, req.alignment.map(|(_, c)| c), BoxOrientation::Horizontal)?
        } else { vis.x };
        if deferred {
            if col.is_some() { self.get_hadjustment().animate_to_value(f64::from(horiz)).map_err(service)?; }
            if path.is_some() {
                let (_, start) = self.convert_bin_window_to_tree_coords(0, i64::from(rect.y))?;
                let above = self.deferred_area_above(start, i64::from(rect.height), i64::from(vis.height), req.alignment.map(|(r, _)| r));
                self.get_vadjustment().set_value((start - above) as f64).map_err(service)?;
            }
            return Ok(());
        }
        let vert = if path.is_some() {
            let (_, start) = self.convert_bin_window_to_tree_coords(0, i64::from(rect.y))?;
            scroll_cell_axis_destination(narrow(start)?, rect.height, vis.y, vis.height, req.alignment.map(|(r, _)| r), BoxOrientation::Vertical)?
        } else { vis.y };
        self.scroll_to_point(horiz, vert)
    }

    fn deferred_area_above(&self, start: i64, height: i64, total: i64, align: Option<f64>) -> i64 {
        if let Some(a) = align { return (((total - height) as f32 * a as f32) as i64).max(0); }
        let v = self.get_vadjustment();
        let (val, page, upper) = (v.get_value() as i64, v.get_page_size() as i64, v.get_upper() as i64);
        if start >= val && start + height <= val + page { start - val }
        else if start >= 0 && start + height <= page { start }
        else if start >= upper - page {
            let above = start - (upper - page);
            if page - above - height < 0 { page - height } else { above }
        } else { 0 }
    }

    pub fn render(&self, ctx: &CellRenderContext) -> Result<CellPaint, ToolkitError> {
        self.render_region(ctx, None)
    }

    fn render_region(&self, ctx: &CellRenderContext, draw: Option<&crate::widget::WidgetDrawContext>) -> Result<CellPaint, ToolkitError> {
        let alloc = self.stored_layout()?;
        let model = self.get_model().ok_or_else(no_model)?;
        let mut paint = CellPaint::default();
        let mut visible = self.visible_pixel_rect()?;
        if let Some(draw) = draw {
            let damage = draw.clip.translated(visible.x() - alloc.bounds.x(),
                visible.y() - alloc.bounds.y() - i64::from(alloc.header_height))?;
            let Some(area) = visible.intersection(damage) else { return Ok(paint); };
            visible = area;
        }
        let clip = VectorClipRect::from_rect(PixelRect::new(
            alloc.bounds.x(), alloc.bounds.y() + i64::from(alloc.header_height),
            alloc.bounds.width(), alloc.bounds.height() - alloc.header_height,
        ).map_err(service)?).map_err(service)?;
        let to_widget = |r: PixelRect| {
            let (x, y) = self.convert_tree_to_widget_coords(r.x(), r.y())?;
            PixelRect::new(x + alloc.bounds.x(), y + alloc.bounds.y(), r.width(), r.height()).map_err(service)
        };
        if let (Some((_, painter)), Some(draw)) = (self.0.row_painter.get(), draw) {
            for cell in alloc.visible_cells(visible) {
                painter(ctx, draw, &model, &cell.iter, to_widget(cell.background)?,
                    self.get_selection().iter_is_selected(&cell.iter))?;
            }
            return Ok(paint);
        }
        // In the single-column browser, inset the highlight without shrinking the hit area.
        let style = self.widget().get_style_context()?;
        let selection = if (style.has_class("preview-list") || style.has_class("rounded-list"))
            && self.get_columns().iter().filter(|col| col.get_visible()).count() == 1 {
            Some(style.capture()?.computed_for_state_classes(
                ctx.state.union(crate::widget_path::WidgetPathState::SELECTED), &[], &[])?)
        } else { None };
        let icons = self.0.frame.borrow().as_ref().is_some_and(|frame| frame.icons);
        let mut glass_row = None;
        for cell in alloc.visible_cells(visible) {
            if self.is_separator(&model, &cell.iter) {
                let area = to_widget(cell.cell)?;
                if area.width() > 0 && area.height() > 0 {
                    let line = PixelRect::new(area.x(), area.y() + i64::from(area.height() / 2), area.width(), 1).map_err(service)?;
                    append_tree_rectangle(&mut paint, line, ctx.style.normal.border, ctx, clip)?;
                }
                continue;
            }
            self.set_column_cell_data(&cell.column, &model, &cell.iter)?;
            let (rect, bg) = (to_widget(cell.cell)?, to_widget(cell.background)?);
            cell.column.allocate_cells(ctx, rect, bg).map_err(service)?;
            let mut flags = CellRendererFlags::default();
            if self.get_selection().iter_is_selected(&cell.iter) {
                flags = flags.union(CellRendererFlags::SELECTED);
                let pal = if ctx.widget.is_effectively_sensitive() { ctx.style.active } else { ctx.style.active_disabled };
                if icons && glass_row != Some(cell.iter) && let Some(draw) = draw {
                    let mut area = PixelRect::new(alloc.bounds.x(), bg.y(), alloc.bounds.width(), bg.height())?;
                    if let Some(css) = &selection { area = css.margin.inner_box(area)?; }
                    if ctx.widget.paint_object_selection(draw, area)? { glass_row = Some(cell.iter); }
                }
                if glass_row == Some(cell.iter) {
                    // The single continuous highlight spans all columns.
                } else if let Some(css) = &selection {
                    let area = css.margin.inner_box(bg)?;
                    let mut fills = crate::css_paint::CssBoxPainter::rounded_fills(css, area, bg, 0)?;
                    for fill in &mut fills {
                        fill.clip = Some(fill.clip.map_or(clip, |c| c.intersection(clip)));
                    }
                    paint.clipped_fills.extend(fills);
                } else {
                    append_tree_rectangle(&mut paint, bg, pal.background, ctx, clip)?;
                }
            }
            let cursor = self.0.state.borrow().cursor == Some(cell.iter);
            if cursor { flags = flags.union(CellRendererFlags::FOCUSED); }
            let draw_focus = cursor && self.0.state.borrow().draw_keyfocus
                && self.widget().has_visible_focus().map_err(service)?
                && self.0.state.borrow().focus_column.as_ref().is_some_and(|c| Self::same_column(c, &cell.column));
            let rendered = cell.column.render_with_focus(ctx, flags, draw_focus).map_err(service)?;
            paint.clipped_fills.extend(rendered.clipped_fills.into_iter().map(|mut f| {
                f.clip = Some(f.clip.map_or(clip, |old| old.intersection(clip)));
                f
            }));
        }
        self.paint_lines(&mut paint, &alloc, &model, visible, ctx, clip)?;
        self.paint_column_drag(&mut paint, &alloc, ctx)?;
        self.paint_editor(&mut paint, &alloc, ctx, clip)?;
        Ok(paint)
    }

    fn paint_lines(
        &self, paint: &mut CellPaint, alloc: &TreeViewAllocation, model: &ColumnModel,
        visible: PixelRect, ctx: &CellRenderContext, clip: VectorClipRect,
    ) -> Result<(), ToolkitError> {
        if !self.get_show_expanders() { return Ok(()); }
        let Some(expander) = self.get_expander_column() else { return Ok(()); };
        let seps = self.tree_separators()?;
        for cell in alloc.visible_cells(visible) {
            if !Self::same_column(&expander, &cell.column)
                || self.is_separator(model, &cell.iter) { continue; }
            let (tx, ty) = self.convert_tree_to_widget_coords(cell.background.x(), cell.background.y())?;
            let row = PixelRect::new(tx + alloc.bounds.x(), ty + alloc.bounds.y(), cell.background.width(), cell.background.height()).map_err(service)?;
            self.paint_branch(paint, model, &expander, &cell.iter, row, &seps, ctx, clip)?;
        }
        Ok(())
    }

    fn paint_branch(
        &self, paint: &mut CellPaint, model: &ColumnModel, expander_col: &TreeViewColumn, iter: &ColumnIter,
        row: PixelRect, seps: &TreeSeparators, ctx: &CellRenderContext, clip: VectorClipRect,
    ) -> Result<(), ToolkitError> {
        if row.is_empty() { return Ok(()); }
        let lane = self.row_lane_layout(ctx, expander_col, model, iter, seps)?;
        let children = lane.has_children;
        let expanded = children && self.0.state.borrow().expanded.contains(iter);
        let rtl = ctx.direction == WidgetLayoutDirection::RightToLeft;
        let slot = self.slot_range_for_direction(
            lane.expander_logical_start,
            lane.expander_logical_width,
            row.width(),
            ctx.direction,
        );
        let clip = clip.intersection(VectorClipRect::from_rect(row).map_err(service)?);
        let sensitive = ctx.widget.is_effectively_sensitive();
        let selected = self.get_selection().iter_is_selected(iter);
        let pal = match (sensitive, selected) {
            (true, false) => ctx.style.normal,
            (true, true) => ctx.style.active,
            (false, false) => ctx.style.disabled,
            (false, true) => ctx.style.active_disabled,
        };
        let size = i64::from(self.get_expander_size()?).min(slot.end - slot.start).min(i64::from(row.height()));
        let row_mid_i = row.y() + i64::from(row.height() / 2);
        if children && size > 0 && !slot.is_empty() {
            let arrow_cx = row.x() + (slot.start + slot.end) / 2;
            let bounds = PixelRect::new(arrow_cx - size / 2, row_mid_i - size / 2, size as u32, size as u32).map_err(service)?;
            let orient = if expanded { BoxOrientation::Vertical } else { BoxOrientation::Horizontal };
            let arrow = crate::widget_paint::directional_arrow_fill(bounds, orient, !expanded && rtl, pal.text, ctx.flatten).map_err(service)?;
            paint.clipped_fills.push(arrow.with_clip(clip).into());
        }
        if !self.get_enable_tree_lines() || (lane.ancestors.is_empty() && !expanded) { return Ok(()); }
        let style = TreeLineStyle::from_widget(&self.widget(), "tree-line-width", "tree-line-pattern")?;
        if style.width <= 0.0 { return Ok(()); }
        let scale = ctx.widget.get_scale_factor().unwrap_or_default();
        let sf = f64::from(scale.numerator()) / f64::from(scale.denominator());
        let dev_w = (style.width * sf).round().max(1.0);
        let stroke_w = dev_w / sf;
        let half_w = stroke_w * 0.5;
        let dash = style.stroke_dash()?;
        let color = tree_guide_color(selected, sensitive, pal)?;
        let to_screen_x = |lx: f64| if rtl { row.right() as f64 - lx } else { row.x() as f64 + lx };
        let row_mid_f = row.y() as f64 + f64::from(row.height()) * 0.5;
        let mid_y = snap_guide_axis(row_mid_f, dev_w, sf);
        let dir = if rtl { -1.0 } else { 1.0 };
        if expanded {
            let stem_x = snap_guide_axis(to_screen_x(lane.own_stem_logical_x), dev_w, sf);
            let stub_top = if let Some(icon) = lane.leading_icon {
                row_mid_f + f64::from(icon.graphic_height) * 0.5 + TREE_GUIDE_PARENT_ICON_GAP_PX
            } else {
                row_mid_f + ((size + 3) / 4 + 2) as f64
            };
            if stub_top < row.bottom() as f64 {
                append_vertical_guide(paint, stem_x, stub_top, row.bottom() as f64, stroke_w, dash.as_ref(), color, clip)?;
            }
        }
        let horiz_half = (seps.horizontal / 2).max(0) as u32;
        for anc in &lane.ancestors {
            let stem_x = snap_guide_axis(to_screen_x(anc.stem_logical_x), dev_w, sf);
            if anc.is_immediate_parent {
                let target_logical = if children {
                    let arrow_visual_w = size.max(0) as f64 * 0.5;
                    let arrow_lead = f64::from(lane.expander_logical_start)
                        + (f64::from(lane.expander_logical_width) - arrow_visual_w) * 0.5;
                    arrow_lead - TREE_GUIDE_ARROW_GAP_PX - half_w
                } else {
                    let content_x = f64::from(horiz_half.saturating_add(lane.cell_indent).saturating_add(lane.first_content_inset));
                    let desired = content_x - TREE_GUIDE_LABEL_GAP_PX - half_w;
                    let min_tip = anc.stem_logical_x + TREE_GUIDE_MIN_BRANCH_RUN_PX;
                    if desired >= min_tip {
                        desired
                    } else {
                        (content_x - TREE_GUIDE_MIN_CONTENT_GAP_PX - half_w).max(anc.stem_logical_x + 1.0)
                    }
                };
                let end_x = to_screen_x(target_logical);
                let run = (end_x - stem_x) * dir;
                if anc.has_next_sibling {
                    append_vertical_guide(paint, stem_x, row.y() as f64, row.bottom() as f64, stroke_w, dash.as_ref(), color, clip)?;
                    if run > half_w + 0.5 {
                        append_horizontal_branch(paint, stem_x, end_x, mid_y, dir, stroke_w, dash.as_ref(), color, row, clip)?;
                    }
                } else if run > 0.5 {
                    append_curved_elbow(paint, stem_x, row.y() as f64, mid_y, end_x, dir, stroke_w, dash.as_ref(), color, clip)?;
                } else {
                    append_vertical_guide(paint, stem_x, row.y() as f64, mid_y, stroke_w, dash.as_ref(), color, clip)?;
                }
            } else if anc.has_next_sibling {
                append_vertical_guide(paint, stem_x, row.y() as f64, row.bottom() as f64, stroke_w, dash.as_ref(), color, clip)?;
            }
        }
        Ok(())
    }

    fn paint_editor(&self, paint: &mut CellPaint, alloc: &TreeViewAllocation, ctx: &CellRenderContext, clip: VectorClipRect) -> Result<(), ToolkitError> {
        let Some((iter, col, editor)) = self.0.editor.borrow().as_ref().map(|e| (e.iter, e.column.clone(), e.editor.clone()))
        else { return Ok(()); };
        let Some(cell) = alloc.cells.iter().find(|c| c.iter == iter && Self::same_column(&c.column, &col)) else { return Ok(()); };
        let (x, y) = self.tree_to_widget_for(alloc, cell.cell.x(), cell.cell.y())?;
        let rect = PixelRect::new(x + alloc.bounds.x(), y + alloc.bounds.y(), cell.cell.width(), cell.cell.height()).map_err(service)?;
        let img = crate::widget_paint::WidgetPaintSnapshot::capture_entry_with_context(&editor.entry(), rect, true, ctx.direction)
            .map_err(service)?
            .paint_entry(ctx.font.clone(), ctx.style, ctx.flatten, ctx.style.disabled.text)
            .map_err(service)?;
        let clips = img.clips();
        for (i, fill) in img.fills().iter().enumerate() {
            let c = clips.and_then(|cs| cs[i]).map_or(clip, |o| o.intersection(clip));
            paint.clipped_fills.push(fill.clone().with_clip(c).into());
        }
        Ok(())
    }

    pub(crate) fn invalidate_column_layout(&self, col: &TreeViewColumn) -> Result<(), ToolkitError> {
        if !self.owns_column(col) { return Err(foreign()); }
        self.0.state.borrow_mut().allocation = None;
        self.invalidate_row_cache();
        self.widget().queue_resize().map_err(service)?;
        self.widget().queue_draw().map_err(service)
    }
}

fn tree_guide_color(
    selected: bool,
    sensitive: bool,
    pal: crate::widget_paint::WidgetPaintPalette,
) -> Result<crate::color::ProfiledColor, ToolkitError> {
    let theme = crate::theme::current_theme();
    let base = match theme.variant {
        crate::theme::ThemeVariant::Light => crate::theme::ThemeColor::from_hex(TREE_GUIDE_LIGHT_COLOR),
        crate::theme::ThemeVariant::Dark => {
            theme.palette.borders.strong.mix(theme.palette.text.muted, TREE_GUIDE_DARK_TEXT_MIX)
        }
    };
    let toned = if selected {
        let mix = match theme.variant {
            crate::theme::ThemeVariant::Light => TREE_GUIDE_SELECTED_MIX_LIGHT,
            crate::theme::ThemeVariant::Dark => TREE_GUIDE_SELECTED_MIX_DARK,
        };
        base.mix(crate::theme::ThemeColor::from(pal.text), mix)
    } else {
        base
    };
    let profiled = toned.profiled_in(pal.text.profile());
    if sensitive {
        Ok(profiled)
    } else {
        crate::color::ProfiledColor::new(
            profiled.channels(),
            profiled.alpha() * TREE_GUIDE_INSENSITIVE_ALPHA,
            profiled.profile(),
        )
        .map_err(service)
    }
}

fn snap_guide_axis(center: f64, dev_w: f64, sf: f64) -> f64 {
    let dev = center * sf;
    let snapped = if (dev_w as i64) % 2 != 0 {
        dev.floor() + 0.5
    } else {
        dev.round()
    };
    snapped / sf
}

fn append_guide_stroke(
    paint: &mut CellPaint,
    path: crate::vector_path::PathBuilder,
    stroke_w: f64,
    cap: crate::vector_stroke::StrokeCap,
    dash: Option<&crate::vector_stroke::StrokeDash>,
    color: crate::color::ProfiledColor,
    clip: VectorClipRect,
) -> Result<(), ToolkitError> {
    let flatten = crate::vector_path::FlattenOptions {
        tolerance: TREE_GUIDE_FLATTEN_TOLERANCE,
        maximum_depth: TREE_GUIDE_FLATTEN_DEPTH,
    };
    let flattened = path.snapshot().flatten(flatten).map_err(service)?;
    let options = crate::vector_stroke::StrokeOptions {
        width: stroke_w,
        cap,
        join: crate::vector_stroke::StrokeJoin::Round,
        miter_limit: TREE_GUIDE_STROKE_MITER_LIMIT,
        arc_tolerance: TREE_GUIDE_STROKE_ARC_TOLERANCE,
        dash: dash.cloned(),
    };
    let stroke = crate::vector_stroke::StrokeGeometry::prepare(&flattened, &options).map_err(service)?;
    let fill = crate::vector_render::VectorFill::from_stroke(stroke, color);
    paint.clipped_fills.push(fill.with_clip(clip).into());
    Ok(())
}

fn append_vertical_guide(
    paint: &mut CellPaint,
    stem_x: f64,
    y_top: f64,
    y_bottom: f64,
    stroke_w: f64,
    dash: Option<&crate::vector_stroke::StrokeDash>,
    color: crate::color::ProfiledColor,
    clip: VectorClipRect,
) -> Result<(), ToolkitError> {
    if y_bottom <= y_top + 1.0e-4 || stroke_w <= 0.0 {
        return Ok(());
    }
    if dash.is_none() {
        let half = stroke_w * 0.5;
        return append_tree_fraction(
            paint,
            [stem_x - half, y_top, stroke_w, y_bottom - y_top],
            color,
            clip,
        );
    }
    use crate::vector_path::{PathBuilder, PathCommand, PathPoint};
    let mut path = PathBuilder::new();
    path.push(PathCommand::Move(PathPoint::new(stem_x, y_top).map_err(service)?)).map_err(service)?;
    path.push(PathCommand::Line(PathPoint::new(stem_x, y_bottom).map_err(service)?)).map_err(service)?;
    append_guide_stroke(paint, path, stroke_w, crate::vector_stroke::StrokeCap::Butt, dash, color, clip)
}

fn append_horizontal_branch(
    paint: &mut CellPaint,
    stem_x: f64,
    end_x: f64,
    mid_y: f64,
    dir: f64,
    stroke_w: f64,
    dash: Option<&crate::vector_stroke::StrokeDash>,
    color: crate::color::ProfiledColor,
    row: PixelRect,
    clip: VectorClipRect,
) -> Result<(), ToolkitError> {
    use crate::vector_path::{PathBuilder, PathCommand, PathPoint};
    let half = stroke_w * 0.5;
    let arm_clip = if dir > 0.0 {
        let left = (stem_x + half).min(row.right() as f64);
        clip.intersection(VectorClipRect::new(left, row.y() as f64, row.right() as f64, row.bottom() as f64).map_err(service)?)
    } else {
        let right = (stem_x - half).max(row.x() as f64);
        clip.intersection(VectorClipRect::new(row.x() as f64, row.y() as f64, right, row.bottom() as f64).map_err(service)?)
    };
    if arm_clip.is_empty() {
        return Ok(());
    }
    let mut path = PathBuilder::new();
    path.push(PathCommand::Move(PathPoint::new(stem_x, mid_y).map_err(service)?)).map_err(service)?;
    path.push(PathCommand::Line(PathPoint::new(end_x, mid_y).map_err(service)?)).map_err(service)?;
    append_guide_stroke(paint, path, stroke_w, crate::vector_stroke::StrokeCap::Round, dash, color, arm_clip)
}

fn append_curved_elbow(
    paint: &mut CellPaint,
    stem_x: f64,
    y_top: f64,
    mid_y: f64,
    end_x: f64,
    dir: f64,
    stroke_w: f64,
    dash: Option<&crate::vector_stroke::StrokeDash>,
    color: crate::color::ProfiledColor,
    clip: VectorClipRect,
) -> Result<(), ToolkitError> {
    use crate::vector_path::{PathBuilder, PathCommand, PathPoint};
    let horiz_len = (end_x - stem_x) * dir;
    let vert_len = (mid_y - y_top).max(0.0);
    if horiz_len <= 0.01 && vert_len <= 0.01 {
        return Ok(());
    }
    let r = TREE_GUIDE_ELBOW_RADIUS_PX.min(vert_len).min(horiz_len).max(0.0);
    let mut path = PathBuilder::new();
    path.push(PathCommand::Move(PathPoint::new(stem_x, y_top).map_err(service)?)).map_err(service)?;
    if r >= 0.5 {
        let turn_y = mid_y - r;
        if turn_y > y_top + 0.01 {
            path.push(PathCommand::Line(PathPoint::new(stem_x, turn_y).map_err(service)?)).map_err(service)?;
        }
        let turn_end_x = stem_x + dir * r;
        path.push(PathCommand::Quadratic {
            control: PathPoint::new(stem_x, mid_y).map_err(service)?,
            end: PathPoint::new(turn_end_x, mid_y).map_err(service)?,
        }).map_err(service)?;
        if (end_x - turn_end_x) * dir > 0.01 {
            path.push(PathCommand::Line(PathPoint::new(end_x, mid_y).map_err(service)?)).map_err(service)?;
        }
    } else {
        if vert_len > 0.01 {
            path.push(PathCommand::Line(PathPoint::new(stem_x, mid_y).map_err(service)?)).map_err(service)?;
        }
        if horiz_len > 0.01 {
            path.push(PathCommand::Line(PathPoint::new(end_x, mid_y).map_err(service)?)).map_err(service)?;
        }
    }
    append_guide_stroke(paint, path, stroke_w, crate::vector_stroke::StrokeCap::Round, dash, color, clip)
}

fn append_tree_fraction(
    paint: &mut CellPaint, [x, y, w, h]: [f64; 4], color: crate::color::ProfiledColor,
    clip: VectorClipRect,
) -> Result<(), ToolkitError> {
    use crate::vector_path::{FlattenOptions, PathBuilder, PathCommand, PathFillRule, PathPoint};
    let mut path = PathBuilder::new();
    for (i, (px, py)) in [(x, y), (x + w, y), (x + w, y + h), (x, y + h)].into_iter().enumerate() {
        let pt = PathPoint::new(px, py).map_err(service)?;
        path.push(if i == 0 { PathCommand::Move(pt) } else { PathCommand::Line(pt) }).map_err(service)?;
    }
    path.push(PathCommand::Close).map_err(service)?;
    let fill = crate::vector_render::VectorFill {
        path: std::sync::Arc::new(path.snapshot().flatten(FlattenOptions::default()).map_err(service)?),
        color, rule: PathFillRule::NonZero,
    };
    paint.clipped_fills.push(fill.with_clip(clip).into());
    Ok(())
}

fn append_tree_rectangle(
    paint: &mut CellPaint, rect: PixelRect, color: crate::color::ProfiledColor,
    ctx: &CellRenderContext, clip: VectorClipRect,
) -> Result<(), ToolkitError> {
    if rect.is_empty() { return Ok(()); }
    paint.clipped_fills.push(crate::widget_paint::rectangle_fill(rect, color, ctx.flatten).map_err(service)?.with_clip(clip).into());
    Ok(())
}

struct TreeLineStyle { width: f64, dashes: Option<(f64, f64)> }

impl TreeLineStyle {
    fn from_widget(widget: &WidgetState, width_prop: &str, pattern_prop: &str) -> Result<Self, ToolkitError> {
        let width = match widget.style_get_property(width_prop).map_err(service)? {
            StyleValue::Number(v) if v.is_finite() && v >= 0.0 => v.trunc(),
            _ => return Err(invalid()),
        };
        let pat = match widget.style_get_property(pattern_prop).map_err(service)? {
            StyleValue::Text(v) => v.into_bytes(),
            _ => return Err(invalid()),
        };
        let (on, off) = (f64::from(pat.first().copied().unwrap_or(0)), f64::from(pat.get(1).copied().unwrap_or(0)));
        Ok(Self { width, dashes: (on > 0.0).then_some((on, off)) })
    }

    fn stroke_dash(&self) -> Result<Option<crate::vector_stroke::StrokeDash>, ToolkitError> {
        match self.dashes {
            Some((on, off)) if on > 0.0 && off > 0.0 => {
                crate::vector_stroke::StrokeDash::new(&[on, off], 0.5).map(Some).map_err(service)
            }
            _ => Ok(None),
        }
    }
}

struct TreeNativeWindows {
    vertical: Cell<Option<i32>>,
    windows: Vec<(GdkWindow, crate::x11::X11Request)>,
}
impl Drop for TreeNativeWindows {
    fn drop(&mut self) { for (w, _) in self.windows.drain(..).rev() { let _ = w.destroy_queued(); } }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum TreeNativeUpdate { Allocate, Adjustment, PrepareMap }

struct TreeNativeScope<'a>(&'a Cell<bool>);
impl Drop for TreeNativeScope<'_> { fn drop(&mut self) { self.0.set(false); } }

fn coord_err() -> ToolkitError { ToolkitError::new(ErrorDomain::Window, ErrorKind::InvalidGeometry, "gdk window: coordinate range") }
fn worker_err(e: impl fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: worker: {e:?}")) }
fn native_missing() -> ToolkitError { ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window") }
fn native_stale() -> ToolkitError { ToolkitError::new(ErrorDomain::Native, ErrorKind::Stale, "widget native: stale operation") }

fn tree_native_coordinate(value: f64) -> Result<i32, ToolkitError> {
    let v = value.trunc();
    if !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&v) { return Err(coord_err()); }
    Ok(v as i32)
}

impl TreeView {
    fn native_scope(&self) -> Result<TreeNativeScope<'_>, ToolkitError> {
        if self.0.native_busy.replace(true) { return Err(native_stale()); }
        Ok(TreeNativeScope(&self.0.native_busy))
    }

    fn child_window_origin(&self, child: &WidgetState) -> Option<WidgetWindowOrigin> {
        let x = tree_native_coordinate(-self.get_hadjustment().get_value()).ok()?;
        let editor = self.get_edit_widget().is_some_and(|e| e.widget().shares_state_with(child));
        let y = if editor || self.0.rows.widget().shares_state_with(child) {
            i32::try_from(self.effective_header_height()).ok()?
        } else if self.0.headers.widget().shares_state_with(child) { 0 } else { return Some(WidgetWindowOrigin::default()); };
        Some(WidgetWindowOrigin { x, y })
    }

    fn native_window_set(&self) -> Result<[GdkWindow; TREE_NATIVE_WINDOW_COUNT], ToolkitError> {
        let native = self.0.native_windows.borrow();
        let native = native.as_ref().filter(|n| n.windows.len() == TREE_NATIVE_WINDOW_COUNT).ok_or_else(native_missing)?;
        Ok(std::array::from_fn(|i| native.windows[i].0.clone()))
    }

    fn set_native_vertical(&self, v: Option<i32>) {
        if let Some(n) = self.0.native_windows.borrow().as_ref() {
            n.vertical.set(v);
            self.0.vertical_origin.set(v);
        }
    }

    pub fn get_bin_window(&self) -> Option<GdkWindow> {
        if !self.widget().get_realized() { return None; }
        self.0.native_windows.borrow().as_ref()?.windows.get(TREE_NATIVE_BIN)
            .filter(|(w, _)| !w.is_destroyed()).map(|(w, _)| w.clone())
    }

    async fn create_native_windows(&self) -> Result<TreeNativeWindows, ToolkitError> {
        let widget = self.widget();
        let parent = widget.get_parent_window()?.ok_or_else(native_missing)?;
        let alloc = widget.allocation();
        if widget.get_visual().await? != parent.get_visual().await? {
            return Err(ToolkitError::new(ErrorDomain::Window, ErrorKind::Unsupported, "gdk window: unsupported visual"));
        }
        let input = widget.get_events();
        let range = |v: u32| i32::try_from(v).map_err(|_| coord_err());
        let header = range(self.0.header_extent.get())?;
        let eff_hdr = range(self.effective_header_height())?;
        let cw = self.0.state.borrow().allocation.as_ref().map_or(0, |f| f.content_width);
        let width = range(cw)?.max(alloc.width).max(1);
        let mut staged = TreeNativeWindows {
            vertical: Cell::new(Some(tree_native_coordinate(self.get_vadjustment().get_value())?)),
            windows: Vec::with_capacity(TREE_NATIVE_WINDOW_COUNT),
        };
        let specs = [
            (GdkRectangle { width: alloc.width.max(1), height: alloc.height.max(1), ..alloc }, GdkEventMask::VISIBILITY_NOTIFY),
            (GdkRectangle { x: 0, y: eff_hdr, width, height: alloc.height.max(1) }, input.union(TREE_NATIVE_BIN_EVENTS)),
            (GdkRectangle { x: 0, y: 0, width, height: header.max(1) }, input.union(TREE_NATIVE_HEADER_EVENTS)),
        ];
        for (idx, (geom, events)) in specs.into_iter().enumerate() {
            let np = if idx == TREE_NATIVE_MAIN { &parent } else { &staged.windows[TREE_NATIVE_MAIN].0 };
            let created = parent.native_display().create_child_logical(np, geom, events, false).await?;
            staged.windows.push((created.window, created.request));
        }
        Ok(staged)
    }

    fn realize_native(&self) -> Result<(), ToolkitError> {
        let _scope = self.native_scope()?;
        let widget = self.widget();
        let parent = widget.get_parent_window()?.ok_or_else(native_missing)?;
        let native = parent.native_display().worker().wait_native(self.create_native_windows()).map_err(worker_err)??;
        let _ = self.0.native_windows.replace(Some(native));
        let wins = self.native_window_set()?;
        widget.set_realized(true)?;
        for w in &wins { widget.register_window(w.clone())?; }
        widget.set_window(Some(wins[TREE_NATIVE_MAIN].clone()))?;
        self.0.rows.widget().set_parent_window(Some(wins[TREE_NATIVE_BIN].clone()))?;
        self.0.headers.widget().set_parent_window(Some(wins[TREE_NATIVE_HEADER].clone()))?;
        if let Some(ed) = self.get_edit_widget() { ed.widget().set_parent_window(Some(wins[TREE_NATIVE_BIN].clone()))?; }
        self.sync_vertical_origin();
        Ok(())
    }

    fn update_native_geometry(&self, update: TreeNativeUpdate) -> Result<(), ToolkitError> {
        let w = self.widget();
        if !w.get_realized() || (self.0.native_windows.borrow().is_none() && w.in_raster_toplevel()) { return Ok(()); }
        let _scope = self.native_scope()?;
        let wins = self.native_window_set()?;
        let mut reqs = Vec::new();
        wins[TREE_NATIVE_MAIN].native_display().worker()
            .wait_native(self.sync_native_geometry(&wins, update, &mut reqs)).map_err(worker_err)?
    }

    async fn sync_native_geometry(
        &self, wins: &[GdkWindow; TREE_NATIVE_WINDOW_COUNT], update: TreeNativeUpdate,
        reqs: &mut Vec<crate::x11::X11Request>,
    ) -> Result<(), ToolkitError> {
        let w = self.widget();
        let a = w.allocation();
        let range = |v: i64| i32::try_from(v).map_err(|_| coord_err());
        let x = tree_native_coordinate(-self.get_hadjustment().get_value())?;
        let vpos = tree_native_coordinate(self.get_vadjustment().get_value())?;
        let prev = self.0.native_windows.borrow().as_ref().and_then(|n| n.vertical.get());
        let delta = range(i64::from(prev.unwrap_or(vpos)) - i64::from(vpos))?;
        let cw = self.0.state.borrow().allocation.as_ref().map_or(0, |f| f.content_width);
        let width = range(i64::from(cw))?.max(a.width).max(1);
        let hh = range(i64::from(self.0.header_extent.get()))?;
        let hvis = self.get_headers_visible();
        let eff_h = if hvis { hh } else { 0 };
        let bh = range((i64::from(a.height) - i64::from(eff_h)).max(1))?;
        if update != TreeNativeUpdate::Adjustment {
            reqs.push(wins[TREE_NATIVE_MAIN].move_resize(f64::from(a.x), f64::from(a.y), f64::from(a.width.max(1)), f64::from(a.height.max(1))).await?);
        }
        for (idx, y, h) in [(TREE_NATIVE_BIN, eff_h, bh), (TREE_NATIVE_HEADER, 0, hh.max(1))] {
            let req = if update == TreeNativeUpdate::Adjustment {
                wins[idx].move_window(f64::from(x), f64::from(y)).await?
            } else {
                wins[idx].move_resize(f64::from(x), f64::from(y), f64::from(width), f64::from(h)).await?
            };
            reqs.push(req);
        }
        if delta != 0 {
            if let Err(e) = wins[TREE_NATIVE_BIN].scroll(0, delta).await {
                self.set_native_vertical(None);
                return Err(e.into());
            }
        }
        self.set_native_vertical(Some(vpos));
        if update == TreeNativeUpdate::Allocate {
            if hvis && w.get_mapped() { wins[TREE_NATIVE_HEADER].show().await?; }
            else if !hvis { reqs.push(wins[TREE_NATIVE_HEADER].hide().await?); }
        }
        Ok(())
    }

    async fn map_native(&self) -> Result<Option<crate::x11::X11Request>, ToolkitError> {
        let first = self.show_native_windows().await?;
        self.widget().set_mapped(true)?;
        let _ = self.flush_pending_scroll();
        Ok(first)
    }

    async fn show_native_windows(&self) -> Result<Option<crate::x11::X11Request>, ToolkitError> {
        let _scope = self.native_scope()?;
        let wins = self.native_window_set()?;
        let mut reqs = Vec::new();
        self.sync_native_geometry(&wins, TreeNativeUpdate::PrepareMap, &mut reqs).await?;
        let rows = self.0.rows.widget();
        if rows.is_visible() && rows.is_child_visible() && !rows.get_mapped() { reqs.extend(rows.map().await?); }
        for idx in [TREE_NATIVE_BIN, TREE_NATIVE_HEADER, TREE_NATIVE_MAIN] {
            if idx == TREE_NATIVE_HEADER {
                if !self.get_headers_visible() { continue; }
                let hdrs = self.0.headers.widget();
                if hdrs.is_visible() && hdrs.is_child_visible() && !hdrs.get_mapped() { reqs.extend(hdrs.map().await?); }
            }
            wins[idx].show().await?;
        }
        Ok(reqs.first().copied())
    }

    async fn unrealize_native(&self) -> Result<Option<crate::x11::X11Request>, ToolkitError> {
        let _scope = self.native_scope()?;
        let widget = self.widget();
        let wins = self.native_window_set()?;
        let mut reqs = Vec::new();
        for child in OwnedWidget::new(self.clone()).all_children()? {
            let cs = child.widget_state();
            if cs.get_realized() { reqs.extend(cs.unrealize().await?); }
        }
        for idx in [TREE_NATIVE_BIN, TREE_NATIVE_HEADER] {
            if widget.owns_registered_window(&wins[idx]) { widget.unregister_window(&wins[idx])?; }
            reqs.extend(wins[idx].destroy().await?);
        }
        reqs.extend(widget.unrealize_default().await?);
        for (child, win) in [(self.0.rows.widget(), &wins[TREE_NATIVE_BIN]), (self.0.headers.widget(), &wins[TREE_NATIVE_HEADER])] {
            if !child.get_realized() && child.get_parent_window()?.is_some_and(|n| n.shares_object_with(win)) {
                child.set_parent_window(None)?;
            }
        }
        let _ = self.0.native_windows.take();
        self.sync_vertical_origin();
        Ok(reqs.first().copied())
    }
}

struct TreeViewWidgetClass { parent: Rc<dyn WidgetClass>, view: Rc<RefCell<Weak<ViewInner>>> }

fn drawing_error(e: impl std::error::Error + 'static) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(e)))
}
fn native_class_error(e: impl std::error::Error + 'static) -> ToolkitError {
    ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("widget class: native: {:?}", Box::new(e)))
}
fn class_stale() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget class: stale operation") }

impl TreeViewWidgetClass {
    fn view(&self) -> Option<TreeView> { self.view.borrow().upgrade().map(TreeView) }

    fn draw_frame(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> {
        let view = self.view().ok_or_else(class_stale)?;
        let mut frame = view.0.frame.borrow().clone().ok_or_else(|| drawing_error(no_alloc()))?;
        // Reuse the layout when switching themes, but refresh its cell colors.
        let generation = crate::theme::theme_generation();
        if frame.theme_generation != generation {
            frame.context = view.layout_context().map_err(drawing_error)?;
            frame.theme_generation = generation;
            view.0.frame.replace(Some(frame.clone()));
        }
        let actual = draw.widget.allocation();
        if frame.bounds.x() != i64::from(actual.x) || frame.bounds.y() != i64::from(actual.y)
            || i64::from(frame.bounds.width()) != i64::from(actual.width)
            || i64::from(frame.bounds.height()) != i64::from(actual.height)
        { return Err(class_stale()); }
        let wins = if draw.widget.get_realized()
            && (!draw.widget.in_raster_toplevel() || view.0.native_windows.borrow().is_some())
        {
            Some(view.native_window_set().map_err(native_class_error)?)
        } else {
            None
        };
        let target = draw.context.target_window()?;
        let is_target = |idx: usize| target.as_ref().is_none_or(|t| wins.as_ref().is_some_and(|ws| ws[idx].shares_object_with(t)));
        let mut ctx = frame.context.clone();
        ctx.widget = draw.widget.clone();
        ctx.has_focus = draw.widget.has_focus();
        ctx.direction = draw.widget.direction();
        ctx.state = crate::widget_path::WidgetPathState::from_bits(draw.widget.get_state_flags().bits()).map_err(drawing_error)?;
        let pal = if draw.widget.is_effectively_sensitive() { ctx.style.normal } else { ctx.style.disabled };
        if is_target(TREE_NATIVE_BIN) {
            let alloc = view.stored_layout().map_err(drawing_error)?;
            let rect = PixelRect::new(
                alloc.bounds.x(), alloc.bounds.y() + i64::from(alloc.header_height),
                alloc.bounds.width(), alloc.bounds.height().saturating_sub(alloc.header_height),
            ).map_err(drawing_error)?;
            let clip = VectorClipRect::from_rect(rect).map_err(drawing_error)?;
            let mut paint = CellPaint::default();
            append_tree_rectangle(&mut paint, rect, pal.background, &ctx, clip).map_err(drawing_error)?;
            draw.context.paint_vector_paints(&paint.clipped_fills).map_err(drawing_error)?;
            if let Some(damage) = rect.intersection(draw.context.clip) && view.get_model().is_some() {
                let mut bin = draw.context.clone();
                bin.clip = damage;
                let cells = view.render_region(&ctx, Some(&bin)).map_err(drawing_error)?;
                for batch in cells.clipped_fills.chunks(crate::vector_render::MAX_VECTOR_FILL_JOBS) {
                    bin.paint_vector_paints(batch).map_err(drawing_error)?;
                }
            }
            self.draw_bin_children(&view, &draw.context, &frame)?;
        } else if is_target(TREE_NATIVE_MAIN) {
            let clip = VectorClipRect::from_rect(frame.bounds).map_err(drawing_error)?;
            let mut paint = CellPaint::default();
            append_tree_rectangle(&mut paint, frame.bounds, pal.background, &ctx, clip).map_err(drawing_error)?;
            draw.context.paint_vector_paints(&paint.clipped_fills).map_err(drawing_error)?;
        }
        if is_target(TREE_NATIVE_HEADER) && view.get_headers_visible() {
            let shift = tree_native_coordinate(-view.get_hadjustment().get_value()).map_err(native_class_error)?;
            let header_clip = PixelRect::new(
                frame.bounds.x(), frame.bounds.y(), frame.bounds.width(),
                view.effective_header_height().min(frame.bounds.height()),
            ).map_err(drawing_error)?;
            if let Some(vis_clip) = draw.context.clip.intersection(header_clip) {
                let mut hctx = draw.context.translated(i64::from(shift) + frame.bounds.x(), frame.bounds.y()).map_err(drawing_error)?;
                let shifted_clip = PixelRect::new(
                    vis_clip.x() - i64::from(shift) - frame.bounds.x(),
                    vis_clip.y() - frame.bounds.y(),
                    vis_clip.width(),
                    vis_clip.height(),
                ).map_err(drawing_error)?;
                hctx.clip = hctx.clip.intersection(shifted_clip).unwrap_or(shifted_clip);
                for col in view.get_columns() {
                    let hdr = col.header();
                    if col.get_visible() && hdr.widget().is_drawable() { hdr.widget().draw_checked(&hctx)?; }
                }
            }
        }
        Ok(false)
    }

    fn draw_bin_children(&self, view: &TreeView, draw_ctx: &crate::widget::WidgetDrawContext, frame: &TreeViewFrame) -> Result<(), ToolkitError> {
        let Some(ed) = view.get_edit_widget().map(|e| e.widget()) else { return Ok(()); };
        if !ed.is_visible() || !ed.get_mapped() { return Ok(()); }
        let Some(o) = view.child_window_origin(&ed) else { return Ok(()); };
        let ctx = draw_ctx.translated(frame.bounds.x() + i64::from(o.x), frame.bounds.y() + i64::from(o.y)).map_err(drawing_error)?;
        ed.draw_checked(&ctx).map(drop)
    }

    fn measure(&self, axis: WidgetLayoutAxis) -> WidgetAxisSize {
        let Some(view) = self.view() else { return UNMEASURED; };
        match view.preferred_size(axis).and_then(|s| i32::try_from(s).map_err(|_| invalid())) {
            Ok(size) => WidgetAxisSize { minimum: size, natural: size },
            Err(_) => UNMEASURED,
        }
    }
}

const UNMEASURED: WidgetAxisSize = WidgetAxisSize { minimum: -1, natural: -1 };

impl WidgetClass for TreeViewWidgetClass {
    fn draw(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError> { self.draw_frame(draw) }

    fn grab_focus(&self, widget: &WidgetState) -> Result<bool, WidgetError> {
        let grabbed = self.parent.grab_focus(widget)?;
        if let Some(v) = self.view() { let _ = v.focus_to_cursor(); }
        Ok(grabbed)
    }

    fn raster_child_window_origin(&self, _: &WidgetState, child: &WidgetState) -> Option<WidgetWindowOrigin> {
        self.view()?.child_window_origin(child)
    }
    fn realize(&self, _: &WidgetState) -> Result<(), ToolkitError> { self.view().ok_or_else(native_stale)?.realize_native() }
    fn map<'a>(&'a self, _: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move { self.view().ok_or_else(native_stale)?.map_native().await })
    }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { Box::pin(w.unmap_container_default()) }
    fn unrealize<'a>(&'a self, _: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move { self.view().ok_or_else(native_stale)?.unrealize_native().await })
    }
    fn destroy(&self, widget: &WidgetState) {
        if let Some(v) = self.view() {
            v.retire_view_owners();
            let _ = v.0.native_windows.take();
            v.disconnect_view_handlers();
        }
        self.parent.destroy(widget);
    }

    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode { WidgetRequestMode::ConstantSize }
    fn preferred_size(&self, _: &WidgetState, axis: WidgetLayoutAxis, _: i32) -> WidgetAxisSize { self.measure(axis) }
    fn get_preferred_height_and_baseline_for_width(&self, _: &WidgetState, _: i32) -> (WidgetAxisSize, WidgetBaselines) {
        (self.measure(WidgetLayoutAxis::Vertical), WidgetBaselines { minimum: -1, natural: -1 })
    }
    fn adjust_size_request(&self, w: &WidgetState, a: WidgetLayoutAxis, r: WidgetAxisSize) -> Result<WidgetAxisSize, ToolkitError> {
        self.parent.adjust_size_request(w, a, r)
    }
    fn adjust_size_allocation(&self, w: &WidgetState, a: WidgetLayoutAxis, al: WidgetAxisAllocation) -> Result<WidgetAxisAllocation, ToolkitError> {
        self.parent.adjust_size_allocation(w, a, al)
    }
    fn adjust_baseline_request(&self, w: &WidgetState, b: WidgetBaselines) -> Result<WidgetBaselines, ToolkitError> {
        self.parent.adjust_baseline_request(w, b)
    }
    fn adjust_baseline_allocation(&self, w: &WidgetState, b: i32) -> Result<i32, ToolkitError> {
        self.parent.adjust_baseline_allocation(w, b)
    }
    fn size_allocate(&self, w: &WidgetState, alloc: GdkRectangle, baseline: i32) -> Result<(), ToolkitError> {
        self.parent.size_allocate(w, alloc, baseline)?;
        let view = self.view().ok_or_else(class_stale)?;
        if view.allocate_for_widget(alloc).map_err(drawing_error)? { return Ok(()); }
        view.update_native_geometry(TreeNativeUpdate::Allocate).map_err(native_class_error)
    }
    fn focus(&self, req: &WidgetFocusRequest) -> Result<bool, WidgetError> {
        let Some(v) = self.view() else { return Ok(false); };
        v.focus_class(req.direction).map_err(|_| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Unavailable, "widget: hierarchy unavailable"))
    }
    fn key_press_event(&self, event: &WidgetEvent) -> bool {
        let Some(v) = self.view() else { return self.parent.key_press_event(event); };
        v.with_search_device(event.event.get_device().as_ref(), || {
            self.parent.key_press_event(event) || v.search_keypress_after_bindings(&event.event).unwrap_or(false)
        })
    }
}

fn retire_tree_search_data(data: Option<Rc<dyn Any>>, destroy: Option<TreeSearchDestroyFunction>) {
    if let Some(d) = destroy { d(data.as_deref()); }
}

fn tree_search_equal_default(model: &ColumnModel, col: usize, key: &str, iter: &ColumnIter, _: Option<&dyn Any>) -> bool {
    let matched = || -> Result<bool, ToolkitError> {
        let val = model.get_value(iter, col).map_err(service)?;
        let Some(text) = model.transform_to_string(&val).map_err(service)? else { return Ok(false); };
        let fold = crate::unicode_normalization::compatibility_casefold;
        Ok(fold(&text).starts_with(&fold(key)))
    };
    !matched().unwrap_or(false)
}

fn tree_search_equal_closure(model: &ColumnModel, col: usize, key: &str, iter: &ColumnIter, data: Option<&dyn Any>) -> bool {
    let d = data.and_then(|d| d.downcast_ref::<TreeSearchClosureData>()).expect("search closure userdata");
    (d.callback)(model, col, key, iter)
}

struct TreeSearchKeyController(WeakTreeView);
impl EventControllerClass for TreeSearchKeyController {
    fn handle_event(&self, _: &EventController, event: &GdkEvent) -> Result<bool, ControllerError> {
        if event.get_event_type() != GdkEventType::KeyPress { return Ok(false); }
        let GdkEventPayload::Key { keyval, hardware_keycode, state, .. } = event.payload() else { return Ok(false); };
        let view = self.0.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Input, ErrorKind::InvalidArgument, "controller: expired"))?;
        let Some(popup) = view.visible_search_popup() else { return Ok(false); };
        *popup.focus_device.borrow_mut() = event.get_device().as_ref().map(GdkDevice::downgrade);
        let key = ControllerKeyEvent { keyval: *keyval, keycode: *hardware_keycode, state: *state };
        Ok(view.search_popup_key(&popup, &key).unwrap_or(false))
    }
}

fn event_point(event: &GdkEvent) -> Result<Option<(i64, i64)>, ToolkitError> {
    let Some(pt) = event.get_coords() else { return Ok(None); };
    if !pt.x.is_finite() || !pt.y.is_finite() { return Err(invalid()); }
    Ok(Some((pt.x as i64, pt.y as i64)))
}

pub(crate) fn view_event_point(view: &TreeView, event: &GdkEvent) -> Result<Option<(i64, i64)>, ToolkitError> {
    let Some((x, y)) = event_point(event)? else { return Ok(None); };
    let on_bin = event.get_window().is_some_and(|w| view.get_bin_window().is_some_and(|b| w.native_id() == u64::from(b.native_window().id())));
    if on_bin { return view.convert_bin_window_to_widget_coords(x, y).map(Some); }
    Ok(Some((x, y)))
}

struct TreePointerController(WeakTreeView);

const TREE_BINDING_MODIFIERS: u32 = ACCEL_SHIFT | ACCEL_CONTROL | ACCEL_ALT | ACCEL_SUPER | ACCEL_HYPER;

fn tree_key_binding(event: &GdkEvent) -> Option<(TreeViewAction, TreeViewActionArguments)> {
    let GdkEventPayload::Key { keyval, state, .. } = event.payload() else { return None; };
    let mods = state & TREE_BINDING_MODIFIERS;
    let (shift, ctrl) = (mods & ACCEL_SHIFT != 0, mods & ACCEL_CONTROL != 0);
    let plain_or = |allowed: &[u32]| mods == 0 || allowed.contains(&mods);
    let plain = TreeViewActionArguments::default();
    let mv = |step, count| Some((TreeViewAction::MoveCursor, TreeViewActionArguments { step, count, extend_selection: shift, modify_selection: ctrl, ..plain }));
    let exp = |logical, expand, open_all| Some((TreeViewAction::ExpandCollapseCursorRow, TreeViewActionArguments { logical, expand, open_all, ..plain }));
    let all = [ACCEL_SHIFT, ACCEL_CONTROL, ACCEL_SHIFT | ACCEL_CONTROL];
    match *keyval {
        0xff52 | 0xff97 if plain_or(&all) => mv(TreeMovementStep::DisplayLines, -1),
        0xff54 | 0xff99 if plain_or(&all) => mv(TreeMovementStep::DisplayLines, 1),
        0x70 if mods == ACCEL_CONTROL => mv(TreeMovementStep::DisplayLines, -1),
        0x6e if mods == ACCEL_CONTROL => mv(TreeMovementStep::DisplayLines, 1),
        0xff50 | 0xff95 if plain_or(&all) => mv(TreeMovementStep::BufferEnds, -1),
        0xff57 | 0xff9c if plain_or(&all) => mv(TreeMovementStep::BufferEnds, 1),
        0xff55 | 0xff9a if plain_or(&all) => mv(TreeMovementStep::Pages, -1),
        0xff56 | 0xff9b if plain_or(&all) => mv(TreeMovementStep::Pages, 1),
        0xff53 | 0xff98 if plain_or(&[ACCEL_CONTROL]) => mv(TreeMovementStep::VisualPositions, 1),
        0xff51 | 0xff96 if plain_or(&[ACCEL_CONTROL]) => mv(TreeMovementStep::VisualPositions, -1),
        0xff53 | 0xff98 if shift && mods & !(ACCEL_SHIFT | ACCEL_CONTROL) == 0 => exp(false, true, true),
        0xff51 | 0xff96 if shift && mods & !(ACCEL_SHIFT | ACCEL_CONTROL) == 0 => exp(false, false, true),
        0x20 | 0xff80 if mods == ACCEL_CONTROL => Some((TreeViewAction::ToggleCursorRow, plain)),
        0x20 | 0xff80 if plain_or(&[ACCEL_SHIFT]) => Some((TreeViewAction::SelectCursorRow, TreeViewActionArguments { start_editing: true, ..plain })),
        0xff0d | 0xfe34 | 0xff8d if mods == 0 => Some((TreeViewAction::SelectCursorRow, TreeViewActionArguments { start_editing: true, ..plain })),
        0x61 | 0x2f if mods == ACCEL_CONTROL => Some((TreeViewAction::SelectAll, plain)),
        0x41 if mods == ACCEL_SHIFT | ACCEL_CONTROL => Some((TreeViewAction::UnselectAll, plain)),
        0x5c if mods == ACCEL_CONTROL => Some((TreeViewAction::UnselectAll, plain)),
        0x2b if mods & !ACCEL_SHIFT == 0 => exp(true, true, false),
        0x2a if mods & !ACCEL_SHIFT == 0 => exp(true, true, true),
        0xffaa if mods == 0 => exp(true, true, true),
        0xffab if mods == 0 => exp(true, true, false),
        0xffab if mods == ACCEL_SHIFT => exp(true, true, true),
        0x2f | 0xffaf | 0x2d | 0xffad if mods == 0 => exp(true, false, false),
        0x2d | 0xffad if mods == ACCEL_SHIFT => exp(true, false, true),
        0xff08 if plain_or(&[ACCEL_CONTROL]) => Some((TreeViewAction::SelectCursorParent, TreeViewActionArguments { modify_selection: ctrl, ..plain })),
        _ => None,
    }
}

impl EventControllerClass for TreePointerController {
    fn set_runtime_timing(&self, _: &EventController, svc: WeakRuntimeTimingService) -> Result<(), ControllerError> {
        let view = self.0.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Input, ErrorKind::InvalidArgument, "controller: expired"))?;
        let _ = view.bind_hover_timing(svc);
        Ok(())
    }

    fn handle_event(&self, _: &EventController, event: &GdkEvent) -> Result<bool, ControllerError> {
        let Some(view) = self.0.upgrade() else { return Ok(false); };
        let search_key = event.get_keyval().is_some_and(|v| v == u32::from('f') || v == u32::from('F'))
            && event.get_state().is_some_and(|s| s & !(ACCEL_LOCK | ACCEL_MOD2) == ACCEL_CONTROL);
        let res = (|| match event.get_event_type() {
            GdkEventType::KeyPress if search_key => view.with_search_device(event.get_device().as_ref(), || {
                view.dispatch_action(TreeViewAction::StartInteractiveSearch, TreeViewActionArguments::default())
            }),
            GdkEventType::KeyPress => match tree_key_binding(event) {
                Some((a, args)) => view.dispatch_action(a, args),
                None => Ok(false),
            },
            GdkEventType::ButtonPress | GdkEventType::DoubleButtonPress if event.get_button() == Some(1) => {
                let Some((x, y)) = view_event_point(&view, event)? else { return Ok(false); };
                let double = event.get_event_type() == GdkEventType::DoubleButtonPress;
                view.press_row(TreeRowPress { x, y, state: event.get_state().unwrap_or(0), time: event.get_time(), double })
            }
            _ => Ok(false),
        })();
        Ok(res.unwrap_or(false))
    }

    fn reset(&self, _: &EventController) -> Result<(), ControllerError> {
        if let Some(v) = self.0.upgrade() { v.end_header_resize(); }
        Ok(())
    }
}

struct TreeColumnReorder { left: Option<TreeViewColumn>, right: Option<TreeViewColumn>, left_align: i64, right_align: i64 }
struct TreeColumnDrag { column: TreeViewColumn, press: (i64, i64), active: bool, slots: Vec<TreeColumnReorder>, current: Option<usize> }
#[derive(Clone)]
struct TreeHeaderResize { column: TreeViewColumn, origin_x: i64, original_width: i32, direction: WidgetLayoutDirection }

impl TreeView {
    fn header_resize_column_at(&self, x: i64, y: i64) -> Result<Option<(TreeViewColumn, WidgetLayoutDirection)>, ToolkitError> {
        if !self.get_headers_visible() { return Ok(None); }
        let alloc = self.allocation()?;
        if y < 0 || y >= i64::from(alloc.header_height) { return Ok(None); }
        let dir = self.0.frame.borrow().as_ref().map(|f| f.context.direction).ok_or_else(no_alloc)?;
        let tx = x + i64::from(whole_pixel(self.get_hadjustment().get_value())?);
        for c in self.get_columns() {
            if !c.get_visible() || !c.get_resizable() { continue; }
            let edge = i64::from(c.get_x_offset()) + if dir == WidgetLayoutDirection::RightToLeft { 0 } else { i64::from(c.get_width()) };
            if tx.abs_diff(edge) <= TREE_HEADER_RESIZE_EDGE_WIDTH as u64 { return Ok(Some((c, dir))); }
        }
        Ok(None)
    }

    fn autosize_header_column_at(&self, x: i64, y: i64) -> Result<bool, ToolkitError> {
        let Some((col, _)) = self.header_resize_column_at(x, y)? else { return Ok(false); };
        if col.get_sizing() == TreeColumnSizing::Autosize { return Ok(false); }
        self.end_header_resize();
        col.set_fixed_width(-1).map_err(service)?;
        col.set_expand(false);
        col.mark_cell_sizes_dirty().map_err(service)?;
        self.invalidate_column_layout(&col)?;
        Ok(true)
    }

    fn update_header_cursor(&self, x: i64, y: i64) -> Result<(), ToolkitError> {
        let over = self.header_resize_active() || self.header_resize_column_at(x, y)?.is_some();
        if self.0.header_cursor.get() == over || !self.widget().get_realized() { return Ok(()); }
        let Ok(wins) = self.native_window_set() else { return Ok(()); };
        let win = wins[TREE_NATIVE_HEADER].clone();
        let cursor = if over {
            Some(crate::gdk_desktop::GdkCursor::new_from_name(
                &win.get_display(), "col-resize", &crate::gdk_desktop::GdkCursorTheme::default(),
            ).map_err(service)?)
        } else { None };
        let target = win.clone();
        win.native_display().worker().wait_native(async move { target.set_cursor(cursor.as_ref()).await })
            .map_err(service)?.map_err(service)?;
        self.0.header_cursor.set(over);
        Ok(())
    }

    fn begin_column_drag_at(&self, x: i64, y: i64) -> Result<bool, ToolkitError> {
        if !self.get_headers_visible() || self.header_resize_active() { return Ok(false); }
        let alloc = self.allocation()?;
        if y < 0 || y >= i64::from(alloc.header_height) { return Ok(false); }
        let tx = x + i64::from(whole_pixel(self.get_hadjustment().get_value())?);
        let Some(col) = self.get_columns().into_iter().find(|c| {
            let s = i64::from(c.get_x_offset());
            c.get_visible() && c.get_reorderable() && s <= tx && tx < s + i64::from(c.get_width())
        }) else { return Ok(false); };
        *self.0.column_drag.borrow_mut() = Some(TreeColumnDrag { column: col, press: (x, y), active: false, slots: Vec::new(), current: None });
        Ok(true)
    }

    fn update_column_drag(&self, x: i64, y: i64) -> Result<bool, ToolkitError> {
        let Some((col, press, active)) = self.0.column_drag.borrow().as_ref().map(|d| (d.column.clone(), d.press, d.active))
        else { return Ok(false); };
        if !active {
            if !self.widget().drag_check_threshold(narrow(press.0)?, narrow(press.1)?, narrow(x)?, narrow(y)?).map_err(service)? {
                return Ok(false);
            }
            let slots = self.column_drag_slots(&col)?;
            if slots.is_empty() { self.0.column_drag.take(); return Ok(false); }
            if let Some(d) = self.0.column_drag.borrow_mut().as_mut() { d.active = true; d.slots = slots; }
        }
        let tx = x + i64::from(whole_pixel(self.get_hadjustment().get_value())?);
        if let Some(d) = self.0.column_drag.borrow_mut().as_mut() {
            d.current = d.slots.iter().position(|s| tx >= s.left_align && tx < s.right_align);
        }
        self.widget().queue_draw().map_err(service)?;
        Ok(true)
    }

    fn end_column_drag(&self) -> Result<bool, ToolkitError> {
        let Some(drag) = self.0.column_drag.take() else { return Ok(false); };
        if !drag.active { return Ok(false); }
        self.widget().queue_draw().map_err(service)?;
        let Some(slot) = drag.current.and_then(|i| drag.slots.get(i)) else { return Ok(true); };
        if !slot.left.as_ref().is_some_and(|l| Self::same_column(l, &drag.column)) {
            self.move_column_after(&drag.column, slot.left.as_ref())?;
        }
        Ok(true)
    }

    fn column_drag_slots(&self, col: &TreeViewColumn) -> Result<Vec<TreeColumnReorder>, ToolkitError> {
        let alloc = self.allocation()?;
        let mut cols = self.get_columns();
        if self.widget().direction() == WidgetLayoutDirection::RightToLeft { cols.reverse(); }
        let (mut slots, mut left) = (Vec::new(), None);
        for cur in cols.into_iter().filter(TreeViewColumn::get_visible) {
            slots.push(TreeColumnReorder { left: left.clone(), right: Some(cur.clone()), left_align: 0, right_align: 0 });
            left = Some(cur);
        }
        slots.push(TreeColumnReorder { left, right: None, left_align: 0, right_align: 0 });
        let own_only = slots.len() == 2
            && slots[0].right.as_ref().is_some_and(|r| Self::same_column(r, col))
            && slots[1].left.as_ref().is_some_and(|l| Self::same_column(l, col));
        if slots.len() < 2 || own_only { return Ok(Vec::new()); }
        let dead = TREE_COLUMN_DRAG_DEAD_MULTIPLIER * i64::from(alloc.header_height);
        let hw = i64::from(alloc.content_width.max(alloc.bounds.width()));
        let mut edge = -dead;
        for i in 0..slots.len() {
            slots[i].left_align = edge;
            edge = match (slots[i].right.as_ref(), slots.get(i + 1)) {
                (Some(r), Some(next)) => {
                    let l = next.left.as_ref().ok_or_else(invalid)?;
                    (i64::from(l.get_x_offset()) + i64::from(l.get_width()) + i64::from(r.get_x_offset())) / 2
                }
                _ => hw + dead,
            };
            slots[i].right_align = edge;
        }
        Ok(slots)
    }

    fn paint_column_drag(&self, paint: &mut CellPaint, alloc: &TreeViewAllocation, ctx: &CellRenderContext) -> Result<(), ToolkitError> {
        let boundary = {
            let drag = self.0.column_drag.borrow();
            let Some(slot) = drag.as_ref().filter(|d| d.active).and_then(|d| d.current.and_then(|i| d.slots.get(i)))
            else { return Ok(()); };
            match (&slot.right, &slot.left) {
                (Some(r), _) => i64::from(r.get_x_offset()),
                (None, Some(l)) => i64::from(l.get_x_offset()) + i64::from(l.get_width()),
                (None, None) => return Ok(()),
            }
        };
        if alloc.header_height == 0 { return Ok(()); }
        let x = boundary - i64::from(whole_pixel(self.get_hadjustment().get_value())?) - i64::from(TREE_COLUMN_DROP_MARKER_WIDTH / 2);
        let hdr = PixelRect::new(alloc.bounds.x(), alloc.bounds.y(), alloc.bounds.width(), alloc.header_height).map_err(service)?;
        let clip = VectorClipRect::from_rect(hdr).map_err(service)?;
        let marker = PixelRect::new(alloc.bounds.x() + x, alloc.bounds.y(), TREE_COLUMN_DROP_MARKER_WIDTH, alloc.header_height).map_err(service)?;
        append_tree_rectangle(paint, marker, ctx.style.normal.border, ctx, clip)
    }

    fn header_resize_active(&self) -> bool { self.0.header_resize.borrow().is_some() }
    fn end_header_resize(&self) -> bool { self.0.header_resize.take().is_some() }

    fn begin_header_resize_at(&self, x: i64, y: i64) -> Result<bool, ToolkitError> {
        self.widget().ensure_interactive().map_err(service)?;
        if self.header_resize_active() { return Ok(false); }
        let Some((col, direction)) = self.header_resize_column_at(x, y)? else { return Ok(false); };
        let original_width = col.get_width();
        *self.0.header_resize.borrow_mut() = Some(TreeHeaderResize { column: col, origin_x: x, original_width, direction });
        self.0.column_drag.take();
        Ok(true)
    }

    fn update_header_resize(&self, x: i64) -> Result<(), ToolkitError> {
        let drag = self.0.header_resize.borrow().clone().ok_or_else(no_alloc)?;
        let res = (|| {
            if !drag.column.get_resizable() || !drag.column.get_visible() || !self.get_headers_visible() || !self.owns_column(&drag.column) {
                return Err(invalid());
            }
            let delta = x - drag.origin_x;
            let w = match drag.direction {
                WidgetLayoutDirection::LeftToRight => i64::from(drag.original_width) + delta,
                WidgetLayoutDirection::RightToLeft => i64::from(drag.original_width) - delta,
            };
            drag.column.set_fixed_width(narrow(w.max(0))?).map_err(service)?;
            drag.column.set_expand(false);
            let frame = self.0.frame.borrow().clone().ok_or_else(no_alloc)?;
            self.layout_frame(&frame)?;
            Ok(())
        })();
        if res.is_err() { self.end_header_resize(); }
        res
    }
}

struct TreeHeaderResizeController(WeakTreeView);

impl crate::concurrency::AsTaskScope for TreeView {
    fn as_task_scope(&self) -> crate::concurrency::TaskScope { self.widget().task_scope() }
}

impl EventControllerClass for TreeHeaderResizeController {
    fn handle_event(&self, _: &EventController, event: &GdkEvent) -> Result<bool, ControllerError> {
        let Some(v) = self.0.upgrade() else { return Ok(false); };
        let res = (|| match event.get_event_type() {
            GdkEventType::ButtonRelease if event.get_button() == Some(1) => {
                let dragged = v.end_column_drag()?;
                Ok(v.end_header_resize() || dragged)
            }
            GdkEventType::GrabBroken => { v.0.column_drag.take(); Ok(v.end_header_resize()) }
            GdkEventType::DoubleButtonPress if event.get_button() == Some(1) => {
                match event_point(event)? { Some((x, y)) => v.autosize_header_column_at(x, y), None => Ok(false) }
            }
            GdkEventType::ButtonPress if event.get_button() == Some(1) => match event_point(event)? {
                Some((x, y)) => {
                    if v.begin_header_resize_at(x, y)? { return Ok(true); }
                    v.begin_column_drag_at(x, y)?;
                    Ok(false)
                }
                None => Ok(false),
            },
            GdkEventType::MotionNotify if v.header_resize_active() => {
                let Some((x, _)) = event_point(event)? else { return Ok(false); };
                v.update_header_resize(x)?;
                Ok(true)
            }
            GdkEventType::MotionNotify => {
                let Some((x, y)) = event_point(event)? else { return Ok(false); };
                let _ = v.update_header_cursor(x, y);
                v.update_column_drag(x, y)
            }
            _ => Ok(false),
        })();
        Ok(res.unwrap_or(true))
    }

    fn reset(&self, _: &EventController) -> Result<(), ControllerError> {
        if let Some(v) = self.0.upgrade() { v.end_header_resize(); v.0.column_drag.take(); }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../drawing_tests/unit/tree_view_branch.rs"]
mod branch_tests;

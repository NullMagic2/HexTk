//! Module: hex_toolkit::widget::dnd
//! Purpose: WidgetState selections, drag sources, drag destinations and drop data.
//! Created: 2026-10-05
//! Architecture: Selection owners and drag state attach to WidgetInner and route through
//! gdk_drag contexts and event controllers; toplevels with destination sites register XdndAware
//! and dispatch native drops. Signals run normal handlers, the class handler, then after ones.

use super::*;
use crate::color::RgbProfile;
use crate::context::{EventRuntime, MainContext, RuntimeTimer, WeakMainContext};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::event_controller::{ClassHandlerSlot, EventController, EventControllerClass};
use crate::gdk_desktop::{GDK_CURRENT_TIME, GdkDisplay, GdkNativeDisplay};
use crate::gdk_device::{GdkDevice, GdkDeviceWindow, WeakGdkDevice};
use crate::gdk_drag::{
    GDK_DRAG_SELECTION_NAME, GdkDragAction, GdkDragActions, GdkDragCancelReason, GdkDragContext,
    GdkDragOffer, GdkDragPayload, GdkDragPhase, GdkDragSelectionRequest, GdkDropContext,
    GdkDropPhase, GdkDropSelectionService, WeakGdkDragContext,
};
use crate::gdk_event::{GDK_BUTTON1_MASK, GdkEventMask, GdkEventPoint, GdkEventWindow};
use crate::gdk_values::{GdkAtom, GdkAtomTable};
use crate::gdk_window::{GdkWindow, GdkWindowFilterResult, WeakGdkWindow};
use crate::geometry::PixelDimensions;
use crate::icon_set::IconSize;
use crate::image::{Image, ImageGicon, ImageIconProvider, ImagePixels, ImageSnapshot};
use crate::scaling::ScaleFactor;
use crate::selection_data::{
    SELECTION_ATOM, SelectionData, SelectionFormat, SelectionTarget, SelectionTargetEntry,
    SelectionTargetList, SharedTargetList,
};
use crate::settings::{DEFAULT_DND_DRAG_THRESHOLD, SettingValue};
use crate::surface::{CpuSurface, RgbaPixel};
use crate::window::OffscreenWindow;
use crate::x11::{
    X11Atom, X11AtomName, X11DesktopOperation, X11DesktopResult, X11Error, X11Event, X11EventKind,
    X11NativeDesktopOperation, X11NativeDesktopResult, X11PeerWindow, X11PropertyData,
    X11PropertyState, X11SelectionNotifyEvent, X11SelectionOwner, X11SelectionRequestEvent,
};
use crate::x11_worker::{X11DetachedOperation, X11Operation, X11OperationResult, X11Worker};
use std::collections::VecDeque;

const SELECTION_RETRIEVAL_TIMEOUT_MS: u64 = 30_000;
pub(super) const SELECTION_PROPERTY: &str = "GDK_SELECTION";
pub(super) const SELECTION_INCR: &str = "INCR";
const SELECTION_MULTIPLE: &str = "MULTIPLE";
const SELECTION_TARGETS: &str = "TARGETS";
const SELECTION_TIMESTAMP: &str = "TIMESTAMP";
const SELECTION_SAVE_TARGETS: &str = "SAVE_TARGETS";
const SELECTION_INTEGER: &str = "INTEGER";
const SELECTION_NULL: &str = "NULL";
const SELECTION_WORD_BYTES: usize = std::mem::size_of::<u32>();
const SELECTION_SHORT_BYTES: usize = std::mem::size_of::<u16>();
const SELECTION_PAIR_WORDS: usize = 2;
const SELECTION_MULTIPLE_WORDS: u32 = 1 << 12;

const WIDGET_DRAG_MAX_BUTTON: u32 = 5;
const WIDGET_DRAG_DEFAULT_MOTION: u8 = 1;
const WIDGET_DRAG_DEFAULT_HIGHLIGHT: u8 = 1 << 1;
const WIDGET_DRAG_DEFAULT_DROP: u8 = 1 << 2;
const WIDGET_DRAG_ICON_HOTSPOT: (i16, i16) = (-2, -2);
const WIDGET_DRAG_DEFAULT_ICON: &str = "text-x-generic";
const WIDGET_DRAG_UNSET_COORDINATE: i32 = -1;
const WIDGET_DRAG_ACTION_ORDER: [GdkDragAction; 5] = [
    GdkDragAction::Copy,
    GdkDragAction::Move,
    GdkDragAction::Link,
    GdkDragAction::Private,
    GdkDragAction::Ask,
];

#[inline] fn err_sel_invalid() -> ToolkitError { ToolkitError::new(ErrorDomain::Io, ErrorKind::Io, "widget selection: invalid selection") }
#[inline] fn err_sel_wrong() -> ToolkitError { ToolkitError::new(ErrorDomain::Io, ErrorKind::InvalidArgument, "widget selection: wrong reply") }
#[inline] fn err_sel_foreign() -> ToolkitError { ToolkitError::new(ErrorDomain::Io, ErrorKind::ForeignChild, "widget selection: foreign display") }
#[inline] fn err_sel_stale() -> ToolkitError { ToolkitError::new(ErrorDomain::Io, ErrorKind::Stale, "widget selection: stale") }
#[inline] fn err_sel_widget(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Io, ErrorKind::InvalidArgument, format!("widget selection: widget: {e:?}")) }
#[inline] fn err_sel_data(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Io, ErrorKind::InvalidArgument, format!("widget selection: data: {e:?}")) }
#[inline] fn err_sel_worker(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Io, ErrorKind::InvalidArgument, format!("widget selection: worker: {e:?}")) }
#[inline] fn err_sel_submit(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Io, ErrorKind::Io, format!("widget selection: submission: {:?}", Box::new(e))) }
#[inline] fn err_sel_desktop(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Io, ErrorKind::InvalidArgument, format!("widget selection: desktop: {:?}", Box::new(e))) }
#[inline] fn err_sel_event(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Io, ErrorKind::InvalidArgument, format!("widget selection: event: {e:?}")) }
#[inline] fn err_sel_not_realized() -> ToolkitError { ToolkitError::message(ErrorDomain::Io, ErrorKind::Native, format!("widget selection: native: {:?}", Box::new(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "widget native: not realized")))) }

#[inline] fn err_drag_policy() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget drag: invalid policy") }
#[inline] fn err_drag_stale() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget drag: stale request") }
#[inline] fn err_drag_offer() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "widget drag: invalid offer") }
#[inline] fn err_drag_missing_src() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::NotFound, "widget drag: missing source") }
#[inline] fn err_drag_missing_dst() -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, ErrorKind::NotFound, "widget drag: missing destination") }
#[inline] fn err_drag_widget(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("widget drag: widget: {e:?}")) }
#[inline] fn err_drag_img(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget drag: image: {e:?}")) }
#[inline] fn err_drag_icon_w(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("widget drag: icon widget: {e:?}")) }
#[inline] fn err_drag_err(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("widget drag: drag: {e:?}")) }
#[inline] fn err_drag_native(e: impl std::fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("widget drag: native: {e:?}")) }
#[inline] fn err_drag_missing_win() -> ToolkitError { err_drag_native(ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window")) }
#[inline] fn err_gdk_offer() -> ToolkitError { ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "gdk drag: invalid offer") }

impl WidgetState {
    pub fn drag_check_threshold(&self, start_x: i32, start_y: i32, current_x: i32, current_y: i32) -> Result<bool, WidgetError> {
        self.ensure_live()?;
        let threshold = self.bound_settings()?
            .and_then(|s| s.get("gtk-dnd-drag-threshold").ok())
            .and_then(|v| match v { SettingValue::Integer(v) => Some(v), _ => None })
            .unwrap_or(DEFAULT_DND_DRAG_THRESHOLD);
        Ok((i64::from(current_x) - i64::from(start_x)).abs() > threshold || (i64::from(current_y) - i64::from(start_y)).abs() > threshold)
    }
}

fn emit_notification<T>(normal: &Signal<T>, after: &Signal<T>, value: &T, class: impl FnOnce()) {
    let after_ids = after.snapshot_ids();
    normal.emit(value);
    class();
    after.emit_in(value, &after_ids, |_, ()| false, || false);
}

fn emit_decision<T>(normal: &Signal<T, bool>, after: &Signal<T, bool>, value: &T, class: impl FnOnce() -> bool) -> bool {
    let after_ids = after.snapshot_ids();
    if normal.emit_handled(value).is_some() || class() { return true; }
    let mut handled = false;
    after.emit_in(value, &after_ids, |_, r| { handled = r; r }, || false);
    handled
}

#[derive(Clone)]
pub struct WidgetSelectionContext(Rc<WidgetSelectionContextInner>);

struct WidgetSelectionContextInner {
    default_display: GdkNativeDisplay,
    owners: RefCell<Vec<WidgetSelectionOwner>>,
}

struct WidgetSelectionOwner {
    widget: WeakWidgetState,
    display: GdkNativeDisplay,
    window: GdkWindow,
    selection: GdkAtom,
    native_selection: X11Atom,
    time: u32,
    filter: HandlerId,
}

impl WidgetSelectionOwner {
    fn owned_by(&self, widget: &WidgetState) -> bool {
        self.widget.upgrade().is_some_and(|o| o.shares_state_with(widget))
    }
}

impl Drop for WidgetSelectionOwner {
    fn drop(&mut self) { self.window.remove_filter(self.filter); }
}

#[derive(Default)]
struct WidgetSelectionClaimSlot {
    result: RefCell<Option<Result<bool, ToolkitError>>>,
    waker: RefCell<Option<std::task::Waker>>,
}

struct WidgetSelectionClaimWait(Rc<WidgetSelectionClaimSlot>);

impl std::future::Future for WidgetSelectionClaimWait {
    type Output = Result<bool, ToolkitError>;
    fn poll(self: std::pin::Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> std::task::Poll<Self::Output> {
        match self.0.result.borrow_mut().take() {
            Some(result) => std::task::Poll::Ready(result),
            None => { self.0.waker.replace(Some(cx.waker().clone())); std::task::Poll::Pending }
        }
    }
}

struct WidgetSelectionRetrieval {
    window: GdkWindow,
    filter: HandlerId,
    timer: Option<RuntimeTimer>,
    selection: SelectionTarget,
    target: SelectionTarget,
    incr: Option<WidgetSelectionPayload>,
}

#[derive(Clone)]
struct WidgetSelectionPayload { data_type: SelectionTarget, format: SelectionFormat, bytes: Vec<u8>, time: u32 }

impl Drop for WidgetSelectionRetrieval {
    fn drop(&mut self) { self.window.remove_filter(self.filter); }
}

async fn selection_worker_op(worker: &X11Worker, op: X11Operation) -> Result<X11OperationResult, ToolkitError> {
    worker.submit(op).map_err(err_sel_submit)?.await.map_err(err_sel_worker)
}

async fn selection_native_op(worker: &X11Worker, op: X11NativeDesktopOperation) -> Result<X11NativeDesktopResult, ToolkitError> {
    match selection_worker_op(worker, X11Operation::Desktop(X11DesktopOperation::Native(op))).await? {
        X11OperationResult::Desktop(X11DesktopResult::Native(r)) => Ok(r),
        _ => Err(err_sel_wrong()),
    }
}

pub(super) async fn selection_intern(worker: &X11Worker, name: &str) -> Result<X11Atom, ToolkitError> {
    let name = X11AtomName::new(name.as_bytes().to_vec()).map_err(|e| {
        err_sel_desktop(ToolkitError::message(ErrorDomain::Native, ErrorKind::Native, format!("gdk native desktop: native: {e:?}")))
    })?;
    match selection_worker_op(worker, X11Operation::InternAtom { name, only_if_exists: false }).await? {
        X11OperationResult::AtomInterned(atom) => atom.ok_or_else(err_sel_invalid),
        _ => Err(err_sel_wrong()),
    }
}

pub(super) async fn selection_atom_name(worker: &X11Worker, id: u32) -> Result<SelectionTarget, ToolkitError> {
    match selection_worker_op(worker, X11Operation::AtomNameId(id)).await? {
        X11OperationResult::AtomName(name) => {
            SelectionTarget::new(std::str::from_utf8(name.as_bytes()).map_err(|_| err_sel_invalid())?).map_err(err_sel_data)
        }
        _ => Err(err_sel_wrong()),
    }
}

async fn selection_atom_from_id(worker: &X11Worker, id: u32) -> Result<X11Atom, ToolkitError> {
    match selection_native_op(worker, X11NativeDesktopOperation::AtomFromId { id }).await? {
        X11NativeDesktopResult::Atom(atom) => Ok(atom),
        _ => Err(err_sel_wrong()),
    }
}

async fn selection_peer(worker: &X11Worker, id: u32) -> Result<X11PeerWindow, ToolkitError> {
    match selection_worker_op(worker, X11Operation::Desktop(X11DesktopOperation::PeerWindow { id })).await? {
        X11OperationResult::Desktop(X11DesktopResult::PeerWindow(peer)) => Ok(peer),
        _ => Err(err_sel_wrong()),
    }
}

fn selection_bytes_to_property(format: SelectionFormat, bytes: &[u8]) -> Result<X11PropertyData, X11Error> {
    match format {
        SelectionFormat::Bits8 => X11PropertyData::from_bytes(bytes.to_vec()),
        SelectionFormat::Bits16 => X11PropertyData::from_shorts(
            bytes.chunks_exact(SELECTION_SHORT_BYTES).map(|b| u16::from_le_bytes([b[0], b[1]])).collect(),
        ),
        SelectionFormat::Bits32 => X11PropertyData::from_words(
            bytes.chunks_exact(SELECTION_WORD_BYTES).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect(),
        ),
    }
}

pub(super) fn native_selection_payload(data: &SelectionData) -> Result<Option<(SelectionTarget, X11PropertyData)>, X11Error> {
    let (Some(dt), Some(fmt), Some(bytes)) = (data.data_type(), data.format(), data.data()) else { return Ok(None); };
    Ok(Some((dt.clone(), selection_bytes_to_property(fmt, bytes)?)))
}

fn selection_format(bits: u8) -> Option<SelectionFormat> {
    match bits { 8 => Some(SelectionFormat::Bits8), 16 => Some(SelectionFormat::Bits16), 32 => Some(SelectionFormat::Bits32), _ => None }
}

async fn write_selection_property(worker: &X11Worker, requestor: X11PeerWindow, property: X11Atom, data: &SelectionData) -> Result<bool, ToolkitError> {
    let Ok(Some((data_type, payload))) = native_selection_payload(data) else { return Ok(false); };
    let property_type = selection_intern(worker, data_type.name()).await?;
    let op = X11NativeDesktopOperation::PeerPropertyChange { window: requestor, property, property_type, data: payload };
    Ok(selection_native_op(worker, op).await.is_ok())
}

pub struct WidgetSelectionOwnership {
    pub widget: Option<WidgetState>,
    pub display: GdkDisplay,
    pub selection: GdkAtom,
    pub time: u32,
}

pub struct WidgetSelectionCleanup {
    _display: GdkNativeDisplay,
    _window: GdkWindow,
    future: X11DetachedOperation,
}

impl WidgetSelectionCleanup {
    pub async fn wait(self) -> Result<X11SelectionOwner, ToolkitError> {
        let Self { _display: _, _window: _, future } = self;
        match future.await.map_err(err_sel_worker)? {
            X11OperationResult::Desktop(X11DesktopResult::Native(X11NativeDesktopResult::SelectionOwner(o))) => Ok(o),
            _ => Err(err_sel_wrong()),
        }
    }
}

impl WidgetSelectionContext {
    pub fn new(default_display: &GdkNativeDisplay) -> Self {
        Self(Rc::new(WidgetSelectionContextInner { default_display: default_display.clone(), owners: RefCell::new(Vec::new()) }))
    }

    pub fn selection_owner(&self, display: &GdkDisplay, selection: &GdkAtom) -> Option<WidgetSelectionOwnership> {
        self.0.owners.borrow().iter()
            .find(|o| o.display.identity() == *display && o.selection.as_str() == selection.as_str())
            .map(|o| WidgetSelectionOwnership { widget: o.widget.upgrade(), display: o.display.identity(), selection: o.selection.clone(), time: o.time })
    }

    fn observe_clear(&self, widget: &WidgetState, selection: &GdkAtom) {
        let retired: Vec<_> = {
            let mut owners = self.0.owners.borrow_mut();
            let (cleared, kept) = std::mem::take(&mut *owners).into_iter()
                .partition(|o| o.selection.as_str() == selection.as_str() && o.owned_by(widget));
            *owners = kept;
            cleared
        };
        drop(retired);
    }

    pub async fn selection_owner_set(&self, widget: Option<&WidgetState>, selection: &GdkAtom, time: u32) -> Result<bool, ToolkitError> {
        let display = match widget {
            Some(w) => w.get_window().ok_or_else(err_sel_invalid)?.native_display().native_desktop().ok_or_else(err_sel_foreign)?,
            None => self.0.default_display.clone(),
        };
        let Some(runtime) = widget.and_then(|w| w.current_event_runtime().ok().flatten()) else {
            return self.claim(&display, widget, selection, time).await;
        };
        let slot = Rc::new(WidgetSelectionClaimSlot::default());
        let (task_slot, ctx, disp, w, sel) = (slot.clone(), self.clone(), display, widget.cloned(), selection.clone());
        runtime.context().spawn_local(async move {
            task_slot.result.replace(Some(ctx.claim(&disp, w.as_ref(), &sel, time).await));
            if let Some(waker) = task_slot.waker.take() { waker.wake(); }
        });
        WidgetSelectionClaimWait(slot).await
    }

    async fn claim(&self, display: &GdkNativeDisplay, widget: Option<&WidgetState>, selection: &GdkAtom, time: u32) -> Result<bool, ToolkitError> {
        if selection.as_str().is_empty() { return Err(err_sel_invalid()); }
        let _body = widget.map(WidgetState::capture_owning_body).transpose().map_err(err_sel_widget)?;
        let window = match widget {
            Some(w) => {
                w.ensure_live().map_err(err_sel_widget)?;
                if !w.get_realized() { return Err(err_sel_not_realized()); }
                let win = w.get_window().ok_or_else(err_sel_invalid)?;
                if win.is_destroyed() || win.get_display() != display.identity() { return Err(err_sel_foreign()); }
                w.register_selection_context(self);
                Some(win)
            }
            None => None,
        };
        let native_selection = selection_intern(&display.worker(), selection.as_str()).await?;
        let native_window = window.as_ref().map(GdkWindow::native_window);
        let owner = display.selection_owner_set(native_selection, native_window, time).await.map_err(err_sel_desktop)?;
        if owner.window.map(|w| w.id()) != native_window.map(|w| w.id()) { return Ok(false); }
        if let (Some(w), Some(win)) = (widget, &window)
            && (w.is_destroyed() || !w.get_window().is_some_and(|c| c.shares_object_with(win)))
        {
            drop(Self::queue_release(display, win, native_selection)?);
            return Err(err_sel_stale());
        }
        let retired = {
            let mut owners = self.0.owners.borrow_mut();
            let idx = owners.iter().position(|o| o.display.identity() == display.identity() && o.selection.as_str() == selection.as_str());
            let retired = idx.map(|i| owners.remove(i));
            if let (Some(w), Some(win)) = (widget, window) {
                let filter = self.install_owner_filter(w, &win, display, native_selection);
                owners.insert(0, WidgetSelectionOwner {
                    widget: w.downgrade(), display: display.clone(), window: win,
                    selection: selection.clone(), native_selection, time, filter,
                });
            }
            retired
        };
        if let Some(old) = retired.and_then(|o| o.widget.upgrade()).filter(|o| !o.is_destroyed() && widget.is_none_or(|n| !o.shares_state_with(n))) {
            Self::send_selection_clear(&old, selection, time).await?;
        }
        Ok(true)
    }

    fn install_owner_filter(&self, widget: &WidgetState, window: &GdkWindow, display: &GdkNativeDisplay, native_selection: X11Atom) -> HandlerId {
        let (owner, context, display, window_id, selection_id) =
            (widget.downgrade(), Rc::downgrade(&self.0), display.downgrade(), window.native_window().id(), native_selection.id());
        window.add_filter(move |frame| {
            let (Some(widget), Some(ctx), Some(display)) = (owner.upgrade(), context.upgrade(), display.upgrade()) else {
                return GdkWindowFilterResult::Continue;
            };
            let Some(runtime) = widget.current_event_runtime().ok().flatten() else { return GdkWindowFilterResult::Continue; };
            let ctx = WidgetSelectionContext(ctx);
            match &frame.event.kind {
                X11EventKind::SelectionRequested(req) if req.selection == selection_id && req.owner_window == window_id => {
                    let req = req.clone();
                    runtime.context().spawn_local(async move {
                        let _ = widget.deliver_selection_event(&display, GdkEventType::SelectionRequest, req.selection, req.target, req.property, req.time_ms, req.requestor_window).await;
                    });
                    GdkWindowFilterResult::Remove
                }
                X11EventKind::SelectionCleared { time_ms, owner_window, selection }
                    if !frame.event.synthetic && *owner_window == window_id && *selection == selection_id =>
                {
                    if let Some((atom, time)) = ctx.owned_selection(&widget, &display, *selection)
                        && (time == GDK_CURRENT_TIME || *time_ms >= time)
                    {
                        let t = *time_ms;
                        runtime.context().spawn_local(async move { let _ = Self::send_selection_clear(&widget, &atom, t).await; });
                    }
                    GdkWindowFilterResult::Remove
                }
                _ => GdkWindowFilterResult::Continue,
            }
        })
    }

    fn owned_selection(&self, widget: &WidgetState, display: &GdkNativeDisplay, native_selection: u32) -> Option<(GdkAtom, u32)> {
        self.0.owners.borrow().iter()
            .find(|o| o.display.identity() == display.identity() && o.native_selection.id() == native_selection && o.owned_by(widget))
            .map(|o| (o.selection.clone(), o.time))
    }

    pub(super) async fn serve_request(&self, widget: &WidgetState, display: &GdkNativeDisplay, request: X11SelectionRequestEvent) -> Result<(), ToolkitError> {
        let worker = display.worker();
        let requestor = selection_peer(&worker, request.requestor_window).await?;
        let property_id = request.property.unwrap_or(request.target);
        let answered = match self.owned_selection(widget, display, request.selection) {
            Some((_, owner_time)) => self.answer_request(widget, &worker, requestor, &request, owner_time).await.unwrap_or(false),
            None => false,
        };
        let notification = X11SelectionNotifyEvent {
            time_ms: request.time_ms, requestor_window: request.requestor_window,
            selection: request.selection, target: request.target, property: answered.then_some(property_id),
        };
        selection_native_op(&worker, X11NativeDesktopOperation::SelectionNotify { window: requestor, notification }).await.map(drop)
    }

    async fn answer_request(&self, widget: &WidgetState, worker: &X11Worker, requestor: X11PeerWindow, request: &X11SelectionRequestEvent, owner_time: u32) -> Result<bool, ToolkitError> {
        let selection = selection_atom_name(worker, request.selection).await?;
        let target = selection_atom_name(worker, request.target).await?;
        let property = selection_atom_from_id(worker, request.property.unwrap_or(request.target)).await?;
        if target.name() == SELECTION_MULTIPLE && request.property.is_some() {
            return self.answer_multiple(widget, worker, requestor, property, request, owner_time).await;
        }
        let data = widget.selection_payload(worker, selection, target, request.time_ms, owner_time).await?;
        write_selection_property(worker, requestor, property, &data).await
    }

    async fn answer_multiple(&self, widget: &WidgetState, worker: &X11Worker, requestor: X11PeerWindow, property: X11Atom, request: &X11SelectionRequestEvent, owner_time: u32) -> Result<bool, ToolkitError> {
        let selection = selection_atom_name(worker, request.selection).await?;
        let op = X11NativeDesktopOperation::PropertyGet { window: requestor, property, expected_type: None, offset: 0, length: SELECTION_MULTIPLE_WORDS, delete: false };
        let X11NativeDesktopResult::Property(reply) = selection_native_op(worker, op).await? else { return Err(err_sel_wrong()); };
        let (Some(pair_type), Some(data)) = (reply.property_type, reply.data) else { return Ok(false); };
        if reply.format != SelectionFormat::Bits32.bits() { return Ok(false); }
        let mut words: Vec<u32> = data.encoded().chunks_exact(SELECTION_WORD_BYTES).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        for pair in words.chunks_exact_mut(SELECTION_PAIR_WORDS) {
            let target = selection_atom_name(worker, pair[0]).await?;
            let dst = selection_atom_from_id(worker, pair[1]).await?;
            let data = widget.selection_payload(worker, selection.clone(), target, request.time_ms, owner_time).await?;
            if !write_selection_property(worker, requestor, dst, &data).await? { pair[1] = 0; }
        }
        let data = X11PropertyData::from_words(words).map_err(|e| {
            err_sel_desktop(ToolkitError::message(ErrorDomain::Native, ErrorKind::Native, format!("gdk native desktop: native: {e:?}")))
        })?;
        let op = X11NativeDesktopOperation::PeerPropertyChange { window: requestor, property, property_type: pair_type, data };
        Ok(selection_native_op(worker, op).await.is_ok())
    }

    pub async fn selection_convert(&self, widget: &WidgetState, selection: &GdkAtom, target: &GdkAtom, time: u32) -> Result<bool, ToolkitError> {
        if selection.as_str().is_empty() { return Err(err_sel_invalid()); }
        widget.ensure_live().map_err(err_sel_widget)?;
        if !widget.get_realized() { return Err(err_sel_not_realized()); }
        if widget.inner.selection.retrieval.borrow().is_some() { return Ok(false); }
        let window = widget.get_window().ok_or_else(err_sel_invalid)?;
        let display = window.native_display().native_desktop().ok_or_else(err_sel_foreign)?;
        let worker = display.worker();
        let selection_name = SelectionTarget::new(selection.as_str()).map_err(err_sel_data)?;
        let target_name = SelectionTarget::new(target.as_str()).map_err(err_sel_data)?;
        let local = self.0.owners.borrow().iter()
            .find(|o| o.display.identity() == display.identity() && o.selection.as_str() == selection.as_str())
            .and_then(|o| o.widget.upgrade().filter(|w| !w.is_destroyed()).map(|w| (w, o.time)));
        if let Some((owner, owner_time)) = local {
            let data = owner.selection_payload(&worker, selection_name, target_name, time, owner_time).await?;
            widget.dispatch_selection_received(data, time)?;
            return Ok(true);
        }
        let native_selection = selection_intern(&worker, selection.as_str()).await?;
        let native_target = selection_intern(&worker, target.as_str()).await?;
        let property = selection_intern(&worker, SELECTION_PROPERTY).await?;
        if widget.inner.selection.retrieval.borrow().is_some() { return Ok(false); }
        let filter = Self::install_retrieval_filter(widget, &window, &display, native_selection.id(), property);
        widget.inner.selection.retrieval.replace(Some(WidgetSelectionRetrieval {
            window: window.clone(), filter, timer: None, selection: selection_name, target: target_name, incr: None,
        }));
        if let Err(err) = display.selection_convert(window.native_window(), native_selection, native_target, time).await {
            widget.inner.selection.retrieval.take();
            return Err(err_sel_desktop(err));
        }
        widget.arm_retrieval_timeout();
        Ok(true)
    }

    fn install_retrieval_filter(widget: &WidgetState, window: &GdkWindow, display: &GdkNativeDisplay, native_selection: u32, property: X11Atom) -> HandlerId {
        let (owner, display, window_id) = (widget.downgrade(), display.downgrade(), window.native_window().id());
        window.add_filter(move |frame| {
            let (Some(widget), Some(display)) = (owner.upgrade(), display.upgrade()) else { return GdkWindowFilterResult::Continue; };
            let Some(runtime) = widget.current_event_runtime().ok().flatten() else { return GdkWindowFilterResult::Continue; };
            match &frame.event.kind {
                X11EventKind::SelectionNotified(reply) if reply.requestor_window == window_id && reply.selection == native_selection => {
                    let r = reply.clone();
                    runtime.context().spawn_local(async move {
                        let _ = widget.deliver_selection_event(&display, GdkEventType::SelectionNotify, r.selection, r.target, r.property, r.time_ms, r.requestor_window).await;
                    });
                    GdkWindowFilterResult::Remove
                }
                X11EventKind::PropertyChanged { window, atom, state: X11PropertyState::NewValue, .. }
                    if *window == window_id && *atom == property.id() =>
                {
                    if widget.inner.selection.retrieval.borrow().as_ref().is_some_and(|r| r.incr.is_some()) {
                        runtime.context().spawn_local(async move { widget.receive_selection_chunk(&display, property).await; });
                    }
                    GdkWindowFilterResult::Continue
                }
                _ => GdkWindowFilterResult::Continue,
            }
        })
    }

    async fn send_selection_clear(widget: &WidgetState, selection: &GdkAtom, time: u32) -> Result<(), ToolkitError> {
        let _body = widget.capture_owning_body().map_err(err_sel_widget)?;
        let window = widget.get_window().ok_or_else(err_sel_stale)?;
        let display = window.native_display().native_desktop().ok_or_else(err_sel_foreign)?;
        let event_window = Self::event_window(&display, &window).await?;
        let mut clear = GdkEvent::new(GdkEventType::SelectionClear);
        clear.set_window(Some(event_window)).map_err(err_sel_event)?;
        clear.set_payload(GdkEventPayload::Selection { selection: Some(selection.clone()), target: None, property: None, time, requestor: None }).map_err(err_sel_event)?;
        widget.emit_event(&clear, true);
        Ok(())
    }

    pub fn queue_remove_all(&self, widget: &WidgetState) -> Result<Vec<WidgetSelectionCleanup>, ToolkitError> {
        let removed: Vec<_> = {
            let mut owners = self.0.owners.borrow_mut();
            let (removed, kept) = std::mem::take(&mut *owners).into_iter().partition(|o| o.owned_by(widget));
            *owners = kept;
            removed
        };
        removed.iter().map(|o| Self::queue_release(&o.display, &o.window, o.native_selection)).collect()
    }

    pub(super) async fn event_window(display: &GdkNativeDisplay, window: &GdkWindow) -> Result<GdkEventWindow, ToolkitError> {
        if window.is_destroyed() || window.get_display() != display.identity() { return Err(err_sel_foreign()); }
        let screen = window.get_screen().await.map_err(|e| ToolkitError::message(ErrorDomain::Io, ErrorKind::Native, format!("widget selection: native: {e:?}")))?;
        let screen = (0..display.get_n_screens()).filter_map(|i| display.get_screen(i)).find(|c| c.get_root_window().id() == screen.root).ok_or_else(err_sel_foreign)?;
        let device_window = GdkDeviceWindow::new(&display.identity(), u64::from(window.native_window().id())).map_err(|e| {
            ToolkitError::message(ErrorDomain::Io, ErrorKind::Native, format!("widget selection: native: {:?}", Box::new(ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: device: {e:?}")))))
        })?;
        GdkEventWindow::new(device_window, screen.identity(), None, None, 0).map_err(err_sel_event)
    }

    fn queue_release(display: &GdkNativeDisplay, window: &GdkWindow, selection: X11Atom) -> Result<WidgetSelectionCleanup, ToolkitError> {
        let op = X11Operation::Desktop(X11DesktopOperation::Native(X11NativeDesktopOperation::SelectionOwnerSet {
            selection, window: None, time: GDK_CURRENT_TIME,
        }));
        let future = display.worker().submit(op).map_err(err_sel_submit)?.detach();
        Ok(WidgetSelectionCleanup { _display: display.clone(), _window: window.clone(), future })
    }
}

struct WidgetSelectionTargets { selection: SelectionTarget, list: SelectionTargetList }

#[derive(Default)]
pub(super) struct WidgetSelectionState {
    targets: RefCell<Vec<WidgetSelectionTargets>>,
    pub(super) contexts: RefCell<Vec<WidgetSelectionContext>>,
    retrieval: RefCell<Option<WidgetSelectionRetrieval>>,
}

pub struct WidgetSelectionGet {
    pub widget: WidgetState,
    pub info: u32,
    pub time: u32,
    data: RefCell<SelectionData>,
}

impl WidgetSelectionGet {
    pub fn data(&self) -> Result<SelectionData, ToolkitError> { Ok(self.data.borrow().copy()) }
    pub fn set_data(&self, data: SelectionData) -> Result<(), ToolkitError> { replace_selection_payload(&self.data, data) }
}

fn replace_selection_payload(slot: &RefCell<SelectionData>, data: SelectionData) -> Result<(), ToolkitError> {
    let mut current = slot.borrow_mut();
    if current.selection() != data.selection() || current.target() != data.target() {
        return Err(ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "selection data: invalid target"));
    }
    *current = data;
    Ok(())
}

pub struct WidgetSelectionReceived { pub widget: WidgetState, pub data: SelectionData, pub time: u32 }

impl WidgetState {
    pub fn selection_clear_event_default(&self, event: &WidgetEvent) -> bool {
        if let GdkEventPayload::Selection { selection: Some(selection), .. } = event.event.payload() {
            for context in &self.inner.selection.contexts.borrow().clone() {
                context.observe_clear(self, selection);
            }
        }
        true
    }

    pub(super) fn pending_retrieval_selection(&self) -> Option<SelectionTarget> {
        self.inner.selection.retrieval.borrow().as_ref().map(|r| r.selection.clone())
    }

    pub fn selection_remove_all(&self) -> Result<Vec<WidgetSelectionCleanup>, ToolkitError> {
        drop(self.inner.selection.retrieval.take());
        let mut cleanups = Vec::new();
        for ctx in &self.inner.selection.contexts.borrow().clone() { cleanups.extend(ctx.queue_remove_all(self)?); }
        self.inner.selection.targets.replace(Vec::new());
        Ok(cleanups)
    }

    fn register_selection_context(&self, context: &WidgetSelectionContext) {
        let mut contexts = self.inner.selection.contexts.borrow_mut();
        if !contexts.iter().any(|old| Rc::ptr_eq(&old.0, &context.0)) { contexts.push(context.clone()); }
    }

    pub fn selection_add_targets(&self, selection: SelectionTarget, entries: &[SelectionTargetEntry]) -> Result<(), WidgetError> {
        self.ensure_live()?;
        let mut targets = self.inner.selection.targets.borrow_mut();
        match targets.iter_mut().find(|r| r.selection == selection) {
            Some(r) => r.list.append_table(entries),
            None => {
                let mut list = SelectionTargetList::new();
                list.append_table(entries);
                targets.push(WidgetSelectionTargets { selection, list });
            }
        }
        Ok(())
    }

    pub fn selection_targets(&self, selection: &SelectionTarget) -> Vec<SelectionTargetEntry> {
        self.inner.selection.targets.borrow().iter().find(|r| &r.selection == selection).map_or_else(Vec::new, |r| r.list.to_table())
    }

    pub(super) fn clear_selection_registrations(&self) {
        if !self.inner.selection.contexts.borrow().is_empty()
            || !self.inner.selection.targets.borrow().is_empty()
            || self.inner.selection.retrieval.borrow().is_some()
        {
            drop(self.selection_remove_all());
        }
    }

    fn request_selection(&self, selection: SelectionTarget, target: SelectionTarget, time: u32) -> Result<SelectionData, ToolkitError> {
        self.ensure_live().map_err(err_sel_widget)?;
        let info = (target.name() != SELECTION_SAVE_TARGETS)
            .then(|| self.inner.selection.targets.borrow().iter().find(|r| r.selection == selection).and_then(|r| r.list.find(target.name())))
            .flatten()
            .ok_or_else(|| ToolkitError::new(ErrorDomain::Io, ErrorKind::InvalidArgument, "widget selection: unregistered target"))?;
        let request = WidgetSelectionGet { widget: self.clone(), data: RefCell::new(SelectionData::new(selection, target)), info, time };
        self.inner.class.selection_get(&request);
        Ok(request.data.into_inner())
    }

    async fn selection_payload(&self, worker: &X11Worker, selection: SelectionTarget, target: SelectionTarget, time: u32, owner_time: u32) -> Result<SelectionData, ToolkitError> {
        match self.request_selection(selection.clone(), target.clone(), time) {
            Err(ref e) if e.has_tag("widget selection: unregistered target") => {}
            result => return result,
        }
        let mut data = SelectionData::new(selection.clone(), target.clone());
        let words = match target.name() {
            SELECTION_TIMESTAMP => Some((SELECTION_INTEGER, vec![owner_time])),
            SELECTION_TARGETS => {
                let mut names = vec![SELECTION_TIMESTAMP.to_owned(), SELECTION_TARGETS.to_owned(), SELECTION_MULTIPLE.to_owned()];
                names.extend(self.selection_targets(&selection).into_iter().map(|e| e.target.name().to_owned()));
                let mut atoms = Vec::with_capacity(names.len());
                for name in names { atoms.push(selection_intern(worker, &name).await?.id()); }
                Some((SELECTION_ATOM, atoms))
            }
            SELECTION_SAVE_TARGETS => Some((SELECTION_NULL, Vec::new())),
            _ => None,
        };
        if let Some((data_type, words)) = words {
            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            data.set(SelectionTarget::new(data_type).map_err(err_sel_data)?, SelectionFormat::Bits32, &bytes);
        }
        Ok(data)
    }

    fn arm_retrieval_timeout(&self) {
        let timer = self.timer_event_runtime().ok().flatten()
            .and_then(|r| r.timing_service()).and_then(|t| t.upgrade())
            .and_then(|timing| {
                let owner = self.downgrade();
                timing.timeout(SELECTION_RETRIEVAL_TIMEOUT_MS, move || {
                    if let Some(w) = owner.upgrade() { w.finish_retrieval(None); }
                }).ok()
            });
        if let Some(r) = self.inner.selection.retrieval.borrow_mut().as_mut() { r.timer = timer; }
    }

    fn finish_retrieval(&self, payload: Option<WidgetSelectionPayload>) {
        let Some(retrieval) = self.inner.selection.retrieval.take() else { return; };
        let mut data = SelectionData::new(retrieval.selection.clone(), retrieval.target.clone());
        let time = match payload {
            Some(p) => { data.set(p.data_type, p.format, &p.bytes); p.time }
            None => GDK_CURRENT_TIME,
        };
        drop(retrieval);
        let _ = self.dispatch_selection_received(data, time);
    }

    async fn take_selection_property(&self, display: &GdkNativeDisplay, property: X11Atom, time: u32) -> Option<(WidgetSelectionPayload, X11Atom)> {
        let window = self.inner.selection.retrieval.borrow().as_ref()?.window.clone();
        let reply = display.selection_property_get(window.native_window()).await.ok()?;
        let worker = display.worker();
        let peer = selection_peer(&worker, window.native_window().id()).await.ok()?;
        let _ = display.property_delete(peer, property).await;
        let native_type = reply.property_type?;
        let payload = WidgetSelectionPayload {
            data_type: selection_atom_name(&worker, native_type.id()).await.ok()?,
            format: selection_format(reply.format)?,
            bytes: reply.data.map(|d| d.encoded().to_vec()).unwrap_or_default(),
            time,
        };
        Some((payload, native_type))
    }

    pub(super) async fn receive_selection_notify(&self, display: &GdkNativeDisplay, reply: X11SelectionNotifyEvent, property: X11Atom, incr: X11Atom) {
        if self.inner.selection.retrieval.borrow().is_none() { return; }
        if reply.property.is_none() { return self.finish_retrieval(None); }
        let Some((payload, native_type)) = self.take_selection_property(display, property, reply.time_ms).await else {
            return self.finish_retrieval(None);
        };
        if native_type != incr { return self.finish_retrieval(Some(payload)); }
        if let Some(r) = self.inner.selection.retrieval.borrow_mut().as_mut() {
            r.incr = Some(WidgetSelectionPayload { bytes: Vec::new(), ..payload });
        }
        self.arm_retrieval_timeout();
    }

    async fn receive_selection_chunk(&self, display: &GdkNativeDisplay, property: X11Atom) {
        let Some((chunk, _)) = self.take_selection_property(display, property, GDK_CURRENT_TIME).await else {
            return self.finish_retrieval(None);
        };
        let finished = {
            let mut retrieval = self.inner.selection.retrieval.borrow_mut();
            let Some(incr) = retrieval.as_mut().and_then(|r| r.incr.as_mut()) else { return; };
            if chunk.bytes.is_empty() {
                Some(WidgetSelectionPayload { bytes: std::mem::take(&mut incr.bytes), ..incr.clone() })
            } else {
                incr.data_type = chunk.data_type;
                incr.format = chunk.format;
                incr.bytes.extend_from_slice(&chunk.bytes);
                None
            }
        };
        match finished { Some(p) => self.finish_retrieval(Some(p)), None => self.arm_retrieval_timeout() }
    }

    fn dispatch_selection_received(&self, data: SelectionData, time: u32) -> Result<(), ToolkitError> {
        self.ensure_live().map_err(err_sel_widget)?;
        self.inner.class.selection_received(&WidgetSelectionReceived { widget: self.clone(), data, time });
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct WidgetDragDefaults(u8);

impl WidgetDragDefaults {
    pub const MOTION: Self = Self(WIDGET_DRAG_DEFAULT_MOTION);
    pub const HIGHLIGHT: Self = Self(WIDGET_DRAG_DEFAULT_HIGHLIGHT);
    pub const DROP: Self = Self(WIDGET_DRAG_DEFAULT_DROP);
    pub const ALL: Self = Self(WIDGET_DRAG_DEFAULT_MOTION | WIDGET_DRAG_DEFAULT_HIGHLIGHT | WIDGET_DRAG_DEFAULT_DROP);

    pub fn new(bits: u8) -> Result<Self, ToolkitError> {
        if bits & !Self::ALL.0 != 0 { return Err(err_drag_policy()); }
        Ok(Self(bits))
    }
    pub const fn bits(self) -> u8 { self.0 }
    pub const fn contains(self, value: Self) -> bool { self.0 & value.0 == value.0 }
}

#[derive(Clone)]
struct WidgetDragSource {
    epoch: OwnerId,
    buttons: u32,
    targets: Option<SharedTargetList>,
    actions: GdkDragActions,
    icon: Option<Image>,
}

#[derive(Default)]
pub(crate) struct WidgetDragIconState {
    image: RefCell<Option<Image>>,
    hotspot: Cell<(i16, i16)>,
    presented: RefCell<Option<WidgetDragIconPresentation>>,
    widget: RefCell<Option<WidgetDragIconWidget>>,
}

struct WidgetDragIconPresentation { snapshot: Rc<ImageSnapshot>, scale: ScaleFactor, hotspot: (i16, i16) }

impl WidgetDragIconState {
    pub(crate) fn has_image(&self) -> bool { self.image.borrow().is_some() }
}

struct WidgetDragIconWidget { window: Rc<OffscreenWindow>, damage: HandlerId }

impl Drop for WidgetDragIconWidget {
    fn drop(&mut self) {
        self.window.disconnect_damage(self.damage);
        let _ = self.window.set_child(None);
        self.window.unrealize();
    }
}

fn source_icon_provider(source: Option<&WidgetState>) -> Option<Rc<dyn ImageIconProvider>> {
    Some(Rc::new(source?.containing_window().ok()??.environment().icon_theme()))
}

fn context_icon_provider(context: &GdkDragContext, provider: Option<Rc<dyn ImageIconProvider>>) -> Option<Rc<dyn ImageIconProvider>> {
    provider.or_else(|| {
        let source = context.widget_source().or_else(|| drag_get_source_widget(context).map(|b| b.widget_state()));
        source_icon_provider(source.as_ref())
    })
}

fn drag_icon_image(provider: Option<Rc<dyn ImageIconProvider>>) -> Result<Image, ToolkitError> {
    let image = Image::new();
    image.set_icon_provider(provider).map_err(err_drag_img)?;
    Ok(image)
}

async fn set_context_icon(context: &GdkDragContext, image: &Image, hotspot: (i16, i16)) -> Result<(), ToolkitError> {
    drop(context.widget_icon().widget.borrow_mut().take());
    let ctx = WidgetDragContext::from_native(context.clone());
    ctx.set_icon(image, hotspot)?;
    ctx.refresh_icon().await
}

pub async fn drag_set_icon_widget(context: &GdkDragContext, widget: &OwnedWidget, hotspot: (i16, i16)) -> Result<(), ToolkitError> {
    let state = widget.widget_state();
    if state.is_toplevel() { return Err(err_drag_policy()); }
    let window = Rc::new(OffscreenWindow::new().map_err(err_drag_icon_w)?);
    window.set_child(Some(widget)).map_err(err_drag_icon_w)?;
    state.show().map_err(err_drag_widget)?;
    window.render_at_scale(context.presentation_scale()).map_err(err_drag_icon_w)?;
    let pixels = window.get_pixbuf().map_err(err_drag_icon_w)?.ok_or_else(err_drag_policy)?;
    let logical = window.logical_dimensions().ok_or_else(err_drag_policy)?;
    let image = Image::new_from_scaled_pixels(pixels, logical).map_err(err_drag_img)?;
    set_context_icon(context, &image, hotspot).await?;
    let (source, rendered) = (context.downgrade(), Rc::downgrade(&window));
    let damage = window.connect_damage(move |_| {
        let (Some(native), Some(window)) = (source.upgrade(), rendered.upgrade()) else { return; };
        let Ok(Some(pixels)) = window.get_pixbuf() else { return; };
        if native.widget_icon().image.borrow().clone().and_then(|i| i.get_pixbuf()).is_some_and(|s| {
            s.dimensions() == pixels.dimensions() && s.surface().pixels() == pixels.surface().pixels()
        }) {
            return;
        }
        let ctx = WidgetDragContext::from_native(native.clone());
        let Some(logical) = window.logical_dimensions() else { return; };
        let Ok(image) = Image::new_from_scaled_pixels(pixels, logical) else { return; };
        if ctx.set_icon(&image, native.widget_icon().hotspot.get()).is_err() { return; }
        if let Some(runtime) = native.widget_source().and_then(|s| s.current_event_runtime().ok().flatten()) {
            runtime.context().spawn_local(async move { let _ = ctx.refresh_icon().await; });
        }
    });
    drop(context.widget_icon().widget.replace(Some(WidgetDragIconWidget { window, damage })));
    Ok(())
}

pub(crate) fn render_drag_icon_widget(context: &GdkDragContext) -> Result<(), ToolkitError> {
    if let Some(window) = context.widget_icon().widget.borrow().as_ref().map(|i| i.window.clone()) {
        window.render_at_scale(context.presentation_scale()).map_err(err_drag_icon_w)?;
    }
    Ok(())
}

pub async fn drag_set_icon_pixbuf(context: &GdkDragContext, pixels: Arc<ImagePixels>, hotspot: (i16, i16)) -> Result<(), ToolkitError> {
    set_context_icon(context, &Image::new_from_pixels(pixels), hotspot).await
}

pub async fn drag_set_icon_name(context: &GdkDragContext, name: &str, provider: Option<Rc<dyn ImageIconProvider>>, hotspot: (i16, i16)) -> Result<(), ToolkitError> {
    let image = drag_icon_image(context_icon_provider(context, provider))?;
    image.set_from_icon_name(Some(name), IconSize::DRAG_AND_DROP).map_err(err_drag_img)?;
    set_context_icon(context, &image, hotspot).await
}

pub async fn drag_set_icon_gicon(context: &GdkDragContext, icon: Arc<ImageGicon>, provider: Option<Rc<dyn ImageIconProvider>>, hotspot: (i16, i16)) -> Result<(), ToolkitError> {
    let image = drag_icon_image(context_icon_provider(context, provider))?;
    image.set_from_gicon(Some(icon), IconSize::DRAG_AND_DROP).map_err(err_drag_img)?;
    set_context_icon(context, &image, hotspot).await
}

pub async fn drag_set_icon_surface(context: &GdkDragContext, surface: &CpuSurface, device_offset: (f64, f64)) -> Result<(), ToolkitError> {
    let hs = |off: f64| {
        let v = (-off).round();
        if v.is_finite() && v >= f64::from(i16::MIN) && v <= f64::from(i16::MAX) { Ok(v as i16) } else { Err(err_drag_policy()) }
    };
    let hotspot = (hs(device_offset.0)?, hs(device_offset.1)?);
    let image = Image::new_from_pixels(Arc::new(ImagePixels::new(surface.clone(), RgbProfile::Srgb)));
    set_context_icon(context, &image, hotspot).await
}

fn default_drag_icon(source: &WidgetState) -> Result<Image, ToolkitError> {
    let image = drag_icon_image(source_icon_provider(Some(source)))?;
    image.set_from_icon_name(Some(WIDGET_DRAG_DEFAULT_ICON), IconSize::DRAG_AND_DROP).map_err(err_drag_img)?;
    Ok(image)
}

#[derive(Clone)]
struct WidgetDragDestination {
    targets: Option<SharedTargetList>,
    actions: GdkDragActions,
    defaults: WidgetDragDefaults,
    track_motion: bool,
    have_drag: bool,
}

#[derive(Default)]
pub(super) struct WidgetDragState {
    source: RefCell<Option<WidgetDragSource>>,
    destination: RefCell<Option<WidgetDragDestination>>,
    controller: RefCell<Option<EventController>>,
    begin: Signal<WidgetDragSourceEvent>,
    begin_after: Signal<WidgetDragSourceEvent>,
    end: Signal<WidgetDragSourceEvent>,
    end_after: Signal<WidgetDragSourceEvent>,
    data_delete: Signal<WidgetDragSourceEvent>,
    data_delete_after: Signal<WidgetDragSourceEvent>,
    data_get: Signal<WidgetDragDataRequest>,
    data_get_after: Signal<WidgetDragDataRequest>,
    failure: Signal<WidgetDragFailure, bool>,
    failure_after: Signal<WidgetDragFailure, bool>,
    motion_decision: Signal<WidgetDragDestinationEvent, bool>,
    motion_decision_after: Signal<WidgetDragDestinationEvent, bool>,
    drop_decision: Signal<WidgetDragDestinationEvent, bool>,
    drop_decision_after: Signal<WidgetDragDestinationEvent, bool>,
    leave_notification: Signal<WidgetDragLeave>,
    leave_notification_after: Signal<WidgetDragLeave>,
    data_received: Signal<WidgetDragDataReceived>,
    data_received_after: Signal<WidgetDragDataReceived>,
    site_drag: RefCell<Option<WidgetDragContext>>,
    dest_hooks: RefCell<Option<WidgetDragDestHooks>>,
    drop_tracker: RefCell<Option<Rc<WidgetDropTracker>>>,
}

struct WidgetDragDestHooks { realize: HandlerId, hierarchy: HandlerId }
struct WidgetDragPress { button: u32, point: GdkEventPoint, epoch: OwnerId, device: Option<WeakGdkDevice> }
struct WidgetDragController { owner: WeakWidgetState, press: RefCell<Option<WidgetDragPress>> }

impl EventControllerClass for WidgetDragController {
    fn handle_event(&self, _controller: &EventController, event: &GdkEvent) -> Result<bool, ToolkitError> {
        let Some(widget) = self.owner.upgrade().filter(|w| !w.is_destroyed()) else { return Ok(false); };
        let Some(source) = widget.inner.drag.source.borrow().clone().filter(|_| widget.is_sensitive() && widget.is_visible()) else {
            self.press.take();
            return Ok(false);
        };
        let mask = |button: u32| GDK_BUTTON1_MASK << (button - 1);
        match event.get_event_type() {
            GdkEventType::ButtonPress => {
                let (Some(button), Some(point)) = (event.get_button(), event.get_coords()) else { return Ok(false); };
                if button == 0 || button > WIDGET_DRAG_MAX_BUTTON || source.buttons & mask(button) == 0 || !point.x.is_finite() || !point.y.is_finite() {
                    self.press.take();
                    return Ok(false);
                }
                self.press.replace(Some(WidgetDragPress { button, point, epoch: source.epoch, device: event.get_device().map(|d| d.downgrade()) }));
            }
            GdkEventType::ButtonRelease | GdkEventType::GrabBroken => { self.press.take(); }
            GdkEventType::MotionNotify => {
                let Some(point) = event.get_coords() else { return Ok(false); };
                let Some((button, start, epoch, device)) = self.press.borrow().as_ref().map(|p| (p.button, p.point, p.epoch, p.device.as_ref().and_then(|d| d.upgrade()))) else {
                    return Ok(false);
                };
                if source.epoch != epoch || device != event.get_device() || event.get_state().unwrap_or(0) & mask(button) == 0 || !point.x.is_finite() || !point.y.is_finite() {
                    self.press.take();
                    return Ok(false);
                }
                if ![start.x, start.y, point.x, point.y].into_iter().all(|v| v >= f64::from(i32::MIN) && v <= f64::from(i32::MAX)) {
                    return Err(ToolkitError::new(ErrorDomain::Input, ErrorKind::InvalidArgument, "controller: invalid event"));
                }
                if widget.drag_check_threshold(start.x as i32, start.y as i32, point.x as i32, point.y as i32)? {
                    self.press.take();
                    let req = widget.drag_request(event, button, start).map_err(|_| ToolkitError::new(ErrorDomain::Input, ErrorKind::Stale, "controller: stale operation"))?;
                    widget.spawn_drag_begin(&req);
                    return Ok(true);
                }
            }
            _ => {}
        }
        Ok(false)
    }

    fn reset(&self, _controller: &EventController) -> Result<(), ToolkitError> { self.press.take(); Ok(()) }
}

struct WidgetDragRequestInner {
    source: WeakWidgetState,
    epoch: OwnerId,
    targets: Vec<SelectionTargetEntry>,
    actions: GdkDragActions,
    event: GdkEvent,
    button: u32,
    start: GdkEventPoint,
    started: Cell<bool>,
    admission: Option<Rc<dyn Fn() -> bool>>,
    origin: Option<(i32, i32)>,
    site_icon: bool,
}

#[derive(Clone)]
pub struct WidgetDragRequest(Rc<WidgetDragRequestInner>);

impl WidgetDragRequest {
    fn policy_current(&self, source: &WidgetState) -> Result<(), ToolkitError> {
        let current = match &self.0.admission {
            Some(adm) => adm(),
            None => source.inner.drag.source.borrow().as_ref().ok_or_else(err_drag_missing_src)?.epoch == self.0.epoch,
        };
        if current { Ok(()) } else { Err(err_drag_stale()) }
    }

    pub fn targets(&self) -> &[SelectionTargetEntry] { &self.0.targets }
    pub fn actions(&self) -> GdkDragActions { self.0.actions }
    pub fn button(&self) -> u32 { self.0.button }
    pub fn start(&self) -> GdkEventPoint { self.0.start }
    pub fn event(&self) -> &GdkEvent { &self.0.event }

    pub async fn begin(&self, offers: Vec<GdkDragOffer>, icon: Option<&GdkWindow>) -> Result<WidgetDragContext, ToolkitError> {
        self.begin_source(Some(offers), icon).await
    }

    pub async fn begin_with_callbacks(&self, icon: Option<&GdkWindow>) -> Result<WidgetDragContext, ToolkitError> {
        self.begin_source(None, icon).await
    }

    async fn begin_source(&self, offers: Option<Vec<GdkDragOffer>>, icon: Option<&GdkWindow>) -> Result<WidgetDragContext, ToolkitError> {
        let source = self.0.source.upgrade().ok_or_else(err_drag_stale)?;
        source.ensure_live().map_err(err_drag_widget)?;
        let body = source.capture_owning_body().map_err(err_drag_widget)?;
        self.policy_current(&source)?;
        if offers.as_ref().is_some_and(|os| os.is_empty() || os.iter().any(|o| !self.0.targets.iter().any(|t| t.target.name() == o.target.as_str()))) {
            return Err(err_drag_offer());
        }
        if self.0.started.replace(true) {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::AlreadyAttached, "widget drag: already started"));
        }
        let window = source.native_or_parent_window().map_err(err_drag_native)?.ok_or_else(err_drag_missing_win)?;
        let runtime = source.timer_event_runtime().ok().flatten();
        let device = match self.0.event.get_device() { Some(d) => d, None => default_drag_pointer(&window)? };
        let time = match self.0.event.get_time() {
            GDK_CURRENT_TIME => runtime.as_ref().map_or(GDK_CURRENT_TIME, |r| r.get_current_event_time()),
            t => t,
        };
        source.reset_controllers();
        let start = self.start_point(&source, &window, &device).await?;
        let native = match offers {
            Some(offers) => GdkDragContext::begin(&window, &device, offers, self.0.actions, icon, time).await,
            None => {
                let mut atoms = GdkAtomTable::new();
                let mut targets: Vec<GdkAtom> = Vec::new();
                for entry in &self.0.targets {
                    if !targets.iter().any(|t| t.as_str() == entry.target.name()) {
                        targets.push(atoms.intern(entry.target.name(), false).map_err(|_| err_drag_offer())?);
                    }
                }
                GdkDragContext::begin_deferred(&window, &device, targets, self.selection_provider(&source), self.0.actions, icon, time).await
            }
        }
        .map_err(err_drag_err)?;
        native.set_start_point(start.0, start.1, time);
        let managed = match &runtime { Some(r) => self.manage(&native, &window, r).await, None => Ok(false) };
        let managed = match managed {
            Ok(m) if self.policy_current(&source).is_ok() => m,
            failed => {
                let _ = native.abort(GdkDragCancelReason::Error, time).await;
                return Err(failed.err().unwrap_or_else(|| ToolkitError::new(ErrorDomain::Widget, ErrorKind::Stale, "widget drag: stale native begin")));
            }
        };
        if let Err(err) = source.bind_drag_source_lifecycle(&native, body) {
            let _ = native.abort(GdkDragCancelReason::Error, time).await;
            return Err(ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("widget drag: source binding: {err:?}")));
        }
        let context = WidgetDragContext { native, source: Some(source.downgrade()) };
        source.dispatch_drag_source(WidgetDragSourceKind::Begin, &context);
        let icon_state = context.native.widget_icon();
        if icon_state.image.borrow().is_none() && context.native.phase() == GdkDragPhase::Dragging {
            let site = self.0.site_icon.then(|| source.inner.drag.source.borrow().as_ref().and_then(|s| s.icon.clone())).flatten();
            let image = match site {
                Some(img) => {
                    if img.icon_provider().is_none() { img.set_icon_provider(source_icon_provider(Some(&source))).map_err(err_drag_img)?; }
                    img
                }
                None => default_drag_icon(&source)?,
            };
            context.set_icon(&image, WIDGET_DRAG_ICON_HOTSPOT)?;
        }
        if icon_state.image.borrow().is_some() { let _ = context.refresh_icon().await; }
        if managed { context.native.queue_managed_motion(start.0, start.1, self.0.event.get_state().unwrap_or(0), time); }
        Ok(context)
    }

    async fn manage(&self, native: &GdkDragContext, window: &GdkWindow, runtime: &EventRuntime) -> Result<bool, ToolkitError> {
        let display = window.native_display().native_desktop().ok_or_else(err_drag_missing_win)?;
        native.bind_event_runtime(&display, runtime).await.map_err(err_drag_err)?;
        if native.manage_dnd(window, self.0.actions).await.map_err(err_drag_err)? {
            Ok(true)
        } else {
            Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::Native, "widget drag: grab failed"))
        }
    }

    async fn start_point(&self, source: &WidgetState, window: &GdkWindow, device: &GdkDevice) -> Result<(i32, i32), ToolkitError> {
        if let Some((x, y)) = self.0.origin {
            let toplevel = source.get_toplevel().map_err(err_drag_widget)?;
            let (x, y) = source.translate_coordinates(&toplevel, x, y).map_err(err_drag_widget)?.ok_or_else(err_drag_policy)?;
            let top_window = toplevel.get_window().ok_or_else(err_drag_missing_win)?;
            let pt = top_window.get_root_coords(f64::from(x), f64::from(y)).await.map_err(err_drag_native)?;
            return Ok((i32::from(pt.native_x), i32::from(pt.native_y)));
        }
        if let Some(root) = self.0.event.get_root_coords()
            .filter(|_| self.0.event.get_event_type() == GdkEventType::MotionNotify)
            .filter(|r| r.x.is_finite() && r.y.is_finite())
        {
            return Ok((root.x as i32, root.y as i32));
        }
        device.query_drag_position(window).await.map_err(|e| {
            err_drag_err(ToolkitError::message(ErrorDomain::Native, ErrorKind::InvalidArgument, format!("gdk drag: device query: {e:?}")))
        })
    }

    fn selection_provider(&self, source: &WidgetState) -> Rc<dyn Fn(&GdkDragContext, &GdkDragSelectionRequest) -> Result<Option<GdkDragPayload>, ToolkitError>> {
        let (owner, entries) = (source.downgrade(), self.0.targets.clone());
        Rc::new(move |native, request| {
            let owner = owner.upgrade().ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::InvalidArgument, "gdk drag: invalid state"))?;
            let context = WidgetDragContext { native: native.clone(), source: Some(owner.downgrade()) };
            match request {
                GdkDragSelectionRequest::Data { target, time } => {
                    let entry = entries.iter().find(|e| e.target.name() == target.as_str()).ok_or_else(err_gdk_offer)?;
                    owner.dispatch_drag_data(&context, entry, *time)
                }
                GdkDragSelectionRequest::Delete { .. } => {
                    owner.dispatch_drag_source(WidgetDragSourceKind::DataDelete, &context);
                    Ok(None)
                }
            }
        })
    }
}

#[derive(Clone)]
pub struct WidgetDragContext { native: GdkDragContext, source: Option<WeakWidgetState> }

#[derive(Clone)]
pub struct WeakWidgetDragContext { native: WeakGdkDragContext, source: Option<WeakWidgetState> }

pub fn drag_get_source_widget(context: &GdkDragContext) -> Option<OwnedWidget> {
    let window = context.get_source_window();
    window.get_display().local_drag_source(&window, context)
}

pub async fn drag_cancel(context: &GdkDragContext) -> Option<Result<(), ToolkitError>> {
    let source = context.widget_source()?;
    let time = source.current_event_runtime().ok().flatten().map_or(GDK_CURRENT_TIME, |r| r.get_current_event_time());
    drag_cancel_at(context, time).await
}

pub async fn drag_cancel_at(context: &GdkDragContext, time: u32) -> Option<Result<(), ToolkitError>> {
    context.widget_source()?;
    Some(context.cancel_widget_source(time).await)
}

impl WeakWidgetDragContext {
    pub fn upgrade(&self) -> Option<WidgetDragContext> {
        self.native.upgrade().map(|native| WidgetDragContext { native, source: self.source.clone() })
    }
    pub fn same_context(&self, native: &GdkDragContext) -> bool { self.native.same_context(native) }
}

impl WidgetDragContext {
    pub fn set_icon(&self, image: &Image, hotspot: (i16, i16)) -> Result<(), ToolkitError> {
        if self.native.phase() != GdkDragPhase::Dragging { return Err(err_drag_stale()); }
        let state = self.native.widget_icon();
        state.presented.borrow_mut().take();
        state.image.replace(Some(image.clone()));
        state.hotspot.set(hotspot);
        Ok(())
    }

    pub async fn refresh_icon(&self) -> Result<(), ToolkitError> {
        let state = self.native.widget_icon();
        let image = state.image.borrow().clone().ok_or_else(err_drag_policy)?;
        let scale = self.native.presentation_scale();
        let (before, hotspot) = (image.snapshot(), state.hotspot.get());
        if state.presented.borrow().as_ref().is_some_and(|s| Rc::ptr_eq(&s.snapshot, &before) && s.scale == scale && s.hotspot == hotspot) {
            return Ok(());
        }
        let snapshot = image.prepare_snapshot_at_scale(scale).map_err(err_drag_img)?;
        let logical = snapshot.logical_dimensions.or_else(|| snapshot.storage.pixels().map(|p| p.dimensions())).ok_or_else(err_drag_policy)?;
        let edge = |v: i64| scale.snap_edge(v).map_err(|_| err_drag_policy());
        let width = u16::try_from(edge(i64::from(logical.width()))?).ok().filter(|&v| v > 0).ok_or_else(err_drag_policy)?;
        let height = u16::try_from(edge(i64::from(logical.height()))?).ok().filter(|&v| v > 0).ok_or_else(err_drag_policy)?;
        let dims = PixelDimensions::new(u32::from(width), u32::from(height)).map_err(err_drag_img)?;
        let mut surface = CpuSurface::new(dims, RgbaPixel::TRANSPARENT).map_err(err_drag_img)?;
        let mut native = (*snapshot).clone();
        native.logical_dimensions = Some(dims);
        native.paint(&mut surface, dims.bounds(), dims.bounds(), RgbProfile::Srgb).map_err(err_drag_img)?;
        let scaled = |v: i16| i16::try_from(edge(i64::from(v))?).map_err(|_| err_drag_policy());
        self.native.set_icon_surface(&surface, (scaled(hotspot.0)?, scaled(hotspot.1)?)).await.map_err(err_drag_err)?;
        if Rc::ptr_eq(&image.snapshot(), &snapshot) && state.hotspot.get() == hotspot && self.native.presentation_scale() == scale {
            state.presented.replace(Some(WidgetDragIconPresentation { snapshot, scale, hotspot }));
        }
        Ok(())
    }

    pub fn downgrade(&self) -> WeakWidgetDragContext { WeakWidgetDragContext { native: self.native.downgrade(), source: self.source.clone() } }
    pub fn from_native(native: GdkDragContext) -> Self { Self { native, source: None } }
    pub fn native(&self) -> &GdkDragContext { &self.native }

    pub fn source_widget(&self) -> Option<WidgetState> {
        if let Some(body) = drag_get_source_widget(&self.native) { return Some(body.widget_state()); }
        if self.native.widget_source_registered() { return None; }
        self.source.as_ref().and_then(WeakWidgetState::upgrade).filter(|s| !s.is_destroyed())
    }
}

#[derive(Clone)]
pub struct WidgetDragMotion {
    pub context: WidgetDragContext,
    pub position: GdkEventPoint,
    pub time: u32,
    pub target: Option<SelectionTargetEntry>,
    pub suggested: Option<GdkDragAction>,
    pub default_highlight: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum WidgetDragResult { Success = 0, NoTarget = 1, UserCancelled = 2, TimeoutExpired = 3, GrabBroken = 4, Error = 5 }

impl From<GdkDragCancelReason> for WidgetDragResult {
    fn from(reason: GdkDragCancelReason) -> Self {
        match reason {
            GdkDragCancelReason::User => Self::UserCancelled,
            GdkDragCancelReason::NoTarget => Self::NoTarget,
            GdkDragCancelReason::SelectionLost | GdkDragCancelReason::Rejected | GdkDragCancelReason::Error => Self::Error,
        }
    }
}

#[derive(Clone)]
pub struct WidgetDragFailure { pub widget: WidgetState, pub context: WidgetDragContext, pub result: WidgetDragResult }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WidgetDragDestinationKind { Motion, Drop }

#[derive(Clone)]
pub struct WidgetDragDestinationEvent { pub widget: WidgetState, pub context: WidgetDragDataContext, pub position: GdkEventPoint, pub time: u32 }

#[derive(Clone)]
pub struct WidgetDragLeave { pub widget: WidgetState, pub context: WidgetDragDataContext, pub time: u32 }

#[derive(Clone)]
pub enum WidgetDragDataContext { Source(WidgetDragContext), Destination(GdkDropContext) }

impl From<WidgetDragContext> for WidgetDragDataContext {
    fn from(context: WidgetDragContext) -> Self { Self::Source(context) }
}

impl WidgetDragDataContext {
    pub fn get_suggested_action(&self) -> Option<GdkDragAction> {
        match self { Self::Source(c) => c.native().get_suggested_action(), Self::Destination(c) => c.get_suggested_action() }
    }
    pub fn get_actions(&self) -> GdkDragActions {
        match self { Self::Source(c) => c.native().get_actions(), Self::Destination(c) => c.get_actions() }
    }
    pub fn source(&self) -> Option<WidgetDragContext> {
        match self { Self::Source(c) => Some(c.clone()), Self::Destination(c) => c.local_source().map(WidgetDragContext::from_native) }
    }
    pub fn source_widget(&self) -> Option<WidgetState> { self.source().and_then(|c| c.source_widget()) }
}

#[derive(Clone)]
pub struct WidgetDragDataEvent { pub widget: WidgetState, pub context: WidgetDragDataContext, pub position: GdkEventPoint, pub time: u32 }

pub struct WidgetDragDataReceived { pub event: WidgetDragDataEvent, pub info: u32, data: RefCell<SelectionData> }

impl WidgetDragDataReceived {
    pub fn data(&self) -> Result<SelectionData, ToolkitError> { Ok(self.data.borrow().copy()) }
    pub fn set_data(&self, data: SelectionData) -> Result<(), ToolkitError> { replace_selection_payload(&self.data, data) }
}

fn drag_payload(data: &SelectionData) -> Result<Option<GdkDragPayload>, ToolkitError> {
    let Some(data_type) = data.data_type() else { return Ok(None); };
    let bytes = data.data().ok_or_else(err_gdk_offer)?;
    let fmt = data.format().ok_or_else(err_gdk_offer)?;
    let payload = selection_bytes_to_property(fmt, bytes).map_err(|e| ToolkitError::message(ErrorDomain::Native, ErrorKind::Native, format!("gdk drag: native: {e:?}")))?;
    let property_type = GdkAtomTable::new().intern(data_type.name(), false).map_err(|_| err_gdk_offer())?;
    Ok(Some(GdkDragPayload { property_type, data: payload }))
}

fn drag_selection_data(target: &SelectionTarget) -> Result<SelectionData, ToolkitError> {
    Ok(SelectionData::new(SelectionTarget::new(GDK_DRAG_SELECTION_NAME)?, target.clone()))
}

fn require_finite(p: GdkEventPoint) -> Result<(), ToolkitError> {
    if p.x.is_finite() && p.y.is_finite() { Ok(()) } else { Err(err_drag_policy()) }
}

fn default_drag_pointer(window: &GdkWindow) -> Result<GdkDevice, ToolkitError> {
    window.native_display().native_desktop().and_then(|d| d.get_default_seat()).and_then(|s| s.get_pointer()).ok_or_else(err_drag_missing_win)
}

fn target_list_or_empty(list: Option<SharedTargetList>) -> SharedTargetList {
    list.unwrap_or_else(|| SharedTargetList::new(&[]))
}

macro_rules! for_each_drag_signal {
    ($drag:expr, $method:ident $(, $arg:expr)?) => {
        $drag.motion_decision.$method($($arg)?)
            | $drag.motion_decision_after.$method($($arg)?)
            | $drag.drop_decision.$method($($arg)?)
            | $drag.drop_decision_after.$method($($arg)?)
            | $drag.leave_notification.$method($($arg)?)
            | $drag.leave_notification_after.$method($($arg)?)
            | $drag.data_received.$method($($arg)?)
            | $drag.data_received_after.$method($($arg)?)
            | $drag.failure.$method($($arg)?)
            | $drag.failure_after.$method($($arg)?)
            | $drag.begin.$method($($arg)?)
            | $drag.begin_after.$method($($arg)?)
            | $drag.end.$method($($arg)?)
            | $drag.end_after.$method($($arg)?)
            | $drag.data_delete.$method($($arg)?)
            | $drag.data_delete_after.$method($($arg)?)
            | $drag.data_get.$method($($arg)?)
            | $drag.data_get_after.$method($($arg)?)
    };
}

impl WidgetState {
    pub fn drag_get_data(
        &self,
        context: &GdkDropContext,
        service: &GdkDropSelectionService,
        target: SelectionTarget,
        position: GdkEventPoint,
        time: u32,
    ) -> Result<impl std::future::Future<Output = Result<(), ToolkitError>> + 'static, ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        require_finite(position)?;
        let body = self.capture_owning_body().map_err(err_drag_widget)?;
        let (widget, context, service) = (self.clone(), context.clone(), service.clone());
        Ok(async move {
            let read = service.request(&context, target.clone(), time).await.map_err(err_drag_err)?;
            let finish = match target.name() {
                "DELETE" => Some(context.finish(&service, true, false, time)),
                "XmTRANSFER_SUCCESS" | "XmTRANSFER_FAILURE" => None,
                _ => {
                    widget.ensure_live().map_err(err_drag_widget)?;
                    let data = read.unwrap_or_else(|| SelectionData::new(SelectionTarget::new("XdndSelection").expect("static drag selection"), target.clone()));
                    let site = widget.inner.drag.destination.borrow().clone();
                    let default_drop = site.as_ref().is_some_and(|s| s.defaults.contains(WidgetDragDefaults::DROP));
                    let info = match site.as_ref().and_then(|s| s.targets.as_ref()) { Some(t) => t.find(target.name()), None => Some(0) };
                    let mut success = data.get_length() >= 0;
                    if let Some(info) = info.filter(|_| !default_drop || success) {
                        let data = widget.dispatch_data_received(WidgetDragDataContext::Destination(context.clone()), position, data, info, time)?;
                        success = data.get_length() >= 0;
                    }
                    let delete = context.get_selected_action() == Some(GdkDragAction::Move);
                    default_drop.then(|| context.finish(&service, success, delete, time))
                }
            };
            drop(body);
            if let Some(finish) = finish { finish.await.map_err(err_drag_err)?; }
            Ok(())
        })
    }

    pub fn dispatch_drag_failed(&self, context: &WidgetDragContext, result: WidgetDragResult) -> Result<bool, ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        let event = WidgetDragFailure { widget: self.clone(), context: context.clone(), result };
        let s = &self.inner.drag;
        Ok(emit_decision(&s.failure, &s.failure_after, &event, || self.inner.class.drag_failed(&event)))
    }

    pub fn connect_drag_failed(&self, after: bool, cb: impl Fn(&WidgetDragFailure) -> bool + 'static) -> Result<HandlerId, ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        Ok(if after { &self.inner.drag.failure_after } else { &self.inner.drag.failure }.connect(cb))
    }

    fn emit_drag_leave(&self, context: WidgetDragDataContext, time: u32) -> Result<(), ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        let event = WidgetDragLeave { widget: self.clone(), context, time };
        let s = &self.inner.drag;
        emit_notification(&s.leave_notification, &s.leave_notification_after, &event, || self.inner.class.drag_leave(&event));
        Ok(())
    }

    pub fn dispatch_drag_data_received(&self, context: &WidgetDragContext, position: GdkEventPoint, data: SelectionData, info: u32, time: u32) -> Result<SelectionData, ToolkitError> {
        self.dispatch_data_received(WidgetDragDataContext::Source(context.clone()), position, data, info, time)
    }

    fn dispatch_data_received(&self, context: WidgetDragDataContext, position: GdkEventPoint, data: SelectionData, info: u32, time: u32) -> Result<SelectionData, ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        require_finite(position)?;
        let event = WidgetDragDataReceived {
            event: WidgetDragDataEvent { widget: self.clone(), context, position, time },
            info,
            data: RefCell::new(data),
        };
        let s = &self.inner.drag;
        emit_notification(&s.data_received, &s.data_received_after, &event, || self.inner.class.drag_data_received(&event));
        Ok(event.data.into_inner())
    }

    pub fn connect_drag_leave(&self, after: bool, cb: impl Fn(&WidgetDragLeave) + 'static) -> Result<HandlerId, ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        Ok(if after { &self.inner.drag.leave_notification_after } else { &self.inner.drag.leave_notification }.connect(cb))
    }

    pub fn connect_drag_data_received(&self, after: bool, cb: impl Fn(&WidgetDragDataReceived) + 'static) -> Result<HandlerId, ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        Ok(if after { &self.inner.drag.data_received_after } else { &self.inner.drag.data_received }.connect(cb))
    }

    fn drag_decision_signals(&self, kind: WidgetDragDestinationKind) -> (&Signal<WidgetDragDestinationEvent, bool>, &Signal<WidgetDragDestinationEvent, bool>) {
        let s = &self.inner.drag;
        match kind {
            WidgetDragDestinationKind::Motion => (&s.motion_decision, &s.motion_decision_after),
            WidgetDragDestinationKind::Drop => (&s.drop_decision, &s.drop_decision_after),
        }
    }

    fn emit_drag_destination(&self, kind: WidgetDragDestinationKind, context: WidgetDragDataContext, position: GdkEventPoint, time: u32) -> Result<bool, ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        require_finite(position)?;
        let event = WidgetDragDestinationEvent { widget: self.clone(), context, position, time };
        let (normal, after) = self.drag_decision_signals(kind);
        Ok(emit_decision(normal, after, &event, || match kind {
            WidgetDragDestinationKind::Motion => self.inner.class.drag_motion(&event),
            WidgetDragDestinationKind::Drop => self.inner.class.drag_drop(&event),
        }))
    }

    fn connect_drag_destination_decision(&self, kind: WidgetDragDestinationKind, after: bool, cb: impl Fn(&WidgetDragDestinationEvent) -> bool + 'static) -> Result<HandlerId, ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        let (n, a) = self.drag_decision_signals(kind);
        Ok(if after { a } else { n }.connect(cb))
    }

    pub fn connect_drag_motion(&self, after: bool, cb: impl Fn(&WidgetDragDestinationEvent) -> bool + 'static) -> Result<HandlerId, ToolkitError> {
        self.connect_drag_destination_decision(WidgetDragDestinationKind::Motion, after, cb)
    }

    pub fn connect_drag_drop(&self, after: bool, cb: impl Fn(&WidgetDragDestinationEvent) -> bool + 'static) -> Result<HandlerId, ToolkitError> {
        self.connect_drag_destination_decision(WidgetDragDestinationKind::Drop, after, cb)
    }

    pub fn drag_source_set(&self, buttons: u32, targets: &[SelectionTargetEntry], actions: GdkDragActions) -> Result<(), ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        let list = SharedTargetList::new(targets);
        if self.inner.drag.controller.borrow().is_none() {
            let mask = GdkEventMask::BUTTON_PRESS.union(GdkEventMask::BUTTON_RELEASE).union(GdkEventMask::BUTTON_MOTION);
            let controller = EventController::with_class_mask(
                self, Rc::new(WidgetDragController { owner: self.downgrade(), press: RefCell::new(None) }), mask,
            )
            .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("widget drag: controller: {e:?}")))?;
            controller.run_as_class_handler(ClassHandlerSlot::BeforeChainUp);
            self.inner.drag.controller.replace(Some(controller));
        }
        let mut source = self.inner.drag.source.borrow_mut();
        let icon = source.as_ref().and_then(|s| s.icon.clone());
        *source = Some(WidgetDragSource { epoch: OwnerId::new(), buttons, targets: Some(list), actions, icon });
        drop(source);
        self.notify_property("events");
        Ok(())
    }

    pub fn drag_source_unset(&self) -> Result<(), ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        self.inner.drag.source.take();
        if let Some(c) = self.inner.drag.controller.take() {
            c.detach().map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("widget drag: controller: {e:?}")))?;
        }
        Ok(())
    }

    fn store_drag_source_icon(&self, image: Option<Image>) -> Result<(), ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        let retired = std::mem::replace(&mut self.inner.drag.source.borrow_mut().as_mut().ok_or_else(err_drag_missing_src)?.icon, image);
        drop(retired);
        Ok(())
    }

    pub fn drag_source_set_icon_pixbuf(&self, pixels: Arc<ImagePixels>) -> Result<(), ToolkitError> {
        self.store_drag_source_icon(Some(Image::new_from_pixels(pixels)))
    }

    pub fn drag_source_set_icon_name(&self, name: &str, provider: Option<Rc<dyn ImageIconProvider>>) -> Result<(), ToolkitError> {
        if name.is_empty() { return self.store_drag_source_icon(None); }
        let image = drag_icon_image(provider)?;
        image.set_from_icon_name(Some(name), IconSize::DRAG_AND_DROP).map_err(err_drag_img)?;
        self.store_drag_source_icon(Some(image))
    }

    pub fn drag_source_set_icon_gicon(&self, icon: Arc<ImageGicon>, provider: Option<Rc<dyn ImageIconProvider>>) -> Result<(), ToolkitError> {
        let image = drag_icon_image(provider)?;
        image.set_from_gicon(Some(icon), IconSize::DRAG_AND_DROP).map_err(err_drag_img)?;
        self.store_drag_source_icon(Some(image))
    }

    pub fn drag_source_get_target_list(&self) -> Option<SharedTargetList> {
        self.inner.drag.source.borrow().as_ref().and_then(|s| s.targets.clone())
    }

    pub fn drag_source_set_target_list(&self, list: Option<&SharedTargetList>) -> Result<(), ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        let mut source = self.inner.drag.source.borrow_mut();
        let source = source.as_mut().ok_or_else(err_drag_missing_src)?;
        source.targets = list.cloned();
        source.epoch = OwnerId::new();
        Ok(())
    }

    fn extend_drag_source_targets(&self, add: impl FnOnce(&SharedTargetList) -> Result<(), ToolkitError>) -> Result<(), ToolkitError> {
        let list = target_list_or_empty(self.drag_source_get_target_list());
        add(&list).map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("widget drag: targets: {e:?}")))?;
        self.drag_source_set_target_list(Some(&list))
    }

    pub fn drag_source_add_text_targets(&self, locale: Option<&SelectionTarget>) -> Result<(), ToolkitError> {
        self.extend_drag_source_targets(|l| l.add_text_targets(0, locale))
    }
    pub fn drag_source_add_image_targets(&self) -> Result<(), ToolkitError> {
        self.extend_drag_source_targets(|l| { l.add_image_targets(0, true); Ok(()) })
    }
    pub fn drag_source_add_uri_targets(&self) -> Result<(), ToolkitError> {
        self.extend_drag_source_targets(|l| { l.add_uri_targets(0, false); Ok(()) })
    }

    pub fn drag_request(&self, event: &GdkEvent, button: u32, start: GdkEventPoint) -> Result<WidgetDragRequest, ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        require_finite(start)?;
        let source = self.inner.drag.source.borrow().clone().ok_or_else(err_drag_missing_src)?;
        Ok(WidgetDragRequest(Rc::new(WidgetDragRequestInner {
            source: self.downgrade(), epoch: source.epoch,
            targets: source.targets.as_ref().map(|l| l.to_table()).unwrap_or_default(),
            actions: source.actions, event: event.clone(), button, start,
            started: Cell::new(false), admission: None, origin: None, site_icon: true,
        })))
    }

    pub async fn drag_begin_with_coordinates(
        &self,
        targets: Option<&SharedTargetList>,
        actions: GdkDragActions,
        button: u32,
        event: Option<&GdkEvent>,
        x: i32,
        y: i32,
    ) -> Result<WidgetDragContext, ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        let origin = (x != WIDGET_DRAG_UNSET_COORDINATE && y != WIDGET_DRAG_UNSET_COORDINATE).then_some((x, y));
        let event = event.cloned().unwrap_or_else(|| GdkEvent::new(GdkEventType::Nothing));
        let start = event.get_coords().unwrap_or(GdkEventPoint { x: f64::from(x), y: f64::from(y) });
        WidgetDragRequest(Rc::new(WidgetDragRequestInner {
            source: self.downgrade(), epoch: OwnerId::new(),
            targets: targets.map(|l| l.to_table()).unwrap_or_default(),
            actions, event, button, start, started: Cell::new(false),
            admission: Some(Rc::new(|| true)), origin, site_icon: false,
        }))
        .begin_with_callbacks(None)
        .await
    }

    pub async fn drag_begin(&self, targets: Option<&SharedTargetList>, actions: GdkDragActions, button: u32, event: Option<&GdkEvent>) -> Result<WidgetDragContext, ToolkitError> {
        self.drag_begin_with_coordinates(targets, actions, button, event, WIDGET_DRAG_UNSET_COORDINATE, WIDGET_DRAG_UNSET_COORDINATE).await
    }

    fn reset_controllers(&self) {
        for c in self.inner.controllers.borrow().clone() { let _ = c.reset(); }
    }

    fn spawn_drag_begin(&self, request: &WidgetDragRequest) {
        let Ok(Some(runtime)) = self.current_event_runtime() else { return; };
        let (request, source) = (request.clone(), self.downgrade());
        runtime.context().spawn_local(async move {
            if request.0.started.get() { return; }
            let Ok(context) = request.begin_with_callbacks(None).await else { return; };
            if let Some(src) = source.upgrade().filter(|s| !s.is_destroyed()) && context.native.phase() == GdkDragPhase::Dragging {
                src.inner.drag.site_drag.replace(Some(context));
            }
        });
    }

    pub fn drag_dest_set(&self, defaults: WidgetDragDefaults, targets: Option<&[SelectionTargetEntry]>, actions: GdkDragActions) -> Result<(), ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        let track_motion = self.drag_dest_get_track_motion();
        self.inner.drag.destination.replace(Some(WidgetDragDestination {
            targets: targets.map(SharedTargetList::new), actions, defaults, track_motion, have_drag: false,
        }));
        self.watch_drag_dest_toplevel()
    }

    pub fn drag_dest_unset(&self) -> Result<(), ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        self.unwatch_drag_dest_toplevel();
        self.inner.drag.destination.take();
        Ok(())
    }

    fn watch_drag_dest_toplevel(&self) -> Result<(), ToolkitError> {
        self.unwatch_drag_dest_toplevel();
        if self.get_realized() { self.register_drop_toplevel(); }
        let weak = self.downgrade();
        let realize = self.connect_native_lifecycle(WidgetNativeLifecycleKind::Realize, true, move |_| {
            if let Some(w) = weak.upgrade() { w.register_drop_toplevel(); }
        }).map_err(err_drag_widget)?;
        let weak = self.downgrade();
        let hierarchy = match self.connect_parent_lifecycle(WidgetParentLifecycleKind::HierarchyChanged, true, move |_| {
            if let Some(w) = weak.upgrade() { w.register_drop_toplevel(); }
        }) {
            Ok(h) => h,
            Err(err) => {
                self.disconnect_native_lifecycle(WidgetNativeLifecycleKind::Realize, realize);
                return Err(err_drag_widget(err));
            }
        };
        self.inner.drag.dest_hooks.replace(Some(WidgetDragDestHooks { realize, hierarchy }));
        Ok(())
    }

    fn unwatch_drag_dest_toplevel(&self) {
        let Some(hooks) = self.inner.drag.dest_hooks.take() else { return; };
        self.disconnect_native_lifecycle(WidgetNativeLifecycleKind::Realize, hooks.realize);
        self.disconnect_parent_lifecycle(WidgetParentLifecycleKind::HierarchyChanged, hooks.hierarchy);
    }

    fn register_drop_toplevel(&self) {
        let Ok(toplevel) = self.get_toplevel() else { return; };
        if !toplevel.is_toplevel() || !toplevel.get_realized() { return; }
        let (Some(window), Ok(Some(context))) = (toplevel.get_window(), toplevel.native_work_context()) else { return; };
        WidgetDropTracker::install(&toplevel, &window, &context);
        context.spawn_local(async move { let _ = window.register_dnd().await; });
    }

    pub fn drag_dest_get_target_list(&self) -> Option<SharedTargetList> {
        self.inner.drag.destination.borrow().as_ref().and_then(|d| d.targets.clone())
    }

    fn update_drag_destination(&self, update: impl FnOnce(&mut WidgetDragDestination)) -> Result<(), ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        update(self.inner.drag.destination.borrow_mut().as_mut().ok_or_else(err_drag_missing_dst)?);
        Ok(())
    }

    pub fn drag_dest_set_target_list(&self, list: Option<&SharedTargetList>) -> Result<(), ToolkitError> {
        self.update_drag_destination(|d| d.targets = list.cloned())
    }

    fn extend_drag_dest_targets(&self, add: impl FnOnce(&SharedTargetList) -> Result<(), ToolkitError>) -> Result<(), ToolkitError> {
        let list = target_list_or_empty(self.drag_dest_get_target_list());
        add(&list).map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("widget drag: targets: {e:?}")))?;
        self.drag_dest_set_target_list(Some(&list))
    }

    pub fn drag_dest_add_text_targets(&self, locale: Option<&SelectionTarget>) -> Result<(), ToolkitError> {
        self.extend_drag_dest_targets(|l| l.add_text_targets(0, locale))
    }
    pub fn drag_dest_add_image_targets(&self) -> Result<(), ToolkitError> {
        self.extend_drag_dest_targets(|l| { l.add_image_targets(0, false); Ok(()) })
    }
    pub fn drag_dest_add_uri_targets(&self) -> Result<(), ToolkitError> {
        self.extend_drag_dest_targets(|l| { l.add_uri_targets(0, false); Ok(()) })
    }
    pub fn drag_dest_set_track_motion(&self, track: bool) -> Result<(), ToolkitError> {
        self.update_drag_destination(|d| d.track_motion = track)
    }
    pub fn drag_dest_get_track_motion(&self) -> bool {
        self.inner.drag.destination.borrow().as_ref().is_some_and(|d| d.track_motion)
    }

    fn find_matching_target(&self, list: Option<&SharedTargetList>, source: Option<WidgetState>, offered: &[GdkAtom]) -> Result<Option<SelectionTargetEntry>, ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        let Some(list) = list.cloned().or_else(|| self.drag_dest_get_target_list()) else { return Ok(None); };
        let same_widget = source.as_ref().is_some_and(|s| s.shares_state_with(self));
        Ok(list.to_table().into_iter().find(|e| e.flags.permits(source.is_some(), same_widget) && offered.iter().any(|o| o.as_str() == e.target.name())))
    }

    pub fn drag_dest_find_target<C: Clone + Into<WidgetDragDataContext>>(&self, context: &C, list: Option<&SharedTargetList>) -> Result<Option<SelectionTargetEntry>, ToolkitError> {
        match context.clone().into() {
            WidgetDragDataContext::Source(c) => self.find_matching_target(list, c.source_widget(), &c.native.list_targets()),
            WidgetDragDataContext::Destination(d) => self.drop_dest_find_target(&d, list),
        }
    }

    pub fn drag_highlight(&self) -> Result<(), WidgetError> { self.set_state_flags(WidgetStateFlags::DROP_ACTIVE, false) }
    pub fn drag_unhighlight(&self) -> Result<(), WidgetError> { self.unset_state_flags(WidgetStateFlags::DROP_ACTIVE) }

    pub(super) fn retire_drag_handlers(&self) {
        let drag = &self.inner.drag;
        drag.motion_decision.disconnect_all();
        drag.motion_decision_after.disconnect_all();
        drag.drop_decision.disconnect_all();
        drag.drop_decision_after.disconnect_all();
        drag.leave_notification.disconnect_all();
        drag.leave_notification_after.disconnect_all();
        drag.data_received.disconnect_all();
        drag.data_received_after.disconnect_all();
        drag.failure.disconnect_all();
        drag.failure_after.disconnect_all();
        drag.begin.disconnect_all();
        drag.begin_after.disconnect_all();
        drag.end.disconnect_all();
        drag.end_after.disconnect_all();
        drag.data_delete.disconnect_all();
        drag.data_delete_after.disconnect_all();
        drag.data_get.disconnect_all();
        drag.data_get_after.disconnect_all();
        drop(drag.site_drag.take());
    }

    pub fn disconnect_drag_handler(&self, handler: HandlerId) -> bool {
        for_each_drag_signal!(self.inner.drag, disconnect, handler)
    }
}

#[derive(Clone)]
struct WidgetDropInfo {
    context: GdkDropContext,
    service: GdkDropSelectionService,
    widget: Option<WeakWidgetState>,
    dropped: bool,
}

#[cfg(target_os = "linux")]
struct WaylandDropQueueState {
    events: VecDeque<crate::wayland::WaylandDndEvent>,
    waker: Option<std::task::Waker>,
    closed: bool,
}

#[cfg(target_os = "linux")]
struct WaylandDropQueue {
    state: std::sync::Mutex<WaylandDropQueueState>,
}

#[cfg(target_os = "linux")]
impl WaylandDropQueue {
    fn new() -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            state: std::sync::Mutex::new(WaylandDropQueueState {
                events: VecDeque::new(),
                waker: None,
                closed: false,
            }),
        })
    }

    fn push(&self, event: crate::wayland::WaylandDndEvent) {
        let waker = if let Ok(mut s) = self.state.lock() {
            if s.closed {
                return;
            }
            s.events.push_back(event);
            s.waker.take()
        } else {
            None
        };
        if let Some(w) = waker {
            w.wake();
        }
    }

    fn close(&self) {
        let waker = if let Ok(mut s) = self.state.lock() {
            s.closed = true;
            s.waker.take()
        } else {
            None
        };
        if let Some(w) = waker {
            w.wake();
        }
    }

    fn next(self: &std::sync::Arc<Self>) -> NextWaylandDropEvent {
        NextWaylandDropEvent {
            queue: std::sync::Arc::clone(self),
        }
    }
}

#[cfg(target_os = "linux")]
struct NextWaylandDropEvent {
    queue: std::sync::Arc<WaylandDropQueue>,
}

#[cfg(target_os = "linux")]
impl std::future::Future for NextWaylandDropEvent {
    type Output = Option<crate::wayland::WaylandDndEvent>;

    fn poll(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Self::Output> {
        let Ok(mut s) = self.queue.state.lock() else {
            return std::task::Poll::Ready(None);
        };
        if let Some(event) = s.events.pop_front() {
            return std::task::Poll::Ready(Some(event));
        }
        if s.closed {
            return std::task::Poll::Ready(None);
        }
        s.waker = Some(cx.waker().clone());
        std::task::Poll::Pending
    }
}

struct WidgetDropTracker {
    toplevel: WeakWidgetState,
    window: WeakGdkWindow,
    context: WeakMainContext,
    handler: Cell<Option<HandlerId>>,
    #[cfg(target_os = "linux")]
    wayland_listener: Cell<Option<u64>>,
    #[cfg(target_os = "linux")]
    wayland_queue: Option<std::sync::Arc<WaylandDropQueue>>,
    pending: RefCell<VecDeque<X11Event>>,
    running: Cell<bool>,
    enter_atom: Cell<Option<u32>>,
    drop: RefCell<Option<WidgetDropInfo>>,
}

impl Drop for WidgetDropTracker {
    fn drop(&mut self) {
        if let (Some(w), Some(h)) = (self.window.upgrade(), self.handler.take()) { w.disconnect_event(h); }
        #[cfg(target_os = "linux")]
        {
            if let (Some(w), Some(id)) = (self.window.upgrade(), self.wayland_listener.take()) {
                w.disconnect_wayland_dnd_event(id);
            }
            if let Some(q) = &self.wayland_queue {
                q.close();
            }
        }
    }
}

impl WidgetDropTracker {
    fn install(toplevel: &WidgetState, window: &GdkWindow, context: &MainContext) {
        if toplevel.inner.drag.drop_tracker.borrow().clone().is_some_and(|t| {
            t.window.shares_state_with(&window.downgrade()) && t.context.upgrade().is_some_and(|b| b.shares_context(context))
        }) {
            return;
        }
        #[cfg(target_os = "linux")]
        let wayland_queue = window.native_display().is_wayland().then(WaylandDropQueue::new);
        let tracker = Rc::new(Self {
            toplevel: toplevel.downgrade(), window: window.downgrade(), context: context.downgrade(),
            handler: Cell::new(None),
            #[cfg(target_os = "linux")]
            wayland_listener: Cell::new(None),
            #[cfg(target_os = "linux")]
            wayland_queue: wayland_queue.clone(),
            pending: RefCell::new(VecDeque::new()), running: Cell::new(false),
            enter_atom: Cell::new(None), drop: RefCell::new(None),
        });
        let (weak, source) = (Rc::downgrade(&tracker), window.downgrade());
        let handler = window.connect_event(move |event| {
            if let (Some(t), Some(w)) = (weak.upgrade(), source.upgrade()) && crate::gdk_drag::drop_message_type(&w, event).is_some() {
                t.queue(event.clone());
            }
        });
        tracker.handler.set(Some(handler));
        #[cfg(target_os = "linux")]
        if let Some(queue) = wayland_queue {
            let push_queue = std::sync::Arc::clone(&queue);
            if let Some(listener_id) = window.connect_wayland_dnd_event(move |event| {
                push_queue.push(event);
            }) {
                tracker.wayland_listener.set(Some(listener_id));
                let weak_wl = Rc::downgrade(&tracker);
                context.spawn_local(async move {
                    while let Some(event) = queue.next().await {
                        let Some(t) = weak_wl.upgrade() else { break; };
                        t.process_wayland(&event).await;
                    }
                });
            }
        }
        drop(toplevel.inner.drag.drop_tracker.replace(Some(tracker)));
    }

    fn queue(self: &Rc<Self>, event: X11Event) {
        self.pending.borrow_mut().push_back(event);
        if self.running.replace(true) { return; }
        let Some(context) = self.context.upgrade() else {
            self.running.set(false);
            self.pending.borrow_mut().clear();
            return;
        };
        let tracker = self.clone();
        context.spawn_local(async move {
            while let Some(event) = tracker.pending.borrow_mut().pop_front() { tracker.process(&event).await; }
            tracker.running.set(false);
        });
    }

    async fn process(&self, event: &X11Event) {
        let (Some(window), Some(toplevel)) = (self.window.upgrade(), self.toplevel.upgrade()) else { return; };
        let Some(message_type) = crate::gdk_drag::drop_message_type(&window, event) else { return; };
        let enter = match self.enter_atom.get() {
            Some(a) => a,
            None => match crate::gdk_drag::xdnd_enter_atom(&window).await {
                Ok(a) => { self.enter_atom.set(Some(a)); a }
                Err(_) => return,
            },
        };
        if message_type == enter {
            if let Some(prev) = self.drop.borrow().clone().filter(|p| !p.dropped) {
                self.leave_widget(&prev, prev.context.observation().time).await;
            }
            self.drop.replace(None);
            if let Ok((context, service)) = crate::gdk_drag::accept_drop_enter(&window, event).await {
                self.drop.replace(Some(WidgetDropInfo { context, service, widget: None, dropped: false }));
            }
            return;
        }
        let Some(info) = self.drop.borrow().clone() else { return; };
        let Ok(Some(obs)) = info.context.observe_event(event) else { return; };
        let time = obs.time;
        match obs.phase {
            GdkDropPhase::Left => { self.leave_widget(&info, time).await; self.drop.replace(None); }
            phase @ (GdkDropPhase::Positioned | GdkDropPhase::Dropped) => {
                let dropped = phase == GdkDropPhase::Dropped;
                if dropped {
                    self.update(|i| i.dropped = true);
                    if let Some(cur) = self.drop.borrow().clone() { self.leave_widget(&cur, time).await; }
                    self.update(|i| i.widget = None);
                }
                let Some(root) = obs.root_position else { return; };
                let Some(point) = drop_point(&window, root).await else { return; };
                let kind = if dropped { WidgetDragDestinationKind::Drop } else { WidgetDragDestinationKind::Motion };
                let found = self.find_widget(&toplevel, point, kind, time).await;
                if !found {
                    if let Some(cur) = self.drop.borrow().clone() { self.leave_widget(&cur, time).await; }
                    self.update(|i| i.widget = None);
                    if !dropped { let _ = info.context.drag_status(None, time).await; }
                }
            }
            _ => {}
        }
    }

    #[cfg(target_os = "linux")]
    async fn process_wayland(&self, event: &crate::wayland::WaylandDndEvent) {
        let (Some(window), Some(toplevel)) = (self.window.upgrade(), self.toplevel.upgrade()) else {
            return;
        };
        let target_win = window.native_window().id();
        match event {
            crate::wayland::WaylandDndEvent::Enter {
                window_id,
                serial,
                x,
                y,
                mimes,
                source_actions,
                selected_action,
            } if *window_id == target_win => {
                if let Some(prev) = self.drop.borrow().clone().filter(|p| !p.dropped) {
                    self.leave_widget(&prev, prev.context.observation().time).await;
                }
                self.drop.replace(None);
                let Ok((context, service)) = crate::gdk_drag::accept_wayland_drop_enter(
                    &window,
                    *serial,
                    mimes,
                    *source_actions,
                    *selected_action,
                )
                .await
                else {
                    return;
                };
                context.set_wayland_position(*x, *y);
                self.drop.replace(Some(WidgetDropInfo {
                    context: context.clone(),
                    service,
                    widget: None,
                    dropped: false,
                }));
                let point = GdkEventPoint { x: *x, y: *y };
                let found = self
                    .find_widget(&toplevel, point, WidgetDragDestinationKind::Motion, 0)
                    .await;
                if !found {
                    let _ = context.drag_status(None, 0).await;
                }
            }
            crate::wayland::WaylandDndEvent::Motion {
                window_id,
                x,
                y,
                ..
            } if *window_id == target_win => {
                let Some(info) = self.drop.borrow().clone() else {
                    return;
                };
                let Ok(Some(obs)) = info.context.observe_wayland_event(event) else {
                    return;
                };
                let time = obs.time;
                let point = GdkEventPoint { x: *x, y: *y };
                let found = self
                    .find_widget(&toplevel, point, WidgetDragDestinationKind::Motion, time)
                    .await;
                if !found {
                    if let Some(cur) = self.drop.borrow().clone() {
                        self.leave_widget(&cur, time).await;
                    }
                    self.update(|i| i.widget = None);
                    let _ = info.context.drag_status(None, time).await;
                }
            }
            crate::wayland::WaylandDndEvent::Drop { window_id } if *window_id == target_win => {
                let Some(info) = self.drop.borrow().clone() else {
                    return;
                };
                let Ok(Some(obs)) = info.context.observe_wayland_event(event) else {
                    return;
                };
                let time = obs.time;
                self.update(|i| i.dropped = true);
                if let Some(cur) = self.drop.borrow().clone() {
                    self.leave_widget(&cur, time).await;
                }
                self.update(|i| i.widget = None);
                let Some((x, y)) = info.context.wayland_position() else {
                    let _ = info.context.drop_finish(false, time).await;
                    return;
                };
                let point = GdkEventPoint { x, y };
                let found = self
                    .find_widget(&toplevel, point, WidgetDragDestinationKind::Drop, time)
                    .await;
                if !found {
                    let _ = info.context.drop_finish(false, time).await;
                }
            }
            crate::wayland::WaylandDndEvent::Leave { window_id } if *window_id == target_win => {
                let Some(info) = self.drop.borrow().clone() else {
                    return;
                };
                let Ok(Some(obs)) = info.context.observe_wayland_event(event) else {
                    return;
                };
                self.leave_widget(&info, obs.time).await;
                self.drop.replace(None);
            }
            _ => {}
        }
    }

    fn update(&self, change: impl FnOnce(&mut WidgetDropInfo)) {
        if let Some(info) = self.drop.borrow_mut().as_mut() { change(info); }
    }

    async fn leave_widget(&self, info: &WidgetDropInfo, time: u32) {
        if let Some(w) = info.widget.as_ref().and_then(WeakWidgetState::upgrade) { let _ = w.drop_dest_leave(&info.context, time); }
    }

    async fn find_widget(&self, toplevel: &WidgetState, point: GdkEventPoint, kind: WidgetDragDestinationKind, time: u32) -> bool {
        let Some((mut widget, mut x, mut y)) = drop_widget_at(toplevel, point.x, point.y) else { return false; };
        loop {
            if !widget.get_mapped() { return false; }
            let Some(info) = self.drop.borrow().clone() else { return false; };
            let pos = GdkEventPoint { x: f64::from(x), y: f64::from(y) };
            let found = widget.inner.drag.destination.borrow().is_some()
                && widget.is_sensitive()
                && match kind {
                    WidgetDragDestinationKind::Motion => widget.drop_dest_motion(&info.context, pos, time).await.unwrap_or(false),
                    WidgetDragDestinationKind::Drop => widget.drop_dest_drop(&info.context, &info.service, pos, time).unwrap_or(false),
                };
            if found {
                let info = self.drop.borrow().clone().unwrap_or(info);
                let current = info.widget.as_ref().and_then(WeakWidgetState::upgrade);
                if current.as_ref().is_none_or(|c| !c.shares_state_with(&widget)) {
                    if current.is_some() { self.leave_widget(&info, time).await; }
                    let taker = widget.downgrade();
                    self.update(|i| i.widget = Some(taker));
                }
                return true;
            }
            let Ok(Some(parent)) = widget.checked_container_parent() else { return false; };
            if let Ok(Some((px, py))) = widget.translate_coordinates(&parent, x, y) { (x, y) = (px, py); }
            widget = parent;
        }
    }
}

async fn drop_point(window: &GdkWindow, [root_x, root_y]: [i16; 2]) -> Option<GdkEventPoint> {
    let origin = window.get_origin().await.ok()?;
    let scale = window.get_scale_factor();
    Some(GdkEventPoint {
        x: scale.physical_to_logical(i64::from(root_x) - i64::from(origin.native_x)),
        y: scale.physical_to_logical(i64::from(root_y) - i64::from(origin.native_y)),
    })
}

fn drop_widget_at(toplevel: &WidgetState, x: f64, y: f64) -> Option<(WidgetState, i32, i32)> {
    let contains = |w: &WidgetState, x: i32, y: i32| { let a = w.allocation(); x >= 0 && x < a.width && y >= 0 && y < a.height };
    let (mut widget, mut x, mut y) = (toplevel.clone(), x.floor() as i32, y.floor() as i32);
    if !contains(&widget, x, y) { return None; }
    loop {
        let children = widget.capture_owning_body().ok().and_then(|b| b.all_children().ok()).unwrap_or_default();
        let child = children.iter().find_map(|c| {
            let cw = c.widget_state();
            if !cw.get_mapped() { return None; }
            let (cx, cy) = widget.translate_coordinates(&cw, x, y).ok()??;
            contains(&cw, cx, cy).then_some((cw, cx, cy))
        });
        let Some(next) = child else { return Some((widget, x, y)); };
        (widget, x, y) = next;
    }
}

impl WidgetState {
    pub fn drop_selection_service(&self, context: &GdkDropContext) -> Option<GdkDropSelectionService> {
        let tracker = self.get_toplevel().ok()?.inner.drag.drop_tracker.borrow().clone()?;
        let info = tracker.drop.borrow().clone()?;
        info.context.same_context(context).then_some(info.service)
    }

    pub fn drop_dest_find_target(&self, context: &GdkDropContext, list: Option<&SharedTargetList>) -> Result<Option<SelectionTargetEntry>, ToolkitError> {
        let source = context.local_source().and_then(|s| drag_get_source_widget(&s)).map(|b| b.widget_state());
        self.find_matching_target(list, source, &context.list_targets())
    }

    pub async fn drop_dest_motion(&self, context: &GdkDropContext, position: GdkEventPoint, time: u32) -> Result<bool, ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        require_finite(position)?;
        let Some(site) = self.inner.drag.destination.borrow().clone() else { return Ok(false); };
        let default_motion = site.defaults.contains(WidgetDragDefaults::MOTION);
        if site.track_motion || default_motion {
            let action = context.get_suggested_action().filter(|a| site.actions.contains(*a))
                .or_else(|| WIDGET_DRAG_ACTION_ORDER.into_iter().find(|a| site.actions.contains(*a) && context.get_actions().contains(*a)));
            let target = self.drop_dest_find_target(context, None)?;
            if action.is_some() && target.is_some() {
                if !site.have_drag {
                    if let Some(d) = self.inner.drag.destination.borrow_mut().as_mut() { d.have_drag = true; }
                    if site.defaults.contains(WidgetDragDefaults::HIGHLIGHT) { self.drag_highlight().map_err(err_drag_widget)?; }
                }
                context.set_wayland_accepted_mime(target.as_ref().map(|t| t.target.name()));
                context.drag_status(action, time).await.map_err(err_drag_err)?;
            } else {
                context.set_wayland_accepted_mime(None);
                context.drag_status(None, time).await.map_err(err_drag_err)?;
                if !site.track_motion { return Ok(true); }
            }
        }
        let handled = self.emit_drag_destination(WidgetDragDestinationKind::Motion, WidgetDragDataContext::Destination(context.clone()), position, time)?;
        Ok(default_motion || handled)
    }

    pub(crate) fn drop_dest_drop(&self, context: &GdkDropContext, service: &GdkDropSelectionService, position: GdkEventPoint, time: u32) -> Result<bool, ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        require_finite(position)?;
        let Some(site) = self.inner.drag.destination.borrow().clone() else { return Ok(false); };
        let default_drop = site.defaults.contains(WidgetDragDefaults::DROP);
        if default_drop {
            let runtime = self.current_event_runtime().map_err(err_drag_widget)?.ok_or_else(err_drag_missing_win)?;
            match self.drop_dest_find_target(context, None)? {
                None => {
                    let (ctx, svc) = (context.clone(), service.clone());
                    runtime.context().spawn_local(async move { let _ = ctx.finish(&svc, false, false, time).await; });
                    return Ok(true);
                }
                Some(entry) => {
                    let transfer = self.drag_get_data(context, service, entry.target, position, time)?;
                    runtime.context().spawn_local(async move { let _ = transfer.await; });
                }
            }
        }
        let handled = self.emit_drag_destination(WidgetDragDestinationKind::Drop, WidgetDragDataContext::Destination(context.clone()), position, time)?;
        Ok(default_drop || handled)
    }

    pub fn drop_dest_leave(&self, context: &GdkDropContext, time: u32) -> Result<(), ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        let Some(site) = self.inner.drag.destination.borrow().clone() else { return Ok(()); };
        if site.have_drag && site.defaults.contains(WidgetDragDefaults::HIGHLIGHT) { self.drag_unhighlight().map_err(err_drag_widget)?; }
        if !site.defaults.contains(WidgetDragDefaults::MOTION) || site.have_drag || site.track_motion {
            self.emit_drag_leave(WidgetDragDataContext::Destination(context.clone()), time)?;
        }
        if let Some(d) = self.inner.drag.destination.borrow_mut().as_mut() { d.have_drag = false; }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WidgetDragSourceKind { Begin, End, DataDelete }

#[derive(Clone)]
pub struct WidgetDragSourceEvent { pub widget: WidgetState, pub context: WidgetDragContext }

pub struct WidgetDragDataRequest { pub event: WidgetDragSourceEvent, pub info: u32, pub time: u32, data: RefCell<SelectionData> }

impl WidgetDragDataRequest {
    pub fn data(&self) -> Result<SelectionData, ToolkitError> { Ok(self.data.borrow().copy()) }
    pub fn set_data(&self, data: SelectionData) -> Result<(), ToolkitError> { replace_selection_payload(&self.data, data) }
}

impl WidgetState {
    fn drag_source_signals(&self, kind: WidgetDragSourceKind) -> (&Signal<WidgetDragSourceEvent>, &Signal<WidgetDragSourceEvent>) {
        let d = &self.inner.drag;
        match kind {
            WidgetDragSourceKind::Begin => (&d.begin, &d.begin_after),
            WidgetDragSourceKind::End => (&d.end, &d.end_after),
            WidgetDragSourceKind::DataDelete => (&d.data_delete, &d.data_delete_after),
        }
    }

    fn dispatch_drag_source(&self, kind: WidgetDragSourceKind, context: &WidgetDragContext) {
        if self.is_destroyed() { return; }
        let event = WidgetDragSourceEvent { widget: self.clone(), context: context.clone() };
        let (normal, after) = self.drag_source_signals(kind);
        emit_notification(normal, after, &event, || match kind {
            WidgetDragSourceKind::Begin => self.inner.class.drag_begin(&event),
            WidgetDragSourceKind::End => self.inner.class.drag_end(&event),
            WidgetDragSourceKind::DataDelete => self.inner.class.drag_data_delete(&event),
        });
    }

    fn dispatch_drag_data(&self, context: &WidgetDragContext, entry: &SelectionTargetEntry, time: u32) -> Result<Option<GdkDragPayload>, ToolkitError> {
        let data = drag_selection_data(&entry.target).map_err(|_| err_gdk_offer())?;
        drag_payload(&self.emit_drag_data_get(context, entry, time, data))
    }

    fn emit_drag_data_get(&self, context: &WidgetDragContext, entry: &SelectionTargetEntry, time: u32, data: SelectionData) -> SelectionData {
        let request = WidgetDragDataRequest {
            event: WidgetDragSourceEvent { widget: self.clone(), context: context.clone() },
            info: entry.info, time, data: RefCell::new(data),
        };
        let d = &self.inner.drag;
        emit_notification(&d.data_get, &d.data_get_after, &request, || self.inner.class.drag_data_get(&request));
        request.data.into_inner()
    }

    pub fn drag_source_get_data(&self, context: &WidgetDragContext, target: &SelectionTarget, time: u32) -> Result<SelectionData, ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        let data = drag_selection_data(target).map_err(|_| err_drag_offer())?;
        let entry = self.drag_source_get_target_list().and_then(|l| l.to_table().into_iter().find(|e| e.target.name() == target.name()));
        Ok(match entry { Some(e) => self.emit_drag_data_get(context, &e, time, data), None => data })
    }

    pub fn dispatch_drag_data_delete(&self, context: &WidgetDragContext) -> Result<(), ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        self.dispatch_drag_source(WidgetDragSourceKind::DataDelete, context);
        Ok(())
    }

    fn bind_drag_source_lifecycle(&self, native: &GdkDragContext, body: OwnedWidget) -> Result<(), ToolkitError> {
        let (fail_owner, end_owner) = (self.downgrade(), self.downgrade());
        native.bind_widget_source(
            body,
            move |n, r| { if let Some(o) = fail_owner.upgrade() { o.handle_drag_source_failure(n.clone(), r.into()); } },
            move |n| { if let Some(o) = end_owner.upgrade() { o.finish_drag_source(n.clone()); } },
        )?;
        let ctx = native.downgrade();
        native.connect_cancel(move |r| { if let Some(n) = ctx.upgrade() { n.prepare_widget_source_finish(Some(*r)); } });
        let ctx = native.downgrade();
        native.connect_dnd_finished(move |_| { if let Some(n) = ctx.upgrade() { n.prepare_widget_source_finish(None); } });
        Ok(())
    }

    fn handle_drag_source_failure(&self, native: GdkDragContext, result: WidgetDragResult) {
        let context = WidgetDragContext { native: native.clone(), source: Some(self.downgrade()) };
        if let Ok(true) = self.dispatch_drag_failed(&context, result) { native.handle_drop_failure(); }
    }

    fn finish_drag_source(&self, native: GdkDragContext) {
        self.dispatch_drag_source(WidgetDragSourceKind::End, &WidgetDragContext { native: native.clone(), source: Some(self.downgrade()) });
        if self.inner.drag.site_drag.borrow().as_ref().is_some_and(|s| s.native.same_context(&native)) {
            drop(self.inner.drag.site_drag.take());
        }
    }

    fn connect_drag_source_signal(&self, kind: WidgetDragSourceKind, after: bool, cb: impl Fn(&WidgetDragSourceEvent) + 'static) -> Result<HandlerId, ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        let (n, a) = self.drag_source_signals(kind);
        Ok(if after { a } else { n }.connect(cb))
    }

    pub fn connect_drag_begin(&self, cb: impl Fn(&WidgetDragSourceEvent) + 'static) -> Result<HandlerId, ToolkitError> { self.connect_drag_source_signal(WidgetDragSourceKind::Begin, false, cb) }
    pub fn connect_drag_begin_after(&self, cb: impl Fn(&WidgetDragSourceEvent) + 'static) -> Result<HandlerId, ToolkitError> { self.connect_drag_source_signal(WidgetDragSourceKind::Begin, true, cb) }
    pub fn connect_drag_end(&self, cb: impl Fn(&WidgetDragSourceEvent) + 'static) -> Result<HandlerId, ToolkitError> { self.connect_drag_source_signal(WidgetDragSourceKind::End, false, cb) }
    pub fn connect_drag_end_after(&self, cb: impl Fn(&WidgetDragSourceEvent) + 'static) -> Result<HandlerId, ToolkitError> { self.connect_drag_source_signal(WidgetDragSourceKind::End, true, cb) }
    pub fn connect_drag_data_delete(&self, cb: impl Fn(&WidgetDragSourceEvent) + 'static) -> Result<HandlerId, ToolkitError> { self.connect_drag_source_signal(WidgetDragSourceKind::DataDelete, false, cb) }
    pub fn connect_drag_data_delete_after(&self, cb: impl Fn(&WidgetDragSourceEvent) + 'static) -> Result<HandlerId, ToolkitError> { self.connect_drag_source_signal(WidgetDragSourceKind::DataDelete, true, cb) }

    pub fn connect_drag_data_get(&self, cb: impl Fn(&WidgetDragDataRequest) + 'static) -> Result<HandlerId, ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        Ok(self.inner.drag.data_get.connect(cb))
    }

    pub fn connect_drag_data_get_after(&self, cb: impl Fn(&WidgetDragDataRequest) + 'static) -> Result<HandlerId, ToolkitError> {
        self.ensure_live().map_err(err_drag_widget)?;
        Ok(self.inner.drag.data_get_after.connect(cb))
    }
}

#[cfg(all(test, target_os = "linux"))]
mod wayland_drop_tests {
    use super::WaylandDropQueue;
    use crate::context::MainContext;
    use crate::wayland::{WL_DND_ACTION_COPY, WaylandDndEvent};
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    #[test]
    fn wayland_drop_queue_wakes_main_context_in_fifo_order() {
        let context = MainContext::new();
        let queue = WaylandDropQueue::new();
        let received = Rc::new(RefCell::new(Vec::new()));
        let finished = Rc::new(std::cell::Cell::new(false));

        let rx_queue = Arc::clone(&queue);
        let rx_seen = Rc::clone(&received);
        let rx_done = Rc::clone(&finished);
        context.spawn_local(async move {
            while let Some(ev) = rx_queue.next().await {
                rx_seen.borrow_mut().push(ev);
            }
            rx_done.set(true);
        });

        let _ = context.iteration();
        assert!(received.borrow().is_empty());

        let expected = vec![
            WaylandDndEvent::Enter {
                window_id: 11,
                serial: 42,
                x: 15.5,
                y: 25.0,
                mimes: vec!["text/uri-list".to_owned()],
                source_actions: WL_DND_ACTION_COPY,
                selected_action: WL_DND_ACTION_COPY,
            },
            WaylandDndEvent::Motion {
                window_id: 11,
                time_ms: 500,
                x: 18.0,
                y: 29.5,
            },
            WaylandDndEvent::Drop { window_id: 11 },
            WaylandDndEvent::Leave { window_id: 11 },
        ];
        let tx_queue = Arc::clone(&queue);
        let tx_events = expected.clone();
        let producer = std::thread::spawn(move || {
            for ev in tx_events {
                tx_queue.push(ev);
            }
            tx_queue.close();
        });

        let deadline = Instant::now() + Duration::from_secs(2);
        while !finished.get() && Instant::now() < deadline {
            let _ = context.iteration();
            if !finished.get() {
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        producer.join().expect("producer thread");
        assert!(finished.get(), "consumer should exit cleanly on close");
        assert_eq!(*received.borrow(), expected);
    }
}

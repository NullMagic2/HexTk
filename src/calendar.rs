//! Module: hex_toolkit::calendar
//! Purpose: Gregorian calendar widget with GTK layout, painting, input, DnD, and arrow windows.

use crate::cell_renderer::CellRenderContext;
use crate::context::{RuntimeTimer, WeakRuntimeTimingService, DEFAULT_IDLE_PRIORITY};
use crate::css_paint::{StylePrimitive, StyleRenderRequest};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_drag::{GdkDragAction, GdkDragActions};
use crate::gdk_event::{GdkEvent, GdkEventMask, GdkEventType, GdkScrollDirection};
use crate::gdk_window::GdkWindow;
use crate::geometry::{GdkRectangle, PixelRect};
use crate::local_time::{local_date_now, CivilDate, LocaleTime};
use crate::localization::{TranslationContext, GTK_COMPAT_TRANSLATION_DOMAIN};
use crate::selection_data::{SelectionTargetList, SharedTargetList};
use crate::signal::{HandlerId, Signal};
use crate::style_context::StyleContext;
use crate::style_values::StyleValue;
use crate::text_layout::{ShapedTextLayout, ShapedTextLayoutOptions, ShapedTextWrapMode};
use crate::vector_path::{PathBounds, PathPoint};
use crate::vector_render::{VectorClipRect, VectorClippedPaintFill};
use crate::widget::{
    LabelRenderServices, WidgetChange, WidgetClass, WidgetDragDataContext, WidgetDragDataReceived,
    WidgetDragDataRequest, WidgetDragDefaults, WidgetDragDestinationEvent, WidgetDragLeave,
    WidgetDraw, WidgetEvent, WidgetNativeClassFuture, WidgetState, WidgetStateFlagsChange,
    WidgetTooltipQuery,
};
use crate::widget_layout::{Border, WidgetAxisSize, WidgetLayoutDirection, WidgetRequestMode};
use crate::widget_object::{OwnedWidget, WidgetObject};
use crate::widget_paint::{WidgetPaintAlignment, WidgetPaintPalette, WidgetPaintStyle};
use crate::widget_path::WidgetPathState;
use std::cell::{Cell, RefCell};
use std::fmt;
use std::rc::{Rc, Weak};
use std::sync::Arc;

pub const CALENDAR_COLUMNS: usize = 7;
pub const CALENDAR_ROWS: usize = 6;
pub const CALENDAR_CELLS: usize = CALENDAR_ROWS * CALENDAR_COLUMNS;
pub const MAX_CALENDAR_YEAR: u32 = 9999;
pub(crate) const MAX_CALENDAR_DETAIL_PROPERTY: i32 = 127;
pub(crate) const MAX_CALENDAR_DETAIL_BYTES: usize = 16 * 1024;
pub(crate) const CALENDAR_INNER_BORDER_PROPERTY: &str = "inner-border";
pub(crate) const CALENDAR_VERTICAL_SEPARATION_PROPERTY: &str = "vertical-separation";
pub(crate) const CALENDAR_HORIZONTAL_SEPARATION_PROPERTY: &str = "horizontal-separation";
pub(crate) const DEFAULT_CALENDAR_INNER_BORDER: i32 = 4;
pub(crate) const DEFAULT_CALENDAR_SEPARATION: i32 = 4;

const MONTH_LEN: [u32; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
const ARROW_ACTIONS: [CalendarNavigation; 4] = [
    CalendarNavigation::PreviousYear, CalendarNavigation::NextYear,
    CalendarNavigation::PreviousMonth, CalendarNavigation::NextMonth,
];
const MAIN_EVENTS: GdkEventMask = GdkEventMask::SCROLL.union(GdkEventMask::BUTTON_PRESS)
    .union(GdkEventMask::BUTTON_RELEASE).union(GdkEventMask::POINTER_MOTION).union(GdkEventMask::LEAVE_NOTIFY);
const ARROW_EVENTS: GdkEventMask = GdkEventMask::BUTTON_PRESS.union(GdkEventMask::BUTTON_RELEASE)
    .union(GdkEventMask::ENTER_NOTIFY).union(GdkEventMask::LEAVE_NOTIFY);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CalendarDisplayOptions(u32);
impl CalendarDisplayOptions {
    pub const SHOW_HEADING: Self = Self(1 << 0);
    pub const SHOW_DAY_NAMES: Self = Self(1 << 1);
    pub const NO_MONTH_CHANGE: Self = Self(1 << 2);
    pub const SHOW_WEEK_NUMBERS: Self = Self(1 << 3);
    pub const SHOW_DETAILS: Self = Self(1 << 5);
    pub const KNOWN_BITS: u32 = Self::SHOW_HEADING.0 | Self::SHOW_DAY_NAMES.0
        | Self::NO_MONTH_CHANGE.0 | Self::SHOW_WEEK_NUMBERS.0 | Self::SHOW_DETAILS.0;

    pub fn from_bits(bits: u32) -> Result<Self, ToolkitError> {
        if bits & !Self::KNOWN_BITS != 0 {
            return Err(ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("unknown calendar display bits: {bits:#x}")));
        }
        Ok(Self(bits))
    }
    pub const fn bits(self) -> u32 { self.0 }
    pub const fn from_bits_retain(bits: u32) -> Self { Self(bits) }
    pub const fn contains(self, opts: Self) -> bool { self.0 & opts.0 == opts.0 }
}
impl Default for CalendarDisplayOptions {
    fn default() -> Self { Self(Self::SHOW_HEADING.0 | Self::SHOW_DAY_NAMES.0 | Self::SHOW_DETAILS.0) }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CalendarDate { pub year: u32, pub month: u32, pub day: u32 }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CalendarMonthRelation { Previous, Current, Next }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct CalendarDayCell {
    pub day: u32, pub relation: CalendarMonthRelation, pub selected: bool, pub marked: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CalendarSnapshot {
    pub date: CalendarDate, pub week_start: u32, pub display: CalendarDisplayOptions,
    pub marks: u32, pub detail_width_chars: i32, pub detail_height_rows: i32,
    pub focus_cell: Option<usize>, pub cells: [CalendarDayCell; CALENDAR_CELLS],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ChangeKind { Month, Day, Marks, Display, DetailWidth, DetailHeight, FocusCell }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CalendarEventKind {
    MonthChanged, DaySelected, DaySelectedDoubleClick, PreviousMonth, NextMonth, PreviousYear, NextYear,
}
#[derive(Clone, Debug)]
pub struct CalendarEvent { pub kind: CalendarEventKind }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CalendarNavigation { PreviousMonth, NextMonth, PreviousYear, NextYear }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CalendarKeyAction { Left, Right, Up, Down, Space }

pub(crate) type CalendarDetailFunc = dyn Fn(&Calendar, CalendarDate) -> Option<String>;

#[derive(Clone, Copy, Debug, PartialEq)]
enum PropVal { Num(i32), Bool(bool) }

fn cal_err(k: ErrorKind, d: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Widget, k, d) }
fn drag_err(e: impl fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Input, ErrorKind::InvalidArgument, format!("{e:?}")) }
fn render_err(e: impl fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Render, ErrorKind::Render, format!("{e:?}")) }
fn native_err(e: impl fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Native, ErrorKind::Native, format!("{e:?}")) }
fn worker_err(e: impl fmt::Debug) -> ToolkitError { ToolkitError::message(ErrorDomain::Window, ErrorKind::InvalidArgument, format!("gdk window: worker: {e:?}")) }

#[doc(hidden)]
pub struct Inner {
    widget: WidgetState, state: RefCell<CalendarSnapshot>, events: Signal<CalendarEvent>,
    destroy_handler: Cell<Option<HandlerId>>, detail: RefCell<Option<Rc<CalendarDetailFunc>>>,
    layout: Cell<Option<CalLayout>>, main_window: RefCell<Option<GdkWindow>>,
    arrow_windows: RefCell<Vec<GdkWindow>>, arrow_prelight: Cell<u8>,
    hover_cell: Cell<Option<usize>>, today: Cell<CivilDate>,
    click_child: Cell<Option<usize>>, timer: RefCell<Option<RuntimeTimer>>,
    detail_overflow: Cell<u64>, detail_query_active: Cell<bool>, detail_size_revision: Cell<u64>,
    class_error: RefCell<Option<ToolkitError>>, locale: LocaleTime, formats: CalFormats,
    drag_start: Cell<Option<(f64, f64)>>, drag_highlight: Cell<bool>, status_pending: Cell<Option<GdkDragAction>>,
}
impl Drop for Inner {
    fn drop(&mut self) { if let Some(h) = self.destroy_handler.take() { self.widget.disconnect_changed(h); } }
}

#[derive(Clone)]
pub struct Calendar { inner: Rc<Inner> }
crate::impl_rc_handle!(Calendar => Inner, inner);
pub type WeakCalendar = crate::handle::WeakHandle<Calendar>;
impl WidgetObject for Calendar { fn widget_state(&self) -> WidgetState { self.widget() } }

fn state_prop(s: &CalendarSnapshot, name: &str) -> Option<PropVal> {
    Some(match name {
        "year" => PropVal::Num(s.date.year as i32), "month" => PropVal::Num(s.date.month as i32),
        "day" => PropVal::Num(s.date.day as i32), "detail-width-chars" => PropVal::Num(s.detail_width_chars),
        "detail-height-rows" => PropVal::Num(s.detail_height_rows),
        "show-heading" => PropVal::Bool(s.display.contains(CalendarDisplayOptions::SHOW_HEADING)),
        "show-day-names" => PropVal::Bool(s.display.contains(CalendarDisplayOptions::SHOW_DAY_NAMES)),
        "no-month-change" => PropVal::Bool(s.display.contains(CalendarDisplayOptions::NO_MONTH_CHANGE)),
        "show-week-numbers" => PropVal::Bool(s.display.contains(CalendarDisplayOptions::SHOW_WEEK_NUMBERS)),
        "show-details" => PropVal::Bool(s.display.contains(CalendarDisplayOptions::SHOW_DETAILS)),
        _ => return None,
    })
}

impl Calendar {
    pub fn new() -> Result<Self, ToolkitError> {
        let locale = LocaleTime::from_environment();
        let today = local_date_now();
        let year = u32::try_from(today.year).ok().filter(|y| (1..=MAX_CALENDAR_YEAR).contains(y))
            .ok_or_else(|| ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("calendar year out of range: {}", u32::try_from(today.year).unwrap_or(0))))?;
        let ws = locale.week_start();
        Self::construct(CalendarDate { year, month: today.month - 1, day: today.day }, ws, locale)
    }

    pub fn with_date(date: CalendarDate, week_start: u32) -> Result<Self, ToolkitError> {
        Self::construct(date, week_start, LocaleTime::from_environment())
    }

    fn construct(date: CalendarDate, week_start: u32, locale: LocaleTime) -> Result<Self, ToolkitError> {
        validate_date(date)?;
        if week_start >= CALENDAR_COLUMNS as u32 {
            return Err(ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("calendar week start out of range: {week_start}")));
        }
        let state = CalendarSnapshot {
            date, week_start, display: CalendarDisplayOptions::default(), marks: 0,
            detail_width_chars: 0, detail_height_rows: 0, focus_cell: None,
            cells: compute_cells(date, week_start, 0),
        };
        let today = local_date_now();
        let this = Self {
            inner: Rc::new_cyclic(|weak| Inner {
                widget: WidgetState::with_builtin_class(Rc::new(CalClass(weak.clone())), "GtkCalendar", "calendar"),
                state: RefCell::new(state), events: Signal::new(), destroy_handler: Cell::new(None),
                detail: RefCell::new(None), layout: Cell::new(None), main_window: RefCell::new(None),
                arrow_windows: RefCell::new(Vec::new()), arrow_prelight: Cell::new(0),
                hover_cell: Cell::new(None), today: Cell::new(today), click_child: Cell::new(None),
                timer: RefCell::new(None), detail_overflow: Cell::new(0), detail_query_active: Cell::new(false),
                detail_size_revision: Cell::new(0), class_error: RefCell::new(None), locale,
                formats: CalFormats::translated(), drag_start: Cell::new(None), drag_highlight: Cell::new(false),
                status_pending: Cell::new(None),
            }),
        };
        let w = this.widget();
        w.set_has_window(false).map_err(native_err)?;
        w.set_can_focus(true)?;
        w.get_style_context().map_err(render_err)?.add_class("view").map_err(render_err)?;
        w.drag_dest_set(WidgetDragDefaults::new(0).map_err(drag_err)?, None, GdkDragActions::new([GdkDragAction::Copy])).map_err(drag_err)?;
        w.drag_dest_add_text_targets(None).map_err(drag_err)?;
        let body = this.downgrade();
        w.set_owned_body_capture(move || body.upgrade().map(OwnedWidget::new))?;
        let weak = this.downgrade();
        let h = this.inner.widget.connect_changed(move |c| {
            if matches!(c, WidgetChange::Destroyed) {
                if let Some(t) = weak.upgrade() { drop(t.inner.detail.take()); t.stop_spinning(); t.inner.events.disconnect_all(); }
            }
        })?;
        this.inner.destroy_handler.set(Some(h));
        Ok(this)
    }

    pub fn disconnect_property_notify(&self, id: HandlerId) -> bool { self.widget().disconnect_notify(id) }
    pub fn widget(&self) -> WidgetState { self.inner.widget.clone() }
    pub fn downgrade(&self) -> WeakCalendar { crate::handle::RcHandle::downgrade(self) }
    pub fn snapshot(&self) -> CalendarSnapshot { self.inner.state.borrow().clone() }
    pub fn date(&self) -> CalendarDate { self.inner.state.borrow().date }
    pub fn focus_cell(&self) -> Option<usize> { self.inner.state.borrow().focus_cell }
    pub fn hover_cell(&self) -> Option<usize> { self.inner.hover_cell.get() }
    pub fn display_options(&self) -> CalendarDisplayOptions { self.inner.state.borrow().display }
    pub fn detail_width_chars(&self) -> i32 { self.inner.state.borrow().detail_width_chars }
    pub fn detail_height_rows(&self) -> i32 { self.inner.state.borrow().detail_height_rows }
    pub fn detail_size_revision(&self) -> u64 { self.inner.detail_size_revision.get() }
    pub fn day_is_marked(&self, day: u32) -> bool { (1..=31).contains(&day) && self.inner.state.borrow().marks & (1 << (day - 1)) != 0 }
    pub fn take_class_error(&self) -> Option<ToolkitError> { self.inner.class_error.borrow_mut().take() }
    pub fn main_window(&self) -> Option<GdkWindow> { self.inner.main_window.borrow().clone() }
    pub fn arrow_windows(&self) -> Vec<GdkWindow> { self.inner.arrow_windows.borrow().clone() }
    pub fn arrows_active(&self) -> bool {
        let d = self.display_options();
        d.contains(CalendarDisplayOptions::SHOW_HEADING) && !d.contains(CalendarDisplayOptions::NO_MONTH_CHANGE)
    }
    pub fn spinning_arrow(&self) -> Option<CalendarNavigation> {
        self.inner.timer.borrow().as_ref().and(self.inner.click_child.get()).map(|a| ARROW_ACTIONS[a])
    }

    pub fn set_detail_func(&self, func: Option<Box<CalendarDetailFunc>>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        drop(self.inner.detail.take());
        let has = func.is_some();
        *self.inner.detail.borrow_mut() = func.map(Rc::from);
        self.widget().set_has_tooltip(has)?;
        self.widget().queue_resize()?;
        Ok(())
    }

    pub fn query_detail(&self, index: usize) -> Result<Option<String>, ToolkitError> {
        let st = self.snapshot();
        let cell = *st.cells.get(index).ok_or_else(|| cal_err(ErrorKind::InvalidArgument, "invalid calendar cell"))?;
        let date = detail_date(st.date, cell)?;
        let Some(func) = self.inner.detail.borrow().clone() else { return Ok(None); };
        if self.inner.detail_query_active.replace(true) { return Err(cal_err(ErrorKind::Busy, "recursive calendar detail query")); }
        let res = func(self, date);
        self.inner.detail_query_active.set(false);
        match res {
            Some(t) if t.contains('\0') => Err(cal_err(ErrorKind::InvalidText, "calendar detail contains nul")),
            Some(t) if t.len() > MAX_CALENDAR_DETAIL_BYTES => Err(ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidText, format!("calendar detail too long: {} bytes", t.len()))),
            other => Ok(other),
        }
    }

    crate::signal_methods! {
        pub connect connect_event(&CalendarEvent) => [inner.events];
        pub disconnect disconnect_event => [inner.events];
    }

    pub fn select_month(&self, month: u32, year: u32) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        validate_date(CalendarDate { year, month, day: 0 })?;
        let mut next = self.snapshot(); next.date.month = month; next.date.year = year;
        self.commit_ex(next, ChangeKind::Month, true)?;
        self.emit(CalendarEventKind::MonthChanged);
        Ok(())
    }

    pub fn select_day(&self, day: u32) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if day > 31 { return Err(ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("calendar day out of range: {day}"))); }
        let mut next = self.snapshot(); next.date.day = day;
        self.commit_ex(next, ChangeKind::Day, true)?;
        self.emit(CalendarEventKind::DaySelected);
        Ok(())
    }

    pub fn set_display_options(&self, display: CalendarDisplayOptions) -> Result<(), ToolkitError> {
        let mut next = self.snapshot(); next.display = display; self.commit_ex(next, ChangeKind::Display, true)
    }
    pub fn set_detail_width_chars(&self, chars: i32) -> Result<(), ToolkitError> {
        let mut next = self.snapshot(); next.detail_width_chars = chars; self.commit_ex(next, ChangeKind::DetailWidth, true)
    }
    pub fn set_detail_height_rows(&self, rows: i32) -> Result<(), ToolkitError> {
        let mut next = self.snapshot(); next.detail_height_rows = rows; self.commit_ex(next, ChangeKind::DetailHeight, true)
    }
    pub fn mark_day(&self, day: u32) -> Result<(), ToolkitError> { self.set_mark(day, true) }
    pub fn unmark_day(&self, day: u32) -> Result<(), ToolkitError> { self.set_mark(day, false) }
    pub fn clear_marks(&self) -> Result<(), ToolkitError> {
        let mut next = self.snapshot(); next.marks = 0; self.commit_ex(next, ChangeKind::Marks, true)
    }
    pub fn navigate(&self, action: CalendarNavigation) -> Result<(), ToolkitError> {
        self.inner.widget.ensure_interactive()?;
        self.navigate_month(action, true)
    }

    fn set_mark(&self, day: u32, on: bool) -> Result<(), ToolkitError> {
        if !(1..=31).contains(&day) { return Ok(()); }
        let mut next = self.snapshot();
        if on { next.marks |= 1 << (day - 1); } else { next.marks &= !(1 << (day - 1)); }
        self.commit_ex(next, ChangeKind::Marks, true)
    }
    fn emit(&self, kind: CalendarEventKind) { self.inner.events.emit(&CalendarEvent { kind }); }
    fn retain(&self, r: Result<(), ToolkitError>) { if let Err(e) = r { self.inner.class_error.replace(Some(e)); } }

    fn commit_ex(&self, mut next: CalendarSnapshot, kind: ChangeKind, notify: bool) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        next.cells = compute_cells(next.date, next.week_start, next.marks);
        let before = self.snapshot();
        if before == next { return Ok(()); }
        let w = self.widget();
        let freeze = matches!(kind, ChangeKind::Month | ChangeKind::Display).then(|| w.freeze_notify());
        *self.inner.state.borrow_mut() = next.clone();
        let props: &[&'static str] = match kind {
            ChangeKind::Month => &["month", "year"],
            ChangeKind::Day => &["day"],
            ChangeKind::Display => &["show-heading", "show-day-names", "no-month-change", "show-week-numbers"],
            ChangeKind::DetailWidth => &["detail-width-chars"],
            ChangeKind::DetailHeight => &["detail-height-rows"],
            ChangeKind::Marks | ChangeKind::FocusCell => &[],
        };
        let detail_sz = matches!(kind, ChangeKind::DetailWidth | ChangeKind::DetailHeight);
        match kind {
            _ if detail_sz => {}
            ChangeKind::Display => if w.get_realized() {
                self.sync_arrow_windows()?;
                if ((before.display.bits() ^ next.display.bits()) & CalendarDisplayOptions::KNOWN_BITS) != 0 { w.queue_resize()?; }
            }
            ChangeKind::Day | ChangeKind::Marks | ChangeKind::FocusCell => w.queue_draw()?,
            _ => { w.queue_resize()?; w.queue_draw()?; }
        }
        if notify {
            for &name in props { if state_prop(&before, name) != state_prop(&next, name) { w.notify_property(name); } }
        }
        drop(freeze);
        if detail_sz {
            self.inner.detail_size_revision.set(self.inner.detail_size_revision.get().wrapping_add(1));
            w.queue_resize_no_redraw()?;
        }
        Ok(())
    }

    fn navigate_month(&self, action: CalendarNavigation, select: bool) -> Result<(), ToolkitError> {
        let mut next = self.snapshot();
        if matches!(action, CalendarNavigation::PreviousMonth | CalendarNavigation::NextMonth)
            && next.display.contains(CalendarDisplayOptions::NO_MONTH_CHANGE)
        { return Ok(()); }
        let (date, kind) = match action {
            CalendarNavigation::PreviousMonth => (step_month(next.date, false), CalendarEventKind::PreviousMonth),
            CalendarNavigation::NextMonth => (step_month(next.date, true), CalendarEventKind::NextMonth),
            CalendarNavigation::PreviousYear => (CalendarDate { year: next.date.year - 1, ..next.date }, CalendarEventKind::PreviousYear),
            CalendarNavigation::NextYear => (CalendarDate { year: next.date.year + 1, ..next.date }, CalendarEventKind::NextYear),
        };
        validate_date(date)?;
        next.date = date;
        let prev_len = days_in_month(date.year, date.month);
        self.commit_ex(next, ChangeKind::Month, false)?;
        self.emit(kind);
        self.emit(CalendarEventKind::MonthChanged);
        if !select { return Ok(()); }
        let cur = self.date();
        let len = if action == CalendarNavigation::PreviousMonth { prev_len } else { days_in_month(cur.year, cur.month) };
        self.select_day(cur.day.min(len))
    }

    fn cell(&self, index: usize) -> Result<CalendarDayCell, ToolkitError> {
        self.inner.state.borrow().cells.get(index).copied().ok_or_else(|| cal_err(ErrorKind::InvalidArgument, "invalid calendar cell"))
    }
    fn ignores_cell_press(&self, i: usize) -> bool {
        self.cell(i).is_ok_and(|c| c.relation != CalendarMonthRelation::Current && self.display_options().contains(CalendarDisplayOptions::NO_MONTH_CHANGE))
    }

    pub fn press_cell(&self, index: usize, double_click: bool) -> Result<(), ToolkitError> {
        self.inner.widget.ensure_interactive()?;
        let cell = self.cell(index)?;
        if self.ignores_cell_press(index) { return Ok(()); }
        if double_click {
            if cell.relation == CalendarMonthRelation::Current { self.emit(CalendarEventKind::DaySelectedDoubleClick); }
            return Ok(());
        }
        self.select_and_focus_cell(cell)
    }

    pub fn key_action(&self, action: CalendarKeyAction, control: bool, dir: WidgetLayoutDirection) -> Result<bool, ToolkitError> {
        self.inner.widget.ensure_interactive()?;
        self.routed_key(action, control, dir)
    }

    fn routed_key(&self, action: CalendarKeyAction, control: bool, dir: WidgetLayoutDirection) -> Result<bool, ToolkitError> {
        let focus = self.focus_cell();
        if action == CalendarKeyAction::Space {
            let Some(i) = focus else { return Ok(false); };
            self.select_and_focus_cell(self.cell(i)?)?;
        } else if control {
            self.navigate_month(match action {
                CalendarKeyAction::Left => CalendarNavigation::PreviousMonth,
                CalendarKeyAction::Right => CalendarNavigation::NextMonth,
                CalendarKeyAction::Up => CalendarNavigation::PreviousYear,
                _ => CalendarNavigation::NextYear,
            }, true)?;
        } else {
            let mut next = self.snapshot();
            next.focus_cell = Some(move_focus_cell(focus, action, dir));
            self.commit_ex(next, ChangeKind::FocusCell, true)?;
        }
        Ok(true)
    }

    fn select_and_focus_cell(&self, cell: CalendarDayCell) -> Result<(), ToolkitError> {
        match cell.relation {
            CalendarMonthRelation::Previous => self.navigate_month(CalendarNavigation::PreviousMonth, false)?,
            CalendarMonthRelation::Next => self.navigate_month(CalendarNavigation::NextMonth, false)?,
            CalendarMonthRelation::Current => {}
        }
        let mut next = self.snapshot();
        if let Some(i) = next.cells.iter().position(|c| c.relation == CalendarMonthRelation::Current && c.day == cell.day) {
            next.focus_cell = Some(i);
        }
        self.commit_ex(next, ChangeKind::FocusCell, true)?;
        self.select_day(cell.day)
    }

    fn year_left(&self, rtl: bool) -> bool { self.inner.formats.year_before != rtl }
    fn style_num(&self, name: &str) -> Result<i64, ToolkitError> {
        match self.widget().style_get_property(name).map_err(render_err)? {
            StyleValue::Number(v) if v.is_finite() && v.abs() <= f64::from(i32::MAX) => Ok(v as i64),
            v => Err(render_err(v)),
        }
    }

    fn measure_request(&self) -> Result<CalRequest, ToolkitError> {
        let w = self.widget();
        let style = w.get_style_context().map_err(render_err)?;
        let st = path_state(&w);
        let base_comp = style.computed_for_state(st).map_err(render_err)?;
        let raw_pad = comp_pad(&style, st, "")?;
        let padding = if raw_pad == CalInsets::default() {
            CalInsets::uniform(8)
        } else {
            raw_pad
        };
        let border = CalInsets::from_border_widths(base_comp.border_widths);
        let day_padding = comp_pad(&style, st, "day-number")?;
        let day_name_padding = comp_pad(&style, st, "day-name")?;
        let week_padding = comp_pad(&style, st, "week-number")?;
        let (inner_border, ysep, xsep) = (
            self.style_num(CALENDAR_INNER_BORDER_PROPERTY)?,
            self.style_num(CALENDAR_VERTICAL_SEPARATION_PROPERTY)?,
            self.style_num(CALENDAR_HORIZONTAL_SEPARATION_PROPERTY)?,
        );
        let text = CalText::resolve(&w, &style, st)?;
        let snap = self.snapshot();
        let disp = snap.display;
        let (mut max_month_w, mut max_year_w, mut max_hdr_h) = (0, 0, 0);
        if disp.contains(CalendarDisplayOptions::SHOW_HEADING) {
            for name in &self.inner.locale.standalone_months {
                let (_, e) = text.shaped_bold(name, text.header_size, None)?;
                max_month_w = max_month_w.max(e.width + 4);
                max_hdr_h = max_hdr_h.max(e.height);
            }
            let (_, e) = text.shaped_bold(&self.inner.formats.year_template, text.header_size, None)?;
            max_year_w = e.width + 4;
            max_hdr_h = max_hdr_h.max(e.height);
        }
        let arrow_w = if disp.contains(CalendarDisplayOptions::NO_MONTH_CHANGE) { 0 } else { 18 };
        let header_w = max_month_w + max_year_w + arrow_w * 4 + 10;
        let (mut min_day_w, mut day_h, mut day_desc) = (0, 0, 0);
        for s in 0..9 {
            let (_, e) = text.shaped(&format_number(&self.inner.formats.day_digits, s * 11), text.size, None)?;
            min_day_w = min_day_w.max(e.width);
            day_h = day_h.max(e.height);
            day_desc = day_desc.max(e.ink_bottom);
        }
        let (mut lbl_h, mut max_lbl_w) = (0, 0);
        if disp.contains(CalendarDisplayOptions::SHOW_DAY_NAMES) {
            for name in &self.inner.locale.abbreviated_days {
                let (_, e) = text.shaped(name, text.size, None)?;
                max_lbl_w = max_lbl_w.max(e.width);
                lbl_h = lbl_h.max(e.height);
            }
        }
        min_day_w = min_day_w.max(max_lbl_w);
        let mut max_week_cw = 0;
        if disp.contains(CalendarDisplayOptions::SHOW_WEEK_NUMBERS) {
            for s in 0..9 {
                let (_, e) = text.shaped(&format_number(&self.inner.formats.week_digits, s * 11), text.size, None)?;
                max_week_cw = max_week_cw.max((e.width + 1) / 2);
            }
        }
        let mut max_det_h = 0;
        if self.inner.detail.borrow().is_some() && disp.contains(CalendarDisplayOptions::SHOW_DETAILS) {
            let small = text.size / 1.2;
            let chars = i64::from(snap.detail_width_chars.clamp(0, MAX_CALENDAR_DETAIL_PROPERTY));
            let rows = i64::from(snap.detail_height_rows.clamp(0, MAX_CALENDAR_DETAIL_PROPERTY));
            if chars != 0 || rows != 0 {
                let (_, e) = text.shaped(&"m".repeat(chars as usize), small, None)?;
                if chars != 0 { min_day_w = min_day_w.max(e.width); }
                if rows != 0 { max_det_h = max_det_h.max(e.height + (rows - 1) * e.stride); }
            }
            if chars == 0 || rows == 0 {
                for i in 0..CALENDAR_CELLS {
                    if let Some(d) = self.query_detail(i).ok().flatten() {
                        let (_, e) = text.shaped(&detail_text(&d), small, (chars != 0).then_some(min_day_w))?;
                        if chars == 0 { min_day_w = min_day_w.max(e.width); }
                        if rows == 0 { max_det_h = max_det_h.max(e.height); }
                    }
                }
            }
        }
        let week_gap = if disp.contains(CalendarDisplayOptions::SHOW_WEEK_NUMBERS) { xsep.max(4) } else { 0 };
        let nat_week_w = if max_week_cw > 0 {
            (max_week_cw * 2 + week_padding.left + week_padding.right + 8).max(24)
        } else {
            0
        };
        let nat_col_w = (min_day_w + day_padding.left + day_padding.right + 6).max(32);
        let main_w = CALENDAR_COLUMNS as i64 * nat_col_w + nat_week_w + week_gap;
        let outer_l = padding.left + border.left;
        let outer_r = padding.right + border.right;
        let outer_t = padding.top + border.top;
        let outer_b = padding.bottom + border.bottom;
        let width = header_w.max(main_w) + outer_l + outer_r;

        let header_h = if disp.contains(CalendarDisplayOptions::SHOW_HEADING) {
            (max_hdr_h + 6).max(24)
        } else {
            0
        };
        let day_name_h = if disp.contains(CalendarDisplayOptions::SHOW_DAY_NAMES) {
            (lbl_h + day_name_padding.top + day_name_padding.bottom + 6).max(20)
        } else {
            0
        };
        let divider_h = if disp.contains(CalendarDisplayOptions::SHOW_DAY_NAMES) { 6 } else { 0 };
        let header_gap = if header_h > 0 && (day_name_h > 0 || divider_h == 0) { 2 } else { 0 };
        let det_extra = if max_det_h > 0 { max_det_h + 4 } else { 0 };
        let nat_row_h = (day_h + det_extra + day_padding.top + day_padding.bottom + 8).max(26);
        let main_h = CALENDAR_ROWS as i64 * nat_row_h;
        let height = outer_t + header_h + header_gap + day_name_h + divider_h + main_h + outer_b;

        Ok(CalRequest {
            padding, border, day_name_padding, week_padding, inner_border, xsep, ysep,
            arrow_w, max_month_w, max_year_w, header_h, header_gap, day_name_h, divider_h,
            main_h, min_day_w, nat_week_w, week_gap, max_day_desc: day_desc, max_week_cw,
            width, height,
        })
    }

    fn allocate_layout(&self, width: i64, height: i64) -> Result<CalLayout, ToolkitError> {
        let req = self.measure_request()?;
        let disp = self.display_options();
        let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
        let (w, h) = (width.max(0), height.max(0));

        // Clamp outer insets safely when allocation is undersized.
        let raw_l = req.padding.left + req.border.left;
        let raw_r = req.padding.right + req.border.right;
        let raw_t = req.padding.top + req.border.top;
        let raw_b = req.padding.bottom + req.border.bottom;
        let (outer_l, outer_r) = clamp_insets_pair(raw_l, raw_r, w);
        let (outer_t, outer_b) = clamp_insets_pair(raw_t, raw_b, h);

        let inner_x = outer_l;
        let inner_y = outer_t;
        let inner_w = (w - outer_l - outer_r).max(0);
        let inner_h = (h - outer_t - outer_b).max(0);

        let mut cursor_y = inner_y;
        let bottom_y = inner_y + inner_h;

        let header_h = if disp.contains(CalendarDisplayOptions::SHOW_HEADING) {
            req.header_h.min((bottom_y - cursor_y).max(0))
        } else {
            0
        };
        let header_rect = CalRect { x: inner_x, y: cursor_y, w: inner_w, h: header_h };
        cursor_y += header_h;

        if header_h > 0 && disp.contains(CalendarDisplayOptions::SHOW_DAY_NAMES) {
            let gap = req.header_gap.min((bottom_y - cursor_y).max(0));
            cursor_y += gap;
        }

        let day_name_h = if disp.contains(CalendarDisplayOptions::SHOW_DAY_NAMES) {
            req.day_name_h.min((bottom_y - cursor_y).max(0))
        } else {
            0
        };
        let day_names_rect = CalRect { x: inner_x, y: cursor_y, w: inner_w, h: day_name_h };
        cursor_y += day_name_h;

        let divider_y = if disp.contains(CalendarDisplayOptions::SHOW_DAY_NAMES) && bottom_y > cursor_y {
            let band = req.divider_h.min((bottom_y - cursor_y).max(0));
            let line_y = cursor_y + (band / 3).min(2);
            cursor_y += band;
            Some(line_y)
        } else {
            if header_h > 0 && !disp.contains(CalendarDisplayOptions::SHOW_DAY_NAMES) {
                cursor_y += req.header_gap.min((bottom_y - cursor_y).max(0));
            }
            None
        };

        let grid_y = cursor_y;
        let grid_h = (bottom_y - grid_y).max(0);

        let (week_x, week_w, grid_x, grid_w) = if disp.contains(CalendarDisplayOptions::SHOW_WEEK_NUMBERS) && inner_w > 0 {
            let ww = req.nat_week_w.min(inner_w / 4).max(0);
            let gap = if ww > 0 { req.week_gap.min((inner_w - ww).max(0)) } else { 0 };
            let gw = (inner_w - ww - gap).max(0);
            if rtl {
                (inner_x + gw + gap, ww, inner_x, gw)
            } else {
                (inner_x, ww, inner_x + ww + gap, gw)
            }
        } else {
            (inner_x, 0, inner_x, inner_w)
        };

        let grid_rect = CalRect { x: grid_x, y: grid_y, w: grid_w, h: grid_h };

        // Fit header month & year groups cleanly inside header_rect without overlapping arrows.
        let arrow_w = if disp.contains(CalendarDisplayOptions::NO_MONTH_CHANGE) { 0 } else { req.arrow_w };
        let arrows_total = arrow_w * 4;
        let min_gap = 6;
        let avail_text = (inner_w - arrows_total - min_gap).max(0);
        let desired_text = req.max_month_w + req.max_year_w;
        let (month_text_w, year_text_w) = if desired_text <= avail_text || desired_text == 0 {
            (req.max_month_w.min(avail_text), req.max_year_w.min((avail_text - req.max_month_w.min(avail_text)).max(0)))
        } else {
            let mw = (req.max_month_w * avail_text) / desired_text;
            let yw = (avail_text - mw).max(0);
            (mw, yw)
        };

        Ok(CalLayout {
            req,
            width: w,
            height: h,
            header_rect,
            day_names_rect,
            divider_y,
            week_x,
            week_w,
            grid_rect,
            arrow_w,
            month_text_w,
            year_text_w,
        })
    }

    fn window_geoms(&self) -> (GdkRectangle, Vec<GdkRectangle>) {
        let alloc = self.widget().allocation();
        let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
        let pend = CalRect { x: 0, y: 0, w: 1, h: 1 };
        let lay = self.inner.layout.get();
        let main = lay.map_or(CalRect { w: alloc.width.into(), h: alloc.height.into(), ..pend }, |l| l.main_rect());
        let arrows = if self.arrows_active() {
            (0..4).map(|a| lay.map_or(pend, |l| l.arrow_rect(self.year_left(rtl), a)).gdk(alloc)).collect()
        } else { Vec::new() };
        (main.gdk(alloc), arrows)
    }

    fn realize_windows(&self) -> Result<(), ToolkitError> {
        let (main, _) = self.window_geoms();
        self.inner.main_window.replace(Some(create_input_win(&self.widget(), main, MAIN_EVENTS)?));
        self.realize_arrows()
    }
    fn realize_arrows(&self) -> Result<(), ToolkitError> {
        if !self.arrows_active() || !self.inner.arrow_windows.borrow().is_empty() { return Ok(()); }
        let w = self.widget();
        for g in self.window_geoms().1 { self.inner.arrow_windows.borrow_mut().push(create_input_win(&w, g, ARROW_EVENTS)?); }
        self.inner.arrow_prelight.set(0);
        Ok(())
    }
    fn sync_arrow_windows(&self) -> Result<(), ToolkitError> {
        let w = self.widget();
        if self.arrows_active() {
            if self.inner.arrow_windows.borrow().is_empty() {
                self.realize_arrows().map_err(native_err)?;
                if w.get_mapped() {
                    for win in self.arrow_windows() {
                        win.native_display().worker().wait_native(win.show()).map_err(worker_err).map_err(native_err)?.map_err(native_err)?;
                    }
                }
            }
            return Ok(());
        }
        self.stop_spinning();
        let retired = std::mem::take(&mut *self.inner.arrow_windows.borrow_mut());
        self.inner.arrow_prelight.set(0);
        for win in retired {
            if w.owns_registered_window(&win) { w.unregister_window(&win).map_err(native_err)?; }
            win.native_display().worker().wait_native(win.destroy()).map_err(worker_err).map_err(native_err)?.map_err(native_err)?;
        }
        Ok(())
    }
    fn configure_windows(&self) -> Result<(), ToolkitError> {
        let (main, arrows) = self.window_geoms();
        let mv = |win: &GdkWindow, g: GdkRectangle| -> Result<(), ToolkitError> {
            win.native_display().worker().wait_native(win.move_resize(f64::from(g.x), f64::from(g.y), f64::from(g.width), f64::from(g.height))).map_err(worker_err)??;
            Ok(())
        };
        if let Some(win) = self.main_window() { mv(&win, main)?; }
        for (win, g) in self.arrow_windows().iter().zip(arrows) { mv(win, g)?; }
        Ok(())
    }

    fn event_point(&self, e: &GdkEvent) -> Option<(i64, i64, Option<usize>)> {
        let pt = e.get_coords()?;
        let (x, y) = (logical_px(pt.x.floor()).ok()?, logical_px(pt.y.floor()).ok()?);
        let Some(src) = e.get_native_window_owner() else { return Some((x, y, None)); };
        let same = |w: &GdkWindow| w.shares_object_with(&src);
        let lay = self.inner.layout.get();
        if self.main_window().is_some_and(|w| same(&w)) {
            let m = lay?.main_rect(); return Some((x + m.x, y + m.y, None));
        }
        if let Some(a) = self.arrow_windows().iter().position(same) {
            let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
            let r = lay?.arrow_rect(self.year_left(rtl), a);
            return Some((x + r.x, y + r.y, Some(a)));
        }
        let alloc = self.widget().allocation();
        Some((x - i64::from(alloc.x), y - i64::from(alloc.y), None))
    }

    fn arrow_at(&self, x: i64, y: i64) -> Option<usize> {
        if !self.arrows_active() { return None; }
        let lay = self.inner.layout.get()?;
        let yl = self.year_left(self.widget().direction() == WidgetLayoutDirection::RightToLeft);
        (0..4).find(|&a| lay.arrow_rect(yl, a).contains(x, y))
    }

    fn start_spinning(&self, arrow: usize) {
        self.inner.click_child.set(Some(arrow));
        if self.inner.timer.borrow().is_some() { return; }
        if let Some(svc) = self.widget().timer_event_runtime().ok().flatten().and_then(|r| r.timing_service()) {
            self.arm_timer(svc, 500);
        }
    }
    fn arm_timer(&self, svc: WeakRuntimeTimingService, ms: u64) {
        let Some(t) = svc.upgrade() else { return; };
        let w = self.downgrade();
        let timer = t.timeout_full(DEFAULT_IDLE_PRIORITY, ms, move || {
            if let Some(c) = w.upgrade() {
                drop(c.inner.timer.take());
                if let Some(a) = c.inner.click_child.get() {
                    c.retain(c.navigate_month(ARROW_ACTIONS[a], true));
                    if c.inner.click_child.get().is_some() && c.inner.timer.borrow().is_none() { c.arm_timer(svc.clone(), 250); }
                }
            }
        });
        self.inner.timer.replace(timer.ok());
    }
    fn stop_spinning(&self) { self.inner.click_child.set(None); drop(self.inner.timer.take()); }

    fn set_arrow_prelight(&self, a: usize, on: bool) {
        let cur = self.inner.arrow_prelight.get();
        let next = if on { cur | (1 << a) } else { cur & !(1 << a) };
        if next != cur { self.inner.arrow_prelight.set(next); self.retain(self.widget().queue_draw().map_err(Into::into)); }
    }

    fn set_hover_cell(&self, next: Option<usize>) {
        if self.inner.hover_cell.get() != next {
            self.inner.hover_cell.set(next);
            self.retain(self.widget().queue_draw().map_err(Into::into));
        }
    }

    fn button_press(&self, e: &GdkEvent) -> bool {
        let w = self.widget();
        let Some((x, y, win_a)) = self.event_point(e) else { return false; };
        let arrow = win_a.or_else(|| self.arrow_at(x, y));
        if arrow.is_none() {
            let rtl = w.direction() == WidgetLayoutDirection::RightToLeft;
            if let Some(i) = self.inner.layout.get().and_then(|l| l.cell_at(rtl, x, y)) {
                if self.ignores_cell_press(i) { return false; }
                let r = self.main_button_press(i, e);
                self.retain(r);
            }
        }
        if !w.has_focus() && !w.is_destroyed() { self.retain(w.grab_focus().map(drop).map_err(Into::into)); }
        let Some(a) = arrow else { return false; };
        if e.get_event_type() == GdkEventType::ButtonPress {
            if e.get_button() == Some(1) { self.start_spinning(a); }
            self.retain(self.navigate_month(ARROW_ACTIONS[a], true));
        }
        true
    }

    fn main_button_press(&self, idx: usize, e: &GdkEvent) -> Result<(), ToolkitError> {
        let cell = self.cell(idx)?;
        match e.get_event_type() {
            GdkEventType::ButtonPress => {
                match cell.relation {
                    CalendarMonthRelation::Previous => self.navigate_month(CalendarNavigation::PreviousMonth, true)?,
                    CalendarMonthRelation::Next => self.navigate_month(CalendarNavigation::NextMonth, true)?,
                    CalendarMonthRelation::Current => {}
                }
                if !self.widget().has_focus() { self.widget().grab_focus()?; }
                if e.get_button() == Some(1) { self.inner.drag_start.set(e.get_coords().map(|p| (p.x, p.y))); }
                self.select_and_focus_cell(CalendarDayCell { relation: CalendarMonthRelation::Current, ..cell })
            }
            GdkEventType::DoubleButtonPress => { self.inner.drag_start.set(None); self.press_cell(idx, true) }
            _ => Ok(()),
        }
    }

    fn scroll(&self, e: &GdkEvent) -> bool {
        let act = match e.get_scroll_direction() {
            Some(GdkScrollDirection::Up) => CalendarNavigation::PreviousMonth,
            Some(GdkScrollDirection::Down) => CalendarNavigation::NextMonth,
            _ => return false,
        };
        if !self.widget().has_focus() { self.retain(self.widget().grab_focus().map(drop).map_err(Into::into)); }
        self.retain(self.navigate_month(act, true));
        true
    }

    fn crossing(&self, e: &GdkEvent, entered: bool) {
        if !entered {
            self.set_hover_cell(None);
            if let Some((_, _, Some(a))) = self.event_point(e) {
                self.set_arrow_prelight(a, false);
            } else {
                for a in 0..4 { self.set_arrow_prelight(a, false); }
            }
            return;
        }
        let Some((x, y, win_a)) = self.event_point(e) else { return; };
        match (win_a, e.get_native_window_owner().is_some()) {
            (Some(a), _) => {
                self.set_hover_cell(None);
                self.set_arrow_prelight(a, true);
            }
            (None, false) => {
                let hit_arrow = self.arrow_at(x, y);
                for a in 0..4 { self.set_arrow_prelight(a, hit_arrow == Some(a)); }
                let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
                let cell = if hit_arrow.is_none() {
                    self.inner.layout.get().and_then(|l| l.cell_at(rtl, x, y))
                } else {
                    None
                };
                self.set_hover_cell(cell);
            }
            (None, true) => {
                let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
                let cell = self.inner.layout.get().and_then(|l| l.cell_at(rtl, x, y));
                self.set_hover_cell(cell);
            }
        }
    }

    fn key_press(&self, e: &GdkEvent) -> Option<bool> {
        let act = match e.get_keyval().and_then(crate::keysym::keyval_name)?.as_str() {
            "Left" | "KP_Left" => CalendarKeyAction::Left, "Right" | "KP_Right" => CalendarKeyAction::Right,
            "Up" | "KP_Up" => CalendarKeyAction::Up, "Down" | "KP_Down" => CalendarKeyAction::Down,
            "space" | "KP_Space" => CalendarKeyAction::Space, _ => return None,
        };
        let ctrl = e.get_state().unwrap_or(0) & crate::accelerator::ACCEL_CONTROL != 0;
        match self.inner.widget.ensure_live().map_err(ToolkitError::from).and_then(|()| self.routed_key(act, ctrl, self.widget().direction())) {
            Ok(h) => Some(h),
            Err(err) => { self.inner.class_error.replace(Some(err)); Some(true) }
        }
    }

    fn tooltip(&self, q: &WidgetTooltipQuery) -> Result<bool, ToolkitError> {
        let disp = self.display_options();
        let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
        let lay = self.inner.layout.get();
        let cell = lay.filter(|_| self.inner.detail.borrow().is_some()).and_then(|l| l.cell_at(rtl, q.x.into(), q.y.into()));
        if let (Some(lay), Some(i)) = (lay, cell) {
            let ov = self.inner.detail_overflow.get() & (1 << i) != 0;
            if let Some(det) = self.query_detail(i).ok().flatten().filter(|_| ov || !disp.contains(CalendarDisplayOptions::SHOW_DETAILS)) {
                let area = lay.day_rect(rtl, i).gdk(GdkRectangle { x: 0, y: 0, width: 0, height: 0 });
                let te = |e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("widget tooltip: content: {e:?}"));
                q.tooltip.set_tip_area(Some(area)).map_err(te)?;
                q.tooltip.set_markup(Some(&det)).map_err(te)?;
                return Ok(true);
            }
        }
        q.widget.query_tooltip_default(q)
    }

    fn paint(&self, draw: &WidgetDraw) -> Result<(), ToolkitError> {
        let Some(lay) = self.inner.layout.get() else { return Ok(()); };
        let w = self.widget();
        let alloc = w.allocation();
        if alloc.width <= 0 || alloc.height <= 0 { return Ok(()); }
        let style = w.get_style_context().map_err(render_err)?;
        let base = path_state(&w);
        let text = CalText::resolve(&w, &style, base)?;
        let bounds = PixelRect::new(alloc.x.into(), alloc.y.into(), alloc.width as u32, alloc.height as u32)?;
        let comp = style.computed_for_state(base).map_err(render_err)?;
        let effects = crate::effects::current_effect_settings();
        let corners_on = effects.effective_corners().enabled;
        let hover_on = effects.effective_hover().enabled;
        let theme = crate::theme::current_theme();

        let pal = WidgetPaintPalette { background: comp.background, border: comp.border, text: comp.color };
        let host = CellRenderContext {
            widget: w.clone(), state: base, has_focus: w.has_focus(), direction: w.direction(), font: text.font.clone(),
            style: WidgetPaintStyle {
                normal: pal, disabled: pal, active: pal, active_disabled: pal, border_width: 0, padding: Default::default(),
                font_size: text.size, horizontal: WidgetPaintAlignment::Start, vertical: WidgetPaintAlignment::Start,
                missing_glyphs: text.services.missing_glyphs, kerning: crate::text_run::TextKerningPolicy::Disabled,
            },
            flatten: text.services.flatten, indicator: Default::default(),
        };
        let clip = VectorClipRect::from_rect(bounds).map_err(render_err)?;
        let mut p = CalPaint { style: style.clone(), host, clip, origin: alloc, text: &text, fills: Vec::new() };

        // 1. Paint outer card via native HexTk rounded CSS box (GPU SDF RoundedBox / CPU analytical),
        //    flushing vector fallback immediately so the card is strictly behind grid cells & text.
        let whole = CalRect { x: 0, y: 0, w: lay.width, h: lay.height };
        let mut card_style = comp.clone();
        if !corners_on {
            card_style.border_radii = crate::css::CssBorderRadii::default();
        }
        if card_style.background.alpha() == 0.0 {
            card_style.background = theme.palette.surfaces.popup.profiled();
        }
        let fast_card = if let Ok(whole_px) = p.prect(whole) {
            draw.context.paint_rounded_css_box(whole_px, &card_style).unwrap_or(false)
        } else {
            false
        };
        if !fast_card {
            p.css(StylePrimitive::Background, whole, base, 0.0)?;
            p.css(StylePrimitive::Frame, whole, base, 0.0)?;
            if !p.fills.is_empty() {
                draw.context.paint_vector_paints(&p.fills).map_err(render_err)?;
                p.fills.clear();
            }
        }

        let disp = self.display_options();
        let rtl = w.direction() == WidgetLayoutDirection::RightToLeft;

        // 2. Paint crisp 1px horizontal divider under the weekday header row.
        if let Some(div_y) = lay.divider_y
            && lay.day_names_rect.w > 4
        {
            let divider_px = if comp.border.alpha() > 0.0 {
                comp.border.convert(crate::color::RgbProfile::Srgb).color.to_pixel()
            } else {
                theme.palette.borders.divider.pixel()
            };
            let div_rect = CalRect {
                x: lay.day_names_rect.x + 2,
                y: div_y,
                w: (lay.day_names_rect.w - 4).max(1),
                h: 1,
            };
            if let Ok(r) = p.prect(div_rect) {
                let _ = draw.context.fill(r, divider_px);
            }
        }

        // 3. Paint day cell backgrounds, hover tints, selection pills, today outlines, focus rings,
        //    and queue day digits.
        self.paint_main(draw, &mut p, &lay, base, rtl, &comp, &theme, corners_on, hover_on)?;

        // 4. Paint header (month + year + navigation arrows), weekday names, and optional week numbers.
        if disp.contains(CalendarDisplayOptions::SHOW_HEADING) {
            self.paint_header(&mut p, &lay, base, rtl)?;
            if self.arrows_active() {
                for a in 0..4 { self.paint_arrow(draw, &mut p, &lay, base, rtl, a, &theme, corners_on, hover_on)?; }
            }
        }
        if disp.contains(CalendarDisplayOptions::SHOW_DAY_NAMES) { self.paint_day_names(&mut p, &lay, base, rtl)?; }
        if disp.contains(CalendarDisplayOptions::SHOW_WEEK_NUMBERS) { self.paint_week_numbers(&mut p, &lay, base, rtl, &theme)?; }

        // 5. Flush all shaped text glyphs & chevron vectors on top (GPU GlyphQuad / CPU raster).
        draw.context.paint_vector_paints(&p.fills).map_err(render_err)
    }

    fn paint_header(&self, p: &mut CalPaint<'_>, lay: &CalLayout, base: WidgetPathState, rtl: bool) -> Result<(), ToolkitError> {
        if lay.header_rect.w <= 0 || lay.header_rect.h <= 0 { return Ok(()); }
        let style = p.style.clone();
        styled(&style, &["header"], || {
            let date = self.date();
            let yl = self.year_left(rtl);
            let yt = self.inner.locale.format_date(&self.inner.formats.year_format, CivilDate { year: date.year.into(), month: 1, day: 1 });
            let (year, ye) = p.text.shaped_bold(&yt, p.text.header_size, None)?;
            let yslot = lay.year_label_rect(yl);
            if yslot.w > 0 {
                let yx = ye.center_x(yslot);
                let yy = yslot.y as f64 + (yslot.h as f64 - ye.height_f) * 0.5;
                p.place_f64(year, yx, yy, base, None)?;
            }
            let (month, me) = p.text.shaped_bold(&self.inner.locale.standalone_months[date.month as usize], p.text.header_size, None)?;
            let mslot = lay.month_label_rect(yl);
            if mslot.w > 0 {
                let mx = me.center_x(mslot);
                let my = mslot.y as f64 + (mslot.h as f64 - me.height_f) * 0.5;
                p.place_f64(month, mx, my, base, None)?;
            }
            Ok(())
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_arrow(
        &self,
        draw: &WidgetDraw,
        p: &mut CalPaint<'_>,
        lay: &CalLayout,
        base: WidgetPathState,
        rtl: bool,
        a: usize,
        theme: &crate::theme::Theme,
        corners_on: bool,
        hover_on: bool,
    ) -> Result<(), ToolkitError> {
        let rect = lay.arrow_rect(self.year_left(rtl), a);
        if rect.w <= 0 || rect.h <= 0 { return Ok(()); }
        let sensitive = !base.contains(WidgetPathState::INSENSITIVE);
        let prelight = sensitive && hover_on && (self.inner.arrow_prelight.get() & (1 << a) != 0);
        let st = with_state(base, WidgetPathState::PRELIGHT, prelight);
        let style = p.style.clone();
        styled(&style, &["button"], || {
            if prelight {
                let comp = style.computed_for_state(st).map_err(render_err)?;
                let fill = if comp.background.alpha() > 0.0 {
                    comp.background.convert(crate::color::RgbProfile::Srgb).color.to_pixel()
                } else {
                    theme.resolved_accent.soft_hover.pixel()
                };
                let radius = if corners_on { 6.0 } else { 0.0 };
                if let Ok(pr) = p.prect(rect) {
                    let _ = draw.context.fill_rounded_box(pr, radius, fill, 0, crate::surface::RgbaPixel::TRANSPARENT);
                }
            }
            let sz = rect.w.min(rect.h).clamp(6, 9);
            let glyph = CalRect { x: rect.x + (rect.w - sz) / 2, y: rect.y + (rect.h - sz) / 2, w: sz, h: sz };
            let back = matches!(ARROW_ACTIONS[a], CalendarNavigation::PreviousYear | CalendarNavigation::PreviousMonth);
            p.css(StylePrimitive::AngleArrow, glyph, st, if back { 3.0 * std::f64::consts::FRAC_PI_2 } else { std::f64::consts::FRAC_PI_2 })
        })
    }

    fn paint_day_names(&self, p: &mut CalPaint<'_>, lay: &CalLayout, base: WidgetPathState, rtl: bool) -> Result<(), ToolkitError> {
        if lay.day_names_rect.h <= 0 || lay.grid_rect.w <= 0 { return Ok(()); }
        let (style, ws) = (p.style.clone(), self.snapshot().week_start as usize);
        styled(&style, &["highlight"], || {
            for col in 0..CALENDAR_COLUMNS {
                let slot = lay.weekday_rect(rtl, col);
                if slot.w <= 0 || slot.h <= 0 { continue; }
                let (txt, e) = p.text.shaped(&self.inner.locale.abbreviated_days[(col + ws) % CALENDAR_COLUMNS], p.text.size, None)?;
                p.place_f64(txt, e.center_x(slot), slot.y as f64 + (slot.h as f64 - e.height_f) * 0.5, base, None)?;
            }
            Ok(())
        })
    }

    fn paint_week_numbers(
        &self,
        p: &mut CalPaint<'_>,
        lay: &CalLayout,
        base: WidgetPathState,
        rtl: bool,
        theme: &crate::theme::Theme,
    ) -> Result<(), ToolkitError> {
        let _ = rtl;
        if lay.week_w <= 0 || lay.grid_rect.h <= 0 { return Ok(()); }
        let (style, snap) = (p.style.clone(), self.snapshot());
        let muted_st = with_state(base, WidgetPathState::INCONSISTENT, true);
        let fallback_muted = theme.palette.text.muted.profiled();
        styled(&style, &["highlight"], || {
            for row in 0..CALENDAR_ROWS {
                let slot = lay.week_rect(row);
                if slot.w <= 0 || slot.h <= 0 { continue; }
                let Ok(date) = detail_date(snap.date, snap.cells[row * CALENDAR_COLUMNS + CALENDAR_COLUMNS - 1]) else { continue; };
                let (txt, e) = p.text.shaped(&format_number(&self.inner.formats.week_digits, i64::from(calendar_week_number(date))), p.text.size, None)?;
                let mut color = style.computed_for_state(muted_st).map_err(render_err)?.color;
                if color == style.computed_for_state(base).map_err(render_err)?.color && !base.contains(WidgetPathState::INSENSITIVE) {
                    color = fallback_muted;
                }
                p.place_colored_f64(txt, e.center_x(slot), slot.y as f64 + (slot.h as f64 - e.height_f) * 0.5, color, None)?;
            }
            Ok(())
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_main(
        &self,
        draw: &WidgetDraw,
        p: &mut CalPaint<'_>,
        lay: &CalLayout,
        base: WidgetPathState,
        rtl: bool,
        base_comp: &crate::css::CssComputedStyle,
        theme: &crate::theme::Theme,
        corners_on: bool,
        hover_on: bool,
    ) -> Result<(), ToolkitError> {
        if lay.grid_rect.w <= 0 || lay.grid_rect.h <= 0 { return Ok(()); }
        let (snap, focus) = (self.snapshot(), self.widget().has_visible_focus()?);
        let show_det = snap.display.contains(CalendarDisplayOptions::SHOW_DETAILS);
        let has_det = self.inner.detail.borrow().is_some();
        let sensitive = !base.contains(WidgetPathState::INSENSITIVE);
        let hover_cell = if sensitive && hover_on { self.inner.hover_cell.get() } else { None };
        let today = self.inner.today.get();

        // Pre-resolve semantic cell colors from CSS with clean Theme fallbacks.
        let sel_state = with_state(base, WidgetPathState::SELECTED, true);
        let sel_comp = p.style.computed_for_state(sel_state).map_err(render_err)?;
        let sel_bg_raw = if sel_comp.background.alpha() > 0.0 && sel_comp.background != base_comp.background {
            sel_comp.background.convert(crate::color::RgbProfile::Srgb).color.to_pixel()
        } else {
            theme.resolved_accent.base.pixel()
        };
        let sel_bg = if sensitive {
            sel_bg_raw
        } else {
            // Muted selection badge when widget is disabled.
            let m = theme.palette.borders.default.pixel();
            crate::surface::RgbaPixel::new(
                ((u16::from(sel_bg_raw.red) + u16::from(m.red) * 2) / 3) as u8,
                ((u16::from(sel_bg_raw.green) + u16::from(m.green) * 2) / 3) as u8,
                ((u16::from(sel_bg_raw.blue) + u16::from(m.blue) * 2) / 3) as u8,
                sel_bg_raw.alpha,
            )
        };
        let sel_fg = if sel_comp.color != base_comp.color {
            sel_comp.color
        } else {
            theme.resolved_accent.on_accent.profiled()
        };

        let hover_state = with_state(base, WidgetPathState::PRELIGHT, true);
        let hover_comp = p.style.computed_for_state(hover_state).map_err(render_err)?;
        let hover_bg = if hover_comp.background.alpha() > 0.0 && hover_comp.background != base_comp.background {
            hover_comp.background.convert(crate::color::RgbProfile::Srgb).color.to_pixel()
        } else {
            theme.resolved_accent.soft_hover.pixel()
        };

        let muted_state = with_state(base, WidgetPathState::INCONSISTENT, true);
        let muted_comp = p.style.computed_for_state(muted_state).map_err(render_err)?;
        let muted_fg = if !sensitive {
            base_comp.color
        } else if muted_comp.color != base_comp.color {
            muted_comp.color
        } else {
            theme.palette.text.muted.profiled()
        };

        let focus_state = with_state(base, WidgetPathState::FOCUSED, true);
        let focus_comp = p.style.computed_for_state(focus_state).map_err(render_err)?;
        let focus_ring = if focus_comp.outline.width > 0.0 && focus_comp.outline.color.alpha() > 0.0 {
            focus_comp.outline.color.convert(crate::color::RgbProfile::Srgb).color.to_pixel()
        } else {
            theme.resolved_accent.focus_ring.pixel()
        };
        let today_ring = if sensitive { sel_bg_raw } else { focus_ring };
        let cell_radius = if corners_on {
            let r = sel_comp.border_radii.top_left.x.resolve(32.0);
            if r > 0.0 { r.min(10.0) } else { 6.0 }
        } else {
            0.0
        };

        let mut overflow = 0u64;
        for (idx, &cell) in snap.cells.iter().enumerate() {
            let rect = lay.day_rect(rtl, idx);
            if rect.w <= 0 || rect.h <= 0 { continue; }
            let mut st = base;
            for f in [WidgetPathState::INCONSISTENT, WidgetPathState::ACTIVE, WidgetPathState::SELECTED, WidgetPathState::PRELIGHT, WidgetPathState::DROP_ACTIVE] {
                st = with_state(st, f, false);
            }
            let cur = cell.relation == CalendarMonthRelation::Current;
            let selected = cur && cell.selected;
            let hovered = hover_cell == Some(idx) && !selected;
            let is_today = cell_is_today(snap.date, cell, today);
            let focused_here = focus && snap.focus_cell == Some(idx);

            if !cur {
                st = with_state(st, WidgetPathState::INCONSISTENT, true);
            } else {
                st = with_state(st, WidgetPathState::ACTIVE, cell.marked);
                if selected { st = with_state(st, WidgetPathState::SELECTED, true); }
            }
            if hovered { st = with_state(st, WidgetPathState::PRELIGHT, true); }

            let badge = cell_badge_rect(rect, has_det && show_det);
            if let Ok(badge_px) = p.prect(badge) {
                if selected {
                    let _ = draw.context.fill_rounded_box(badge_px, cell_radius, sel_bg, 0, crate::surface::RgbaPixel::TRANSPARENT);
                } else if hovered {
                    let _ = draw.context.fill_rounded_box(badge_px, cell_radius, hover_bg, 0, crate::surface::RgbaPixel::TRANSPARENT);
                }
                // Fine outline for actual local today when not selected (independent of selection).
                if is_today && !selected {
                    let _ = draw.context.fill_rounded_box(badge_px, cell_radius, crate::surface::RgbaPixel::TRANSPARENT, 1, today_ring);
                }
                // Distinct keyboard focus indicator (drawn slightly outside or inset with 2px border).
                if focused_here {
                    let focus_rect = CalRect {
                        x: (badge.x - 1).max(rect.x),
                        y: (badge.y - 1).max(rect.y),
                        w: (badge.w + 2).min(rect.w),
                        h: (badge.h + 2).min(rect.h),
                    };
                    if let Ok(fr) = p.prect(focus_rect) {
                        let frad = if corners_on { (cell_radius + 1.0).min(11.0) } else { 0.0 };
                        let _ = draw.context.fill_rounded_box(fr, frad, crate::surface::RgbaPixel::TRANSPARENT, 2, focus_ring);
                    }
                }
            }

            let detail = self.query_detail(idx).ok().flatten();
            let digits = format_number(&self.inner.formats.day_digits, cell.day.into());
            let bold_day = cur && (cell.marked || (detail.is_some() && !show_det));
            let (num, ne) = if bold_day {
                p.text.shaped_bold(&digits, p.text.size, None)?
            } else {
                p.text.shaped(&digits, p.text.size, None)?
            };
            let text_color = if selected {
                sel_fg
            } else if !cur {
                muted_fg
            } else {
                base_comp.color
            };

            if has_det && show_det {
                let x = ne.center_x(rect);
                let mut y = rect.y + 2;
                p.place_colored_f64(num, x, y as f64, text_color, None)?;
                y += ne.height + 1;
                if y + 1 < rect.y + rect.h {
                    p.rule(CalRect { x: rect.x + 3, y, w: (rect.w - 6).max(1), h: 1 }, st)?;
                    y += 2;
                }
                if let Some(det) = detail {
                    let (txt, te) = p.text.shaped(&detail_text(&det), p.text.size / 1.2, (snap.detail_width_chars > 0).then_some(lay.req.min_day_w))?;
                    let rows = usize::try_from(snap.detail_height_rows).ok().filter(|&r| r > 0);
                    if rows.is_some_and(|r| txt.lines().len() > r) || te.width > rect.w { overflow |= 1 << idx; }
                    p.place_colored_f64(txt, te.center_x(rect), y as f64, text_color, rows)?;
                }
            } else {
                let mark_shift = if cur && cell.marked && badge.h >= 24 { 2.0 } else { 0.0 };
                let x = ne.center_x(badge);
                let y = badge.y as f64 + (badge.h as f64 - ne.height_f) * 0.5 - mark_shift;
                p.place_colored_f64(num, x, y, text_color, None)?;
                // Crisp marker dot for marked days (clearly distinguishable on both unselected & selected cells).
                if cur && cell.marked && badge.h >= 20 && badge.w >= 14 {
                    let dot_sz = 3i64;
                    let dot_x = badge.x + (badge.w - dot_sz) / 2;
                    let dot_y = (badge.y + badge.h - dot_sz - 3).max(badge.y + 1);
                    let dot_color = if selected {
                        sel_fg.convert(crate::color::RgbProfile::Srgb).color.to_pixel()
                    } else {
                        today_ring
                    };
                    if let Ok(dr) = p.prect(CalRect { x: dot_x, y: dot_y, w: dot_sz, h: dot_sz }) {
                        let _ = draw.context.fill_rounded_box(dr, 1.5, dot_color, 0, crate::surface::RgbaPixel::TRANSPARENT);
                    }
                }
            }
        }
        self.inner.detail_overflow.set(overflow);
        Ok(())
    }

    fn spawn_drag(&self, task: impl std::future::Future<Output = Result<(), ToolkitError>> + 'static) {
        if let Ok(Some(rt)) = self.widget().current_event_runtime() {
            let w = self.downgrade();
            rt.context().spawn_local(async move { let r = task.await; if let Some(c) = w.upgrade() { c.retain(r); } });
        }
    }

    fn motion(&self, e: &GdkEvent) {
        if let (Some((sx, sy)), Some(pt)) = (self.inner.drag_start.get(), e.get_coords()) {
            let (sx, sy) = (sx as i32, sy as i32);
            match self.widget().drag_check_threshold(sx, sy, pt.x as i32, pt.y as i32) {
                Ok(true) => {
                    self.inner.drag_start.set(None);
                    let mut targets = SelectionTargetList::new();
                    if let Err(err) = targets.add_text_targets(0, None) { return self.retain(Err(drag_err(err))); }
                    let (targets, ev, w) = (SharedTargetList::new(&targets.to_table()), e.clone(), self.downgrade());
                    self.spawn_drag(async move {
                        let Some(c) = w.upgrade() else { return Ok(()); };
                        c.widget().drag_begin_with_coordinates(Some(&targets), GdkDragActions::new([GdkDragAction::Copy]), 1, Some(&ev), sx, sy)
                            .await.map(drop).map_err(drag_err)
                    });
                    return;
                }
                Ok(false) => {}
                Err(err) => return self.retain(Err(err.into())),
            }
        }
        if let Some((x, y, win_a)) = self.event_point(e) {
            let hit_arrow = win_a.or_else(|| self.arrow_at(x, y));
            if e.get_native_window_owner().is_none() {
                for a in 0..4 { self.set_arrow_prelight(a, hit_arrow == Some(a)); }
            }
            if hit_arrow.is_some() {
                self.set_hover_cell(None);
            } else {
                let rtl = self.widget().direction() == WidgetLayoutDirection::RightToLeft;
                let cell = self.inner.layout.get().and_then(|l| l.cell_at(rtl, x, y));
                self.set_hover_cell(cell);
            }
        }
    }

    fn drag_data_get(&self, req: &WidgetDragDataRequest) -> Result<(), ToolkitError> {
        let d = self.date();
        let cd = CivilDate { year: d.year.into(), month: d.month + 1, day: d.day };
        if !cd.is_valid() { return Ok(()); }
        let mut data = req.data().map_err(drag_err)?;
        data.set_text(&self.inner.locale.format_date("%x", cd)).map_err(drag_err)?;
        req.set_data(data).map_err(drag_err)
    }

    fn drag_motion(&self, ev: &WidgetDragDestinationEvent) -> Result<(), ToolkitError> {
        let w = self.widget();
        if !self.inner.drag_highlight.replace(true) { w.drag_highlight()?; }
        let target = w.drag_dest_find_target(&ev.context, None).map_err(drag_err)?;
        self.inner.status_pending.set(target.and(ev.context.get_suggested_action()));
        Ok(())
    }

    fn drag_data_received(&self, ev: &WidgetDragDataReceived) -> Result<(), ToolkitError> {
        let parsed = ev.data().ok().and_then(|d| d.text().ok()).as_deref().and_then(|t| self.inner.locale.parse_date(t));
        let drop_ctx = match &ev.event.context { WidgetDragDataContext::Destination(d) => Some(d.clone()), _ => None };
        let time = ev.event.time;
        if let Some(act) = self.inner.status_pending.take() {
            if let Some(d) = drop_ctx { self.spawn_drag(async move { d.drag_status(parsed.map(|_| act), time).await.map_err(drag_err) }); }
            return Ok(());
        }
        let date = parsed.and_then(|d| Some(CalendarDate { year: u32::try_from(d.year).ok()?, month: d.month - 1, day: d.day }));
        if let Some(d) = drop_ctx {
            let ok = date.is_some();
            self.spawn_drag(async move { d.drop_finish(ok, time).await.map_err(drag_err) });
        }
        let date = date.ok_or_else(|| cal_err(ErrorKind::InvalidArgument, "invalid calendar drop data"))?;
        let _f = self.widget().freeze_property_notify();
        let disp = self.display_options();
        if !disp.contains(CalendarDisplayOptions::NO_MONTH_CHANGE) && disp.contains(CalendarDisplayOptions::SHOW_HEADING) {
            self.select_month(date.month, date.year)?;
        }
        self.select_day(date.day)
    }
}

fn validate_date(d: CalendarDate) -> Result<(), ToolkitError> {
    if !(1..=MAX_CALENDAR_YEAR).contains(&d.year) {
        return Err(ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("calendar year out of range: {}", d.year)));
    }
    if d.month >= 12 {
        return Err(ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("calendar month out of range: {}", d.month)));
    }
    if d.day > 31 {
        return Err(ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("calendar day out of range: {}", d.day)));
    }
    Ok(())
}
fn is_leap(y: i64) -> bool { y % 4 == 0 && (y % 100 != 0 || y % 400 == 0) }
fn days_in_month(y: u32, m: u32) -> u32 { MONTH_LEN[m as usize] + u32::from(m == 1 && is_leap(y.into())) }
fn step_month(mut d: CalendarDate, fwd: bool) -> CalendarDate {
    match (fwd, d.month) {
        (false, 0) => { d.month = 11; d.year -= 1; } (false, _) => d.month -= 1,
        (true, 11) => { d.month = 0; d.year += 1; } (true, _) => d.month += 1,
    }
    d
}
fn compute_cells(d: CalendarDate, ws: u32, marks: u32) -> [CalendarDayCell; CALENDAR_CELLS] {
    let p = d.year - 1;
    let mut days = p * 365 + p / 4 - p / 100 + p / 400;
    for m in 0..d.month { days += days_in_month(d.year, m); }
    let mut first = ((days + 1) % 7 + 7 - ws) % 7;
    if first == 0 { first = 7; }
    let prev_len = if d.month == 0 { 31 } else { days_in_month(d.year, d.month - 1) };
    let len = days_in_month(d.year, d.month);
    std::array::from_fn(|i| {
        let o = i as u32;
        let (day, rel) = if o < first { (prev_len - first + o + 1, CalendarMonthRelation::Previous) }
        else if o < first + len { (o - first + 1, CalendarMonthRelation::Current) }
        else { (o - first - len + 1, CalendarMonthRelation::Next) };
        let cur = rel == CalendarMonthRelation::Current;
        CalendarDayCell { day, relation: rel, selected: cur && day == d.day, marked: cur && marks & (1 << (day - 1)) != 0 }
    })
}
fn move_focus_cell(focus: Option<usize>, act: CalendarKeyAction, dir: WidgetLayoutDirection) -> usize {
    let back = (act == CalendarKeyAction::Left) != (dir == WidgetLayoutDirection::RightToLeft);
    let last = CALENDAR_CELLS - 1;
    match (focus, act) {
        (None, CalendarKeyAction::Left | CalendarKeyAction::Right) => if back { last } else { 0 },
        (None, CalendarKeyAction::Up) => last, (None, _) => 0,
        (Some(i), CalendarKeyAction::Left | CalendarKeyAction::Right) => if back { i.saturating_sub(1) } else { (i + 1).min(last) },
        (Some(i), CalendarKeyAction::Up) if i >= CALENDAR_COLUMNS => i - CALENDAR_COLUMNS,
        (Some(i), CalendarKeyAction::Down) if i < CALENDAR_CELLS - CALENDAR_COLUMNS => i + CALENDAR_COLUMNS,
        (Some(i), _) => i,
    }
}
fn detail_date(d: CalendarDate, cell: CalendarDayCell) -> Result<CalendarDate, ToolkitError> {
    let mut d = match cell.relation {
        CalendarMonthRelation::Previous => step_month(d, false),
        CalendarMonthRelation::Next => step_month(d, true),
        CalendarMonthRelation::Current => d,
    };
    d.day = cell.day; validate_date(d)?; Ok(d)
}
fn ordinal_day(y: i64, m: u32, d: u32) -> i64 {
    (0..m).map(|i| i64::from(MONTH_LEN[i as usize]) + i64::from(i == 1 && is_leap(y))).sum::<i64>() + i64::from(d) - 1
}
fn iso_weekday(y: i64, m: u32, d: u32) -> u32 {
    let p = y - 1;
    let days = p * 365 + p.div_euclid(4) - p.div_euclid(100) + p.div_euclid(400) + ordinal_day(y, m, d);
    let w = (days + 1).rem_euclid(7) as u32;
    if w == 0 { 7 } else { w }
}
fn calendar_week_number(d: CalendarDate) -> u32 {
    let (y, first) = (i64::from(d.year), i64::from(iso_weekday(d.year.into(), 0, 1)) - 1);
    let w = (ordinal_day(y, d.month, d.day) + first) / 7 + i64::from(first < 4);
    if w == 0 { 52 + u32::from(iso_weekday(y - 1, 0, 1) == 4 || iso_weekday(y - 1, 11, 31) == 4) } else { w as u32 }
}

struct CalFormats { year_before: bool, year_template: String, year_format: String, day_digits: String, week_digits: String }
impl CalFormats {
    fn translated() -> Self {
        let tr = TranslationContext::new();
        let d = Some(GTK_COMPAT_TRANSLATION_DOMAIN);
        let ctx = |c: &str, m: &str| tr.translate_with_context(d, c, m).unwrap_or_else(|_| m.to_owned());
        Self {
            year_before: tr.translate(d, "calendar:MY").unwrap_or_else(|_| "calendar:MY".into()) == "calendar:YM",
            year_template: ctx("year measurement template", "2000"),
            year_format: ctx("calendar year format", "%Y"),
            day_digits: ctx("calendar:day:digits", "%d"),
            week_digits: ctx("calendar:week:digits", "%d"),
        }
    }
}

fn format_number(fmt: &str, val: i64) -> String {
    let (mut out, mut chars) = (String::new(), fmt.chars().peekable());
    while let Some(c) = chars.next() {
        if c != '%' { out.push(c); continue; }
        if chars.next_if_eq(&'%').is_some() { out.push('%'); continue; }
        let (mut left, mut zero, mut sign, mut width) = (false, false, None, 0usize);
        while let Some(f) = chars.next_if(|f| matches!(f, '-' | '0' | '+' | ' ' | 'I' | '\'')) {
            match f { '-' => left = true, '0' => zero = true, '+' => sign = Some('+'), ' ' if sign.is_none() => sign = Some(' '), _ => {} }
        }
        while let Some(d) = chars.next_if(char::is_ascii_digit) { width = width * 10 + d.to_digit(10).unwrap_or(0) as usize; }
        if chars.next_if(|c| matches!(c, 'd' | 'i' | 'u')).is_none() { out.push('%'); continue; }
        let mut num = val.unsigned_abs().to_string();
        if val < 0 { num.insert(0, '-'); } else if let Some(s) = sign { num.insert(0, s); }
        let pad = width.saturating_sub(num.chars().count());
        if left { out.push_str(&num); out.extend(std::iter::repeat_n(' ', pad)); }
        else if zero {
            let at = usize::from(!num.starts_with(|c: char| c.is_ascii_digit()));
            out.push_str(&num[..at]); out.extend(std::iter::repeat_n('0', pad)); out.push_str(&num[at..]);
        } else { out.extend(std::iter::repeat_n(' ', pad)); out.push_str(&num); }
    }
    out
}

fn logical_px(v: f64) -> Result<i64, ToolkitError> {
    if v.is_finite() && v.abs() <= f64::from(crate::layout::MAX_PIXEL_COUNT) { Ok(v as i64) }
    else { Err(cal_err(ErrorKind::InvalidGeometry, "invalid calendar geometry")) }
}
fn path_state(w: &WidgetState) -> WidgetPathState { WidgetPathState::from_bits(w.get_state_flags().bits()).unwrap_or_default() }
fn with_state(b: WidgetPathState, f: WidgetPathState, on: bool) -> WidgetPathState {
    WidgetPathState::from_bits(if on { b.bits() | f.bits() } else { b.bits() & !f.bits() }).unwrap_or(b)
}
fn styled<T>(s: &StyleContext, classes: &[&str], body: impl FnOnce() -> Result<T, ToolkitError>) -> Result<T, ToolkitError> {
    s.save();
    let res = classes.iter().try_for_each(|c| s.add_class(c).map_err(render_err)).and_then(|()| body());
    let rest = s.restore().map_err(render_err);
    let v = res?; rest?; Ok(v)
}
fn comp_pad(s: &StyleContext, st: WidgetPathState, cls: &str) -> Result<CalInsets, ToolkitError> {
    let classes: &[&str] = if cls.is_empty() { &[] } else { &[cls] };
    styled(s, classes, || s.get_padding(st).map(CalInsets::from).map_err(render_err))
}
fn detail_text(m: &str) -> String {
    crate::text_markup::TextMarkup::parse(m).map(crate::text_markup::TextMarkup::into_text).unwrap_or_else(|_| m.to_owned())
}

#[derive(Clone, Copy, Default, Eq, PartialEq)]
struct CalInsets { left: i64, right: i64, top: i64, bottom: i64 }
impl CalInsets {
    const fn uniform(v: i64) -> Self { Self { left: v, right: v, top: v, bottom: v } }
    fn from_border_widths(b: crate::css::CssBorderWidths) -> Self {
        let px = |v: f64| if v.is_finite() && v > 0.0 { v.ceil() as i64 } else { 0 };
        Self { left: px(b.left), right: px(b.right), top: px(b.top), bottom: px(b.bottom) }
    }
}
impl From<Border> for CalInsets {
    fn from(b: Border) -> Self { Self { left: b.left.into(), right: b.right.into(), top: b.top.into(), bottom: b.bottom.into() } }
}

fn clamp_insets_pair(a: i64, b: i64, span: i64) -> (i64, i64) {
    let (a, b, span) = (a.max(0), b.max(0), span.max(0));
    let sum = a.saturating_add(b);
    if sum <= span || sum == 0 {
        (a, b)
    } else {
        let ca = (a * span) / sum;
        (ca, (span - ca).max(0))
    }
}

fn cell_is_today(view_date: CalendarDate, cell: CalendarDayCell, today: CivilDate) -> bool {
    detail_date(view_date, cell).is_ok_and(|d| {
        i64::from(d.year) == today.year && d.month + 1 == today.month && d.day == today.day
    })
}

fn cell_badge_rect(rect: CalRect, with_details: bool) -> CalRect {
    if with_details {
        return CalRect {
            x: rect.x + 1,
            y: rect.y + 1,
            w: (rect.w - 2).max(1),
            h: (rect.h - 2).max(1),
        };
    }
    let bh = (rect.h - 4).max(rect.h.min(22)).min(rect.h).max(1);
    let bw = (rect.w - 4).min(bh + 6).max(rect.w.min(24)).min(rect.w).max(1);
    CalRect {
        x: rect.x + (rect.w - bw) / 2,
        y: rect.y + (rect.h - bh) / 2,
        w: bw,
        h: bh,
    }
}

#[derive(Clone, Copy, Default, Debug, Eq, PartialEq)]
struct CalRect { x: i64, y: i64, w: i64, h: i64 }
impl CalRect {
    fn contains(self, x: i64, y: i64) -> bool { self.w > 0 && self.h > 0 && x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h }
    fn gdk(self, o: GdkRectangle) -> GdkRectangle {
        let cl = |v: i64| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
        GdkRectangle { x: cl(i64::from(o.x) + self.x), y: cl(i64::from(o.y) + self.y), width: cl(self.w.max(1)), height: cl(self.h.max(1)) }
    }
}

#[derive(Clone, Copy, Default)]
#[allow(dead_code)]
struct CalRequest {
    padding: CalInsets, border: CalInsets, day_name_padding: CalInsets, week_padding: CalInsets,
    inner_border: i64, xsep: i64, ysep: i64, arrow_w: i64, max_month_w: i64, max_year_w: i64,
    header_h: i64, header_gap: i64, day_name_h: i64, divider_h: i64, main_h: i64,
    min_day_w: i64, nat_week_w: i64, week_gap: i64, max_day_desc: i64, max_week_cw: i64,
    width: i64, height: i64,
}

#[derive(Clone, Copy, Default)]
struct CalLayout {
    req: CalRequest,
    width: i64,
    height: i64,
    header_rect: CalRect,
    day_names_rect: CalRect,
    divider_y: Option<i64>,
    week_x: i64,
    week_w: i64,
    grid_rect: CalRect,
    arrow_w: i64,
    month_text_w: i64,
    year_text_w: i64,
}
impl CalLayout {
    fn row_y(&self, i: usize) -> i64 {
        self.grid_rect.y + (i as i64 * self.grid_rect.h) / CALENDAR_ROWS as i64
    }
    fn col_x(&self, j: usize) -> i64 {
        self.grid_rect.x + (j as i64 * self.grid_rect.w) / CALENDAR_COLUMNS as i64
    }
    fn phys_col(col: usize, rtl: bool) -> usize {
        if rtl { CALENDAR_COLUMNS - 1 - col } else { col }
    }
    fn day_rect(&self, rtl: bool, idx: usize) -> CalRect {
        let row = idx / CALENDAR_COLUMNS;
        let pcol = Self::phys_col(idx % CALENDAR_COLUMNS, rtl);
        let x0 = self.col_x(pcol);
        let x1 = self.col_x(pcol + 1);
        let y0 = self.row_y(row);
        let y1 = self.row_y(row + 1);
        CalRect { x: x0, y: y0, w: (x1 - x0).max(0), h: (y1 - y0).max(0) }
    }
    fn weekday_rect(&self, rtl: bool, col: usize) -> CalRect {
        let pcol = Self::phys_col(col, rtl);
        let x0 = self.col_x(pcol);
        let x1 = self.col_x(pcol + 1);
        CalRect { x: x0, y: self.day_names_rect.y, w: (x1 - x0).max(0), h: self.day_names_rect.h }
    }
    fn week_rect(&self, row: usize) -> CalRect {
        let y0 = self.row_y(row);
        let y1 = self.row_y(row + 1);
        CalRect { x: self.week_x, y: y0, w: self.week_w, h: (y1 - y0).max(0) }
    }
    fn cell_at(&self, rtl: bool, x: i64, y: i64) -> Option<usize> {
        if !self.grid_rect.contains(x, y) { return None; }
        let row = (0..CALENDAR_ROWS).find(|&r| y >= self.row_y(r) && y < self.row_y(r + 1))?;
        let pcol = (0..CALENDAR_COLUMNS).find(|&c| x >= self.col_x(c) && x < self.col_x(c + 1))?;
        let col = Self::phys_col(pcol, rtl);
        Some(row * CALENDAR_COLUMNS + col)
    }
    fn group_rects(&self, yl: bool) -> (CalRect, CalRect) {
        let h = self.header_rect;
        let aw = self.arrow_w;
        let mw = (self.month_text_w + aw * 2).min(h.w).max(0);
        let yw = (self.year_text_w + aw * 2).min(h.w).max(0);
        let left_g = CalRect { x: h.x, y: h.y, w: if yl { yw } else { mw }, h: h.h };
        let right_w = if yl { mw } else { yw };
        let right_g = CalRect { x: (h.x + h.w - right_w).max(left_g.x + left_g.w), y: h.y, w: right_w.min((h.x + h.w - (left_g.x + left_g.w)).max(0)), h: h.h };
        if yl { (right_g, left_g) } else { (left_g, right_g) }
    }
    fn month_label_rect(&self, yl: bool) -> CalRect {
        let (mg, _) = self.group_rects(yl);
        CalRect { x: mg.x + self.arrow_w, y: mg.y, w: (mg.w - self.arrow_w * 2).max(0), h: mg.h }
    }
    fn year_label_rect(&self, yl: bool) -> CalRect {
        let (_, yg) = self.group_rects(yl);
        CalRect { x: yg.x + self.arrow_w, y: yg.y, w: (yg.w - self.arrow_w * 2).max(0), h: yg.h }
    }
    fn arrow_rect(&self, yl: bool, a: usize) -> CalRect {
        let (mg, yg) = self.group_rects(yl);
        let aw = self.arrow_w;
        let ah = self.header_rect.h.clamp(0, 26);
        let ay = self.header_rect.y + (self.header_rect.h - ah) / 2;
        let (gx, gw, is_next) = match a {
            0 => (yg.x, yg.w, false), // PreviousYear
            1 => (yg.x, yg.w, true),  // NextYear
            2 => (mg.x, mg.w, false), // PreviousMonth
            _ => (mg.x, mg.w, true),  // NextMonth
        };
        let x = if is_next { gx + gw - aw } else { gx };
        CalRect { x, y: ay, w: aw.min(gw).max(0), h: ah }
    }
    fn main_rect(&self) -> CalRect {
        CalRect {
            x: self.grid_rect.x,
            y: self.grid_rect.y,
            w: self.grid_rect.w.max(1),
            h: self.grid_rect.h.max(1),
        }
    }
}

#[allow(dead_code)]
struct CalExt {
    width: i64,
    height: i64,
    height_f: f64,
    stride: i64,
    ink_min_x: f64,
    ink_max_x: f64,
    ink_top: i64,
    ink_bottom: i64,
    ascent: i64,
    descent: i64,
}
impl CalExt {
    fn center_x(&self, slot: CalRect) -> f64 {
        if self.ink_max_x > self.ink_min_x {
            slot.x as f64 + (slot.w as f64 - (self.ink_min_x + self.ink_max_x)) * 0.5
        } else {
            slot.x as f64 + (slot.w as f64 - self.width as f64) * 0.5
        }
    }
}
struct CalText {
    services: Arc<LabelRenderServices>,
    font: Arc<crate::font::Font>,
    bold_font: Arc<crate::font::Font>,
    size: f64,
    header_size: f64,
}
impl CalText {
    fn resolve(w: &WidgetState, s: &StyleContext, st: WidgetPathState) -> Result<Self, ToolkitError> {
        let miss = |k: &str| ToolkitError::message(ErrorDomain::Render, ErrorKind::Render, format!("missing {k}"));
        let services = w.effective_label_render_services()?.ok_or_else(|| miss("label render services"))?;
        let map = w.effective_font_map()?.ok_or_else(|| miss("font map"))?;
        let desc = s.get_font_for_render(st).map_err(render_err)?.ok_or_else(|| miss("font description"))?;
        let size = f64::from(desc.size) / f64::from(crate::text_attributes::TEXT_FONT_SCALE);
        if !desc.absolute_size || !size.is_finite() || size <= 0.0 { return Err(miss("absolute font size")); }
        let font = map.resolve(&desc).map_err(render_err)?.font();
        let mut bold_desc = desc;
        bold_desc.weight = 700;
        let bold_font = map.resolve(&bold_desc).map(|r| r.font()).unwrap_or_else(|_| font.clone());
        let header_size = (size * 1.07).round().max(size);
        Ok(Self { services, font, bold_font, size, header_size })
    }
    fn shape_with_font(&self, font: Arc<crate::font::Font>, text: &str, size: f64, wrap: Option<i64>) -> Result<(ShapedTextLayout, CalExt), ToolkitError> {
        let mut opts = ShapedTextLayoutOptions::new(
            PathPoint::new(0.0, 0.0).map_err(render_err)?,
            wrap.map_or(f64::from(crate::layout::MAX_PIXEL_COUNT), |w| w.max(0) as f64),
            size, crate::text_run::TextShapeDirection::LeftToRight,
        );
        opts.missing_glyphs = self.services.missing_glyphs;
        if wrap.is_some() { opts.wrap = ShapedTextWrapMode::WordCluster; }
        let lay = ShapedTextLayout::from_text_clipped(font, text, opts, &self.services.shaping).map_err(render_err)?;
        let mut ink: Option<PathBounds> = None;
        for line in lay.lines() {
            if let Some(b) = line.run().ink_bounds().map_err(render_err)? { ink = Some(ink.map_or(b, |a| a.union(b))); }
        }
        let m = lay.line_metrics();
        let ext = CalExt {
            width: logical_px(lay.lines().iter().map(|l| l.width()).fold(0.0, f64::max).ceil())?,
            height: logical_px(lay.height().ceil())?,
            height_f: lay.height(),
            stride: logical_px(lay.baseline_stride().ceil())?,
            ink_min_x: ink.map_or(0.0, |b| b.minimum().x()),
            ink_max_x: ink.map_or(0.0, |b| b.maximum().x()),
            ink_top: logical_px(ink.map_or(0.0, |b| b.minimum().y().floor()))?,
            ink_bottom: logical_px(ink.map_or(0.0, |b| b.maximum().y().ceil()))?,
            ascent: logical_px(m.ascent.ceil())?, descent: logical_px((-m.descent).ceil())?,
        };
        Ok((lay, ext))
    }
    fn shaped(&self, text: &str, size: f64, wrap: Option<i64>) -> Result<(ShapedTextLayout, CalExt), ToolkitError> {
        self.shape_with_font(self.font.clone(), text, size, wrap)
    }
    fn shaped_bold(&self, text: &str, size: f64, wrap: Option<i64>) -> Result<(ShapedTextLayout, CalExt), ToolkitError> {
        self.shape_with_font(self.bold_font.clone(), text, size, wrap)
    }
}

struct CalPaint<'a> {
    style: StyleContext, host: CellRenderContext, clip: VectorClipRect,
    origin: GdkRectangle, text: &'a CalText, fills: Vec<VectorClippedPaintFill>,
}
impl CalPaint<'_> {
    fn prect(&self, r: CalRect) -> Result<PixelRect, ToolkitError> {
        let u = |v: i64| u32::try_from(v).map_err(|_| cal_err(ErrorKind::InvalidGeometry, "invalid calendar geometry"));
        Ok(PixelRect::new(i64::from(self.origin.x) + r.x, i64::from(self.origin.y) + r.y, u(r.w)?, u(r.h)?)?)
    }
    fn css(&mut self, prim: StylePrimitive, r: CalRect, st: WidgetPathState, angle: f64) -> Result<(), ToolkitError> {
        if r.w <= 0 || r.h <= 0 { return Ok(()); }
        let mut req = StyleRenderRequest::new(self.host.clone(), self.prect(r)?);
        req.context.state = st; req.clip = Some(self.clip); req.angle = angle;
        self.fills.extend(req.paint_default(prim, Some(&self.style)).map_err(render_err)?.clipped_fills);
        Ok(())
    }
    fn place_f64(&mut self, lay: ShapedTextLayout, x: f64, y: f64, st: WidgetPathState, max: Option<usize>) -> Result<(), ToolkitError> {
        let color = self.style.computed_for_state(st).map_err(render_err)?.color;
        self.place_colored_f64(lay, x, y, color, max)
    }
    fn place_colored_f64(&mut self, lay: ShapedTextLayout, x: f64, y: f64, color: crate::color::ProfiledColor, max: Option<usize>) -> Result<(), ToolkitError> {
        let pt = PathPoint::new(f64::from(self.origin.x) + x, f64::from(self.origin.y) + y).map_err(render_err)?;
        let lay = lay.positioned(pt).map_err(render_err)?;
        for line in lay.lines().iter().take(max.unwrap_or(lay.lines().len())) {
            let fills = line.run().vector_fills(self.text.services.flatten, color).map_err(render_err)?;
            self.fills.extend(fills.into_iter().map(|f| f.with_clip(self.clip).into()));
        }
        Ok(())
    }
    fn rule(&mut self, r: CalRect, st: WidgetPathState) -> Result<(), ToolkitError> {
        if r.w <= 0 || r.h <= 0 { return Ok(()); }
        let color = self.style.computed_for_state(st).map_err(render_err)?.color;
        let fill = crate::widget_paint::rectangle_fill(self.prect(r)?, color, self.text.services.flatten).map_err(render_err)?;
        self.fills.push(fill.with_clip(self.clip).into());
        Ok(())
    }
}

fn create_input_win(w: &WidgetState, g: GdkRectangle, ev: GdkEventMask) -> Result<GdkWindow, ToolkitError> {
    let parent = w.get_parent_window()?.ok_or_else(|| ToolkitError::new(ErrorDomain::Native, ErrorKind::NotFound, "widget native: missing window"))?;
    let be = parent.native_display();
    let created = be.worker().wait_native(be.create_child_logical(&parent, g, w.get_events().union(ev), true)).map_err(worker_err)??;
    w.register_window(created.window.clone())?;
    Ok(created.window)
}

fn bubble(ev: &WidgetEvent) -> bool { ev.widget.dispatch_event_controllers(&ev.event, crate::event_controller::PropagationPhase::Bubble) }

struct CalClass(Weak<Inner>);
impl CalClass {
    fn cal(&self) -> Option<Calendar> { self.0.upgrade().map(|inner| Calendar { inner }) }
    fn measure(&self, horiz: bool) -> WidgetAxisSize {
        let Some(c) = self.cal() else { return WidgetAxisSize { minimum: 0, natural: 0 }; };
        match c.measure_request() {
            Ok(r) => { let s = (if horiz { r.width } else { r.height }).clamp(0, i64::from(i32::MAX)) as i32; WidgetAxisSize { minimum: s, natural: s } }
            Err(e) => { c.inner.class_error.replace(Some(e)); WidgetAxisSize { minimum: -1, natural: -1 } }
        }
    }
}

impl WidgetClass for CalClass {
    fn realize(&self, w: &WidgetState) -> Result<(), ToolkitError> { w.realize_default()?; self.cal().map_or(Ok(()), |c| c.realize_windows()) }
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let first = w.map_default().await?;
            if let Some(c) = self.cal() { for win in c.main_window().into_iter().chain(c.arrow_windows()) { win.show().await?; } }
            Ok(first)
        })
    }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let mut first = None;
            if let Some(c) = self.cal() {
                c.stop_spinning();
                c.inner.hover_cell.set(None);
                for win in c.arrow_windows().into_iter().chain(c.main_window()) { first = first.or(Some(win.hide().await?)); }
            }
            Ok(first.or(w.unmap_default().await?))
        })
    }
    fn unrealize<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> {
        Box::pin(async move {
            let mut first = None;
            if let Some(c) = self.cal() {
                let mut ret = std::mem::take(&mut *c.inner.arrow_windows.borrow_mut());
                ret.extend(c.inner.main_window.take());
                c.inner.arrow_prelight.set(0);
                c.inner.hover_cell.set(None);
                for win in ret {
                    if w.owns_registered_window(&win) { w.unregister_window(&win)?; }
                    first = first.or(win.destroy().await?);
                }
            }
            Ok(first.or(w.unrealize_default().await?))
        })
    }
    fn get_request_mode(&self, _: &WidgetState) -> WidgetRequestMode { WidgetRequestMode::ConstantSize }
    fn preferred_size(&self, _: &WidgetState, axis: crate::widget_layout::WidgetLayoutAxis, _: i32) -> WidgetAxisSize { self.measure(axis == crate::widget_layout::WidgetLayoutAxis::Horizontal) }
    fn size_allocate(&self, w: &WidgetState, alloc: GdkRectangle, _: i32) -> Result<(), ToolkitError> {
        w.set_allocation(alloc)?; w.set_clip(alloc)?;
        let Some(c) = self.cal() else { return Ok(()); };
        let lay = c.allocate_layout(alloc.width.into(), alloc.height.into())
            .map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(e))))?;
        c.inner.layout.set(Some(lay));
        if w.get_realized() {
            c.configure_windows().map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Native, format!("widget class: native: {:?}", Box::new(e))))?;
        }
        Ok(())
    }
    fn draw(&self, d: &WidgetDraw) -> Result<bool, ToolkitError> {
        if let Some(c) = self.cal() {
            c.paint(d).map_err(|e| ToolkitError::message(ErrorDomain::Widget, ErrorKind::Render, format!("widget class: drawing: {:?}", Box::new(e))))?;
        }
        Ok(false)
    }
    fn button_press_event(&self, ev: &WidgetEvent) -> bool {
        self.cal().is_some_and(|c| c.button_press(&ev.event)) || (!ev.widget.is_destroyed() && bubble(ev))
    }
    fn button_release_event(&self, ev: &WidgetEvent) -> bool {
        if let Some(c) = self.cal() { if ev.event.get_button() == Some(1) { c.stop_spinning(); c.inner.drag_start.set(None); } }
        true
    }
    fn motion_notify_event(&self, ev: &WidgetEvent) -> bool { if let Some(c) = self.cal() { c.motion(&ev.event); } true }
    fn drag_data_get(&self, r: &WidgetDragDataRequest) { if let Some(c) = self.cal() { c.retain(c.drag_data_get(r)); } }
    fn drag_motion(&self, ev: &WidgetDragDestinationEvent) -> bool { if let Some(c) = self.cal() { c.retain(c.drag_motion(ev)); } true }
    fn drag_leave(&self, _: &WidgetDragLeave) {
        if let Some(c) = self.cal() { c.inner.drag_highlight.set(false); c.retain(c.widget().drag_unhighlight().map_err(Into::into)); }
    }
    fn drag_drop(&self, ev: &WidgetDragDestinationEvent) -> bool {
        self.cal().is_some_and(|c| { c.inner.status_pending.set(None); c.widget().drag_dest_find_target(&ev.context, None).is_ok_and(|t| t.is_some()) })
    }
    fn drag_data_received(&self, ev: &WidgetDragDataReceived) { if let Some(c) = self.cal() { c.retain(c.drag_data_received(ev)); } }
    fn enter_notify_event(&self, ev: &WidgetEvent) -> bool { if let Some(c) = self.cal() { c.crossing(&ev.event, true); } bubble(ev) }
    fn leave_notify_event(&self, ev: &WidgetEvent) -> bool { if let Some(c) = self.cal() { c.crossing(&ev.event, false); } bubble(ev) }
    fn scroll_event(&self, ev: &WidgetEvent) -> bool {
        self.cal().is_some_and(|c| c.scroll(&ev.event)) || (!ev.widget.is_destroyed() && bubble(ev))
    }
    fn key_press_event(&self, ev: &WidgetEvent) -> bool {
        match self.cal().and_then(|c| c.key_press(&ev.event)) {
            Some(true) => true,
            _ => !ev.widget.is_destroyed() && ev.widget.key_event_default(ev),
        }
    }
    fn focus_out_event(&self, ev: &WidgetEvent) -> bool { if let Some(c) = self.cal() { c.stop_spinning(); } let _ = ev.widget.queue_draw(); false }
    fn grab_notify(&self, _: &WidgetState, was_shadowed: bool) { if !was_shadowed { if let Some(c) = self.cal() { c.stop_spinning(); } } }
    fn state_flags_changed(&self, ch: &WidgetStateFlagsChange) {
        if !ch.widget.is_sensitive()
            && let Some(c) = self.cal()
        {
            c.stop_spinning();
            c.inner.arrow_prelight.set(0);
            c.inner.hover_cell.set(None);
        }
    }
    fn query_tooltip(&self, q: &WidgetTooltipQuery) -> Result<bool, ToolkitError> {
        self.cal().map_or_else(|| q.widget.query_tooltip_default(q), |c| c.tooltip(q))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::css::CssProvider;
    use crate::gdk_desktop::{GdkDisplay, GdkScreen};
    use crate::gdk_event::{GdkEvent, GdkEventPayload, GdkEventPoint, GdkEventType, GdkPointerEvent};
    use crate::geometry::PixelDimensions;
    use crate::scaling::ScaleFactor;
    use crate::style_context::StyleEnvironment;
    use crate::theme::{StyleEngine, Theme};
    use crate::window::OffscreenWindow;
    use crate::window_group::WindowEnvironment;

    fn render_calendar(
        cal: &Calendar,
        dims: Option<PixelDimensions>,
        scale: ScaleFactor,
        dark: bool,
    ) -> (OffscreenWindow, Arc<crate::image::ImagePixels>) {
        let env = WindowEnvironment::new();
        let display = GdkDisplay::new(":99").unwrap();
        let screen = GdkScreen::new(&display, 0, ":99.0").unwrap();
        let style_env = StyleEnvironment::new();
        let provider = CssProvider::new();
        let css = if dark {
            "calendar { background-color: #242830; color: #eceff4; border: 1px solid #454b56; border-radius: 10px; padding: 8px; }
             calendar.header { background-color: transparent; border: 0; color: #eceff4; font-weight: bold; }
             calendar.button { background-color: transparent; border: 0; border-radius: 6px; color: #eceff4; }
             calendar.button:hover { background-color: #343d4d; }
             calendar:selected { background-color: #3574e2; color: #ffffff; border-radius: 6px; }
             calendar:hover { background-color: #323b4a; color: #eceff4; border-radius: 6px; }
             calendar:indeterminate { color: #7c8494; }
             calendar:focus { outline-color: #73baff; outline-style: solid; outline-width: 2px; }
             calendar:disabled { background-color: #2a2e36; border-color: #3a404a; color: #6a7180; }"
        } else {
            "calendar { background-color: #f4f6f9; color: #1b1e25; border: 1px solid #b5bcc7; border-radius: 10px; padding: 8px; }
             calendar.header { background-color: transparent; border: 0; color: #1b1e25; font-weight: bold; }
             calendar.button { background-color: transparent; border: 0; border-radius: 6px; color: #1b1e25; }
             calendar.button:hover { background-color: #e4ebf5; }
             calendar:selected { background-color: #2b67d1; color: #ffffff; border-radius: 6px; }
             calendar:hover { background-color: #e4ebf5; color: #1b1e25; border-radius: 6px; }
             calendar:indeterminate { color: #6e7582; }
             calendar:focus { outline-color: #2b67d1; outline-style: solid; outline-width: 2px; }
             calendar:disabled { background-color: #f3f4f6; border-color: #d0d5dd; color: #9aa1ad; }"
        };
        provider.load_from_data(css, 400).unwrap();
        style_env.add_css_provider_for_screen(&screen, &provider, 400);
        cal.widget().get_style_context().unwrap().set_screen(Some(&screen), Some(&style_env));

        let offscreen = OffscreenWindow::with_environment(&env).unwrap();
        cal.widget().show_all().unwrap();
        offscreen.add_child(&OwnedWidget::new(cal.clone())).unwrap();
        offscreen.widget().show_all().unwrap();
        if let Some(d) = dims {
            offscreen.render_at_scale(scale).unwrap();
            offscreen.render_at_size(d).unwrap();
        } else {
            offscreen.render_at_scale(scale).unwrap();
        }
        let pixbuf = offscreen.get_pixbuf().unwrap().unwrap();
        (offscreen, pixbuf)
    }

    fn maybe_dump_png(name: &str, img: &crate::image::ImagePixels) {
        if let Ok(dir) = std::env::var("HEXTK_CALENDAR_DUMP_DIR") {
            let _ = std::fs::create_dir_all(&dir);
            let surf = img.surface();
            if let Ok(encoded) = crate::png::encode_png_rgba(
                surf.dimensions(),
                surf.pixels(),
                crate::color::RgbProfile::Srgb,
                crate::png::PngEncodeOptions::default(),
            ) {
                let _ = std::fs::write(std::path::Path::new(&dir).join(name), encoded.bytes());
            }
        }
    }

    #[test]
    fn calendar_grid_allocation_centers_all_42_cells_and_never_hits_header() {
        for (w, h) in [(300, 300), (317, 283), (401, 359), (24, 24)] {
            let cal = Calendar::with_date(CalendarDate { year: 2026, month: 11, day: 23 }, 0).unwrap();
            let (_win, _img) = render_calendar(
                &cal,
                Some(PixelDimensions::new(w, h).unwrap()),
                ScaleFactor::new(1, 1).unwrap(),
                false,
            );
            let lay = cal.inner.layout.get().expect("layout populated");
            if w >= 200 && h >= 200 {
                // Header & weekday names sit above the divider; 6 rows fill the remaining grid evenly with no giant gap.
                let div_y = lay.divider_y.expect("divider present");
                assert!(div_y >= lay.day_names_rect.y + lay.day_names_rect.h);
                assert!(lay.grid_rect.y - div_y <= 8, "no dead gap between divider and row 0");
                assert_eq!(lay.row_y(0), lay.grid_rect.y);
                assert_eq!(lay.row_y(6), lay.grid_rect.y + lay.grid_rect.h);

                // Header, weekday row, and divider never hit a date cell.
                assert_eq!(lay.cell_at(false, lay.header_rect.x + 10, lay.header_rect.y + 5), None);
                assert_eq!(lay.cell_at(false, lay.day_names_rect.x + 10, lay.day_names_rect.y + 5), None);
                assert_eq!(lay.cell_at(false, lay.grid_rect.x + 10, div_y), None);

                // Every single one of the 42 cell centers maps back to its exact index (LTR & RTL).
                for rtl in [false, true] {
                    for idx in 0..CALENDAR_CELLS {
                        let r = lay.day_rect(rtl, idx);
                        assert!(r.w > 0 && r.h > 0);
                        let cx = r.x + r.w / 2;
                        let cy = r.y + r.h / 2;
                        assert_eq!(lay.cell_at(rtl, cx, cy), Some(idx));
                        // Weekday center matches date column center exactly.
                        let wd = lay.weekday_rect(rtl, idx % CALENDAR_COLUMNS);
                        assert_eq!(wd.x + wd.w / 2, cx);
                    }
                }
            }
        }
    }

    #[test]
    fn calendar_dec_2026_selection_mark_today_hover_focus_and_clicks_render_visibly() {
        let cal = Calendar::with_date(CalendarDate { year: 2026, month: 11, day: 23 }, 0).unwrap();
        // Set actual local today to Dec 10, 2026 (independent of selecting day 23).
        cal.inner.today.set(CivilDate { year: 2026, month: 12, day: 10 });
        cal.mark_day(8).unwrap();

        let (win, img) = render_calendar(
            &cal,
            Some(PixelDimensions::new(300, 300).unwrap()),
            ScaleFactor::new(1, 1).unwrap(),
            false,
        );
        let lay = cal.inner.layout.get().unwrap();
        let snap = cal.snapshot();
        let idx_23 = snap.cells.iter().position(|c| c.relation == CalendarMonthRelation::Current && c.day == 23).unwrap();
        let idx_8 = snap.cells.iter().position(|c| c.relation == CalendarMonthRelation::Current && c.day == 8).unwrap();
        let idx_10 = snap.cells.iter().position(|c| c.relation == CalendarMonthRelation::Current && c.day == 10).unwrap();

        let blue_count = |rect: CalRect| -> usize {
            let mut n = 0;
            for y in rect.y.max(0)..(rect.y + rect.h).min(300) {
                for x in rect.x.max(0)..(rect.x + rect.w).min(300) {
                    if let Some(px) = img.surface().pixel(x as u32, y as u32)
                        && px.blue > 170 && px.red < 90
                    {
                        n += 1;
                    }
                }
            }
            n
        };
        let r23 = lay.day_rect(false, idx_23);
        let r8 = lay.day_rect(false, idx_8);
        let r10 = lay.day_rect(false, idx_10);
        // Day 23 has a solid blue selection badge (hundreds of blue pixels).
        assert!(blue_count(r23) > 250, "selected day 23 must show solid blue pill");
        // Day 8 (marked, unselected) has an accent dot below the bold numeral.
        assert!(blue_count(r8) >= 4, "marked day 8 must show accent indicator dot");
        // Day 10 (today, unselected) has a fine blue outline ring.
        assert!(blue_count(r10) >= 30, "today (day 10) must show fine outline ring independent of selection");

        // Clicking on day 15 selects day 15 without changing today (day 10).
        maybe_dump_png("after-states.png", &img);
        let idx_15 = snap.cells.iter().position(|c| c.relation == CalendarMonthRelation::Current && c.day == 15).unwrap();
        let r15 = lay.day_rect(false, idx_15);
        let mut press = GdkEvent::new(GdkEventType::ButtonPress);
        press.set_payload(GdkEventPayload::Button {
            pointer: GdkPointerEvent {
                time: 1,
                position: GdkEventPoint { x: (r15.x + r15.w / 2) as f64, y: (r15.y + r15.h / 2) as f64 },
                ..Default::default()
            },
            button: 1,
        }).unwrap();
        assert!(!cal.button_press(&press));
        cal.inner.drag_start.set(None);
        cal.stop_spinning();
        assert_eq!(cal.date().day, 15);
        assert_eq!(cal.inner.today.get(), CivilDate { year: 2026, month: 12, day: 10 });

        // Hover sets hover_cell on day 16 and clears cleanly on leave.
        let idx_16 = snap.cells.iter().position(|c| c.relation == CalendarMonthRelation::Current && c.day == 16).unwrap();
        let r16 = lay.day_rect(false, idx_16);
        let mut mv = GdkEvent::new(GdkEventType::MotionNotify);
        mv.set_payload(GdkEventPayload::Motion {
            pointer: GdkPointerEvent {
                time: 2,
                position: GdkEventPoint { x: (r16.x + r16.w / 2) as f64, y: (r16.y + r16.h / 2) as f64 },
                ..Default::default()
            },
            is_hint: false,
        }).unwrap();
        cal.motion(&mv);
        assert_eq!(cal.hover_cell(), Some(idx_16));

        let leave = GdkEvent::new(GdkEventType::LeaveNotify);
        cal.crossing(&leave, false);
        assert_eq!(cal.hover_cell(), None);

        // Dump clean default 300x300 (Dec 2026, day 23 selected, no marks, today outside Dec 2026) & compact & dark & weeks!
        let make_ref = || {
            let c = Calendar::with_date(CalendarDate { year: 2026, month: 11, day: 23 }, 0).unwrap();
            c.inner.today.set(CivilDate { year: 2026, month: 1, day: 1 });
            c
        };
        let (_rw1, rimg_def) = render_calendar(&make_ref(), Some(PixelDimensions::new(300, 300).unwrap()), ScaleFactor::new(2, 1).unwrap(), false);
        maybe_dump_png("after-default-2x.png", &rimg_def);
        let (_rw2, rimg_cmp) = render_calendar(&make_ref(), None, ScaleFactor::new(2, 1).unwrap(), false);
        maybe_dump_png("after-compact-2x.png", &rimg_cmp);
        let (_rw3, rimg_dark) = render_calendar(&make_ref(), Some(PixelDimensions::new(300, 300).unwrap()), ScaleFactor::new(2, 1).unwrap(), true);
        maybe_dump_png("after-dark-2x.png", &rimg_dark);

        // 2x HiDPI + Theme integration + WEEKS selected-and-marked + Feb 2024 leap year + year boundaries.
        let _engine = StyleEngine::new(Theme::dark());
        let wcal = Calendar::with_date(CalendarDate { year: 2026, month: 11, day: 23 }, 0).unwrap();
        wcal.inner.today.set(CivilDate { year: 2026, month: 1, day: 1 });
        wcal.set_display_options(CalendarDisplayOptions::from_bits(
            CalendarDisplayOptions::default().bits() | CalendarDisplayOptions::SHOW_WEEK_NUMBERS.bits(),
        ).unwrap()).unwrap();
        wcal.mark_day(8).unwrap();
        wcal.mark_day(23).unwrap();
        let (_w2, img2) = render_calendar(
            &wcal,
            Some(PixelDimensions::new(300, 300).unwrap()),
            ScaleFactor::new(2, 1).unwrap(),
            false,
        );
        maybe_dump_png("after-weeks-2x.png", &img2);
        assert_eq!((img2.surface().dimensions().width(), img2.surface().dimensions().height()), (600, 600));
        // Week-number column never hits a date cell.
        let lay_wk = wcal.inner.layout.get().unwrap();
        assert!(lay_wk.week_w > 0);
        assert_eq!(lay_wk.cell_at(false, lay_wk.week_x + lay_wk.week_w / 2, lay_wk.row_y(2) + 5), None);

        // Leap year Feb 2024 & Dec->Jan year boundary navigation.
        wcal.select_month(1, 2024).unwrap();
        assert_eq!(days_in_month(2024, 1), 29);
        wcal.select_month(11, 2026).unwrap();
        wcal.navigate(CalendarNavigation::NextMonth).unwrap();
        assert_eq!((wcal.date().year, wcal.date().month), (2027, 0));
        wcal.navigate(CalendarNavigation::PreviousMonth).unwrap();
        assert_eq!((wcal.date().year, wcal.date().month), (2026, 11));
        drop(win);
    }

    #[test]
    fn calendar_rtl_hidden_sections_disabled_focus_and_theme_css() {
        // 1. RTL with week numbers: week column is on the right and date columns mirror cleanly.
        let rtl_cal = Calendar::with_date(CalendarDate { year: 2026, month: 11, day: 23 }, 0).unwrap();
        rtl_cal.widget().set_direction(Some(WidgetLayoutDirection::RightToLeft)).unwrap();
        rtl_cal.set_display_options(CalendarDisplayOptions::from_bits(
            CalendarDisplayOptions::default().bits() | CalendarDisplayOptions::SHOW_WEEK_NUMBERS.bits(),
        ).unwrap()).unwrap();
        let (_w_rtl, _img_rtl) = render_calendar(
            &rtl_cal,
            Some(PixelDimensions::new(300, 300).unwrap()),
            ScaleFactor::new(1, 1).unwrap(),
            false,
        );
        let lay_rtl = rtl_cal.inner.layout.get().unwrap();
        assert!(lay_rtl.week_x > lay_rtl.grid_rect.x, "RTL puts week numbers on the right");
        assert!(lay_rtl.day_rect(true, 0).x > lay_rtl.day_rect(true, 6).x, "RTL mirrors columns");

        // 2. Hidden heading & hidden day names: no divider, grid fills the inner card height.
        let bare = Calendar::with_date(CalendarDate { year: 2026, month: 11, day: 23 }, 0).unwrap();
        bare.set_display_options(CalendarDisplayOptions::from_bits(0).unwrap()).unwrap();
        let (_w_bare, _img_bare) = render_calendar(
            &bare,
            Some(PixelDimensions::new(260, 220).unwrap()),
            ScaleFactor::new(1, 1).unwrap(),
            false,
        );
        let lay_bare = bare.inner.layout.get().unwrap();
        assert_eq!(lay_bare.header_rect.h, 0);
        assert_eq!(lay_bare.day_names_rect.h, 0);
        assert_eq!(lay_bare.divider_y, None);
        assert!(lay_bare.grid_rect.h >= 190);

        // 3. Disabled state renders cleanly and suppresses hover.
        let dis = Calendar::with_date(CalendarDate { year: 2026, month: 11, day: 23 }, 0).unwrap();
        dis.widget().set_sensitive(false).unwrap();
        let (_w_dis, _img_dis) = render_calendar(
            &dis,
            Some(PixelDimensions::new(300, 300).unwrap()),
            ScaleFactor::new(1, 1).unwrap(),
            false,
        );
        assert_eq!(dis.hover_cell(), None);

        // 4. Native HexTk Theme CSS provides full calendar semantic rules for both light and dark themes.
        for theme in [Theme::light(), Theme::dark()] {
            let css = theme.to_css();
            assert!(css.contains("calendar, .calendar {"), "theme CSS defines calendar card");
            assert!(css.contains("calendar:selected,"), "theme CSS defines selected badge");
            assert!(css.contains("calendar:hover {"), "theme CSS defines hover tint");
            assert!(css.contains("calendar:indeterminate {"), "theme CSS defines adjacent-month muted color");
            assert!(css.contains("calendar:focus {"), "theme CSS defines focus ring");
            assert!(css.contains("calendar:disabled {"), "theme CSS defines disabled state");
        }
    }
}

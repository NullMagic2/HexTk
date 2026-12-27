//! Tree view column headers, packed renderers, model attributes, and cell geometry.

use crate::alignment::Alignment;
use crate::box_layout::BoxOrientation;
use crate::cell_area::{CellArea, CellAreaContext};
use crate::cell_renderer::{CellAttribute, CellLayout, CellPaint, CellRenderContext, CellRenderer, CellRendererFlags};
use crate::column_store::{ColumnIter, ColumnModel, ColumnSortColumn};
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::gdk_event::{GDK_BUTTON_PRIMARY, GdkEventMask, GdkEventType};
use crate::geometry::{GdkRectangle, PixelRect};
use crate::icon_set::IconSize;
use crate::image::{Image, ImageError, ImageIcon, ImageIconProvider, ImageIconRequest, ImagePixels};
use crate::layout::{MAX_PIXEL_COUNT, RequestedSize};
use crate::scaling::ScaleFactor;
use crate::settings::{SettingValue, Settings};
use crate::signal::{HandlerId, Signal};
use crate::svg::SvgDocument;
use crate::tree_model_sort::TreeSortOrder;
use crate::tree_view::{TreeView, WeakTreeView};
use crate::widget::{Button, Label, WeakWidgetState, WidgetEvent};
use crate::widget_box::{WidgetBox, WidgetBoxChildId};
use crate::widget_layout::WidgetLayoutDirection;
use crate::widget_object::OwnedWidget;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

const UNSET_COLUMN_SIZE: i32 = -1;
const SORT_ARROW_SETTING: &str = "gtk-alternative-sort-arrows";
const HEADER_CENTER: f32 = 0.5;
const HEADER_CONTENT_SPACING: i16 = 6;
const SORT_ICON_CACHE_MAX: usize = 32;

struct TreeSortIconProvider {
    owner: WeakWidgetState,
    cache: RefCell<HashMap<(bool, u32, [u8; 4]), Arc<ImagePixels>>>,
}

impl TreeSortIconProvider {
    fn new(owner: WeakWidgetState) -> Self {
        Self { owner, cache: RefCell::new(HashMap::new()) }
    }

    fn resolve_fallback(&self, request: &ImageIconRequest, scale: ScaleFactor) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        let ImageIcon::Name(name) = &request.icon else { return Ok(None); };
        let up = match name.as_ref() {
            "pan-up-symbolic" => true,
            "pan-down-symbolic" => false,
            _ => return Ok(None),
        };
        let logical = i64::from(request.width.min(request.height).max(12));
        let px = (scale.snap_edge(logical).unwrap_or(logical).max(12) as u32).clamp(12, 64);
        let rgba = request
            .symbolic
            .as_ref()
            .map(|s| {
                let p = s.foreground.convert(crate::color::RgbProfile::Srgb).color.to_pixel();
                [p.red, p.green, p.blue, p.alpha]
            })
            .unwrap_or([0x4a, 0x55, 0x68, 0xff]);
        let key = (up, px, rgba);
        if let Some(hit) = self.cache.borrow().get(&key) {
            return Ok(Some(hit.clone()));
        }
        let hex = format!("#{:02x}{:02x}{:02x}", rgba[0], rgba[1], rgba[2]);
        let alpha = format!("{:.3}", f64::from(rgba[3]) / 255.0);
        let d = if up { "M3.5 11.5L8 6.5L12.5 11.5Z" } else { "M3.5 5.5L8 10.5L12.5 5.5Z" };
        let svg = format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 16 16\"><path d=\"{d}\" fill=\"{hex}\" fill-opacity=\"{alpha}\"/></svg>"
        );
        let doc = SvgDocument::parse(svg.as_bytes()).map_err(|e| {
            ToolkitError::message(ErrorDomain::Render, ErrorKind::Render, format!("sort icon svg: {e}"))
        })?;
        let rendered = Arc::new(doc.render(px, px, None).map_err(|e| {
            ToolkitError::message(ErrorDomain::Render, ErrorKind::Render, format!("sort icon render: {e}"))
        })?);
        let mut cache = self.cache.borrow_mut();
        if cache.len() >= SORT_ICON_CACHE_MAX { cache.clear(); }
        cache.insert(key, rendered.clone());
        Ok(Some(rendered))
    }
}

impl ImageIconProvider for TreeSortIconProvider {
    fn load(&self, request: &ImageIconRequest) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        self.load_for_scale(request, ScaleFactor::default())
    }

    fn load_for_scale(
        &self,
        request: &ImageIconRequest,
        scale: ScaleFactor,
    ) -> Result<Option<Arc<ImagePixels>>, ImageError> {
        if let Some(window) = self.owner.upgrade().and_then(|w| w.containing_window().ok().flatten()) {
            let theme = window.environment().icon_theme();
            if let Ok(Some(pixels)) = theme.load_for_scale(request, scale) {
                return Ok(Some(pixels));
            }
        }
        self.resolve_fallback(request, scale)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TreeColumnSizing { GrowOnly, Autosize, Fixed }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TreeColumnProperty {
    Alignment, Clickable, Expand, FixedWidth, MaxWidth, MinWidth, Reorderable, Resizable,
    Sizing, SortColumnId, SortIndicator, SortOrder, Spacing, Title, Visible, Widget, Width, XOffset, CellArea,
}

#[derive(Clone)]
struct ColumnState {
    alignment: f32, clickable: bool, expand: bool, fixed_width: i32, min_width: i32, max_width: i32,
    reorderable: bool, resizable: bool, sizing: TreeColumnSizing, sort_column_id: i32,
    sort_indicator: bool, sort_order: TreeSortOrder, spacing: i32, title: Option<String>,
    visible: bool, width: i32, x_offset: i32,
}

impl Default for ColumnState {
    fn default() -> Self {
        Self {
            alignment: 0.0, clickable: false, expand: false, fixed_width: UNSET_COLUMN_SIZE,
            min_width: UNSET_COLUMN_SIZE, max_width: UNSET_COLUMN_SIZE, reorderable: false,
            resizable: false, sizing: TreeColumnSizing::GrowOnly, sort_column_id: UNSET_COLUMN_SIZE,
            sort_indicator: false, sort_order: TreeSortOrder::Ascending, spacing: 0, title: None,
            visible: true, width: 0, x_offset: 0,
        }
    }
}

fn col_err(kind: ErrorKind, detail: &'static str) -> ToolkitError { ToolkitError::new(ErrorDomain::Model, kind, detail) }
fn invalid_val() -> ToolkitError { col_err(ErrorKind::InvalidArgument, "invalid tree column value") }
fn header_error(error: impl fmt::Debug) -> ToolkitError { ToolkitError::from_debug(ErrorDomain::Model, ErrorKind::InvalidArgument, error) }
fn check_size(size: i32) -> Result<(), ToolkitError> { if size < UNSET_COLUMN_SIZE { Err(invalid_val()) } else { Ok(()) } }

#[derive(Clone)]
pub struct TreeColumnGeometry {
    pub area: PixelRect,
    pub direction: WidgetLayoutDirection,
    background: PixelRect,
    render_context: CellRenderContext,
}

pub struct TreeColumnMeasurement { pub width: RequestedSize, pub height: RequestedSize }

struct SortBinding { model: ColumnModel, handler: Option<HandlerId> }
impl Drop for SortBinding {
    fn drop(&mut self) { if let Some(h) = self.handler { self.model.disconnect_sort_column_changed(h); } }
}

struct SettingsBinding { settings: Settings, handler: HandlerId }
impl Drop for SettingsBinding { fn drop(&mut self) { self.settings.disconnect(self.handler); } }

struct ViewSettingsBinding { view: WeakTreeView, handler: HandlerId }
impl Drop for ViewSettingsBinding {
    fn drop(&mut self) { if let Some(v) = self.view.upgrade() { v.widget().disconnect_settings_changed(self.handler); } }
}

#[doc(hidden)]
pub struct ColumnInner {
    state: RefCell<ColumnState>,
    layout: CellLayout,
    area: CellArea,
    area_context: CellAreaContext,
    custom_header: RefCell<Option<OwnedWidget>>,
    alignment: Alignment,
    content: WidgetBox,
    arrow: Image,
    arrow_admission: WidgetBoxChildId,
    header: WidgetBox,
    button: Button,
    settings_binding: RefCell<Option<SettingsBinding>>,
    view_settings_binding: RefCell<Option<ViewSettingsBinding>>,
    header_failure: RefCell<Option<ToolkitError>>,
    event_handler: Cell<Option<HandlerId>>,
    button_handler: Cell<Option<HandlerId>>,
    view: RefCell<Option<WeakTreeView>>,
    clicked: Signal<TreeViewColumn>,
    changed: Signal<TreeColumnProperty>,
    sort_binding: RefCell<Option<SortBinding>>,
    sorting_handler: Cell<Option<HandlerId>>,
    geometry: RefCell<Option<TreeColumnGeometry>>,
}

impl Drop for ColumnInner {
    fn drop(&mut self) {
        if let Some(h) = self.event_handler.take() { self.button.widget().disconnect_event(h); }
        if let Some(h) = self.button_handler.take() { self.button.disconnect_clicked(h); }
    }
}

#[derive(Clone)]
pub struct TreeViewColumn(Rc<ColumnInner>);

crate::impl_rc_handle!(TreeViewColumn => ColumnInner);
pub type WeakTreeViewColumn = crate::handle::WeakHandle<TreeViewColumn>;

macro_rules! col_getters {
    ($($name:ident -> $ty:ty : $field:ident),* $(,)?) => {
        $(pub fn $name(&self) -> $ty { self.0.state.borrow().$field })*
    };
}

macro_rules! col_setters {
    ($($name:ident($ty:ty) => $prop:ident : $field:ident),* $(,)?) => {
        $(pub fn $name(&self, value: $ty) { self.set_field(TreeColumnProperty::$prop, value, |s| &mut s.$field); })*
    };
}

impl TreeViewColumn {
    pub fn new() -> Result<Self, ToolkitError> {
        let area = crate::cell_area::CellAreaBox::new().map_err(header_error)?.area();
        Self::new_with_cell_area(&area)
    }

    pub fn new_with_area(layout: CellLayout) -> Result<Self, ToolkitError> {
        let area = match layout.get_area() {
            Some(area) if !area.layout().shares_layout_with(&layout) => return Err(invalid_val()),
            Some(area) => area,
            None => crate::cell_area::CellAreaBox::with_layout(layout).map_err(header_error)?.area(),
        };
        Self::new_with_cell_area(&area)
    }

    fn new_with_cell_area(area: &CellArea) -> Result<Self, ToolkitError> {
        let area_context = area.create_context();
        let button = Button::new_empty();
        let caption = Label::new("");
        caption.widget().set_visible(true)?;
        let alignment = Alignment::new(0.0, HEADER_CENTER, 0.0, 0.0)?;
        alignment.set_child(Some(OwnedWidget::new(caption)))?;
        alignment.widget().set_visible(true)?;
        let content = WidgetBox::new(BoxOrientation::Horizontal, HEADER_CONTENT_SPACING);
        content.widget().set_visible(true)?;
        content.pack_start(OwnedWidget::new(alignment.clone()), true, true, 0)?;
        let arrow = Image::new();
        let _ = arrow.set_icon_provider(Some(Rc::new(TreeSortIconProvider::new(arrow.widget().downgrade()))));
        let arrow_admission = content.pack_start(OwnedWidget::new(arrow.clone()), false, false, 0)?;
        button.set_child(Some(&OwnedWidget::new(content.clone())))?;
        let bw = button.widget();
        if let Ok(sc) = bw.get_style_context() {
            let _ = sc.add_class("treeview-header");
        }
        bw.set_events(bw.get_events().union(GdkEventMask::POINTER_MOTION))?;
        bw.set_visible(true)?;
        bw.set_focus_on_click(false)?;
        bw.set_can_focus(false)?;
        let header = WidgetBox::new(BoxOrientation::Horizontal, 0);
        header.widget().set_visible(true)?;
        header.pack_start(OwnedWidget::new(button.clone()), true, true, 0)?;
        let column = Self(Rc::new(ColumnInner {
            state: RefCell::new(ColumnState::default()), layout: area.layout(), area: area.clone(),
            area_context, custom_header: RefCell::new(None), alignment, content, arrow, arrow_admission,
            header, button, settings_binding: RefCell::new(None), view_settings_binding: RefCell::new(None),
            header_failure: RefCell::new(None), event_handler: Cell::new(None), button_handler: Cell::new(None),
            view: RefCell::new(None), clicked: Signal::new(), changed: Signal::new(),
            sort_binding: RefCell::new(None), sorting_handler: Cell::new(None), geometry: RefCell::new(None),
        }));
        let weak = column.downgrade();
        let eh = column.0.button.widget().connect_event(move |ev| weak.upgrade().is_some_and(|c| c.header_event(ev)))?;
        column.0.event_handler.set(Some(eh));
        let weak = column.downgrade();
        let bh = column.0.button.connect_clicked(move |_| if let Some(c) = weak.upgrade() { c.0.clicked.emit(&c); })?;
        column.0.button_handler.set(Some(bh));
        Ok(column)
    }

    pub fn new_with_attributes(title: &str, renderer: &CellRenderer, attributes: &[(&str, usize)]) -> Result<Self, ToolkitError> {
        let column = Self::new()?;
        column.set_title(title)?;
        column.pack_start(renderer, true)?;
        column.set_attributes(renderer, attributes)?;
        Ok(column)
    }

    pub fn downgrade(&self) -> WeakTreeViewColumn { crate::handle::RcHandle::downgrade(self) }
    pub fn layout(&self) -> CellLayout { self.0.layout.clone() }
    pub fn get_cell_area(&self) -> CellArea { self.0.area.clone() }
    pub fn header(&self) -> WidgetBox { self.0.header.clone() }
    pub fn get_tree_view(&self) -> Option<TreeView> { self.0.view.borrow().as_ref()?.upgrade() }
    pub fn get_button(&self) -> Button { self.0.button.clone() }
    pub fn get_widget(&self) -> Option<OwnedWidget> { self.0.custom_header.borrow().clone() }
    pub fn get_title(&self) -> String { self.0.state.borrow().title.clone().unwrap_or_default() }

    col_getters! {
        get_alignment -> f32 : alignment,
        get_clickable -> bool : clickable,
        get_expand -> bool : expand,
        get_fixed_width -> i32 : fixed_width,
        get_min_width -> i32 : min_width,
        get_max_width -> i32 : max_width,
        get_reorderable -> bool : reorderable,
        get_resizable -> bool : resizable,
        get_sizing -> TreeColumnSizing : sizing,
        get_sort_column_id -> i32 : sort_column_id,
        get_sort_indicator -> bool : sort_indicator,
        get_sort_order -> TreeSortOrder : sort_order,
        get_spacing -> i32 : spacing,
        get_visible -> bool : visible,
        get_width -> i32 : width,
        get_x_offset -> i32 : x_offset,
    }

    col_setters! {
        set_visible(bool) => Visible : visible,
        set_clickable(bool) => Clickable : clickable,
        set_expand(bool) => Expand : expand,
        set_reorderable(bool) => Reorderable : reorderable,
        set_sort_order(TreeSortOrder) => SortOrder : sort_order,
        set_sort_indicator(bool) => SortIndicator : sort_indicator,
    }

    crate::signal_methods! {
        pub connect connect_changed(&TreeColumnProperty) => [0.changed];
        pub disconnect disconnect_changed => [0.changed];
        pub connect connect_clicked(&TreeViewColumn) => [0.clicked];
        pub disconnect disconnect_clicked => [0.clicked];
    }

    pub(crate) fn bind_tree_view(&self, view: Option<&TreeView>) {
        *self.0.view.borrow_mut() = view.map(TreeView::downgrade);
        drop((self.0.view_settings_binding.take(), self.0.settings_binding.take()));
        let res = (|| {
            if let Some(view) = view {
                let weak = self.downgrade();
                let handler = view.widget().connect_settings_changed(move |_| {
                    if let Some(c) = weak.upgrade() { let r = c.bind_header_settings(); c.retain_err(r); }
                })?;
                *self.0.view_settings_binding.borrow_mut() = Some(ViewSettingsBinding { view: view.downgrade(), handler });
            }
            self.bind_header_settings()
        })();
        self.retain_err(res);
    }

    fn retain_err(&self, result: Result<(), ToolkitError>) {
        if let Err(e) = result { *self.0.header_failure.borrow_mut() = Some(e); }
    }

    fn bind_header_settings(&self) -> Result<(), ToolkitError> {
        let settings = match self.get_tree_view() { Some(v) => v.widget().bound_settings()?, None => None };
        let binding = settings.map(|settings| {
            let weak = self.downgrade();
            let handler = settings.connect_changed(move |ev| {
                if ev.name == SORT_ARROW_SETTING { if let Some(c) = weak.upgrade() { c.refresh(); } }
            });
            SettingsBinding { settings, handler }
        });
        drop(self.0.settings_binding.replace(binding));
        self.refresh_header()
    }

    fn header_event(&self, event: &WidgetEvent) -> bool {
        if !event.widget.shares_state_with(&self.0.button.widget()) { return false; }
        let kind = event.event.get_event_type();
        if kind == GdkEventType::ButtonPress && self.get_reorderable() && event.event.get_button() == Some(GDK_BUTTON_PRIMARY) {
            if let Err(e) = event.widget.grab_focus() { self.retain_err(Err(e.into())); return true; }
        }
        !self.get_clickable() && matches!(
            kind,
            GdkEventType::ButtonPress | GdkEventType::DoubleButtonPress | GdkEventType::TripleButtonPress
                | GdkEventType::MotionNotify | GdkEventType::ButtonRelease | GdkEventType::EnterNotify | GdkEventType::LeaveNotify
        )
    }

    fn update(&self, edit: impl FnOnce(&mut ColumnState) -> Vec<TreeColumnProperty>) {
        let props = edit(&mut self.0.state.borrow_mut());
        if props.is_empty() { return; }
        self.0.geometry.take();
        self.refresh();
        for p in props { self.0.changed.emit(&p); }
    }

    fn set_field<T: PartialEq>(&self, prop: TreeColumnProperty, val: T, field: impl FnOnce(&mut ColumnState) -> &mut T) {
        self.update(|s| {
            let slot = field(s);
            if *slot == val { return Vec::new(); }
            *slot = val;
            vec![prop]
        });
    }

    fn refresh(&self) { let r = self.refresh_header(); self.retain_err(r); }

    fn refresh_header(&self) -> Result<(), ToolkitError> {
        let state = self.0.state.borrow().clone();
        let view = self.get_tree_view();
        let reserved = view.as_ref().is_some_and(|v| v.get_model().is_some()) && state.sort_column_id >= 0;
        let setting = match (&view, self.0.settings_binding.borrow().as_ref()) {
            (Some(_), Some(b)) => Some(b.settings.get(SORT_ARROW_SETTING)?),
            _ => None,
        };
        let alternative = match setting {
            Some(SettingValue::Boolean(v)) => v,
            None => false,
            Some(_) => return Err(invalid_val()),
        };
        self.0.alignment.set(state.alignment, HEADER_CENTER, 0.0, 0.0);
        let custom = self.get_widget();
        let current = self.0.alignment.child();
        match &custom {
            Some(c) if !current.as_ref().is_some_and(|cur| cur.widget_state().shares_state_with(&c.widget_state())) => {
                self.0.alignment.set_child(Some(c.clone()))?;
            }
            None if current.is_none() => {
                let caption = Label::new("");
                caption.widget().set_visible(true)?;
                self.0.alignment.set_child(Some(OwnedWidget::new(caption)))?;
            }
            _ => {}
        }
        if custom.is_none() {
            let err = || col_err(ErrorKind::InvalidArgument, "invalid tree column header");
            let child = self.0.alignment.child().ok_or_else(err)?;
            let owner = if child.downcast_ref::<Label>().is_some() { Some(child) } else { child.widget_state().capture_typed_owned_body::<Label>()? };
            let label = owner.as_ref().and_then(|o| o.downcast_ref::<Label>()).ok_or_else(err)?;
            label.set_text_with_mnemonic(state.title.unwrap_or_default())?;
        }
        let icon_name = if (state.sort_order == TreeSortOrder::Ascending) == alternative { "pan-up-symbolic" } else { "pan-down-symbolic" };
        self.0.arrow.clear()?;
        let icon = self.0.arrow.set_from_icon_name(Some(icon_name), IconSize::BUTTON).map(drop).map_err(ToolkitError::from);
        self.0.content.reorder_child(self.0.arrow_admission, if state.alignment <= HEADER_CENTER { 1 } else { 0 })?;
        self.0.arrow.widget().set_visible(state.sort_indicator || reserved)?;
        self.0.arrow.widget().set_opacity(if state.sort_indicator { 1.0 } else { 0.0 });
        let focusable = state.clickable || state.reorderable;
        self.0.button.widget().set_can_focus(focusable)?;
        if !focusable && self.0.button.widget().has_focus() {
            if let Some(win) = view.as_ref().and_then(|v| v.widget().containing_window().ok().flatten()) {
                win.set_focus(None)?;
            }
        }
        self.0.header.widget().set_visible(state.visible)?;
        self.0.button.widget().set_visible(state.visible)?;
        icon
    }

    pub fn set_alignment(&self, alignment: f32) -> Result<(), ToolkitError> {
        if !alignment.is_finite() { return Err(invalid_val()); }
        self.set_field(TreeColumnProperty::Alignment, alignment.clamp(0.0, 1.0), |s| &mut s.alignment);
        Ok(())
    }

    pub fn set_title(&self, title: &str) -> Result<(), ToolkitError> {
        if title.contains('\0') { return Err(invalid_val()); }
        self.update(|s| { s.title = Some(title.to_owned()); vec![TreeColumnProperty::Title] });
        Ok(())
    }

    pub fn set_resizable(&self, value: bool) {
        self.update(|s| {
            if s.resizable == value { return Vec::new(); }
            let mut props = Vec::new();
            s.resizable = value;
            if value && s.sizing == TreeColumnSizing::Autosize {
                s.sizing = TreeColumnSizing::GrowOnly;
                props.push(TreeColumnProperty::Sizing);
            }
            props.push(TreeColumnProperty::Resizable);
            props
        });
    }

    pub fn set_sizing(&self, value: TreeColumnSizing) -> Result<(), ToolkitError> {
        self.update(|s| {
            if s.sizing == value { return Vec::new(); }
            let mut props = Vec::new();
            if value == TreeColumnSizing::Autosize && s.resizable {
                s.resizable = false;
                props.push(TreeColumnProperty::Resizable);
            }
            s.sizing = value;
            props.push(TreeColumnProperty::Sizing);
            props
        });
        Ok(())
    }

    pub fn set_fixed_width(&self, width: i32) -> Result<(), ToolkitError> {
        check_size(width)?;
        self.set_field(TreeColumnProperty::FixedWidth, width, |s| &mut s.fixed_width);
        Ok(())
    }

    pub fn set_min_width(&self, width: i32) -> Result<(), ToolkitError> {
        check_size(width)?;
        self.update(|s| {
            if s.min_width == width { return Vec::new(); }
            let mut props = vec![TreeColumnProperty::MinWidth];
            s.min_width = width;
            if s.max_width != UNSET_COLUMN_SIZE && s.max_width < width { s.max_width = width; props.push(TreeColumnProperty::MaxWidth); }
            props
        });
        Ok(())
    }

    pub fn set_max_width(&self, width: i32) -> Result<(), ToolkitError> {
        check_size(width)?;
        self.update(|s| {
            if s.max_width == width { return Vec::new(); }
            let mut props = vec![TreeColumnProperty::MaxWidth];
            s.max_width = width;
            if width != UNSET_COLUMN_SIZE && width < s.min_width { s.min_width = width; props.push(TreeColumnProperty::MinWidth); }
            props
        });
        Ok(())
    }

    pub fn set_spacing(&self, spacing: i32) -> Result<(), ToolkitError> {
        if spacing < 0 { return Err(invalid_val()); }
        self.set_field(TreeColumnProperty::Spacing, spacing, |s| &mut s.spacing);
        Ok(())
    }

    pub fn set_widget(&self, widget: Option<&OwnedWidget>) {
        self.0.geometry.take();
        drop(self.0.custom_header.replace(widget.cloned()));
        self.refresh();
        self.0.changed.emit(&TreeColumnProperty::Widget);
    }

    pub fn allocate_header_child(&self, allocation: GdkRectangle, baseline: i32) -> Result<(), ToolkitError> {
        let inner = self
            .0
            .button
            .widget()
            .get_style_context()
            .ok()
            .and_then(|sc| sc.capture().ok())
            .and_then(|cap| crate::css_paint::css_gadget_content(cap.computed(), allocation).ok())
            .unwrap_or(allocation);
        self.0.button.allocate_child(inner, baseline).map_err(header_error)
    }

    pub fn queue_resize(&self) -> Result<(), ToolkitError> {
        let Some(view) = self.get_tree_view() else { return Ok(()); };
        self.mark_cell_sizes_dirty()?;
        view.invalidate_column_layout(self).map_err(header_error)
    }

    pub(crate) fn mark_cell_sizes_dirty(&self) -> Result<(), ToolkitError> {
        self.0.state.borrow_mut().width = 0;
        self.0.geometry.take();
        self.0.area_context.reset();
        Ok(())
    }

    pub fn pack_start(&self, renderer: &CellRenderer, expand: bool) -> Result<(), ToolkitError> {
        self.0.layout.pack_start(renderer, expand)?;
        self.queue_resize()
    }

    pub fn pack_end(&self, renderer: &CellRenderer, expand: bool) -> Result<(), ToolkitError> {
        self.0.layout.pack_end(renderer, expand)?;
        self.queue_resize()
    }

    pub fn clear(&self) -> Result<(), ToolkitError> { self.0.layout.clear()?; self.queue_resize() }

    pub fn add_attribute(&self, renderer: &CellRenderer, attribute: &str, column: usize) -> Result<(), ToolkitError> {
        self.0.layout.add_attribute(renderer, attribute, column)?; Ok(())
    }

    pub fn clear_attributes(&self, renderer: &CellRenderer) -> Result<(), ToolkitError> {
        self.0.layout.clear_attributes(renderer)?; Ok(())
    }

    pub fn set_attributes(&self, renderer: &CellRenderer, attributes: &[(&str, usize)]) -> Result<(), ToolkitError> {
        let attrs: Vec<_> = attributes.iter().map(|&(p, column)| CellAttribute { property: p.to_owned(), column }).collect();
        self.0.layout.set_attributes(renderer, &attrs)?;
        Ok(())
    }

    pub fn set_cell_data_func(&self, renderer: &CellRenderer, cb: Option<Rc<dyn Fn(&CellLayout, &CellRenderer, &ColumnModel, &ColumnIter)>>) -> Result<(), ToolkitError> {
        self.0.layout.set_cell_data_func(renderer, cb)?; Ok(())
    }

    pub fn cell_set_cell_data(&self, model: &ColumnModel, iter: &ColumnIter, is_expander: bool, expanded: bool) -> Result<(), ToolkitError> {
        self.0.area.apply_attributes(model, iter, is_expander, expanded).map_err(header_error)
    }

    fn owns_renderer(&self, renderer: &CellRenderer) -> bool {
        self.0.layout.get_cells().iter().any(|c| c.id() == renderer.id())
    }

    pub fn focus_cell(&self, renderer: &CellRenderer) -> Result<(), ToolkitError> {
        if !self.owns_renderer(renderer) { return Err(col_err(ErrorKind::ForeignChild, "foreign tree column cell")); }
        self.0.area.set_focus_cell(Some(renderer));
        Ok(())
    }

    fn sort_model(&self) -> Option<ColumnModel> { self.0.sort_binding.borrow().as_ref().map(|b| b.model.clone()) }

    pub fn set_sort_column_id(&self, id: i32) -> Result<(), ToolkitError> {
        if id < UNSET_COLUMN_SIZE { return Err(invalid_val()); }
        if self.get_sort_column_id() == id { return Ok(()); }
        self.0.state.borrow_mut().sort_column_id = id;
        self.0.geometry.take();
        let model = self.sort_model();
        if id == UNSET_COLUMN_SIZE {
            if let Some(h) = self.0.sorting_handler.take() { self.0.clicked.disconnect(h); }
            let r = self.bind_sort_model(model.as_ref()); self.retain_err(r);
            self.set_sort_order(TreeSortOrder::Ascending);
            self.set_sort_indicator(false);
            self.set_clickable(false);
        } else {
            self.set_clickable(true);
            if self.0.sorting_handler.get().is_none() {
                let weak = self.downgrade();
                self.0.sorting_handler.set(Some(self.0.clicked.connect(move |_| if let Some(c) = weak.upgrade() { c.sort_clicked(); })));
            }
            let r = self.bind_sort_model(model.as_ref()); self.retain_err(r);
        }
        self.refresh();
        self.0.changed.emit(&TreeColumnProperty::SortColumnId);
        Ok(())
    }

    pub fn bind_sort_model(&self, model: Option<&ColumnModel>) -> Result<(), ToolkitError> {
        let interest = self.get_sort_column_id() >= 0;
        let (same, prev) = {
            let b = self.0.sort_binding.borrow();
            let same = match (b.as_ref(), model) {
                (Some(b), Some(m)) => b.model.same_model(m) && b.handler.is_some() == interest,
                (None, None) => true,
                _ => false,
            };
            (same, b.as_ref().map(|b| b.model.clone()))
        };
        if same {
            if interest && model.is_some() { self.update_sort_indicator(); }
            return Ok(());
        }
        let changed = prev.is_some_and(|p| model.is_none_or(|m| !p.same_model(m)));
        drop(self.0.sort_binding.take());
        if let Some(m) = model {
            let handler = interest.then(|| {
                let weak = self.downgrade();
                m.connect_sort_column_changed(move |_| if let Some(c) = weak.upgrade() { c.update_sort_indicator(); })
            });
            *self.0.sort_binding.borrow_mut() = Some(SortBinding { model: m.clone(), handler });
        }
        if interest && model.is_some() { self.update_sort_indicator(); }
        else if changed { self.set_sort_indicator(false); }
        Ok(())
    }

    fn update_sort_indicator(&self) {
        let id = self.get_sort_column_id();
        let Some(model) = self.sort_model().filter(|_| id >= 0) else { return; };
        let sel = model.get_sort_column_id();
        let active = sel.column == ColumnSortColumn::Column(id as usize);
        self.set_sort_indicator(active);
        if active { self.set_sort_order(sel.order); }
    }

    fn sort_clicked(&self) {
        let id = self.get_sort_column_id();
        let Some(model) = self.sort_model().filter(|m| id >= 0 && m.is_sortable()) else { return; };
        let own = ColumnSortColumn::Column(id as usize);
        let sel = model.get_sort_column_id();
        let (col, ord) = match sel.order {
            _ if sel.column != own => (own, TreeSortOrder::Ascending),
            TreeSortOrder::Ascending => (own, TreeSortOrder::Descending),
            TreeSortOrder::Descending if model.has_default_sort_func() => (ColumnSortColumn::Default, TreeSortOrder::Ascending),
            TreeSortOrder::Descending => (own, TreeSortOrder::Ascending),
        };
        if let Err(e) = model.set_sort_column_id(col, ord) { self.retain_err(Err(e.into())); }
    }

    pub fn clicked(&self) -> Result<(), ToolkitError> {
        if self.get_visible() && self.get_clickable() { self.0.button.clicked()?; }
        Ok(())
    }

    fn sized_area(&self) -> &CellArea { self.0.area.set_spacing(self.get_spacing()); &self.0.area }

    pub fn measure(&self, context: &CellRenderContext) -> Result<TreeColumnMeasurement, ToolkitError> {
        let (area, sizes) = (self.sized_area(), &self.0.area_context);
        let row = area.get_preferred_width(sizes, context).map_err(header_error)?;
        let (cmin, cnat) = sizes.get_preferred_width();
        let widest = |acc: i32, cur: u32| u32::try_from(acc).unwrap_or(0).max(cur);
        let (wmin, wnat) = (widest(cmin, row.minimum), widest(cnat, row.natural));
        let hmin = area.get_preferred_height_for_width(sizes, context, wmin).map_err(header_error)?;
        let hnat = area.get_preferred_height_for_width(sizes, context, wnat).map_err(header_error)?;
        let sz = |lo, hi| RequestedSize::new(lo, hi).map_err(|_| invalid_val());
        Ok(TreeColumnMeasurement { width: sz(wmin, wnat)?, height: sz(hmin.minimum, hnat.natural.max(hmin.minimum))? })
    }

    fn store_extent(&self, offset: i32, width: i32) {
        let changed = {
            let mut s = self.0.state.borrow_mut();
            let c = s.width != width || s.x_offset != offset;
            s.width = width; s.x_offset = offset; c
        };
        if changed {
            self.0.changed.emit(&TreeColumnProperty::XOffset);
            self.0.changed.emit(&TreeColumnProperty::Width);
        }
    }

    pub(crate) fn set_view_allocation(&self, offset: i64, width: u32) -> Result<(), ToolkitError> {
        let (offset, width) = (i32::try_from(offset).map_err(|_| invalid_val())?, i32::try_from(width).map_err(|_| invalid_val())?);
        if self.get_width() != width || self.get_x_offset() != offset {
            self.0.geometry.take();
            self.store_extent(offset, width);
        }
        Ok(())
    }

    pub(crate) fn prepare_measurement_pass(&self) -> Result<(), ToolkitError> {
        if self.get_sizing() == TreeColumnSizing::Autosize {
            self.0.area_context.reset();
            self.0.geometry.take();
        }
        Ok(())
    }

    pub fn requested_width(&self, context: &CellRenderContext) -> Result<RequestedSize, ToolkitError> {
        self.requested_width_padded(context, 0)
    }

    pub(crate) fn requested_width_padded(&self, context: &CellRenderContext, padding: u32) -> Result<RequestedSize, ToolkitError> {
        let cells = self.measure(context)?.width;
        let mut measured = RequestedSize::new(cells.minimum().saturating_add(padding), cells.natural().saturating_add(padding)).map_err(|_| invalid_val())?;
        let state = self.0.state.borrow().clone();
        if state.fixed_width < 0 && self.get_tree_view().is_some_and(|v| v.get_headers_visible()) {
            let h = self.0.button.widget();
            h.ensure_computed_style().map_err(header_error)?;
            let req = h.get_preferred_width().map_err(header_error)?;
            let min = u32::try_from(req.minimum).map_err(|_| invalid_val())?;
            let nat = u32::try_from(req.natural).map_err(|_| invalid_val())?;
            measured = RequestedSize::new(measured.minimum().max(min), measured.natural().max(nat)).map_err(|_| invalid_val())?;
        }
        let lower = state.min_width.max(0) as u32;
        let upper = if state.max_width < 0 { MAX_PIXEL_COUNT } else { state.max_width as u32 };
        let (min, nat) = if state.fixed_width >= 0 {
            let w = (state.fixed_width as u32).clamp(lower, upper); (w, w)
        } else { (measured.minimum().clamp(lower, upper), measured.natural().clamp(lower, upper)) };
        RequestedSize::new(min, nat).map_err(|_| invalid_val())
    }

    pub fn allocate(&self, context: &CellRenderContext, bounds: PixelRect) -> Result<TreeColumnGeometry, ToolkitError> {
        let geometry = self.allocate_cells(context, bounds, bounds)?;
        self.store_extent(i32::try_from(bounds.x()).map_err(|_| invalid_val())?, bounds.width() as i32);
        Ok(geometry)
    }

    pub(crate) fn allocate_cells(&self, context: &CellRenderContext, bounds: PixelRect, background: PixelRect) -> Result<TreeColumnGeometry, ToolkitError> {
        if bounds.width() > MAX_PIXEL_COUNT || bounds.height() > MAX_PIXEL_COUNT { return Err(invalid_val()); }
        let (area, sizes) = (self.sized_area(), &self.0.area_context);
        self.0.geometry.take();
        area.get_preferred_width(sizes, context).map_err(header_error)?;
        area.get_preferred_height_for_width(sizes, context, bounds.width()).map_err(header_error)?;
        sizes.allocate(bounds.width() as i32, bounds.height() as i32);
        let geometry = TreeColumnGeometry { area: bounds, direction: context.direction, background, render_context: context.clone() };
        *self.0.geometry.borrow_mut() = Some(geometry.clone());
        Ok(geometry)
    }

    fn geometry(&self) -> Result<TreeColumnGeometry, ToolkitError> {
        self.0.geometry.borrow().clone().ok_or_else(|| col_err(ErrorKind::Unavailable, "missing tree column allocation"))
    }

    pub fn cell_get_position(&self, renderer: &CellRenderer) -> Result<Option<(i32, u32)>, ToolkitError> {
        if !self.owns_renderer(renderer) { return Ok(None); }
        let Ok(geo) = self.geometry() else { return Ok(Some((0, 0))); };
        let bg = match self.get_tree_view() {
            Some(v) => v.column_background_area(self).map_err(header_error)?,
            None => PixelRect::new(geo.background.x(), 0, geo.background.width(), 0).map_err(header_error)?,
        };
        let alloc = self.0.area.get_cell_allocation(&self.0.area_context, &geo.render_context, renderer, bg).map_err(header_error)?;
        let (x, w) = alloc.map_or((0, 0), |c| (c.x(), c.width()));
        Ok(Some((i32::try_from(x - bg.x()).map_err(|_| invalid_val())?, w)))
    }

    pub fn cell_get_size(&self, context: &CellRenderContext) -> Result<(u32, u32), ToolkitError> {
        let (area, sizes) = (self.sized_area(), &self.0.area_context);
        area.get_preferred_width(sizes, context).map_err(header_error)?;
        let min = u32::try_from(sizes.get_preferred_width().0).map_err(|_| invalid_val())?;
        let h = area.get_preferred_height_for_width(sizes, context, min).map_err(header_error)?;
        Ok((min, h.minimum))
    }

    pub(crate) fn leading_cell_summary(
        &self,
        context: &CellRenderContext,
    ) -> Result<crate::cell_area::CellAreaLeadingSummary, ToolkitError> {
        let (area, sizes) = (self.sized_area(), &self.0.area_context);
        area.leading_cell_summary(sizes, context).map_err(header_error)
    }

    pub fn render(&self, context: &CellRenderContext, flags: CellRendererFlags) -> Result<CellPaint, ToolkitError> {
        self.render_with_focus(context, flags, false)
    }

    pub(crate) fn render_with_focus(&self, context: &CellRenderContext, flags: CellRendererFlags, draw_focus: bool) -> Result<CellPaint, ToolkitError> {
        let geo = self.geometry()?;
        if geo.direction != context.direction { return Err(col_err(ErrorKind::Unavailable, "missing tree column allocation")); }
        if !self.get_visible() { return Ok(CellPaint::default()); }
        self.0.area.render(&self.0.area_context, context, geo.area, geo.background, flags, draw_focus).map_err(header_error)
    }
}

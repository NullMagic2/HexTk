//! Linked radio button bar synchronized with a Stack's pages and drag-hover switching.

use crate::box_layout::BoxOrientation;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::geometry::GdkRectangle;
use crate::icon_set::IconSize;
use crate::image::{Image, ImagePixels};
use crate::radio_button::RadioButton;
use crate::signal::HandlerId;
use crate::stack::{Stack, StackChangeKind, StackChildId, StackChildSnapshot};
use crate::style_context::StyleContext;
use crate::widget::{
    Label, WidgetChange, WidgetClass, WidgetDragDefaults, WidgetDragDestinationEvent,
    WidgetDragLeave, WidgetDraw, WidgetError, WidgetNativeClassFuture, WidgetState,
};
use crate::widget_box::{WidgetBox, WidgetBoxChildId};
use crate::widget_layout::{
    WidgetAlignment, WidgetAxisAllocation, WidgetAxisSize, WidgetBaselines, WidgetLayoutAxis,
    WidgetLayoutDirection, WidgetRequestMode,
};
use crate::widget_object::{OwnedWidget, WidgetObject};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::Arc;

pub const DEFAULT_STACK_SWITCHER_ICON_SIZE: i32 = 1;
pub(crate) const STACK_SWITCHER_SWITCH_TIMEOUT_MS: u64 = 500;
const NEEDS_ATTENTION_CLASS: &str = "needs-attention";

crate::define_property_enum! {
    pub enum StackSwitcherProperty { Stack => "stack", IconSize => "icon-size" }
}

struct Binding { stack: Stack, changed: HandlerId, child_property: HandlerId }
impl Drop for Binding {
    fn drop(&mut self) { self.stack.disconnect_changed(self.changed); self.stack.disconnect_child_property_notified(self.child_property); }
}

#[derive(Clone, Default, Eq, PartialEq)]
struct PageContent { title: Option<String>, icon_name: Option<String>, public_visible: bool, icon_size: i32, pixels: Option<usize> }
struct PageButton { page: StackChildId, button: RadioButton, slot: WidgetBoxChildId, content: RefCell<Option<PageContent>>, toggled: HandlerId }
struct IconResource { name: String, size: i32, pixels: Arc<ImagePixels> }
struct State { binding: Option<Binding>, icon_size: i32, icon_resources: Vec<IconResource>, buttons: Vec<Rc<PageButton>> }

#[doc(hidden)]
pub struct Inner {
    container: WidgetBox,
    setup_button: Option<fn(&StackSwitcher, &RadioButton) -> Result<(), ToolkitError>>,
    state: RefCell<State>,
    busy: Cell<bool>,
    pending: Cell<bool>,
    rebuild_controls: Cell<bool>,
    base_handler: Cell<Option<HandlerId>>,
    switch_button: Cell<Option<StackChildId>>,
    switch_timer: RefCell<Option<crate::context::RuntimeTimer>>,
}
impl Drop for Inner {
    fn drop(&mut self) {
        self.switch_timer.get_mut().take();
        if let Some(h) = self.base_handler.take() { self.container.widget().disconnect_changed(h); }
        let s = self.state.get_mut();
        s.binding = None;
        for r in s.buttons.drain(..) { r.button.disconnect(r.toggled); }
    }
}

#[derive(Clone)]
pub struct StackSwitcher { inner: Rc<Inner> }
crate::impl_rc_handle!(StackSwitcher => Inner, inner);
pub type WeakStackSwitcher = crate::handle::WeakHandle<StackSwitcher>;

impl WidgetObject for StackSwitcher {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.inner.container.show_all_children() }
}

struct StackSwitcherClass { parent: Rc<dyn WidgetClass>, switcher: Weak<Inner> }
impl StackSwitcherClass { fn switcher(&self) -> Option<StackSwitcher> { self.switcher.upgrade().map(|inner| StackSwitcher { inner }) } }

impl WidgetClass for StackSwitcherClass {
    fn drag_motion(&self, ev: &WidgetDragDestinationEvent) -> bool { self.switcher().is_some_and(|s| s.drag_motion_default(ev)) }
    fn drag_leave(&self, _: &WidgetDragLeave) { if let Some(s) = self.switcher() { s.remove_switch_timer(); } }
    fn draw(&self, d: &WidgetDraw) -> Result<bool, ToolkitError> { self.parent.draw(d) }
    fn map<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { self.parent.map(w) }
    fn unmap<'a>(&'a self, w: &'a WidgetState) -> WidgetNativeClassFuture<'a> { self.parent.unmap(w) }
    fn adjust_size_request(&self, w: &WidgetState, a: WidgetLayoutAxis, r: WidgetAxisSize) -> Result<WidgetAxisSize, ToolkitError> { self.parent.adjust_size_request(w, a, r) }
    fn adjust_size_allocation(&self, w: &WidgetState, a: WidgetLayoutAxis, al: WidgetAxisAllocation) -> Result<WidgetAxisAllocation, ToolkitError> { self.parent.adjust_size_allocation(w, a, al) }
    fn adjust_baseline_request(&self, w: &WidgetState, b: WidgetBaselines) -> Result<WidgetBaselines, ToolkitError> { self.parent.adjust_baseline_request(w, b) }
    fn adjust_baseline_allocation(&self, w: &WidgetState, b: i32) -> Result<i32, ToolkitError> { self.parent.adjust_baseline_allocation(w, b) }
    fn direction_changed(&self, w: &WidgetState, p: WidgetLayoutDirection) { self.parent.direction_changed(w, p) }
    fn get_request_mode(&self, w: &WidgetState) -> WidgetRequestMode { self.parent.get_request_mode(w) }
    fn preferred_size(&self, w: &WidgetState, axis: WidgetLayoutAxis, for_size: i32) -> WidgetAxisSize { self.parent.preferred_size(w, axis, for_size) }
    fn has_baseline_support(&self, w: &WidgetState) -> bool { self.parent.has_baseline_support(w) }
    fn get_preferred_height_and_baseline_for_width(&self, w: &WidgetState, wi: i32) -> (WidgetAxisSize, WidgetBaselines) { self.parent.get_preferred_height_and_baseline_for_width(w, wi) }
    fn size_allocate(&self, w: &WidgetState, a: GdkRectangle, b: i32) -> Result<(), ToolkitError> { self.parent.size_allocate(w, a, b) }
}

impl StackSwitcher {
    pub fn new() -> Result<Self, ToolkitError> { Self::with_button_setup(None) }

    pub(crate) fn with_button_setup(
        setup_button: Option<fn(&Self, &RadioButton) -> Result<(), ToolkitError>>,
    ) -> Result<Self, ToolkitError> {
        let inner = Rc::new_cyclic(|weak: &Weak<Inner>| {
            let sw = weak.clone();
            let container = WidgetBox::with_class_wrapper(BoxOrientation::Horizontal, 0, move |parent| Rc::new(StackSwitcherClass { parent, switcher: sw }));
            Inner {
                container, setup_button,
                state: RefCell::new(State { binding: None, icon_size: DEFAULT_STACK_SWITCHER_ICON_SIZE, icon_resources: Vec::new(), buttons: Vec::new() }),
                busy: Cell::new(false), pending: Cell::new(false), rebuild_controls: Cell::new(false),
                base_handler: Cell::new(None), switch_button: Cell::new(None), switch_timer: RefCell::new(None),
            }
        });
        let switcher = Self { inner };
        if setup_button.is_some() { switcher.inner.container.set_homogeneous(true)?; }
        let w = switcher.widget();
        w.set_constructed_type("GtkStackSwitcher", "stackswitcher");
        let style = w.get_style_context()?;
        style.add_class("stack-switcher")?;
        style.add_class("linked")?;
        w.drag_dest_set(WidgetDragDefaults::new(0)?, None, crate::gdk_drag::GdkDragActions::new([]))?;
        w.drag_dest_set_track_motion(true)?;
        let weak = switcher.downgrade();
        let h = w.connect_changed(move |c| {
            if let (WidgetChange::Destroyed, Some(sw)) = (c, weak.upgrade()) {
                sw.remove_switch_timer();
                if sw.inner.state.borrow_mut().binding.take().is_some() {
                    let _ = sw.reconcile();
                    sw.widget().notify_property(StackSwitcherProperty::Stack.name());
                }
            }
        })?;
        switcher.inner.base_handler.set(Some(h));
        Ok(switcher)
    }

    pub fn widget(&self) -> WidgetState { self.inner.container.widget() }
    pub fn style_context(&self) -> Result<StyleContext, ToolkitError> { Ok(self.widget().get_style_context()?) }
    pub fn downgrade(&self) -> WeakStackSwitcher { crate::handle::RcHandle::downgrade(self) }
    pub fn stack(&self) -> Option<Stack> { self.inner.state.borrow().binding.as_ref().map(|b| b.stack.clone()) }
    pub fn get_stack(&self) -> Option<Stack> { self.stack() }
    pub fn icon_size(&self) -> i32 { self.inner.state.borrow().icon_size }
    pub(crate) fn visible_buttons(&self) -> Vec<RadioButton> {
        self.inner.state.borrow().buttons.iter().filter(|r| r.button.widget().is_visible())
            .map(|r| r.button.clone()).collect()
    }

    pub fn button(&self, page: StackChildId) -> Option<RadioButton> {
        self.inner.state.borrow().buttons.iter().find(|r| r.page == page).map(|r| r.button.clone())
    }

    pub fn set_icon_resource(&self, name: &str, size: i32, pixels: Option<Arc<ImagePixels>>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if name.is_empty() || name.contains('\0') { return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidText, "stack switcher: invalid icon name")); }
        if size < 0 { return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidGeometry, "stack switcher: invalid icon size")); }
        let old = {
            let mut s = self.inner.state.borrow_mut();
            let pos = s.icon_resources.iter().position(|r| r.name == name && r.size == size);
            let same = match (pos.map(|i| &s.icon_resources[i].pixels), &pixels) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            };
            if same { return Ok(()); }
            let old = pos.map(|i| s.icon_resources.remove(i));
            if let Some(pixels) = pixels { s.icon_resources.push(IconResource { name: name.to_owned(), size, pixels }); }
            old
        };
        drop(old);
        self.inner.container.invalidate_layout()?;
        self.reconcile()
    }

    fn connect_stack(&self, stack: &Stack) -> Binding {
        let weak = self.downgrade();
        let changed = stack.connect_changed(move |k| {
            let Some(sw) = weak.upgrade() else { return; };
            if *k == StackChangeKind::Destroyed {
                drop(sw.inner.state.borrow_mut().binding.take());
                let _ = sw.reconcile();
            } else if *k == StackChangeKind::Selection && !sw.inner.busy.get() {
                // A selection does not change the list, its labels, or their order.
                if let Some(b) = sw.stack().and_then(|s| s.visible_child_id()).and_then(|id| sw.button(id)) {
                    let _ = b.set_active(true);
                }
            } else if matches!(k, StackChangeKind::Children | StackChangeKind::ChildMetadata | StackChangeKind::Selection | StackChangeKind::ChildVisibility) {
                let _ = sw.reconcile();
            }
        });
        let weak = self.downgrade();
        let child_property = stack.connect_child_property_notified(move |_| { if let Some(sw) = weak.upgrade() { let _ = sw.reconcile(); } });
        Binding { stack: stack.clone(), changed, child_property }
    }

    pub fn set_stack(&self, stack: Option<&Stack>) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let same = match (self.stack(), stack) { (None, None) => true, (Some(a), Some(b)) => a.widget().shares_state_with(&b.widget()), _ => false };
        if same { return Ok(()); }
        drop(self.inner.state.borrow_mut().binding.take());
        self.retire_all()?;
        self.inner.state.borrow_mut().binding = stack.map(|s| self.connect_stack(s));
        self.reconcile()?;
        self.inner.container.invalidate_layout()?;
        self.widget().notify_property(StackSwitcherProperty::Stack.name());
        Ok(())
    }

    pub fn set_icon_size(&self, icon_size: i32) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if icon_size < 0 { return Err(ToolkitError::new(ErrorDomain::Layout, ErrorKind::InvalidGeometry, "stack switcher: invalid icon size")); }
        if self.inner.state.borrow().icon_size == icon_size { return Ok(()); }
        self.inner.state.borrow_mut().icon_size = icon_size;
        self.inner.rebuild_controls.set(true);
        self.reconcile()?;
        self.inner.container.invalidate_layout()?;
        self.widget().notify_property(StackSwitcherProperty::IconSize.name());
        Ok(())
    }

    pub fn refresh(&self) -> Result<(), ToolkitError> { self.reconcile() }
    pub fn disconnect_property_notified(&self, h: HandlerId) -> bool { self.widget().disconnect_notify(h) }

    pub(crate) fn drag_motion_default(&self, ev: &WidgetDragDestinationEvent) -> bool {
        let a = self.widget().allocation();
        let (x, y) = (ev.position.x + f64::from(a.x), ev.position.y + f64::from(a.y));
        let hit = self.inner.state.borrow().buttons.iter().find(|r| {
            let b = r.button.widget().allocation();
            x >= f64::from(b.x) && x <= f64::from(b.x) + f64::from(b.width) && y >= f64::from(b.y) && y <= f64::from(b.y) + f64::from(b.height)
        }).map(|r| r.page);
        if hit != self.inner.switch_button.get() { self.remove_switch_timer(); }
        self.inner.switch_button.set(hit);
        if hit.is_some() && self.inner.switch_timer.borrow().is_none() {
            let timer = self.widget().timer_event_runtime().ok().flatten()
                .and_then(|rt| rt.timing_service()?.upgrade())
                .and_then(|svc| {
                    let weak = self.downgrade();
                    svc.timeout(STACK_SWITCHER_SWITCH_TIMEOUT_MS, move || { if let Some(sw) = weak.upgrade() { sw.switch_timeout(); } }).ok()
                });
            self.inner.switch_timer.replace(timer);
        }
        hit.is_some()
    }

    fn switch_timeout(&self) {
        let timer = self.inner.switch_timer.take();
        if let Some(btn) = self.inner.switch_button.take().and_then(|p| self.button(p)) { let _ = btn.button().clicked(); }
        drop(timer);
    }
    fn remove_switch_timer(&self) { drop(self.inner.switch_timer.take()); }

    fn reconcile(&self) -> Result<(), ToolkitError> {
        if self.inner.busy.replace(true) { self.inner.pending.set(true); return Ok(()); }
        let res = loop {
            self.inner.pending.set(false);
            let r = self.sync_pass();
            if r.is_err() || !self.inner.pending.get() { break r; }
        };
        self.inner.busy.set(false);
        res
    }

    fn retire_all(&self) -> Result<(), ToolkitError> {
        std::mem::take(&mut self.inner.state.borrow_mut().buttons).iter().try_for_each(|r| self.retire_button(r))
    }

    fn sync_pass(&self) -> Result<(), ToolkitError> {
        if self.widget().is_destroyed() {
            for r in std::mem::take(&mut self.inner.state.borrow_mut().buttons) { r.button.disconnect(r.toggled); }
            return Ok(());
        }
        if self.inner.rebuild_controls.replace(false) { self.retire_all()?; }
        let Some(stack) = self.stack().filter(|s| !s.widget().is_destroyed()) else { return self.retire_all(); };
        let src = stack.snapshot();
        let obsolete: Vec<_> = {
            let mut s = self.inner.state.borrow_mut();
            let (keep, obs) = std::mem::take(&mut s.buttons).into_iter()
                .partition(|r| src.children.iter().any(|c| c.id == r.page) && !r.button.widget().is_destroyed());
            s.buttons = keep;
            obs
        };
        for r in &obsolete { self.retire_button(r)?; }
        for (pos, child) in src.children.iter().enumerate() {
            let existing = self.inner.state.borrow().buttons.iter().find(|r| r.page == child.id).cloned();
            let rec = match existing {
                Some(r) => { self.rebuild_content(&r.button, &r.content, child)?; r }
                None => { let r = self.create_button(child)?; self.inner.state.borrow_mut().buttons.push(r.clone()); r }
            };
            if src.visible_child == Some(child.id) && !rec.button.is_active() { rec.button.set_active(true)?; }
            if self.inner.container.snapshot().children.iter().position(|e| e.id == rec.slot) != Some(pos) {
                self.inner.container.reorder_child(rec.slot, pos as i32)?;
            }
        }
        self.inner.state.borrow_mut().buttons.sort_by_key(|r| src.children.iter().position(|c| c.id == r.page));
        Ok(())
    }

    fn create_button(&self, child: &StackChildSnapshot) -> Result<Rc<PageButton>, ToolkitError> {
        let (page, btn, content) = (child.id, RadioButton::new_in_group(None)?, RefCell::new(None));
        let res = (|| {
            btn.widget().set_focus_on_click(false)?;
            btn.set_draw_indicator(false)?;
            if let Some(setup) = self.inner.setup_button { setup(self, &btn)?; }
            self.rebuild_content(&btn, &content, child)?;
            let first = self.inner.container.snapshot().children.first().map(|e| e.id);
            let anchor = first.and_then(|sl| self.inner.state.borrow().buttons.iter().find(|r| r.slot == sl).map(|r| r.button.clone()));
            if let Some(a) = anchor { btn.join_group(Some(&a))?; }
            let slot = self.inner.container.add(OwnedWidget::new(btn.clone()))?;
            let weak = self.downgrade();
            let toggled = match btn.connect_toggled(move |change| {
                if change.current && let Some(sw) = weak.upgrade()
                    && !sw.inner.busy.get() && let Some(stack) = sw.stack() && stack.visible_child_id() != Some(page)
                {
                    let _ = stack.set_visible_child(page);
                }
            }) {
                Ok(h) => h,
                Err(e) => { let _ = self.inner.container.remove(slot); return Err(e.into()); }
            };
            Ok(Rc::new(PageButton { page, button: btn.clone(), slot, content, toggled }))
        })();
        if res.is_err() { btn.widget().destroy(); }
        res
    }

    fn icon_resource(&self, name: Option<&str>, size: i32) -> Option<Arc<ImagePixels>> {
        self.inner.state.borrow().icon_resources.iter().find(|r| Some(r.name.as_str()) == name && r.size == size).map(|r| r.pixels.clone())
    }

    fn rebuild_content(&self, btn: &RadioButton, content: &RefCell<Option<PageContent>>, child: &StackChildSnapshot) -> Result<(), ToolkitError> {
        let sz = self.icon_size();
        let res = self.icon_resource(child.icon_name.as_deref(), sz);
        let wanted = PageContent { title: child.title.clone(), icon_name: child.icon_name.clone(), public_visible: child.public_visible, icon_size: sz, pixels: res.as_ref().map(|p| Arc::as_ptr(p) as usize) };
        let w = btn.widget();
        let style = w.get_style_context()?;
        if content.borrow().as_ref() != Some(&wanted) {
            self.inner.container.invalidate_layout()?;
            w.set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
            let inner_btn = btn.button();
            if let Some(old) = inner_btn.get_child() { old.widget_state().destroy(); }
            let built = if let Some(name) = child.icon_name.as_deref() {
                let img = match res {
                    Some(px) => Image::new_from_named_resource(name, IconSize(sz), Some(px))?,
                    None => { let i = Image::new(); i.set_from_icon_name(Some(name), IconSize(sz))?; i }
                };
                if let Some(t) = child.title.as_deref() { w.set_tooltip_text(Some(t))?; }
                style.remove_class("text-button");
                style.add_class("image-button")?;
                Some(OwnedWidget::new(img))
            } else if let Some(t) = child.title.as_deref() {
                w.set_tooltip_text(None)?;
                style.remove_class("image-button");
                style.add_class("text-button")?;
                Some(OwnedWidget::new(Label::new(t)))
            } else { None };
            if let Some(b) = built {
                let s = b.widget_state();
                s.set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Center);
                s.show_all()?;
                inner_btn.set_child(Some(&b))?;
            }
            w.set_visible(child.public_visible && (child.title.is_some() || child.icon_name.is_some()))?;
            content.replace(Some(wanted));
        }
        if child.needs_attention { style.add_class(NEEDS_ATTENTION_CLASS)?; } else { style.remove_class(NEEDS_ATTENTION_CLASS); }
        Ok(())
    }

    fn retire_button(&self, rec: &PageButton) -> Result<(), ToolkitError> {
        rec.button.disconnect(rec.toggled);
        if self.inner.switch_button.get() == Some(rec.page) { self.inner.switch_button.set(None); }
        if !self.widget().is_destroyed() && self.inner.container.snapshot().children.iter().any(|c| c.id == rec.slot) {
            self.inner.container.remove(rec.slot)?;
        }
        rec.button.widget().destroy();
        Ok(())
    }

}

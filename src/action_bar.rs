//! Revealed bottom action container (`ActionBar`).

use crate::box_layout::BoxOrientation;
use crate::error::ToolkitError;
use crate::geometry::GdkRectangle;
use crate::revealer::{Revealer, RevealerProperty, RevealerTransitionType, WeakRevealer};
use crate::signal::HandlerId;
use crate::widget::{WidgetClass, WidgetDraw, WidgetError, WidgetNativeClassFuture, WidgetState};
use crate::widget_box::{WidgetBox, WidgetBoxChildId};
use crate::widget_layout::{
    WidgetAxisAllocation, WidgetAxisSize, WidgetBaselines, WidgetLayoutAxis, WidgetLayoutDirection,
    WidgetRequestMode,
};
use crate::widget_object::{OwnedWidget, WidgetObject};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

type ActionBarErrorSlot = Rc<RefCell<Option<ToolkitError>>>;

struct ActionBarClass {
    parent: Rc<dyn WidgetClass>,
    revealer: WeakRevealer,
    pending_hide: Rc<Cell<Option<HandlerId>>>,
    error: ActionBarErrorSlot,
}

impl ActionBarClass {
    fn keep(&self, res: Result<(), ToolkitError>) { if let Err(e) = res { self.error.replace(Some(e)); } }
}

macro_rules! forward_parent {
    ($(fn $m:ident $(<$lt:lifetime>)? (& $($slf:lifetime)? self $(, $a:ident : $t:ty)*) -> $r:ty;)*) => {$(
        fn $m $(<$lt>)? (& $($slf)? self $(, $a: $t)*) -> $r { self.parent.$m($($a),*) }
    )*};
}

impl WidgetClass for ActionBarClass {
    fn show(&self, widget: &WidgetState) -> Result<(), WidgetError> {
        self.parent.show(widget)?;
        if let Some(rev) = self.revealer.upgrade() { self.keep(rev.set_reveal_child(true)); }
        Ok(())
    }

    fn hide(&self, widget: &WidgetState) -> Result<(), WidgetError> {
        let Some(rev) = self.revealer.upgrade().filter(|r| r.widget().get_mapped()) else {
            return self.parent.hide(widget);
        };
        if self.pending_hide.get().is_none() {
            let (parent, bar, source, pending, error) = (
                self.parent.clone(), widget.downgrade(), rev.downgrade(),
                self.pending_hide.clone(), self.error.clone(),
            );
            let handler = rev.connect_property_notified(move |n| {
                if n.property != RevealerProperty::ChildRevealed { return; }
                if let (Some(h), Some(r)) = (pending.take(), source.upgrade()) { r.disconnect_property_notified(h); }
                if let Some(bar) = bar.upgrade() {
                    match parent.hide(&bar) {
                        Ok(()) => bar.notify_property("visible"),
                        Err(e) => { error.replace(Some(e)); }
                    }
                }
            });
            self.pending_hide.set(Some(handler));
        }
        self.keep(rev.set_reveal_child(false));
        Ok(())
    }

    forward_parent! {
        fn draw_checked(&self, draw: &WidgetDraw) -> Result<bool, ToolkitError>;
        fn map<'a>(&'a self, widget: &'a WidgetState) -> WidgetNativeClassFuture<'a>;
        fn unmap<'a>(&'a self, widget: &'a WidgetState) -> WidgetNativeClassFuture<'a>;
        fn adjust_size_request(&self, w: &WidgetState, a: WidgetLayoutAxis, r: WidgetAxisSize) -> Result<WidgetAxisSize, ToolkitError>;
        fn adjust_size_allocation(&self, w: &WidgetState, a: WidgetLayoutAxis, al: WidgetAxisAllocation) -> Result<WidgetAxisAllocation, ToolkitError>;
        fn adjust_baseline_request(&self, w: &WidgetState, b: WidgetBaselines) -> Result<WidgetBaselines, ToolkitError>;
        fn adjust_baseline_allocation(&self, w: &WidgetState, b: i32) -> Result<i32, ToolkitError>;
        fn direction_changed(&self, w: &WidgetState, p: WidgetLayoutDirection) -> ();
        fn get_request_mode(&self, w: &WidgetState) -> WidgetRequestMode;
        fn get_preferred_width(&self, w: &WidgetState) -> WidgetAxisSize;
        fn get_preferred_height(&self, w: &WidgetState) -> WidgetAxisSize;
        fn get_preferred_width_for_height(&self, w: &WidgetState, h: i32) -> WidgetAxisSize;
        fn get_preferred_height_for_width(&self, w: &WidgetState, wd: i32) -> WidgetAxisSize;
        fn has_baseline_support(&self, w: &WidgetState) -> bool;
        fn get_preferred_height_and_baseline_for_width(&self, w: &WidgetState, wd: i32) -> (WidgetAxisSize, WidgetBaselines);
        fn size_allocate(&self, w: &WidgetState, a: GdkRectangle, b: i32) -> Result<(), ToolkitError>;
    }
}

#[derive(Clone)]
pub struct ActionBar {
    root: WidgetBox,
    revealer: Revealer,
    body: WidgetBox,
    error: ActionBarErrorSlot,
}

impl WidgetObject for ActionBar {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { self.root.show_all_children() }
}

impl ActionBar {
    pub fn new() -> Result<Self, ToolkitError> {
        let revealer = Revealer::new();
        let error: ActionBarErrorSlot = Rc::new(RefCell::new(None));
        let (weak, slot) = (revealer.downgrade(), error.clone());
        let root = WidgetBox::with_class_wrapper(BoxOrientation::Horizontal, 0, move |parent| {
            Rc::new(ActionBarClass { parent, revealer: weak, pending_hide: Rc::new(Cell::new(None)), error: slot })
        });
        root.widget().set_constructed_type("GtkActionBar", "actionbar");
        root.widget().style_class().set_accessible_role(crate::accessibility::AccessibleRole::PANEL);
        let body = WidgetBox::new(BoxOrientation::Horizontal, 0);
        body.widget().set_visible(true)?;
        revealer.set_transition_type(RevealerTransitionType::SlideUp)?;
        revealer.set_child(Some(OwnedWidget::new(body.clone())))?;
        revealer.set_reveal_child(true)?;
        revealer.widget().set_visible(true)?;
        root.pack_start(OwnedWidget::new(revealer.clone()), true, true, 0)?;
        Ok(Self { root, revealer, body, error })
    }

    pub fn widget(&self) -> WidgetState { self.root.widget() }
    pub fn revealer(&self) -> Revealer { self.revealer.clone() }
    pub fn body(&self) -> WidgetBox { self.body.clone() }
    pub fn take_error(&self) -> Option<ToolkitError> { self.error.borrow_mut().take() }
    pub fn get_center_widget(&self) -> Option<OwnedWidget> { self.body.center_widget() }
    pub fn set_center_widget(&self, child: Option<&OwnedWidget>) -> Result<Option<WidgetBoxChildId>, ToolkitError> { self.body.set_center_widget(child) }
    pub fn pack_start(&self, child: OwnedWidget) -> Result<WidgetBoxChildId, ToolkitError> { self.body.pack_start(child, false, true, 0) }
    pub fn pack_end(&self, child: OwnedWidget) -> Result<WidgetBoxChildId, ToolkitError> { self.body.pack_end(child, false, true, 0) }
    pub fn set_revealed(&self, reveal: bool) -> Result<(), ToolkitError> { self.revealer.set_reveal_child(reveal) }
}

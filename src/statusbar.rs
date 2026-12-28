//! Context-qualified message stack (`Statusbar`).

use crate::accessibility::AccessibleRole;
use crate::box_layout::BoxOrientation;
use crate::error::{ErrorDomain, ErrorKind, ToolkitError};
use crate::frame::{Frame, FrameShadowType};
use crate::geometry::PixelRect;
use crate::label_decoration::{LabelRole, ResolvedLabelDecorationStyle};
use crate::signal::{HandlerId, Signal};
use crate::surface::RgbaPixel;
use crate::text_layout::TextEllipsizeMode;
use crate::widget::{Label, WidgetDraw, WidgetError, WidgetState};
use crate::widget_box::WidgetBox;
use crate::widget_layout::{WidgetAlignment, WidgetLayoutAxis};
use crate::widget_object::{OwnedWidget, WidgetObject};
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::fmt;
use std::rc::Rc;

pub(crate) const STATUSBAR_SPACING: i16 = 2;
pub(crate) const STATUSBAR_MESSAGE_SPACING: i16 = 8;

/// Treatment of the top edge. Changing styles never changes the content allocation.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum StatusbarStyle {
    #[default]
    Sunken,
    Bevel,
    Embossed,
    Dashed,
    /// No rule, for bars embedded in an already separated container.
    None,
}

fn draw_edge(draw: &WidgetDraw, style: StatusbarStyle) {
    let a = draw.widget.allocation();
    if style == StatusbarStyle::None || a.width <= 2 || a.height <= 0 {
        return;
    }
    // Use the same palette as the section rules. Only draw the edge so the
    // parent window's gradient and rounded bottom corners remain intact.
    let clip = draw.context.clip;
    let top = i64::from(a.y);
    if clip.bottom() <= top || clip.y() >= top + 3 {
        return;
    }
    let colors = ResolvedLabelDecorationStyle::current(
        LabelRole::SectionHeading, &Default::default(),
    );
    let line = |x: i32, y: i32, width: i32, color: RgbaPixel| {
        if y < a.height && width > 0 {
            let left = i64::from(a.x) + i64::from(x);
            if let Ok(r) = PixelRect::new(left, top + i64::from(y), width as u32, 1) {
                let _ = draw.context.fill(r, color);
            }
        }
    };
    if style == StatusbarStyle::Dashed {
        // Center complete dashes rather than clipping the final dash on resize.
        let available = (a.width - 26).max(1);
        let length = available.min(5);
        let count = 1 + (available - length) / 9;
        let start = (a.width - length - (count - 1) * 9) / 2;
        let origin = i64::from(a.x) + i64::from(start);
        let first = (clip.x().saturating_sub(origin) / 9).clamp(0, i64::from(count)) as i32;
        for i in first..count {
            if origin + i64::from(i) * 9 >= clip.right() { break; }
            line(start + i * 9, 0, length, colors.dot_color);
        }
        return;
    }
    let rule = |y, color| line(1, y, a.width - 2, color);
    if !colors.effects_enabled || a.height == 1 {
        rule(0, colors.line_color);
        return;
    }
    let mut shadow = colors.dark_edge_color;
    shadow.alpha /= 2;
    let mut light = colors.highlight_color;
    light.alpha = light.alpha.saturating_sub(light.alpha / 4);
    match style {
        StatusbarStyle::Sunken => {
            rule(0, shadow);
            rule(1, light);
        }
        StatusbarStyle::Embossed => {
            rule(0, light);
            rule(1, shadow);
        }
        StatusbarStyle::Bevel => {
            rule(0, colors.line_color);
            line(2, 1, a.width - 4, colors.highlight_color);
            line(3, 2, a.width - 6, colors.mid_color);
        }
        StatusbarStyle::Dashed | StatusbarStyle::None => unreachable!(),
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StatusbarMessage { pub context_id: u32, pub message_id: u32, pub text: String }

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StatusbarText { pub context_id: u32, pub text: Option<String> }

struct StatusbarState {
    contexts: BTreeMap<String, u32>,
    messages: Vec<StatusbarMessage>,
    next_context: u32,
    next_message: u32,
}

#[doc(hidden)]
pub struct StatusbarInner {
    root: WidgetBox,
    style: Rc<Cell<StatusbarStyle>>,
    frame: Frame,
    area: WidgetBox,
    label: Label,
    state: RefCell<StatusbarState>,
    pushed: Signal<StatusbarText>,
    popped: Signal<StatusbarText>,
    base_handler: Cell<Option<HandlerId>>,
}

impl Drop for StatusbarInner {
    fn drop(&mut self) {
        if let Some(h) = self.base_handler.take() { self.root.widget().disconnect_changed(h); }
        for w in [self.root.widget(), self.frame.widget(), self.area.widget(), self.label.widget().clone()] { w.destroy(); }
    }
}

#[derive(Clone)]
pub struct Statusbar(Rc<StatusbarInner>);

crate::impl_rc_handle!(Statusbar => StatusbarInner);
pub type WeakStatusbar = crate::handle::WeakHandle<Statusbar>;

impl WidgetObject for Statusbar {
    fn widget_state(&self) -> WidgetState { self.widget() }
    fn show_all_children(&self) -> Result<Vec<OwnedWidget>, WidgetError> { Ok(vec![OwnedWidget::new(self.0.frame.clone())]) }
}

impl Statusbar {
    pub fn new() -> Result<Self, ToolkitError> {
        let own = |e: &dyn fmt::Display| ToolkitError::message(ErrorDomain::Widget, ErrorKind::InvalidArgument, format!("statusbar: ownership: {:?}", e.to_string()));
        let root = WidgetBox::new(BoxOrientation::Horizontal, STATUSBAR_SPACING);
        root.widget().set_constructed_type("GtkStatusbar", "statusbar");
        root.widget().style_class().set_accessible_role(AccessibleRole::STATUSBAR);
        let style = Rc::new(Cell::new(StatusbarStyle::default()));
        let edge = style.clone();
        root.widget().connect_draw(move |draw| {
            draw_edge(draw, edge.get());
            false // Continue with the native box and its children.
        })?;
        let frame = Frame::new(None).map_err(|e| own(&e))?;
        frame.set_shadow_type(FrameShadowType::None).map_err(|e| own(&e))?;
        frame.set_padding(22, 5)?;
        frame.widget().set_size_request(-1, 40);
        let area = WidgetBox::new(BoxOrientation::Horizontal, STATUSBAR_MESSAGE_SPACING);
        let label = Label::new("");
        label.widget().set_alignment(WidgetLayoutAxis::Horizontal, WidgetAlignment::Start);
        label.widget().set_alignment(WidgetLayoutAxis::Vertical, WidgetAlignment::Center);
        label.set_ellipsize(TextEllipsizeMode::End)?;
        label.set_single_line_mode(true)?;
        for w in [label.widget().clone(), area.widget(), frame.widget()] { w.set_visible(true)?; }
        area.pack_start(OwnedWidget::new(label.clone()), true, true, 0).map_err(|e| own(&e))?;
        frame.set_content(Some(OwnedWidget::new(area.clone()))).map_err(|e| own(&e))?;
        root.pack_start(OwnedWidget::new(frame.clone()), true, true, 0).map_err(|e| own(&e))?;
        let bar = Self(Rc::new(StatusbarInner {
            root, style, frame, area, label,
            state: RefCell::new(StatusbarState { contexts: BTreeMap::new(), messages: Vec::new(), next_context: 1, next_message: 1 }),
            pushed: Signal::new(), popped: Signal::new(), base_handler: Cell::new(None),
        }));
        let weak = bar.downgrade();
        let handler = bar.widget().connect_changed(move |change| {
            if let (crate::widget::WidgetChange::Destroyed, Some(bar)) = (change, weak.upgrade()) {
                bar.0.pushed.disconnect_all();
                bar.0.popped.disconnect_all();
                {
                    let mut st = bar.0.state.borrow_mut();
                    st.messages.clear();
                    st.contexts.clear();
                }
                bar.0.frame.widget().destroy();
                bar.0.area.widget().destroy();
                bar.0.label.widget().destroy();
            }
        })?;
        bar.0.base_handler.set(Some(handler));
        Ok(bar)
    }

    pub fn downgrade(&self) -> WeakStatusbar { crate::handle::RcHandle::downgrade(self) }
    pub fn widget(&self) -> WidgetState { self.0.root.widget() }
    pub fn body(&self) -> WidgetBox { self.0.root.clone() }
    pub fn style(&self) -> StatusbarStyle { self.0.style.get() }

    pub fn set_style(&self, style: StatusbarStyle) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if self.0.style.replace(style) != style {
            self.widget().queue_draw()?;
        }
        Ok(())
    }

    /// Horizontal content box. Pack additional indicators at the end, or
    /// reorder a leading icon to position zero before the expanding message.
    pub fn get_message_area(&self) -> WidgetBox { self.0.area.clone() }
    pub fn label(&self) -> Label { self.0.label.clone() }
    pub fn messages(&self) -> Vec<StatusbarMessage> { self.0.state.borrow().messages.iter().rev().cloned().collect() }

    pub fn get_context_id(&self, description: &str) -> Result<u32, ToolkitError> {
        statusbar_text(description)?;
        let mut st = self.0.state.borrow_mut();
        if let Some(&id) = st.contexts.get(description) { return Ok(id); }
        let id = st.next_context;
        st.next_context = id.wrapping_add(1);
        st.contexts.insert(description.to_owned(), id);
        Ok(id)
    }

    pub fn push(&self, context_id: u32, text: &str) -> Result<u32, ToolkitError> {
        self.widget().ensure_live()?;
        statusbar_text(text)?;
        let id = {
            let mut st = self.0.state.borrow_mut();
            let id = st.next_message;
            st.next_message = id.wrapping_add(1);
            st.messages.push(StatusbarMessage { context_id, message_id: id, text: text.to_owned() });
            id
        };
        self.emit(&StatusbarText { context_id, text: Some(text.to_owned()) }, true)?;
        Ok(id)
    }

    pub fn pop(&self, context_id: u32) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let event = {
            let mut st = self.0.state.borrow_mut();
            if let Some(i) = st.messages.iter().rposition(|m| m.context_id == context_id) { st.messages.remove(i); }
            top_text(&st)
        };
        self.emit(&event, false)
    }

    pub fn remove(&self, context_id: u32, message_id: u32) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        if message_id == 0 {
            return Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidArgument, "statusbar: invalid message id"));
        }
        let matches = |m: &StatusbarMessage| m.context_id == context_id && m.message_id == message_id;
        if self.0.state.borrow().messages.last().is_some_and(matches) { return self.pop(context_id); }
        self.0.state.borrow_mut().messages.retain(|m| !matches(m));
        Ok(())
    }

    pub fn remove_all(&self, context_id: u32) -> Result<(), ToolkitError> {
        self.widget().ensure_live()?;
        let event = {
            let mut st = self.0.state.borrow_mut();
            let top = st.messages.last().is_some_and(|m| m.context_id == context_id);
            st.messages.retain(|m| m.context_id != context_id);
            top.then(|| top_text(&st))
        };
        if let Some(event) = event { self.emit(&event, false)?; }
        Ok(())
    }

    fn emit(&self, event: &StatusbarText, pushed: bool) -> Result<(), ToolkitError> {
        if pushed { self.0.pushed.emit(event); } else { self.0.popped.emit(event); }
        self.update_text(event)
    }

    pub fn update_text(&self, event: &StatusbarText) -> Result<(), ToolkitError> {
        self.0.label.set_label(event.text.as_deref().unwrap_or_default())
    }

    crate::signal_methods! {
        pub connect connect_text_pushed(&StatusbarText) => [0.pushed];
        pub connect connect_text_popped(&StatusbarText) => [0.popped];
    }

    pub fn disconnect(&self, handler: HandlerId) -> bool {
        self.0.pushed.disconnect(handler) || self.0.popped.disconnect(handler)
    }
}

fn top_text(st: &StatusbarState) -> StatusbarText {
    match st.messages.last() {
        Some(m) => StatusbarText { context_id: m.context_id, text: Some(m.text.clone()) },
        None => StatusbarText { context_id: 0, text: None },
    }
}

fn statusbar_text(text: &str) -> Result<(), ToolkitError> {
    if text.contains('\0') { Err(ToolkitError::new(ErrorDomain::Widget, ErrorKind::InvalidText, "statusbar: invalid text")) } else { Ok(()) }
}
